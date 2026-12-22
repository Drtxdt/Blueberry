"""Split Fish F6 latency at key dispatch and alternate-screen entry.

Run only in the benchmark's disposable no-profile shells. An instrumented
binding is diagnostic only and never used in the performance matrix.
Pass --profile in a separate run to count native completion definitions.
Use --native with just the output path to time an otherwise empty F6 binding
in a clean Fish. It has no menu, navigation or completion timing.
Fish profile lines stay in the temporary HOME and are never exported.
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import runpy
import shutil
import sys
import tempfile

BENCH = runpy.run_path(str(Path(__file__).with_name("benchmark-unix.py")))
KEY = b"\x1b]788;key\x07"
ALT = b"\x1b[?1049h"
HOT_CYCLES = 10

# Insert one terminal marker in the ephemeral binding passed to Fish. Leave
# native autosuggestions, the editor and the measured program unchanged.
WRAPPER = r"""
import os, sys
args = sys.argv[1:]
if native:
    if args != ["--no-config", "-i"]:
        raise RuntimeError("Expected a clean native Fish")
    args.extend(["-C", "function __fish_f6_probe\n    printf '\\e]788;key\\a' >&2\nend\n"
                       "bind \\e\\[17~ __fish_f6_probe\n"])
elif "-C" in args:
    i = args.index("-C") + 1
    header = "function __blueberry_edit\n"
    if args[i].count(header) != 1:
        raise RuntimeError("Expected one manual Fish handler")
    args[i] = args[i].replace(header, header + "    printf '\\e]788;key\\a' >&2\n")
if profile:
    args.insert(0, "--profile=" + profile)
