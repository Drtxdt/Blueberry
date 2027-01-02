"""Compare two Windows builds in the same editor using the short, untraced probe.

Run once per profile. Keep each report, even if a later probe fails. Analysis
uses the original observations and never substitutes for the 300-sample gate.
"""
import argparse
from contextlib import nullcontext, redirect_stdout
import json
import math
import os
from pathlib import Path
import runpy
from statistics import median
import sys
from types import SimpleNamespace

PROBE = runpy.run_path(str(Path(__file__).with_name("diagnose-windows-hot.py")))
CHECK = PROBE["REVIEW"]
require = CHECK["require"]
ORDER = "ABBABAAB"
GROUPS = sorted(task + "/" + cache for task in CHECK["SCENARIOS"] for cache in ("cache_miss", "cache_hit"))


def p95(values):
    return sorted(values)[math.ceil(.95 * len(values)) - 1]


def navigation_stats(values):
    # First use of the navigation handler may compile it. Measure that
    # separately while keeping every arrow in the original aggregate.
    n = PROBE["QUERIES_PER_SESSION"]
    require(values and n > 1 and len(values) % n == 0, "Navigation needs complete sessions")

    def summarize(v):
        return dict(n=len(v), median=median(v), p95=p95(v), over8=sum(x > 8 for x in v))

    first = values[::n]
    later = [x for i, x in enumerate(values) if i % n]
    deltas = [values[i] - median(values[i + 1:i + n]) for i in range(0, len(values), n)]
    return dict(first=summarize(first), later=summarize(later), within_session_delta_median=median(deltas))


def stats(rows):
    echo, first, full, nav = zip(*rows)
    # Subtract paired timestamps before taking the percentile. The gap
    # includes transport and display, so it cannot be attributed to Rust alone.
    gap = [a - b for a, b in zip(first, echo)]

    return dict(n=len(rows), echo_p95=p95(echo), first_p95=p95(first), after_echo_p95=p95(gap),
                full_p95=p95(full), nav_p95=p95(nav), echo_over8=sum(v > 8 for v in echo),
                first_over8=sum(v > 8 for v in first))


def compare(paths, previous, candidate, *, descriptions=None):
    require(len(paths) == len(ORDER), "Expected eight diagnostic reports")
    require(PROBE["COUNT"] % PROBE["QUERIES_PER_SESSION"] == 0, "Expected complete sessions per group")
    hashes = {"A": previous.upper(), "B": candidate.upper()}
    require(hashes["A"] != hashes["B"] and all(CHECK["HEX64"].fullmatch(h) for h in hashes.values()),
            "Pin two distinct executable hashes")
    pooled = {arm: {name: [] for name in GROUPS} for arm in hashes}
    navigation = {arm: [] for arm in hashes}
    builds, raw, blocks = {}, set(), []
    common = None
    for arm, path in zip(ORDER, paths):
        d = CHECK["read_json"](path)
        profile = d["profile"]
        _, major, version = CHECK["PROFILES"][profile]
        require(d["diagnostic_only"] is True and d["units"] == "ms"
                and d["samples_per_cache"] == PROBE["COUNT"]
                and d["descriptions"] is PROBE["description_mode"](version, descriptions)
                and d["shell"].startswith(major) and set(d["observations"]) == set(GROUPS)
                and set(d["native_echo_controls"]) == CHECK["SCENARIOS"],
                "Different observation mode or incomplete scenario matrix")
        for values in d["native_echo_controls"].values():
            require(len(values) == 10 and all(type(v) in (int, float) and math.isfinite(v) and v >= 0
                                              for v in values), "Invalid native controls")
        require(CHECK["HEX40"].fullmatch(d["commit"]) and
                all(CHECK["HEX64"].fullmatch(d[k]) for k in ("editor_sha256", "conpty_sha256", "raw_sha256")),
                "Incomplete probe identity")
        require(d["exe_sha256"].upper() == hashes[arm], "Wrong executable or block order")
        context = {k: d[k] for k in ("profile", "shell", "descriptions", "conpty_sha256")}
        common = common or context
        require(context == common, "Different editor environment")
        identity = {k: d[k] for k in ("commit", "exe_sha256", "editor_sha256")}
        require(builds.setdefault(arm, identity) == identity, "Build changed within a series")
        digest = d["raw_sha256"].lower()
        require(digest not in raw, "Reused probe report")
        raw.add(digest)
        block = dict(arm=arm, raw_sha256=digest, first_p95={})
        moves = []
        for name in GROUPS:
            group = d["observations"][name]
            for stage in PROBE["STAGES"]:
                CHECK["samples"](group[stage], PROBE["COUNT"], name + "/" + stage)
            rows = []
            for e, menu, first, full, nav in zip(*(group[key]["samples"] for key in PROBE["STAGES"])):
                require(0 <= e <= menu <= first <= full and nav >= 0, "Invalid clock order")
                rows.append((e, first, full, nav))
            block["first_p95"][name] = stats(rows)["first_p95"]
            pooled[arm][name].extend(rows)
            moves.extend(group["navigation"]["samples"])
        block["navigation"] = navigation_stats(moves)
        navigation[arm].extend(moves)
        blocks.append(block)
    groups = {arm: {key: stats(rows) for key, rows in series.items()} for arm, series in pooled.items()}
    return dict(diagnostic_only=True, complete=True, units="ms", order=ORDER, **common,
                builds=builds, blocks=blocks, pooled=groups,
                navigation={arm: navigation_stats(values) for arm, values in navigation.items()})


