// Blueberry editor integration, API v1. MIT licensed; upstream editing stays intact.
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;
using System.Collections.Generic;
using System.Management.Automation;

namespace Microsoft.PowerShell
{
    public partial class PSConsoleReadLine
    {
        public static int EditorIntegrationVersion { get { return 1; } }
        public static string EditorIntegrationPatch { get { return "@EDITOR_PATCH@"; } }
        public static string EditorNativeArgumentPassing
        {
            get { return Convert.ToString(_singleton._engineIntrinsics.SessionState.PSVariable.GetValue("PSNativeCommandArgumentPassing", "Legacy")); }
        }

        // Absolute console rows, including the prompt and continuation lines.
        // Use the editor's own cell-width/wrapping rules, on its owning thread.
        public static int[] GetEditorBufferBounds()
        {
            return GetEditorBufferBoundsForViewport(0, -1);
        }

        // A console host may have measured both values together. Use that
        // snapshot for this calculation only, never across edits or redraws.
        public static int[] GetEditorBufferBoundsForViewport(int bufferWidth, int cursorTop)
        {
            if (_singleton._editorIntegration == null || !_singleton._editorIntegration.Active ||
                Thread.CurrentThread.ManagedThreadId != _singleton._editorThreadId)
                throw new InvalidOperationException("Buffer bounds require an active editor callback");
            if (bufferWidth <= 0 || cursorTop < 0 || !(_singleton._console is Internal.VirtualTerminal))
            {
                bufferWidth = _singleton._console.BufferWidth;
                cursorTop = _singleton._console.CursorTop;
            }
            var cursor = _singleton.ConvertOffsetToPointForWidth(_singleton._current, bufferWidth);
            var end = _singleton._current == _singleton._buffer.Length ? cursor :
                _singleton.ConvertOffsetToPointForWidth(_singleton._buffer.Length, bufferWidth);
            int delta = cursorTop - cursor.Y;
            return new int[] {
                _singleton._initialY - _singleton._options.ExtraPromptLineCount + delta,
                end.Y + delta,
                _singleton._initialY + delta, _singleton._initialX
            };
        }

        // CSI S moved the existing terminal contents without changing
        // their wrapping. Match PSReadLine's own display-block scrolling.
        // Refresh may run while ReadKey owns stdin; do not query the
        // cursor, force rendering or take the console input lock here.
        public static void RelocateEditorRow(int row)
        {
            if (_singleton._editorIntegration == null || !_singleton._editorIntegration.Active ||
                Thread.CurrentThread.ManagedThreadId != _singleton._editorThreadId || row < 0)
                throw new InvalidOperationException("Scrolling requires an active editor callback");
            _singleton._initialY = row;
        }

        // The bridge restores the unpainted surface after a console resize.
        // Let the editor reflow its logical lines (rather than treating old
        // physical wraps as hard newlines). This never changes buffer/history.
        public static void RestoreEditorLayout(int row, int column)
        {
            if (_singleton._editorIntegration == null || !_singleton._editorIntegration.Active ||
                Thread.CurrentThread.ManagedThreadId != _singleton._editorThreadId)
                throw new InvalidOperationException("Layout restoration requires an active editor callback");
            _singleton._initialY = row;
            _singleton._initialX = column;
            _singleton._previousRender = new RenderData {
                lines = _initialPrevRender.lines,
                bufferWidth = _singleton._console.BufferWidth,
                bufferHeight = _singleton._console.BufferHeight
            };
            _singleton.ForceRender();
        }

        private readonly AutoResetEvent _editorRefreshEvent = new AutoResetEvent(false);
        private EditorRegistration _editorIntegration;
        private static readonly bool _editorTraceEnabled = Environment.GetEnvironmentVariable("BLUEBERRY_DIRECT_TRACE") == "1";
        private readonly long[] _editorTracePoints = new long[5];
        public static long[] GetEditorTracePoints() { return (long[])_singleton._editorTracePoints.Clone(); }

        // Separate from the five v1 dispatch clocks. The input worker publishes
        // a pair through its normal key-ready event. Only the first dispatch
        // from that read may claim it. Never collect key codes or editor text.
        private long _editorDecodedQpc, _editorDrainQpc;
        private long _editorFirstDecodedQpc, _editorFirstDrainQpc;
        public static long[] GetEditorReadTracePoints()
        {
            return new[] { _singleton._editorFirstDecodedQpc, _singleton._editorFirstDrainQpc };
        }

