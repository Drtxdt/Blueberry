# Session-private PSReadLine

`upstream.json` fixes the source commits and archive SHA-256 values for 2.0.0
and 2.4.5. The MIT license is preserved in `LICENSE.txt` and each embedded
module. `patches/` adjusts the upstream input loop and redraw threshold; `EditorIntegration.cs`
implements the common version 1 contract. Without a registration the original
editor loop and key handlers remain in control.

With Windows PowerShell 5.1 and the private 2.4.5 editor, the terminal layout
lookup reuses one in-memory process snapshot for the parent chain. It preserves
the original visible-window, Explorer and console checks, the 20-hop limit and
the thread-zero fallback. The lookup disposes of the snapshot before returning.
It does not log or cache the process list. PowerShell 7 keeps the upstream
per-parent lookup. The 2.0.0 editor does not perform this lookup.

On Windows, install .NET SDK 8.0.425, Python 3 and Git, then run:

```powershell
python scripts/prepare-editor.py
cargo build --release --locked
```

The preparation script verifies source archives, applies the reviewable patch,
builds both modules, and records every shipped file digest in
`target/private-editor/manifest.json`. Cargo rejects a missing or stale manifest
or any changed asset. Compilation never happens at product startup. Runtime
assets are installed atomically in a content-addressed session resource cache.
`global.json` pins the compiler SDK for both platforms and participates in
the cache key. The SDK must not append the enclosing Git revision to module
or bridge versions. The release package identifies the Blueberry revision.
`blueberry doctor --json` includes the embedded module identities under
`build.private_editors`, and the active module identity under `editor`.

`blueberry run --host-mode direct --psreadline-version auto|2.0.0|2.4.5`
selects the private baseline. `auto` uses supported module discovery; a loaded
assembly is never replaced. A different loaded module or missing interface
uses the existing compatibility adapter and records the fallback reason.
The Windows default host is `direct`; `--host-mode nested` remains available.

The refresh signal is an AutoResetEvent owned for the PSReadLine singleton's
lifetime. Only the outer input loop waits on it. Nested key reads (search,
chords, numeric arguments) and Vi command mode do not enter refresh callbacks.
The editor thread owns callbacks, buffer reads, replacement and console output.
Callback exceptions unregister the integration. A read-line session ends before
command execution; revisions reject results from preceding prompts.

The file bootstrap first prepares only bridge/protocol methods while the shell
loads module options. This pass never touches the editor type. After assembly
identity verification and normal shell-thread type initialization, a finite
background pass asks the CLR to
prepare selected initialization, editing and painting methods. It invokes no
editor methods and performs no console I/O; normal CLR compilation remains the
fallback. The public `ReadLine` entry and console initialization are prepared
before rendering helpers. This overlaps first-use JIT work with the remainder
of shell startup without moving editor initialization ahead of profiles.
It is not an idle polling thread. Isolated probes can compare it with
`BLUEBERRY_TEST_DISABLE_PREJIT=1`; formal matrices reject that override.

Incoming ordinary frames are coalesced only after revision/frame-order checks.
Workbench frames and edit/control replies retain their receive order. An edit
requires either the displayed candidate's pending acceptance identity or the
current explicit form confirmation, as well as the expected buffer and cursor.
Invalid replies leave the current visible candidate intact.

The direct renderer ends its single menu/cursor write with the inert private
OSC 1337 action `BlueberryFrame`. Legacy ConPTY synchronously flushes the real
backing buffer before forwarding OSC 1337 actions. Terminals that do not know
this action ignore it; it requests no reply and changes no input mode. Newer
ConPTY implementations pass output through directly. The isolated
`console_output_transport_experiment` test compares APIs, batch-only output and
this boundary; its result is diagnostic and cannot replace complete-menu timing.

Performance qualification requires trace-disabled measurements of the final
EXE, its embedded DLL digests, and the same probe and fixtures. Functional test
timeouts and small delay-injection samples are not performance acceptance.
Windows Terminal IME/clipboard/visual checks remain separate required evidence.

Patch v1.1 adds `GetEditorCommands`: a lazy enumeration of current aliases,
functions and cmdlets, advanced only on the active editor thread. The bridge
sends at most 64 records per approximately 2 ms batch, wakes the next safe point,
and disposes the enumerator on prompt exit. Begin/snapshot/offset identities
reject stale or reordered batches; incomplete enumeration retains the previous
complete snapshot. Function bodies are never transmitted.

