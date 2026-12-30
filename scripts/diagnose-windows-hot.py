"""Run a short untraced Windows comparison on the original CI package.

One description setting per editor. The raw report includes machine
paths and stays on the runner. Only numeric samples and identities leave it.
This cannot qualify a release or replace any of the local gates.
"""
from pathlib import Path
import argparse
import hashlib
import json
import os
import runpy
import subprocess
import tempfile

REVIEW = runpy.run_path(str(Path(__file__).with_name("verify-release-evidence.py")))
require = REVIEW["require"]
STAGES = ("input_echo", "first_menu", "first_candidate_menu", "complete_candidate_menu", "navigation")
COUNT = 30
QUERIES_PER_SESSION = 10


def description_mode(version, requested):
    # Keep the CI profile pinned unless an A/B series explicitly selects
    # another setting before the first observation.
    require(requested is None or type(requested) is bool, "Expected a description setting")
    return (version != "2.0.0") if requested is None else requested


def session_starts(group, sessions):
    # measure_session runs the initial query and a control query before
    # collecting any hot samples. Keep these boundaries explicit. In
    # particular, hot_preparation_status contains local paths and JSON.
    for key in ("first_query", "hot_preparation_wait"):
        metric = group.get(key)
        REVIEW["samples"](metric, sessions, key)
        require(metric.get("unit") == "ms" and min(metric["samples"]) >= 0,
                f"Invalid {key} clock")
    starts = []
    for index in range(sessions):
        offset = index * QUERIES_PER_SESSION
        row = group["observations"][offset]
        starts.append(dict(first_hot_ordinal=offset + 1,
                           hot_count=min(QUERIES_PER_SESSION, COUNT - offset),
                           preparation_wait_ms=group["hot_preparation_wait"]["samples"][index],
                           initial_complete_menu_ms=group["first_query"]["samples"][index],
                           first_hot_after_echo_ms=row["first_candidate_menu"] - row["input_echo"]))
    return starts


def summarize(report, digest, commit, profile, *, descriptions=None):
    major, version = REVIEW["check_identity"](report, digest, profile)
    require(report["source_commit"] == report["probe_source_commit"] == commit
            and report["source_dirty"] is False and report["probe_source_dirty"] is False
            and report["probe_executable_sha256"].upper() == digest, "Different probe or product")
    require(report["trace"] == "disabled" and report["no_history"] is True
            and report["transport"] == "pipe" and report["transport_degraded"] is False
            and report["host_mode"] == "direct" and report["candidate_stage_schema"] == 2
            and report["queries_per_session"] == QUERIES_PER_SESSION and report["samples_per_cache_mode"] == COUNT
            and report["acceptance_sample_count_ok"] is False
            and report["descriptions"] is description_mode(version, descriptions), "Unexpected observation mode")
    REVIEW["check_conpty"](report, report["product_conpty"], profile)
    private = report["private_editors"]
    name = "Microsoft.PowerShell.PSReadLine" + ("2" if version == "2.0.0" else "") + ".dll"
    dll, = (f["sha256"] for f in private["files"] if f["version"] == version and f["path"] == name)
    rows = report["scenarios"]
    require(len(rows) == 6 and {s["name"] for s in rows} == REVIEW["SCENARIOS"], "Missing scenario")
    result = dict(diagnostic_only=True, commit=commit, exe_sha256=digest, profile=profile, editor_sha256=dll,
                  conpty_sha256=report["probe_conpty"]["sha256"], descriptions=report["descriptions"],
                  units="ms", samples_per_cache=COUNT, observations={}, native_echo_controls={},
                  session_starts={})
    for s in rows:
        key = s["name"]
        control = s["same_pwsh_baseline"]["input_echo_control"]
        REVIEW["samples"](control, 10, key)
        require(min(control["samples"]) >= 0, "Invalid control clock")
        result["native_echo_controls"][key] = control["samples"]
        for cache in ("cache_hit", "cache_miss"):
            g = s[cache]
            sessions = (COUNT + QUERIES_PER_SESSION - 1) // QUERIES_PER_SESSION
            require(g["psreadline_versions"] == [version] * sessions and len(g["editors"]) == sessions
                    and all(e["mode"] == "editor_hooks_v1" and e["dll_sha256"].lower() == dll.lower()
                            and e["patch"] == private["patch"] and not e["fallback_reason"]
                            for e in g["editors"]), "Different editor")
            shell = result.setdefault("shell", g["shell_versions"][0])
            require(shell.startswith(major) and g["shell_versions"] == [shell] * sessions, "Shell changed")
            label = key + "/" + cache
            summary = {}
            for stage in STAGES:
                median, p95 = REVIEW["samples"](g[stage], COUNT, stage)
                values = g[stage]["samples"]
                require(values == [o[stage] for o in g["observations"]], "Observation mismatch")
                summary[stage] = dict(median=median, p95=p95, samples=values)
            for o in g["observations"]:
                require(0 <= o["input_echo"] <= o["first_menu"] <= o["first_candidate_menu"]
                        <= o["complete_candidate_menu"] and o["navigation"] >= 0, "Clock order")
            result["observations"][label] = summary
            result["session_starts"][label] = session_starts(g, sessions)
    return result


def run(args, *, descriptions=None):
    executable = args.exe.resolve(strict=True)
    digest = hashlib.sha256(executable.read_bytes()).hexdigest().upper()
    shell, _, version = REVIEW["PROFILES"][args.profile]
    require(args.shell.name.lower() == shell and len(args.commit) == 40, "Wrong shell or revision")
    require(not args.output.exists(), "Diagnostic output already exists")
    # Keep local failure evidence outside the path uploaded by Actions.
    root = Path(tempfile.mkdtemp(prefix="bb-hot-"))
    print("Local diagnostic directory:", root, flush=True)
    raw = root / "hot.json"
    cmd = [executable, "beta-probe", "--shell", args.shell.resolve(strict=True), "--samples", str(COUNT),
           "--transport", "pipe", "--host-mode", "direct", "--host-executable", executable, "--output", raw]
    if not description_mode(version, descriptions):
        cmd.append("--no-descriptions")
    env = dict(os.environ, BLUEBERRY_NO_HISTORY="1", POWERSHELL_UPDATECHECK="Off",
               BLUEBERRY_BENCH_EVIDENCE=str(root / "evidence"))
    require(Path(env["BLUEBERRY_TEST_PSREADLINE_MODULE"]).is_file(), "Missing original module")
    with (root / "probe.log").open("xb") as log:
        subprocess.run(cmd, cwd=root, env=env, stdout=log, check=True, timeout=1200)
    result = summarize(json.loads(raw.read_bytes()), digest, args.commit, args.profile, descriptions=descriptions)
    result["raw_sha256"] = hashlib.sha256(raw.read_bytes()).hexdigest()
    with args.output.open("x", encoding="utf-8") as f:
        json.dump(result, f, allow_nan=False)
    for label, group in result["observations"].items():
        print("Diagnostic P95 ms", label, *(f"{k}={v['p95']:.3f}" for k, v in group.items()))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("exe", "shell", "output"):
        parser.add_argument("--" + arg, type=Path, required=True)
    parser.add_argument("--profile", choices=REVIEW["PROFILES"], required=True)
    parser.add_argument("--commit", required=True)
    run(parser.parse_args())
