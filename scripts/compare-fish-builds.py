"""Compare two unmodified Fish clients in fresh PTYs. Diagnostic only.

Keep the same input, menu, navigation and cancellation checks as the
qualification matrix. Separate every session's first cycle from hot edits.
"""
import argparse
import hashlib
import json
from pathlib import Path
import runpy
import shutil
import statistics
import tempfile

BENCH = runpy.run_path(str(Path(__file__).with_name("benchmark-unix.py")))
ORDER = "ABBABAAB"


def digest(path):
    with path.open("rb") as stream:
        h = hashlib.sha256()
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def measure(executables, mode, root, sessions, report):
    BENCH["fixture"](root)
    for index, arm in enumerate(ORDER):
        slot = "AB".index(arm)
        block = dict(arm=arm, executable=report["sha256"][slot], sessions=[])
        report["blocks"].append(block)
        for i in range(sessions):
            cache = root / f"cache-{index}-{i}"
            term = BENCH["Terminal"](executables[slot], mode, root, cache)
            try:
                term.cancel()
                term.index_state("cold")
                session = dict(warmup={}, cycles=[])
                block["sessions"].append(session)
                for kind in BENCH["TASKS"]:
                    session["warmup"][kind] = term.measure(kind, 0)
                for j in range(10):
                    row = {}
                    session["cycles"].append(row)
                    for kind in BENCH["TASKS"]:
                        row[kind] = term.measure(kind, j)
            finally:
                term.close()
        for kind in BENCH["TASKS"]:
            first = [r[kind][0] for s in block["sessions"] for r in s["cycles"]]
            print(index + 1, arm, kind, len(first), "first_ms",
                  f"P50={statistics.median(first):.3f}", f"P95={BENCH['p95'](first):.3f}",
                  f"over_8={sum(v > 8 for v in first)}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("previous", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--mode", required=True, choices=("fish", "fish-auto"))
    parser.add_argument("--sessions", type=int, default=12, help="Fresh sessions in each block")
    args = parser.parse_args()
    if not 1 <= args.sessions <= 30 or not (shell := shutil.which("fish")):
        parser.error("Use 1 to 30 sessions per block and provide Fish on PATH")
    builds = [BENCH["isolated_build"](parser, p.resolve(strict=True))
              for p in (args.previous, args.candidate)]
    fish = Path(shell).resolve(strict=True)
    hashes = [digest(p) for p in builds]
    if hashes[0] == hashes[1]:
        parser.error("Provide two different builds")
    report = dict(diagnostic_only=True, complete=False, mode=args.mode, order=ORDER,
                  sha256=hashes, fish=digest(fish), sessions_per_block=args.sessions,
                  units="ms", cols=["first", "full", "nav"], blocks=[])
    with args.output.open("x", encoding="utf-8") as out:
        try:
            with tempfile.TemporaryDirectory(prefix="bb-f6-pair-") as tmp:
                measure(builds, args.mode, Path(tmp), args.sessions, report)
            if [digest(p) for p in builds] != hashes or digest(fish) != report["fish"]:
                raise RuntimeError("A measured program changed")
            report["complete"] = True
        finally:
            json.dump(report, out, allow_nan=False)
            out.write("\n")


if __name__ == "__main__":
    main()