Patch v1.2 adds `GetEditorBufferBounds`, read-only absolute console rows
covering the prompt and edited buffer, followed by the input origin row/column.
Both baselines use their own cell
width and continuation-prompt rules; the API is restricted to the active editor
thread. Direct menus use the actual free rows below/above this region, and
reflow without restarting their completion query. Legacy editors without the
optional API retain conservative downward-only placement.

Patch v1.11 lets the Windows bridge pass the console buffer width and cursor
row from a single viewport read to `GetEditorBufferBoundsForViewport`. The
snapshot applies only to that call. The editor uses its normal wrapping rules
and reuses the cursor point when the edit ends there. The original getter
still reads the editor console directly, as do custom console implementations.

Navigation advances the interaction revision while retaining the active source
query revision. Candidate identities survive partial refreshes; only final
results can remove the selection. Arrow bursts are queued until each response
is painted; explicit Tab acceptance drains that queue within its bounded wait.
Typing, cancellation and disconnect discard queued navigation. Overlay painting
also saves the unpainted viewport so a resize cannot leave reflowed menu cells
behind when the original rectangle no longer exists.
`RestoreEditorLayout(row, column)` then re-renders the existing input with the
editor's own logical-line layout at the restored origin. It only runs on the
active editor thread and does not modify text, cursor offset, undo or history.

A separate hidden NoProfile process reads system module export metadata with
autoload disabled only in that helper. It never imports modules or invokes their
commands. Live session definitions override declarations. Both sources are
session-local and reported by doctor; Ctrl+Alt+C refreshes both sources while
respecting custom bindings. Metadata discovery has a deadline and is cancelled
when the session exits or a replacement discovery begins.

Patch v1.3 lets the bridge opt into fewer redraws between consecutive
unmodified, unbound printable keys already in the outer input queue. Each
key still runs through the original handler, including its undo bookkeeping.
There is no timer or wait for a future key. The final character renders
normally. The optimization leaves the upstream policy in place for a
selection, surrogate, modified key, custom binding, Vi command mode or
screen reader mode. A printable Blueberry shortcut disables the extra
coalescing for the registration.

Patch v1.6 uses the existing bounded, nonblocking console read after a
blocking read wakes up on printable text. A single paste can otherwise
trigger an extra parse, paint and completion for just its first character.
The reader stops collecting at the first non-text or modified key, when no
more input is available, or at the existing 2 ms budget check. It never waits
for a future character. Only the outer editor loop can opt in, with the queued
text callback enabled. Vi mode, an active selection, nested key reads and
the 2.4.5 screen reader path retain the upstream read policy. Key bindings,
editing, undo and dispatch remain on the editor thread.

Patch v1.7 checks the original modifier flags before grouping printable
input. Converting a normalized chord back to a console key can lose Shift
on punctuation. The reader now recognizes a single printable character
or Spacebar directly, leaving chord conversion to the editor thread.
Uppercase ASCII still follows PSReadLine's inferred Shift rule.

Patch v1.8 adds `RelocateEditorRow(row)` for a Linux terminal scroll that
keeps the prompt and wrapping intact. A refresh callback can move the
editor origin to the new row without asking for console input while
`ReadKey` is active. Windows continues to use the resize and render path.

Patch v1.9 lets the Windows reader check for more available input on
returning from a time-limited text batch. The editor dispatches the batch
down to its last unbound printable key before signalling the reader.
That key stays in the queue during the handoff, so an empty console
cannot send the worker into a blocking read. Each pass keeps the original
time limit and ends on a non-text key. The final key still renders through
PSReadLine. A single keystroke and the Unix read path are unchanged.

