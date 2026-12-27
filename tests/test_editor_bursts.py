"""Offline checks for the diagnostic trace correlator."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

TRACE = runpy.run_path(str(Path(__file__).resolve().parents[1] / "scripts/analyze-editor-trace.py"))


def edit(revision, length, stamp):
    return [
        dict(event="editor_confirmed", revision=revision, qpc=stamp, frame_id=None),
        dict(event="direct_confirmed_query_send", revision=revision, count=length),
    ]


class EditorTraceTests(unittest.TestCase):
    def test_excludes_prior_edit_and_empty_reset_and_deduplicates(self):
        rows = edit(1, 7, 10) + edit(2, 0, 14) + edit(3, 4, 18) + edit(4, 9, 22) + edit(5, 2, 24)
        rows += edit(4, 9, 22)
        self.assertEqual(TRACE["nonempty_revisions"](rows, 14, 22), 2)
        self.assertEqual(TRACE["nonempty_revisions"](rows, 14, 18), 1)
        self.assertEqual(TRACE["nonempty_revisions"](rows, 13, 15), 0)

    def test_incomplete_witness_is_unknown(self):
        self.assertIsNone(TRACE["nonempty_revisions"]([], 1, 5))
        rows = edit(1, 1, 1) + edit(2, 9, 3)[:1]
        self.assertIsNone(TRACE["nonempty_revisions"](rows, 1, 5))

    def test_excludes_next_key_and_later_refresh_inside_write_tolerance(self):
        points = [
            dict(event="editor_confirmed", revision=7, frame_id=None, qpc=2000),
            dict(event="editor_refresh_enter", revision=7, frame_id=12, qpc=3900),
            dict(event="editor_menu_written", revision=7, frame_id=12, qpc=4020),
            dict(event="editor_refresh_enter", revision=7, frame_id=13, qpc=4050),
            dict(event="editor_menu_written", revision=7, frame_id=13, qpc=4130),
            dict(event="editor_confirmed", revision=8, frame_id=None, qpc=4200),
            dict(event="editor_menu_written", revision=8, frame_id=14, qpc=4700),
        ]
        self.assertEqual(TRACE["menu_write"](points, 1000, 4000, 1_000_000), points[2])
        self.assertIsNone(TRACE["menu_write"](points, 2100, 4000, 1_000_000))
        self.assertIsNone(TRACE["menu_write"](points[:-1], 1000, 4400, 1_000_000))

    def test_late_or_missing_candidate_write_never_uses_loading_row(self):
        points = [
            dict(event="editor_confirmed", revision=7, frame_id=None, qpc=2000),
            dict(event="editor_refresh_enter", revision=7, frame_id=12, qpc=2300),
            dict(event="editor_menu_written", revision=7, frame_id=12, qpc=2700),
            dict(event="editor_refresh_enter", revision=7, frame_id=13, qpc=3300),
        ]
        correlate = TRACE["menu_write"]
        self.assertIsNone(correlate(points, 1000, 4000, 1_000_000))
        for stamp in (3299, 5001):
            write = dict(event="editor_menu_written", revision=7, frame_id=13, qpc=stamp)
            self.assertIsNone(correlate(points + [write], 1000, 4000, 1_000_000))
        write = dict(event="editor_menu_written", revision=7, frame_id=13, qpc=5000)
        self.assertEqual(correlate([write, *points], 1000, 4000, 1_000_000), write)

    def test_independent_snapshots_and_signed_arrival(self):
        sample = dict(input_qpc=1000, menu_arrival_qpc=4000)
        scenario = dict(name="git", cache_miss=dict(observations=[sample]),
                        cache_hit=dict(observations=[sample]))
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for mode in ("hit", "miss"):
                events = edit(1, 2, 2000)
                if mode == "hit":
                    events += edit(2, 4, 3000)
                    events.append(dict(event="editor_menu_written", qpc=4200, revision=2, frame_id=8))
                (root / f"git-{mode}-0.jsonl").write_text("\n".join(map(json.dumps, events)), encoding="utf-8")
            miss, hit = TRACE["analyze"](dict(scenarios=[scenario]), root, 1_000_000)
        self.assertEqual((miss["nonempty_revisions"], hit["nonempty_revisions"]), (1, 2))
        self.assertIn("correlation_error", miss)
        self.assertEqual(hit["spans_ms"]["editor_menu_written__vt_arrival"], -0.2)


if __name__ == "__main__":
    unittest.main()
