"""Separate Fish input echo from visible suggestions in a controlled PTY.

This short diagnostic replays synthetic input offline. It cannot qualify a
release or replace the uninstrumented eight-mode performance measurements.
"""
import argparse
import hashlib
import json
import os
import runpy
import shutil
import statistics
import subprocess
import tempfile
from pathlib import Path

from unix_pwsh_screen import TerminalScreen

BENCH = runpy.run_path(str(Path(__file__).with_name("benchmark-unix.py")))
SCENARIOS = ("git", "cargo")
ORDER = ("native", "manual", "auto", "auto", "manual", "native")
PREFIXES = tuple(BENCH["TASKS"][kind].encode() for kind in SCENARIOS)


class RecordingTerminal(BENCH["Terminal"]):
    def __init__(self, *args):
        self.chunks = []
        self.edits = []
        super().__init__(*args)

    def read(self, expected, *args, **kwargs):
        offset = 0

        def record(data):
            nonlocal offset
            self.chunks.append((self.received, data[offset:]))
            offset = len(data)
            return expected(data) if callable(expected) else expected in data

        return super().read(record, *args, **kwargs)

    def write(self, data):
        started = super().write(data)
        if data.startswith(PREFIXES):
            self.edits.append((data.decode(), started, len(self.chunks)))
        return started

    def sample(self, kind, index, automatic):
        before = len(self.edits)
        line = BENCH["TASKS"][kind] + f"ssbeta-{kind}-{index}"
        if automatic:
            times = self.measure(kind, index)
        else:
            # No completion trigger. Drain the same editor's ordinary echo.
            self.write(line.encode())
            self.read(b"\x00", .065, partial=True)
            self.cancel()
            times = None
        if len(self.edits) != before + 1 or self.edits[-1][0] != line:
            raise RuntimeError("Unexpected benchmark input")
        self.edits[-1] += (len(self.chunks), times)

    def replay(self):
        # Keep terminal emulation out of the timed path. A prediction past
        # the cursor or the same string in the preview is not input echo.
        vt = TerminalScreen(120, 30)
        pos = 0
        for line, start, begin, end, menu in self.edits:
            while pos < begin:
                vt.feed(self.chunks[pos][1])
                pos += 1
            echo = None
            while pos < end:
                stamp, chunk = self.chunks[pos]
                pos += 1
                vt.feed(chunk)
                cursor = vt.screen.cursor
                row = vt.screen.buffer[cursor.y]
                if cursor.x >= len(line) and "".join(
                    row[x].data for x in range(cursor.x - len(line), cursor.x)
                ) == line:
                    echo = (stamp - start) / 1e6
                    break
            yield line.split()[0], echo, menu


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(exe, samples, mode):
    with tempfile.TemporaryDirectory(prefix="bb-fish-echo-") as name:
        root = Path(name)
        BENCH["fixture"](root)
        terminal = RecordingTerminal(exe, "fish-auto" if mode != "manual" else "fish",
                                     root, root / "cache", mode != "native")
        try:
            terminal.cancel()
            if mode != "native":
                terminal.index_state("cold")
            for i in range(samples + 1):
                for kind in SCENARIOS:
                    terminal.sample(kind, i % 10, mode == "auto")
        finally:
            terminal.close()
        return list(terminal.replay())


def summarize(rows, count):
    for kind in SCENARIOS:
        values = [(echo, times) for name, echo, times in rows[len(SCENARIOS):] if name == kind]
        if len(values) != count or any(echo is None for echo, _ in values):
            raise RuntimeError(f"Incomplete {kind} input echo. Raw observations retained.")
        stages = {"echo": [echo for echo, _ in values]}
        if values[0][1] is not None:
            stages["first"] = [times[0] for _, times in values]
            stages["first_minus_echo"] = [times[0] - echo for echo, times in values]
        print(kind, {k: [round(statistics.median(a), 3), round(BENCH["p95"](a), 3)]
                     for k, a in stages.items()})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--samples", type=int, default=100)
    opts = parser.parse_args()
    if not 1 <= opts.samples <= 300:
        parser.error("Choose 1 to 300 samples per scenario per session")
    if not (shell := shutil.which("fish")):
        parser.error("Fish is required on PATH")
    exe = BENCH["isolated_build"](parser, opts.exe.resolve(strict=True))
    fish = Path(shell).resolve(strict=True)
    report = dict(diagnostic_only=True, exe_sha256=digest(exe), fish_sha256=digest(fish),
                  version=subprocess.check_output([fish, "--version"], text=True, timeout=5,
                                                  env=dict(PATH=os.environ["PATH"], LC_ALL="C.UTF-8")).strip(),
                  samples=opts.samples, units="ms", order=ORDER, runs=[], status="incomplete")
    with opts.output.open("x", encoding="utf-8") as out:
        try:
            for mode in ORDER:
                rows = run(exe, opts.samples, mode)
                report["runs"].append(dict(mode=mode, warmup=rows[:len(SCENARIOS)],
                                           samples=rows[len(SCENARIOS):]))
                print(mode, "P50 / P95 (ms)", flush=True)
                summarize(rows, opts.samples)
            if digest(exe) != report["exe_sha256"] or digest(fish) != report["fish_sha256"]:
                raise RuntimeError("A program changed during measurement")
            report["status"] = "completed"
        finally:
            json.dump(report, out)
            out.write("\n")


if __name__ == "__main__":
    main()
