"""Compare two GNU builds in Fish using the same public PTY scenarios.

Input echo starts at the line write. Menu timing starts there for automatic
completion and at F6 for manual completion. Keep those distributions separate.
These short diagnostics cannot qualify a release.
"""
import argparse
import hashlib
import itertools
import json
import math
import re
import runpy
import shutil
import statistics
import tempfile
from pathlib import Path

ORDER = "ABBABAAB"
MODES = ("fish-auto", "fish")
SCENARIOS = ("git", "cargo")
CLOCKS = ("input_echo", "first_candidate", "complete_menu", "navigation")
HERE = Path(__file__).resolve().parent


def schedule():
    for block, arm in enumerate(ORDER, 1):
        for mode in MODES if block % 2 else reversed(MODES):
            yield block, arm, mode


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def identity(paths):
    return {key: digest(path) for key, path in paths.items()}


def stats(values):
    return dict(n=len(values), median=statistics.median(values),
                p95=sorted(values)[math.ceil(.95 * len(values)) - 1])


def summarize(report, expected):
    require(report["diagnostic_only"] is True and type(report["schema"]) is int and report["schema"] == 1
            and report["units"] == "ms", "Incomplete or incompatible Fish comparison")
    n = report["samples_per_scenario"]
    require(type(n) is int and 1 <= n <= 300, "Invalid sample count")
    hashes = report["sha256"]
    require(set(hashes) == {"A", "B", "fish"} and hashes["A"] != hashes["B"]
            and all(isinstance(v, str) and re.fullmatch("[a-f0-9]{64}", v) for v in hashes.values()),
            "Invalid build identities")
    require(all(hashes[key] == value for key, value in expected.items()), "Program digest mismatch")
    runs = report["runs"]
    for run, (block, arm, mode) in zip(runs, schedule(), strict=True):
        require(type(run["block"]) is int and (run["block"], run["arm"], run["mode"]) == (block, arm, mode)
                and run["sha256"] == hashes[arm] and run["status"] == "completed",
                "Missing, swapped or incomplete session")
        for label, count in (("warmup", 1), ("samples", n)):
            require([row[0] for row in run[label]] == list(SCENARIOS) * count, "Unexpected scenario order")
            for _, echo, times in run[label]:
                require(isinstance(times, (list, tuple)) and len(times) == 3
                        and all(type(x) in (int, float) and math.isfinite(x) and x >= 0 for x in (echo, *times))
                        and times[0] <= times[1], "Invalid timing or missing input echo")

    results = {}
    for mode in MODES:
        sessions = [run for run in runs if run["mode"] == mode]
        results[mode] = {}
        for scenario in SCENARIOS:
            blocks = [[(echo, *times) for name, echo, times in run["samples"] if name == scenario]
                      for run in sessions]
            arms = {}
            for arm in "AB":
                rows = [row for k, group in zip(ORDER, blocks) if k == arm for row in group]
                arms[arm] = {name: stats(column) for name, column in zip(CLOCKS, zip(*rows), strict=True)}
                arms[arm]["first_over_8_ms"] = sum(row[1] > 8 for row in rows)
            first = [stats([r[1] for r in group])["p95"] for group in blocks]
            deltas = []
            for i in range(0, len(ORDER), 2):
                pair = dict(zip(ORDER[i:i + 2], first[i:i + 2]))
                deltas.append(pair["B"] - pair["A"])
            results[mode][scenario] = dict(arms=arms, first_p95_by_block=first, paired_first_p95_b_minus_a=deltas)
    return dict(diagnostic_only=True, order=ORDER, units="ms", sha256=hashes, results=results)