Patch v1.10 uses [PeekConsoleInputW](https://learn.microsoft.com/en-us/windows/console/peekconsoleinput)
on the Windows read worker only after a printable wakeup and a successful
native availability check. It counts consecutive ordinary key presses in
at most 64 queued records. A matching key release adds no count. Controls,
modifiers, repeats, non-ASCII text and other event types end the prefix.
The temporary record array is cleared before returning. No event data is
logged. A hint lives only for the remainder of the current bounded pass.
PSReadLine still reads every key via its original console and character
map. Custom console readers, empty queues and Unix retain their checks.

Patch v1.13 converts the normalized chord once for an active key callback
and reuses that value for native dispatch within the same input iteration.
The original PSKeyInfo still drives binding lookup and modifier handling.
Consumed keys skip dispatch. If a callback fails, the integration unregisters
and the editor converts and dispatches the current key itself. No converted
key is retained across nested reads, shortcuts or later prompts.

Patch v1.14 reduces console-server calls when the Windows reader wakes
up to a backlog of ordinary pasted text. The editor snapshots printable
bindings before signalling the worker. The first key of a peeked prefix
still goes through the original reader. Its value must match the peek,
and a second peek must now start with its matching release. A cached
repeat leaves the press at the front and fails that check.

Within the existing read budget the worker can then issue one
[ReadConsoleInputW](https://learn.microsoft.com/en-us/windows/console/readconsoleinput)
for that release and 3–31 verified pairs. Both peeks limit the count.
Unpaired events, bindings, repeat counts, modifiers, IME input, non-ASCII
text and other event types stop the prefix. The console has a single
reader here. Custom readers, nested reads, Vi, selections, the 2.4.5
screen reader path and Unix keep their prior policies.

Only records actually returned enter the character map. The fallback
for a changed queue follows the [Desktop CLR](https://github.com/microsoft/referencesource/blob/main/mscorlib/system/console.cs#L1336-L1407)
and [modern .NET](https://github.com/dotnet/runtime/blob/v10.0.0/src/libraries/System.Console/src/System/ConsolePal.Windows.cs#L179-L238)
key filters. Each key still passes through the editor's usual bindings,
undo and dispatch. The temporary record array is cleared on every exit.

Patch v1.15 finishes a pending PSReadLine render before the editor's
after-key callback when the outer input queue drains. A burst of text
followed by more than ten cursor movements could leave just the first
character visible until the next edit. The final frame uses PSReadLine's
usual renderer, cursor and accessibility settings. The integration leaves
already painted frames, inactive sessions and accepted lines alone.

Patch v1.16 sizes the Windows lookahead for 64 key presses and their
releases. ConPTY commonly emits both events for each character. A long
line could fill the old 64-record window halfway through the text, leaving
the reader to fetch the remaining characters individually. The second
peek can now validate up to 63 additional pairs after the native read.
The ordinary key hint is still capped at 64 even if all releases are
absent. The two-millisecond budget, binding checks and clearing of the
temporary array on every exit are unchanged.

Patch v1.17 builds a fixed table for 69 unmodified printable ASCII characters
in the Windows burst reader. The table uses synthetic keys and the pinned
editor's own conversions. It never stores user input. Each key still passes
through the character map, live binding lookup and individual dispatch.
The resolved value is reused only for an unbound key that came from the
table. Modifier keys, uppercase letters, non-ASCII input and command keys
use the original conversion. The ordinary read budget and undo rules are
unchanged. [Synthetic tests](../../tests/editor-burst.ps1) compare the key
and its dispatch value with the original editor for both versions.

Patch v1.18 adds two optional timestamps to the Windows diagnostic trace.
The worker records the first decoded key entering an empty queue and the end
of that read. The first dispatch takes the pair through the existing key-ready
handoff. The bridge attaches it to the existing query alongside the original
five dispatch clocks. A queued key without a fresh pair has no read interval.
The timestamps contain no key codes or text. Tracing leaves the read budget,
queue, bindings and undo handling unchanged.

[Trace analysis](../../scripts/analyze-editor-trace.py) rejects incomplete,
duplicate and out-of-order read pairs. The input writer and the console reader
can run concurrently, so the gap from write completion to decoding is signed.
This interval includes any console and scheduling delays. It cannot identify
time spent inside the OS by itself.

Patch v1.19 uses the same synthetic table when a blocking read wakes as
when input was already queued. The character map still resolves any escape
sequence first. Reuse requires the active Windows burst reader, an ordinary
unmodified ASCII key and an unbound entry in the binding snapshot. Dispatch
still checks live bindings. This avoids one key object and its conversion
on a common path without changing how the worker waits for input.

Patch v1.20 groups the rendered text, color changes and trailing spaces
into one write for a single Windows VT line. It uses the original write
sequence if clearing a previous line requires a cursor move. This path
requires the active queued text integration and Windows editing mode.

After a built-in Backspace or Delete of a full selection, the editor can
clear the selection flag when a fresh render has already erased the line.
Deferred renders, partial selections and custom actions retain the usual
cleanup. The ConPTY comparison checks the resulting text and cursor in
the original and embedded editors, including undo and redo.

The private module builder fills the C# patch marker from upstream.json.
The Linux adapter uses the same identifier. It still checks the loaded
module before opening a session. If a different PSReadLine module loads
first, the adapter will report the mismatch.
