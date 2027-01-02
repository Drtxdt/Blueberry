// Built against CLR 4 at build time. No reference to a particular PSReadLine
// assembly: all editing operations use the loaded module's public APIs.
using System;
using System.Collections;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Security.Cryptography;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

namespace Blueberry.Direct {
    // Loaded by the managed module manifest, including in a shell which
    // never attaches Blueberry. Keep the generation pinned through Remove-Module.
    public static class EditorLease {
        static readonly Dictionary<string, FileStream> leases =
            new Dictionary<string, FileStream>(StringComparer.OrdinalIgnoreCase);
        public static void Acquire(string directory) {
            string path=Path.Combine(directory,"blueberry-module.use");
            lock(leases) {
                if(!leases.ContainsKey(path))
                    leases.Add(path,File.Open(path,FileMode.Open,FileAccess.Read,FileShare.Read));
            }
        }
    }

    public static class Bridge {
        delegate void BufferState(out string line, out int cursor);
        delegate void Register(string[] keys, Action<ConsoleKeyInfo?, object> handler, string brief, string description);
        delegate void ReplaceText(int start, int length, string text, Action<ConsoleKeyInfo?, object> instigator, object argument);
        static Type api;
        static System.Threading.Tasks.Task<KeyValuePair<Type,string>> preparedIdentity;
        static string shellVersionText;
        static int startupPreparation, startupPreparationReported, startupPreparationCount;
        static int editorPreparation, editorPreparationReported, editorPrepared, editorFailed;
        static int desktopInputPrepared;
        static long desktopInputTicks;
        static int desktopColorPrepared;
        static long desktopColorTicks, desktopKeyTableTicks;
        static long editorStarted, editorFinished;
        static long startupPreparationStarted, startupPreparationFinished;
        static Version moduleVersion;
        static ICollection queuedInput;
        static BufferState buffer;
        static Register register;
        static ReplaceText replace;
        static NamedPipeClientStream pipe;
        static NativeOverlay nativeOverlay;
        static string terminalFallbackReason;
        static bool nativeFrameEligible;
        static readonly object writeLock = new object(), frameLock = new object();
        static readonly AutoResetEvent arrived = new AutoResetEvent(false);
        static Dictionary<string, object> pending, displayed;
        static readonly Queue<Dictionary<string, object>> reliableFrames = new Queue<Dictionary<string, object>>();
        static Dictionary<string, object> acceptingFrame;
        static long expectedUiEditRevision = -1, receivedFrameRevision = -1, receivedFrameId = -1;
        static long revision;
        static long firstKeyQpc;
        static long[] firstReadQpc;
        static bool editing, enabled;
        static volatile bool connected, negotiated;
        static IntPtr responseTimer;
        static bool waitingForFrame;
        static IDisposable editorRegistration;
        static Action requestEditorRefresh;
        static Func<long[]> editorTracePoints, editorReadTracePoints;
        static Func<int[]> editorBufferBounds;
        static Func<int,int,int[]> viewportBufferBounds;
        static Action<int,int> restoreEditorLayout;
        static bool navigationPending;
        // Automatic completion eligibility is independent of workbench/form UI.
        static bool nativeHistory, upArrowHistory=true, nativeEditPending;
        static string nativeEditBefore;
        static readonly Queue<ConsoleKeyInfo> navigationKeys = new Queue<ConsoleKeyInfo>();
        static string queriedLine;
        static int queriedCursor;
        static bool modifiedShortcuts;
        static string hubChord, refreshChord, triggerChord, searchChord, resourcesChord;
        static bool searching;
        public static bool EditorHooks { get; private set; }
        static string editorHash, editorFallbackReason;
        public static string EditorFallbackReason { get { return editorFallbackReason; } }
        static long receivedQpc;
        static readonly bool diagnostic=Environment.GetEnvironmentVariable("BLUEBERRY_DIRECT_TRACE")=="1";
        static readonly int testFrameDelay = TestFrameDelay();
        static readonly int testUiWakeDelay = TestUiWakeDelay();
        static int TestUiWakeDelay() {
            int delay;
            return diagnostic && Environment.GetEnvironmentVariable("BLUEBERRY_NO_HISTORY")=="1"
                && Int32.TryParse(Environment.GetEnvironmentVariable("BLUEBERRY_TEST_UI_WAKE_DELAY_MS"),out delay)
                && delay>=0 && delay<=1000 ? delay : 0;
        }
        static int TestFrameDelay() {
            int delay;
            return Environment.GetEnvironmentVariable("BLUEBERRY_NO_HISTORY")=="1"
                && Int32.TryParse(Environment.GetEnvironmentVariable("BLUEBERRY_TEST_FRAME_DELAY_MS"),out delay)
                && delay>=0 && delay<=100 ? delay : 0;
        }
        static int editorThread;
        static string token, directory;
        static string interaction = "completion";
        public static string DisabledReason { get; private set; }
        public static bool ServiceAvailable { get { return enabled && connected && negotiated; } }
        public static bool AutomaticMenu { get { return ServiceAvailable && EditorHooks; } }
        static bool manualActive;
        public sealed class Notifications {
            public event EventHandler FrameAvailable;
            internal void Raise() { var callback = FrameAvailable; if (callback != null) callback(this, EventArgs.Empty); }
        }
        public static readonly Notifications Events = new Notifications();
        static readonly Dictionary<string, Action<ConsoleKeyInfo?, object>> installed = new Dictionary<string, Action<ConsoleKeyInfo?, object>>(StringComparer.Ordinal);
        static readonly HashSet<Action<ConsoleKeyInfo?, object>> wrappers = new HashSet<Action<ConsoleKeyInfo?, object>>();
        static readonly List<SavedBinding> originals = new List<SavedBinding>();
        static FieldInfo singletonField, dispatchField;
        static IDictionary auditedTable;
        static HashSet<object> auditedHandlers;
        static IDictionary DispatchTable() {
            if(singletonField==null) singletonField=api.GetField("_singleton",BindingFlags.NonPublic|BindingFlags.Static);
            if(dispatchField==null) dispatchField=api.GetField("_dispatchTable",BindingFlags.NonPublic|BindingFlags.Instance);
            if(singletonField==null || dispatchField==null) throw new NotSupportedException("unverifiable PSReadLine binding layout");
            var table=dispatchField.GetValue(singletonField.GetValue(null)) as IDictionary;
            if(table==null) throw new NotSupportedException("unverifiable PSReadLine binding table");
            return table;
        }
        static void RememberBindingVersion() {
            auditedTable=DispatchTable();
            auditedHandlers=new HashSet<object>();
            foreach(object handler in auditedTable.Values) auditedHandlers.Add(handler);
        }
        static void AuditBindings() {
            var table=DispatchTable();
            // .NET Core Dictionary overwrite does not increment its mutation
            // counter. Public SetKeyHandler creates a new handler on both
            // supported versions, so verify every handler identity instead.
            // This avoids reflection/key-string allocation for owned entries.
            if(Object.ReferenceEquals(table,auditedTable) && auditedHandlers!=null && table.Count==auditedHandlers.Count) {
                bool unchanged=true;
                foreach(object handler in table.Values) if(!auditedHandlers.Contains(handler)) { unchanged=false; break; }
                if(unchanged) return;
            }
            Bindings(true); RememberBindingVersion();
        }
        class SavedBinding {
            internal string Key, Brief, Description;
            internal Action<ConsoleKeyInfo?, object> Action;
        }
        // PSReadLine's input loop compares some handlers by delegate identity.
        // Leave these alone; Begin/End clean overlays at the read-line boundary.
        static readonly HashSet<string> exempt = new HashSet<string>(new string[] {
            "DigitArgument", "CancelLine", "Abort", "CopyOrCancelLine", "Chord", "ChordFirstKey",
            "ViCommandMode", "ViInsertMode", "ViEditVisually", "StartSearch", "WhatIsKey"
        });