def collect(root, profile, shell, programs, *, descriptions=None, host_context=False):
    # Same shell, original PSReadLine, PATH and probe settings for all blocks.
    # The caller sets BLUEBERRY_TEST_PSREADLINE_MODULE as for the CI diagnostic.
    require(all(CHECK["sha256_file"](exe) == digest.upper() for exe, _, digest in programs.values()),
            "Wrong executable hash")
    module = Path(os.environ["BLUEBERRY_TEST_PSREADLINE_MODULE"])
    name = "Microsoft.PowerShell.PSReadLine" + ("2" if profile == "ps51-2.0.0" else "") + ".dll"
    frozen = {path: CHECK["sha256_file"](path) for path in (shell, module, module.with_name(name))}
    record = None
    if host_context:
        record = runpy.run_path(str(Path(__file__).with_name("windows-host-context.py")))["record"]
    root.mkdir()
    for index, arm in enumerate(ORDER, 1):
        exe, commit, digest = programs[arm]
        require(CHECK["sha256_file"](exe) == digest.upper(), "Program changed before the next probe")
        context = record(root / f"{index}-{arm}.host.json") if record else nullcontext()
        with context:
            PROBE["run"](SimpleNamespace(exe=exe, commit=commit, profile=profile, shell=shell,
                                         output=root / f"{index}-{arm}.json"), descriptions=descriptions)
        require(all(CHECK["sha256_file"](p) == h for p, h in frozen.items()), "Shell or original editor changed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    for side in ("previous", "candidate"):
        parser.add_argument(f"--{side}-sha256", required=True)
        parser.add_argument(f"--{side}", type=Path)
        parser.add_argument(f"--{side}-commit")
    parser.add_argument("--shell", type=Path)
    parser.add_argument("--profile", choices=CHECK["PROFILES"])
    parser.add_argument("--descriptions", action=argparse.BooleanOptionalAction, default=None,
                        help="Pin this setting for all blocks, including offline analysis. Defaults to the CI profile.")
    parser.add_argument("--analyze-only", action="store_true")
    parser.add_argument("--host-context", action="store_true",
                        help="Record power and aggregate CPU separately, outside the timed probes.")
    args = parser.parse_args()
    if args.host_context and args.analyze_only:
        parser.error("Host context can only be recorded during collection")
    if not args.analyze_only:
        programs = dict(A=(args.previous, args.previous_commit, args.previous_sha256),
                        B=(args.candidate, args.candidate_commit, args.candidate_sha256))
        if not args.shell or not args.profile or any(not exe or not CHECK["HEX40"].fullmatch(commit or "")
                                                     for exe, commit, _ in programs.values()):
            parser.error("Provide --profile, --shell, both executables and full commits to collect")
        if args.previous_sha256.upper() == args.candidate_sha256.upper():
            parser.error("Use two distinct executables")
        # Keep the probe's local log paths out of the numeric JSON stream.
        with redirect_stdout(sys.stderr):
            collect(args.directory, args.profile, args.shell, programs, descriptions=args.descriptions,
                    host_context=args.host_context)
    paths = [args.directory / f"{i}-{arm}.json" for i, arm in enumerate(ORDER, 1)]
    result = compare(paths, args.previous_sha256, args.candidate_sha256, descriptions=args.descriptions)
    if args.analyze_only:
        print(json.dumps(result, indent=2, allow_nan=False))
    else:
        with (args.directory / "summary.json").open("x", encoding="utf-8") as stream:
            json.dump(result, stream, indent=2, allow_nan=False)
            stream.write("\n")


if __name__ == "__main__":
    main()
