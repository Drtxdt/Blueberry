"""Recompute the Linux/WSL release thresholds from raw controlled PTY runs."""
import argparse
import hashlib
import io
import json
import math
from pathlib import Path
import re
import statistics
import tarfile
from datetime import datetime

TASKS = ("root", "git", "cargo", "js", "path", "fuzzy")
STATES = ("cold", "warm")
AUTO = {"bash-auto": "bash", "zle": "zsh", "fish-auto": "fish", "pwsh-auto": "pwsh"}
MANUAL = {name: name for name in AUTO.values()}
BUDGETS = (8, 20, 8)


def require(ok, msg):
    if not ok:
        raise ValueError(msg)


def unique(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), "Duplicate JSON keys")
    return result


def number(value):
    require(type(value) in (float, int) and math.isfinite(value) and value >= 0, "Invalid sample")
    return value


def count(n):
    require(type(n) is int and n > 0, "Invalid count")
    return n


def triplet(row):
    require(isinstance(row, list) and len(row) == 3, "Missing or extra timing")
    first, full, nav = map(number, row)
    require(full >= first > 0 and nav > 0, "Incomplete frame or navigation")
    return first, full, nav


def index(snapshot, state):
    require(snapshot["complete"] is True and snapshot["seed"] is (state == "warm"), "Wrong cache state")
    count(snapshot["commands"])
    total = number(snapshot["scan_ms"])
    # Older packages only supplied the total. A partial breakdown from a
    # newer scan is not evidence for the missing phases.
    stages = ("discovery_ms", "publication_ms", "persistence_ms")
    if any(key in snapshot for key in stages):
        require(all(key in snapshot for key in stages), "Incomplete index timing")
        elapsed = sum(number(snapshot[key]) for key in stages)
        require(math.isclose(elapsed, total, abs_tol=1e-6), "Inconsistent index timing")


def verify(raw, package, binary, commit):
    mode, ctx = raw["shell"], raw["context"]
    shell = {**AUTO, **MANUAL}.get(mode)
    require(raw["status"] in ("passed", "failed"), "Pilot or unfinished report")
    require(shell and ctx["schema"] == 1 and ctx["editor"] == shell, "Wrong editor")
    require(raw["sha256"] == binary and ctx["package"] == package and ctx["commit"] == commit,
            "Report is from another package")
    require(raw["units"] == ["first_ms", "complete_ms", "navigation_ms"], "Unknown units")
    require(tuple(ctx["scenario_order"]) == TASKS and ctx["language"] == "zh-CN"
            and ctx["terminal"] == "pty/xterm-256color" and (ctx["columns"], ctx["rows"]) == (120, 30)
            and ctx["machine_arch"] == "x86_64", "Incorrect comparison setup")
    require(re.fullmatch("[a-zA-Z0-9_-]{1,48}", ctx["rig"]) and raw["machine"] and ctx["distro"]
            and ctx["version"] and datetime.fromisoformat(ctx["started_utc"]).tzinfo, "Missing environment")
    require(set(raw["startup"]) == {f"{m}-{b}" for m in STATES for b in (1, 2)}, "Expected four batches")
    require(set(raw["menu"]) == set(raw["idle"]) == set(STATES), "Missing cache state")
    require(len(raw["sessions"]) == 60, "Expected 30 independent edit sessions per state")
    results = {}
    passed = True
    for state in STATES:
        medians = []
        for batch in (1, 2):
            rows = raw["startup"][f"{state}-{batch}"]
            require(len(rows) == 30, "Expected 30 startup pairs in each batch")
            deltas = []
            for i, pair in enumerate(rows):
                require(pair["order"] == ("AB" if i % 2 == 0 else "BA"), "Invalid startup order")
                index(pair["index"], state)
                triplet(pair["initial_menu"])
                require(min(number(pair["enhanced"]), number(pair["plain"])) > 0, "Missing startup time")
                delta = pair["enhanced"] - pair["plain"]
                require(type(pair["delta"]) in (int, float) and math.isclose(delta, pair["delta"], abs_tol=1e-8),
                        "Wrong startup delta")
                deltas.append(delta)
            medians.append(statistics.median(deltas))
        passed &= max(medians) <= 50
        sessions = [s for s in raw["sessions"] if s["mode"] == state]
        require([s["sample_base"] for s in sessions] == list(range(0, 300, 10)), "Missing edit session")
        for session in sessions:
            index(session["index"], state)
            require(set(session["untimed_preconditions"]) == set(TASKS), "Missing precondition")
            for value in session["untimed_preconditions"].values():
                triplet(value)
        menu = raw["menu"][state]
        require(set(menu) == set(TASKS), "Unexpected or missing task")
        percentiles = {}
        for task, rows in menu.items():
            require(len(rows) == 300, "Expected 300 measured edits per task and state")
            stats = [sorted(col)[284] for col in zip(*(triplet(row) for row in rows))]
            passed &= all(v <= limit for v, limit in zip(stats, BUDGETS))
            percentiles[task] = stats
        idle = raw["idle"][state]
        require([s["sample_base"] for s in idle] == [0, 10, 20, 30, 40], "Expected five idle sessions")
        cpu = []
        for sample in idle:
            elapsed = number(sample["seconds"])
            require(elapsed >= 30 and count(sample["processes"]) >= 2, "Incomplete idle sample")
            start, end = sample["ticks_start"], sample["ticks_end"]
            require(type(start) is type(end) is int and end >= start >= 0, "Invalid CPU counter")
            load = 100 * (end-start) / count(sample["ticks_per_second"]) / elapsed
            require(math.isclose(load, number(sample["cpu_one_core"]), abs_tol=1e-8), "Incorrect idle CPU")
            passed &= load < .5
            cpu.append(load)
        results[state] = dict(startup_p50_ms=medians, p95_ms=percentiles, idle_percent=cpu)
    require(raw["limits_ok"] is passed and raw["status"] == ("passed" if passed else "failed"),
            "Raw samples disagree with the declared result")
    return {"passed": passed, "measurements": results}