        // Enumeration is lazy and must be advanced only by editor callbacks.
        // Return CLR records so the bridge need not reference either SMA ABI.
        public static IEnumerator<string[]> GetEditorCommands()
        {
            if (_singleton._editorIntegration == null || !_singleton._editorIntegration.Active ||
                Thread.CurrentThread.ManagedThreadId != _singleton._editorThreadId)
                throw new InvalidOperationException("Command enumeration requires an active editor callback");
            foreach (var command in _singleton._engineIntrinsics.InvokeCommand.GetCommands(
                "*", CommandTypes.Alias | CommandTypes.Function | CommandTypes.Cmdlet, true))
                yield return new string[] { command.Name, command.CommandType.ToString(),
                    command is AliasInfo ? command.Definition : String.Empty };
        }
        private int _editorThreadId;

        // Callbacks are synchronous and run exclusively on the ReadLine thread.
        // The bool passed to key means the resolved binding is an upstream action
        // (or the default SelfInsert). A custom user handler always takes priority.
        public static IDisposable RegisterEditorIntegration(
            int version, Action<string, string> begin, Action before,
            Func<ConsoleKeyInfo?, object, bool, bool> key, Action after,
            Action refresh, Action end, Action<string> fault)
        {
            if (version != 1) throw new NotSupportedException("Editor integration version");
            var registration = new EditorRegistration(begin, before, key, after, refresh, end, fault);
            if (Interlocked.CompareExchange(ref _singleton._editorIntegration, registration, null) != null)
                throw new InvalidOperationException("An editor integration is already registered");
            return registration;
        }

        // Only the owner can opt in, after checking that its own shortcuts
        // cannot consume unmodified text. Other API v1 clients keep the
        // upstream redraw threshold.
        public static void EnableQueuedTextRendering(IDisposable owner)
        {
            var registration = _singleton._editorIntegration;
            if (registration == null || !ReferenceEquals(registration, owner))
                throw new InvalidOperationException("Expected current editor registration");
            registration.BatchText = true;
        }

        // Opt-in only. The last key of a burst and every non-text key still
        // use Before, so the bridge can check real geometry before redraw.
        public static void SetQueuedTextBefore(IDisposable owner, Action before)
        {
            var registration = _singleton._editorIntegration;
            if (registration == null || !ReferenceEquals(registration, owner) || !registration.BatchText)
                throw new InvalidOperationException("Expected queued text registration");
            registration.QueuedBefore = before;
        }

        // No key is inserted and no callback is run on the caller's thread.
        public static void RequestEditorRefresh()
        {
            var registration = Volatile.Read(ref _singleton._editorIntegration);
            if (registration != null && registration.Active) _singleton._editorRefreshEvent.Set();
        }

        private sealed class EditorRegistration : IDisposable
        {
            internal bool BatchText;
            internal Action QueuedBefore;
            internal readonly Action<string, string> Begin;
            internal readonly Action Before, After, Refresh, End;
            internal readonly Func<ConsoleKeyInfo?, object, bool, bool> Key;
            internal readonly Action<string> Fault;
            internal volatile bool Active;
            internal EditorRegistration(Action<string, string> begin, Action before,
                Func<ConsoleKeyInfo?, object, bool, bool> key, Action after,
                Action refresh, Action end, Action<string> fault)
            { Begin = begin; Before = before; Key = key; After = after; Refresh = refresh; End = end; Fault = fault; }
            public void Dispose()
            {
                Active = false;
                Interlocked.CompareExchange(ref _singleton._editorIntegration, null, this);
                // The one singleton event lives as long as PSReadLine. Disposing a
                // registration must not close a handle in an outstanding WaitAny.
                _singleton._editorRefreshEvent.Set();
            }
        }

        private void EditorCall(EditorRegistration registration, Action callback)
        {
            if (registration == null || callback == null) return;
            try { callback(); }
            catch (Exception error) { EditorFault(registration, error); }
        }

        private static void EditorFault(EditorRegistration registration, Exception error)
        {
            registration.Dispose();
            try { registration.Fault?.Invoke(error.GetBaseException().Message); } catch { }
        }

