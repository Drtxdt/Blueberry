import json
from operator import setitem
import runpy
import tempfile
import unittest
from pathlib import Path
from unittest import mock


TOOL = runpy.run_path(str(Path(__file__).resolve().parents[1] / "scripts" / "compare-fish-echo.py"))
HASHES = {"A": "a" * 64, "B": "b" * 64, "fish": "c" * 64}


def report():
    runs = []
    for block, arm, mode in TOOL["schedule"]():
        first = block + (arm == "B") + (10 if mode == "fish" else 0)
        runs.append(dict(block=block, mode=mode, arm=arm, sha256=HASHES[arm], status="completed",
                         warmup=[["git", 4, [100, 200, 80]], ["cargo", 4, [50, 60, 20]]],
                         samples=[["git", 2, [first, first + 1, 1]], ["cargo", 1, [3, 5, 1]]]))
    return dict(schema=1, diagnostic_only=True, units="ms", sha256=HASHES.copy(), runs=runs,
                samples_per_scenario=1)


class FishBuildComparison(unittest.TestCase):
    def test_crossed_sessions_and_independent_clocks(self):
        data = report()
        self.assertEqual("".join(r["arm"] for r in data["runs"][::2]), "ABBABAAB")
        self.assertEqual([r["mode"] for r in data["runs"]], ["fish-auto", "fish", "fish", "fish-auto"] * 4)
        groups = TOOL["summarize"](data, HASHES)["results"]
        git = groups["fish-auto"]["git"]
        self.assertEqual(git["paired_first_p95_b_minus_a"], [2, 0, 0, 2])
        self.assertEqual(git["arms"]["B"]["first_candidate"], dict(n=4, median=5, p95=9))
        self.assertEqual(git["arms"]["B"]["first_over_8_ms"], 1)
        self.assertEqual(groups["fish"]["git"]["arms"]["A"]["first_candidate"]["p95"], 17)
        self.assertEqual(groups["fish-auto"]["cargo"]["arms"]["A"]["first_candidate"]["p95"], 3)

    def test_reject_invalid_sessions_and_clocks(self):
        changes = [
            lambda r: r["runs"].pop(),
            lambda r: r["runs"].reverse(),
            lambda r: r["runs"][0].update(status="incomplete"),
            lambda r: r["runs"][1].update(sha256=HASHES["B"]),
            lambda r: r["sha256"].update(fish="d" * 64),
            lambda r: r["runs"][3]["warmup"].pop(),
            lambda r: r["runs"][2]["samples"].reverse(),
            lambda r: setitem(r["runs"][4]["samples"][0], 1, None),
            lambda r: setitem(r["runs"][0]["samples"][1][2], 0, float("nan")),
            lambda r: setitem(r["runs"][0]["samples"][1][2], 2, -1),
            lambda r: setitem(r["runs"][0]["samples"][1][2], 1, 1),
        ]
        for i, change in enumerate(changes):
            with self.subTest(index=i):
                bad = report()
                change(bad)
                with self.assertRaises(ValueError):
                    TOOL["summarize"](bad, HASHES)

    def test_analyze_recomputes_and_binds_every_session(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            data = report()
            for item in data.pop("runs"):
                TOOL["save"](TOOL["session"](root, item["block"], item["mode"]), item)
            TOOL["save"](root / "plan.json", data)
            result = TOOL["analyze"](root, HASHES)
            self.assertEqual(len(result["files"]), 17)
            TOOL["save"](root / "summary.json", result)
            self.assertEqual(result, TOOL["analyze"](root, HASHES))
            # Even a changed warm-up outside the hot metrics invalidates the receipt.
            path = root / "1-fish.json"
            doc = json.loads(path.read_bytes())
            doc["warmup"][0][1] += 1
            path.write_text(json.dumps(doc), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "changed"):
                TOOL["analyze"](root, HASHES)

    def test_interrupted_session_keeps_only_finished_requests(self):
        terminal = mock.Mock()
        terminal.sample.side_effect = [None, None, None, RuntimeError("interrupted")]
        terminal.replay.return_value = iter([["git", 1, [1, 2, 1]], ["cargo", 1, [2, 3, 1]]] * 2)
        probe = {"SCENARIOS": ("git", "cargo"), "BENCH": {"fixture": mock.Mock()},
                 "RecordingTerminal": mock.Mock(return_value=terminal)}
        with tempfile.TemporaryDirectory() as name, mock.patch.object(runpy, "run_path", return_value=probe):
            root = Path(name)
            paths = {k: root / k for k in HASHES}
            for key, path in paths.items():
                path.write_bytes(key.encode())
            out = root / "comparison"
            with self.assertRaisesRegex(RuntimeError, "interrupted"):
                TOOL["collect"](paths, 1, {}, out)
            terminal.close.assert_called_once()
            run = json.loads((out / "1-fish-auto.json").read_bytes())
            self.assertEqual(run["status"], "incomplete")
            self.assertEqual(len(run["warmup"]), 2)
            self.assertEqual(len(run["samples"]), 1)
            self.assertFalse((out / "summary.json").exists())
            with self.assertRaises(FileExistsError):
                TOOL["collect"](paths, 1, {}, out)
            with self.assertRaises(FileNotFoundError):
                TOOL["analyze"](out, {})


if __name__ == "__main__":
    unittest.main()