def checked_payload(bundle, expected, commit):
    require(re.fullmatch("[a-f0-9]{40}", commit), "Expected a full commit ID")
    data = bundle.read_bytes()
    require(hashlib.sha256(data).hexdigest() == expected, "Wrong package SHA-256")
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        def member(name):
            matches = [item for item in archive if item.name == "blueberry/" + name]
            require(len(matches) == 1 and matches[0].isfile(), "Expected one regular " + name)
            return archive.extractfile(matches[0]).read()

        manifest = json.loads(member("manifest.json"), object_pairs_hook=unique)
        payload = member("blueberry")
    build = manifest["build"]
    require(build["commit"] == commit and build["dirty"] is False and build["profile"] == "release"
            and build["allocation_diagnostics"] is False and manifest["target"] == "x86_64-unknown-linux-gnu"
            and hashlib.sha256(payload).hexdigest() == manifest["files"]["blueberry"], "Wrong build identity")
    return payload


def evaluate(bundle, reports, expected, commit):
    binary = hashlib.sha256(checked_payload(bundle, expected, commit)).hexdigest()
    output, versions = {}, {}
    for report in reports:
        raw = json.loads(report.read_bytes(), object_pairs_hook=unique)
        ctx = raw["context"]
        key = (ctx["rig"], ctx["distro"], raw["machine"])
        require(len(versions) == 0 or key in versions, "Run each rig separately")
        editors = versions.setdefault(key, {})
        require(editors.setdefault(ctx["editor"], ctx["version"]) == ctx["version"], "Editor version changed")
        require(raw["shell"] not in output, "Duplicate report")
        output[raw["shell"]] = verify(raw, expected, binary, commit)
    require(set(output) == AUTO.keys() | MANUAL.keys(), "Require four automatic and four manual reports")
    return output


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("reports", type=Path, nargs="+")
    args = parser.parse_args()
    try:
        summary = evaluate(args.bundle, args.reports, args.sha256.lower(), args.commit)
    except (OSError, ValueError, TypeError, IndexError, KeyError, tarfile.TarError) as exc:
        parser.error(str(exc))
    print(json.dumps(summary, indent=2))
    if not all(r["passed"] for r in summary.values()):
        raise SystemExit("One or more timing groups failed the release thresholds")