        private string ReadLineWithEditorIntegration()
        {
            var registration = _editorIntegration;
            if (registration == null) return InputLoop();
            if (_editorTraceEnabled) { Array.Clear(_editorTracePoints, 0, _editorTracePoints.Length); _editorTracePoints[0] = Stopwatch.GetTimestamp(); }
            _editorRefreshEvent.Reset();
            registration.Active = true;
            _editorThreadId = Thread.CurrentThread.ManagedThreadId;
            EditorCall(registration, () => registration.Begin?.Invoke(
                _engineIntrinsics.SessionState.Path.CurrentFileSystemLocation.Path,
                _options.HistorySavePath));
            if (_editorTraceEnabled) _editorTracePoints[1] = Stopwatch.GetTimestamp();
            try { return InputLoop(); }
            finally
            {
                registration.Active = false;
                EditorCall(registration, registration.End);
            }
        }

        private WaitHandle[] EditorWaitHandles(bool safePoint)
        {
            var registration = _editorIntegration;
            if (!safePoint || registration == null || !registration.Active || InViCommandMode())
                return _requestKeyWaitHandles;
            var handles = new WaitHandle[_requestKeyWaitHandles.Length + 1];
            Array.Copy(_requestKeyWaitHandles, handles, _requestKeyWaitHandles.Length);
            handles[handles.Length - 1] = _editorRefreshEvent;
            return handles;
        }

        // Set by the read worker only when its bounded console drain was cut
        // short. The key-read and request events transfer queue ownership.
        private bool _editorRefillPending;

        // Used only on PSReadLine's input thread during a bounded outer read.
        // Console.ReadKey can make a separate console-server round trip for
        // every key down and every release in a paste.
        [StructLayout(LayoutKind.Explicit, Size = 20)]
        private struct EditorInputRecord
        {
            [FieldOffset(0)] internal ushort Kind;
            [FieldOffset(4)] internal int Down;
            [FieldOffset(8)] internal ushort Repeat;
            [FieldOffset(10)] internal ushort Key;
            [FieldOffset(14)] internal ushort Text;
            [FieldOffset(16)] internal uint State;
        }

        [DllImport("kernel32.dll", EntryPoint = "GetStdHandle", ExactSpelling = true)]
        private static extern IntPtr EditorInputHandle(int which);

        [DllImport("kernel32.dll", EntryPoint = "PeekConsoleInputW", ExactSpelling = true)]
        private static extern bool EditorPeek(IntPtr handle, [Out] EditorInputRecord[] records,
                                             uint length, out uint read);

        [DllImport("kernel32.dll", EntryPoint = "ReadConsoleInputW", ExactSpelling = true)]
        private static extern bool EditorRead(IntPtr handle, [Out] EditorInputRecord[] records,
                                             uint length, out uint read);

        // ConPTY normally emits two INPUT_RECORDs for one character. Size
        // the window in keys so releases don't halve the useful prefix.
        // Consoles that omit releases still get the same 64-key limit.
        private const int EditorLookaheadKeys = 64;
        private EditorInputRecord[] _editorLookahead;

        private static bool EditorOrdinaryKey(ushort key, ushort text, uint state, ushort repeat)
        {
            // Exclude physical modifiers, control/escape records, composition,
            // repetitions and key codes that Console.ReadKey can ignore.
            // Only Num Lock, Scroll Lock and Caps Lock are harmless here.
            if ((state & ~0xe0u) != 0 || repeat != 1 || text < 32 || text > 126 ||
                (text >= 'A' && text <= 'Z')) return false;
            return key == 0 || key == 32 || (key >= 48 && key <= 57) ||
                   (key >= 65 && key <= 90) || (key >= 186 && key <= 192) ||
                   (key >= 219 && key <= 222);
        }

        private static int EditorReadyPrefix(EditorInputRecord[] records, uint count)
        {
            int keys = 0;
            for (int i = 0; i < count && keys < EditorLookaheadKeys; i++)
            {
                var record = records[i];
                if (record.Kind != 1) break;
                if (record.Down == 0)
                {
                    // A normal release can have an empty text field. Never
                    // count a release as input or skip over an Alt sequence.
                    if (i == 0 || records[i - 1].Down == 0 ||
                        record.Key != records[i - 1].Key || (record.State & 31u) != 0)
                        break;
                    continue;
                }
                if (!EditorOrdinaryKey(record.Key, record.Text, record.State, record.Repeat)) break;
                keys++;
            }
            return keys;
        }

