"""Audit each preregistered comparison independently and export anonymous round data.

Read only the nominated deck, fixed reviews and original observations. Never
use saved score files, export shell buffers, or choose between successful runs.
"""

import argparse
from collections import Counter
import json
from pathlib import Path
import re
import runpy

HERE = Path(__file__).resolve().parent
AUDIT = runpy.run_path(str(HERE / "audit-holdout.py"))
read, digest, require = (AUDIT[name] for name in ("read", "digest", "require"))


def public_rounds(score, pair):
    rounds = []
    for language, series in score["results"].items():
        for order, item in enumerate(series, 1):
            for mode in (pair if order == 1 else reversed(pair)):
                result = item["groups"][mode]
                common = result["shared"]
                clocks = {
                    name: {key: common[name].get(key) for key in ("missing", "p50_ns", "p95_ns")}
                    for name in AUDIT["SCORE"]["CLOCKS"]
                }
                rounds.append(dict(language=language, order=order, mode=mode,
                                   retained=result["retained"], timeouts=result["timeouts"],
                                   applicable=result["applicable"], by_group=result["groups"],
                                   shared={k: common[k] for k in ("top3", "correct", "direct", "timed")},
                                   clocks=clocks))
    return rounds


def trial(directory, position, plan, expected, registration, index):
    status = directory / "status.json"
    lost = directory / "interrupted.json"
    require(not (status.exists() and lost.exists()), "Conflicting collector receipts")
    raw_receipt = (lost if lost.exists() else status).read_bytes()
    receipt = read(raw_receipt)
    require(receipt["plan_digest"] == expected and type(receipt["position"]) is int
            and receipt["position"] == position,
            "Run assigned to a different plan")
    result = dict(attempt=int(directory.parent.name.split("-")[1]))
    if result["attempt"] > 1:
        raw = (directory.parents[1] / f"collector-v{result['attempt']}.json").read_bytes()
        require(receipt.get("collector") == digest(raw) and read(raw)["registry"] == index,
                "Changed collector receipt")
        result["collector"] = receipt["collector"]
    else:
        require(result["attempt"] == 1 and "collector" not in receipt, "Unexpected initial receipt")
    path = directory / "observations.json"
    data = path.read_bytes() if path.exists() else None
    if data is not None:
        result["observations"] = digest(data)
    require(receipt.get("observations_hash") == result.get("observations"), "Observation bytes changed")
    if lost.exists():
        # The runner vanished before it could record a return code. Never
        # discard populated observations or reinterpret an in-flight directory.
        require(data == b"" and "exit_code" not in receipt and "counts" not in receipt
                and not (directory / "score.json").exists()
                and receipt.get("reason") == "runner_lost_before_write",
                "Expected an empty interrupted run")
        log = (directory / "output.log").read_bytes()
        require(log and digest(log) == receipt.get("output_hash"), "Changed interruption log")
        result.update(interrupted=True, counts=[], interruption=digest(raw_receipt))
        return result
    require(type(receipt["exit_code"]) is int, "Missing collector status")
    report = read(data) if data is not None else None
    counts = receipt.get("counts", [])
    require(isinstance(counts, list) and all(type(n) is int and n >= 0 for n in counts),
            "Invalid observation counts")
    require(counts == ([len(r["rows"]) for r in report["runs"]] if report is not None else []),
            "Incorrect run counts")
    if receipt["exit_code"]:
        result.update(interrupted=True, counts=counts)
        return result
    require(data, "Missing successful observations")
    score = AUDIT["audit"](plan, expected, report, registration)
    result.update(interrupted=False, rounds=public_rounds(score, score["context"]["pair"]),
                  differences={lang: [r["difference"] for r in rounds]
                               for lang, rounds in score["results"].items()},
                  repeatability=score["repeatability"])
    return result


def summarize(root, deck, expected, registration):
    reviews = root / "reviews"
    raw = (reviews / "index.json").read_bytes()
    require(digest(raw) == expected, "Changed review index")
    registry = read(raw)
    plans, order = registry["plans"], registry["order"]
    require(order and len(order) == len(set(order)) and set(order) == set(plans),
            "Invalid comparison order")
    require(all(re.fullmatch("[a-z0-9.-]+", tag) and not tag.startswith(".") for tag in order),
            "Invalid plan file name")
    deck_sha = digest(deck)
    tasks = read(deck)
    trials = sorted(p for p in root.iterdir() if p.is_dir() and p.name.startswith("trial-"))
    for batch in trials:
        require(re.fullmatch(r"trial-\d{2}", batch.name), "Unexpected trial name")
        require(all(p.name in plans for p in batch.iterdir() if p.is_dir()), "Unknown comparison")
    results = []
    for position, tag in enumerate(order, 1):
        plan = (reviews / (tag + ".json")).read_bytes()
        review = read(plan)
        require(digest(plan) == plans[tag] and review["deck_sha256"] == deck_sha, "Review changed")
        eligible = AUDIT["validate"](review, registration)
        require([t["group"] for t in tasks] == [t["group"] for t in review["tasks"]],
                "Original group order changed")
        require(review["shell"] in ("zsh", "bash", "fish", "powershell", "pwsh"),
                "Unexpected shell")
        for key in ("psreadline", "peer_version"):
            if key in review:
                require(re.fullmatch(r"[0-9]+(?:\.[0-9]+)+", review[key]), "Unexpected version")
        profile = {key: review[key] for key in ("package", "blueberry", "editor", "peer",
                   "shell", "psreadline", "pair", "setup", "peer_version") if key in review}
        result = dict(position=position, plan=plans[tag], profile=profile,
                      scopes=dict(Counter(t["scope"] for t in review["tasks"])),
                      expected_edits=len(eligible) * 8, attempts=[])
        for batch in trials:
            directory = batch / tag
            if not directory.exists():
                continue
            require(not any(not r.get("interrupted") for r in result["attempts"]),
                    "Run follows a finished or pending attempt")
            if result["attempts"] and "interruption" in result["attempts"][-1]:
                version = int(batch.name.split("-")[1])
                restart = read((root / f"collector-v{version}.json").read_bytes())
                require(restart.get("interruption") == result["attempts"][-1]["interruption"]
                        and restart.get("registry") == expected, "Unregistered restart")
            if (directory / "status.json").exists() or (directory / "interrupted.json").exists():
                result["attempts"].append(trial(directory, position, plan, plans[tag], registration, expected))
            else:
                result["attempts"].append(dict(pending=True))
        result["complete"] = any(r.get("interrupted") is False for r in result["attempts"])
        results.append(result)
    return dict(index=expected, deck=deck_sha, planned=len(order),
                completed=sum(r["complete"] for r in results),
                interrupted=sum(t.get("interrupted", False) for r in results for t in r["attempts"]),
                total_edits=sum(r["expected_edits"] for r in results),
                completed_edits=sum(r["expected_edits"] for r in results if r["complete"]),
                comparisons=results)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("study", type=Path)
    parser.add_argument("opened_deck", type=Path)
    parser.add_argument("--index-sha256", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    data = summarize(args.study, args.opened_deck.read_bytes(), args.index_sha256,
                     read((HERE / "holdout-v1.json").read_bytes()))
    with args.output.open("x", encoding="utf-8", newline="\n") as out:
        json.dump(data, out, ensure_ascii=False, allow_nan=False, separators=(",", ":"))
        out.write("\n")
    print(f"{data['completed']}/{data['planned']} comparisons complete, "
          f"{data['interrupted']} interruptions, "
          f"{data['completed_edits']}/{data['total_edits']} edits in complete groups")
    raise SystemExit(int(data["completed"] != data["planned"]))
