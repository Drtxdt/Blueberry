#!/usr/bin/env python3
"""Fail closed when release measurements do not match the packaged EXE.

Usage: python scripts/verify-release-evidence.py EVIDENCE.json PACKAGE.zip --commit SHA --public-beta6-package BETA6.zip
The evidence file and its raw reports are release assets. They are produced only
after a source commit and its final package have been frozen.
"""

import argparse
import hashlib
import importlib.util
import json
import math
import re
import statistics
import sys
import zipfile
from pathlib import Path, PurePosixPath, PureWindowsPath

import tomllib

VERSION = tomllib.loads((Path(__file__).resolve().parents[1] / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
USER_TRIAL_WAIVERS = {"0.5.0", "0.5.1", "0.5.2", "0.5.3", "0.5.4", "0.6.0"}  # No external testers are available; local acceptance is separate.
# Only external trials are waived for this release train. Owner, real
# terminal, package and all numerical checks are still mandatory.
if re.fullmatch(r"1\.0\.0(?:-(?:beta|rc)\.\d+)?", VERSION):
    USER_TRIAL_WAIVERS.add(VERSION)
V1_GATES = int(VERSION.split(".")[0]) >= 1
PERFORMANCE_WAIVERS = {"0.5.0", "0.5.1", "0.5.2", "0.5.3"}
PERFORMANCE_AUTHORIZATION = {"0.5.3": "三轮优化后，完整有效的测量仍未全部达标"}
TERMINAL_WAIVERS = {"0.5.0", "0.5.1", "0.5.2"}  # User explicitly continued manual-check waivers for 0.5.2.
PROFILES = {
    "ps51-2.0.0": ("powershell.exe", "5.", "2.0.0"),
    "ps51-2.4.5": ("powershell.exe", "5.", "2.4.5"),
    "ps7-2.4.5": ("pwsh.exe", "7.", "2.4.5"),
}
VARIANTS = {
    "pipe_with_descriptions": ("pipe", True),
    "pipe_without_descriptions": ("pipe", False),
}
NESTED_VARIANTS = {"osc_with_descriptions": "osc", "osc_without_descriptions": "osc", "pipe_with_descriptions": "pipe"}
SCENARIOS = {"root", "git", "cargo", "js", "path", "fuzzy"}
COMPARISON_MODES = ("plain", "beta6", "candidate", "inshellisense")
TERMINAL_TASKS = {"ime", "font_zoom", "selection", "paste", "nested_program"}
# A version bump must not silently bypass the manual, latency and resource matrices.
REQUIRE_FULL_MATRIX = VERSION not in {"0.5.0", "0.5.1", "0.5.2"}
CURRENT_TERMINAL_TASKS = TERMINAL_TASKS | {
    "unicode", "right_text", "line_wrap", "multiline_paste", "small_window",
    "live_resize", "history_rgb", "history_attributes", "alt_screen", "ctrl_c_pip", "ctrl_c_npm",
    "undo_redo", "bridge_recovery", "history_browsing",
}
VSCODE_TASKS = {"startup", "input", "menu", "tab", "ctrl_c"}
USER_TASKS = {"install", "explain", "project_parameters", "template", "exit_restore"}
INSTALL_TASKS = {"install", "upgrade", "rollback", "uninstall", "queued_maintenance", "interrupted_maintenance"}
HEX64 = re.compile(r"[0-9A-Fa-f]{64}\Z")
HEX40 = re.compile(r"[0-9A-Fa-f]{40}\Z")
_resource_spec = importlib.util.spec_from_file_location("release_resource_statistics", Path(__file__).with_name("resource-statistics.py"))
_resources = importlib.util.module_from_spec(_resource_spec)
_resource_spec.loader.exec_module(_resources)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def read_json(path):
    def unique(pairs):
        result = {}
        for key, value in pairs:
            require(key not in result, f"duplicate JSON key {key!r} in {path}")
            result[key] = value
        return result

    with path.open("r", encoding="utf-8") as source:
        return json.load(source, object_pairs_hook=unique)


def sha256_file(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest().upper()


def sha256_zip_member(archive, name):
    digest = hashlib.sha256()
    with archive.open(name) as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest().upper()


def check_direct_editors(archive, editors):
    """Bind the optional standalone files to the measured executable's editor identity."""
    names = {item.filename for item in archive.infolist() if not item.is_dir()
             and item.filename.casefold().startswith("direct-editors/")}
    if "direct_module_tree" not in editors:
        require(not names, "standalone editor tree missing build identity")
        return
    require(type(editors["direct_module_tree"]) is int and editors["direct_module_tree"] == 1,
            "unknown standalone editor layout")
    bridge = editors.get("standalone_cache", {}).get("bridge_sha256")
    require(isinstance(bridge, str) and HEX64.fullmatch(bridge), "missing standalone bridge digest")
    expected = {}
    for version in ("2.0.0", "2.4.5"):
        root = f"direct-editors/{version}/PSReadLine/{version}/"
        expected[root + "direct-bridge.dll"] = bridge.upper()
        for item in editors["files"]:
            if item["version"] != version:
                continue
            path = item["path"]
            require(path and path not in (".", "direct-bridge.dll") and "\\" not in path and ":" not in path
                    and not PurePosixPath(path).is_absolute() and ".." not in PurePosixPath(path).parts
                    and PurePosixPath(path).as_posix() == path, "invalid standalone editor asset path")
            expected[root + path] = item["sha256"].upper()
        require(all(root + name in expected for name in ("PSReadLine.psd1", "PSReadLine.psm1")),
                "incomplete standalone editor templates")
    require(names == set(expected) and len({name.casefold() for name in names}) == len(names),
            "standalone editor files differ from build identity")
    # Layout 1 uses exactly two edits to the original launch scripts.
    # Verify the loader directives and compare the remaining bytes to the
    # embedded sources, even if release.json matches a modified script.
    header = b"RequiredAssemblies = 'direct-bridge.dll'\r\nRootModule ="
    suffix = b"\r\n[Blueberry.Direct.Bridge]::PrepareDirectModule([Microsoft.PowerShell.PSConsoleReadLine])\r\n"
    for name, digest in expected.items():
        if name.endswith("/PSReadLine.psd1"):
            data = archive.read(name)
            require(data.count(header) == 1, "standalone manifest bridge missing")
            actual = hashlib.sha256(data.replace(header, b"RootModule =", 1)).hexdigest().upper()
        elif name.endswith("/PSReadLine.psm1"):
            data = archive.read(name)
            require(data.endswith(suffix), "standalone module initialization missing")
            actual = hashlib.sha256(data.removesuffix(suffix)).hexdigest().upper()
        else:
            actual = sha256_zip_member(archive, name)
        require(actual == digest, f"standalone editor content mismatch for {name}")


def evidence_file_path(root, relative):
    require(isinstance(relative, str) and bool(relative), "evidence path must be a nonempty string")
    parts = PurePosixPath(relative).parts
    require(
        "\\" not in relative and not PurePosixPath(relative).is_absolute()
        and all(part not in ("", ".", "..") and ":" not in part for part in parts),
        "report path must be a safe relative POSIX path",
    )
    path = (root / relative).resolve(strict=True)
    require(path.is_relative_to(root), f"report leaves evidence directory: {relative}")
    return path


def report_path(root, relative):
    require(isinstance(relative, str) and relative.endswith(".json"), "report path must be .json")
    return evidence_file_path(root, relative)


def samples(value, count, metric):
    require(isinstance(value, dict), f"{metric} is missing")
    series = value.get("samples")
    require(isinstance(series, list) and len(series) == count, f"{metric}: expected {count} samples")
    require(
        all(isinstance(item, (int, float)) and not isinstance(item, bool) and math.isfinite(item) for item in series),
        f"{metric}: samples must be finite numbers",
    )
    expected_median = statistics.median(series)
    expected_p95 = sorted(series)[math.ceil(0.95 * count) - 1]
    require(math.isclose(value.get("median", float("nan")), expected_median, abs_tol=0.0001), f"{metric}: median disagrees with raw samples")
    require(math.isclose(value.get("p95", float("nan")), expected_p95, abs_tol=0.0001), f"{metric}: P95 disagrees with raw samples")
    return expected_median, expected_p95


def check_identity(report, executable_hash, profile):
    shell_name, shell_major, psreadline = PROFILES[profile]
    require(report.get("build") == "release", f"{profile}: debug report")
    require(report.get("platform") == "windows" and report.get("arch") == "x86_64", f"{profile}: wrong platform")
    require(report.get("executable_sha256", "").upper() == executable_hash, f"{profile}: different executable")
    require(PureWindowsPath(report.get("shell", "")).name.lower() == shell_name, f"{profile}: wrong shell")
    return shell_major, psreadline


def check_conpty(report, expected, label, product=True):
    runtime = report.get("probe_conpty", {})
    require(runtime.get("mode") == "pinned", f"{label}: verified probe ConPTY missing")
    for key in ("package", "version", "sha256", "files"):
        require(runtime.get(key) == expected.get(key), f"{label}: probe ConPTY identity mismatch ({key})")
        if product:
            require(report.get("product_conpty", {}).get(key) == expected.get(key), f"{label}: product ConPTY identity mismatch ({key})")


def check_frozen_report(report, commit, environment, label):
    require(report.get("source_commit", "").lower() == commit.lower(), f"{label}: source commit mismatch")
    require(report.get("source_dirty") is False, f"{label}: unfrozen or unknown build state")
    for field in ("machine_id", "power_policy", "profile_sha256", "terminal_rows", "terminal_columns"):
        require(report.get(field) == environment.get(field), f"{label}: environment changed ({field})")
    require(report.get("trace") == "disabled", f"{label}: diagnostic trace enabled")
    require(report.get("diagnostic_only") is not True, f"{label}: diagnostic probe cannot qualify")
    if "probe_build_profile" in report:
        require(report["probe_build_profile"] == "release" and report.get("probe_source_dirty") is False,
                f"{label}: probe is not a frozen release build")
    require(report.get("os_cache_cleared") is False, f"{label}: OS cache state missing or changed")


def check_versions(versions, expected, count, label):
    require(isinstance(versions, list) and len(versions) == count, f"{label}: missing version samples")
    require(all(isinstance(value, str) and value.startswith(expected) for value in versions), f"{label}: version mismatch")


def check_startup(path, executable_hash, profile, enforce_gate=True, entry="direct_executable"):
    report = read_json(path)
    require(report.get("actual_entry", "direct_executable") == entry,
            f"{profile}: automatic profile measurements cannot substitute for direct startup or vice versa")
    shell_major, psreadline = check_identity(report, executable_hash, profile)
    require(report.get("schema") == 3 and report.get("measurement") == "complete_product", f"{profile}: startup must measure the complete product")
    require(report.get("host_mode") == "direct" and report.get("actual_host_modes") == ["direct"] * report.get("iterations", 0)
            and report.get("actual_transports") == ["pipe"] * report.get("iterations", 0), f"{profile}: direct startup host/transport mismatch")
    require(report.get("adapter_source") == "embedded", f"{profile}: external adapter")
    require(report.get("profile_mode") == "with_profile" and report.get("no_profile") is False, f"{profile}: profile disabled")
    count = report.get("iterations")
    require(type(count) is int and count >= 30, f"{profile}: fewer than 30 startup pairs")
    check_versions(report.get("shell_versions"), shell_major, count, f"{profile} shell")
    check_versions(report.get("psreadline_versions"), psreadline, count, f"{profile} PSReadLine")
    median, _ = samples(report.get("paired_first_input_delta"), count, f"{profile} startup")
    for metric in ("plain_first_input", "candidate_first_input", "first_key_echo", "first_static_candidate", "first_dynamic_candidate"):
        samples(report.get(metric), count, f"{profile} {metric}")
        require(all(value >= 0 for value in report[metric]["samples"]), f"{profile}: negative {metric} duration")
    require(all(math.isclose(candidate - plain, delta, abs_tol=0.0001)
                for plain, candidate, delta in zip(report["plain_first_input"]["samples"],
                    report["candidate_first_input"]["samples"], report["paired_first_input_delta"]["samples"])),
            f"{profile}: paired startup delta disagrees with raw product and plain samples")
    require(report.get("startup_orders") == [["plain", "candidate"] if index % 2 == 0 else ["candidate", "plain"] for index in range(count)],
            f"{profile}: startup order is not alternating")
    require(report.get("actual_automatic_menu") == [True] * count, f"{profile}: automatic direct menu unavailable at startup")
    if enforce_gate:
        require(median <= 50.0, f"{profile}: startup P50 {median:.3f} ms exceeds 50 ms")
    return median > 50.0


def check_entry_batches(evidence, root, profile, commit, executable_hash, conpty):
    cells = evidence.get("startup_entry_reports", {}).get(profile, {})
    expected = {(entry, cache) for entry in ("direct_executable", "isolated_automatic_profile") for cache in ("cold", "warm")}
    require(set(cells) == {f"{entry}/{cache}" for entry, cache in expected}, f"{profile}: startup entry matrix incomplete")
    sessions = set()
    anchor = None
    for entry, cache in sorted(expected):
        batches = cells[f"{entry}/{cache}"]
        require(isinstance(batches, list) and len(batches) == 2, f"{profile}: need two independent batches")
        for relative in batches:
            path = report_path(root, relative)
            report = read_json(path)
            session = report.get("scratch_directory")
            require(isinstance(session, str) and session and session not in sessions, "duplicate or missing startup batch")
            sessions.add(session)
            require(report.get("actual_entry") == entry and report.get("local_cache_state") == cache
                    and report.get("local_appdata_isolated") is True and report.get("editor_eligible") is True,
                    f"{profile}: wrong startup entry, cache or editor")
            observations = report.get("system_metadata_observations", [])
            require(len(observations) == report.get("iterations") and all(
                item.get("cache") == ("hit" if cache == "warm" else "rebuild") for item in observations),
                f"{profile}: observed cache differs")
            environment = {key: report.get(key) for key in (
                "machine_id", "power_policy", "profile_sha256", "terminal_rows", "terminal_columns")}
            require(environment["machine_id"] and environment["power_policy"] and
                    HEX64.fullmatch(environment["profile_sha256"] or "") and
                    (environment["terminal_rows"], environment["terminal_columns"]) == (30, 120),
                    "incomplete startup batch environment")
            if anchor is None:
                anchor = environment
            check_frozen_report(report, commit, anchor, profile)
            check_conpty(report, conpty, profile)
            check_startup(path, executable_hash, profile, entry=entry)


def check_hot(path, executable_hash, profile, variant, enforce_gate=True):
    report = read_json(path)
    shell_major, psreadline = check_identity(report, executable_hash, profile)
    transport, descriptions = VARIANTS[variant]
    require(report.get("schema") == 2 and report.get("host_mode") == "direct", f"{profile}/{variant}: formal hot matrix must use direct host")
    if REQUIRE_FULL_MATRIX:
        require(report.get("candidate_stage_schema") == (2 if V1_GATES else 1),
                f"{profile}/{variant}: first/complete candidate measurements missing or old navigation schema")
    require(report.get("transport") == transport and report.get("descriptions") is descriptions, f"{profile}/{variant}: wrong variant")
    require(report.get("trace") == "disabled" and report.get("profile_mode") == "preserved", f"{profile}/{variant}: trace or profile mismatch")
    require(report.get("transport_degraded") is False, f"{profile}/{variant}: transport degraded")
    require(report.get("target", {}).get("status") in ("passed", "failed"), f"{profile}/{variant}: target invalid or incomplete")
    if enforce_gate:
        require(report.get("target", {}).get("status") == "passed", f"{profile}/{variant}: target failed")
    count = report.get("samples_per_cache_mode")
    require(type(count) is int and count >= 300, f"{profile}/{variant}: fewer than 300 samples")
    scenarios = report.get("scenarios")
    require(isinstance(scenarios, list) and {item.get("name") for item in scenarios} == SCENARIOS and len(scenarios) == 6, f"{profile}/{variant}: six scenarios required")
    missed = False
    for scenario in scenarios:
        name = scenario["name"]
        for cache_mode in ("cache_miss", "cache_hit"):
            label = f"{profile}/{variant}/{name}/{cache_mode}"
            measurement = scenario.get(cache_mode, {})
            session_count = math.ceil(count / 10)
            check_versions(measurement.get("shell_versions"), shell_major, session_count, f"{label} shell")
            check_versions(measurement.get("psreadline_versions"), psreadline, session_count, f"{label} PSReadLine")
            require(measurement.get("actual_transport") == [transport] * session_count, f"{label}: transport mismatch")
            require(measurement.get("actual_host_mode") == ["direct"] * session_count and measurement.get("automatic_menu") == [True] * session_count, f"{label}: automatic direct menu unavailable")
            acceptance = scenario.get("acceptance", {}).get(cache_mode, {})
            require(acceptance.get("status") in ("passed", "failed"), f"{label}: acceptance invalid or incomplete")
            require(acceptance.get("observed_samples") == count and acceptance.get("expected_samples") == count, f"{label}: sample count mismatch")
            _, p95 = samples(acceptance.get("statistics"), count, label)
            if enforce_gate:
                require(p95 <= 20.0, f"{label}: P95 {p95:.3f} ms exceeds 20 ms")
            group_failed = p95 > 20.0
            if report.get("candidate_stage_schema") in (1, 2):
                for stage in ("input_echo", "first_menu", "first_candidate_menu", "complete_candidate_menu"):
                    samples(measurement.get(stage), count, f"{label}/{stage}")
                require(acceptance["statistics"]["samples"] == measurement["complete_candidate_menu"]["samples"],
                        f"{label}: gate is not based on complete candidates")
                require(all(0 <= echo <= menu <= first <= complete for echo, menu, first, complete in zip(
                    measurement["input_echo"]["samples"], measurement["first_menu"]["samples"], measurement["first_candidate_menu"]["samples"],
                    measurement["complete_candidate_menu"]["samples"])), f"{label}: invalid candidate stage timing order")
            if V1_GATES:
                for stage in ("first_candidate_menu", "navigation"):
                    _, stage_p95 = samples(measurement.get(stage), count, f"{label}/{stage}")
                    require(min(measurement[stage]["samples"]) >= 0, f"{label}/{stage}: negative latency")
                    if enforce_gate:
                        require(stage_p95 <= 8.0, f"{label}/{stage}: P95 {stage_p95:.3f} ms exceeds 8 ms")
                    group_failed |= stage_p95 > 8.0
            missed |= group_failed
            require(acceptance["status"] == ("failed" if group_failed else "passed"), f"{label}: acceptance disagrees with raw statistics")
    require(report["target"]["status"] == ("failed" if missed else "passed"), f"{profile}/{variant}: target disagrees with raw statistics")
    return missed


def nested_latency(stats, values, label):
    require(isinstance(stats, dict) and stats.get("available") is True and stats.get("unit") == "ms"
            and stats.get("samples") == values, f"{label}: latency series differs from observations")
    require(all(type(v) in (float, int) and math.isfinite(v) and v >= 0 for v in values),
            f"{label}: missing or invalid observation")
    return samples(stats, len(values), label)[1]


def check_nested_group(group, acceptance, count, sessions, profile, transport, runtime, dynamic, label):
    shell, editor = PROFILES[profile][1:]
    require(isinstance(group, dict) and group.get("queries") == count and group.get("sessions") == sessions,
            f"{label}: nested session count mismatch")
    check_versions(group.get("shell_versions"), shell, sessions, f"{label} shell")
    require(group.get("psreadline_versions") == [editor] * sessions, f"{label}: PSReadLine mismatch")
    first = group.get("first_query")
    require(isinstance(first, dict) and isinstance(first.get("samples"), list)
            and len(first["samples"]) == sessions, f"{label}: first query missing")
    nested_latency(first, first["samples"], f"{label}/first_query")
    empty = {"available": False, "missing": True, "samples": [], "unit": "ms"}
    require(group.get("first_dynamic_query") == (first if dynamic else empty),
            f"{label}: inconsistent first dynamic query")
    require(group.get("actual_host_mode") == ["nested"] * sessions
            and group.get("actual_transport") == [transport] * sessions
            and group.get("transport_ineligible_hot_queries") == 0,
            f"{label}: nested host or transport mismatch")
    for key in ("automatic_menu", "hot_preparation_status", "editors", "native_observers"):
        require(isinstance(group.get(key), list) and len(group[key]) == sessions,
                f"{label}: missing session data ({key})")
    # A legacy adapter can omit automatic_menu. Observe the actual candidate
    # and the change of selection instead of inferring either from that flag.
    require(all(type(flag) is bool for flag in group["automatic_menu"])
            and all(isinstance(s, dict) and s.get("source") == "nested_adapter_readiness"
                    for s in group["hot_preparation_status"]), f"{label}: missing nested readiness")
    for item in group["editors"]:
        require(isinstance(item, dict) and item.get("terminal_restore") in ("reserved_below_input", "native_overlay_v4"),
                f"{label}: missing nested restore mode")
        actual = item.get("conpty")
        require(isinstance(actual, dict) and actual.get("mode") == "pinned"
                and all(actual.get(k) == runtime[k] for k in ("package", "version", "sha256", "files")),
                f"{label}: editor ConPTY mismatch")
    missing = group.get("missing")
    require(isinstance(missing, dict) and all(missing.get(k) == 0 for k in (
        "input_echo", "first_menu", "first_candidate_menu", "dynamic_complete_menu")),
        f"{label}: missing nested samples")
    rows = group.get("observations")
    require(isinstance(rows, list) and len(rows) == count and all(isinstance(r, dict) for r in rows),
            f"{label}: nested observations incomplete")
    p95 = {}
    for key in ("input_echo", "first_menu", "first_candidate_menu", "complete_candidate_menu", "navigation"):
        p95[key] = nested_latency(group.get(key), [row.get(key) for row in rows], f"{label}/{key}")
    require(all(row["input_echo"] <= row["first_menu"] <= row["first_candidate_menu"] <= row["complete_candidate_menu"]
                for row in rows), f"{label}: invalid candidate stage timing order")
    complete = group["complete_candidate_menu"]["samples"]
    require(all(group.get("transport_eligible_" + k) == group[k]
                for k in ("first_candidate_menu", "complete_candidate_menu")),
            f"{label}: transport eligibility mismatch")
    require(all("dynamic_complete_menu" in row and row["dynamic_complete_menu"] ==
                (row["complete_candidate_menu"] if dynamic else None) for row in rows),
            f"{label}: dynamic observation mismatch")
    dynamic_stats = group.get("dynamic_complete_menu")
    require(isinstance(dynamic_stats, dict) and dynamic_stats.get("available") is dynamic
            and dynamic_stats.get("samples") == (complete if dynamic else [])
            and group.get("transport_eligible_dynamic_complete_menu") == dynamic_stats,
            f"{label}: dynamic menu series mismatch")
    if dynamic:
        nested_latency(dynamic_stats, complete, f"{label}/dynamic_complete_menu")
    within = p95["first_candidate_menu"] <= 8 and p95["complete_candidate_menu"] <= 20 and p95["navigation"] <= 8
    require(isinstance(acceptance, dict) and acceptance.get("metric") == "complete_candidate_menu"
            and acceptance.get("expected_samples") == acceptance.get("observed_samples") == count
            and acceptance.get("statistics") == group["complete_candidate_menu"]
            and acceptance.get("p95_limit_ms") == 20 and acceptance.get("first_candidate_p95_ms") == p95["first_candidate_menu"]
            and acceptance.get("navigation_p95_ms") == p95["navigation"]
            and acceptance.get("status") == ("passed" if within else "failed"),
            f"{label}: nested reference result disagrees with observations")
    return within, complete, group["input_echo"]["samples"], first["samples"]


def check_nested_probe(report, executable_hash, profile, variant):
    """Check the original beta-probe report. Preserve its direct-host reference verdict."""
    label = f"{profile}/{variant}"
    transport = NESTED_VARIANTS[variant]
    require(report.get("schema") == report.get("candidate_stage_schema") == 2
            and "correctness_status" not in report and "groups" not in report
            and report.get("descriptions") is (variant != "osc_without_descriptions")
            and report.get("profile_mode") == "preserved" and report.get("no_history") is True
            and report.get("diagnostic_only") is False and report.get("trace") == "disabled",
            f"{label}: expected an unmodified nested beta-probe report")
    require(report.get("probe_executable_sha256", "").upper() == executable_hash
            and report.get("probe_source_commit") == report.get("source_commit")
            and report.get("probe_source_dirty") is False and report.get("probe_build_profile") == "release",
            f"{label}: nested probe identity mismatch")
    runtime = report.get("product_conpty")
    require(isinstance(runtime, dict) and all(runtime.get(k) for k in ("package", "version", "sha256", "files")),
            f"{label}: nested product ConPTY missing")
    count = report.get("samples_per_cache_mode")
    require(type(count) is int and 30 <= count <= 10_000 and report.get("queries_per_session") == 10,
            f"{label}: nested performance samples missing")
    sessions = (count + 9) // 10
    require(report.get("sessions_per_cache_mode") == sessions
            and report.get("minimum_acceptance_samples_per_cache_mode") == 300
            and report.get("acceptance_sample_count_ok") is (count >= 300)
            and report.get("actual_transports") == [transport] * (2 * len(SCENARIOS) * sessions),
            f"{label}: inconsistent nested batch")
    scenarios = report.get("scenarios")
    require(isinstance(scenarios, list) and len(scenarios) == len(SCENARIOS)
            and all(isinstance(s, dict) for s in scenarios)
            and {s.get("name") for s in scenarios} == SCENARIOS, f"{label}: nested scenarios missing")
    hot, dynamic_hot, echoes, first, dynamic_first = [], [], [], [], []
    failures = int(count < 300)
    for scenario in scenarios:
        name = scenario["name"]
        dynamic = name in ("cargo", "git", "js", "path")
        require(scenario.get("dynamic") is dynamic, f"{label}/{name}: wrong dynamic classification")
        pairs = scenario.get("cache", {}).get("pairs")
        require(isinstance(pairs, list) and len(pairs) == sessions, f"{label}/{name}: missing cache pairs")
        for index, pair in enumerate(pairs):
            require(isinstance(pair, dict) and pair.get("session") == index
                    and pair.get("queries") == min(10, count - 10 * index)
                    and pair.get("miss_complete") is True and pair.get("hit_complete") is True
                    and pair.get("rewritten_on_hit") is False
                    and pair.get("miss_transport") == pair.get("hit_transport") == [transport],
                    f"{label}/{name}: invalid nested cache pair {index}")
        for mode in ("cache_miss", "cache_hit"):
            ok, values, echo, initial = check_nested_group(
                scenario.get(mode), scenario.get("acceptance", {}).get(mode), count, sessions,
                profile, transport, runtime, dynamic, f"{label}/{name}/{mode}")
            failures += int(not ok)
            echoes.extend(echo)
            first.extend(initial)
            hot.extend(values)
            if dynamic:
                dynamic_hot.extend(values)
                dynamic_first.extend(initial)
    overall = report.get("overall")
    require(isinstance(overall, dict), f"{label}: missing nested totals")
    for key, values in (("first_query", first), ("first_dynamic_query", dynamic_first),
                        ("input_echo", echoes), ("complete_dynamic_menu", dynamic_hot)):
        nested_latency(overall.get(key), values, f"{label}/overall/{key}")
    target = report.get("target", {})
    require(isinstance(target, dict), f"{label}: missing target")
    for key, values in (("hot_menu", hot), ("complete_dynamic_menu", dynamic_hot)):
        p95 = nested_latency(target.get(key), values, f"{label}/{key}")
        require(target.get(key + "_p95_ms") == p95, f"{label}: nested aggregate P95 mismatch")
        if key == "hot_menu":
            failures += int(p95 > 20)
    reasons = target.get("reasons")
    require(isinstance(reasons, list) and len(reasons) == failures
            and all(isinstance(reason, str) and reason.strip() for reason in reasons),
            f"{label}: missing or inconsistent reference failure reasons")
    require(target.get("limits") == {"startup_increment_p50_ms": 50, "first_candidate_p95_ms": 8,
                                     "hot_menu_p95_ms": 20, "navigation_p95_ms": 8}
            and target.get("status") == ("failed" if failures else "passed"),
            f"{label}: nested target disagrees with observations")


def check_nested(path, executable_hash, profile, variant):
    report = read_json(path)
    check_identity(report, executable_hash, profile)
    require(report.get("host_mode") == "nested" and report.get("transport") == NESTED_VARIANTS[variant]
            and report.get("transport_degraded") is False, f"{profile}/{variant}: nested compatibility transport mismatch")
    if V1_GATES:
        return check_nested_probe(report, executable_hash, profile, variant)
    require(report.get("correctness_status") == "passed", f"{profile}/{variant}: nested correctness failed")
    count = report.get("samples_per_group")
    require(type(count) is int and count >= 30, f"{profile}/{variant}: nested performance samples missing")
    groups = report.get("groups")
    require(isinstance(groups, dict) and set(groups) == SCENARIOS, f"{profile}/{variant}: nested scenarios missing")
    for scenario, modes in groups.items():
        require(isinstance(modes, dict) and set(modes) == {"cache_hit", "cache_miss"}, f"{profile}/{scenario}: nested cache groups missing")
        for mode, measurement in modes.items():
            # The nested path is a compatibility path. Its actual performance
            # is mandatory evidence but is not the direct host's <=20ms gate.
            samples(measurement, count, f"{profile}/{variant}/{scenario}/{mode}")


def check_resources(path, executable_hash, commit, profile, environment, manual):
    report = read_json(path)
    require(report.get("mode_scope", "four_way") == "four_way", "Optimization-only resources cannot replace final four-way qualification")
    check_frozen_report(report, commit, environment, f"{profile} resources")
    require(report.get("schema") == 2 and report.get("formal") is True and report.get("measurement_complete") is True,
            f"{profile}: resource collection incomplete")
    require(report.get("profile") == profile and report.get("executable_sha256", "").upper() == executable_hash,
            f"{profile}: resource identity mismatch")
    count = report.get("sessions_per_mode")
    require(type(count) is int and count >= 5 and report.get("requested_seconds", 0) >= 30,
            f"{profile}: five independent 30-second resource sessions required")
    sessions = report.get("sessions")
    require(isinstance(sessions, list) and len(sessions) == count * len(COMPARISON_MODES), f"{profile}: resource modes incomplete")
    expected_hashes = {"candidate": executable_hash, "beta6": manual["public_beta6_sha256"].upper(),
                       "inshellisense": manual["inshellisense_sha256"].upper()}
    seen = set()
    raw_paths = set()
    roots = set()
    for session in sessions:
        identity = (session.get("mode"), session.get("repeat"))
        require(identity not in seen and identity[0] in COMPARISON_MODES and type(identity[1]) is int
                and 0 <= identity[1] < count and session.get("status") == "completed", f"{profile}: invalid or duplicate resource session")
        seen.add(identity)
        if identity[0] != "plain":
            require(session.get("program_sha256", "").upper() == expected_hashes[identity[0]], f"{profile}: resource comparator identity mismatch")
        raw_path = report_path(path.parent, session.get("raw_report"))
        require(raw_path not in raw_paths, f"{profile}: repeated resource raw report is not an independent session")
        raw_paths.add(raw_path)
        require(sha256_file(raw_path) == session.get("raw_sha256", "").upper(), f"{profile}: resource raw hash mismatch")
        raw = read_json(raw_path)
        identity = (raw.get("root_pid"), raw.get("root_started_utc"))
        require(identity not in roots, f"{profile}: repeated resource process identity")
        roots.add(identity)
        try:
            summary = _resources.summarize(raw)
        except (AssertionError, KeyError, TypeError) as error:
            raise ValueError(f"{profile}: invalid raw resource samples: {error}") from error
        require(summary == session.get("summary"), f"{profile}: resource summary disagrees with raw samples")
        if V1_GATES and session["mode"] == "candidate":
            cpu = summary["cpu_percent_one_core"]
            require(cpu < 0.5, f"{profile}: idle CPU {cpu:.5f}% must be under 0.5% of one core")


def check_manual_acceptance(evidence, executable_hash, commit):
    manual = evidence.get("manual_acceptance")
    require(isinstance(manual, dict), "manual acceptance record missing")
    require(manual.get("executable_sha256", "").upper() == executable_hash, "manual acceptance belongs to another EXE")
    require(manual.get("source_commit", "").lower() == commit.lower(), "manual acceptance belongs to another source commit")
    for field, expected in (("installation", INSTALL_TASKS), ("windows_terminal", TERMINAL_TASKS)):
        tasks = manual.get(field)
        if field == "windows_terminal" and "windows_terminal_waiver" in manual:
            waiver = manual["windows_terminal_waiver"]
            require(VERSION in TERMINAL_WAIVERS and isinstance(waiver, dict)
                    and waiver.get("version") == VERSION and waiver.get("status") == "waived_by_user"
                    and waiver.get("executed") is False and waiver.get("passed") is False
                    and waiver.get("authorization") == "本次也免除人工检查，按自动回归结果发布"
                    and tasks == {}, "manual terminal waiver must explicitly record non-execution, not a pass")
            require("performance_waiver" in evidence and "functional_ci" in evidence,
                    "manual terminal waiver requires the final automated qualification record")
            continue
        require(isinstance(tasks, dict) and set(tasks) == expected and all(value is True for value in tasks.values()), f"{field}: incomplete manual acceptance")
    if REQUIRE_FULL_MATRIX:
        require(manual.get("package_sha256", "").upper() == evidence.get("package_sha256", "").upper(),
                "manual acceptance belongs to another package")
        matrix = manual.get("windows_terminal_matrix")
        require(isinstance(matrix, dict) and set(matrix) == set(PROFILES), "manual terminal profile matrix incomplete")
        for profile, (_, shell_major, editor) in PROFILES.items():
            record = matrix[profile]
            require(isinstance(record, dict) and record.get("executable_sha256", "").upper() == executable_hash,
                    f"{profile}: manual terminal EXE mismatch")
            require(isinstance(record.get("terminal_version"), str) and record["terminal_version"].strip()
                    and str(record.get("shell_version", "")).startswith(shell_major)
                    and record.get("psreadline_version") == editor, f"{profile}: manual terminal identity incomplete")
            for mode in ("direct", "nested"):
                tasks = record.get(mode)
                require(isinstance(tasks, dict) and set(tasks) == CURRENT_TERMINAL_TASKS
                        and all(value is True for value in tasks.values()), f"{profile}/{mode}: incomplete manual resize/functional acceptance")
        record = manual.get("vscode_ps7_direct", {})
        require(isinstance(record, dict) and record.get("executable_sha256", "").upper() == executable_hash
                and str(record.get("shell_version", "")).startswith("7.") and record.get("psreadline_version") == "2.4.5"
                and isinstance(record.get("terminal_version"), str) and record["terminal_version"].strip(),
                "VS Code PS7 direct identity incomplete")
        tasks = record.get("tasks")
        require(isinstance(tasks, dict) and set(tasks) == VSCODE_TASKS and all(value is True for value in tasks.values()),
                "VS Code PS7 direct acceptance incomplete")
    trials = manual.get("user_trials")
    waiver = manual.get("user_trial_waiver")
    if waiver is not None:
        require(VERSION in USER_TRIAL_WAIVERS, "No user trial waiver is authorized for this release")
        require(isinstance(waiver, dict) and waiver.get("status") == "waived_by_user"
                and waiver.get("version") == VERSION and waiver.get("executed") is False
                and waiver.get("passed", False) is False
                and isinstance(waiver.get("reason"), str) and waiver["reason"].strip(),
                "user trial waiver must explicitly record user authorization and non-execution")
        require(trials == [], "waived user trials cannot be reported as executed or passed")
        if V1_GATES:
            owner = manual.get("owner_acceptance", {})
            require(isinstance(owner, dict) and owner.get("executable_sha256", "").upper() == executable_hash
                    and isinstance(owner.get("tasks"), dict) and set(owner["tasks"]) == USER_TASKS
                    and all(value is True for value in owner["tasks"].values()),
                    "owner acceptance required when external trials are waived")
    else:
        require(isinstance(trials, list) and 8 <= len(trials) <= 12, "need 8–12 target user trials or explicit user waiver")
    identifiers = [trial.get("id") for trial in trials]
    require(all(isinstance(identifier, str) and identifier for identifier in identifiers) and len(set(identifiers)) == len(identifiers), "user trial identifiers missing or duplicated")
    for trial in trials:
        require(trial.get("executable_sha256", "").upper() == executable_hash, f"user trial {trial['id']}: wrong EXE")
        tasks = trial.get("tasks")
        require(isinstance(tasks, dict) and set(tasks) == USER_TASKS and all(value is True for value in tasks.values()), f"user trial {trial['id']}: incomplete tasks")
    for field in ("public_beta6_sha256", "inshellisense_sha256"):
        require(HEX64.fullmatch(manual.get(field, "")) is not None, f"{field}: baseline file not frozen")


def check_public_beta6(package_path, expected_hash):
    package_path = package_path.resolve(strict=True)
    require(package_path.name == "blueberry-v0.5.0-beta.6-windows-x64.zip", "wrong public beta.6 asset name")
    with zipfile.ZipFile(package_path) as archive:
        require(archive.namelist().count("blueberry.exe") == 1, "public beta.6 package has no unique EXE")
        require(sha256_zip_member(archive, "blueberry.exe") == expected_hash.upper(), "public beta.6 EXE hash mismatch")


def check_comparison(path, executable_hash, commit, profile, manual):
    report = read_json(path)
    shell_name, shell_major, psreadline = PROFILES[profile]
    label = f"{profile} comparison"
    require(report.get("schema") in (2, 3) and report.get("profile") == profile, f"{label}: wrong schema/profile")
    if report.get("schema") == 3:
        require(report.get("formal") is True and report.get("passed") is True, f"{label}: comparison batch is exploratory or incomplete")
    require(report.get("source_commit", "").lower() == commit.lower(), f"{label}: different source commit")
    require(PureWindowsPath(report.get("shell", "")).name.lower() == shell_name, f"{label}: wrong shell")
    require(str(report.get("shell_version", "")).startswith(shell_major), f"{label}: wrong shell version")
    require(report.get("psreadline_version") == psreadline, f"{label}: wrong PSReadLine version")
    require(report.get("profile_mode") == "with_profile" and report.get("terminal_rows") == 30 and report.get("terminal_columns") == 120, f"{label}: different profile or terminal")
    require(report.get("trace") == "disabled", f"{label}: diagnostic trace enabled")
    require(report.get("os_cache_cleared") is False, f"{label}: OS cache state differs")
    require(isinstance(report.get("machine_id"), str) and report["machine_id"].strip(), f"{label}: machine ID missing")
    require(isinstance(report.get("power_policy"), str) and report["power_policy"].strip(), f"{label}: power policy missing")
    startup_count = report.get("startup_pairs")
    hot_count = report.get("hot_samples_per_mode")
    require(type(startup_count) is int and startup_count >= 30, f"{label}: fewer than 30 startup pairs")
    require(type(hot_count) is int and hot_count >= 300, f"{label}: fewer than 300 hot samples")
    modes = report.get("modes")
    require(isinstance(modes, dict) and set(modes) == set(COMPARISON_MODES), f"{label}: comparator modes incomplete")
    expected_hashes = {
        "plain": None,
        "beta6": manual["public_beta6_sha256"].upper(),
        "candidate": executable_hash,
        "inshellisense": manual["inshellisense_sha256"].upper(),
    }
    for mode in COMPARISON_MODES:
        measured = modes[mode]
        require(isinstance(measured, dict), f"{label}/{mode}: mode missing")
        actual_hash = measured.get("sha256")
        require(
            actual_hash is None if expected_hashes[mode] is None
            else isinstance(actual_hash, str) and actual_hash.upper() == expected_hashes[mode],
            f"{label}/{mode}: binary hash mismatch",
        )
        transport = measured.get("transport")
        require(transport == {"beta6":"osc", "candidate":"pipe"}.get(mode, "not_applicable"), f"{label}/{mode}: incorrect transport label")
        require(measured.get("host_mode") == {"beta6":"nested", "candidate":"direct"}.get(mode,"not_applicable"), f"{label}/{mode}: incorrect host label")
        entry = measured.get("entry")
        dependencies = measured.get("dependencies")
        require(isinstance(entry, dict) and isinstance(entry.get("path"), str) and entry["path"].strip()
                and HEX64.fullmatch(entry.get("sha256", "")), f"{label}/{mode}: entry file not frozen")
        require(isinstance(dependencies, list) and dependencies and all(isinstance(item, dict)
                and isinstance(item.get("path"), str) and item["path"].strip() and HEX64.fullmatch(item.get("sha256", "")) for item in dependencies), f"{label}/{mode}: dependencies not frozen")
        if mode != "plain":
            require(entry["sha256"].upper() == expected_hashes[mode], f"{label}/{mode}: entry hash mismatch")
        require(measured.get("transport_degraded") is False if mode in ("beta6", "candidate") else measured.get("transport_degraded") is None, f"{label}/{mode}: transport degraded or falsely asserted")
        samples(measured.get("startup"), startup_count, f"{label}/{mode} startup")
        hot = measured.get("hot")
        require(isinstance(hot, dict) and set(hot) == SCENARIOS, f"{label}/{mode}: scenarios incomplete")
        for scenario in SCENARIOS:
            group = hot[scenario]
            require(isinstance(group, dict) and set(group) == {"cache_hit", "cache_miss"}, f"{label}/{mode}/{scenario}: cache modes incomplete")
            for cache_mode in ("cache_hit", "cache_miss"):
                measurement = group[cache_mode]
                samples(measurement.get("input_echo"), hot_count, f"{label}/{mode}/{scenario}/{cache_mode} echo")
                if mode == "plain":
                    require(measurement.get("menu") is None and measurement.get("cache_capability") == "not_applicable", f"{label}/plain: menu/cache must be not applicable")
                elif measurement.get("menu_status") == "not_observed_in_capability_probe":
                    # A comparator that never supplied the fixture candidate
                    # has no menu latency. Keep its timeout evidence and 300
                    # echo samples; this is never a product performance pass.
                    require(report.get("schema") == 3 and mode == "inshellisense", f"{label}/{mode}: product menu samples cannot be waived")
                    require(measurement.get("menu") is None and measurement.get("cache_capability") == "not_applicable", f"{label}/{mode}: unavailable menu must not have latency/cache statistics")
                    probes = measurement.get("capability_probes")
                    require(isinstance(probes, list) and len(probes) >= 3, f"{label}/{mode}: three retained capability probes required")
                    seen = set()
                    seen_queries = set()
                    fixture_prefixes = {
                        "root": ("ssbeta-root-", "ssbeta-root-"),
                        "git": ("git switch ssbeta-git-", "ssbeta-git-"),
                        "cargo": ("cargo build --features ssbeta-cargo-", "ssbeta-cargo-"),
                        "js": ("npm run ssbeta-js-", "ssbeta-js-"),
                        "path": ("cd ssbeta-path-", "ssbeta-path-"),
                        "fuzzy": ("ssbf", "ssbeta-fuzzy-"),
                    }
                    for probe in probes:
                        raw_path = report_path(path.parent, probe.get("report"))
                        require(str(raw_path) not in seen, f"{label}/{mode}: duplicate capability probe")
                        seen.add(str(raw_path))
                        require(sha256_file(raw_path) == probe.get("sha256", "").upper(), f"{label}/{mode}: capability evidence hash mismatch")
                        raw = read_json(raw_path)
                        require(raw.get("program_sha256", "").upper() == expected_hashes[mode], f"{label}/{mode}: capability executable mismatch")
                        actual = raw.get("actual_shell", {})
                        require(str(actual.get("shell", "")).startswith(shell_major) and actual.get("psreadline") == psreadline, f"{label}/{mode}: capability editor mismatch")
                        queries = raw.get("queries")
                        require(raw.get("passed") is False and isinstance(queries, list) and len(queries) == 1, f"{label}/{mode}: capability timeout missing")
                        query = queries[0]
                        expected_queries = {(fixture_prefixes[scenario][0] + str(index), fixture_prefixes[scenario][1] + str(index)) for index in range(10)}
                        identity = (query.get("line"), query.get("expected"))
                        require(identity in expected_queries and identity not in seen_queries, f"{label}/{mode}: capability fixture mismatch or duplicate query")
                        seen_queries.add(identity)
                        require(query.get("failed") is True and query.get("menu") is None and query.get("elapsed_ms", 0) >= 20000
                                and isinstance(query.get("input_echo"), (int, float)) and query["input_echo"] >= 0
                                and math.isfinite(query["input_echo"]) and math.isfinite(query["elapsed_ms"])
                                and query.get("line") == probe.get("line") and query.get("expected") == probe.get("expected")
                                and isinstance(query.get("observations"), list) and query["observations"], f"{label}/{mode}: incomplete capability timeout evidence")
                else:
                    samples(measurement.get("menu"), hot_count, f"{label}/{mode}/{scenario}/{cache_mode} menu")
                    require(measurement.get("cache_capability") in ("supported", "not_applicable"), f"{label}/{mode}: cache capability missing")
    orders = report.get("startup_orders")
    require(isinstance(orders, list) and len(orders) == startup_count, f"{label}: startup ordering missing")
    require(all(isinstance(order, list) and set(order) == set(COMPARISON_MODES) and len(order) == 4 for order in orders), f"{label}: startup order is not four-way alternating")
    require(all(orders[index] == list(COMPARISON_MODES[index % 4:] + COMPARISON_MODES[:index % 4]) for index in range(startup_count)), f"{label}: startup order is not rotated")
    hot_orders = report.get("hot_session_orders")
    require(isinstance(hot_orders, dict) and set(hot_orders) == SCENARIOS, f"{label}: hot ordering missing")
    session_count = math.ceil(hot_count / 10)
    for scenario in SCENARIOS:
        require(set(hot_orders[scenario]) == {"cache_hit", "cache_miss"}, f"{label}/{scenario}: hot ordering incomplete")
        for cache_mode in ("cache_hit", "cache_miss"):
            orders = hot_orders[scenario][cache_mode]
            require(isinstance(orders, list) and len(orders) == session_count, f"{label}/{scenario}/{cache_mode}: hot ordering missing")
            require(all(order == list(COMPARISON_MODES[index % 4:] + COMPARISON_MODES[:index % 4]) for index, order in enumerate(orders)), f"{label}/{scenario}/{cache_mode}: hot order is not rotated")


def check_performance_waiver(evidence, root, commit, ci_branch="main"):
    waiver = evidence["performance_waiver"]
    require(VERSION in PERFORMANCE_WAIVERS, "No performance waiver authorized for this release")
    require(isinstance(waiver, dict) and waiver.get("version") == VERSION
            and waiver.get("status") == "deferred_by_user" and waiver.get("passed") is False
            and waiver.get("authorization") == PERFORMANCE_AUTHORIZATION.get(VERSION, "如果没有bug先直接发版吧，性能以后再优化")
            and isinstance(waiver.get("limitations"), str) and waiver["limitations"].strip(),
            "performance deferral must retain explicit authorization and cannot claim a pass")
    if VERSION == "0.5.3":
        require(waiver.get("measurement_complete") is True, "0.5.3 fallback requires complete valid formal measurements")
        rounds = waiver.get("optimization_rounds")
        require(isinstance(rounds, list) and len(rounds) == 3
                and [item.get("round") for item in rounds] == [1, 2, 3], "0.5.3 fallback requires all three optimization rounds")
        for item in rounds:
            require(item.get("status") == "completed", "optimization round is incomplete")
            path = report_path(root, item.get("report"))
            require(sha256_file(path) == item.get("sha256", "").upper(), "optimization round evidence hash mismatch")
            record = read_json(path)
            require(record.get("round") == item["round"] and record.get("measurement_complete") is True
                    and record.get("diagnostic_only") is True, "optimization round diagnosis/A-B evidence incomplete")
            comparisons = record.get("independent_ab_reports")
            require(isinstance(comparisons, list) and len(comparisons) >= 2, "two independent A/B reports required for each round")
            seen = set()
            for comparison in comparisons:
                ab_path = report_path(root, comparison.get("report"))
                require(ab_path not in seen, "duplicate A/B evidence")
                seen.add(ab_path)
                require(sha256_file(ab_path) == comparison.get("sha256", "").upper(), "A/B report identity mismatch")
                ab = read_json(ab_path)
                require(ab.get("measurement_complete") is True and ab.get("same_conditions") is True,
                        "A/B measurement invalid or conditions differ")
    else:
        for field in ("startup_reports", "hot_reports", "comparison_reports", "nested_compatibility_reports"):
            require(evidence.get(field) == {}, "deferred formal performance reports must be empty; retain exploratory data separately")
    check_functional_ci(evidence, root, commit, ci_branch)


def check_functional_ci(evidence, root, commit, ci_branch="main"):
    record = evidence.get("functional_ci", {})
    path = report_path(root, record.get("report"))
    require(sha256_file(path) == record.get("sha256", "").upper(), "functional CI evidence hash mismatch")
    data = read_json(path)
    run = data.get("run", {})
    candidate = evidence.get("delivery_kind") == "unpublished_candidate" and ci_branch.startswith("codex/")
    allowed_events = {"push", "workflow_dispatch"} if candidate else {"push"}
    require(run.get("id") == evidence["ci"]["run_id"] and run.get("head_sha") == commit
            and run.get("event") in allowed_events
            and run.get("event") == evidence["ci"].get("event") and run.get("head_branch") == ci_branch
            and run.get("name") == "Blueberry CI" and run.get("conclusion") == "success",
            f"functional evidence must be from the successful final {ci_branch} CI run")
    jobs = data.get("jobs", [])
    required = {"format", "Core / ubuntu-24.04", "Core / macos-15", "Core / windows-2022",
                "Native ConPTY mouse / windows-2025", "Windows PowerShell 5.1 / PSReadLine 2.0.0",
                "Windows PowerShell 5.1 / PSReadLine 2.4.5", "PowerShell 7 / PSReadLine 2.4.5 / osc",
                "PowerShell 7 / PSReadLine 2.4.5 / pipe", "package"}
    conditional = {"evidence-upload", "stability", "startup-cache"}
    require(isinstance(jobs, list) and required <= {job.get("name") for job in jobs}
            and all(job.get("conclusion") == ("skipped" if job.get("name") in conditional else "success") for job in jobs),
            "functional and package CI matrix incomplete or failed")


def check_terminal_dependency(evidence, root, package_path):
    """Bind the separately shipped original Terminal artifact to this acceptance."""
    dependency = evidence.get("terminal_dependency")
    require(isinstance(dependency, dict) and dependency.get("interface_version") == 4,
            "native overlay release requires a fixed Terminal dependency")
    require(package_path is not None, "original Terminal package is required")
    package_path = Path(package_path).resolve(strict=True)
    package_hash = sha256_file(package_path)
    require(package_hash == dependency.get("package_sha256", "").upper(), "Terminal package SHA-256 mismatch")
    source = dependency.get("source_commit", "")
    require(HEX40.fullmatch(source) is not None, "Terminal patch source commit is not pinned")
    require(dependency.get("upstream_commit") == "7ff11ee107c984e236960ec948b450ccbc10187b",
            "Terminal upstream source differs from the verified native implementation")
    executable_hash = dependency.get("executable_sha256", "").upper()
    require(HEX64.fullmatch(executable_hash) is not None, "Terminal EXE is not frozen")
    for field in ("ci_report", "runtime_report"):
        record = dependency.get(field, {})
        path = report_path(root, record.get("report"))
        require(sha256_file(path) == record.get("sha256", "").upper(), f"Terminal {field} SHA-256 mismatch")
    provenance = read_json(report_path(root, dependency["ci_report"]["report"]))
    run, artifact = provenance.get("run", {}), provenance.get("artifact", {})
    require(run.get("id") == dependency.get("run_id") and type(run.get("id")) is int
            and run["id"] > 0 and run.get("head_sha") == source and run.get("conclusion") == "success"
            and run.get("path") == ".github/workflows/wt-overlay-prototype.yml",
            "Terminal dependency did not come from its successful pinned CI run")
    require(artifact.get("id") == dependency.get("artifact_id") and type(artifact.get("id")) is int
            and artifact["id"] > 0 and artifact.get("workflow_run", {}).get("id") == run["id"]
            and artifact["workflow_run"].get("head_sha") == source,
            "Terminal artifact does not belong to the pinned source/run")
    require(artifact.get("digest", "").lower() == "sha256:" + package_hash.lower(),
            "Terminal artifact digest differs from the original package")
    jobs = provenance.get("jobs", [])
    require(any(job.get("name") == "native-buffer-proof" and job.get("conclusion") == "success"
                and job.get("run_id") == run["id"] for job in jobs), "Terminal native buffer proof is missing")
    model = dependency.get("native_model", {})
    model_package = evidence_file_path(root, model.get("package"))
    model_hash = sha256_file(model_package)
    require(model_hash == model.get("package_sha256", "").upper(), "native observer package SHA-256 mismatch")
    model_artifact = provenance.get("native_model_artifact", {})
    require(model_artifact.get("id") == model.get("artifact_id") and type(model.get("artifact_id")) is int
            and model["artifact_id"] > 0 and model_artifact.get("workflow_run", {}).get("id") == run["id"]
            and model_artifact["workflow_run"].get("head_sha") == source
            and model_artifact.get("digest", "").lower() == "sha256:" + model_hash.lower(),
            "native observer artifact differs from the companion CI source/run")
    with zipfile.ZipFile(model_package) as archive:
        require(archive.namelist().count(model.get("dll_member")) == 1
                and HEX64.fullmatch(model.get("dll_sha256", "")) is not None
                and sha256_zip_member(archive, model["dll_member"]) == model["dll_sha256"].upper(),
                "native observer DLL differs from its original CI artifact")
    with zipfile.ZipFile(package_path) as archive:
        names = archive.namelist()
        require(len(names) == len(set(names)) and len(names) == len({name.casefold() for name in names}),
                "ambiguous Terminal package members")
        member = dependency.get("executable_member")
        require(isinstance(member, str) and PurePosixPath(member).name == "WindowsTerminal.exe"
                and member in names, "Terminal executable member is missing")
        require(sha256_zip_member(archive, member) == executable_hash, "packaged Terminal EXE SHA-256 mismatch")
        prefix = str(PurePosixPath(member).parent) + "/"
        require(prefix + ".portable" in names and prefix + "Microsoft.Terminal.Settings.Model.dll" in names,
                "Terminal package is not the complete portable layout")
        licenses = dependency.get("licenses", {})
        require(set(licenses) == {prefix + name for name in (
            "BLUEBERRY-PATCH-LICENSE.txt", "TERMINAL-LICENSE.txt", "TERMINAL-THIRD-PARTY-NOTICES.md")},
            "Terminal source and third-party license records are incomplete")
        for name, expected in licenses.items():
            require(sha256_zip_member(archive, name) == expected.upper(), "Terminal license SHA-256 mismatch")
    runtime = read_json(report_path(root, dependency["runtime_report"]["report"]))
    proofs = [row for row in runtime.get("results", []) if row.get("kind") == "native_menu"]
    require(len(proofs) == 1, "Terminal native runtime proof missing or duplicated")
    row, proof = proofs[0], proofs[0].get("result", {})
    require(row.get("terminal_sha256", "").upper() == executable_hash and row.get("exit_code") == 0
            and proof.get("supported") is True and proof.get("interface_version") == 4
            and proof.get("reader_stopped") is True and proof.get("output_mode_restored") is True,
            "Terminal runtime proof belongs to another EXE or lacks fenced cleanup")
    # Native buffer/runtime tests do not claim GUI pixels or final manual success.
    for profile in PROFILES:
        manual = evidence.get("manual_acceptance", {}).get("windows_terminal_matrix", {}).get(profile, {})
        require(manual.get("terminal_package_sha256", "").upper() == package_hash
                and manual.get("terminal_executable_sha256", "").upper() == executable_hash,
                f"{profile}: manual history acceptance belongs to another Terminal package")
    paths = list(evidence.get("startup_reports", {}).values())
    for field in ("hot_reports", "nested_compatibility_reports"):
        for variants in evidence.get(field, {}).values():
            paths.extend(variants.values())
    for relative in paths:
        report = read_json(report_path(root, relative))
        groups = [report] if "scenarios" not in report else [
            scenario[cache] for scenario in report["scenarios"] for cache in ("cache_miss", "cache_hit")]
        for group in groups:
            observers = group.get("native_observers", [])
            require(observers and all(observer.get("dll_sha256", "").upper() == model["dll_sha256"].upper()
                    and observer.get("abi_version") == 1 and observer.get("companion_interface_version") == 4
                    and observer.get("backend") == "production_terminalcore_buffer"
                    and observer.get("snapshot_binding") == "per_received_chunk"
                    and observer.get("screen_pixels") == "not_measured" for observer in observers),
                    f"{relative}: native observer identity or observation boundary differs from the companion")
            if "scenarios" in report:
                preparation = group.get("hot_preparation_status", [])
                require(isinstance(preparation, list) and len(preparation) == len(observers)
                        and all(item.get("source") in ("adapter_json", "nested_adapter_readiness") for item in preparation),
                        f"{relative}: current candidate cannot qualify using unpublished legacy status")
                editors = group.get("editors", [])
                require(len(editors) == len(observers) and all(editor.get("terminal_restore") == "native_overlay_v4" for editor in editors),
                        f"{relative}: current candidate did not use the companion restore interface")
                for item in preparation:
                    if item["source"] == "adapter_json":
                        raw = item.get("json")
                        require(isinstance(raw, str) and hashlib.sha256(raw.encode("utf-8")).hexdigest().upper() == item.get("sha256", "").upper(),
                                f"{relative}: hot setup status bytes are not bound")
                        status = json.loads(raw)
                        require(all(status.get(field, {}).get("complete") is True
                                    and status[field].get("error") is None for field in ("session_commands", "system_commands")),
                                f"{relative}: hot setup discovery was incomplete")


def check_embedded_terminal(package_path, terminal_package, dependency, package_dependency=None):
    """The installed runtime must be the original, separately released artifact."""
    require(terminal_package is not None and isinstance(dependency, dict), "embedded Terminal dependency missing")
    prefix = str(PurePosixPath(dependency["executable_member"]).parent) + "/"
    with zipfile.ZipFile(package_path) as installed, zipfile.ZipFile(terminal_package) as original:
        embedded = json.loads(installed.read("terminal-dependency.json"))["terminal_dependency"]
        if package_dependency is not None:
            require(package_dependency == embedded, "package manifest companion identity differs")
        for field in ("interface_version", "source_commit", "upstream_commit", "run_id", "artifact_id",
                      "package_sha256", "executable_member", "executable_sha256", "asset_name", "licenses"):
            require(embedded.get(field) == dependency.get(field), f"embedded Terminal identity mismatch: {field}")
        expected = set()
        for item in original.infolist():
            if not item.filename.startswith(prefix) or item.is_dir():
                continue
            relative = item.filename[len(prefix):]
            if relative in ("stamp", ".portable") or relative.lower().endswith(".pdb"):
                continue
            path = "terminal/" + relative
            expected.add(path)
            require(sha256_zip_member(installed, path) == sha256_zip_member(original, item.filename),
                    f"embedded Terminal runtime differs from original: {relative}")
        actual = {item.filename for item in installed.infolist() if item.filename.startswith("terminal/") and not item.is_dir()}
        require(actual == expected | {"terminal/.portable"}, "embedded Terminal runtime members differ")
        require(installed.read("terminal/.portable") and installed.read("blueberry-terminal.cmd"), "portable launch entry missing")


def verify(evidence_path, package_path, commit, public_beta6_package, ci_run_id=None, terminal_package=None, *, candidate_branch=None):
    evidence_path = evidence_path.resolve(strict=True)
    package_path = package_path.resolve(strict=True)
    evidence = read_json(evidence_path)
    ci_branch = candidate_branch if candidate_branch is not None else "main"
    if candidate_branch is not None:
        require(isinstance(candidate_branch, str) and candidate_branch.startswith("codex/")
                and len(candidate_branch) > len("codex/") and not any(c.isspace() for c in candidate_branch),
                "candidate validation requires an explicit codex branch")
        require(evidence.get("delivery_kind") == "unpublished_candidate",
                "candidate evidence must identify an unpublished candidate")
    else:
        require(evidence.get("delivery_kind") != "unpublished_candidate",
                "unpublished candidate evidence cannot authorize a public release")
    for artifact in evidence.get("raw_artifacts", []):
        require(type(artifact.get("run_id")) is int and artifact["run_id"] > 0
                and type(artifact.get("artifact_id")) is int and artifact["artifact_id"] > 0
                and HEX64.fullmatch(artifact.get("sha256", "")) is not None,
                "raw artifact identity missing")
        files = artifact.get("files")
        require(isinstance(files, dict) and files, "raw artifact file manifest missing")
        for relative, expected in files.items():
            require(HEX64.fullmatch(expected) is not None
                    and sha256_file(evidence_file_path(evidence_path.parent, relative)) == expected.upper(),
                    "raw artifact member hash mismatch")
    require(evidence.get("schema") == 2 and evidence.get("version") == VERSION, "wrong evidence version/schema")
    require(HEX40.fullmatch(commit) is not None, "--commit must be a 40-character Git SHA")
    require(evidence.get("source_commit", "").lower() == commit.lower(), "evidence source commit mismatch")
    executable_hash = evidence.get("executable_sha256", "").upper()
    package_hash = evidence.get("package_sha256", "").upper()
    require(HEX64.fullmatch(executable_hash) and HEX64.fullmatch(package_hash), "missing SHA-256")
    require(sha256_file(package_path) == package_hash, "package SHA-256 mismatch")
    ci = evidence.get("ci", {})
    if ci_run_id is not None:
        require(ci.get("run_id") == ci_run_id, "evidence refers to a different CI run than the downloaded artifact")
    allowed_events = {"push", "workflow_dispatch"} if candidate_branch is not None else {"push"}
    require(ci.get("source_commit", "").lower() == commit.lower() and ci.get("status") == "success"
            and ci.get("branch") == ci_branch and ci.get("event") in allowed_events and type(ci.get("run_id")) is int and ci["run_id"] > 0
            and ci.get("package_sha256", "").upper() == package_hash, f"successful frozen {ci_branch} CI package record missing")
    if candidate_branch is not None:
        check_functional_ci(evidence, evidence_path.parent, commit, ci_branch)
    with zipfile.ZipFile(package_path) as archive:
        names = [entry.filename for entry in archive.infolist() if not entry.is_dir()]
        require(len(names) == len(set(names)), "package contains duplicate file paths")
        require(names.count("blueberry.exe") == 1, "package must have exactly one blueberry.exe")
        require(names.count("release.json") == 1, "package must have exactly one release.json")
        manifest_bytes = archive.read("release.json")
        external_manifest = package_path.with_name(package_path.name.replace("-windows-x64.zip", "-release.json"))
        require(external_manifest != package_path and external_manifest.is_file(), "external package manifest missing")
        require(external_manifest.read_bytes() == manifest_bytes, "external and packaged manifests differ")
        manifest = json.loads(manifest_bytes)
        require(manifest.get("version") == VERSION and manifest.get("platform") == "windows-x64", "package manifest version/platform mismatch")
        build = manifest.get("build", {})
        require(build.get("commit") == commit and build.get("dirty") is False
                and build.get("profile") == "release", "package build is not the frozen release source")
        require(build.get("allocation_diagnostics") is not True, "allocation diagnostic executable cannot be released")
        require(evidence.get("build_identity") == build, "package build/private dependency identity differs from measured EXE")
        editors = build.get("private_editors", {})
        pinned_editors = read_json(Path(__file__).resolve().parents[1] / "vendor/psreadline/upstream.json")
        require(all(editors.get(key) == value for key, value in pinned_editors.items()), "private editor upstream/patch identity mismatch")
        editor_files = editors.get("files", [])
        require(isinstance(editor_files, list) and editor_files
                and all(isinstance(item, dict) and item.get("version") in pinned_editors["versions"]
                        and HEX64.fullmatch(item.get("sha256", "")) for item in editor_files), "private editor file hashes missing")
        identities = [(item["version"], item.get("path")) for item in editor_files]
        require(len(identities) == len(set(identities))
                and {("2.0.0", "Microsoft.PowerShell.PSReadLine2.dll"), ("2.4.5", "Microsoft.PowerShell.PSReadLine.dll")} <= set(identities),
                "private editor DLL matrix incomplete or duplicated")
        require(manifest.get("build", {}).get("default_host_mode") == "direct", "final package does not default to direct")
        conpty = manifest.get("build", {}).get("conpty", {})
        pinned_conpty = read_json(Path(__file__).resolve().parents[1] / "vendor/conpty/upstream.json")
        require(conpty == pinned_conpty, "package ConPTY identity does not match the frozen dependency")
        require(sha256_zip_member(archive, "blueberry.exe") == executable_hash, "packaged EXE SHA-256 mismatch")
        files = manifest.get("files", [])
        require(isinstance(files, list), "package manifest has no file list")
        paths = [item.get("path") for item in files]
        require(len(paths) == len(set(paths)) and set(paths) == set(names) - {"release.json"}, "package manifest file list mismatch")
        for item in files:
            path = item["path"]
            require(
                isinstance(path, str) and path and "\\" not in path
                and not PurePosixPath(path).is_absolute()
                and ".." not in PurePosixPath(path).parts,
                "unsafe package path",
            )
            require(item.get("sha256", "").upper() == sha256_zip_member(archive, path), f"package file hash mismatch: {path}")
            if "bytes" in item:
                require(item["bytes"] == archive.getinfo(path).file_size, f"package file size mismatch: {path}")
        check_direct_editors(archive, editors)
        records = [item for item in files if item.get("path") == "blueberry.exe"]
        require(len(records) == 1 and records[0].get("sha256", "").upper() == executable_hash, "manifest EXE SHA-256 mismatch")
    package_kind = manifest.get("package_kind", "legacy")
    require(package_kind in ("core", "bundled", "legacy"), "unknown package kind")
    if package_kind == "core":
        require("terminal_dependency" not in manifest, "core package embeds Terminal identity")
        require(not any(item["path"].lower().startswith("terminal/") for item in files), "core package embeds Terminal runtime")
    if package_kind == "bundled" or (package_kind == "legacy" and build.get("companion_overlay_interface") == 4):
        check_terminal_dependency(evidence, evidence_path.parent, terminal_package)
        require(isinstance(manifest.get("terminal_dependency"), dict), "package companion identity missing")
        check_embedded_terminal(package_path, terminal_package, evidence["terminal_dependency"], manifest["terminal_dependency"])
    if "performance_waiver" in evidence:
        check_performance_waiver(evidence, evidence_path.parent, commit, ci_branch)
        if VERSION != "0.5.3":
            check_manual_acceptance(evidence, executable_hash, commit)
            check_public_beta6(public_beta6_package, evidence["manual_acceptance"]["public_beta6_sha256"])
            return executable_hash
    enforce_gate = "performance_waiver" not in evidence
    missed = False
    startup = evidence.get("startup_reports")
    hot = evidence.get("hot_reports")
    comparisons = evidence.get("comparison_reports")
    nested = evidence.get("nested_compatibility_reports")
    environments = evidence.get("environments")
    resources = evidence.get("resource_reports")
    if REQUIRE_FULL_MATRIX:
        require(isinstance(resources, dict) and set(resources) == set(PROFILES), "resource profile matrix incomplete")
    require(isinstance(startup, dict) and set(startup) == set(PROFILES), "startup profile matrix incomplete")
    require(isinstance(hot, dict) and set(hot) == set(PROFILES), "hot profile matrix incomplete")
    require(isinstance(comparisons, dict) and set(comparisons) == set(PROFILES), "comparison profile matrix incomplete")
    require(isinstance(nested, dict) and set(nested) == set(PROFILES), "nested compatibility profile matrix incomplete")
    require(isinstance(environments, dict) and set(environments) == set(PROFILES), "environment profile matrix incomplete")
    root = evidence_path.parent
    for profile in PROFILES:
        environment = environments[profile]
        require(isinstance(environment, dict) and HEX64.fullmatch(environment.get("profile_sha256", ""))
                and environment.get("terminal_rows") == 30 and environment.get("terminal_columns") == 120
                and all(isinstance(environment.get(field), str) and environment[field].strip() for field in ("machine_id", "power_policy")), f"{profile}: frozen environment missing")
        check_frozen_report(read_json(report_path(root, startup[profile])), commit, environment, profile)
        missed |= check_startup(report_path(root, startup[profile]), executable_hash, profile, enforce_gate)
        check_conpty(read_json(report_path(root, startup[profile])), conpty, profile)
        require(isinstance(hot[profile], dict) and set(hot[profile]) == set(VARIANTS), f"{profile}: hot variants incomplete")
        for variant in VARIANTS:
            check_frozen_report(read_json(report_path(root, hot[profile][variant])), commit, environment, f"{profile}/{variant}")
            missed |= check_hot(report_path(root, hot[profile][variant]), executable_hash, profile, variant, enforce_gate)
            check_conpty(read_json(report_path(root, hot[profile][variant])), conpty, f"{profile}/{variant}")
        require(isinstance(nested[profile], dict) and set(nested[profile]) == set(NESTED_VARIANTS), f"{profile}: nested compatibility variants incomplete")
        for variant in NESTED_VARIANTS:
            path = report_path(root, nested[profile][variant])
            check_frozen_report(read_json(path), commit, environment, f"{profile}/{variant}")
            check_nested(path, executable_hash, profile, variant)
            check_conpty(read_json(path), conpty, f"{profile}/{variant}")
        check_frozen_report(read_json(report_path(root, comparisons[profile])), commit, environment, f"{profile} comparison")
        check_conpty(read_json(report_path(root, comparisons[profile])), conpty, f"{profile} comparison", product=False)
        if REQUIRE_FULL_MATRIX:
            check_resources(report_path(root, resources[profile]), executable_hash, commit, profile, environment, evidence["manual_acceptance"])
    if REQUIRE_FULL_MATRIX and VERSION != "0.5.3":
        for profile in PROFILES:
            check_entry_batches(evidence, root, profile, commit, executable_hash, conpty)
    check_manual_acceptance(evidence, executable_hash, commit)
    check_public_beta6(public_beta6_package, evidence["manual_acceptance"]["public_beta6_sha256"])
    for profile in PROFILES:
        check_comparison(report_path(root, comparisons[profile]), executable_hash, commit, profile, evidence["manual_acceptance"])
    if not enforce_gate:
        require(missed, "0.5.3 performance fallback requires a measured missed direct target")
    return executable_hash


def bundle(evidence_path, output_path):
    evidence_path = evidence_path.resolve(strict=True)
    evidence = read_json(evidence_path)
    reports = set(evidence["startup_reports"].values())
    for cells in evidence.get("startup_entry_reports", {}).values():
        for batches in cells.values():
            reports.update(batches)
    for artifact in evidence.get("raw_artifacts", []):
        reports.update(artifact["files"])
    if "terminal_dependency" in evidence:
        reports.update(evidence["terminal_dependency"][field]["report"] for field in ("ci_report", "runtime_report"))
        reports.add(evidence["terminal_dependency"]["native_model"]["package"])
    if "performance_waiver" in evidence:
        reports.add(evidence["functional_ci"]["report"])
        for item in evidence["performance_waiver"].get("optimization_rounds", []):
            reports.add(item["report"])
            record = read_json(report_path(evidence_path.parent, item["report"]))
            reports.update(ab["report"] for ab in record["independent_ab_reports"])
    reports.update(evidence["comparison_reports"].values())
    for resource in evidence.get("resource_reports", {}).values():
        reports.add(resource)
        resource_path = report_path(evidence_path.parent, resource)
        for session in read_json(resource_path)["sessions"]:
            for field in ("raw_report", "report"):
                raw_path = report_path(resource_path.parent, session[field])
                reports.add(raw_path.relative_to(evidence_path.parent).as_posix())
    for comparison in evidence["comparison_reports"].values():
        comparison_path = report_path(evidence_path.parent, comparison)
        for mode in read_json(comparison_path)["modes"].values():
            for groups in mode["hot"].values():
                for measurement in groups.values():
                    for probe in measurement.get("capability_probes", []):
                        raw_path = report_path(comparison_path.parent, probe["report"])
                        reports.add(raw_path.relative_to(evidence_path.parent).as_posix())
    for variants in evidence["hot_reports"].values():
        reports.update(variants.values())
    for variants in evidence["nested_compatibility_reports"].values():
        reports.update(variants.values())
    output_path.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(output_path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        archive.write(evidence_path, evidence_path.name)
        for relative in sorted(reports):
            archive.write(evidence_file_path(evidence_path.parent, relative), relative)
    output_path.with_name(output_path.name + ".sha256").write_text(
        f"{sha256_file(output_path)}  {output_path.name}\n", encoding="utf-8"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("package", type=Path)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--ci-run-id", type=int, help="independently verified CI run supplying this package")
    parser.add_argument("--public-beta6-package", required=True, type=Path,
                        help="original ZIP downloaded from this repository's public v0.5.0-beta.6 release")
    parser.add_argument("--bundle-out", type=Path, help="write a ZIP of verified raw reports")
    parser.add_argument("--terminal-package", type=Path, help="original portable Terminal CI artifact, shipped separately")
    parser.add_argument("--candidate-branch", help="validate an unpublished candidate from this exact codex branch; does not qualify a public release")
    args = parser.parse_args()
    label = "unpublished candidate" if args.candidate_branch is not None else "release"
    try:
        executable_hash = verify(args.evidence, args.package, args.commit, args.public_beta6_package, args.ci_run_id, args.terminal_package, candidate_branch=args.candidate_branch)
        if args.bundle_out:
            bundle(args.evidence, args.bundle_out)
    except (OSError, ValueError, KeyError, TypeError, zipfile.BadZipFile) as error:
        parser.exit(1, f"{label} evidence rejected: {error}\n")
    print(f"{label} evidence accepted: {VERSION}, {args.commit}, EXE {executable_hash}")


if __name__ == "__main__":
    main()
