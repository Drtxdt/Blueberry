// Linux pwsh 7.6. Only the PSReadLine owner thread inspects or edits the line.
// The reader is parked in ReadLine while idle. A delayed reply can wake the
// editor, but cannot apply an edit or publish a frame for a different buffer.
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net.Sockets;
using System.Text;
using System.Threading;
using Editor = Microsoft.PowerShell.PSConsoleReadLine;

namespace Blueberry;

public sealed class UnixBridge : IDisposable
{
    static readonly UTF8Encoding Utf8 = new(false, true);
    readonly NetworkStream stream;
    readonly StreamWriter output;
    readonly IDisposable registration;
    readonly string program;
    readonly string[] variables;
    readonly ConsoleKey expand, workbench;
    readonly bool automatic;
    readonly AutoResetEvent ready = new(false);
    string cwd = "", line = "", clear = "";
    int point, column, sequence, below, rows, columns;
    int[] bounds = Array.Empty<int>();
    string[]? pending, visible;
    bool skip, active;
    volatile bool disconnected;
    Process? relay;

    // The profile has already run. Keep its edits and remove only the
    // session-private module directory before a child shell can inherit it.
    // One managed call avoids compiling a PowerShell filter on every start.
    public static UnixBridge Start(string root, string patch, string keys, string trigger, string hub, int auto)
    {
        string? paths = Environment.GetEnvironmentVariable("PSModulePath");
        if (paths != null)
        {
            string modules = Path.Combine(root, "modules");
            string[] entries = paths.Split(':');
            int kept = 0;
            foreach (string entry in entries)
                if (entry != modules) entries[kept++] = entry;
            if (kept != entries.Length)
                Environment.SetEnvironmentVariable("PSModulePath", string.Join(":", entries, 0, kept));
        }
        try
        {
            if (Editor.EditorIntegrationPatch != patch)
                throw new InvalidOperationException("Another PSReadLine module was loaded first.");
            string endpoint = Environment.GetEnvironmentVariable("BLUEBERRY_EDITOR_SOCKET")
                ?? throw new InvalidOperationException("Missing editor socket.");
            string binary = Environment.GetEnvironmentVariable("BLUEBERRY_BIN")
                ?? throw new InvalidOperationException("Missing editor executable.");
            return new UnixBridge(endpoint, binary, keys, trigger, hub, auto != 0);
        }
        finally { StartupHook.Discard(); }
    }

    public UnixBridge(string endpoint, string binary, string keys, string trigger, string hub, bool auto)
    {
        program = binary;
        variables = keys.Split(' ');
        expand = Enum.Parse<ConsoleKey>(trigger);
        workbench = Enum.Parse<ConsoleKey>(hub);
        automatic = auto;
        stream = StartupHook.Take(endpoint);
        try
        {
            output = new StreamWriter(stream, Utf8) { AutoFlush = true, NewLine = "\n" };
            registration = Editor.RegisterEditorIntegration(1, Begin, Clear, Key, After, Refresh, End, Fault);
            Editor.EnableQueuedTextRendering(registration);
            Editor.SetQueuedTextBefore(registration, Clear);
            new Thread(() => Receive(stream)) { IsBackground = true, Name = "Blueberry replies" }.Start();
        }
        catch
        {
            registration?.Dispose();
            stream.Dispose();
            throw;
        }
    }

    void Receive(Stream stream)
    {
        try
        {
            using var reader = new StreamReader(stream, Utf8);
            while (reader.ReadLine() is string message)
            {
                // A notification from an older PATH scan must not replace
                // the current edit's reply in the single pending slot.
                var fields = message.Split('\t', 6);
                if (!int.TryParse(fields[0], out int id) || id != Volatile.Read(ref sequence)) continue;
                Interlocked.Exchange(ref pending, fields);
                ready.Set();
                Editor.RequestEditorRefresh();
            }
        }
        catch (Exception e) when (e is IOException or ObjectDisposedException) { }
        finally
        {
            disconnected = true;
            ready.Set();
            Editor.RequestEditorRefresh();
        }
    }

    void Fault(string reason)
    {
        Dispose();
        Console.Error.WriteLine("Blueberry: pwsh editor disconnected. Native keys restored. Restart Blueberry to retry.");
    }

