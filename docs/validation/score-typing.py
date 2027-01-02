"""Compare both public Zsh trials without pooling languages, setup or rounds."""
import argparse
import json
from pathlib import Path
import re
import runpy

AUDIT = runpy.run_path(str(Path(__file__).with_name("audit-typing.py")))
require = AUDIT["require"]
PAIRS = (("auto", "rfig"), ("manual", "psc-tab"), ("manual", "psc-f6"))
CLOCKS = ("input_visible", "trigger_visible", "trigger_buffer")


def difference(ours, peer):
    require(ours["all"] == peer["all"] > 0 and ours["timed"] == peer["timed"] > 0,
            "No shared denominator")
    accuracy = {key: ours[key] - peer[key] for key in ("top3", "correct")}
    if min(accuracy.values()) < 0:
        result = "regression"
    elif max(accuracy.values()) > 0:
        result = "ahead"
    elif ours["top3"] == ours["correct"] == ours["all"]:
        result = "perfect_tie"
    else:
        result = "unproven"
    # Compare integer nanoseconds. An unmeasured P95 on either side does
    # not demonstrate a win, including a direct insertion without a menu.
    delta = {}
    for key in CLOCKS:
        left, right = ours[key]["p95_ns"], peer[key]["p95_ns"]
        delta[key] = None if left is None or right is None else left - right
    faster = all(delta[key] is not None and delta[key] < 0 for key in CLOCKS[1:])
    return dict(all=ours["all"], timed=ours["timed"], accuracy=result, counts_delta=accuracy,
                p95_delta_ns=delta, faster_on_both_clocks=faster,
                missing={key: [ours[key]["missing"], peer[key]["missing"]] for key in CLOCKS})


def score(fresh, configured, sha256):
    require(re.fullmatch("[a-fA-F0-9]{64}", sha256), "Invalid program digest")
    require(fresh["editor"] == configured["editor"], "Different Zsh executables")
    output = {}
    for setup, data in (("fresh", fresh), ("configured", configured)):
        require(data["schema"] == 2 and data["setup"] == setup, "Wrong installation")
        require(data["blueberry"] == sha256.lower(), "Different Blueberry executable")
        groups = AUDIT["audit"](data)
        for lang in ("zh-CN", "en-US"):
            for mode, other in PAIRS:
                trials = []
                for n in (1, 2):
                    prefix = f"{lang}/{n}/"
                    trials.append(difference(groups[prefix + mode], groups[prefix + other]))
                output[f"{setup}/{lang}/{mode}/{other}"] = dict(
                    rounds=trials,
                    both_rounds_faster=all(t["faster_on_both_clocks"] for t in trials),
                    both_rounds_accurate=all(t["accuracy"] in ("ahead", "perfect_tie") for t in trials))
    return dict(scope="public-zsh-git-grep-only", sha256=sha256.lower(),
                task_hash=fresh["task_hash"], comparisons=output)


def unique(pairs):
    require(len(dict(pairs)) == len(pairs), "Repeated JSON key")
    return dict(pairs)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fresh", type=Path)
    parser.add_argument("configured", type=Path)
    parser.add_argument("--sha256", required=True)
    args = parser.parse_args()
    a, b = [json.loads(p.read_bytes(), object_pairs_hook=unique) for p in (args.fresh, args.configured)]
    print(json.dumps(score(a, b, args.sha256), indent=2, allow_nan=False))