        static Delegate Public(string name, Type signature, params Type[] parameters) {
            MethodInfo method = api.GetMethod(name, BindingFlags.Public | BindingFlags.Static, null, parameters, null);
            if (method == null) throw new NotSupportedException("PSReadLine public API missing: " + name);
            return Delegate.CreateDelegate(signature, method);
        }
        // Public snapshots expose descriptions, not original delegates. Read only
        // the version-specific dispatch table to verify and capture the delegate.
        // Never set a private field or touch PSReadLine's private editing state.
        static List<SavedBinding> Bindings(bool audit) {
            if (moduleVersion.Major != 2) throw new NotSupportedException("unsupported PSReadLine module major version");
            IDictionary table = DispatchTable();
            var result = new List<SavedBinding>();
            FieldInfo cachedAction = null, cachedScript = null, cachedBrief = null;
            PropertyInfo cachedKeyString = null;
            FieldInfo cachedKeyField = null;
            foreach (DictionaryEntry entry in table) {
                Type keyType = entry.Key.GetType(), handlerType = entry.Value.GetType();
                if (cachedAction == null) {
                    cachedAction = handlerType.GetField("Action", BindingFlags.Public | BindingFlags.Instance);
                    cachedScript = handlerType.GetField("ScriptBlock", BindingFlags.Public | BindingFlags.Instance);
                    cachedBrief = handlerType.GetField("BriefDescription", BindingFlags.Public | BindingFlags.Instance);
                    cachedKeyString = keyType.GetProperty("KeyStr", BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance);
                    cachedKeyField = keyType.GetField("KeyStr", BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance);
                }
                FieldInfo actionField = cachedAction, scriptField = cachedScript, briefField = cachedBrief;
                var action = actionField == null ? null : actionField.GetValue(entry.Value) as Action<ConsoleKeyInfo?, object>;
                if (audit && action != null && wrappers.Contains(action)) continue;
                string key = cachedKeyString != null ? cachedKeyString.GetValue(entry.Key, null) as string : cachedKeyField == null ? null : cachedKeyField.GetValue(entry.Key) as string;
                if (String.IsNullOrEmpty(key) || action == null || scriptField == null || briefField == null)
                    throw new NotSupportedException("unverifiable key delegate");
                Action<ConsoleKeyInfo?, object> ours;
                if (audit && installed.TryGetValue(key, out ours) && action == ours) continue;
                if (audit && (scriptField.GetValue(entry.Value) != null || action.Method.DeclaringType != api || action.Target != null || (!action.Method.IsPublic && !exempt.Contains(action.Method.Name))))
                    throw new NotSupportedException("custom binding: " + key);
                string brief = briefField.GetValue(entry.Value) as string;
                result.Add(new SavedBinding { Key = key, Brief = brief, Description = "Original PSReadLine action", Action = action });
            }
            return result;
        }
        // Start the service while the shell thread configures PSReadLine.
        // Never access the runspace, register hooks or read input on this worker.
        // Dispose also covers a failed Set-PSReadLineOption or handshake.
        public sealed class ProfileStartup : IDisposable {
            readonly System.Threading.Tasks.Task<Process> launch;
            readonly string editorVersion;
            Dictionary<string, object> hello;
            bool attached;
            internal ProfileStartup(string executable, string editorVersion) {
                this.editorVersion = editorVersion;
                launch = System.Threading.Tasks.Task.Run(delegate() {
                    using (var current = Process.GetCurrentProcess()) {
                        var service = Process.Start(new ProcessStartInfo(executable) {
                            UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true,
                            Arguments = String.Format("profile-service {0} \"{1}\" {2}", current.Id, current.MainModule.FileName, editorVersion)
                        });
                        try {
                            // Drain the anonymous startup channel while PowerShell is still
                            // setting editor options. Only Attach publishes environment state.
                            var response = service.StandardOutput.ReadLineAsync();
                            if (!response.Wait(10000)) throw new TimeoutException("Blueberry service startup timed out");
                            hello = Json.Parse(response.Result ?? "") as Dictionary<string, object>;
                            if (hello == null || String.IsNullOrEmpty(Json.String(hello,"token")))
                                throw new InvalidDataException("Missing startup handshake");
                            return service;
                        } catch {
                            using(service) { if (!service.HasExited) service.Kill(); }
                            throw;
                        }
                    }
                });
            }
            public void Attach(Type readLine, object shellVersion) {
                launch.GetAwaiter().GetResult();
                string name = Json.String(hello,"pipe"), sessionToken = Json.String(hello,"token");
                Environment.SetEnvironmentVariable("BLUEBERRY_SESSION_DIR", Json.String(hello,"session"));
                Environment.SetEnvironmentVariable("BLUEBERRY_EDITOR_DLL_SHA256", Json.String(hello,"editor_sha256"));
                foreach (var key in (Dictionary<string,object>)hello["keys"])
                    Environment.SetEnvironmentVariable(key.Key, (string)key.Value);
                Initialize(readLine, name, sessionToken, shellVersion.ToString(), editorVersion);
                if (!AutomaticMenu) throw new InvalidOperationException(DisabledReason);
                PublishEnvironment();
                Environment.SetEnvironmentVariable("BLUEBERRY_ACTIVE","1");
                using(var current = Process.GetCurrentProcess())
                    Environment.SetEnvironmentVariable("BLUEBERRY_PROFILE_PID",current.Id.ToString());
                attached = true;
            }
            public void Dispose() {
                Process service;
                try { service = launch.GetAwaiter().GetResult(); } catch { return; }
                using(service) {
                    if (!attached && !service.HasExited) service.Kill();
                }
            }
        }
        public static ProfileStartup StartProfile(string executable, Version editorVersion, Type readLine) {
            if(readLine.GetProperty("EditorIntegrationVersion")==null ||
                !String.Equals(Path.GetDirectoryName(readLine.Assembly.Location),
                               Path.GetDirectoryName(typeof(Bridge).Assembly.Location),
                               StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("Expected matching managed PSReadLine and bridge. Run blueberry startup enable.");
            PrepareStartup();
            var startup = new ProfileStartup(executable, editorVersion.ToString());
            try {
                PrepareEditor(readLine);
                return startup;
            } catch {
                startup.Dispose();
                throw;
            }
        }

        // Keep version conversion, one-shot environment reads and module
        // search path restoration inside the already compiled bridge. Windows
        // PowerShell would otherwise bind each method call on its first prompt.
        public static bool NeedsOptionalSetup { get; private set; }

        public static string StartDirect(Type readLine, IDictionary versionTable, Version editorVersion) {
            long entered = diagnostic ? Stopwatch.GetTimestamp() : 0;
            Environment.SetEnvironmentVariable("BLUEBERRY_INLINE_HISTORY", null);
            Initialize(readLine, Environment.GetEnvironmentVariable("BLUEBERRY_PIPE_NAME"),
                Environment.GetEnvironmentVariable("BLUEBERRY_TOKEN"), versionTable["PSVersion"].ToString(), editorVersion.ToString());
            if (diagnostic) {
                long ready = Stopwatch.GetTimestamp();
                StartupPoint("direct_bridge_enter", entered);
                StartupPoint("direct_bridge_ready", ready);
            }
            PublishEnvironment();
            NeedsOptionalSetup = !EditorHooks || Environment.GetEnvironmentVariable("BLUEBERRY_RECORD") != null
                || Environment.GetEnvironmentVariable("BLUEBERRY_OBSERVE") != null;
            // Avoid paying for a separate PowerShell method binding to inspect
            // a process path. The script installs aliases only for named channels.
            string entry = Environment.GetEnvironmentVariable("BLUEBERRY_DEV_ENTRY");
            if(!String.IsNullOrEmpty(entry)) {
                string name=Path.GetFileNameWithoutExtension(entry);
                if(String.Equals(name,"blueberry-dev",StringComparison.OrdinalIgnoreCase)
                    || String.Equals(name,"blueberry-next",StringComparison.OrdinalIgnoreCase)) return name;
                Environment.SetEnvironmentVariable("BLUEBERRY_DEV_ENTRY",null);
            }
            return null;
        }

        static string AssemblyIdentity(Type readLine) {
            using (var hash=SHA256.Create())
            using (var dll=File.OpenRead(readLine.Assembly.Location)) {
                return BitConverter.ToString(hash.ComputeHash(dll)).Replace("-", "").ToLowerInvariant();
            }
        }

        // Desktop CLR can run type initializers during PrepareMethod. Only the
        // two pinned helper types below have runspace-independent defaults.
        // Never construct options, read the console or access the editor here.
        static void PrepareColorDefaults(Assembly editor) {
            const BindingFlags flags=BindingFlags.Public|BindingFlags.NonPublic|BindingFlags.Static|BindingFlags.Instance|BindingFlags.DeclaredOnly;
            long started=Stopwatch.GetTimestamp();
            int prepared=0;
            try {
                var options=editor.GetType("Microsoft.PowerShell.PSConsoleReadLineOptions",true);
                var colors=editor.GetType("Microsoft.PowerShell.VTColorUtils",true);
                foreach(var ctor in options.GetConstructors()) {
                    RuntimeHelpers.PrepareMethod(ctor.MethodHandle);
                    prepared++;
                }
                foreach(var method in colors.GetMethods(flags)) {
                    if(method.Name!="AsEscapeSequence") continue;
                    RuntimeHelpers.PrepareMethod(method.MethodHandle);
                    prepared++;
                }
                foreach(var method in options.GetMethods(flags)) {
                    if(method.Name!="ResetColors" && !(method.Name.StartsWith("set_",StringComparison.Ordinal)
                        && method.Name.EndsWith("Color",StringComparison.Ordinal))) continue;
                    RuntimeHelpers.PrepareMethod(method.MethodHandle);
                    prepared++;
                }
            } catch {
                // Optional compilation must never invalidate the verified DLL.
            }
            desktopColorPrepared=prepared;
            desktopColorTicks=Stopwatch.GetTimestamp()-started;
        }

        // In both pinned editors Keys contains only the default PSKeyInfo
        // constants built from characters and ConsoleKey values. It neither
        // resolves keyboard layouts nor installs bindings. The editor still
        // builds its dispatch tables and reads user options on the shell thread.
        static void PrepareKeyTable(Assembly editor) {
            long started=Stopwatch.GetTimestamp();
            try {
                var keys=editor.GetType("Microsoft.PowerShell.Keys",true);
                RuntimeHelpers.RunClassConstructor(keys.TypeHandle);
                desktopKeyTableTicks=Stopwatch.GetTimestamp()-started;
            } catch {
                // No dependency on this optional helper in the editor API.
            }
        }

        // ConsoleHost may import this temporary module before the user's
        // profile. Compile only bridge methods and verified, runspace-free
        // defaults. The actual editor and bindings are selected after profiles.
        public static void PrepareDirectModule(Type readLine) {
            if(editorPreparation!=0 || PrejitDisabled()) return;
            PrepareStartup();
            // On Core keep module initialization limited to bridge code.
            // The active editor may still change before the profile returns.
            if(Environment.Version.Major==4) PrepareIdentity(readLine);
        }

        static void PrepareIdentity(Type readLine) {
            // Bind the result to this exact type and consume it only once.
            // Keep all singleton and console initialization on the shell thread.
            if (Environment.Version.Major==4 && preparedIdentity==null) {
                preparedIdentity=System.Threading.Tasks.Task.Run(() => {
                    string hash=AssemblyIdentity(readLine);
                    if(String.Equals(hash,Environment.GetEnvironmentVariable("BLUEBERRY_EDITOR_DLL_SHA256"),StringComparison.OrdinalIgnoreCase)
                        && !PrejitDisabled()) {
                        PrepareColorDefaults(readLine.Assembly);
                        PrepareKeyTable(readLine.Assembly);
                    }
                    return new KeyValuePair<Type,string>(readLine,hash);
                });
            }
        }

        public static void PrepareDirectEditor(Type readLine) {
            PrepareIdentity(readLine);
            PrepareEditor(readLine);
        }

        public static void Initialize(Type readLine, string pipeName, string sessionToken, string shellVersion, string loadedModuleVersion) {
            shellVersionText = shellVersion;
            long initialization=Stopwatch.GetTimestamp(), snapshotTicks=0, registrationTicks=0;
            api = readLine; token = sessionToken; moduleVersion=Version.Parse(loadedModuleVersion);
            var hooks = api.GetProperty("EditorIntegrationVersion", BindingFlags.Public | BindingFlags.Static);
            EditorHooks = hooks != null && (int)hooks.GetValue(null, null) == 1;
            try {
                var work=Interlocked.Exchange(ref preparedIdentity, null);
                editorHash=work!=null && work.Result.Key==api ? work.Result.Value : AssemblyIdentity(api);
            }
            catch { editorHash=null; EditorHooks=false; editorFallbackReason="cannot verify loaded editor assembly"; }
            if(EditorHooks && !String.Equals(editorHash,Environment.GetEnvironmentVariable("BLUEBERRY_EDITOR_DLL_SHA256"),StringComparison.OrdinalIgnoreCase)) {
                EditorHooks=false; editorFallbackReason="private editor identity mismatch";
            } else if(!EditorHooks && editorFallbackReason==null) editorFallbackReason="loaded PSReadLine has no editor integration v1";
            if(EditorHooks) PrepareEditor(api);
            buffer = (BufferState)Public("GetBufferState", typeof(BufferState), typeof(string).MakeByRefType(), typeof(int).MakeByRefType());
            replace = (ReplaceText)Public("Replace", typeof(ReplaceText), typeof(int), typeof(int), typeof(string), typeof(Action<ConsoleKeyInfo?, object>), typeof(object));
            try {
                if (EditorHooks) {
                    hubChord = Environment.GetEnvironmentVariable("BLUEBERRY_PUBLIC_KEY_HUB") ?? "Ctrl+Alt+p";
                    refreshChord = Environment.GetEnvironmentVariable("BLUEBERRY_PUBLIC_KEY_REFRESH") ?? "Ctrl+Alt+c";
                    triggerChord = Environment.GetEnvironmentVariable("BLUEBERRY_PUBLIC_KEY_TRIGGER") ?? "Ctrl+Space";
                    searchChord = Environment.GetEnvironmentVariable("BLUEBERRY_PUBLIC_KEY_SEARCH") ?? "Ctrl+Alt+f";
                    resourcesChord = Environment.GetEnvironmentVariable("BLUEBERRY_PUBLIC_KEY_RESOURCES") ?? "Ctrl+Alt+d";
                    requestEditorRefresh = (Action)Public("RequestEditorRefresh", typeof(Action));
                    if (api.GetMethod("GetEditorBufferBoundsForViewport") != null)
                        viewportBufferBounds = (Func<int,int,int[]>)Public("GetEditorBufferBoundsForViewport",
                            typeof(Func<int,int,int[]>), typeof(int), typeof(int));
                    else if (api.GetMethod("GetEditorBufferBounds") != null)
                        editorBufferBounds = (Func<int[]>)Public("GetEditorBufferBounds", typeof(Func<int[]>));
                    if (api.GetMethod("RestoreEditorLayout") != null)
                        restoreEditorLayout = (Action<int,int>)Public("RestoreEditorLayout", typeof(Action<int,int>),typeof(int),typeof(int));
                    if (diagnostic) {
                        editorTracePoints=(Func<long[]>)Public("GetEditorTracePoints",typeof(Func<long[]>));
                        if (api.GetMethod("GetEditorReadTracePoints")!=null)
                            editorReadTracePoints=(Func<long[]>)Public("GetEditorReadTracePoints",typeof(Func<long[]>));
                    }
                    editorRegistration = (IDisposable)api.GetMethod("RegisterEditorIntegration").Invoke(null, new object[] {
                        1, (Action<string,string>)Begin, (Action)delegate { ConfirmNativeEdit(); Clear(forKey:true); },
                        (Func<ConsoleKeyInfo?,object,bool,bool>)EditorKey,
                        (Action)delegate { ConfirmNativeEdit(); if (editing && AutomaticMenu && !nativeHistory) Query("query"); },
                        (Action)delegate { Refresh(); }, (Action)End, (Action<string>)Disable
                    });
                    // An ordinary character may itself be a Blueberry shortcut.
                    // Only opt in when every shortcut requires a modifier.
                    var batch = api.GetMethod("EnableQueuedTextRendering");
                    modifiedShortcuts = Array.TrueForAll(new[] {hubChord, refreshChord, triggerChord, searchChord, resourcesChord},
                        chord => chord.IndexOf('+') >= 0);
                    if (batch != null && modifiedShortcuts) {
                        batch.Invoke(null, new object[] {editorRegistration});
                        var queued = api.GetMethod("SetQueuedTextBefore");
                        if (queued != null) queued.Invoke(null, new object[] {editorRegistration, (Action)BeforeQueuedText});
                    }
                    enabled = true;
                } else {
                    InitializeLegacy(initialization, out snapshotTicks, out registrationTicks);
                }
            } catch (Exception error) {
                Disable(error.GetBaseException().Message);
            }
            pipe = new NamedPipeClientStream(".", pipeName, PipeDirection.InOut, PipeOptions.Asynchronous);
            pipe.Connect(5000); connected = true;
            // Only the companion's dedicated profile opts into this internal
            // interface. An environment hint alone is never proof of support.
            if(Environment.GetEnvironmentVariable("BLUEBERRY_NATIVE_OVERLAY")=="4"
                && !String.Equals(Environment.GetEnvironmentVariable("TERM_PROGRAM"),"vscode",StringComparison.OrdinalIgnoreCase)) {
                try {
                    nativeOverlay=new NativeOverlay();
                    if(!nativeOverlay.Connect()) throw new NotSupportedException(nativeOverlay.Error);
                } catch(Exception error) {
                    if(nativeOverlay!=null) { nativeOverlay.Dispose(); nativeOverlay=null; }
                    terminalFallbackReason="companion Terminal unavailable: "+error.GetBaseException().Message;
                }
            }
            new Thread(ReadFrames) { IsBackground = true, Name = "Blueberry frame receiver" }.Start();
            Send(new Dictionary<string, object> {
                {"event", "hello"}, {"protocol", 1}, {"host_mode", "direct"}, {"transport", "pipe"},
                {"automatic_menu", enabled && EditorHooks}, {"disabled_reason", DisabledReason},
                {"psreadline", moduleVersion.ToString()},
                {"editor_mode", EditorHooks ? "editor_hooks_v1" : "legacy"},
                {"editor_patch", EditorHooks ? (string)api.GetProperty("EditorIntegrationPatch").GetValue(null, null) : null},
                {"editor_dll_sha256", editorHash}, {"editor_fallback_reason", editorFallbackReason},
                {"shell_version", shellVersion},
                {"terminal_connected", nativeOverlay!=null && nativeOverlay.IsConnected}, {"terminal_fallback_reason",terminalFallbackReason},
                {"terminal_restore", nativeOverlay!=null ? "native_overlay_v4" : "reserved_below_input"},
                {"capabilities", new object[] {"revision", "frame_identity", "accept_identity", "utf16_edit"}}
            });
            long handshakeDeadline=Stopwatch.GetTimestamp()+Stopwatch.Frequency*5;
            while(connected && !negotiated && Stopwatch.GetTimestamp()<handshakeDeadline) arrived.WaitOne(10);
            if(!negotiated) Disable("direct protocol capabilities were not acknowledged");
            if(EditorHooks && desktopColorTicks!=0)
                TraceStage("direct_desktop_color_jit",desktopColorTicks,desktopColorPrepared);
            if(EditorHooks && desktopKeyTableTicks!=0)
                TraceStage("direct_desktop_key_table",desktopKeyTableTicks,1);
            ReportStartupPreparation();
            ReportEditorPreparation();
            TraceStage("direct_binding_snapshot",snapshotTicks,originals.Count);
            TraceStage("direct_binding_registration",registrationTicks,installed.Count);
            TraceStage("direct_bridge_initialization",Stopwatch.GetTimestamp()-initialization,installed.Count);
        }
        static void InitializeLegacy(long initialization, out long snapshotTicks, out long registrationTicks) {
            register = (Register)Public("SetKeyHandler", typeof(Register), typeof(string[]), typeof(Action<ConsoleKeyInfo?, object>), typeof(string), typeof(string));
            // Capture only to detect occupied shortcut keys. Custom user delegates
            // are valid in manual mode and ordinary editing is never wrapped.
            originals.AddRange(Bindings(false));
            snapshotTicks=Stopwatch.GetTimestamp()-initialization;
            long started=Stopwatch.GetTimestamp();
            RegisterManual("TRIGGER", "Ctrl+Spacebar", "query");
            RegisterManual("HUB", "Ctrl+Alt+p", "hub");
            RegisterManual("SEARCH", "Ctrl+Alt+f", "hub");
            enabled=true;
            DisabledReason="unmatched PSReadLine: manual shortcuts only; automatic completion requires a supported private editor";
            registrationTicks=Stopwatch.GetTimestamp()-started;
        }
        static void RegisterManual(string setting, string fallback, string operation) {
            string chord=Environment.GetEnvironmentVariable("BLUEBERRY_PUBLIC_KEY_"+setting) ?? fallback;
            if(String.IsNullOrEmpty(chord)) return;
            if(chord.EndsWith("+Space",StringComparison.OrdinalIgnoreCase)) chord += "bar";
            foreach(var binding in originals)
                if(String.Equals(binding.Key,chord,StringComparison.OrdinalIgnoreCase)
                    && !(setting=="TRIGGER" && binding.Action.Method.DeclaringType==api
                        && (binding.Action.Method.Name=="MenuComplete" || binding.Action.Method.Name=="Complete"))) return;
            Action<ConsoleKeyInfo?,object> handler=delegate(ConsoleKeyInfo? key,object arg) { ManualInteraction(operation); };
            register(new string[]{chord},handler,"BlueberryManual","Open Blueberry manually");
            wrappers.Add(handler);
            installed[chord]=handler;
        }
        static void ManualInteraction(string operation) {
            if(!editing || !ServiceAvailable) return;
            manualActive=true;
            try {
                interaction=operation=="hub" ? "hub" : "completion";
                Query(operation);
                while(manualActive && editing && ServiceAvailable) {
                    Refresh();
                    if(!manualActive) break;
                    if(!Console.KeyAvailable) { arrived.WaitOne(16); continue; }
                    var key=Console.ReadKey(true);
                    if(key.Key==ConsoleKey.Escape || (key.Key==ConsoleKey.C && (key.Modifiers & ConsoleModifiers.Control)!=0)) break;
                    if(interaction!="completion") { SendKey(key); continue; }
                    if(displayed==null || String.IsNullOrEmpty(Json.String(displayed,"candidate_id"))) {
                        manualActive=false; Clear(true); displayed=null; ResetNavigation();
                        string chord=((key.Modifiers & ConsoleModifiers.Control)!=0 ? "Ctrl+" : "")
                            + ((key.Modifiers & ConsoleModifiers.Alt)!=0 ? "Alt+" : "")
                            + ((key.Modifiers & ConsoleModifiers.Shift)!=0 ? "Shift+" : "") + key.Key;
                        foreach(var binding in originals) {
                            if(String.Equals(binding.Key,chord,StringComparison.OrdinalIgnoreCase)) { binding.Action(key,null); return; }
                        }
                        string action=key.Key==ConsoleKey.Tab ? "Complete" : key.Key==ConsoleKey.Enter ? "AcceptLine" : key.Key==ConsoleKey.UpArrow ? "PreviousHistory" : key.Key==ConsoleKey.DownArrow ? "NextHistory" : "SelfInsert";
                        var method=api.GetMethod(action,new Type[]{typeof(ConsoleKeyInfo?),typeof(object)});
                        if(method!=null) method.Invoke(null,new object[]{key,null});
                        return;
                    }
                    if(StartFilter(key)) continue;
                    if(key.Key==ConsoleKey.Tab || key.Key==ConsoleKey.Enter) { AcceptAfterNavigation(); break; }
                    if(key.Key==ConsoleKey.UpArrow || key.Key==ConsoleKey.DownArrow || key.Key==ConsoleKey.F1) { Navigate(key); continue; }
                    // Completion mode is selection-only. Text editing remains
                    // PSReadLine's responsibility outside this explicit dialog.
                }
            } finally {
                manualActive=false; Clear(true); displayed=null; interaction="completion"; Query("cancel");
            }
        }
        public static void PublishEnvironment() {
            string root=Environment.GetEnvironmentVariable("BLUEBERRY_EDITOR_MODULE_ROOT");
            if(!String.IsNullOrEmpty(root)) {
                var paths=new List<string>();
                foreach(string path in (Environment.GetEnvironmentVariable("PSModulePath") ?? "").Split(';'))
                    if(!String.Equals(path,root,StringComparison.OrdinalIgnoreCase)) paths.Add(path);
                Environment.SetEnvironmentVariable("PSModulePath",String.Join(";",paths.ToArray()));
            }
            Environment.SetEnvironmentVariable("BLUEBERRY_HOST_MODE","direct");
            Environment.SetEnvironmentVariable("BLUEBERRY_TRANSPORT_ACTUAL","pipe");
            Environment.SetEnvironmentVariable("BLUEBERRY_AUTOMATIC_MENU",AutomaticMenu ? "true" : "false");
            Environment.SetEnvironmentVariable("BLUEBERRY_AUTOMATIC_MENU_DISABLED_REASON",DisabledReason);
        }
        static bool PrejitDisabled() {
            return Environment.GetEnvironmentVariable("BLUEBERRY_NO_HISTORY")=="1" && Environment.GetEnvironmentVariable("BLUEBERRY_TEST_DISABLE_PREJIT")=="1";
        }
        public static void PrepareStartup() {
            if(PrejitDisabled()) return;
            if(Interlocked.Exchange(ref startupPreparation,1)!=0) return;
            // Bridge-only preparation can overlap module/options initialization.
            // It has no reference to the editor type and cannot initialize that
            // type on this worker. PrepareEditor follows module selection.
            new Thread(delegate() {
                startupPreparationStarted=Stopwatch.GetTimestamp(); int prepared=0;
                foreach(string name in new string[]{"Initialize","Public","Send","ReadFrames","PublishEnvironment","StartDirect","Begin","Clear","EditorKey","Query","AddGeometry","PrepareFrame","MeasureBuffer","StartCommands","ConfirmNativeEdit","Refresh","Paint","PlainInputOnly","BeforeQueuedText","StartFilter","ResetNavigation","PrepareEditor","ReportEditorPreparation"}) {
                    try { RuntimeHelpers.PrepareMethod(typeof(Bridge).GetMethod(name,BindingFlags.Public|BindingFlags.NonPublic|BindingFlags.Static).MethodHandle); prepared++; } catch { }
                }
                foreach(string name in new string[]{"Frame","AppendText","AppendValue","Parse"}) {
                    try { RuntimeHelpers.PrepareMethod(typeof(Json).GetMethod(name,BindingFlags.Public|BindingFlags.NonPublic|BindingFlags.Static).MethodHandle); prepared++; } catch { }
                }
                var parser=typeof(Json).GetNestedType("Parser",BindingFlags.NonPublic);
                foreach(MethodInfo method in parser.GetMethods(BindingFlags.Public|BindingFlags.NonPublic|BindingFlags.Instance|BindingFlags.DeclaredOnly)) {
                    try { RuntimeHelpers.PrepareMethod(method.MethodHandle); prepared++; } catch { }
                }
                startupPreparationCount=prepared;
                Volatile.Write(ref startupPreparationFinished,Stopwatch.GetTimestamp());
                ReportStartupPreparation();
            }) { IsBackground=true, Name="Blueberry bridge compilation" }.Start();
        }
        static void ReportStartupPreparation() {
            long finished=Volatile.Read(ref startupPreparationFinished);
            if(!diagnostic || !negotiated || finished==0 || Interlocked.Exchange(ref startupPreparationReported,1)!=0) return;
            StartupPoint("direct_bridge_jit_started",startupPreparationStarted);
            StartupPoint("direct_bridge_jit_finished",finished);
            TraceStage("direct_bridge_jit",finished-startupPreparationStarted,startupPreparationCount);
        }
        // Only the two pinned Desktop editors need this additional preparation.
        // Resolve each unique helper on its declaring type. A future missing
        // method must remain nonfatal and show up as a failed preparation.
        static void PrepareInput(Type type, ref int prepared, ref int failed, params string[] names) {
            const BindingFlags flags=BindingFlags.Public|BindingFlags.NonPublic|BindingFlags.Static|BindingFlags.Instance|BindingFlags.DeclaredOnly;
            foreach(string name in names) {
                try {
                    var method=type==null ? null : type.GetMethod(name,flags);
                    if(method==null || method.ContainsGenericParameters || method.IsAbstract) { failed++; continue; }
                    RuntimeHelpers.PrepareMethod(method.MethodHandle);
                    prepared++;
                } catch { failed++; }
            }
        }
        public static void PrepareEditor(Type readLine) {
            if(PrejitDisabled()) return;
            const BindingFlags flags=BindingFlags.Public|BindingFlags.NonPublic|BindingFlags.Static|BindingFlags.Instance|BindingFlags.DeclaredOnly;
            if(readLine.GetProperty("EditorIntegrationVersion",flags)==null) return;
            if(Interlocked.Exchange(ref editorPreparation,1)!=0) return;
            // Desktop CLR PrepareMethod can run a declaring type's static
            // constructor, even for instance methods. PSConsoleReadLine opens
            // the current runspace in its constructor. Initialize it here on
            // the shell thread before the compiler can race the first cmdlet.
            bool desktop=Environment.Version.Major==4;
            if(desktop)
                RuntimeHelpers.RunClassConstructor(readLine.TypeHandle);
            new Thread(delegate() {
                editorStarted=Stopwatch.GetTimestamp();
                int prepared=0, failed=0;
                try {
                    var methods=readLine.GetMethods(flags);
                    foreach(string name in new string[]{"ReadLine","Initialize","DelayedOneTimeInitialize","InputLoop","ReadKey","ReadLineWithEditorIntegration","Render","ForceRender","ReallyRender","GenerateRender","Insert","SelfInsert","ProcessOneKey","EditorProcessKey","EditorDispatchKey","EditorAfterKey","EditorCall","EditorWaitHandles","EditorCanDequeue","EditorInputAvailable","EditorReadyCount","EditorReadyPrefix","EditorOrdinaryKey",
                        "EditorStartBurst","EditorAscii","EditorQueueKey","EditorReadPairs","EditorRelease","EditorPairCount","EditorRecordKey",
                        "EditorPlainText","EditorCanDeferText","ReadKeyThreadProc","ReadOneOrMoreKeys","GetEditorBufferBoundsForViewport","ConvertOffsetToPointForWidth","ConvertOffsetToPoint","CalculateWhereAndWhatToRender","GetTokenColor","RecomputeInitialCoords","GetBufferState","GetRegion","MoveCursor"}) {
                        foreach(MethodInfo method in methods) {
                            if(method.Name!=name || method.ContainsGenericParameters || method.IsAbstract) continue;
                            try { RuntimeHelpers.PrepareMethod(method.MethodHandle); prepared++; } catch { failed++; }
                        }
                    }
                    if(desktop) {
                        // PlatformWindows is in the global namespace in both
                        // versions. CoreCLR showed a higher startup cost when
                        // preparing these helpers, so keep its original list.
                        long started=Stopwatch.GetTimestamp();
                        int previous=prepared;
                        PrepareInput(readLine,ref prepared,ref failed,
                            "EditorCanReadBurst","EditorPrintable","ReadAvailableKeys","SaveEditItem");
                        PrepareInput(readLine.Assembly.GetType("PlatformWindows"),ref prepared,ref failed,
                            "Init","SetOurInputMode");
                        PrepareInput(readLine.Assembly.GetType("Microsoft.PowerShell.PSKeyInfo"),ref prepared,ref failed,
                            "KeyInfoAsString","FromConsoleKeyInfo");
                        // The first arrow reaches both methods for the first
                        // time, even after the user has typed several queries.
                        PrepareInput(typeof(Bridge),ref prepared,ref failed,
                            "PumpCommands","Navigate","SendKey");
                        desktopInputPrepared=prepared-previous;
                        desktopInputTicks=Stopwatch.GetTimestamp()-started;
                    } else {
                        // The first arrow enters both methods before the key
                        // request can be sent. Prepare just those two on
                        // CoreCLR, after the existing editing methods.
                        PrepareInput(typeof(Bridge),ref prepared,ref failed,
                            "Navigate","SendKey");
                    }
                } catch { failed++; }
                editorPrepared=prepared; editorFailed=failed;
                Volatile.Write(ref editorFinished,Stopwatch.GetTimestamp());
                ReportEditorPreparation();
            }) { IsBackground=true, Name="Blueberry startup compilation" }.Start();
        }
        static void ReportEditorPreparation() {
            long finished=Volatile.Read(ref editorFinished);
            if(!diagnostic || !negotiated || finished==0 || Interlocked.Exchange(ref editorPreparationReported,1)!=0) return;
            TraceStage("direct_background_jit",finished-editorStarted,editorPrepared);
            if(Environment.Version.Major==4) TraceStage("direct_desktop_input_jit",desktopInputTicks,desktopInputPrepared);
            StartupPoint("direct_background_jit_started",editorStarted);
            StartupPoint("direct_background_jit_finished",finished);
            if(editorFailed>0) TraceStage("direct_background_jit_failed",0,editorFailed);
        }
        static bool StartFilter(ConsoleKeyInfo k) {
            if (displayed == null || k.Modifiers != ConsoleModifiers.Control ||
                (k.Key != ConsoleKey.F && k.Key != ConsoleKey.T) ||
                String.IsNullOrEmpty(Json.String(displayed,"candidate_id"))) return false;
            interaction="filter";
            SendKey(k);
            return true;
        }
        static bool PlainInputOnly() {
            return !nativeHistory && interaction=="completion" && displayed==null &&
                !navigationPending && nativeOverlay==null && ownedRows.Count==0;
        }
        static void BeforeQueuedText() {
            ConfirmNativeEdit();
            // A retained rectangle is for reflow, not a reason to query ConPTY
            // for the same dimensions on every unpainted key of a paste.
            if (!PlainInputOnly()) Clear();
        }
        static bool EditorKey(ConsoleKeyInfo? key, object nativeHandler, bool builtin) {
            // This geometry belongs to the current dispatch only. A queued
            // arrow will take its own measurement after the preceding reply.
            var measured=keyLayout;
            keyLayout=null;
            if (!editing || !AutomaticMenu || !key.HasValue) return false;
            // One query can follow many separate PSReadLine dispatches.
            // Keep just the first dispatch clock, never the text or keys.
            if (diagnostic && firstKeyQpc==0 && editorTracePoints!=null) {
                firstKeyQpc=editorTracePoints()[2];
                firstReadQpc=editorReadTracePoints==null ? null : editorReadTracePoints();
            }
            ConfirmNativeEdit();
            var k = key.Value;
            if (modifiedShortcuts && builtin && nativeHandler==null && k.Modifiers==0 &&
                !Char.IsControl(k.KeyChar) && PlainInputOnly()) return false;
            var action = nativeHandler as Delegate;
            string name = action == null ? null : action.Method.Name;
            string nativeLine=null; int nativeCursor;
            if (nativeHistory || (upArrowHistory && k.Key==ConsoleKey.UpArrow && k.Modifiers==0)) buffer(out nativeLine,out nativeCursor);
            if (interaction=="completion" && upArrowHistory && k.Key==ConsoleKey.UpArrow && k.Modifiers==0
                && nativeLine.Length==0 && builtin && (name=="PreviousHistory" || name=="HistorySearchBackward")) {
                nativeHistory=true; nativeEditPending=false;
                if(diagnostic) TraceStage("direct_history_enter",0,1);
                Query("cancel");
            }
            string chord = ((k.Modifiers & ConsoleModifiers.Control) != 0 ? "Ctrl+" : "")
                + ((k.Modifiers & ConsoleModifiers.Alt) != 0 ? "Alt+" : "")
                + ((k.Modifiers & ConsoleModifiers.Shift) != 0 ? "Shift+" : "") + k.Key;
            if (k.Key == ConsoleKey.Spacebar) chord = chord.Replace("Spacebar", "Space");
            if (interaction=="completion" && !nativeHistory) {
                if ((nativeHandler==null || (builtin && name=="MenuComplete"))
                        && String.Equals(chord,triggerChord,StringComparison.OrdinalIgnoreCase)) {
                    Query("query",true); return true;
                }
                if (nativeHandler==null && String.Equals(chord,searchChord,StringComparison.OrdinalIgnoreCase)) {
                    searching=!searching; Query("query",true); return true;
                }
                if (nativeHandler==null && String.Equals(chord,resourcesChord,StringComparison.OrdinalIgnoreCase)) {
                    Query("query",true,true); return true;
                }
            }
            if (nativeHandler == null && String.Equals(chord, refreshChord, StringComparison.OrdinalIgnoreCase)) {
                Send(new Dictionary<string,object> {{"event","commands_refresh"},{"session",commandSession}});
                StartCommands(); Query("query"); return true;
            }
            if (nativeHandler == null && String.Equals(chord, hubChord, StringComparison.OrdinalIgnoreCase)) {
                interaction = interaction == "completion" ? "hub" : "completion";
                Query(interaction == "hub" ? "hub" : "cancel"); return true;
            }
            if (interaction != "completion") { SendKey(k); return true; }
            if (nativeHistory) {
                if(diagnostic) TraceStage("direct_history_native_key",0,(int)k.Key);
                RememberNativeEdit(k,name,nativeLine,builtin);
                return false;
            }
            if ((nativeHandler==null || (builtin && (name=="ForwardChar" || name=="SwapCharacters" || name=="TransposeCharacters")))
                && StartFilter(k)) return true;
            if (!builtin) { ResetNavigation(); displayed=null; return false; }
            if (displayed != null && String.IsNullOrEmpty(Json.String(displayed,"candidate_id"))) {
                if(k.Key==ConsoleKey.Escape) { Query("cancel"); return true; }
                displayed=null; ResetNavigation(); return false;
            }
            if (displayed == null && !navigationPending) return false;
            // Compare the action resolved for this very keystroke. A user may
            // rebind to another built-in action, not only to a script block.
            if (k.Key == ConsoleKey.Tab && name != "Complete" && name != "MenuComplete" && name != "TabCompleteNext" && name != "TabCompletePrevious") { ResetNavigation(); return false; }
            if (k.Key == ConsoleKey.UpArrow && name != "PreviousHistory" && name != "HistorySearchBackward") { ResetNavigation(); return false; }
            if (k.Key == ConsoleKey.DownArrow && name != "NextHistory" && name != "HistorySearchForward") { ResetNavigation(); return false; }
            if ((k.Key==ConsoleKey.PageDown || k.Key==ConsoleKey.PageUp) && k.Modifiers==0 && action==null) { Navigate(k); return true; }
            if (k.Key == ConsoleKey.F1 && action != null) { ResetNavigation(); return false; }
            if (k.Key == ConsoleKey.Escape && name != null && name != "RevertLine") { ResetNavigation(); return false; }
            if (k.Key == ConsoleKey.Escape) { interaction="completion"; Query("cancel"); return true; }
            if (k.Modifiers == 0 && (k.Key == ConsoleKey.UpArrow || k.Key == ConsoleKey.DownArrow || k.Key == ConsoleKey.F1)) {
                if (displayed != null && !navigationPending && k.Key != ConsoleKey.F1) {
                    string edge = Json.String(displayed,"exit_edge");
                    if (edge == "both" || edge == (k.Key == ConsoleKey.UpArrow ? "up" : "down")) {
                        Query("cancel"); ResetNavigation(); displayed=null; return false;
                    }
                }
                Navigate(k,k.Key==ConsoleKey.F1 ? null : measured); return true;
            }
            if (k.Key == ConsoleKey.Tab) { AcceptAfterNavigation(); return true; }
            ResetNavigation(); displayed=null;
            return false;
        }
        static void RememberNativeEdit(ConsoleKeyInfo key, string action, string before, bool builtin) {
            // Tab, history recall, undo/redo and RevertLine can change text but
            // do not grant permission to display automatic completion.
            bool inserting=(!builtin || action==null || action=="SelfInsert" || action=="Insert")
                && !Char.IsControl(key.KeyChar) && key.KeyChar!='\0';
            bool paste=action=="Paste";
            bool deleting=action!=null && (action.StartsWith("Delete",StringComparison.Ordinal)
                || action.StartsWith("BackwardDelete",StringComparison.Ordinal)
                || action=="KillLine" || action=="BackwardKillLine" || action=="KillWord" || action=="BackwardKillWord");
            nativeEditPending=inserting || paste || deleting;
            nativeEditBefore=nativeEditPending ? before : null;
        }
        static void ConfirmNativeEdit() {
            if (!nativeEditPending) return;
            string line; int cursor; buffer(out line,out cursor);
            if (line!=nativeEditBefore) nativeHistory=false;
            nativeEditPending=false; nativeEditBefore=null;
        }
        static void ResetNavigation() { navigationPending=false; navigationKeys.Clear(); }
        static void Navigate(ConsoleKeyInfo key, Layout? measured=null) {
            if (navigationPending) { navigationKeys.Enqueue(key); return; }
            // Never wait for more input. Once a frame is acknowledged, drain
            // only adjacent, identical arrows that already passed dispatch.
            // Older hosts and menus with per-key actions omit the capability.
            int steps=1;
            if (navigationKeys.Count>0 && displayed!=null && key.Modifiers==0 &&
                (key.Key==ConsoleKey.DownArrow || key.Key==ConsoleKey.UpArrow)) {
                long limit=Math.Min(32L,Json.Long(displayed,"arrow_limit"));
                while (steps<limit && navigationKeys.Count>0) {
                    var next=navigationKeys.Peek();
                    if (next.Key!=key.Key || next.Modifiers!=0) break;
                    navigationKeys.Dequeue();
                    steps++;
                }
            }
            SendKey(key,"menu_key",steps,measured);
        }
        static void AcceptAfterNavigation() {
            // Acceptance is already an explicit ordered operation. Arrows never
            // block the editor; Tab drains their responses before binding an edit.
            long deadline=Stopwatch.GetTimestamp()+Stopwatch.Frequency/2;
            while (navigationPending && connected) {
                Refresh();
                if (!navigationPending) break;
                lock(frameLock) { if(reliableFrames.Count>0 || pending!=null) continue; }
                if(Stopwatch.GetTimestamp()>=deadline) break;
                int remaining=(int)Math.Max(1,(deadline-Stopwatch.GetTimestamp())*1000/Stopwatch.Frequency);
                arrived.WaitOne(remaining);
                if(testUiWakeDelay>0) Thread.Sleep(testUiWakeDelay);
            }
            if (navigationPending) { Query("cancel"); return; }
            if (displayed!=null) Accept();
        }
        static void Disable(string reason) {
            ResetNavigation();
            enabled = false; DisabledReason = reason; Clear(true);
            if (EditorHooks) {
                if (editorRegistration != null) { editorRegistration.Dispose(); editorRegistration = null; }
                return;
            }
            // Registration can fail part way through. Restore only bindings
            // still owned by this bridge; never overwrite a later user rebind.
            try {
                var current = new Dictionary<string, Action<ConsoleKeyInfo?, object>>(StringComparer.Ordinal);
                foreach (var binding in Bindings(false)) current[binding.Key] = binding.Action;
                foreach (SavedBinding original in originals) {
                    Action<ConsoleKeyInfo?, object> action, owned;
                    if (installed.TryGetValue(original.Key, out owned) && current.TryGetValue(original.Key, out action) && action == owned)
                        register(new string[] { original.Key }, original.Action, original.Brief, original.Description);
                }
                if (installed.Count > 0) {
                    var added = new List<string>();
                    var old = new HashSet<string>(StringComparer.Ordinal);
                    foreach (SavedBinding original in originals) old.Add(original.Key);
                    foreach (string key in installed.Keys) {
                        Action<ConsoleKeyInfo?, object> action;
                        if (!old.Contains(key) && current.TryGetValue(key, out action) && action == installed[key]) added.Add(key);
                    }
                    api.GetMethod("RemoveKeyHandler", new Type[] { typeof(string[]) }).Invoke(null, new object[] { added.ToArray() });
                }
                installed.Clear(); originals.Clear(); wrappers.Clear();
            } catch { /* The original edit action is still delegated by hooks. */ }
        }
        static IEnumerator<string[]> commandEnumerator;
        static string commandSnapshot;
        static long commandSession, commandOffset;
        static void StopCommands() {
            if (commandEnumerator != null) { commandEnumerator.Dispose(); commandEnumerator = null; }
        }
        static void StartCommands() {
            StopCommands(); commandSnapshot = Guid.NewGuid().ToString("N"); commandOffset = 0;
            try {
                var method = api.GetMethod("GetEditorCommands");
                if (method == null) throw new NotSupportedException("Session command enumeration unavailable");
                commandEnumerator = (IEnumerator<string[]>)method.Invoke(null, null);
                Send(new Dictionary<string,object> {{"event","commands_started"},{"session",commandSession},{"snapshot",commandSnapshot}});
                requestEditorRefresh();
            } catch (Exception error) { CommandError(error); }
        }
        static void CommandError(Exception error) {
            StopCommands();
            Send(new Dictionary<string,object> {{"event","commands_error"},{"session",commandSession},
                {"error",error.GetBaseException().Message}});
        }
        static void PumpCommands() {
            if (commandEnumerator == null) return;
            var batch = new List<object>(); bool complete = false;
            long start = Stopwatch.GetTimestamp();
            try {
                do {
                    if (!commandEnumerator.MoveNext()) { complete = true; break; }
                    var record = commandEnumerator.Current;
                    batch.Add(new Dictionary<string,object> {{"name",record[0]},{"kind",record[1]},{"definition",record[2]}});
                } while (batch.Count < 64 && Stopwatch.GetTimestamp()-start < Stopwatch.Frequency/500);
                if(diagnostic) TraceStage("direct_session_command_batch",Stopwatch.GetTimestamp()-start,batch.Count);
                long sending=diagnostic ? Stopwatch.GetTimestamp() : 0;
                Send(new Dictionary<string,object> {{"event","commands"},{"session",commandSession},
                    {"snapshot",commandSnapshot},{"offset",commandOffset},{"complete",complete},{"commands",batch}});
                if(diagnostic) TraceStage("direct_session_command_send",Stopwatch.GetTimestamp()-sending,batch.Count);
                commandOffset += batch.Count;
                if (complete) StopCommands(); else requestEditorRefresh();
            } catch (Exception error) { CommandError(error); }
        }
        public static void Begin(string cwd, string historyPath) {
            long beginning=diagnostic ? Stopwatch.GetTimestamp() : 0;
            firstKeyQpc=0;
            firstReadQpc=null;
            searching=false;
            Clear(true); displayed = null; acceptingFrame = null; expectedUiEditRevision=-1; interaction = "completion"; directory = cwd; editing = true; editorThread = Thread.CurrentThread.ManagedThreadId;
            // A nested child can temporarily own the same terminal. Its owner
            // must not permanently disconnect the parent's next prompt.
            if(nativeOverlay!=null && !nativeOverlay.IsConnected) {
                nativeOverlay.Dispose(); nativeOverlay=null;
                try {
                    nativeOverlay=new NativeOverlay();
                    if(!nativeOverlay.Connect()) throw new NotSupportedException(nativeOverlay.Error);
                } catch(Exception error) {
                    if(nativeOverlay!=null) { nativeOverlay.Dispose(); nativeOverlay=null; }
                    terminalFallbackReason="companion Terminal reconnect failed: "+error.GetBaseException().Message;
                }
            }
            revision++;
            nativeHistory=false; nativeEditPending=false; nativeEditBefore=null;
            commandSession = revision;
            if (enabled && !EditorHooks && AutomaticMenu) {
                try { AuditBindings(); } catch (Exception error) { Disable(error.GetBaseException().Message); }
            }
            if(Environment.GetEnvironmentVariable("BLUEBERRY_NO_HISTORY")=="1") historyPath=null;
            var environment = new Dictionary<string, object>(StringComparer.OrdinalIgnoreCase);
            foreach(DictionaryEntry entry in Environment.GetEnvironmentVariables()) environment[((string)entry.Key).ToUpperInvariant()] = (string)entry.Value;
            environment["BLUEBERRY_SHELL_VERSION"] = shellVersionText;
            var argumentMode = api.GetProperty("EditorNativeArgumentPassing", BindingFlags.Public | BindingFlags.Static);
            if (EditorHooks && argumentMode != null) environment["BLUEBERRY_NATIVE_ARGUMENT_MODE"] = (string)argumentMode.GetValue(null, null);
            var begin = new Dictionary<string, object> { {"event", "begin"}, {"revision", revision}, {"cwd",cwd}, {"history_path",historyPath}, {"terminal_connected",nativeOverlay!=null && nativeOverlay.IsConnected}, {"terminal_fallback_reason",terminalFallbackReason}, {"environment",environment}, {"automatic_menu", AutomaticMenu}, {"disabled_reason", DisabledReason} };
            if(diagnostic) begin["snapshot_qpc"]=Stopwatch.GetTimestamp();
            Send(begin);
            if (EditorHooks) StartCommands();
            if(diagnostic) TraceStage("direct_readline_begin",Stopwatch.GetTimestamp()-beginning,1);
        }
        public static void Accepted(string line, string cwd, bool success) {
            if (ServiceAvailable && !String.IsNullOrWhiteSpace(line))
                Send(new Dictionary<string,object>{{"event","accepted"},{"line",line},{"cwd",cwd},{"success",success}});
        }
        public static void End() {
            nativeHistory=false; nativeEditPending=false; nativeEditBefore=null;
            ResetNavigation();
            StopCommands();
            string line; int cursor; buffer(out line,out cursor);
            Clear(true); displayed = null; acceptingFrame=null; expectedUiEditRevision=-1; editing = false; revision++;
            Send(new Dictionary<string, object> { {"event", "end"}, {"revision", revision}, {"line",line} });
        }
        static void Edit(Action<ConsoleKeyInfo?, object> original, ConsoleKeyInfo? key, object arg) {
            ConfirmNativeEdit();
            Clear();
            if(displayed!=null && interaction=="completion" && String.IsNullOrEmpty(Json.String(displayed,"candidate_id"))) { displayed=null; ResetNavigation(); }
            if(editing && AutomaticMenu && interaction=="completion" && key.HasValue) {
                string before; int cursor; buffer(out before,out cursor);
                string action=original.Method.Name;
                if(upArrowHistory && key.Value.Key==ConsoleKey.UpArrow && key.Value.Modifiers==0 && before.Length==0
                    && (action=="PreviousHistory" || action=="HistorySearchBackward")) {
                    nativeHistory=true; Query("cancel");
                }
                if(nativeHistory) {
                    RememberNativeEdit(key.Value,action,before,original.Method.DeclaringType==api);
                    original(key,arg);
                    ConfirmNativeEdit();
                    if(!nativeHistory) Query("query");
                    return;
                }
            }
            if (editing && AutomaticMenu && interaction != "completion" && key.HasValue) {
                SendKey(key.Value); return;
            }
            if(editing && AutomaticMenu && (displayed!=null || navigationPending) && key.HasValue && key.Value.Key==ConsoleKey.Escape) {
                interaction="completion"; Query("cancel"); return;
            }
            if (editing && AutomaticMenu && (displayed != null || navigationPending) && key.HasValue
                && (key.Value.Key==ConsoleKey.UpArrow || key.Value.Key==ConsoleKey.DownArrow || key.Value.Key==ConsoleKey.F1)
                && key.Value.Modifiers==0) { Navigate(key.Value); return; }
            if (editing && AutomaticMenu && (displayed != null || navigationPending) && key.HasValue && key.Value.Key == ConsoleKey.Tab) {
                AcceptAfterNavigation(); return;
            }
            ResetNavigation();
            long delegated=diagnostic ? Stopwatch.GetTimestamp() : 0;
            original(key, arg); // Original key and argument, including numeric repeat counts.
            if(diagnostic) TraceStage("direct_original_edit",Stopwatch.GetTimestamp()-delegated,1);
            if (!editing || !AutomaticMenu) return;
            // AcceptLine/AddLine handlers return to the read-line owner. Do not
            // draw over a command about to execute.
            if (original.Method.Name == "AcceptLine" || original.Method.Name == "ValidateAndAcceptLine") { displayed = null; return; }
            Query("query");
        }
        static void SendKey(ConsoleKeyInfo key, string operation="ui_key", int steps=1, Layout? measured=null) {
            firstKeyQpc=0;
            firstReadQpc=null;
            string line; int cursor; buffer(out line, out cursor); revision++;
            expectedUiEditRevision=operation=="ui_key" && (key.Key==ConsoleKey.Enter || key.Key==ConsoleKey.Tab) ? revision : -1;
            var message = new Dictionary<string,object>(13) {
                {"event",operation},{"revision",revision},{"line",line},{"cursor",cursor},
                {"key",key.Key.ToString()},{"character_unit",(long)key.KeyChar},{"modifiers",(int)key.Modifiers},
                {"frame_id",displayed == null ? -1 : Json.Long(displayed,"frame_id")},
                {"candidate_id",displayed == null ? null : Json.String(displayed,"candidate_id")}
            };
            if (steps>1) message["arrow_steps"]=steps;
            AddGeometry(message,measured);
            navigationPending=operation=="menu_key";
            Send(message);
            displayed=null;
            if(key.Key==ConsoleKey.Escape) interaction="completion";
            if(EditorHooks && operation=="ui_key" && (key.Key==ConsoleKey.Enter || key.Key==ConsoleKey.Tab)) {
                long waiting=diagnostic ? Stopwatch.GetTimestamp() : 0;
                long deadline=Stopwatch.GetTimestamp()+Stopwatch.Frequency/2;
                while(connected) {
                    if(Refresh()) { if(diagnostic) TraceStage("direct_ui_response",Stopwatch.GetTimestamp()-waiting,1); return; }
                    lock(frameLock) { if(reliableFrames.Count>0 || pending!=null) continue; }
                    // A wake can be scheduled after its deadline even though
                    // the response arrived in time. Drain it before expiring
                    // the operation, rather than discarding a queued form.
                    if(Stopwatch.GetTimestamp()>=deadline) break;
                    int remaining=(int)Math.Max(1,(deadline-Stopwatch.GetTimestamp())*1000/Stopwatch.Frequency);
                    arrived.WaitOne(remaining);
                    if(testUiWakeDelay>0) Thread.Sleep(testUiWakeDelay);
                }
                if(diagnostic) TraceStage("direct_ui_timeout",Stopwatch.GetTimestamp()-waiting,Thread.CurrentThread.ManagedThreadId==editorThread ? 1 : 0);
                interaction="completion"; Query("cancel");
                return;
            }
            WaitFrame();
        }
        static void Query(string operation, bool force=false, bool resources=false) {
            long firstKey=firstKeyQpc;
            long[] readPoints=firstReadQpc;
            firstKeyQpc=0;
            firstReadQpc=null;
            if (operation=="cancel" || operation=="hub") searching=false;
            string line; int cursor; buffer(out line, out cursor);
            if (nativeHistory && (operation=="query" || operation=="layout")) return;
            // Native no-op keys and resize/event callbacks may report the same
            // buffer again. Reflow it without creating another source request.
            if (!force && operation=="query" && (displayed!=null || navigationPending)
                && line==queriedLine && cursor==queriedCursor) operation="layout";
            if (operation!="layout") ResetNavigation();
            else navigationPending=navigationPending || displayed!=null;
            expectedUiEditRevision=-1;
            if (operation=="query") { queriedLine=line; queriedCursor=cursor; }
            else if (operation=="cancel") queriedLine=null;
            long confirmed=diagnostic ? Stopwatch.GetTimestamp() : 0;
            // A high UTF-16 surrogate can arrive as one console key before its
            // low surrogate. Wait for PSReadLine to confirm the complete pair.
            if (SplitsPair(line,cursor) || Unpaired(line)) { displayed=null; return; }
            revision++; displayed = null;
            long[] dispatchPoints=null;
            if(diagnostic && editorTracePoints!=null) {
                long[] points=editorTracePoints();
                // Complete native edits already have a query to carry these
                // clocks. Avoid five extra pipe writes before layout. Keep
                // partial and in-handler observations on the original path.
                if(!force && operation=="query" && (queuedInput==null || queuedInput.Count==0) &&
                    points.Length==5 && points[0]>0 && points[0]<=points[1] && points[1]<=firstKey &&
                    firstKey<=points[2] && points[2]<=points[3] && points[3]<=points[4] && points[4]<=confirmed) {
                    dispatchPoints=points;
                } else {
                    string[] stages={"editor_loop_enter","editor_begin_complete","editor_key_received","editor_native_dispatch","editor_native_complete"};
                    for(int i=0;i<Math.Min(points.Length,stages.Length);i++) if(points[i]!=0) TracePoint(stages[i],revision,-1,points[i]);
                }
            }
            // Do not spend a 4 ms response budget for each character already
            // queued in a paste/burst. The final confirmed edit sends a query.
            // A single first key never skips initialization or its query.
            if(!force && operation=="query" && queuedInput!=null && queuedInput.Count>0) return;
            // A queued burst still delegates each captured original action.
            // Audit once before publishing the final confirmed state instead
            // of rescanning 65k bindings for every code unit in the burst.
            long audited=diagnostic ? Stopwatch.GetTimestamp() : 0;
            if (!EditorHooks && AutomaticMenu) { try { AuditBindings(); } catch(Exception error) { Disable(error.GetBaseException().Message); return; } }
            if(diagnostic) TraceStage("direct_binding_audit",Stopwatch.GetTimestamp()-audited,installed.Count);
            var query=new Dictionary<string, object>(diagnostic ? 18 : 13) {
                {"event", operation}, {"manual", manualActive || force || searching}, {"searching",searching}, {"resources",resources}, {"revision", revision}, {"line", line}, {"cursor", cursor},
                {"cwd", directory}
            };
            long layoutStart=diagnostic ? Stopwatch.GetTimestamp() : 0;
            // An automatic empty edit always dismisses completion. Finish
            // the clear on the editor thread without reserving menu rows.
            // Send the revision so the host still cancels outstanding work.
            if (EditorHooks && operation=="query" && line.Length==0 && cursor==0 &&
                !force && !resources && !manualActive && !searching &&
                interaction=="completion" && acceptingFrame==null && nativeOverlay==null) {
                Clear(true);
                query["cleared"]=true;
            } else {
                AddGeometry(query);
                // Reuse the snapshot taken for placement. Only an unavailable
                // console buffer needs the legacy window-size fallback.
                if (!query.ContainsKey("width")) {
                    query["width"]=Math.Max(1,Console.WindowWidth);
                    query["rows"]=Math.Max(1,Console.WindowHeight);
                }
            }
            if(diagnostic) {
                // Attach both clocks to the same request. Sending trace
                // messages here would include pipe waits in the layout cost.
                query["layout_end_qpc"]=Stopwatch.GetTimestamp();
                query["layout_start_qpc"]=layoutStart;
                if (firstKey>0 && operation=="query") query["first_key_qpc"]=firstKey;
                query["confirmed_qpc"]=confirmed;
                if (dispatchPoints!=null) {
                    query["editor_qpc"]=dispatchPoints;
                    if (readPoints!=null && readPoints.Length==2 && dispatchPoints[1]<=readPoints[0] &&
                        readPoints[0]<=readPoints[1] && readPoints[1]<=firstKey)
                        query["read_qpc"]=readPoints;
                }
                // Cumulative, process-wide. It does not measure pause time.
                query["gen0_collections"]=GC.CollectionCount(0);
            }
            Send(query);
            TracePoint("editor_confirmed",revision,-1,confirmed);
            if(diagnostic) TraceStage("direct_confirmed_query_send",Stopwatch.GetTimestamp()-confirmed,line.Length);
            WaitFrame();
        }
        static void WaitFrame() {
            if(EditorHooks || responseTimer==IntPtr.Zero || !AutomaticMenu) return;
            long started=Stopwatch.GetTimestamp(), due=-40000;
            if(!SetWaitableTimer(responseTimer,ref due,0,IntPtr.Zero,IntPtr.Zero,false)) { Disable("cannot arm response timer"); return; }
            var handles=new IntPtr[]{arrived.SafeWaitHandle.DangerousGetHandle(),responseTimer};
            waitingForFrame=true;
            try {
                do {
                    if(Refresh() && (displayed==null || !Object.Equals(displayed["incomplete"],true))) return;
                    if(Stopwatch.GetTimestamp()-started>=Stopwatch.Frequency*4/1000) return;
                    // A loading/static frame is not the complete response. Keep
                    // the remaining budget for the complete dynamic snapshot.
                    uint result=WaitForMultipleObjects(2,handles,false,100);
                    if(result==1) { Refresh(); return; }
                    if(result!=0) { Disable("response wait failed"); return; }
                } while(connected);
            } finally {
                waitingForFrame=false;
                if(diagnostic) TraceStage("direct_response_wait",Stopwatch.GetTimestamp()-started,1);
            }
        }
        static void Accept() {
            var frame = displayed; displayed = null;
            if(nativeOverlay!=null && !nativeFrameEligible) return;
            string line; int cursor; buffer(out line, out cursor);
            if (frame == null || Json.Long(frame, "revision") != revision) return;
            acceptingFrame = frame;
            Send(new Dictionary<string, object> {
                {"event", "accept"}, {"revision", revision}, {"frame_id", Json.Long(frame, "frame_id")},
                {"candidate_id", Json.String(frame, "candidate_id")}, {"line", line}, {"cursor", cursor}
            });
            // Explicit acceptance is ordered before the next editor keystroke.
            // Ordinary typing never enters this wait on the integrated path.
            long deadline = Stopwatch.GetTimestamp() + Stopwatch.Frequency / 2;
            while (connected) {
                Refresh();
                if (acceptingFrame == null) return;
                lock(frameLock) { if(reliableFrames.Count>0 || pending!=null) continue; }
                if(Stopwatch.GetTimestamp()>=deadline) break;
                int remaining = (int)Math.Max(1, (deadline-Stopwatch.GetTimestamp())*1000/Stopwatch.Frequency);
                arrived.WaitOne(remaining);
                if(testUiWakeDelay>0) Thread.Sleep(testUiWakeDelay);
            }
            acceptingFrame = null;
            Query("cancel"); // Revoke a timed-out edit before later typing.
        }
        public static bool Refresh() {
            if (!editing || Thread.CurrentThread.ManagedThreadId != editorThread) return false;
            ConfirmNativeEdit();
            if (!connected) { Clear(true); displayed=null; ResetNavigation(); return false; }
            if (EditorHooks) PumpCommands();
            if(!EditorHooks && AutomaticMenu && !waitingForFrame) { try { AuditBindings(); } catch(Exception error) { Disable(error.GetBaseException().Message); return false; } }
            Dictionary<string, object> frame;
            long frameReceived;
            lock (frameLock) {
                if (reliableFrames.Count > 0) frame = reliableFrames.Dequeue();
                else { frame = pending; pending = null; }
                frameReceived=frame == null ? 0 : Json.Long(frame,"received_qpc");
                if (EditorHooks && (reliableFrames.Count > 0 || pending != null)) requestEditorRefresh();
            }
            if (frame == null || Json.Long(frame, "revision") != revision) return false;
            TracePoint("editor_refresh_enter",revision,Json.Long(frame,"frame_id"),Stopwatch.GetTimestamp());
            string line; int cursor; buffer(out line, out cursor);
            if (Json.String(frame, "expected_line") != line || Json.Long(frame, "expected_cursor") != cursor) return false;
            if (Json.String(frame,"kind") == "clear") { Clear(true); displayed=null; ResetNavigation(); expectedUiEditRevision=-1; interaction="completion"; manualActive=false; return true; }
            if (nativeHistory && interaction=="completion") return false;
            if (Json.String(frame, "kind") == "edit") {
                if (!EditAuthorized(frame)) return false;
                int start = (int)Json.Long(frame, "start"), length = (int)Json.Long(frame, "length");
                string text = Json.String(frame, "text");
                if (start < 0 || length < 0 || start > line.Length - length || SplitsPair(line, start) || SplitsPair(line, start + length)) return false;
                bool inside = Json.Long(frame, "cursor_back") == 1;
                if (inside && (text.Length < 2 || (text[text.Length-1] != '"' && text[text.Length-1] != '\'')
                    || (text[text.Length-2] != '/' && text[text.Length-2] != '\\'))) return false;
                Clear(); expectedUiEditRevision=-1;
                replace(start, length, text, null, null);
                // A missing field used to replace the entire line. Keep its end-caret behavior
                // while giving PSReadLine only the insertion as the undoable edit.
                if (inside || (length==0 && Json.Long(frame,"finish_line")==1)) {
                    var move=api.GetMethod("SetCursorPosition",new Type[]{typeof(int)});
                    if(move!=null) move.Invoke(null,new object[]{inside ? start+text.Length-1 : line.Length+text.Length});
                }
                searching=false;
                TracePoint("editor_edit_applied",revision,Json.Long(frame,"frame_id"),Stopwatch.GetTimestamp());
                if (Json.String(frame, "ack") == "applied")
                    Send(new Dictionary<string,object>(7){{"event","applied"},{"revision",revision},{"frame_id",Json.Long(frame,"frame_id")}});
                nativeHistory=false; nativeEditPending=false; acceptingFrame = null; displayed = null; interaction="completion"; manualActive=false; if(AutomaticMenu) Query("query"); return true;
            }
            if (acceptingFrame != null) return false;
            object lines;
            if (Json.String(frame, "kind") != "frame" || !frame.TryGetValue("lines", out lines) || !(lines is List<object>)) return false;
            Layout layout;
            if (!PrepareFrame(out layout)) { displayed=null; ResetNavigation(); return false; }
            if (Json.Long(frame,"columns")!=Math.Min(512,layout.Width) || Json.Long(frame,"available_rows")!=Math.Min(512,layout.Available)) {
                Query("layout"); return false;
            }
            long painted=diagnostic ? Stopwatch.GetTimestamp() : 0;
            bool hadNative=nativeOverlay!=null;
            if (!Paint((List<object>)lines, layout, (int)Json.Long(frame, "width"))) {
                displayed = null; ResetNavigation();
                if(hadNative && nativeOverlay==null) {
                    interaction=Json.String(frame,"interaction") ?? "completion";
                    Query("layout");
                }
                return false;
            }
            TracePoint("editor_menu_written",revision,Json.Long(frame,"frame_id"),Stopwatch.GetTimestamp());
            if(diagnostic) TraceStage("direct_console_menu_output",Stopwatch.GetTimestamp()-painted,((List<object>)lines).Count);
            if(diagnostic && frameReceived!=0) TraceStage("direct_frame_to_paint",Stopwatch.GetTimestamp()-frameReceived,1);
            expectedUiEditRevision=-1;
            interaction=Json.String(frame,"interaction") ?? "completion"; displayed = frame;
            long ackStart=diagnostic ? Stopwatch.GetTimestamp() : 0;
            Send(new Dictionary<string,object>(5) { {"event","presented"},{"revision",revision},{"frame_id",Json.Long(frame,"frame_id")},{"candidate_id",Json.String(frame,"candidate_id")} });
            if(diagnostic) TraceStage("direct_presented_send",Stopwatch.GetTimestamp()-ackStart,1,Json.Long(frame,"frame_id"));
            navigationPending=false;
            if (navigationKeys.Count>0) Navigate(navigationKeys.Dequeue());
            return true;
        }
        static bool EditAuthorized(Dictionary<string,object> frame) {
            if(Json.Long(frame,"revision")!=revision) return false;
            if(acceptingFrame!=null) return Json.Long(acceptingFrame,"revision")==revision && Json.Long(frame,"frame_id")==Json.Long(acceptingFrame,"frame_id")
                && Json.String(frame,"candidate_id")==Json.String(acceptingFrame,"candidate_id");
            return expectedUiEditRevision==revision && Json.Long(frame,"revision")==revision && !frame.ContainsKey("frame_id");
        }
        static bool QueueIncomingFrame(Dictionary<string,object> frame, long received) {
            lock(frameLock) {
                if(Json.String(frame,"kind")=="frame") {
                    long rev=Json.Long(frame,"revision"), id=Json.Long(frame,"frame_id");
                    if(rev<receivedFrameRevision || (rev==receivedFrameRevision && id<=receivedFrameId)) return false;
                    receivedFrameRevision=rev; receivedFrameId=id;
                }
                frame["received_qpc"]=received;
                if(Json.String(frame,"kind")!="frame" || Json.String(frame,"interaction")!="completion") {
                    if(reliableFrames.Count>=4096) throw new InvalidDataException("control frame queue exceeded");
                    reliableFrames.Enqueue(frame);
                } else pending=frame;
                return true;
            }
        }
        static bool SplitsPair(string line, int at) {
            return at > 0 && at < line.Length && Char.IsHighSurrogate(line[at-1]) && Char.IsLowSurrogate(line[at]);
        }
        static bool Unpaired(string line) {
            for(int i=0;i<line.Length;i++) {
                if(Char.IsHighSurrogate(line[i])) { if(i+1>=line.Length || !Char.IsLowSurrogate(line[++i])) return true; }
                else if(Char.IsLowSurrogate(line[i])) return true;
            }
            return false;
        }
        static void Send(Dictionary<string, object> message) {
            if (!connected) return;
            string kind=Json.String(message,"event");
            if((kind=="trace" || kind=="trace_point") && !DiagnosticContract.Valid(message)) return;
            message["token"] = token;
            byte[] bytes = Json.Frame(message);
            if (bytes.Length > 1048576) { connected = false; return; }
            try { lock (writeLock) { pipe.Write(bytes, 0, bytes.Length); pipe.Flush(); } }
            catch { connected = false; }
        }
        static void TraceStage(string stage,long ticks,int count,long frame=-1) {
            if(!diagnostic || !negotiated) return;
            var message=new Dictionary<string,object>(7){{"event","trace"},{"revision",revision},{"stage",stage},{"duration_us",ticks*1000000/Stopwatch.Frequency},{"count",count}};
            if(frame>=0) message["frame_id"]=frame;
            Send(message);
        }
        static void TracePoint(string stage,long rev,long frame,long qpc) {
            if(diagnostic && negotiated) Send(new Dictionary<string,object>(7){{"event","trace_point"},{"revision",rev},{"frame_id",frame},{"stage",stage},{"qpc",qpc}});
        }
        public static void StartupPoint(string stage,long qpc) { TracePoint(stage,-1,-1,qpc); }
        // Frame boundaries are ASCII, even inside a fragmented UTF-8 scalar.
        // Search only the bytes just received. Decode each complete line once
        // and bound partial input by the same wire limit as PipeServer.
        static IEnumerable<string> FrameLines(Stream input) {
            const int limit=1024*1024; // includes LF
            var utf8=new UTF8Encoding(false,true);
            var bytes=new byte[8192];
            int used=0;
            while(true) {
                if(used==bytes.Length) {
                    if(used==limit) throw new InvalidDataException("oversized frame");
                    Array.Resize(ref bytes,bytes.Length*2);
                }
                int count=input.Read(bytes,used,bytes.Length-used);
                if(count==0) {
                    if(used!=0) throw new InvalidDataException("truncated frame");
                    yield break;
                }
                int start=0, search=used;
                used+=count;
                while(search<used) {
                    int end=Array.IndexOf(bytes,(byte)'\n',search,used-search);
                    if(end<0) break;
                    yield return utf8.GetString(bytes,start,end-start);
                    start=search=end+1;
                }
                if(start>0) {
                    used-=start;
                    if(used>0) Buffer.BlockCopy(bytes,start,bytes,0,used);
                }
            }
        }
        static void ReadFrames() {
            try {
                using (var lines=FrameLines(pipe).GetEnumerator()) {
                    while (connected && lines.MoveNext()) {
                        var frame = Json.Parse(lines.Current) as Dictionary<string, object>;
                        if (frame == null || Json.String(frame, "token") != token) throw new InvalidDataException("invalid session frame");
                        if(Json.String(frame,"kind")=="hello") {
                            object historyOption;
                            if(frame.TryGetValue("up_arrow_history",out historyOption) && historyOption is bool) upArrowHistory=(bool)historyOption;
                            if(Json.Long(frame,"protocol")!=1 || Json.String(frame,"host_mode")!="direct" || Json.String(frame,"transport")!="pipe") throw new InvalidDataException("incompatible direct capabilities");
                            var capabilities=frame["capabilities"] as List<object>;
                            foreach(string capability in new string[]{"revision","frame_identity","accept_identity","utf16_edit"})
                                if(capabilities==null || !capabilities.Contains(capability)) throw new InvalidDataException("missing direct capability");
                            negotiated=true; arrived.Set(); continue;
                        }
                        if(!negotiated || (Json.String(frame,"kind")!="frame" && Json.String(frame,"kind")!="edit" && Json.String(frame,"kind")!="clear")) throw new InvalidDataException("unexpected direct frame");
                        if(testFrameDelay>0 && Json.String(frame,"kind")=="frame") Thread.Sleep(testFrameDelay);
                        receivedQpc=Stopwatch.GetTimestamp();
                        if(!QueueIncomingFrame(frame,receivedQpc)) continue;
                        arrived.Set();
                        if (EditorHooks) requestEditorRefresh(); else Events.Raise();
                        TracePoint("editor_frame_received",Json.Long(frame,"revision"),Json.Long(frame,"frame_id"),receivedQpc);
                    }
                }
            } catch { }
            connected = false; arrived.Set();
            // Closing this independent channel retires a native overlay even
            // when the editor thread cannot service the bridge-EOF refresh.
            var native=nativeOverlay;
            if(native!=null) native.Dispose();
            if (EditorHooks) requestEditorRefresh(); else Events.Raise();
        }
        public static void Shutdown() { try { if(editing) End(); } finally { connected = false; if(nativeOverlay!=null) { nativeOverlay.Dispose(); nativeOverlay=null; } if(editorRegistration!=null) { editorRegistration.Dispose(); editorRegistration=null; } if (pipe != null) pipe.Dispose(); if(responseTimer!=IntPtr.Zero) { CloseHandle(responseTimer); responseTimer=IntPtr.Zero; } } }

        [StructLayout(LayoutKind.Sequential)] struct Coord { public short X, Y; public Coord(int x, int y) { X=(short)x; Y=(short)y; } }
        [StructLayout(LayoutKind.Sequential)] struct Rect { public short Left, Top, Right, Bottom; }
        [StructLayout(LayoutKind.Explicit, CharSet=CharSet.Unicode)] struct Cell { [FieldOffset(0)] public char Character; [FieldOffset(2)] public ushort Attributes; }
        [StructLayout(LayoutKind.Sequential)] struct Info { public Coord Size, Cursor; public ushort Attributes; public Rect Window; public Coord Max; }
        [DllImport("kernel32.dll")] static extern IntPtr GetStdHandle(int which);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
        [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr CreateWaitableTimerExW(IntPtr security,string name,uint flags,uint access);
        [DllImport("kernel32.dll",SetLastError=true)] static extern bool SetWaitableTimer(IntPtr timer,ref long due,int period,IntPtr callback,IntPtr argument,bool resume);
        [DllImport("kernel32.dll",SetLastError=true)] static extern uint WaitForMultipleObjects(uint count,IntPtr[] handles,bool waitAll,uint milliseconds);
        [DllImport("kernel32.dll")] static extern bool GetConsoleScreenBufferInfo(IntPtr handle, out Info info);
        [DllImport("kernel32.dll")] static extern bool SetConsoleCursorPosition(IntPtr handle, Coord position);
        [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] static extern bool ReadConsoleOutputW(IntPtr handle, [Out] Cell[] cells, Coord size, Coord origin, ref Rect region);
        [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] static extern bool WriteConsoleOutputW(IntPtr handle, Cell[] cells, Coord size, Coord origin, ref Rect region);
        static Rect region; static IntPtr output;
        static readonly List<string> ownedRows=new List<string>();
        // Capture and erase alternate on the editor thread. Reuse at most
        // one cleared strip, never the contents of a previous console read.
        static Cell[] spareCells;
        const int StripCells=8192;
        struct Readback : IDisposable {
            internal readonly Cell[] Cells;
            internal Readback(int count) {
                var spare=Interlocked.Exchange(ref spareCells,null);
                Cells=spare!=null && spare.Length>=count ? spare : new Cell[count];
            }
            public void Dispose() {
                Array.Clear(Cells,0,Cells.Length);
                if(Cells.Length<=StripCells) Interlocked.CompareExchange(ref spareCells,Cells,null);
            }
            internal int RowLength(int start,int width) {
                while(width>0) {
                    char c=Cells[start+width-1].Character;
                    if(c!=' ' && c!='\0') break;
                    width--;
                }
                return width;
            }
            internal string CopyRow(int start,int length,char[] chars) {
                for(int x=0;x<length;x++) chars[x]=Cells[start+x].Character;
                return new string(chars,0,length);
            }
            internal bool Matches(int start,int length,string expected) {
                if(expected.Length!=length) return false;
                for(int x=0;x<length;x++) if(Cells[start+x].Character!=expected[x]) return false;
                return true;
            }
        }
        static int paintedWidth, paintedRows, paintedFirst, paintedMenuTop;
        static bool paintedLayout;
        static Layout? keyLayout;
        struct Layout {
            internal Info Info;
            internal int First, Last, Above, Below, Width, Rows, InputRow, InputColumn;
            internal int Available { get { return nativeOverlay!=null ? Math.Max(Above,Below) : Below; } }
        }
        static bool ReadViewport(out Layout layout) {
            layout=new Layout(); Info info;
            if (!GetConsoleScreenBufferInfo(GetStdHandle(-11),out info)) return false;
            layout.Info=info;
            layout.Width=Math.Min(info.Size.X,info.Window.Right-info.Window.Left+1);
            layout.Rows=info.Window.Bottom-info.Window.Top+1;
            return true;
        }
        static bool MeasureLayout(out Layout layout) {
            if (!ReadViewport(out layout)) return false;
            MeasureBuffer(ref layout);
            return true;
        }
        static bool PrepareFrame(out Layout layout) {
            // Before() often cleared the last menu already. Keep the resize
            // check, but avoid reading the same empty viewport twice.
            if (nativeOverlay==null && ownedRows.Count==0) {
                if (!ReadViewport(out layout)) return false;
                if (!paintedLayout || (layout.Width==paintedWidth && layout.Rows==paintedRows)) {
                    MeasureBuffer(ref layout);
                    return true;
                }
            }
            Clear();
            return MeasureLayout(out layout);
        }
        static void MeasureBuffer(ref Layout layout) {
            Info info=layout.Info;
            if (viewportBufferBounds!=null || editorBufferBounds!=null) {
                // PSReadLine wraps at the buffer edge, which can differ
                // from both the visible window and the menu width.
                int[] bounds=viewportBufferBounds!=null
                    ? viewportBufferBounds(info.Size.X, info.Cursor.Y) : editorBufferBounds();
                layout.First=Math.Min(bounds[0],info.Cursor.Y);
                layout.Last=Math.Max(bounds[1],info.Cursor.Y);
                if(bounds.Length>=4) { layout.InputRow=bounds[2]; layout.InputColumn=bounds[3]; }
            } else {
                // Without verified editor bounds, legacy mode retains its safe
                // downward placement and conservatively reserves the right text.
                string line; int cursor; buffer(out line,out cursor);
                layout.First=Math.Max(info.Window.Top,info.Cursor.Y-(cursor*2/Math.Max(1,layout.Width)));
                int tailCells=0, tailRows=0;
                for(int i=cursor;i<line.Length;i++) {
                    if(line[i]=='\n') { tailRows++; tailCells+=layout.Width; }
                    else tailCells+=2;
                }
                layout.Last=info.Cursor.Y+tailRows+(tailCells+Math.Max(1,layout.Width)-1)/Math.Max(1,layout.Width);
            }
            layout.Above=Math.Max(0,Math.Min(layout.Rows,layout.First-info.Window.Top));
            layout.Below=Math.Max(0,Math.Min(layout.Rows,info.Window.Bottom-layout.Last));
        }
        static void AddGeometry(Dictionary<string,object> message, Layout? measured=null) {
            Layout layout;
            if (measured.HasValue) layout=measured.Value;
            else if (!MeasureLayout(out layout)) return;
            if(nativeOverlay==null && Json.String(message,"event")!="cancel") {
                int desired=Math.Min(12,Math.Max(0,layout.Rows-(layout.Last-layout.First+1)));
                int missing=Math.Max(0,desired-layout.Below);
                if(missing>0) {
                    Clear();
                    var before=layout.Info;
                    Console.SetCursorPosition(0,before.Window.Bottom);
                    Console.Write(new String('\n',missing));
                    Info after;
                    if(GetConsoleScreenBufferInfo(GetStdHandle(-11),out after)) {
                        int shift=missing-(after.Cursor.Y-before.Window.Bottom);
                        Console.SetCursorPosition(before.Cursor.X,Math.Max(0,before.Cursor.Y-shift));
                        if(restoreEditorLayout!=null) restoreEditorLayout(Math.Max(0,layout.InputRow-shift),layout.InputColumn);
                        else api.GetMethod("InvokePrompt").Invoke(null,new object[]{null,Math.Max(0,layout.First-shift)});
                    }
                    if(!MeasureLayout(out layout)) return;
                }
            }
            message["width"]=Math.Min(512,layout.Width); message["rows"]=Math.Min(512,layout.Rows);
            message["available_rows"]=Math.Min(512,layout.Available);
        }
        static bool Paint(List<object> lines, Layout layout, int width) {
            output = GetStdHandle(-11); Info info=layout.Info;
            int height=lines.Count;
            // Never clip a rendered page: that could hide the selected item.
            if (height<=0 || height>layout.Available || width<=0 || width>=layout.Width) return false;
            int top=layout.Below>=height ? layout.Last+1 : layout.First-height;
            if(nativeOverlay!=null) {
                nativeFrameEligible=nativeOverlay.Paint(lines,top-info.Window.Top,width);
                if(!nativeFrameEligible && (!nativeOverlay.IsConnected || nativeOverlay.Error!=null)) {
                    terminalFallbackReason="companion Terminal paint failed: "+nativeOverlay.Error;
                    nativeOverlay.Dispose(); nativeOverlay=null;
                    Send(new Dictionary<string,object>{{"event","terminal_fallback"},{"terminal_fallback_reason",terminalFallbackReason}});
                }
                return nativeFrameEligible;
            }
            // Ordinary terminals own only newly reserved rows below the input.
            // Never save or restore historical console cells.
            region=new Rect {Left=info.Window.Left,Right=(short)(info.Window.Left+width-1),Top=(short)top,Bottom=(short)(top+height-1)};
            int capacity=48+16*height;
            foreach(object line in lines) if(line is string) capacity+=((string)line).Length;
            var text=new StringBuilder(Math.Min(capacity,8192));
            for(int i=0;i<height;i++) text.Append("\x1b[").Append(top+i-info.Window.Top+1).Append(";1H").Append(lines[i] as string).Append("\x1b[0m");
            text.Append("\x1b[").Append(info.Cursor.Y-info.Window.Top+1).Append(';').Append(info.Cursor.X-info.Window.Left+1).Append("H\x1b]1337;BlueberryFrame\x07");
            paintedLayout=true;
            Console.Write(text.ToString());
            ownedRows.Clear();
            paintedWidth=layout.Width;paintedRows=layout.Rows;paintedFirst=layout.First-info.Window.Top;
            paintedMenuTop=top-info.Window.Top;
            var painted=region;
            bool omitCapture=diagnostic && Environment.GetEnvironmentVariable("BLUEBERRY_NO_HISTORY")=="1"
                && Environment.GetEnvironmentVariable("BLUEBERRY_TEST_OMIT_MENU_OWNERSHIP")=="1";
            if(omitCapture) return true;
            using(var strip=new Readback(width*height)) {
                if(!ReadConsoleOutputW(output,strip.Cells,new Coord(width,height),new Coord(0,0),ref painted)
                        || painted.Left!=region.Left || painted.Right!=region.Right
                        || painted.Top!=region.Top || painted.Bottom!=region.Bottom) return true;
                var chars=new char[width];
                for(int y=0;y<height;y++) {
                    int start=y*width;
                    ownedRows.Add(strip.CopyRow(start,strip.RowLength(start,width),chars));
                }
            }
            return true;
        }
        // Read a bounded strip at a time. Never erase from a stale or
        // clipped snapshot, even when the viewport changes during the read.
        static void AppendOwnedRows(StringBuilder text, Layout layout, bool resized) {
            if (ownedRows.Count==0) return;
            int width=layout.Width;
            if (width<=0) return;
            var window=layout.Info.Window;
            // At stable geometry only the same text at the same location
            // belongs to us. A matching log line elsewhere is shell output.
            int top=window.Top+paintedMenuTop;
            int first=resized ? window.Top : Math.Max(layout.Last+1,top);
            int last=resized ? window.Bottom : Math.Min(window.Bottom,top+ownedRows.Count-1);
            if (first>last) return;
            HashSet<string> fragments=null;
            if (resized) {
                fragments=new HashSet<string>(StringComparer.Ordinal);
                foreach(string row in ownedRows) {
                    for(int offset=0;offset<row.Length;offset+=width)
                        fragments.Add(row.Substring(offset,Math.Min(width,row.Length-offset)).TrimEnd(' ','\0'));
                }
            }
            int batch=Math.Min(last-first+1,Math.Max(1,StripCells/width));
            var chars=resized ? new char[width] : null;
            var handle=GetStdHandle(-11);
            using(var strip=new Readback(width*batch))
            for(int y=first;y<=last;) {
                int count=Math.Min(batch,last-y+1);
                var rect=new Rect {Left=window.Left,Right=window.Right,Top=(short)y,Bottom=(short)(y+count-1)};
                if (!ReadConsoleOutputW(handle,strip.Cells,new Coord(width,count),new Coord(0,0),ref rect)) {
                    if(batch>1) { batch=1; continue; }
                    y++; continue;
                }
                if(rect.Left!=window.Left || rect.Right!=window.Right || rect.Top!=y || rect.Bottom!=y+count-1) { text.Length=0; return; }
                for(int i=0;i<count;i++) {
                    int start=i*width, length=strip.RowLength(start,width);
                    if(length>0 && (resized ? fragments.Contains(strip.CopyRow(start,length,chars))
                                            : strip.Matches(start,length,ownedRows[y+i-top])))
                        text.Append("\x1b[").Append(y+i-window.Top+1).Append(";1H\x1b[0m\x1b[2K");
                }
                y+=count;
            }
        }
        static void Clear(bool forgetLayout=false, bool forKey=false) {
            keyLayout=null;
            if(nativeOverlay!=null) {
                if(forgetLayout) paintedLayout=false;
                bool hadFrame;bool wasVisible=nativeOverlay.Close(out hadFrame);
                if(hadFrame) nativeFrameEligible=wasVisible;
                return;
            }
            // A resize can invalidate the readback after the menu was written.
            // Its geometry still requires editor reflow even without captured rows.
            if(!paintedLayout && ownedRows.Count==0) return;
            try {
                Layout layout;if(!ReadViewport(out layout)) return;
                bool resized=layout.Width!=paintedWidth || layout.Rows!=paintedRows;
                // Before every key, geometry is still needed for reflow even
                // after the preceding key has retired all the menu rows.
                if(!resized && ownedRows.Count==0) return;
                if(!resized) MeasureBuffer(ref layout);
                var text=new StringBuilder();
                AppendOwnedRows(text,layout,resized);
                if(text.Length>0) {
                    text.Append("\x1b[").Append(layout.Info.Cursor.Y-layout.Info.Window.Top+1).Append(';').Append(layout.Info.Cursor.X-layout.Info.Window.Left+1).Append("H");
                    Console.Write(text.ToString());
                }
                // Reuse only the unchanged viewport with a full menu reserve.
                // PrepareFrame still checks the actual size before painting.
                if (forKey && !resized && layout.Below>=12) keyLayout=layout;
                if(resized) {
                    // Reflow the logical edit through PSReadLine itself. A menu
                    // resize must never reconstruct prompt/history from cells.
                    int row=layout.Info.Window.Top+Math.Min(Math.Max(0,paintedFirst),Math.Max(0,layout.Rows-2));
                    ownedRows.Clear();
                    TracePoint("editor_resize_reflow",revision,-1,Stopwatch.GetTimestamp());
                    api.GetMethod("InvokePrompt").Invoke(null,new object[]{null,row});
                    paintedWidth=layout.Width;paintedRows=layout.Rows;
                }
            } catch { TracePoint("editor_resize_reflow_failed",revision,-1,Stopwatch.GetTimestamp()); }
            finally {
                ownedRows.Clear();
                // Clearing pixels and completing a resize are separate events.
                // ConPTY can apply the resize after this Clear but before the
                // next frame. Retain geometry until reflow or explicit dismissal.
                if(forgetLayout) paintedLayout=false;
            }
        }
    }

    // Small strict JSON codec for the bounded direct protocol. Works on CLR 4
    // and CoreCLR without loading System.Web or compiling serializer helpers.
    public static class Json {
        public static long Long(Dictionary<string, object> value, string key) { object item; return value.TryGetValue(key, out item) && item is long ? (long)item : -1; }
        public static string String(Dictionary<string, object> value, string key) { object item; return value.TryGetValue(key, out item) ? item as string : null; }
        // Encode a frame once. Do not allocate a string/list for every nested
        // dictionary, item and character in a session command snapshot.
        public static string Encode(object value) {
            var output = new StringBuilder(256);
            AppendValue(output, value);
            return output.ToString();
        }
        internal static byte[] Frame(Dictionary<string, object> message) {
            // The common acknowledgements have only a handful of fields.
            // This is an initial capacity, not a limit on encoded input.
            var output = new StringBuilder(message.Count <= 7 ? 256 : 512);
            AppendValue(output, message);
            return Encoding.UTF8.GetBytes(output.Append('\n').ToString());
        }
        static void AppendText(StringBuilder output, string text) {
            const string hex = "0123456789abcdef";
            output.Append('"');
            int start=0;
            for(int i=0;i<text.Length;i++) {
                char c=text[i];
                if(c >= ' ' && c!='"' && c!='\\' && !Char.IsSurrogate(c)) continue;
                if(start<i) output.Append(text,start,i-start);
                if(c=='"' || c=='\\') output.Append('\\').Append(c);
                else output.Append("\\u").Append(hex[c>>12]).Append(hex[(c>>8)&15])
                    .Append(hex[(c>>4)&15]).Append(hex[c&15]);
                start=i+1;
            }
            if(start<text.Length) output.Append(text,start,text.Length-start);
            output.Append('"');
        }
        static void AppendValue(StringBuilder output, object value) {
            if(value==null) { output.Append("null"); return; }
            var text=value as string;
            if(text!=null) { AppendText(output,text); return; }
            if(value is bool) { output.Append((bool)value ? "true" : "false"); return; }
            bool comma=false;
            var fields=value as Dictionary<string,object>;
            if(fields!=null) {
                output.Append('{');
                foreach(var pair in fields) {
                    if(comma) output.Append(',');
                    AppendText(output,pair.Key);
                    output.Append(':');
                    AppendValue(output,pair.Value);
                    comma=true;
                }
                output.Append('}'); return;
            }
            var map=value as IDictionary;
            if(map!=null) {
                output.Append('{');
                foreach(DictionaryEntry entry in map) {
                    if(comma) output.Append(',');
                    AppendValue(output,entry.Key);
                    output.Append(':');
                    AppendValue(output,entry.Value);
                    comma=true;
                }
                output.Append('}'); return;
            }
            var sequence=value as IEnumerable;
            if(sequence!=null) {
                output.Append('[');
                foreach(object item in sequence) {
                    if(comma) output.Append(',');
                    AppendValue(output,item);
                    comma=true;
                }
                output.Append(']'); return;
            }
            output.Append(Convert.ToString(value, System.Globalization.CultureInfo.InvariantCulture));
        }
        public static object Parse(string text) { var parser = new Parser(text); object value = parser.Value(0); parser.Space(); if (parser.At != text.Length) throw new InvalidDataException("trailing JSON"); return value; }
        class Parser {
            readonly string text; internal int At;
            // ANSI rows in a single frame all need unescaping. Reuse the
            // builder only inside this parser, never across pipe messages.
            StringBuilder escaped;
            internal Parser(string source) { text=source; }
            internal void Space() { while (At<text.Length && (text[At]==' ' || text[At]=='\r' || text[At]=='\n' || text[At]=='\t')) At++; }
            void Need(char ch) { Space(); if (At>=text.Length || text[At++]!=ch) throw new InvalidDataException("invalid JSON"); }
            internal object Value(int depth) {
                if (depth>32) throw new InvalidDataException("JSON depth"); Space(); if (At>=text.Length) throw new InvalidDataException("truncated JSON"); char c=text[At];
                if (c=='"') return Text();
                if (c=='{') { At++; var result=new Dictionary<string,object>(depth==0 ? 16 : 0); Space(); if (At<text.Length && text[At]=='}') { At++; return result; } do { string key=Text(); Need(':'); result.Add(key,Value(depth+1)); Space(); if (At<text.Length && text[At]=='}') { At++; return result; } Need(','); Space(); } while(true); }
                if (c=='[') { At++; var result=new List<object>(); Space(); if (At<text.Length && text[At]==']') { At++; return result; } do { result.Add(Value(depth+1)); Space(); if (At<text.Length && text[At]==']') { At++; return result; } Need(','); } while(true); }
                if(c=='t' && Literal("true")) return true;
                if(c=='f' && Literal("false")) return false;
                if(c=='n' && Literal("null")) return null;
                int start=At; if(c=='-') At++; while(At<text.Length && text[At]>='0' && text[At]<='9') At++;
                string number=text.Substring(start,At-start); long parsed;
                if (!Int64.TryParse(number,System.Globalization.NumberStyles.AllowLeadingSign,System.Globalization.CultureInfo.InvariantCulture,out parsed) || number=="-" || (number.Length>1 && number[0]=='0') || (number.Length>2 && number.StartsWith("-0",StringComparison.Ordinal))) throw new InvalidDataException("invalid integer");
                return parsed;
            }
            bool Literal(string value) {
                if(text.Length-At<value.Length || string.CompareOrdinal(text,At,value,0,value.Length)!=0) return false;
                At+=value.Length;
                return true;
            }
            string Text() {
                Need('"');
                int start=At;
                StringBuilder result=null;
                while(At<text.Length) {
                    char c=text[At++];
                    if(c=='"') {
                        int length=At-start-1;
                        if(result==null) return text.Substring(start,length);
                        return result.Append(text,start,length).ToString();
                    }
                    if(c<32) throw new InvalidDataException("JSON control");
                    if(c!='\\') continue;
                    if(result==null) {
                        if(escaped==null) escaped=new StringBuilder(Math.Min(text.Length,256));
                        else escaped.Length=0;
                        result=escaped;
                    }
                    result.Append(text,start,At-start-1);
                    if(At>=text.Length) break;
                    c=text[At++];
                    switch(c) {
                        case '"': case '\\': case '/': break;
                        case 'n': c='\n'; break;
                        case 'r': c='\r'; break;
                        case 't': c='\t'; break;
                        case 'b': c='\b'; break;
                        case 'f': c='\f'; break;
                        case 'u':
                            if(At+4>text.Length) throw new InvalidDataException("JSON escape");
                            int code=0;
                            for(int i=0;i<4;i++) {
                                char digit=text[At++];
                                int value=digit>='0' && digit<='9' ? digit-'0'
                                    : digit>='a' && digit<='f' ? digit-'a'+10
                                    : digit>='A' && digit<='F' ? digit-'A'+10 : -1;
                                if(value<0) throw new InvalidDataException("JSON escape");
                                code=code*16+value;
                            }
                            c=(char)code;
                            break;
                        default: throw new InvalidDataException("JSON escape");
                    }
                    result.Append(c);
                    start=At;
                }
                throw new InvalidDataException("unterminated JSON string");
            }
        }
    }
}
