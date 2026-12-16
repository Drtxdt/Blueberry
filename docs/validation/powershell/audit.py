"""Recalculate the visible-menu statistics from local synthetic observations."""

import json
import statistics
import sys
from pathlib import Path

if sys.flags.optimize:
    sys.exit("Verification requires assertions. Run without -O.")


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


here = Path(__file__).resolve().parent
folder = Path(sys.argv[1]) if len(sys.argv) > 1 else here / "observations"
tasks = load(here / "questions.json")
assert len(tasks) == 79
if not any(folder.glob("conpty-framed-*.json")):
    sys.exit("No observations found")
for shell, editor in [("51", "2.0.0"), ("7", "2.4.5")]:
    if not list(folder.glob(f"conpty-framed-{shell}-*.json")):
        continue
    for engine in ["next", "psc"]:
        rows = []
        identities = set()
        for order in [1, 2]:
            for lang in ["zh-CN", "en-US"]:
                path = folder / f"conpty-framed-{shell}-{order}-{lang}-{engine}.json"
                d = load(path)
                assert (
                    d["engine"] == engine
                    and d["editor"] == editor
                    and d["language"] == lang
                    and d["order"] == order
                )
                identities.add(json.dumps(d["hashes"], sort_keys=True))
                assert [
                    [x["line"], x["expected"], x["suite"]] for x in d["tests"]
                ] == tasks
                for x in d["tests"]:
                    rank = x["rank"]
                    assert rank is None or (1 <= rank <= x["visible"])
                    assert x["top3"] == (rank is not None and rank <= 3)
                    expected = x["line"].rsplit(" ", 1)[0] + " " + x["expected"]
                    actual = x["buffer"].rstrip(" ")
                    if x["suite"] == "cmdlet":
                        expected = expected.casefold()
                        actual = actual.casefold()
                    correct = actual == expected and (
                        rank is not None or not x["visible"] and x["line"] != expected
                    )
                    assert x["correct"] == correct
                    assert x["keys"] == (
                        rank + int(engine == "psc") if correct and rank else None
                    )
                    rows.append(x)
        assert len(identities) == 1
        print(
            shell,
            engine,
            len(rows),
            "correct",
            sum(x["correct"] for x in rows),
            "top3",
            sum(x["top3"] for x in rows),
            "keys",
            round(statistics.mean(x["keys"] for x in rows if x["keys"]), 2),
        )
        print("outside top three", sorted({x["line"] for x in rows if not x["top3"]}))