        private static bool EditorRelease(EditorInputRecord up, EditorInputRecord down)
        {
            return up.Kind == 1 && up.Down == 0 && up.Repeat == 1 &&
                up.Key == down.Key && (up.Text == 0 || up.Text == down.Text) &&
                up.State == down.State;
        }

        private int EditorReadyCount(out EditorInputRecord head)
        {
            head = default;
            var records = _editorLookahead ?? (_editorLookahead = new EditorInputRecord[2 * EditorLookaheadKeys]);
            try
            {
                uint count;
                if (!EditorPeek(EditorInputHandle(-10), records, (uint)records.Length, out count))
                    return 0;
                var ready = EditorReadyPrefix(records, count);
                if (ready >= 4 && EditorRelease(records[1], records[0]) &&
                    _queuedKeys.Count == 1 && !_boundText[EditorAscii(_queuedKeys.Peek())])
                    head = records[0];
                return ready;
            }
            catch (DllNotFoundException) { return 0; }
            catch (EntryPointNotFoundException) { return 0; }
            catch (System.Security.SecurityException) { return 0; }
            finally { Array.Clear(records, 0, records.Length); }
        }

        private bool EditorInputAvailable(bool afterWake, ref int remaining, out EditorInputRecord head)
        {
            head = default;
            if (remaining > 0)
            {
                remaining--;
                return true;
            }
            if (!_console.KeyAvailable) return false;
            // Only after a printable key, on the single input worker, and
            // only once per bounded drain. No peeking on an empty console.
            // A paste can already be waiting when the reader is signalled.
            // Use the same hint after its first decoded character. Leave
            // nested reads, non-text keys and the original stop rules alone.
            if (remaining < 0 && _editorReadBurst &&
                Environment.OSVersion.Platform == PlatformID.Win32NT &&
                (afterWake || (_queuedKeys.Count == 1 && EditorPrintable(_queuedKeys.Peek()))) &&
                _console is Internal.VirtualTerminal && Internal.VirtualTerminal.EditorReadsConsole &&
                !_charMap.InEscapeSequence)
            {
                remaining = Math.Max(0, EditorReadyCount(out head) - 1);
            }
            return true;
        }

        // The first down was seen by Peek and must have just been consumed
        // by the normal Console.ReadKey. A cached repeat would leave that
        // down at the front. Require its matching release before taking any
        // more input, then stop at the first incomplete or non-text pair.
        private static int EditorPairCount(EditorInputRecord head, ConsoleKeyInfo actual,
                                           EditorInputRecord[] records, uint count, bool[] bound)
        {
            if (count < 3 || head.Kind != 1 || head.Down == 0 ||
                !EditorOrdinaryKey(head.Key, head.Text, head.State, head.Repeat) ||
                actual.Modifiers != 0 || (ushort)actual.Key != head.Key || actual.KeyChar != head.Text ||
                bound[head.Text] || !EditorRelease(records[0], head)) return 0;
            int pairs = 0;
            for (int i = 1; i + 1 < count; i += 2)
            {
                var down = records[i];
                if (down.Kind != 1 || down.Down == 0 ||
                    !EditorOrdinaryKey(down.Key, down.Text, down.State, down.Repeat) ||
                    bound[down.Text] || !EditorRelease(records[i + 1], down)) break;
                pairs++;
            }
            return pairs;
        }

        // Both pinned PSKeyInfo implementations reduce ordinary unmodified
        // ASCII text to its character (or "Spacebar"). Build the entire
        // fixed set from synthetic values, never from an input record.
        // PSKeyInfo has no mutators and ConsoleKeyInfo is a value type.
        private static class EditorTextKeys
        {
            internal static readonly PSKeyInfo[] Keys = new PSKeyInfo[127];
            internal static readonly ConsoleKeyInfo[] Resolved = new ConsoleKeyInfo[127];

            static EditorTextKeys()
            {
                for (ushort c = 32; c < Keys.Length; c++)
                {
                    if (!EditorOrdinaryKey(0, c, 0, 1)) continue;
                    var input = new ConsoleKeyInfo((char)c, 0, false, false, false);
                    Keys[c] = PSKeyInfo.FromConsoleKeyInfo(input);
                    Resolved[c] = Keys[c].AsConsoleKeyInfo();
                }
            }
        }

        private static PSKeyInfo EditorMapKey(ConsoleKeyInfo input, bool[] bound)
        {
            if (bound != null && input.Modifiers == 0 &&
                EditorOrdinaryKey((ushort)input.Key, input.KeyChar, 0, 1) && !bound[input.KeyChar])
                return EditorTextKeys.Keys[input.KeyChar];
            return PSKeyInfo.FromConsoleKeyInfo(input);
        }

