"""Diagnose Linux pwsh CPU after editing. Never produces qualification evidence."""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import runpy
import shlex
import tempfile
import time

HERE = Path(__file__).resolve().parent
BENCH = runpy.run_path(str(HERE / "benchmark-unix.py"))
VERIFY = runpy.run_path(str(HERE / "verify-unix-benchmarks.py"))
PROFILES = ("package", "0x80", "0x200")


def thread_group(name, editor):
    if not editor:
        return "blueberry"
    if name.startswith(".NET Tiered"):
        return "tiered_compilation"
    if name.startswith(".NET TP"):
        return "thread_pool"
    if name.startswith((".NET Finalizer", ".NET Server GC", ".NET BGC")):
        return "garbage_collection"
    return "other_editor"


def snapshot(terminal):
    processes, total, _ = terminal.tree()
    tasks = {}
    for pid, _ in processes:
        for task in Path(f"/proc/{pid}/task").iterdir():
            try:
                data = (task / "stat").read_text().rsplit(") ", 1)[1].split()
                name = (task / "comm").read_text().strip()
            except (FileNotFoundError, ProcessLookupError):
                continue
            # Thread IDs can be reused. Do not add reaped child CPU once per
            # thread. The complete tree count remains a separate observation.
            tasks[(pid, task.name, data[19])] = (
                thread_group(name, pid != terminal.pid), int(data[11]) + int(data[12])
            )
    return time.monotonic(), processes, total, tasks


def interval(previous, current):
    start, old_processes, old_total, old_threads = previous
    end, processes, total, threads = current
    if old_processes != processes or total < old_total or end <= start:
        raise RuntimeError("Changed idle process tree or clock")
    by_group = Counter()
    for key, (group, ticks) in threads.items():
        before = old_threads[key][1] if key in old_threads else 0
        if ticks < before:
            raise RuntimeError("Thread ticks moved backwards")
        by_group[group] += ticks - before
    return dict(seconds=end - start, tree_ticks=total - old_total, thread_ticks=dict(by_group),
                exited_threads=len(old_threads.keys() - threads.keys()))


def sample_idle(terminal):
    time.sleep(.25)
    first = previous = snapshot(terminal)
    windows = []
    for deadline in (1, 5, 30):
        time.sleep(max(0, first[0] + deadline - time.monotonic()))
        current = snapshot(terminal)
        windows.append(interval(previous, current))
        previous = current
    seconds = previous[0] - first[0]
    cpu = 100 * (previous[2] - first[2]) / os.sysconf("SC_CLK_TCK") / seconds
    return dict(seconds=seconds, cpu_percent=cpu, windows=windows)


def exercise(exe, profile, order, results):
    with tempfile.TemporaryDirectory(prefix="bb-thread-sample-") as path:
        home = Path(path)
        BENCH["fixture"](home)
        # Use the same extra exec for all groups. Only diagnostic subprocesses
        # get overrides. No change to the normal benchmark or personal profile.
        entry = home / "diagnose"
        policy = ""
        if profile != "package":
            policy = ("export DOTNET_TC_CallCountingDelayMs=0 DOTNET_TieredPGO=0 "
                      f"DOTNET_TC_CallCountThreshold={profile}\n")
        entry.write_text("#!/bin/sh\n" + policy + f'exec {shlex.quote(str(exe))} "$@"\n')
        entry.chmod(0o700)
        terminal = BENCH["Terminal"](entry, "pwsh-auto", home, home / "cache")
        try:
            terminal.cancel()
            terminal.index_state("cold")
            for kind in BENCH["TASKS"]:
                terminal.measure(kind, 0)
            for repetitions in (10, 40):
                samples = [terminal.measure(kind, i % 10)
                           for i in range(repetitions) for kind in BENCH["TASKS"]]
                idle = sample_idle(terminal)
                p95 = [BENCH["p95"](list(stage)) for stage in zip(*samples)]
                results.append(dict(profile=profile, order=order, edits=len(samples),
                                    startup_ms=terminal.start_ms, p95_ms=p95, idle=idle))
                print(profile, order, len(samples), p95, round(idle["cpu_percent"], 4),
                      [w["thread_ticks"] for w in idle["windows"]], flush=True)
        finally:
            terminal.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--profiles", nargs="+", choices=PROFILES, default=PROFILES)
    args = parser.parse_args()
    payload = VERIFY["checked_payload"](args.bundle, args.sha256, args.commit)
    data = dict(diagnostic_only=True, package=args.sha256, commit=args.commit,
                ticks_per_second=os.sysconf("SC_CLK_TCK"), runs=[], complete=False)
    with tempfile.TemporaryDirectory(prefix="bb-thread-") as path:
        exe = Path(path) / "blueberry"
        exe.write_bytes(payload)
        exe.chmod(0o700)
        with args.output.open("x", encoding="utf-8") as out:
            try:
                for order, modes in enumerate((args.profiles, reversed(args.profiles)), 1):
                    for profile in modes:
                        exercise(exe, profile, order, data["runs"])
                data["complete"] = True
            finally:
                json.dump(data, out, indent=2, allow_nan=False)
                out.write("\n")


if __name__ == "__main__":
    main()
