"""Run a short Windows comparison on the original CI package.

The default run is untraced. A separate --editor-spans run correlates
editor clocks. --tiering-comparison uses four more untraced PS7 batches
with an isolated child environment. Its default B arm requests immediate
call counting. The "disabled" experiment requests no tiered compilation.
Each has its own format. Raw reports and traces
stay on the runner. Only numeric samples and identities leave it.
This cannot qualify a release or replace any of the local gates.
"""
from pathlib import Path
import argparse
import ctypes
import hashlib
import json
import math
import os
import re
import runpy
import subprocess
import tempfile

REVIEW = runpy.run_path(str(Path(__file__).with_name("verify-release-evidence.py")))
require = REVIEW["require"]
STAGES = ("input_echo", "first_menu", "first_candidate_menu", "complete_candidate_menu", "navigation")
COUNT = 30
QUERIES_PER_SESSION = 10
TIERING_SETTINGS = {
    "call-counting": "DOTNET_TC_CallCountingDelayMs",
    "disabled": "DOTNET_TieredCompilation",
}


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
    return _checked_summary(report, digest, commit, profile, "disabled", descriptions)


def _checked_summary(report, digest, commit, profile, trace, descriptions):
    major, version = REVIEW["check_identity"](report, digest, profile)
    require(report["source_commit"] == report["probe_source_commit"] == commit
            and report["source_dirty"] is False and report["probe_source_dirty"] is False
            and report["probe_executable_sha256"].upper() == digest, "Different probe or product")
    require(report["trace"] == trace and report["no_history"] is True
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


def public_timing(row):
    # The analyzer also returns raw observations, absolute clocks and
    # event names. Select individual durations, never a whole input object.
    stages = STAGES if row["sample"] >= 0 else STAGES[:-1]
    values = {key: row[key] for key in stages}
    require(all(type(x) in (int, float) and math.isfinite(x) and x >= 0 for x in values.values()),
            "Invalid observation")
    require(values["input_echo"] <= values["first_menu"] <= values["first_candidate_menu"]
            <= values["complete_candidate_menu"], "Clock order")
    for source, keys in (
        ("confirmation_spans_ms", ("input__input_sent", "input_sent__editor_first_decoded",
                                   "editor_first_decoded__editor_read_drained",
                                   "editor_read_drained__editor_group_first_key",
                                   "editor_group_first_key__editor_key_received",
                                   "editor_key_received__editor_native_dispatch",
                                   "editor_native_dispatch__editor_native_complete",
                                   "editor_native_complete__editor_confirmed")),
        ("first_candidate_spans_ms", ("input__editor_confirmed", "editor_confirmed__direct_frame_ready",
                                      "direct_frame_ready__editor_frame_received",
                                      "editor_frame_received__editor_refresh_enter",
                                      "editor_refresh_enter__first_candidate_arrival")),
        ("delivery_spans_ms", ("editor_confirmed__direct_layout_start", "direct_layout_start__direct_layout_end",
                               "direct_layout_end__direct_query_dispatch", "direct_query_dispatch__direct_frame_ready",
                               "direct_frame_ready__direct_frame_sent", "direct_frame_sent__editor_frame_received")),
        ("navigation_spans_ms", ("input__editor_frame_received", "editor_frame_received__editor_refresh_enter",
                                 "editor_refresh_enter__arrival", "input__sent", "sent__editor_frame_received",
                                 "editor_menu_written__arrival")),
    ):
        if source == "navigation_spans_ms" and row["sample"] < 0:
            continue
        # Keep uncorrelated timings. A null breakdown is distinct from
        # zero elapsed time. Concurrent reader/writer gaps can be negative.
        values[source] = None
        if source in row:
            spans = {key: row[source][key] for key in keys}
            require(all(type(x) in (int, float) and math.isfinite(x) for x in spans.values()),
                    "Invalid editor span")
            values[source] = spans
    return values


def editor_timings(report, digest, commit, profile, traces, data, frequency, *, descriptions=None):
    require(report.get("diagnostic_only") is True and type(frequency) is int and frequency > 0,
            "Expected a diagnostic trace and QPC frequency")
    summary = _checked_summary(report, digest, commit, profile, "enabled_diagnostic", descriptions)
    require(re.fullmatch(r"[0-9a-fA-F]{40}", commit)
            and all(re.fullmatch(r"[0-9a-fA-F]{64}", summary[k])
                    for k in ("exe_sha256", "editor_sha256", "conpty_sha256"))
            and re.fullmatch(r"[0-9]+(?:\.[0-9]+){1,3}", summary["shell"]), "Invalid diagnostic identity")
    analyze = runpy.run_path(str(Path(__file__).with_name("analyze-editor-trace.py")))["analyze"]
    # The setup pass checks all twelve records per session against this
    # report, including hot order and the initial complete-menu clock.
    setup = analyze(report, traces, frequency, session_data=data)
    hot = analyze(report, traces, frequency)
    sessions = {}
    for label, starts in summary["session_starts"].items():
        sessions[label] = [dict(first_hot_ordinal=s["first_hot_ordinal"],
                                preparation_wait_ms=s["preparation_wait_ms"], hot=[]) for s in starts]
    for row in setup + hot:
        label = row["scenario"] + "/cache_" + row["cache"]
        index = row["sample"]
        if index < 0:
            entry = sessions[label][row["session"]]
            phase = row["phase"]
            require(phase in ("initial", "control") and phase not in entry, "Duplicate setup query")
            entry[phase] = public_timing(row)
        else:
            entry = sessions[label][index // QUERIES_PER_SESSION]
            require(index + 1 == entry["first_hot_ordinal"] + len(entry["hot"]), "Hot query order")
            entry["hot"].append(public_timing(row))
    require(all("initial" in s and "control" in s and len(s["hot"]) == QUERIES_PER_SESSION
                for group in sessions.values() for s in group), "Incomplete editor trace")
    result = {key: summary[key] for key in ("commit", "profile", "shell", "exe_sha256", "editor_sha256",
                                            "conpty_sha256", "descriptions", "units")}
    return dict(result, diagnostic_only=True, trace="enabled_diagnostic", qpc_frequency=frequency,
                sessions=sessions)


def _observe(args, *, descriptions=None, editor_spans=False, arm=None):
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
    if editor_spans:
        cmd.extend(["--diagnostic-trace-directory", root / "traces"])
    env = dict(os.environ, BLUEBERRY_NO_HISTORY="1", POWERSHELL_UPDATECHECK="Off",
               BLUEBERRY_BENCH_EVIDENCE=str(root / "evidence"))
    if arm is not None:
        require(not editor_spans and args.profile == "ps7-2.4.5", "Expected untraced PS7")
        env = comparison_environment(env, arm, args.tiering_comparison)
    require(Path(env["BLUEBERRY_TEST_PSREADLINE_MODULE"]).is_file(), "Missing original module")
    with (root / "probe.log").open("xb") as log:
        subprocess.run(cmd, cwd=root, env=env, stdout=log, check=True, timeout=1200)
    report = json.loads(raw.read_bytes())
    if editor_spans:
        frequency = ctypes.c_longlong()
        require(ctypes.windll.kernel32.QueryPerformanceFrequency(ctypes.byref(frequency)), "QPC unavailable")
        evidence, = (root / "evidence").glob("blueberry-beta-metrics-*")
        result = editor_timings(report, digest, args.commit, args.profile, root / "traces",
                                evidence / "data", frequency.value, descriptions=descriptions)
    else:
        result = summarize(report, digest, args.commit, args.profile, descriptions=descriptions)
    result["raw_sha256"] = hashlib.sha256(raw.read_bytes()).hexdigest()
    return result, report, root


def run(args, *, descriptions=None, editor_spans=False):
    result, _, _ = _observe(args, descriptions=descriptions, editor_spans=editor_spans)
    with args.output.open("x", encoding="utf-8") as f:
        json.dump(result, f, allow_nan=False)
    for label, group in result.get("observations", {}).items():
        print("Diagnostic P95 ms", label, *(f"{k}={v['p95']:.3f}" for k, v in group.items()))


def comparison_environment(parent, arm, experiment="call-counting"):
    # Do not replace an explicit choice, modify os.environ, or affect a
    # following measurement. Select a single setting for B only.
    require(arm in ("A", "B"), "Invalid tiering arm")
    require(experiment in TIERING_SETTINGS, "Invalid tiering experiment")
    prefixes = ("DOTNET_TC_", "COMPLUS_TC_", "DOTNET_TIERED", "COMPLUS_TIERED")
    require(not any(key.upper().startswith(prefixes) for key in parent),
            "Expected inherited runtime defaults")
    env = parent.copy()
    if arm == "B":
        env[TIERING_SETTINGS[experiment]] = "0"
    return env


def setup_clocks(report, data):
    """Read the two existing setup queries, without instrumentation in the editor."""
    clocks = {}
    for scenario in report["scenarios"]:
        name = scenario["name"]
        require(name in REVIEW["SCENARIOS"], "Unexpected scenario")
        for mode in ("miss", "hit"):
            group = scenario["cache_" + mode]
            entries = clocks[name + "/cache_" + mode] = []
            for i, initial in enumerate(group["first_query"]["samples"]):
                path = data / name / f"pair-{i}" / f"observations-{mode}-{i}.jsonl"
                records = [json.loads(line) for line in path.read_bytes().splitlines()]
                require([r["sample"] for r in records] == list(range(-2, QUERIES_PER_SESSION))
                        and all(r["complete"] is True for r in records), "Incomplete session")
                rows = [r["observation"] for r in records]
                start = i * QUERIES_PER_SESSION
                require(rows[0]["complete_candidate_menu"] == initial
                        and rows[2:] == group["observations"][start:start + QUERIES_PER_SESSION],
                        "Session differs from untraced report")
                entry = {}
                for phase, row in zip(("initial", "control"), rows[:2]):
                    values = {k: row[k] for k in STAGES[:-1]}
                    require(all(type(n) in (int, float) and math.isfinite(n) and n >= 0
                                for n in values.values())
                            and list(values.values()) == sorted(values.values()), "Bad setup clock")
                    entry[phase] = values
                entries.append(entry)
    return clocks


def tiering_comparison(args):
    require(args.profile == "ps7-2.4.5" and not args.output.exists(),
            "Expected a new PS7 comparison")
    shell = args.shell.resolve(strict=True)
    config = shell.with_name("pwsh.runtimeconfig.json")
    runtime = json.loads(config.read_bytes())["runtimeOptions"]
    settings = runtime["configProperties"]
    experiment = args.tiering_comparison
    require(experiment in TIERING_SETTINGS, "Invalid tiering experiment")
    if experiment == "disabled":
        # Starting in .NET 9, an environment override takes precedence over
        # the TieredCompilation setting in the application's runtimeconfig.
        target = re.fullmatch(r"net([0-9]+)\.[0-9]+", runtime.get("tfm", ""))
        require(target and int(target[1]) >= 9, "Expected .NET 9 or later")
    require(settings.get("System.Runtime.TieredCompilation") is True
            and not any("callcountingdelay" in name.lower() for name in settings),
            "Expected tiered compilation without a configured delay")

    def fingerprint():
        return tuple(hashlib.sha256(p.read_bytes()).hexdigest() for p in (shell, config))

    frozen = fingerprint()
    identity = None
    runs = []
    order = "ABBA"
    for arm in order:
        result, report, root = _observe(args, arm=arm)
        require(re.fullmatch(r"[0-9a-fA-F]{40}", result["commit"])
                and re.fullmatch(r"7(?:\.[0-9]+){1,3}", result["shell"])
                and all(re.fullmatch(r"[0-9a-fA-F]{64}", result[k])
                        for k in ("exe_sha256", "editor_sha256", "conpty_sha256")),
                "Unexpected comparison identity")
        # Keep private values local. Runtime paths may differ per process.
        current = ([report[k] for k in ("machine_id", "parent_path_pathext_sha256", "power_policy",
                                       "profile_sha256", "terminal_columns", "terminal_rows",
                                       "private_editors", "product_conpty")],
                   [result[k] for k in ("commit", "shell", "exe_sha256", "editor_sha256",
                                        "conpty_sha256", "descriptions")])
        if identity is None:
            identity = current
        require(current == identity and fingerprint() == frozen, "Changed comparison environment")
        evidence, = (root / "evidence").glob("blueberry-beta-metrics-*")
        runs.append(dict(arm=arm, summary=result, setup=setup_clocks(report, evidence / "data")))
        print("Tiering comparison", len(runs), arm, "complete", flush=True)
    result = dict(diagnostic_only=True, order=order, trace="disabled", shell_sha256=frozen[0],
                  runtime_config_sha256=frozen[1], runs=runs,
                  settings={"A": "inherited", "B": TIERING_SETTINGS[experiment] + "=0"})
    with args.output.open("x", encoding="utf-8") as f:
        json.dump(result, f, allow_nan=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("exe", "shell", "output"):
        parser.add_argument("--" + arg, type=Path, required=True)
    parser.add_argument("--profile", choices=REVIEW["PROFILES"], required=True)
    parser.add_argument("--commit", required=True)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--editor-spans", action="store_true", help="Separate traced diagnostic only")
    mode.add_argument("--tiering-comparison", choices=TIERING_SETTINGS, nargs="?", const="call-counting",
                      help="Separate PS7 ABBA diagnostic only (default: call-counting)")
    args = parser.parse_args()
    if args.tiering_comparison:
        tiering_comparison(args)
    else:
        run(args, editor_spans=args.editor_spans)