        private static ConsoleKeyInfo EditorResolveKey(PSKeyInfo key, bool[] bound)
        {
            if (bound != null)
            {
                int c = EditorAscii(key);
                // A modifier or AltGr can produce the same normalized
                // spelling. Only reuse objects from our own fixed table.
                if (c != 0 && !bound[c] && ReferenceEquals(key, EditorTextKeys.Keys[c]))
                    return EditorTextKeys.Resolved[c];
            }
            return key.AsConsoleKeyInfo();
        }

        private bool EditorQueueKey(ConsoleKeyInfo input, bool afterWake)
        {
            // Keep the original character map, including its handling of
            // incomplete escape sequences, and drain it after every key.
            _charMap.ProcessKey(input);
            bool stop = false;
            while (_charMap.KeyAvailable)
            {
                var key = EditorMapKey(_charMap.ReadKey(), _editorReadBurst ? _boundText : null);
                _lastNKeys.Enqueue(key);
                _queuedKeys.Enqueue(key);
                if (_editorTraceEnabled && _queuedKeys.Count == 1)
                    _editorDecodedQpc = Stopwatch.GetTimestamp();
                if (afterWake && !EditorPrintable(key)) stop = true;
            }
            return stop;
        }

        // Peek and Read are separate calls. If the console changes between
        // them never manufacture keys from the peek. Preserve actual input,
        // including modifier state, repeats and Alt-numpad release text.
        private static ConsoleKeyInfo? EditorRecordKey(EditorInputRecord r)
        {
            if (r.Kind != 1) return null;
            int key = r.Key;
            bool alt = (r.State & 3) != 0;
            if (r.Down == 0)
            {
                if (key != 0x12 || r.Text == 0) return null;
            }
            else
            {
                if (((key >= 0x10 && key <= 0x12) || key == 0x14 || key == 0x90 || key == 0x91) &&
                    (r.Text == 0 || Environment.Version.Major != 4))
                    return null;
                if (alt && ((key >= 0x60 && key <= 0x69) ||
                    (((r.State & 0x100) == 0 || Environment.Version.Major == 4) &&
                        (key == 0x0c || key == 0x2d || (key >= 0x21 && key <= 0x28)))))
                    return null;
            }
            return new ConsoleKeyInfo((char)r.Text, (ConsoleKey)(key <= 255 ? key : 0),
                (r.State & 16) != 0, alt, (r.State & 12) != 0);
        }

        private bool EditorReadPairs(EditorInputRecord head, ConsoleKeyInfo current, bool afterWake,
                                     ref int remaining)
        {
            // Do not extend the original prefix with newly arrived input.
            int limit = remaining;
            remaining = 0;
            if (_charMap.InEscapeSequence || _cancelReadCancellationToken.IsCancellationRequested ||
                _readkeyStopwatch.ElapsedMilliseconds > 2) return false;
            var records = _editorLookahead;
            uint read;
            try
            {
                try
                {
                    var handle = EditorInputHandle(-10);
                    uint count;
                    if (!EditorPeek(handle, records, (uint)records.Length, out count)) return false;
                    int pairs = EditorPairCount(head, current, records, Math.Min(count, (uint)(1 + 2 * limit)), _boundText);
                    // The verified head was read natively. Transfer at most
                    // the other 63 keys, inside the original time budget.
                    if (pairs < 3 || !_editorReadBurst || _cancelReadCancellationToken.IsCancellationRequested ||
                        _closingWaitHandle.WaitOne(0) || _readkeyStopwatch.ElapsedMilliseconds > 2 ||
                        !EditorRead(handle, records, (uint)(1 + 2 * pairs), out read))
                        return false;
                }
                catch (DllNotFoundException) { return false; }
                catch (EntryPointNotFoundException) { return false; }
                catch (System.Security.SecurityException) { return false; }
                bool stop = false;
                for (int i = 0; i < read; i++)
                {
                    var key = EditorRecordKey(records[i]);
                    if (!key.HasValue) continue;
                    int repeat = Math.Max(1, (int)records[i].Repeat);
                    for (int n = 0; n < repeat; n++) stop |= EditorQueueKey(key.Value, afterWake);
                }
                return stop;
            }
            finally { Array.Clear(records, 0, records.Length); }
        }