def measure(probe, exe, run, n):
    with tempfile.TemporaryDirectory(prefix="bb-fish-pair-") as name:
        root = Path(name)
        probe["BENCH"]["fixture"](root)
        terminal = probe["RecordingTerminal"](exe, run["mode"], root, root / "cache", True)
        completed = 0
        try:
            terminal.cancel()
            terminal.index_state("cold")
            for i in range(n + 1):
                for kind in SCENARIOS:
                    # Request real menu and navigation clocks in both modes.
                    # Terminal.measure sends F6 only in the manual entry.
                    terminal.sample(kind, i % 10, True)
                    completed += 1
        finally:
            # A failed last request may have only a partial terminal record.
            # Replay finished requests after closing the PTY, outside all clocks.
            try:
                terminal.close()
            finally:
                for i, row in enumerate(itertools.islice(terminal.replay(), completed)):
                    run["warmup" if i < len(SCENARIOS) else "samples"].append(row)


def save(path, item):
    with path.open("x", encoding="utf-8") as stream:
        json.dump(item, stream, allow_nan=False)
        stream.write("\n")


def session(directory, block, mode):
    return directory / f"{block}-{mode}.json"


def analyze(directory, expected):
    checksums = {}

    def read(path):
        data = path.read_bytes()
        checksums[path.name] = hashlib.sha256(data).hexdigest()
        return json.loads(data)

    plan = read(directory / "plan.json")
    runs = [read(session(directory, block, mode)) for block, _, mode in schedule()]
    result = summarize(dict(plan, runs=runs), expected)
    result["files"] = checksums
    saved = directory / "summary.json"
    if saved.exists():
        require(json.loads(saved.read_bytes()) == result, "Published summary or its inputs changed")
    return result


def collect(paths, n, expected, output):
    require(all(paths[arm].stem.lower() not in ("blueberry-next", "blueberry-dev") for arm in "AB"),
            "Use uninstalled executables named blueberry")
    hashes = identity(paths)
    require(hashes["A"] != hashes["B"], "Expected two different builds")
    require(all(hashes[k] == v for k, v in expected.items()), "Program digest mismatch")
    probe = runpy.run_path(str(HERE / "diagnose-fish-input.py"))
    require(probe["SCENARIOS"] == SCENARIOS, "Scenario list changed")
    output.mkdir()
    save(output / "plan.json", dict(schema=1, diagnostic_only=True, units="ms",
                                    sha256=hashes, samples_per_scenario=n))
    for block, arm, mode in schedule():
        run = dict(block=block, arm=arm, mode=mode, sha256=hashes[arm], status="incomplete", warmup=[], samples=[])
        try:
            require(identity(paths) == hashes, "Program changed before session")
            measure(probe, paths[arm], run, n)
            require(identity(paths) == hashes, "Program changed during session")
            run["status"] = "completed"
        finally:
            save(session(output, block, mode), run)
    result = analyze(output, expected)
    save(output / "summary.json", result)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="New results directory, or the recorded directory for analysis")
    parser.add_argument("--analyze-only", action="store_true")
    parser.add_argument("--samples", type=int)
    for name in ("previous", "candidate", "fish"):
        if name != "fish":
            parser.add_argument("--" + name, type=Path)
        parser.add_argument("--" + name + "-sha256")
    args = parser.parse_args()
    provided = {"A": args.previous_sha256, "B": args.candidate_sha256, "fish": args.fish_sha256}
    pins = {k: value.lower() for k, value in provided.items() if value is not None}
    if args.analyze_only:
        if args.previous or args.candidate or args.samples is not None:
            parser.error("Analyze existing data without executables or sample settings")
        result = analyze(args.output, pins)
    else:
        samples = 30 if args.samples is None else args.samples
        if not (args.previous and args.candidate and 1 <= samples <= 300):
            parser.error("Supply both builds and choose 1 to 300 samples per scenario")
        if not (fish := shutil.which("fish")):
            parser.error("Fish is required on PATH")
        paths = {"A": args.previous.resolve(strict=True), "B": args.candidate.resolve(strict=True),
                 "fish": Path(fish).absolute()}
        result = collect(paths, samples, pins, args.output)
    print(json.dumps(result, allow_nan=False, indent=2))


if __name__ == "__main__":
    main()
