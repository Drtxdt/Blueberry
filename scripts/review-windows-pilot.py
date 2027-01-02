"""Check paired startup and navigation from one short Windows pilot.

Use the two raw hot.json files and the four cold/warm direct/profile
reports for one editor. Pin the build independently of the input paths.
This diagnostic never qualifies a release.
"""
import argparse
import json
from pathlib import Path
import re
import runpy
from statistics import median

COMPARE = runpy.run_path(str(Path(__file__).with_name("compare-windows-builds.py")))
PROBE = COMPARE["PROBE"]
CHECK = COMPARE["CHECK"]
require = CHECK["require"]
PAIRS = 10
CLOCKS = ("plain_first_prompt", "candidate_first_prompt", "plain_first_input",
          "candidate_first_input", "paired_first_input_delta")


def startup(report, cache, entry, shell, version, editor, original):
    actual = {"direct": "direct_executable", "profile": "isolated_automatic_profile"}
    require(report["actual_entry"] == actual[entry] and report["local_cache_state"] == cache
            and report["local_appdata_isolated"] is True and report["os_cache_cleared"] is False,
            "Unexpected startup entry or cache")
    require(report["iterations"] == PAIRS and report["editor_eligible"] is True
            and report["actual_host_modes"] == ["direct"] * PAIRS
            and report["actual_transports"] == ["pipe"] * PAIRS
            and len(report["actual_automatic_menu"]) == PAIRS
            and all(active is True for active in report["actual_automatic_menu"])
            and report["shell_versions"] == [shell] * PAIRS
            and report["psreadline_versions"] == [version] * PAIRS,
            "Incomplete or mixed startup modes")
    require(report["startup_orders"] == [["plain", "candidate"], ["candidate", "plain"]] * (PAIRS // 2),
            "Wrong startup order")
    require(len(report["editors"]) == len(report["plain_editors"]) == PAIRS
            and all(item["dll_sha256"].upper() == editor and item["mode"] == "editor_hooks_v1"
                    and item["patch"] == report["private_editors"]["patch"] and not item["fallback_reason"]
                    for item in report["editors"])
            and all(item["dll_sha256"].upper() == original for item in report["plain_editors"]),
            "Different startup editor")
    for key in CLOCKS:
        series = report[key]
        CHECK["samples"](series, PAIRS, key)
        require(series["unit"] == "ms" and (key == "paired_first_input_delta" or min(series["samples"]) >= 0),
                "Invalid startup clock")
    plain_prompt, candidate_prompt, plain, candidate, delta = (report[k]["samples"] for k in CLOCKS)
    require(all(a <= b for a, b in zip(plain_prompt, plain))
            and all(a <= b for a, b in zip(candidate_prompt, candidate)), "Input clock precedes prompt")
    require(all(abs(b - a - d) <= .0001 for a, b, d in zip(plain, candidate, delta)),
            "Startup pair does not match the two input clocks")
    prompt = [b - a for a, b in zip(plain_prompt, candidate_prompt)]
    result = dict(pairs=PAIRS, median_ms=median(delta), over_50=sum(x > 50 for x in delta))
    for index, arm in enumerate(("plain_earlier", "candidate_earlier")):
        inputs, prompts = delta[index::2], prompt[index::2]
        result[arm] = dict(input_ms=median(inputs), prompt_ms=median(prompts),
                           after_prompt_ms=median([x - y for x, y in zip(inputs, prompts)]))
    return result


def review(commit, digest, profile, hot_off, hot_on, directory):
    digest = digest.upper()
    require(CHECK["HEX40"].fullmatch(commit) and CHECK["HEX64"].fullmatch(digest), "Pin commit and executable")
    _, major, version = CHECK["PROFILES"][profile]
    hashes = {}
    context = {}

    def load(label, path):
        hashes[label] = CHECK["sha256_file"](path)
        report = CHECK["read_json"](path)
        require(hashes[label] == CHECK["sha256_file"](path), "Input changed during review")
        CHECK["check_identity"](report, digest, profile)
        require(report["source_commit"] == report["probe_source_commit"] == commit
                and report["source_dirty"] is False and report["probe_source_dirty"] is False
                and report["probe_executable_sha256"].upper() == digest
                and report["probe_build_profile"] == "release", "Different pilot build")
        require(report["trace"] == "disabled" and (report["terminal_columns"], report["terminal_rows"]) == (120, 30),
                "Wrong pilot settings")
        for key in ("machine_id", "power_policy", "shell", "private_editors", "product_conpty"):
            require(report[key] and report[key] == context.setdefault(key, report[key]), "Pilot environment changed")
        # Startup and hot probes use different isolated profiles.
        kind = "hot_profile" if label in ("off", "on") else "startup_profile"
        fingerprint = report["profile_sha256"]
        require(CHECK["HEX64"].fullmatch(fingerprint) and fingerprint == context.setdefault(kind, fingerprint),
                "Pilot profile changed")
        CHECK["check_conpty"](report, context["product_conpty"], label)
        return report

    moves = {}
    for label, path, enabled in (("off", hot_off, False), ("on", hot_on, True)):
        hot = PROBE["summarize"](load(label, path), digest, commit, profile, descriptions=enabled)
        for key in ("shell", "editor_sha256", "conpty_sha256"):
            require(hot[key] == context.setdefault("hot_" + key, hot[key]), "Different hot editor")
        moves[label] = [v for group in COMPARE["GROUPS"] for v in hot["observations"][group]["navigation"]["samples"]]
    shell = context["hot_shell"]
    editor = context["hot_editor_sha256"].upper()
    conpty = context["hot_conpty_sha256"]
    require(shell.startswith(major) and re.fullmatch(r"\d+(?:\.\d+){2,3}", shell)
            and CHECK["HEX64"].fullmatch(editor) and CHECK["HEX64"].fullmatch(conpty), "Invalid pilot identity")
    starts = {}
    for cache in ("cold", "warm"):
        for entry in ("direct", "profile"):
            name = cache + "-" + entry
            report = load(name, directory / (name + ".json"))
            require(len(report["plain_editors"]) == PAIRS, "Incomplete native control")
            original = context.setdefault("plain", report["plain_editors"][0]["dll_sha256"].upper())
            require(CHECK["HEX64"].fullmatch(original) and original != editor, "Invalid native control")
            starts[name] = startup(report, cache, entry, shell, version, editor, original)
    moves["combined"] = moves["off"] + moves["on"]
    return dict(diagnostic_only=True, commit=commit, exe_sha256=digest, profile=profile, shell=shell,
                editor_sha256=editor, original_sha256=original, conpty_sha256=conpty, inputs=hashes,
                startup=starts, units="ms", navigation={k: COMPARE["navigation_stats"](v) for k, v in moves.items()})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--exe-sha256", required=True)
    parser.add_argument("--profile", required=True, choices=CHECK["PROFILES"])
    for arg in ("hot-off", "hot-on", "startup", "output"):
        parser.add_argument("--" + arg, required=True, type=Path)
    args = parser.parse_args()
    result = review(args.commit, args.exe_sha256, args.profile, args.hot_off, args.hot_on, args.startup)
    with args.output.open("x", encoding="utf-8") as out:
        json.dump(result, out, allow_nan=False, indent=2)
        out.write("\n")


if __name__ == "__main__":
    main()