    public void Dispose()
    {
        End();
        registration.Dispose();
        stream.Dispose();
        CloseRelay();
    }

    static bool Plain(string value)
    {
        foreach (char c in value)
            if (char.IsControl(c)) return false;
        return true;
    }

    static bool ValidName(string name)
    {
        if (name.Length is 0 or > 128) return false;
        foreach (char c in name)
            if (!char.IsLetterOrDigit(c) && !"_+.@-:".Contains(c)) return false;
        return true;
    }

    void Begin(string root, string history)
    {
        cwd = root;
        active = Plain(root) && root.StartsWith('/');
        if (!active) return;
        var packet = new StringBuilder("env");
        foreach (string name in variables)
        {
            packet.Append('\t');
            string? value = Environment.GetEnvironmentVariable(name);
            if (value != null && Plain(value)) packet.Append(value);
        }
        output.WriteLine(packet.ToString());
        var groups = new[] { new StringBuilder(), new StringBuilder(), new StringBuilder(), new StringBuilder() };
        // Never send function bodies, alias definitions or arbitrary variable values.
        using var commands = Editor.GetEditorCommands();
        while (commands.MoveNext())
        {
            var entry = commands.Current;
            int kind = entry[1] switch { "Alias" => 0, "Function" => 1, _ => 2 };
            // Built-in aliases can point at autoloaded cmdlets before their
            // module is imported. Only offer a simple Verb-Noun target.
            if (kind == 0 && entry[2].Contains('-') && ValidName(entry[2]) &&
                groups[2].Length < 9600)
                groups[2].Append(entry[2]).Append(' ');
            if (groups[kind].Length < 9600 && ValidName(entry[0]))
                groups[kind].Append(entry[0]).Append(' ');
        }
        foreach (string name in Environment.GetEnvironmentVariables().Keys)
            if (groups[3].Length < 9600 && ValidName(name))
                groups[3].Append(name).Append(' ');
        packet.Clear().Append("shell");
        foreach (var group in groups) packet.Append('\t').Append(group);
        output.WriteLine(packet.ToString());
    }

    void Clear()
    {
        if (clear.Length == 0) return;
        Console.Write(clear);
        clear = "";
    }

    void Invalidate()
    {
        ++sequence;
        visible = null;
        Interlocked.Exchange(ref pending, null);
    }

    void End()
    {
        active = skip = false;
        Clear();
        Invalidate();
        line = "";
    }

    bool Capture()
    {
        Editor.GetBufferState(out line, out column);
        if (!active || !Plain(line) || line.Length > 8192 ||
            (column < line.Length && char.IsLowSurrogate(line[column]))) return false;
        // The editor can report the first UTF-16 unit of an emoji before
        // the second arrives. Wait for a complete scalar, even in the suffix.
        point = 0;
        for (int i = 0; i < line.Length;)
        {
            if (Rune.DecodeFromUtf16(line.AsSpan(i), out _, out int units)
                    != System.Buffers.OperationStatus.Done) return false;
            if (i < column) ++point;
            i += units;
        }
        return true;
    }

    bool Matches()
    {
        Editor.GetBufferState(out string live, out int position);
        return active && live == line && column == position;
    }

    void Send(string action)
    {
        output.WriteLine($"{action}\t{++sequence}\t{point}\t{cwd}\t{line}");
    }

    void After()
    {
        if (skip) { skip = false; return; }
        Invalidate();
        if (!automatic || !Capture() || line.Length == 0) return;
        // On Unix reading CursorTop can query the terminal. Do that here,
        // before the ReadKey thread owns stdin, never from the refresh callback.
        bounds = Editor.GetEditorBufferBounds();
        below = bounds[1] - Console.CursorTop;
        rows = Console.WindowHeight;
        columns = Console.WindowWidth;
        output.WriteLine($"size\t{columns}\t{rows}");
        Send("auto");
    }

