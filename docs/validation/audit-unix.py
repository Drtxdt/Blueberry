"""Recompute published Bash, Zsh and Fish PTY results on Linux, offline."""

import json
import math
from pathlib import Path
import re
import runpy
import statistics
import sys

if sys.flags.optimize:
    sys.exit("Verification requires assertions. Run without -O.")

here = Path(__file__).resolve().parent
trial = runpy.run_path(str(here.parents[1] / "scripts/compare-bash.py"))
suites = {"shared": trial["TASKS"], "contexts": trial["context_tasks"]()}
assert [len(tasks) for tasks in suites.values()] == [39, 36]
tools = ("Blueberry", "PSCompletions")
sequence = [(lang, turn, tool) for lang in ("zh-CN", "en-US")
            for turn, order in [(1, tools), (2, tools[::-1])] for tool in order]
fish = "95f99899a210debeb483a6d63cc4d713b394037581833ec19c32f3cfd07f78ee"


def check(row, line, word, suite):
    target = line.rsplit(" ", 1)[0] + " " + word
    assert (row["line"], row["target"]) == (line, target)
    rank = row["rank"]
    assert rank is None or (type(rank) is int and rank > 0)
    if suite == "shared":
        items = row["visible"]
        assert rank == (items.index(word) + 1 if word in items else None)
    else:
        # The collector drops visible dynamic values and unconfirmed buffers.
        assert "visible" not in row and ("buffer" in row) == row["correct"]
    correct = rank is not None and row.get("buffer", "").rstrip(" ") == target
    assert row["correct"] is correct
    assert row["top3"] is (rank is not None and rank <= 3)
    assert row["keys"] == (1 + rank if correct else None)
    first, done = row["first_ms"], row["complete_ms"]
    assert first is None or 0 < first < math.inf
    if correct:
        assert first is not None and first <= done < math.inf
    else:
        assert done is None


def stats(rows, key):
    values = sorted(r[key] for r in rows if r[key] is not None)
    return f"{len(values)} @ {statistics.median(values):.2f}/{trial['tools']['p95'](values):.2f}"


def read(name):
    return json.loads((here / name).read_text(encoding="utf-8"))


packages = read("bash-paired.json")["packages"]
assert set(packages) == {line.split()[0] for line, _ in suites["shared"]}
files = [("bash-paired.json", "bash", "shared")]
for shell in ("bash", "zsh", "fish"):
    files.append((f"next-{shell}.json", shell, "shared"))
    if shell != "fish":
        files.append((f"contexts-before-{shell}.json", shell, "contexts"))
    files.append((f"contexts-after-{shell}.json", shell, "contexts"))

for name, shell, suite in files:
    data = read(name)
    assert data.get("shell", "bash") == shell and data.get("suite", "shared") == suite
    assert data["peer"] == "PSCompletions 8.0.6" and data["peer_hash"] == trial["HASH"]
    assert data["peer_bridge"] == trial["BRIDGES"][shell] and data["packages"] == packages
    assert re.fullmatch("[a-f0-9]{64}", data["build"])
    if shell == "fish":
        assert data["shell_sha256"] == fish
        assert data["build"] == "45ea2d7e05645f2e351eeae73a3f31d16a0bcd44d4a31dc36ccb98c1d4696487"
    sessions = data["sessions"]
    assert [(s["language"], s["round"], s["tool"]) for s in sessions] == sequence
    for session in sessions:
        assert len(session["rows"]) == len(suites[suite])
        for row, (line, word) in zip(session["rows"], suites[suite]):
            check(row, line, word, suite)
    for tool in tools:
        rows = [row for s in sessions if s["tool"] == tool for row in s["rows"]]
        keys = [r["keys"] for r in rows if r["correct"]]
        print(name, tool, len(rows), "top3", sum(r["top3"] for r in rows),
              "correct", len(keys), "mean keys", f"{statistics.mean(keys):.2f}",
              "first", stats(rows, "first_ms"), "verified", stats(rows, "complete_ms"))
