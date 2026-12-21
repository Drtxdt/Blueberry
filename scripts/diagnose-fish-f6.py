"""Split Fish F6 latency at key dispatch and alternate-screen entry.

Run only in the benchmark's disposable no-profile shells. An instrumented
binding is diagnostic only and never used in the performance matrix.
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

BENCH = runpy.run_path(str(Path(__file__).with_name("benchmark-unix.py")))
KEY = b"\x1b]788;key\x07"
ALT = b"\x1b[?1049h"

# Insert one terminal marker in the ephemeral binding passed to Fish. Leave
# native autosuggestions, the editor and the measured program unchanged.
WRAPPER = r"""
import os, sys
args = sys.argv[1:]
if "-C" in args:
    i = args.index("-C") + 1
    header = "function __blueberry_edit\n"
    if args[i].count(header) != 1:
        raise RuntimeError("Expected one manual Fish handler")
    args[i] = args[i].replace(header, header + "    printf '\\e]788;key\\a' >&2\n")
os.execv(fish, [fish, *args])
"""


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


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--sessions", type=int, default=30)
    args = parser.parse_args()
    if not 1 <= args.sessions <= 60 or not (shell := shutil.which("fish")):
        parser.error("Use 1 to 60 sessions and supply Fish on PATH")
    exe = BENCH["isolated_build"](parser, args.exe.resolve(strict=True))
    fish = Path(shell).resolve(strict=True)
    report = dict(diagnostic_only=True, status="incomplete", exe_sha256=digest(exe),
                  fish_sha256=digest(fish), units="ms_since_f6", sessions=[])
    with args.output.open("x") as output, tempfile.TemporaryDirectory(prefix="bb-f6-") as tmp:
        root = Path(tmp)
        BENCH["fixture"](root)
        launcher = root / "tools/fish"
        launcher.write_text(f"#!{sys.executable}\nfish = {str(fish)!r}\n" + WRAPPER)
        launcher.chmod(0o700)
        path = os.environ["PATH"]
        os.environ["PATH"] = str(launcher.parent) + os.pathsep + path
        try:
            for i in range(args.sessions):
                term = ManualTerminal(exe, "fish", root, root / f"cache-{i}")
                try:
                    term.cancel()
                    term.index_state("cold")
                    row = {"warmup": term.cycle(0), "samples": []}
                    report["sessions"].append(row)
                    for j in range(10):
                        row["samples"].append(term.cycle(j))
                finally:
                    term.close()
            if digest(exe) != report["exe_sha256"] or digest(fish) != report["fish_sha256"]:
                raise RuntimeError("Changed executable")
            samples = [s for r in report["sessions"] for s in r["samples"]]
            for key in ("key", "alternate", "first"):
                print(key, "P95 from F6 (ms)", BENCH["p95"]([s[key] for s in samples]))
            report["status"] = "completed"
        finally:
            os.environ["PATH"] = path
            json.dump(report, output, allow_nan=False)
            output.write("\n")


if __name__ == "__main__":
    main()
