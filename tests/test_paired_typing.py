"""Predeclared trial scoring. Counts and clocks must stand on their own."""
import json
from pathlib import Path
import runpy
import unittest

BASE = Path(__file__).resolve().parents[1]/"docs"/"validation"
SCORE = runpy.run_path(str(BASE/"score-typing.py"))


def group(top=20, accepted=20, visible=9000, filled=11000):
    row = dict(top3=top, correct=accepted, all=20, timed=19)
    for name, time in zip(SCORE["CLOCKS"], (visible+8, visible, filled)):
        row[name] = dict(p95_ns=time, missing=int(time is None))
    return row


class PairedScoringTests(unittest.TestCase):
    def test_do_not_round_times_or_trade_off_accuracy(self):
        delta = SCORE["difference"]
        a = delta(group(), group(visible=9001, filled=11001))
        self.assertTrue(a["faster_on_both_clocks"])
        self.assertEqual(a["accuracy"], "perfect_tie")
        self.assertFalse(delta(group(), group(visible=9001))["faster_on_both_clocks"])
        self.assertFalse(delta(group(), group(filled=None))["faster_on_both_clocks"])
        self.assertEqual(delta(group(19), group(20, 18))["accuracy"], "regression")
        self.assertEqual(delta(group(19), group(18))["accuracy"], "ahead")
        self.assertEqual(delta(group(19), group(19))["accuracy"], "unproven")

    def test_missing_trials_never_shorten_the_sample(self):
        calc = SCORE["AUDIT"]["percentiles"]
        self.assertIsNone(calc([1]*18+[None])["p95_ns"])
        self.assertEqual(calc([1]*18+[2, None])["p95_ns"], 2)
        with self.assertRaises(ValueError):
            SCORE["difference"](group(), dict(group(), timed=18))

    def test_published_comparisons_match_the_claim_for_each_round(self):
        for build, digest in (
            ("c446bc64", "350b0db29866d2511103df6dd727e42f043f2166c59dbbe89d480cda5a0120e3"),
            ("e6c0d89f", "54eb39aaa283faa242198c9c362b38a8f8b8d53572a75d533e979545cb0a6fc8"),
        ):
            with self.subTest(build=build):
                data = [json.loads((BASE/f"p7-{build}-{setup}.json").read_bytes(),
                                   object_pairs_hook=SCORE["unique"])
                        for setup in ("fresh", "configured")]
                trials = SCORE["score"](*data, digest)["comparisons"]
                self.assertEqual(len(trials), 12)
                for name, group_report in trials.items():
                    self.assertTrue(group_report["both_rounds_faster"], name)
                    for result in group_report["rounds"]:
                        self.assertEqual(result["accuracy"], "perfect_tie", name)

    def test_frozen_public_reports_and_reversed_rounds(self):
        a, b = [json.loads((BASE/f"p7-native-{setup}.json").read_bytes())
                for setup in ("fresh", "configured")]
        score = SCORE["score"]
        report = score(a, b, a["blueberry"])
        self.assertEqual(len(report["comparisons"]), 12)
        self.assertTrue(all(len(g["rounds"]) == 2 for g in report["comparisons"].values()))
        with self.assertRaises(ValueError):
            score(a, b, "0"*64)
        with self.assertRaises(ValueError):
            score(a, a, a["blueberry"])
        b["runs"][0]["round"] = True
        with self.assertRaises(ValueError):
            score(a, b, a["blueberry"])
        b["runs"][0]["round"] = 1
        b["runs"].pop()
        with self.assertRaises(ValueError):
            score(a, b, a["blueberry"])


if __name__ == "__main__":
    unittest.main()
