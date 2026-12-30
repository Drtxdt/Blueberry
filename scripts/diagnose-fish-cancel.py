"""Check whether Ctrl+C leaves text in a clean Fish editor during a burst.

This is a diagnostic, independent of the performance matrix. Use disposable
PTYs, no profiles and a read-only F8 binding. Never send Enter. Save only
counts, lengths, timings, result flags and digests. A complete run may
contain unsafe outcomes, which return a nonzero exit code.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import shutil
import sys
import tempfile
import termios
import time

from unix_pwsh_screen import TerminalScreen

BENCH = runpy.run_path(str(Path(__file__).with_name("benchmark-unix.py")))
ORDER = ("native", "manual", "auto", "auto", "manual", "native", "manual", "auto", "native")
DELAYS = (0.25, 1, 2, 4, 7, 12, 20, "echo")
F8 = b"\x1b[19~"
MARKER = b"\x1b]823;read\x07"
PROBE = r"""
function __blueberry_read_buffer
    begin
        commandline -C
        commandline -b
    end >"$HOME/point"
    printf '\e]823;read\a' >&2
end
bind --user -M default \e\[19~ __blueberry_read_buffer
"""
# In this opt-in diagnostic, observe the Shell's own cancellation event.
# Do not bind Ctrl+C or install a signal handler. The file lives only in the
# disposable session. Neither process IDs nor terminal contents are reported.
OBSERVER = r"""
printf '%s\n' "$fish_pid" >"$HOME/cancel-observer"
function __blueberry_count_cancel --on-event fish_cancel
    printf x >>"$HOME/cancel-observer"
end
"""
WRAPPER = r"""
args = sys.argv[1:]
if native:
    if args != ["--no-config", "-i"]:
        raise RuntimeError("Expected clean native Fish")
    args.extend(["-C", probe])
else:
    i = args.index("-C") + 1
    if args[i].count("function __blueberry_edit\n") != 1:
        raise RuntimeError("Expected the enhanced Fish adapter")
    args[i] += "\n" + probe
os.execv(fish, [fish, *args])
"""


def schedule(mode):
    delays = DELAYS + (("menu",) if mode == "auto" else ())
    return (delays + delays[::-1]) * 2


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def menu_visible(data, target):
    frame = BENCH["ansi"].sub(b"", data.rsplit(b"\x1b7", 1)[-1])
    return (b"1/3 " in frame and b"F7 " in frame
            and all(target + suffix in frame for suffix in (b"a", b"b", b"c")))


def classify(line, cleared, following):
    cursor, text = cleared
    position, after = following
    return dict(length=len(text), cursor=cursor, full=text == line,
                empty=cleared == (0, ""), next_length=len(after), next_cursor=position,
                next_clean=following == (1, "X"), appended=bool(text) and after == text + "X")


class CancelObserver:
    def __init__(self, root):
        self.path = root / "cancel-observer"
        pid, sep, _ = self.path.read_bytes().partition(b"\n")
        if not sep or not pid.isdigit() or int(pid) < 1:
            raise RuntimeError("Missing Fish observer")
        self.pid = int(pid)

    def count(self):
        owner, sep, events = self.path.read_bytes().partition(b"\n")
        if owner != str(self.pid).encode() or not sep or events.strip(b"x"):
            raise RuntimeError("Invalid Fish observer record")
        return len(events)

    def in_foreground(self, fd):
        return os.tcgetpgrp(fd) == os.getpgid(self.pid)

    def report(self, before, after, foreground):
        final = self.count()
        if not before <= after <= final:
            raise RuntimeError("Fish observer count regressed")
        return dict(fish_foreground_before_interrupt=foreground,
                    events_before_read=after - before, events_total=final - before)


class Editor(BENCH["Terminal"]):
    observer = None

    def __init__(self, *args, progress):
        self.progress = progress
        self.packets = []
        super().__init__(*args)

    def write(self, data):
        if b"\r" in data or b"\n" in data:
            raise RuntimeError("Refusing to submit a diagnostic buffer")
        return super().write(data)

    def request_exit(self):
        self.drain(.035)
        self.write(b"\x04")

    def respond(self, part):
        self.packets.append(part)
        super().respond(part)

    def drain(self, seconds):
        self.read(b"\x00", seconds, partial=True)

    def snapshot(self):
        point = self.root / "point"
        point.unlink(missing_ok=True)
        self.write(F8)
        self.read(MARKER, timeout=1.5)
        self.drain(.008)
        cursor, line = point.read_bytes().decode().split("\n", 1)
        if not cursor.isdigit() or not line.endswith("\n"):
            raise RuntimeError("Invalid Fish snapshot")
        return int(cursor), line[:-1]

    def expect(self, text):
        cursor, actual = self.snapshot()
        if (cursor, actual) != (len(text), text):
            self.progress.update(expected_length=len(text), actual_length=len(actual), cursor=cursor)
            raise RuntimeError("Unexpected initial Fish buffer")

    def wait_echo(self, start, line):
        # Feed each block once. Check the cursor row, excluding suggestions
        # to its right and the menu below it.
        screen = TerminalScreen(120, 30)
        for part in self.packets[:start]:
            screen.feed(part)
        offset = 0

        def visible(data):
            nonlocal offset
            screen.feed(data[offset:])
            offset = len(data)
            cursor = screen.screen.cursor
            return screen.screen.display[cursor.y][:cursor.x].endswith(line)

        self.read(visible, timeout=2)

    def attempt(self, index, delay):
        target, line = BENCH["task_input"]("cargo", index % 10)
        self.progress.update(ordinal=index + 1, delay=delay, step="prefix")
        self.write(line[:1])
        self.drain(.016)
        self.expect(line[:1].decode())
        if self.observer:
            before = self.observer.count()
        start = len(self.packets)
        self.progress["step"] = "burst"
        sent = self.write(line[1:])
        if delay == "echo":
            self.progress["step"] = "echo"
            self.wait_echo(start, line.decode())
        elif delay == "menu":
            self.progress["step"] = "menu"
            self.read(lambda data: menu_visible(data, target.encode()), timeout=2)
        else:
            time.sleep(delay / 1000)
        self.progress["step"] = "interrupt"
        attrs = termios.tcgetattr(self.fd)
        enabled = bool(attrs[3] & termios.ISIG) and attrs[6][termios.VINTR] == b"\x03"
        if self.observer:
            foreground = self.observer.in_foreground(self.fd)
        cancelled = self.write(b"\x03")
        self.drain(.065)
        self.progress["step"] = "after_interrupt"
        if self.observer:
            after = self.observer.count()
        cleared = self.snapshot()
        self.progress["step"] = "next_character"
        self.write(b"X")
        self.drain(.024)
        row = classify(line.decode(), cleared, self.snapshot())
        row.update(delay=delay, actual_ms=(cancelled - sent) / 1e6, vintr_enabled=enabled)
        if self.observer:
            row.update(self.observer.report(before, after, foreground))
        return row

    def reset_line(self):
        self.progress["step"] = "reset"
        self.write(b"\x15")
        self.drain(.012)
        self.expect("")


def session(exe, fish, mode, run, *, observe_cancel=False):
    progress = run["progress"] = dict(step="start")
    with tempfile.TemporaryDirectory(prefix="bb-fish-cancel-") as tmp:
        root = Path(tmp)
        BENCH["fixture"](root)
        probe = PROBE + OBSERVER if observe_cancel else PROBE
        wrapper = root / "tools/fish"
        wrapper.write_text(f"#!{sys.executable}\nimport os, sys\nfish = {str(fish)!r}\n"
                           f"native = {mode == 'native'}\nprobe = {probe!r}\n" + WRAPPER)
        wrapper.chmod(0o700)
        path = os.environ["PATH"]
        try:
            os.environ["PATH"] = str(wrapper.parent) + os.pathsep + path
            name = "fish-auto" if mode == "auto" else "fish"
            terminal = Editor(exe, name, root, root / "cache", mode != "native",
                              progress=progress)
            try:
                progress["step"] = "prepare"
                terminal.cancel()
                if mode != "native":
                    terminal.index_state("cold")
                terminal.expect("")
                if observe_cancel:
                    terminal.observer = CancelObserver(root)
                for i, delay in enumerate(schedule(mode)):
                    run["attempts"].append(terminal.attempt(i, delay))
                    terminal.reset_line()
                progress.clear()
                progress["step"] = "exit"
            finally:
                terminal.close()
            del run["progress"]
        finally:
            os.environ["PATH"] = path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--observe-cancel", action="store_true",
                        help="Also sample the foreground group and Fish cancel events. "
                             "This adds a listener and can affect timings.")
    opts = parser.parse_args()
    if not (shell := shutil.which("fish")):
        parser.error("Fish is required on PATH")
    exe = BENCH["isolated_build"](parser, opts.exe.resolve(strict=True))
    fish = Path(shell).resolve(strict=True)
    report = dict(diagnostic_only=True, exe_sha256=digest(exe), fish_sha256=digest(fish),
                  driver_sha256=digest(Path(__file__)), units="ms", order=ORDER,
                  observe_cancel=opts.observe_cancel, runs=[], status="incomplete")
    unsafe = 0
    with opts.output.open("x", encoding="utf-8") as out:
        try:
            for mode in ORDER:
                rows = []
                run = dict(mode=mode, attempts=rows)
                report["runs"].append(run)
                session(exe, fish, mode, run, observe_cancel=opts.observe_cancel)
                failures = sum(not (r["empty"] and r["next_clean"] and r["vintr_enabled"])
                               for r in rows)
                print(mode, len(rows), "attempts,", failures, "unsafe", flush=True)
                unsafe += failures
            if digest(exe) != report["exe_sha256"] or digest(fish) != report["fish_sha256"]:
                raise RuntimeError("A program changed during measurement")
            report.update(status="completed", unsafe=unsafe)
        except Exception as exc:
            report["error"] = type(exc).__name__
            raise SystemExit(f"Fish diagnostic incomplete ({type(exc).__name__})") from None
        finally:
            json.dump(report, out, allow_nan=False)
            out.write("\n")
    return int(bool(unsafe))


if __name__ == "__main__":
    sys.exit(main())
