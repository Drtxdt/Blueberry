"""Recompute diagnostics from compare-fish-builds.py without starting Fish.

Use raw samples, not averages of block percentiles. Keep each session's
warmup separate and retain the order of the ten measured cycles.
"""
import argparse
import hashlib
import json
import math
from pathlib import Path
import re
import statistics


ORDER = "ABBABAAB"
TASKS = ("root", "git", "cargo", "js", "path", "fuzzy")
LIMITS_MS = {"first": 8, "full": 20, "nav": 8}


def require(condition, what):
    if not condition:
        raise ValueError(what)


def unique(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), "duplicate JSON key")
    return result


def samples(report, expected):
    require(report["complete"] is True and report["diagnostic_only"] is True,
            "expected a completed comparison")
    require(report["mode"] == expected and report["order"] == ORDER, "wrong mode or order")
    require(report["cols"] == list(LIMITS_MS) and report["units"] == "ms", "unexpected clock")
    builds = report["sha256"]
    require(isinstance(builds, list) and len(builds) == 2 and builds[0] != builds[1]
            and all(isinstance(h, str) and re.fullmatch("[0-9a-f]{64}", h)
                    for h in [*builds, report["fish"]]), "invalid program identity")
    n = report["sessions_per_block"]
    require(type(n) is int and 1 <= n <= 30, "invalid session count")
    blocks = report["blocks"]
    require(isinstance(blocks, list) and len(blocks) == len(ORDER), "incomplete crossover")
    groups = {"A": [], "B": []}
    for arm, block in zip(ORDER, blocks):
        require(block["arm"] == arm and block["executable"] == builds["AB".index(arm)],
                "out-of-order block or wrong executable")
        sessions = block["sessions"]
        require(isinstance(sessions, list) and len(sessions) == n, "incomplete block")
        for session in sessions:
            cycles = session["cycles"]
            require(isinstance(cycles, list) and len(cycles) == 10, "incomplete session")
            for row in [session["warmup"], *cycles]:
                require(isinstance(row, dict) and list(row) == list(TASKS), "unexpected task order")
                for clocks in row.values():
                    require(isinstance(clocks, list) and len(clocks) == 3
                            and all(type(x) in (float, int) and math.isfinite(x) and x >= 0
                                    for x in clocks)
                            and clocks[0] <= clocks[1], "invalid latency sample")
            groups[arm].append(session)
    return groups


def summarize(rows):
    result = {"n": len(rows)}
    for (name, limit), values in zip(LIMITS_MS.items(), zip(*rows)):
        result[name] = dict(p50=statistics.median(values),
                            p95=sorted(values)[math.ceil(.95 * len(values)) - 1],
                            over=sum(v > limit for v in values))
    return result


def analyze(data, mode):
    report = json.loads(data, object_pairs_hook=unique)
    groups = samples(report, mode)
    output = {}
    for arm, sessions in groups.items():
        output[arm] = {}
        for task in TASKS:
            warm = [s["warmup"][task] for s in sessions]
            edits = [[r[task] for r in s["cycles"]] for s in sessions]
            slow = [sum(v[0] > LIMITS_MS["first"] for v in cycle) for cycle in zip(*edits)]
            output[arm][task] = dict(warmup=summarize(warm),
                                     hot=summarize([v for session in edits for v in session]),
                                     first_over_by_cycle=slow)
    return dict(diagnostic_only=True, mode=mode, units="ms", limits=LIMITS_MS, order=ORDER,
                sessions_per_block=report["sessions_per_block"], fish=report["fish"],
                sha256=report["sha256"], report_sha256=hashlib.sha256(data).hexdigest(),
                groups=output)


def compare(manual_data, automatic_data):
    manual = analyze(manual_data, "fish")
    auto = analyze(automatic_data, "fish-auto")
    for k in ("sha256", "fish", "sessions_per_block"):
        require(manual[k] == auto[k], f"mismatched {k}")
    return {"manual": manual, "automatic": auto}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manual", type=Path)
    parser.add_argument("automatic", type=Path)
    args = parser.parse_args()
    try:
        results = compare(args.manual.read_bytes(), args.automatic.read_bytes())
    except (OSError, ValueError, KeyError, TypeError, OverflowError) as error:
        parser.error(str(error))
    print(json.dumps(results, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