    void Refresh()
    {
        if (disconnected) throw new IOException();
        var reply = Interlocked.Exchange(ref pending, null);
        if (reply == null || !int.TryParse(reply[0], out int id) || id != sequence || !Matches()) return;
        if (reply.Length == 2 && reply[1] == "refresh")
        {
            Send("auto");
            return;
        }
        Clear();
        visible = null;
        if (reply.Length != 6 || reply[1] != "list" ||
            !int.TryParse(reply[4], out int height) || height is < 1 or > 32) return;
        if (rows != Console.WindowHeight || columns != Console.WindowWidth) return;
        int shift = Math.Max(0, bounds[1] + height + 1 - rows);
        if (shift > bounds[0] || below < 0) return;
        if (shift > 0)
        {
            // CSI S shifts the content, not the cursor. Move both by the
            // same amount without asking ReadKey for a fresh cursor report.
            Console.Write($"\x1b[{shift}S\x1b[{shift}A");
            for (int i = 0; i < 3; i++) bounds[i] -= shift;
            Editor.RelocateEditorRow(bounds[2]);
        }
        var down = below == 0 ? "" : $"\x1b[{below}B";
        var up = below == 0 ? "" : $"\x1b[{below}A";
        Console.Write(down + reply[5] + up);
        clear = down + "\u001b7" + string.Concat(Enumerable.Repeat("\x1b[1B\x1b[1G\x1b[2K", height)) + "\u001b8" + up;
        visible = reply;
    }

    void Apply(string offset, string text)
    {
        if (!int.TryParse(offset, out int chars) || chars < 0 || !Plain(text) || !Matches()) return;
        int units = 0;
        foreach (var rune in text.EnumerateRunes())
        {
            if (chars == 0) break;
            --chars;
            units += rune.Utf16SequenceLength;
        }
        if (chars != 0) return;
        Editor.Replace(0, line.Length, text);
        Editor.SetCursorPosition(units);
    }

    void CloseRelay()
    {
        var process = relay;
        relay = null;
        if (process == null) return;
        try { process.StandardInput.Dispose(); }
        catch (IOException) { }
        process.Dispose();
    }

    void Manual(string action)
    {
        Invalidate();
        if (!Capture()) return;
        try
        {
            if (relay == null || relay.HasExited)
            {
                CloseRelay();
                relay = Process.Start(new ProcessStartInfo(program)
                {
                    UseShellExecute = false, RedirectStandardInput = true, RedirectStandardOutput = true,
                    StandardInputEncoding = Utf8, StandardOutputEncoding = Utf8,
                    ArgumentList = { "__editor", "relay" }
                }) ?? throw new IOException();
            }
            relay.StandardInput.WriteLine($"{action}\t{point}\t{cwd}\t{line}");
            relay.StandardInput.Flush();
            string? edit = relay.StandardOutput.ReadLine();
            if (edit == null) CloseRelay();
            else if (edit.Split('\t', 2) is [var at, var text]) Apply(at, text);
        }
        catch (IOException)
        {
            // An interrupt can close the foreground process group. Never
            // replay the keystroke or apply a reply to a later prompt.
            CloseRelay();
        }
    }

    bool Key(ConsoleKeyInfo? key, object? binding, bool native)
    {
        skip = false;
        if (!active || !native || key is not { Modifiers: 0 } k) { Invalidate(); return false; }
        var action = (binding as Delegate)?.Method.Name;
        if ((k.Key == expand || k.Key == workbench) && binding == null)
        {
            Manual(k.Key == expand ? "menu" : "hub");
            return skip = true;
        }
        if (visible != null && Matches())
        {
            if (k.Key == ConsoleKey.Escape && action is null or "RevertLine" or "Chord")
            {
                Invalidate();
                return skip = true;
            }
            if (k.Key == ConsoleKey.Tab && action is "Complete" or "MenuComplete" or "TabCompleteNext")
            {
                Send("accepted");
                Apply(visible[2], visible[3]);
                Invalidate();
                return skip = true;
            }
            if ((k.Key == ConsoleKey.UpArrow && action is "PreviousHistory" or "HistorySearchBackward") ||
                (k.Key == ConsoleKey.DownArrow && action is "NextHistory" or "HistorySearchForward"))
            {
                visible = null;
                Send(k.Key == ConsoleKey.UpArrow ? "prev" : "next");
                // A queued Tab must never use the previous row.
                var start = Stopwatch.GetTimestamp();
                while (visible == null && Stopwatch.GetElapsedTime(start).TotalMilliseconds < 15)
                {
                    Refresh();
                    if (visible == null) ready.WaitOne(1);
                }
                return skip = true;
            }
        }
        Invalidate();
        return false;
    }
}
