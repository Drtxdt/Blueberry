"""Pair the managed Profile and dedicated executable entry, each with a native Shell control."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile


def identity(report):
    # A shared isolated fixture is installed for both entries. Only the profile
    # arm enables autostart; the direct and native arms use its recursion guard.
    fields = ("machine_id", "power_policy", "profile_sha256", "parent_path_pathext_sha256", "shell", "shell_versions",
              "psreadline_versions", "terminal_rows", "terminal_columns", "actual_transports",
              "actual_host_modes", "executable_sha256", "probe_executable_sha256", "native_observers",
              "probe_conpty", "plain_editors", "editors", "local_cache_state", "trace", "build")
    frozen = {key: report[key] for key in fields}
    frozen["virtual_da1_reply"] = report.get("virtual_da1_reply")
    return frozen


def parent_spans(pair, frequency):
    """Split the probe's own work without changing either launch clock."""
    details = ("conpty_loaded", "pty_opened", "command_ready", "spawn_return")
    if not any(k in pair.get(side, {}) for side in ("plain", "candidate") for k in details):
        return {}  # Older reports predate the parent clocks.
    names = ("launch", *details, "prompt")
    spans = {}
    for side, prefix in (("plain", "plain_"), ("candidate", "")):
        points = pair.get(side, {})
        if any(type(points.get(k)) is not int or points[k] <= 0 for k in names):
            raise ValueError(f"incomplete {side} parent startup trace")
        for a, b in zip(names, names[1:]):
            if points[a] > points[b]:
                raise ValueError(f"unordered {side} parent startup trace at {b}")
            spans[f"{prefix}{a}__{prefix}{b}"] = (points[b] - points[a]) * 1000 / frequency
    return spans


def attribute(report, trace):
    events = [json.loads(line) for line in trace.read_text(encoding="utf-8").splitlines()]
    frequency = report["qpc_frequency_hz"]
    points = dict(report["startup_qpc"][0]["candidate"])
    for event in events:
        if event.get("qpc") is not None:
            points.setdefault(event["event"], event["qpc"])
    required = {"launch", "prompt", "key_sent", "echo", "visible_static", "complete_static",
                "blueberry_process_entry", "run_maintenance_begin", "run_maintenance_end", "run_options_ready",
                "direct_start", "direct_resources_ready", "direct_spawn_begin", "direct_spawn_return",
                "direct_script_enter", "direct_module_loaded", "direct_hello", "child_environment_published",
                "direct_environment_received", "worker_index_started", "worker_index_finished"}
    if report["actual_entry"] == "isolated_automatic_profile":
        required.add("profile_hook_entry")
        if report.get("entry_fixture", {}).get("managed_editor_root"):
            required.difference_update({"run_maintenance_begin", "run_maintenance_end", "run_options_ready",
                                        "direct_spawn_begin", "direct_spawn_return", "direct_script_enter", "direct_module_loaded"})
            required.add("attached_service_entry")
    missing = sorted(k for k in required if not isinstance(points.get(k), int))
    if missing or not math.isfinite(frequency) or frequency <= 0:
        raise ValueError(f"incomplete startup trace {trace.name}: missing={missing}, frequency={frequency}")
    if not (points["launch"] <= points.get("profile_hook_entry", points["blueberry_process_entry"])
            <= points["blueberry_process_entry"] <= points["direct_start"] <= points["complete_static"]
            and points["launch"] <= points["prompt"] <= points["key_sent"] <= points["echo"]
            and points["key_sent"] <= points["visible_static"] <= points["complete_static"]):
        raise ValueError(f"host trace does not match this observer's sample: {trace.name}")
    spans = parent_spans(report["startup_qpc"][0], frequency)
    # The child can enter before spawn_command returns to its parent.
    # The parent's last pre-spawn clock must still precede the child.
    if spans:
        child = points.get("profile_hook_entry", points["blueberry_process_entry"])
        if points["command_ready"] > child:
            raise ValueError(f"host precedes its launch: {trace.name}")
        spans["command_ready__blueberry_process_entry"] = (
            points["blueberry_process_entry"] - points["command_ready"]) * 1000 / frequency
    for start, end in [
        ("launch", "profile_hook_entry"), ("profile_hook_entry", "blueberry_process_entry"),
        ("profile_hook_entry", "profile_editor_ready"), ("profile_editor_ready", "profile_bridge_loaded"),
        ("profile_bridge_loaded", "blueberry_process_entry"),
        ("launch", "blueberry_process_entry"), ("blueberry_process_entry", "run_maintenance_begin"),
        ("run_maintenance_begin", "run_maintenance_end"), ("run_maintenance_end", "run_options_ready"),
        ("run_options_ready", "direct_start"), ("direct_start", "direct_resources_ready"),
        ("direct_spawn_begin", "direct_spawn_return"), ("direct_spawn_return", "direct_script_enter"),
        ("direct_script_enter", "direct_module_lookup"), ("direct_module_lookup", "direct_module_imported"),
        ("direct_script_enter", "direct_module_loaded"), ("direct_module_loaded", "direct_hello"),
        ("direct_module_loaded", "direct_bridge_enter"), ("direct_bridge_enter", "direct_hello"),
        ("direct_hello", "direct_bridge_ready"), ("direct_bridge_ready", "prompt"),
        ("attached_service_entry", "direct_hello"), ("launch", "prompt"), ("key_sent", "echo"), ("child_environment_published", "direct_environment_received"),
        ("direct_environment_received", "worker_index_started"), ("worker_index_started", "worker_index_finished"),
        ("visible_static", "worker_index_finished"), ("worker_index_finished", "complete_static"),
        ("visible_static", "complete_static"),
    ]:
        a, b = points.get(start), points.get(end)
        # Signed intervals distinguish an index already finished before display.
        spans[f"{start}__{end}"] = None if a is None or b is None else (b - a) * 1000 / frequency
    return spans