os.execv(fish, [fish, *args])
"""


def profile_counts(lines, cycles, *, native=False):
    """Count complete commands between consecutive menu invocations.

    The interval also includes the previous menu and typing the next input.
    It is not an exact measure of time spent between F6 and key dispatch.
    """
    marker = "__fish_f6_probe" if native else "__blueberry_edit menu"
    pending = 0
    counts = []
    for line in lines:
        fields = line.split(None, 2)
        if len(fields) != 3 or not all(v.lstrip("-").isdigit() for v in fields[:2]):
            continue
        command = fields[2].lstrip("-> ").rstrip()
        if command == marker:
            counts.append(pending)
            pending = 0
        elif command.startswith("complete "):
            pending += 1
    order = list(BENCH["TASKS"])
    if len(counts) != len(order) * cycles:
        raise RuntimeError("Fish profile does not match the number of manual menu invocations")
    return counts[order.index("git")::len(order)]


def dispatch_by_session(sessions):
    """Keep the warmup separate and distinguish one slow dispatch from recurring stalls."""
    if not sessions:
        raise ValueError("Missing Fish sessions")
    counts = {"sessions": len(sessions), "warmup_over_8_ms": 0, "hot_over_8_ms": 0,
              "sessions_over_8_ms": 0, "sessions_with_repeated_delays": 0}
    for row in sessions:
        if len(row["samples"]) != HOT_CYCLES:
            raise ValueError(f"Expected {HOT_CYCLES} hot Git invocations per Fish session")
        delays = [event["key"] for event in [row["warmup"], *row["samples"]]]
        if any(type(ms) not in (int, float) or not math.isfinite(ms) or ms < 0 for ms in delays):
            raise ValueError("Invalid Fish key dispatch time")
        warmup = int(delays[0] > 8)
        hot = sum(ms > 8 for ms in delays[1:])
        counts["warmup_over_8_ms"] += warmup
        counts["hot_over_8_ms"] += hot
        counts["sessions_over_8_ms"] += int(warmup + hot > 0)
        counts["sessions_with_repeated_delays"] += int(warmup + hot > 1)
    return counts


class ManualTerminal(BENCH["Terminal"]):
    triggered = None

    def write(self, data):
        stamp = super().write(data)
        if data == BENCH["F6"]:
            self.triggered = stamp
            self.stages = {}
        return stamp

    def read(self, expected, *args, **kwargs):
        if self.triggered is None:
            return super().read(expected, *args, **kwargs)

        def observe(data):
            for key, marker in (("key", KEY), ("alternate", ALT)):
                if key not in self.stages and marker in data:
                    self.stages[key] = (self.received - self.triggered) / 1e6
            return expected(data) if callable(expected) else expected in data

        try:
            return super().read(observe, *args, **kwargs)
        finally:
            self.triggered = None

    def cycle(self, index):
        # Keep the same scenarios, order, cancellation and navigation as the
        # full matrix. Only the Git timing is retained in this diagnostic.
        for kind in BENCH["TASKS"]:
            first, _, _ = self.measure(kind, index)
            if kind == "git":
                sample = dict(self.stages, first=first)
                if not 0 <= sample["key"] <= sample["alternate"] <= first:
                    raise RuntimeError("Disordered or missing Fish clock")
        return sample


class NativeTerminal(BENCH["Terminal"]):
    """No Blueberry executable or menu. Only the F6 marker and erase key."""

    def cycle(self, index):
        for kind in BENCH["TASKS"]:
            _, line = BENCH["task_input"](kind, index)
            self.write(line)
            self.read(str(index).encode())
            start = self.write(BENCH["F6"])
            end, _ = self.read(KEY)
            if kind == "git":
                sample = {"key": (end - start) / 1e6}
            self.cancel()
        return sample


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, nargs="?", help="Blueberry executable, omit with --native")
    parser.add_argument("--native", action="store_true", help="Run only Fish and a marker binding")
    parser.add_argument("output", type=Path)
    parser.add_argument("--sessions", type=int, default=30)
    parser.add_argument("--profile", action="store_true",
                        help="Count Fish complete commands in a separate instrumented run")
    args = parser.parse_args()
    if not 1 <= args.sessions <= 60 or not (shell := shutil.which("fish")):
        parser.error("Use 1 to 60 sessions and supply Fish on PATH")
    if args.native == (args.exe is not None):
        parser.error("Supply either a Blueberry executable or --native")
    exe = None if args.native else BENCH["isolated_build"](parser, args.exe.resolve(strict=True))
    fish = Path(shell).resolve(strict=True)
    report = dict(diagnostic_only=True, status="incomplete", native=args.native,
                  exe_sha256=digest(exe) if exe else None,
                  fish_sha256=digest(fish), units="ms_since_f6", fish_profile=args.profile, sessions=[])
    with args.output.open("x") as output, tempfile.TemporaryDirectory(prefix="bb-f6-") as tmp:
        root = Path(tmp)
        BENCH["fixture"](root)
        launcher = root / "tools/fish"
        profile = root / "fish.profile"
        launcher.write_text(f"#!{sys.executable}\nfish = {str(fish)!r}\n"
                            f"native = {args.native!r}\n"
                            f"profile = {str(profile) if args.profile else None!r}\n" + WRAPPER)
        launcher.chmod(0o700)
        path = os.environ["PATH"]
        os.environ["PATH"] = str(launcher.parent) + os.pathsep + path
        try:
            for i in range(args.sessions):
                terminal = NativeTerminal if args.native else ManualTerminal
                term = terminal(exe, "fish", root, root / f"cache-{i}", enhanced=not args.native)
                try:
                    term.cancel()
                    if not args.native:
                        term.index_state("cold")
                    row = {"warmup": term.cycle(0), "samples": []}
                    report["sessions"].append(row)
                    for j in range(HOT_CYCLES):
                        row["samples"].append(term.cycle(j))
                finally:
                    term.close()
                if args.profile:
                    samples = [row["warmup"], *row["samples"]]
                    with profile.open(encoding="utf-8", errors="replace") as log:
                        counts = profile_counts(log, len(samples), native=args.native)
                    profile.unlink()
                    for sample, count in zip(samples, counts):
                        sample["preceding_complete_calls"] = count
            if (exe and digest(exe) != report["exe_sha256"]) or digest(fish) != report["fish_sha256"]:
                raise RuntimeError("Changed executable")
            samples = [s for r in report["sessions"] for s in r["samples"]]
            for key in (("key",) if args.native else ("key", "alternate", "first")):
                print(key, "P95 from F6 (ms)", BENCH["p95"]([s[key] for s in samples]))
            report["dispatch"] = dispatch_by_session(report["sessions"])
            print("F6 to binding, per session", report["dispatch"])
            report["status"] = "completed"
        finally:
            os.environ["PATH"] = path
            json.dump(report, output, allow_nan=False)
            output.write("\n")


if __name__ == "__main__":
    main()
