"""Check anonymization, denominator and retry handling with made-up inputs."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

SERIES = runpy.run_path(str(Path(__file__).resolve().parents[1] / "docs/validation/summarize-holdout.py"))
digest = SERIES["digest"]


def put(path, data):
    raw = json.dumps(data).encode()
    path.write_bytes(raw)
    return digest(raw)


class SeriesTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        reviews = self.root / "reviews"
        reviews.mkdir()
        self.deck = json.dumps([{"group": "python"}, {"group": "ros"}]).encode()
        self.registry = dict(decks=[dict(sha256=digest(self.deck), count=2)], quota={"python": 1, "ros": 1})
        task = dict(id=1, group="python", scope="shared", timed=True, typed="pip secret-p", suffix="",
                    labels=["secret-package"], buffers=["pip secret-package"])
        self.plan = dict(deck_sha256=digest(self.deck), shell="fish", terminal="pty", peer_version="8.0.6",
                         machine="private-computer", setup="configured", cache="warm", pair=["manual", "psc-tab"],
                         package="a"*64, blueberry="b"*64, peer="c"*64, editor="d"*64,
                         tasks=[task, dict(id=2, group="ros", scope="unavailable", reason="missing SDK")])
        self.register()
        row = dict(id=1, typed=task["typed"], suffix="", labels=task["labels"], buffer=task["buffers"][0],
                   after_input_ns=10, visible_ns=35, accept_ns=50, buffer_ns=60)
        self.runs = [
            dict(language=lang, round=n, mode=mode, editor=self.plan["editor"], rows=[row.copy()],
                 executable=self.plan["blueberry" if mode == "manual" else "peer"])
            for lang in ("zh-CN", "en-US") for n in (1, 2)
            for mode in (self.plan["pair"] if n == 1 else reversed(self.plan["pair"]))
        ]

    def register(self):
        reviews = self.root / "reviews"
        self.signature = put(reviews / "fake.json", self.plan)
        self.index = put(reviews / "index.json", dict(order=["fake"], plans=dict(fake=self.signature)))

    def summary(self):
        return SERIES["summarize"](self.root, self.deck, self.index, self.registry)

    def record(self, n=1, interrupt=False):
        path = self.root / f"trial-{n:02}" / "fake"
        path.mkdir(parents=True)
        data = dict(plan_sha256=self.signature, runs=self.runs[:2] if interrupt else self.runs)
        if interrupt:
            data.update(failed="late buffer")
        receipt = dict(plan_digest=self.signature, position=1, exit_code=int(interrupt),
                       observations_hash=put(path / "observations.json", data),
                       counts=[1]*len(data["runs"]))
        if n > 1:
            receipt["collector"] = put(self.root / f"collector-v{n}.json", dict(registry=self.index))
        put(path / "status.json", receipt)
        return path

    def test_anonymous_rounds_rescored_in_order_and_interruption_retained(self):
        self.record(interrupt=True)
        path = self.record(2)
        put(path / "score.json", {"invalid": True})
        result = self.summary()
        self.assertEqual((result["completed"], result["completed_edits"], result["interrupted"]), (1, 8, 1))
        first, second = result["comparisons"][0]["attempts"]
        self.assertEqual(first["counts"], [1, 1])
        self.assertEqual([r["mode"] for r in second["rounds"]], [r["mode"] for r in self.runs])
        self.assertEqual(second["differences"]["en-US"][1]["accuracy"], "perfect_tie")
        self.assertNotIn("secret", json.dumps(result))
        self.assertNotIn("private", json.dumps(result))

    def test_pending_and_interrupted_never_count(self):
        self.record(interrupt=True)
        (self.root / "trial-02/fake").mkdir(parents=True)
        result = self.summary()
        self.assertEqual((result["completed"], result["completed_edits"], result["total_edits"]), (0, 0, 8))
        self.assertEqual(result["interrupted"], 1)

    def test_no_retry_after_success(self):
        self.record()
        self.record(2)
        with self.assertRaisesRegex(ValueError, "finished"):
            self.summary()

    def test_replaced_observations_or_collector_receipts(self):
        path = self.record(2)
        raw = (path / "observations.json").read_bytes()
        (path / "observations.json").write_bytes(raw + b" ")
        with self.assertRaisesRegex(ValueError, "Observation bytes"):
            self.summary()
        (path / "observations.json").write_bytes(raw)
        put(self.root / "collector-v2.json", dict(registry="a"*64))
        with self.assertRaisesRegex(ValueError, "collector"):
            self.summary()

    def test_swapped_tool_order(self):
        self.runs[2], self.runs[3] = self.runs[3], self.runs[2]
        self.record()
        with self.assertRaisesRegex(ValueError, "order"):
            self.summary()

    def test_changed_group_order_even_with_same_quota(self):
        a, b = self.plan["tasks"]
        a["group"], b["group"] = b["group"], a["group"]
        self.register()
        with self.assertRaisesRegex(ValueError, "group order"):
            self.summary()
