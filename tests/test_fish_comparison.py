"""Offline checks for the manual and automatic Fish crossover diagnostics."""
import json
from pathlib import Path
import runpy
import unittest


ANALYSIS = runpy.run_path(str(Path(__file__).resolve().parents[1] / "scripts/analyze-fish-comparison.py"))


def report(mode="fish", sessions=1):
    def row():
        return {k: [1, 2, 3] for k in ("root", "git", "cargo", "js", "path", "fuzzy")}

    def session():
        return dict(warmup=row(), cycles=[row() for _ in range(10)])

    hashes = ["a" * 64, "b" * 64]
    return dict(mode=mode, sha256=hashes, fish="c" * 64, units="ms", complete=True,
                diagnostic_only=True, sessions_per_block=sessions, order="ABBABAAB",
                cols=["first", "full", "nav"],
                blocks=[dict(arm=k, executable=hashes["AB".index(k)],
                             sessions=[session() for _ in range(sessions)]) for k in "ABBABAAB"])


def encode(obj):
    return json.dumps(obj).encode()


class FishComparisonTests(unittest.TestCase):
    def test_pool_raw_samples_and_keep_first_cycle_separate(self):
        d = report()
        s = d["blocks"][0]["sessions"][0]
        s["warmup"]["git"] = [130, 135, 1]
        for i in (0, 6, 9):
            s["cycles"][i]["git"] = [9, 20, 8]
        s["cycles"][1]["git"] = [8, 21, 9]
        stats = ANALYSIS["analyze"](encode(d), "fish")
        git = stats["groups"]["A"]["git"]
        self.assertEqual(git["hot"]["n"], 40)
        self.assertEqual(git["warmup"]["n"], 4)
        self.assertEqual(git["warmup"]["first"]["p95"], 130)
        self.assertEqual(git["hot"]["first"], dict(p50=1, p95=9, over=3))
        self.assertEqual(git["hot"]["full"]["over"], 1)
        self.assertEqual(git["hot"]["nav"]["over"], 1)
        self.assertEqual(git["first_over_by_cycle"], [1, 0, 0, 0, 0, 0, 1, 0, 0, 1])
        self.assertEqual(stats["groups"]["B"]["git"]["hot"]["first"]["over"], 0)
        self.assertTrue(stats["diagnostic_only"])

    def test_reject_incomplete_and_swapped_blocks(self):
        for field, value in (("complete", False), ("diagnostic_only", 1),
                             ("order", "ABBAABBA"), ("sessions_per_block", True)):
            with self.subTest(field=field), self.assertRaises(ValueError):
                ANALYSIS["analyze"](encode(dict(report(), **{field: value})), "fish")
        for change in (lambda b: b.update(arm="A"), lambda b: b.update(executable="a"*64),
                       lambda b: b["sessions"][0]["cycles"].pop(),
                       lambda b: b["sessions"][0]["warmup"].pop("git")):
            d = report()
            change(d["blocks"][1])
            with self.assertRaises(ValueError):
                ANALYSIS["analyze"](encode(d), "fish")

    def test_no_unpaired_programs_or_clock_corruption(self):
        a = encode(report())
        pair = ANALYSIS["compare"](a, encode(report("fish-auto")))
        self.assertEqual(pair["automatic"]["mode"], "fish-auto")
        for other in (report(), report("fish-auto", 2), dict(report("fish-auto"), fish="f"*64),
                      dict(report("fish-auto"), sha256=["d"*64, "e"*64])):
            with self.assertRaises(ValueError):
                ANALYSIS["compare"](a, encode(other))
        for invalid in ([True, 1, 2], [2, 1, 0], [1, 2], [-1, 1, 1], [1, 2, float("nan")]):
            d = report()
            d["blocks"][3]["sessions"][0]["cycles"][9]["cargo"] = invalid
            with self.assertRaises(ValueError):
                ANALYSIS["analyze"](encode(d), "fish")
        with self.assertRaisesRegex(ValueError, "duplicate"):
            ANALYSIS["analyze"](b'{"complete":true,' + a[1:], "fish")


if __name__ == "__main__":
    unittest.main()