def inventory_changed_before_timing(log):
    # product-probe creates the isolated warm index before entering its timed
    # loop. Never classify an error from a timed sample as a failed warmup.
    prefix = "blueberry: fresh isolated cache was not built: "
    message = log.read_text(encoding="utf-8").strip()
    if not message.startswith(prefix):
        return False
    try:
        state = json.loads(message[len(prefix):])
    except json.JSONDecodeError:
        return False
    return (isinstance(state, dict) and state.get("cache") == "inventory_changed"
            and state.get("complete") is True and "error" in state and state["error"] is None
            and state.get("source") == "system module export metadata")


def cache_receipt(scratch, previous=()):
    # Each successful warmup publishes an index named after its exact inventory.
    # Keep only counts in the CI artifact. Never upload module exports or paths.
    keys = set()
    invalid = 0
    pattern = "blueberry-product-probe-*/warm-localappdata/Blueberry/cache/system-commands/*.json"
    for path in scratch.glob(pattern):
        if path.relative_to(scratch).parts[0] in previous:
            continue
        try:
            if not re.fullmatch(r"[a-f0-9]{64}", path.stem) or path.stat().st_size > 8 * 1024 * 1024:
                raise ValueError
            value = json.loads(path.read_bytes())
            if (not isinstance(value, dict) or value.get("identity") != path.stem
                    or not isinstance(value.get("output"), str)
                    or hashlib.sha256(value["output"].encode()).hexdigest() != value.get("sha256")):
                raise ValueError
            keys.add(path.stem)
        except (OSError, ValueError):
            invalid += 1
    return dict(distinct_valid_keys=len(keys), invalid_records=invalid)


