"""Locate recurring Fish input delays by changing one part of the test sequence.

Run only in separate PTYs after qualification. Never publish terminal bytes,
process IDs, paths or command lines. No timings in this report are gates.
"""
import argparse
import json
import os
from pathlib import Path
import runpy
import shutil
import tempfile
import time

ECHO = runpy.run_path(str(Path(__file__).with_name("diagnose-fish-input.py")))
BENCH = ECHO["BENCH"]
digest = ECHO["digest"]
TASKS = tuple(BENCH["TASKS"])
BLOCK = "ABDCBCADCDBADACB"
ORDER = BLOCK + BLOCK[::-1]


def sequence(arm):
    tasks = list(TASKS)
    if arm == "C":
        tasks[0], tasks[2] = tasks[2], tasks[0]
    for ordinal in range(11):
        # Ordinal zero is a separate warmup for each task.
        digit = (ordinal - 1 + (3 if arm == "B" else 0)) % 10 if ordinal else 0
        for task in tasks:
            yield task, ordinal, digit


def counters(process):
    # Sample the foreground Fish main thread, not the overlay or the PTY.
    # Kernel counters may be unavailable on restricted Linux hosts.
    try:
        cpu, wait, _ = map(int, (process / "schedstat").read_bytes().split())
        io = dict(line.split(":") for line in (process / "io").read_text().splitlines())
        return cpu, wait, int(io["syscr"]), int(io["syscw"])
    except (OSError, KeyError, ValueError):
        return None


class OrderTerminal(ECHO["RecordingTerminal"]):
    process = None
    measuring = False

    def write(self, data):
        # Bracket only the edit, stopping before the navigation timer starts.
        if self.measuring and data == BENCH["DOWN"]:
            self.after = counters(self.process)
            self.measuring = False
        stamp = BENCH["Terminal"].write(self, data)
        if self.measuring and self.started is None:
            self.started = stamp
        return stamp

    def observe(self, task, digit):
        _, line = BENCH["task_input"](task, digit)
        start = len(self.chunks)
        self.started = self.after = None
        self.measuring = True
        before = counters(self.process)
        times = self.measure(task, digit)
        if self.measuring or self.started is None:
            raise RuntimeError("Missing edit or navigation boundary")
        self.edits.append((line.decode(), self.started, start, len(self.chunks), times))
        if before is None or self.after is None:
            return None
        delta = [y - x for x, y in zip(before, self.after)]
        if min(delta) < 0:
            raise RuntimeError("Fish counter regressed")
        return dict(cpu_ms=delta[0] / 1e6, wait_ms=delta[1] / 1e6,
                    reads=delta[2], writes=delta[3])


def session(exe, fish, arm):
    plan = list(sequence(arm))
    samples = []
    with tempfile.TemporaryDirectory(prefix="bb-fish-order-") as tmp:
        root = Path(tmp)
        BENCH["fixture"](root)
        terminal = OrderTerminal(exe, "fish-auto", root, root / "cache")
        try:
            terminal.cancel()
            terminal.index_state("cold")
            terminal.process = Path("/proc") / str(os.tcgetpgrp(terminal.fd))
            if not (terminal.process / "exe").samefile(fish):
                raise RuntimeError("Unexpected foreground editor")
            for pos, (task, ordinal, digit) in enumerate(plan):
                if arm == "D" and pos == len(TASKS):
                    time.sleep(.25)
                samples.append(terminal.observe(task, digit))
        finally:
            terminal.close()
        # Keep emulation and the disk write out of all timed intervals.
        return summarize(plan, terminal.replay(), samples)


def summarize(plan, replay, samples):
    rows = []
    for (task, ordinal, digit), (_, echo, times), counts in zip(plan, replay, samples, strict=True):
        if echo is None:
            raise RuntimeError("Missing input echo")
        rows.append(dict(task=task, ordinal=ordinal, suffix=digit, echo=echo, first=times[0],
                         complete=times[1], navigation=times[2], counters=counts))
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    if not (shell := shutil.which("fish")):
        parser.error("Fish is required on PATH")
    exe = BENCH["isolated_build"](parser, args.exe.resolve(strict=True))
    fish = Path(shell).resolve(strict=True)
    report = dict(diagnostic_only=True, exe_sha256=digest(exe), fish_sha256=digest(fish),
                  driver_sha256=digest(Path(__file__)), order=ORDER, units="ms",
                  tasks=TASKS, runs=[], status="incomplete")
    with args.output.open("x", encoding="utf-8") as out:
        try:
            for arm in ORDER:
                rows = session(exe, fish, arm)
                report["runs"].append(dict(arm=arm, samples=rows))
            if digest(exe) != report["exe_sha256"] or digest(fish) != report["fish_sha256"]:
                raise RuntimeError("A program changed during measurement")
            report["status"] = "completed"
        finally:
            json.dump(report, out, allow_nan=False)
            out.write("\n")


if __name__ == "__main__":
    main()
