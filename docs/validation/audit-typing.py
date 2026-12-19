"""Recompute both accuracy and trigger clocks on the predeclared Zsh fixture."""

import argparse
import hashlib
import json
import math
import re
from pathlib import Path

BASE = Path(__file__).resolve().parent
TASKS = BASE.parents[1] / "tests/fixtures/zsh-shared-timing.json"
MODES = ["auto", "rfig", "manual", "psc-tab", "psc-f6"]


def require(ok, message):
    if not ok:
        raise ValueError(message)


def nanos(n):
    require(type(n) is int and n > 0, "Missing or invalid interval")
    return n


def percentiles(rows):
    # Missed, wrong or timed-out actions cannot improve the percentile.
    ordered = sorted(x if x is not None else math.inf for x in rows)
    result = {}
    for p in (50, 95):
        value = ordered[math.ceil(p * len(rows) / 100) - 1]
        result[f"p{p}_ns"] = value if math.isfinite(value) else None
        result[f"p{p}_ms"] = round(value / 1e6, 3) if math.isfinite(value) else None
    return result


def group(rows, mode, tasks, schema):
    require(
        [r["typed"] for r in rows] == [t["typed"] for t in tasks],
        "Changed tasks or order",
    )
    timed = []
    correct = top3 = direct_count = 0
    for row, task in zip(rows, tasks):
        rank = row["rank"]
        require(rank is None or type(rank) is int and rank > 0, "Invalid rank")
        require(row["timed"] is task["timed"], "Changed timing eligibility")
        text = row.get("buffer", "")
        require(
            not text or re.fullmatch(r"(?:git|grep) [-a-z= ]{1,40}", text),
            "Unexpected buffer",
        )
        direct = row["status"] == "direct"
        if direct:
            require(schema == 2 and mode.startswith("psc") and rank is None
                    and text.rstrip(" ") != task["typed"], "Invalid direct insertion")
        ok = bool(
            (rank or direct)
            and text.rstrip(" ")
            in [task["typed"].split()[0] + " " + s for s in task["accept"]]
        )
        require(
            row["correct"] is ok and (row["status"] in ("ok", "direct")) == ok,
            "Incorrect buffer result",
        )
        delay = row["after_input_ns"]
        if mode in ("auto", "rfig"):
            require(
                type(delay) is int and delay == 0,
                "Automatic triggers must start on input",
            )
        else:
            nanos(delay)
        visible, accepted, fill = (
            row.get(k) for k in ("visible_ns", "accept_ns", "fill_ns")
        )
        if rank:
            nanos(visible)
            top3 += int(rank <= 3)
        else:
            require(visible is None and accepted is None, "Unexpected rankless timing")
        if accepted is not None:
            require(nanos(accepted) >= visible, "Accepted before target appeared")
        if ok:
            if direct:
                require(fill is None, "A direct insertion has no observed menu timing")
                direct_count += 1
            else:
                require(nanos(fill) >= nanos(accepted), "Buffer check precedes insertion")
            correct += 1
        else:
            require(fill is None, "Incorrect buffer cannot count as a success")
        if row["timed"]:
            timed.append((delay + visible if visible else None, visible, fill))
    return {
        "all": len(rows),
        "top3": top3,
        "correct": correct,
        "direct": direct_count,
        "timed": len(timed),
        **{
            metric: {"missing": sum(v is None for v in values), **percentiles(values)}
            for metric, values in zip(
                ("input_visible", "trigger_visible", "trigger_buffer"), zip(*timed)
            )
        },
    }


def audit(raw):
    task_bytes = TASKS.read_bytes().replace(b"\r\n", b"\n")
    tasks = json.loads(task_bytes)["tasks"]
    require(
        type(raw["schema"]) is int and raw["schema"] in (1, 2)
        and raw["shell"] == "zsh" and raw["status"] == "collected",
        "Incomplete comparison",
    )
    require(
        hashlib.sha256(task_bytes).hexdigest() == raw["task_hash"], "Wrong task set"
    )
    require(
        len(tasks) == 20 and sum(t["timed"] for t in tasks) == 19, "Wrong sample count"
    )
    require(raw["peers"] == ["PSCompletions 8.0.6", "rfig 0.3.1"], "Unexpected peer")
    setup = "legacy"
    if raw["schema"] == 2:
        setup = raw["setup"]
        require(setup in ("legacy", "fresh", "configured")
                and raw["compinit"] is (setup != "legacy"), "Unexpected native completion settings")
    packages = set() if setup == "fresh" else {"grep@GNU", "git"}
    require(set(raw["packages"]) == packages, "Unexpected peer packages")
    for digest in [raw["blueberry"], raw["editor"], *raw["packages"].values()]:
        require(re.fullmatch("[0-9a-f]{64}", digest), "Wrong digest")
    expected = [
        (lang, n, mode)
        for lang in ("zh-CN", "en-US")
        for n in (1, 2)
        for mode in (MODES if n == 1 else reversed(MODES))
    ]
    require(
        all(type(s["round"]) is int for s in raw["runs"])
        and [(s["language"], s["round"], s["mode"]) for s in raw["runs"]] == expected,
        "Missing or out-of-order trial",
    )
    return {
        f"{lang}/{n}/{mode}": group(run["rows"], mode, tasks, raw["schema"])
        for (lang, n, mode), run in zip(expected, raw["runs"])
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "report", nargs="?", type=Path, default=BASE / "p7-known-zsh.json"
    )
    summary = audit(json.loads(parser.parse_args().report.read_bytes()))
    for name, g in summary.items():
        clocks = [g[k] for k in ("input_visible", "trigger_visible", "trigger_buffer")]
        print(
            name,
            g["top3"],
            g["correct"],
            "/",
            g["all"],
            "direct",
            g["direct"],
            "timed",
            g["timed"],
            "P50 ms",
            *(c["p50_ms"] for c in clocks),
            "P95 ms",
            *(c["p95_ms"] for c in clocks),
            "missing",
            *(c["missing"] for c in clocks),
        )
