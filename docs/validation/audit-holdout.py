"""Score one pre-registered pair on the same reviewed tasks, without running a shell."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import runpy

BASE = Path(__file__).resolve().parent
SCORE = runpy.run_path(str(BASE / "score-typing.py"))
require = SCORE["require"]
nanos = SCORE["AUDIT"]["nanos"]
percentiles = SCORE["AUDIT"]["percentiles"]
MENU_NS = 1_500_000_000


def digest(b):
    return hashlib.sha256(b).hexdigest()


def read(b):
    return json.loads(b, object_pairs_hook=SCORE["unique"])


def nonempty(value):
    return isinstance(value, str) and bool(value.strip())


def check_packages(root, plan):
    """Validate the expanded offline command set on both platforms before loading hooks."""
    source = (BASE / "holdout-packages.json").read_bytes().replace(b"\r\n", b"\n")
    require(digest(source) == plan["package_manifest"], "Different command manifest")
    manifest = read(source)
    require(plan["setup"] == "configured" and plan["peer_version"] == manifest["version"]
            and plan["pair"][1] in ("psc-tab", "psc-f6"), "Wrong configured peer")
    raw = (root / "settings.json").read_bytes()
    require(digest(raw) == plan["settings"] == manifest["settings"], "Different settings")
    settings = read(raw)
    require(settings["config"]["enable_native_completion"] == 1
            and settings["config"]["trigger_key"] == "Tab", "Expected native completion and Tab")
    files = {p.relative_to(root).as_posix(): digest(p.read_bytes())
             for p in (root / "completions").rglob("*") if p.is_file()}
    require(files == manifest["files"], "Command files changed")
    require(plan["mappings"], "Missing command mappings")
    packages = {}
    for name, package in plan["mappings"].items():
        require(package in manifest["updates"] and name in settings["alias"][package],
                "Missing command or alias")
        packages[package] = manifest["updates"][package]
    require(plan["packages"] == packages, "Command versions changed")
    return packages


def validate(plan, registration):
    deck = next((d for d in registration["decks"] if d["sha256"] == plan["deck_sha256"]), None)
    require(deck is not None, "Unregistered deck")
    require(plan["setup"] in ("fresh", "configured"), "Unknown installation")
    require(tuple(plan["pair"]) in (*SCORE["PAIRS"], ("auto", "psc-tab")), "Unknown trigger pair")
    for key in ("shell", "terminal", "machine", "cache", "peer_version"):
        require(nonempty(plan[key]), "Missing trial context")
    for key in ("blueberry", "peer", "editor", "package"):
        require(re.fullmatch("[a-f0-9]{64}", plan[key]), "Invalid executable or package digest")
    tasks = plan["tasks"]
    require(len(tasks) == deck["count"] and Counter(t["group"] for t in tasks) == registration["quota"],
            "Incomplete deck or group")
    for index, task in enumerate(tasks, 1):
        require(type(task["id"]) is int and task["id"] == index, "Missing or reordered task")
        if task["scope"] in ("invalid", "unavailable"):
            require(nonempty(task["reason"]), "Missing exclusion reason")
            continue
        require(task["scope"] in ("shared", "coverage"), "Unknown scope")
        require(type(task["timed"]) is bool, "Unknown timing eligibility")
        require(type(task.get("path", False)) is bool, "Invalid path label mode")
        if not task["timed"]:
            require(nonempty(task["reason"]), "Missing timing exclusion")
        require(nonempty(task["typed"]) and isinstance(task["suffix"], str), "Missing edit context")
        for key in ("labels", "buffers"):
            require(isinstance(task[key], list) and task[key] and all(map(nonempty, task[key])),
                    "Missing acceptable result")
        suffix = task["suffix"]
        require(all(b.endswith(suffix) for b in task["buffers"]), "Plan permits a damaged suffix")
        if task["timed"]:
            require(task["scope"] == "shared" and not matches(task, task["typed"] + suffix),
                    "Timed input must need a shared edit")
    return [t for t in tasks if t["scope"] in ("shared", "coverage")]


def matches(task, actual):
    # Equivalently quoted full lines must be declared before collection.
    # One separator is optional unless a space already borders the edit.
    end = task["suffix"]
    for line in task["buffers"]:
        cut = len(line) - len(end)
        optional = not line[:cut].endswith(" ") and not end.startswith(" ")
        if actual == line or (optional and actual == line[:cut] + " " + end):
            return True
    return False


def selection_offset(entries, labels):
    """Return a signed row offset only when one selectable row is highlighted."""
    selected = [i for i, (_, active) in enumerate(entries) if active]
    if len(selected) != 1:
        return None
    current = selected[0]
    if entries[current][0] in labels:
        return 0
    return next((i - current for i, (name, _) in enumerate(entries) if name in labels), None)


def observation(task, mode, row):
    require(row["typed"] == task["typed"] and row["suffix"] == task["suffix"], "Wrong edit")
    delay = row["after_input_ns"]
    if mode in ("auto", "rfig"):
        require(type(delay) is int and delay == 0, "Automatic clock did not start at input")
    else:
        nanos(delay)
    menu = row["labels"]
    require(isinstance(menu, list) and all(map(nonempty, menu)), "Expected visible labels")
    rank = next((i for i, value in enumerate(menu, 1) if value in task["labels"]), None)
    retained = row.get("retained", False)
    require(type(retained) is bool and (not retained or (
        mode in ("auto", "rfig") and len(menu) == 1 and rank == 1
    )), "A retained selection must be a sole visible automatic match")
    visible, accepted, finish = (row.get(k) for k in ("visible_ns", "accept_ns", "buffer_ns"))
    timed_out = row.get("timed_out", False)
    require(type(timed_out) is bool and not (timed_out and accepted is not None),
            "Invalid timeout or confirmation after timeout")
    if rank:
        require(nanos(visible) <= MENU_NS, "Target appeared after timeout")
    else:
        require(visible is None and accepted is None, "Missing target cannot be timed as visible")
    if accepted is not None:
        require(nanos(accepted) >= visible, "Accepted before target appeared")
    actual = row.get("buffer")
    require((finish is None) == (actual is None), "Unpaired buffer witness")
    if finish is not None:
        require(isinstance(actual, str) and nanos(finish) >= (accepted or visible or 0), "Bad buffer clock")
    direct = mode.startswith("psc-") and not menu and actual is not None and actual != task["typed"] + task["suffix"]
    correct = not timed_out and (direct or accepted is not None) and matches(task, actual)
    return dict(top3=int(bool(rank and rank <= 3)), correct=int(correct), direct=int(direct and correct),
                input_visible=delay + visible if visible else None, trigger_visible=visible,
                trigger_buffer=finish if correct else None)


def summarize(tasks, mode, rows):
    require(all(type(r["id"]) is int for r in rows)
            and [r["id"] for r in rows] == [t["id"] for t in tasks], "Missing or reordered observation")
    full = [(t, observation(t, mode, r)) for t, r in zip(tasks, rows)]
    shared = [r for t, r in full if t["scope"] == "shared"]
    timed = [r for t, r in full if t["timed"]]

    def accuracy(values):
        return dict(all=len(values), **{k: sum(r[k] for r in values) for k in ("correct", "top3", "direct")})

    scores = dict(**accuracy(shared), timed=len(timed))
    for key in SCORE["CLOCKS"]:
        values = [r[key] for r in timed]
        scores[key] = dict(missing=values.count(None), **(percentiles(values) if values else {}))
    groups = {g: accuracy([r for t, r in full if t["group"] == g]) for g in sorted({t["group"] for t in tasks})}
    return dict(shared=scores, applicable=accuracy([r for _, r in full]), groups=groups)


def repeatability(rounds):
    """Evaluate a single language and trigger pair without pooling the two orders."""
    differences = [r["difference"] for r in rounds]
    if any(d is None for d in differences):
        return dict(status="unproven", reason="no_shared_timing_tasks")
    accuracy = [d["accuracy"] for d in differences]
    both_accurate = all(v in ("ahead", "perfect_tie") for v in accuracy)
    both_faster = all(d["faster_on_both_clocks"] for d in differences)
    return dict(status="supported" if both_accurate and both_faster else "unproven",
                accuracy_by_order=accuracy, both_rounds_accurate=both_accurate,
                both_rounds_faster=both_faster,
                accuracy_lead_repeated=all(v == "ahead" for v in accuracy),
                missing_p95=any(d["p95_delta_ns"][key] is None
                                for d in differences for key in SCORE["CLOCKS"][1:]))


def audit(plan_bytes, expected, report, registration):
    require(digest(plan_bytes) == expected == report["plan_sha256"], "Trial plan changed")
    require("failed" not in report, "Interrupted collection")
    plan = read(plan_bytes)
    tasks = validate(plan, registration)
    for key in ("packages", "fixture", "commit", "psreadline", "relay", "package_manifest"):
        if key in plan:
            require(report.get(key) == plan[key], "Changed trial " + key)
    modes = plan["pair"]
    runs = report["runs"]
    require(len(runs) == 8, "Two languages, two orders and both tools required")
    ordered = iter(runs)
    output = {}
    for lang in ("zh-CN", "en-US"):
        rounds = []
        for n in (1, 2):
            groups = {}
            for mode in modes if n == 1 else reversed(modes):
                run = next(ordered)
                require(type(run["round"]) is int and (run["language"], run["round"], run["mode"]) == (lang, n, mode),
                        "Wrong language, round or tool order")
                expected_exe = plan["blueberry" if mode == modes[0] else "peer"]
                require(run["executable"] == expected_exe and run["editor"] == plan["editor"], "Changed build")
                groups[mode] = summarize(tasks, mode, run["rows"])
                groups[mode]["retained"] = sum(r.get("retained", False) for r in run["rows"])
                groups[mode]["timeouts"] = sum(r.get("timed_out", False) for r in run["rows"])
            left, right = (groups[mode]["shared"] for mode in modes)
            delta = SCORE["difference"](left, right) if left["timed"] else None
            rounds.append(dict(groups=groups, difference=delta))
        output[lang] = rounds
    # Keep every installation, shell and trigger pair distinct. This is a
    # comparison on the reviewed subset, never a release approval.
    context = {k: plan[k] for k in ("deck_sha256", "shell", "terminal", "setup", "cache",
                                    "pair", "peer_version", "package", "blueberry", "peer", "editor")}
    context.update({k: plan[k] for k in ("fixture", "commit", "psreadline", "package_manifest") if k in plan})
    return dict(plan_sha256=expected, context=context,
                scopes=dict(Counter(t["scope"] for t in plan["tasks"])), results=output,
                repeatability={lang: repeatability(rounds) for lang, rounds in output.items()})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("plan", type=Path)
    parser.add_argument("report", type=Path)
    parser.add_argument("--plan-sha256", required=True, help="Digest recorded before measuring either tool")
    parser.add_argument("--deck", type=Path, required=True, help="Original deck after authorized unsealing")
    args = parser.parse_args()
    plan = args.plan.read_bytes()
    require(digest(plan) == args.plan_sha256, "Unexpected review")
    require(digest(args.deck.read_bytes()) == read(plan)["deck_sha256"], "Different source deck")
    result = audit(plan, args.plan_sha256, read(args.report.read_bytes()), read((BASE / "holdout-v1.json").read_bytes()))
    print(json.dumps(result, ensure_ascii=False, allow_nan=False, indent=2))