def run_diagnostic(cmd, output, traces, warm_trace, scratch=None):
    log = output.with_suffix(".log")

    def run(path):
        previous = {p.name for p in scratch.iterdir()} if scratch else set()
        env = dict(os.environ, TEMP=str(scratch), TMP=str(scratch)) if scratch else None
        try:
            with path.open("x", encoding="utf-8") as stream:
                subprocess.run(cmd, check=True, stdout=stream, stderr=subprocess.STDOUT, timeout=180, env=env)
        finally:
            if scratch:
                report = cache_receipt(scratch, previous)
                path.with_suffix(".cache.json").write_text(json.dumps(report) + "\n", encoding="utf-8")
                print(f"{path.name} warm probe cache: {report}", flush=True)

    try:
        run(log)
    except subprocess.CalledProcessError as exc:
        if (not warm_trace or exc.returncode != 1 or output.exists()
                or (traces.exists() and any(traces.iterdir()))
                or not inventory_changed_before_timing(log)):
            raise
        # Only a diagnostic warmup without measurements can be retried.
        # Each invocation builds a new isolated index. Retain both logs.
        print(f"{log.name}: inventory changed before timing, retrying preparation once", flush=True)
        run(output.with_suffix(".retry.log"))
        return True
    return False


def measure(args):
    if args.pairs < 2 or args.pairs % 2:
        raise ValueError("choose an even number of pairs for balanced AB/BA order")
    args.output.mkdir(parents=True, exist_ok=False)
    frozen = None
    pairs = []
    repeated_preparations = []
    # ConPTY is materialized under TEMP. Keep that path identical across
    # both entry points and every pair, but count only each new probe root.
    warm_trace = args.trace and args.cache == "warm"
    scratch = Path(tempfile.mkdtemp(prefix="bb-")) if warm_trace else None
    for pair in range(args.pairs):
        records = {}
        for entry in (("profile", "direct") if pair % 2 == 0 else ("direct", "profile")):
            name = f"{pair:03}-{entry}"
            output = args.output / (name + ".json")
            traces = args.output / (name + "-trace")
            cmd = [str(args.probe or args.executable), "product-probe", "--host-executable", str(args.executable),
                   "--shell", str(args.shell), "--iterations", "1", "--cache-state", args.cache, "--output", str(output)]
            if entry == "profile":
                cmd += ["--profile-entry", "--profile-fixture", str(args.fixture)]
            if args.trace:
                cmd += ["--diagnostic-trace-directory", str(traces)]
            if run_diagnostic(cmd, output, traces, warm_trace, scratch):
                repeated_preparations.append(name)
            report = json.loads(output.read_bytes())
            current = identity(report)
            if (frozen is not None and current != frozen) or not report["editor_eligible"]:
                raise ValueError(f"incompatible identity in {name}; no combined result")
            if (report["actual_entry"] != {"profile": "isolated_automatic_profile", "direct": "direct_executable"}[entry]
                    or report["local_cache_state"] != args.cache or not report["local_appdata_isolated"]
                    or report["trace"] != ("enabled" if args.trace else "disabled")):
                raise ValueError(f"unexpected measurement mode in {name}")
            frozen = current
            metrics = ("plain_first_input", "candidate_first_input", "paired_first_input_delta",
                       "first_visible_static_candidate", "complete_static_candidates")
            records[entry] = {field: report[field]["samples"][0] for field in metrics}
            if args.trace:
                records[entry]["spans_ms"] = attribute(report, traces / "direct-product-0.jsonl")
        pairs.append(records)
    summary = {"diagnostic_only": True, "identity": frozen, "pairs": pairs, "unit": "ms",
               "repeated_preparations": repeated_preparations,
               "profile_minus_direct_first_input_p50": statistics.median(
                   p["profile"]["candidate_first_input"] - p["direct"]["candidate_first_input"] for p in pairs)}
    (args.output / "summary.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("shell", "executable", "fixture", "output", "probe"):
        parser.add_argument("--" + name, type=Path, required=name != "probe")
    parser.add_argument("--pairs", type=int, default=2)
    parser.add_argument("--cache", choices=("cold", "warm"), default="warm")
    parser.add_argument("--trace", action="store_true")
    measure(parser.parse_args())