        private bool EditorCanDequeue()
        {
            var registration = _editorIntegration;
            if (registration == null || !registration.Active || _queuedKeys.Count == 0
                || _cancelReadCancellationToken.IsCancellationRequested
                || _closingWaitHandle.WaitOne(0)) return false;

            // Keep one plain key in the queue across the worker handoff. This
            // lets dispatch see the next key before painting an intermediate
            // edit. ReadOneOrMoreKeys cannot enter its blocking branch with
            // this key present. If no input remains it comes straight back.
            return !_editorRefillPending || _queuedKeys.Count != 1
                || !EditorCanReadBurst() || !EditorPlainText(_queuedKeys.Peek());
        }

        private void EditorRefresh()
        {
            var registration = _editorIntegration;
            if (registration != null && registration.Active && !InViCommandMode())
                EditorCall(registration, registration.Refresh);
        }

        private void EditorBeforeEvent(bool safePoint)
        {
            var registration = _editorIntegration;
            if (safePoint && registration != null && registration.Active)
                EditorCall(registration, registration.Before);
        }

        private bool _editorDeferTextRender;
        private long _editorBurstStart;

        private bool EditorInTextBurst()
        {
            return _editorReadBurst && _editorBurstStart != 0 &&
                Stopwatch.GetTimestamp() - _editorBurstStart < Stopwatch.Frequency / 20;
        }

        // Set on the editor thread immediately before signalling the reader.
        // The reader may collect a burst, but never inspects user bindings or
        // touches editor state. Dispatch and undo still run one key at a time.
        private volatile bool _editorReadBurst;

        // Snapshot bindings on the editor thread before signalling the worker.
        // Slot zero also excludes non-ASCII or non-printable wakeup keys.
        private bool[] _boundText;

        private static int EditorAscii(PSKeyInfo key)
        {
            if (!EditorPrintable(key)) return 0;
            string name = key.KeyStr;
            if (name == "Spacebar") return 32;
            return name[0] <= 126 ? (int)name[0] : 0;
        }

        private bool EditorStartBurst()
        {
            if (!EditorCanReadBurst()) return false;
            if (Environment.OSVersion.Platform == PlatformID.Win32NT)
            {
                // Initialize on the editor thread, outside the bounded read.
                if (_boundText == null) _boundText = new bool[EditorTextKeys.Keys.Length];
                else Array.Clear(_boundText, 0, _boundText.Length);
                _boundText[0] = true;
                foreach (var key in _dispatchTable.Keys)
                    _boundText[EditorAscii(key)] = true;
            }
            return true;
        }

        private bool EditorCanReadBurst()
        {
            var registration = _editorIntegration;
            return registration != null && registration.Active && registration.BatchText
                && registration.QueuedBefore != null && _options.EditMode != EditMode.Vi
                && _visualSelectionCommandCount == 0;
        }

        private static bool EditorPrintable(PSKeyInfo key)
        {
            // On both pinned editors KeyStr is already the normalized chord.
            // Converting it back allocates a ConsoleKeyInfo[] even for one
            // letter. The reader only needs to decide whether to keep draining.
            // Leave the actual conversion and dispatch to the editor thread.
            if (key.Shift || key.Control || key.Alt) return false;
            var name = key.KeyStr;
            if (name.Length != 1) return name == "Spacebar";
            char c = name[0];
            // ConsoleKeyChordConverter also infers Shift for a capital
            // letter (including Caps Lock with no physical modifier).
            return !(c >= 'A' && c <= 'Z') && !char.IsControl(c) && !char.IsSurrogate(c);
        }

        private bool EditorPlainText(PSKeyInfo key)
        {
            return EditorPrintable(key) && !_dispatchTable.ContainsKey(key);
        }

        private bool EditorCanDeferText(EditorRegistration registration, PSKeyInfo key)
        {
            return registration != null && registration.Active
                && registration.BatchText && _queuedKeys.Count != 0 && !InViCommandMode()
                && _visualSelectionCommandCount == 0 && EditorPlainText(key)
                && EditorPlainText(_queuedKeys.Peek());
        }

