"""Exercise the blind scoring contract with public examples only."""
import hashlib
import json
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch

BASE = Path(__file__).resolve().parents[1] / "docs" / "validation"
CHECK = runpy.run_path(str(BASE / "audit-holdout.py"))
OBSERVE = CHECK["observation"]


def example():
    task = dict(id=1, group="python", typed="python -m pip ins", suffix=" --help",
                scope="shared", timed=True, labels=["install"], buffers=["python -m pip install --help"])
    row = dict(id=1, typed=task["typed"], suffix=task["suffix"], labels=["show", "install"],
               after_input_ns=10, visible_ns=35, accept_ns=50, buffer=task["buffers"][0], buffer_ns=60)
    return task, row


class HoldoutScoringTests(unittest.TestCase):
    def test_configured_alias_and_hook_are_pinned_before_loading(self):
        check = CHECK["check_packages"]
        digest = CHECK["digest"]
        with tempfile.TemporaryDirectory() as tmp, patch.dict(check.__globals__, BASE=Path(tmp)):
            root = Path(tmp)
            hook = root / "completions/pip/hooks.lua"
            hook.parent.mkdir(parents=True)
            hook.write_bytes(b"return {}")
            settings = json.dumps(dict(config=dict(enable_native_completion=1, trigger_key="Tab"),
                                       alias=dict(pip=["pip", "pip3"]))).encode()
            (root / "settings.json").write_bytes(settings)
            raw = json.dumps(dict(version="8.0.6", settings=digest(settings), updates={"pip": "pinned"},
                                  files={"completions/pip/hooks.lua": digest(hook.read_bytes())})).encode()
            (root / "holdout-packages.json").write_bytes(raw)
            plan = dict(package_manifest=digest(raw), pair=["auto", "psc-tab"], setup="configured",
                        peer_version="8.0.6", settings=digest(settings),
                        mappings={"pip3": "pip"}, packages={"pip": "pinned"})
            self.assertEqual(check(root, plan), plan["packages"])
            for update in (dict(setup="fresh"), dict(mappings={"pip9": "pip"}),
                           dict(settings="0" * 64), dict(package_manifest="a" * 64), dict(packages={})):
                with self.assertRaises(ValueError):
                    check(root, dict(plan, **update))
            hook.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "files changed"):
                check(root, plan)

    def test_recompute_from_visible_labels_and_full_buffer(self):
        task, row = example()
        self.assertEqual(OBSERVE(task, "manual", row), dict(
            top3=1, correct=1, direct=0, input_visible=45, trigger_visible=35, trigger_buffer=60))
        for value in ("pip install --help", "python -m pip install", "python -m pip install  --help"):
            wrong = OBSERVE(task, "manual", dict(row, buffer=value))
            self.assertEqual(wrong["top3"], 1)
            self.assertEqual(wrong["correct"], 0)
            self.assertIsNone(wrong["trigger_buffer"])
        row["labels"] = ["one", "two", "three", "install"]
        self.assertEqual(OBSERVE(task, "manual", row)["top3"], 0)

    def test_only_declared_quoting_and_one_separator(self):
        task, _ = example()
        task.update(suffix="", buffers=["cd '中文 目录/'", r"cd 中文\ 目录/"])
        for text in task["buffers"]:
            self.assertTrue(CHECK["matches"](task, text + " "))
            self.assertFalse(CHECK["matches"](task, text + "  "))
        self.assertFalse(CHECK["matches"](task, "cd '中文 目录'"))

    def test_direct_insert_can_have_a_buffer_clock_but_no_menu(self):
        task, row = example()
        row.update(labels=[], visible_ns=None, accept_ns=None)
        direct = OBSERVE(task, "psc-tab", row)
        self.assertEqual((direct["top3"], direct["direct"], direct["trigger_buffer"]), (0, 1, 60))
        self.assertIsNone(direct["trigger_visible"])
        self.assertFalse(OBSERVE(task, "manual", row)["correct"])

    def test_invalid_clock_sequences(self):
        task, row = example()
        for mode, patch in (("manual", {"visible_ns": 51}), ("auto", {}), ("manual", {"visible_ns": True}),
                            ("psc-tab", {"labels": []}), ("manual", {"buffer_ns": 49})):
            with self.assertRaises(ValueError):
                OBSERVE(task, mode, dict(row, **patch))

    def test_timeout_keeps_the_miss_in_the_denominator(self):
        row = self.runs[1]["rows"][0]
        for patch in (dict(timed_out=1), dict(timed_out=True),
                      dict(visible_ns=CHECK["MENU_NS"] + 1, accept_ns=None, buffer_ns=2_000_000_000)):
            with self.assertRaises(ValueError):
                OBSERVE(example()[0], "psc-tab", dict(row, **patch))
        row.update(labels=[], visible_ns=None, accept_ns=None, timed_out=True, buffer_ns=2_000_000_000)
        rounds = self.audit()["results"]["zh-CN"]
        self.assertEqual([[r["groups"][mode]["timeouts"] for mode in ("manual", "psc-tab")] for r in rounds],
                         [[0, 1], [0, 0]])
        result = rounds[0]["groups"]["psc-tab"]
        self.assertEqual(result["timeouts"], 1)
        self.assertEqual(result["shared"]["timed"], 1)
        self.assertEqual(result["shared"]["correct"], 0)
        self.assertIsNone(result["shared"]["trigger_buffer"]["p95_ns"])

    def setUp(self):
        task, row = example()
        plan = dict(deck_sha256="a"*64, shell="zsh", editor="b"*64, blueberry="c"*64, peer="d"*64,
                    package="e"*64, pair=["manual", "psc-tab"], setup="configured", terminal="pty",
                    machine="local", cache="warm", peer_version="8.0.6",
                    tasks=[task, dict(id=2, group="ros", scope="unavailable", reason="fixture only")])
        self.registry = dict(decks=[dict(sha256=plan["deck_sha256"], count=2)], quota={"python": 1, "ros": 1})
        self.plan = json.dumps(plan).encode()
        self.expected = hashlib.sha256(self.plan).hexdigest()
        self.runs = [
            dict(language=lang, round=n, mode=mode, executable=plan["blueberry" if mode == "manual" else "peer"],
                 editor=plan["editor"], rows=[row.copy()])
            for lang in ("zh-CN", "en-US") for n in (1, 2)
            for mode in (plan["pair"] if n == 1 else reversed(plan["pair"]))
        ]

    def audit(self):
        return CHECK["audit"](self.plan, self.expected, dict(plan_sha256=self.expected, runs=self.runs), self.registry)

    def test_interruption_and_fixture_drift_are_not_successful_runs(self):
        report = dict(plan_sha256=self.expected, runs=self.runs, failed="TimeoutError")
        with self.assertRaisesRegex(ValueError, "Interrupted"):
            CHECK["audit"](self.plan, self.expected, report, self.registry)
        for key, value in (("fixture", "jammy-humble"), ("commit", "e"*40), ("packages", {"git": "a"*64}),
                           ("psreadline", "2.4.5"), ("relay", "1"*64)):
            raw = json.dumps({**json.loads(self.plan), key: value}).encode()
            signature = hashlib.sha256(raw).hexdigest()
            with self.assertRaisesRegex(ValueError, "Changed trial"):
                CHECK["audit"](raw, signature, dict(runs=self.runs, plan_sha256=signature), self.registry)

    def test_miss_remains_in_denominator(self):
        self.runs[0]["rows"][0].update(labels=[], visible_ns=None, accept_ns=None, buffer=None, buffer_ns=None)
        result = self.audit()
        self.assertEqual(result["scopes"], {"shared": 1, "unavailable": 1})
        trial = result["results"]["zh-CN"][0]
        self.assertEqual(trial["difference"]["accuracy"], "regression")
        self.assertFalse(trial["difference"]["faster_on_both_clocks"])
        stats = trial["groups"]["manual"]["shared"]
        self.assertEqual((stats["timed"], stats["all"], stats["trigger_visible"]["missing"]), (1, 1, 1))
        self.assertIsNone(stats["trigger_buffer"]["p95_ns"])
        self.assertEqual(result["results"]["en-US"][1]["difference"]["accuracy"], "perfect_tie")

    def test_repeatability_separates_languages_and_full_accuracy_ties(self):
        for run in self.runs:
            if run["mode"] == "psc-tab":
                run["rows"][0].update(visible_ns=36, buffer_ns=61)
        # A one-nanosecond improvement matters before rounding. The second
        # English trial has the opposite order and ties on the buffer clock.
        self.runs[6]["rows"][0].update(buffer_ns=60)
        result = self.audit()
        self.assertEqual(result["context"]["pair"], ["manual", "psc-tab"])
        zh, en = (result["repeatability"][lang] for lang in ("zh-CN", "en-US"))
        self.assertEqual(zh["status"], "supported")
        self.assertTrue(zh["both_rounds_accurate"] and zh["both_rounds_faster"])
        self.assertEqual(zh["accuracy_by_order"], ["perfect_tie"] * 2)
        self.assertFalse(zh["accuracy_lead_repeated"])
        self.assertEqual(en["status"], "unproven")
        self.assertFalse(en["both_rounds_faster"])
        self.assertFalse(en["missing_p95"])

    def test_a_direct_insertion_never_proves_a_speed_win(self):
        for run in self.runs:
            if run["mode"] == "psc-tab":
                run["rows"][0].update(labels=[], visible_ns=None, accept_ns=None, buffer_ns=70)
        for result in self.audit()["repeatability"].values():
            self.assertTrue(result["accuracy_lead_repeated"])
            self.assertTrue(result["missing_p95"])
            self.assertFalse(result["both_rounds_faster"])
            self.assertEqual(result["status"], "unproven")

    def test_faster_but_worse_top_three_in_one_order_is_unproven(self):
        for run in self.runs:
            if run["mode"] == "psc-tab":
                run["rows"][0].update(visible_ns=36, buffer_ns=61)
        self.runs[3]["rows"][0]["labels"] = ["one", "two", "three", "install"]
        result = self.audit()["repeatability"]["zh-CN"]
        self.assertEqual(result["accuracy_by_order"], ["perfect_tie", "regression"])
        self.assertFalse(result["both_rounds_accurate"])
        self.assertTrue(result["both_rounds_faster"])
        self.assertEqual(result["status"], "unproven")

    def test_no_shared_timing_tasks_never_prove_an_advantage(self):
        plan = json.loads(self.plan)
        plan["tasks"][0].update(scope="coverage", timed=False, reason="only one tool supports this")
        self.plan = json.dumps(plan).encode()
        self.expected = hashlib.sha256(self.plan).hexdigest()
        result = self.audit()
        self.assertEqual(result["repeatability"]["en-US"],
                         {"status": "unproven", "reason": "no_shared_timing_tasks"})
        self.assertEqual(result["results"]["en-US"][0]["groups"]["manual"]["applicable"]["correct"], 1)

    def test_reject_dropped_rows_wrong_order_and_changed_hashes(self):
        for patch in (dict(rows=[]), dict(round=2), dict(mode="psc-tab"), dict(executable="d"*64)):
            previous = self.runs[0]
            self.runs[0] = dict(previous, **patch)
            with self.assertRaises(ValueError):
                self.audit()
            self.runs[0] = previous
        self.plan += b" "
        with self.assertRaises(ValueError):
            self.audit()

    def test_reject_reclassified_or_unmodified_input(self):
        for patch in (dict(group="ros"), dict(scope="coverage"), dict(path="1"),
                      dict(buffers=["python -m pip ins --help"])):
            plan = json.loads(self.plan)
            plan["tasks"][0].update(patch)
            with self.assertRaises(ValueError):
                CHECK["validate"](plan, self.registry)


if __name__ == "__main__":
    unittest.main()