        private bool EditorDeletesSelection(PSKeyInfo key)
        {
            if (_visualSelectionCommandCount == 0 || _buffer.Length == 0 ||
                _editGroupStart != -1 || !EditorCanBatchPaint()) return false;
            GetRegion(out var start, out var length);
            if (start != 0 || length != _buffer.Length) return false;
            KeyHandler handler;
            return _dispatchTable.TryGetValue(key, out handler) && handler.ScriptBlock == null &&
                (handler.Action == BackwardDeleteChar || handler.Action == DeleteChar);
        }

        private void EditorDispatchKey(PSKeyInfo key, ConsoleKeyInfo? resolvedKey)
        {
            // The read worker is parked until the next ReadKey. Peek only
            // while dispatching on the outer input loop's owning thread.
            // Keep all individual SelfInsert calls and their undo records.
            _editorDeferTextRender = EditorCanDeferText(_editorIntegration, key);
            // A paste after idle would paint both the first and last keys.
            // When another ordinary key is already buffered, start one bounded
            // interval with the first key. Do not reset the real paint clock:
            // the final render must still check for a resize while idle.
            if (!_editorDeferTextRender || !_waitingToRender)
                _editorBurstStart = _editorDeferTextRender && _editorReadBurst &&
                    Environment.OSVersion.Platform == PlatformID.Win32NT &&
                    _lastRenderTime.ElapsedMilliseconds >= 50 ? Stopwatch.GetTimestamp() : 0;
            var beforeDelete = EditorDeletesSelection(key) ? _previousRender : null;
            try { ProcessOneKey(key, _dispatchTable, ignoreIfNoAction: false, arg: null, resolvedKey: resolvedKey); }
            finally { _editorDeferTextRender = false; }
            // A built-in deletion that already painted an empty line also
            // cleared its highlight. Let InputLoop repaint deferred frames.
            if (beforeDelete != null && !ReferenceEquals(beforeDelete, _previousRender) &&
                _buffer.Length == 0 && _current == 0 && !_waitingToRender)
            {
                _visualSelectionCommandCount = 0;
            }
        }

        private bool EditorProcessKey(PSKeyInfo key, out ConsoleKeyInfo? resolvedKey)
        {
            resolvedKey = null;
            if (_editorTraceEnabled)
            {
                _editorTracePoints[2] = Stopwatch.GetTimestamp();
                _editorFirstDecodedQpc = _editorDecodedQpc;
                _editorFirstDrainQpc = _editorDrainQpc;
                _editorDecodedQpc = _editorDrainQpc = 0;
            }
            var registration = _editorIntegration;
            if (registration == null || !registration.Active) return false;
            var queued = registration.QueuedBefore != null &&
                (_lastRenderTime.ElapsedMilliseconds < 50 || (_waitingToRender && EditorInTextBurst()))
                && EditorCanDeferText(registration, key);
            EditorCall(registration, queued ? registration.QueuedBefore : registration.Before);
            if (_editorIntegration != registration || registration.Key == null || InViCommandMode()) {
                if (_editorTraceEnabled) _editorTracePoints[3] = Stopwatch.GetTimestamp();
                return false;
            }
            KeyHandler handler;
            _dispatchTable.TryGetValue(key, out handler);
            bool builtin = handler == null || (handler.ScriptBlock == null &&
                handler.Action.Target == null && handler.Action.Method.DeclaringType == typeof(PSConsoleReadLine));
            // Always look up the live handler first. Share only the resolved
            // value with this iteration's dispatch, never a binding or action.
            bool consumed = false;
            try
            {
                var converted = EditorResolveKey(key, _editorReadBurst && handler == null ? _boundText : null);
                consumed = registration.Key(converted, handler == null ? null : (object)handler.Action, builtin);
                if (!consumed) resolvedKey = converted;
            }
            catch (Exception error) { EditorFault(registration, error); }
            if (_editorTraceEnabled) _editorTracePoints[3] = Stopwatch.GetTimestamp();
            return consumed;
        }

        private void EditorAfterKey()
        {
            if (_editorTraceEnabled) _editorTracePoints[4] = Stopwatch.GetTimestamp();
            var registration = _editorIntegration;
            if (registration != null && registration.Active && !_inputAccepted &&
                _queuedKeys.Count == 0 && !InViCommandMode())
            {
                // A text burst can end with movement rather than insertion.
                // MoveCursor updates the buffer offset without repainting when
                // PSReadLine deferred a frame. Finish that frame before the
                // menu takes its cursor anchor, even when no more keys arrive.
                if (_waitingToRender) Render();
                EditorCall(registration, registration.After);
            }
        }
    }
}
