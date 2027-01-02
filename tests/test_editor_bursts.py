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
    def test_session_probes_are_separate_and_bound_to_the_exact_hot_batch(self):
        def sample(n):
            return dict(input_qpc=n, menu_arrival_qpc=n + 1, complete_candidate_menu=4.0)

        hot = [sample(100 + i * 10) for i in range(11)]
        group = dict(observations=hot, first_query=dict(samples=[4.0, 4.0]))
        scenario = dict(name="git", cache_miss=group, cache_hit=group)
        report = dict(scenarios=[scenario])
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for session, offset in enumerate((0, 10)):
                pair = root / "git" / f"pair-{session}"
                pair.mkdir(parents=True)
                observations = [sample(10 + session), sample(30 + session), *hot[offset:offset+10]]
                records = [dict(sample=i, complete=True, observation=row)
                           for i, row in enumerate(observations, -2)]
                for label in ("miss", "hit"):
                    obs = pair / f"observations-{label}-{session}.jsonl"
                    obs.write_text("\n".join(map(json.dumps, records)), encoding="utf-8")
                    events = edit(session + 1, 3, 10 + session)
                    (root / f"git-{label}-{session}.jsonl").write_text(
                        "\n".join(map(json.dumps, events)), encoding="utf-8")
            analyze = TRACE["analyze"]
            normal = analyze(report, root, 1000)
            self.assertEqual([row["sample"] for row in normal], list(range(11)) * 2)
            self.assertTrue(all("phase" not in row for row in normal))
            setup = analyze(report, root, 1000, session_data=root)
            self.assertEqual([(row["session"], row["phase"], row["sample"]) for row in setup],
                             [(0, "initial", -2), (0, "control", -1),
                              (1, "initial", -2), (1, "control", -1)] * 2)
            self.assertEqual([row["input_qpc"] for row in setup], [10, 30, 11, 31] * 2)
            for broken in (records[1:], records[::-1],
                           [dict(records[0], complete=False), *records[1:]],
                           [dict(records[0], observation=sample(80)), *records[1:]],
                           [*records[:2], dict(records[2], observation=sample(300))]):
                obs.write_text("\n".join(map(json.dumps, broken)), encoding="utf-8")
                with self.assertRaises(ValueError):
                    analyze(report, root, 1000, session_data=root)

    def test_navigation_clocks_require_the_arrow_frame_after_the_setup_query(self):
        def point(name, time, frame=11, rev=18):
            return dict(event=name, revision=rev, frame_id=frame, qpc=time)

        def clocks(setup_arrival=2000, input=2100, sent=2650, arrival=3400):
            return dict(setup_arrival=setup_arrival, input=input, sent=sent, arrival=arrival)

        def collect(events, timer=None):
            sample = dict(menu_arrival_qpc=1000, navigation_qpc=timer if timer is not None else clocks())
            return TRACE["navigation_spans"](events, sample, 1000000)

        points = [
            point("editor_confirmed", 1200, None, 17),
            point("direct_frame_ready", 1400, 10, 17),
            point("editor_refresh_enter", 1800, 10, 17),
            point("editor_menu_written", 2150, 10, 17),
            point("editor_frame_received", 2450),
            point("editor_refresh_enter", 2700),
            point("editor_menu_written", 3500),
            point("editor_frame_received", 1650, 10, 17),
        ]
        spans = collect(points)
        self.assertEqual(spans, {
            "input__editor_frame_received": 0.35,
            "editor_frame_received__editor_refresh_enter": 0.25,
            "editor_refresh_enter__arrival": 0.7,
            "input__sent": 0.55,
            "sent__editor_frame_received": -0.2,
            "editor_menu_written__arrival": -0.1,
        })
        self.assertEqual(collect(list(reversed(points))), spans)
        self.assertEqual(collect(points + [point("editor_refresh_enter", 3410, 12, 19)]), spans)
        self.assertIsNone(TRACE["navigation_spans"](points, {"menu_arrival_qpc": 1000}, 1000000))
        for i in range(len(points)):
            self.assertIsNone(collect(points[:i] + points[i+1:]))
        for i in range(len(points)):
            self.assertIsNone(collect(points + [points[i]]))
        for key in clocks():
            for value in [True, -1, "3", 12.0, None]:
                self.assertIsNone(collect(points, dict(clocks(), **{key: value})))
        for field, value in (("setup_arrival", 2200), ("input", 1900), ("sent", 2099), ("arrival", 2210)):
            self.assertIsNone(collect(points, dict(clocks(), **{field: value})))
        for i, key, value in [(4, "qpc", 2099), (4, "qpc", 2701), (5, "qpc", 3401),
                              (6, "qpc", 2699), (6, "qpc", 4401), (4, "frame_id", 10),
                              (5, "frame_id", 12), (6, "revision", 19), (6, "frame_id", True),
                              (7, "qpc", 1300), (7, "qpc", 1900), (3, "qpc", 2850)]:
            events = [dict(e) for e in points]
            events[i][key] = value
            self.assertIsNone(collect(events))
        for event in ("editor_confirmed", "direct_frame_ready", "direct_stale_navigation", "editor_edit_applied"):
            self.assertIsNone(collect(points + [point(event, 2400)]))
        self.assertIsNone(collect(points + [point("editor_refresh_enter", 2750, 9, 16)]))
        self.assertIsNone(collect(points + [point("editor_confirmed", 2600, None, 19)]))

    def test_process_counts_only_compare_adjacent_unambiguous_revisions_in_one_trace(self):
        def gc(rev, count):
            return dict(event="editor_gen0_collections", revision=rev, count=count)

        sample = dict(input_qpc=1000, menu_arrival_qpc=4000)
        observations = dict(observations=[sample])
        scenario = dict(name="git", cache_miss=observations, cache_hit=observations)
        menu = edit(4, 2, 2000) + [dict(event="editor_menu_written", revision=4, frame_id=3, qpc=3000)]
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            miss = menu + [gc(3, 0), gc(4, 2), gc(5, 8)]
            (root / "git-miss-0.jsonl").write_text("\n".join(map(json.dumps, miss)), encoding="utf-8")
            for extra in [[], [gc(4, 3)], [gc(2, 1), gc(4, 4)], [gc(3, 5), gc(4, 4)],
                          [gc(3, 1), gc(4, 2), gc(4, 2)], [gc(3, False), gc(4, 2)]]:
                (root / "git-hit-0.jsonl").write_text("\n".join(map(json.dumps, menu + extra)), encoding="utf-8")
                first, second = TRACE["analyze"](dict(scenarios=[scenario]), root, 1_000_000)
                self.assertEqual(first["gen0_collections"], 2)
                self.assertEqual(first["gen0_since_previous_revision"], 2)
                self.assertNotIn("gen0_since_previous_revision", second)
                self.assertEqual(first["spans_ms"], second["spans_ms"])

    def test_optional_layout_spans_partition_confirmation_to_frame(self):
        stages = dict(editor_confirmed=1000, direct_layout_start=1500, direct_layout_end=2100,
                      direct_query_dispatch=2600, direct_frame_ready=3500)
        split = TRACE["dispatch_spans"]
        detail = split(stages, 1_000_000)
        self.assertEqual(detail["direct_layout_start__direct_layout_end"], 0.6)
        self.assertAlmostEqual(sum(detail.values()), 2.5)
        self.assertIsNone(split(dict(stages, direct_layout_end=1300), 1_000_000))
        self.assertIsNone(split(dict(stages, direct_query_dispatch=3501), 1_000_000))
        del stages["direct_layout_start"]
        self.assertIsNone(split(stages, 1_000_000))

    def test_candidate_delivery_uses_one_request_and_one_frame(self):
        points = [
            dict(event=name, revision=8, frame_id=frame, qpc=clock)
            for name, frame, clock in (
                ("editor_confirmed", None, 1100), ("direct_layout_start", None, 1200),
                ("direct_layout_end", None, 1300), ("direct_query_dispatch", None, 1400),
                ("direct_frame_ready", 12, 1800), ("direct_frame_sent", 12, 2000),
                ("editor_frame_received", 12, 1950),
            )
        ]

        def split(rows):
            return TRACE["delivery_spans"](rows, 8, 12, 1_000_000)

        # The pipe reader can finish before the writer records its return.
        other = [dict(points[1], revision=7), dict(points[5], frame_id=11)]
        parts = split(points + other)
        self.assertEqual(parts["direct_query_dispatch__direct_frame_ready"], .4)
        self.assertEqual(parts["direct_frame_ready__direct_frame_sent"], .2)
        self.assertEqual(parts["direct_frame_sent__editor_frame_received"], -.05)
        self.assertAlmostEqual(sum(parts.values()), .85)
        for i, point in enumerate(points):
            rest = points[:i] + points[i+1:]
            self.assertIsNone(split(rest + other))
            self.assertIsNone(split(points + [point]))
            self.assertIsNone(split(rest + [dict(point, qpc=True)]))
        for i in (3, 5, 6):
            bad = points.copy()
            bad[i] = dict(points[i], qpc=1210)
            self.assertIsNone(split(bad))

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

    def test_invalid_and_conflicting_lengths_are_unknown(self):
        count = TRACE["nonempty_revisions"]
        for value in (None, -1, 0.0, True, "1"):
            rows = edit(1, value, 1)
            self.assertIsNone(count(rows, 1, 5))
            self.assertIsNone(count(rows + edit(1, 1, 1), 1, 5))
        rows = edit(1, 0, 1)
        del rows[1]["count"]
        self.assertIsNone(count(rows, 1, 5))
        self.assertIsNone(count(edit(1, 0, 1) + edit(1, 2, 1), 1, 5))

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

    def test_first_candidate_clock_is_independent_of_the_complete_frame(self):
        def point(event, qpc, frame=3, rev=1):
            return dict(event=event, revision=rev, frame_id=frame, qpc=qpc)

        basic = edit(1, 4, 1600) + [
            point("direct_frame_ready", 2000),
            point("editor_frame_received", 2100),
            point("editor_refresh_enter", 2200),
        ]

        def collect(points, stamp):
            old = dict(input_qpc=1000, menu_arrival_qpc=4000)
            new = dict(old, first_candidate_arrival_qpc=stamp)
            scenario = dict(name="git", cache_miss=dict(observations=[old]),
                            cache_hit=dict(observations=[new]))
            with tempfile.TemporaryDirectory() as folder:
                root = Path(folder)
                for cache in ("hit", "miss"):
                    (root / f"git-{cache}-0.jsonl").write_text(
                        "\n".join(map(json.dumps, points)), encoding="utf-8")
                legacy, current = TRACE["analyze"](dict(scenarios=[scenario]), root, 1_000_000)
            self.assertNotIn("first_candidate_spans_ms", legacy)
            self.assertEqual(legacy["spans_ms"], current["spans_ms"])
            return current.get("first_candidate_spans_ms")

        for written in (2300, 4020):
            points = basic + [point("editor_menu_written", written)]
            for arrival in (2400, 4000):
                detail = collect(points, arrival)
                self.assertAlmostEqual(sum(detail.values()), (arrival - 1000) / 1000)
                self.assertEqual(detail["editor_refresh_enter__first_candidate_arrival"],
                                 (arrival - 2200) / 1000)
        for arrival in (None, "2400", True, 900, 2100, 4100):
            self.assertIsNone(collect(points, arrival))
        for missing in (2, 3, 4):
            self.assertIsNone(collect(points[:missing] + points[missing+1:], 2400))
        bad = points.copy()
        bad[3] = point("editor_frame_received", 1900)
        self.assertIsNone(collect(bad, 2400))
        for extra in (points[:1], points[2:3], points[3:4], points[4:5], points[5:],
                      [point("editor_refresh_enter", 1850, 2)],
                      [point("editor_menu_written", 2100, 2, 0)],
                      [point("editor_confirmed", 1600, None, 8)]):
            self.assertIsNone(collect(points + extra, 2400))

        clear = edit(0, 0, 1100) + [
            point("editor_frame_received", 1200, None, 0),
            point("editor_refresh_enter", 1300, None, 0),
        ]
        # Keep both arrival clocks and every millisecond before confirmation.
        self.assertEqual(collect(clear + points, 2400), collect(points, 2400))
        self.assertAlmostEqual(collect(clear + points, 2400)["input__editor_confirmed"], 0.6)
        for idx in (0, 1, 2):
            self.assertIsNone(collect(clear[:idx] + clear[idx+1:] + points, 2400))
        for duplicate in clear:
            self.assertIsNone(collect(clear + [duplicate] + points, 2400))
        for field in (1, False, None):
            self.assertIsNone(collect(edit(0, field, 1100) + clear[2:] + points, 2400))
        for extra in ("direct_frame_ready", "editor_menu_written", "editor_edit_applied"):
            self.assertIsNone(collect(clear + [point(extra, 1400, 2, 0)] + points, 2400))
        for idx, field, value in ((2, "frame_id", 2), (3, "frame_id", 2), (0, "qpc", 1250),
                                  (3, "qpc", 1700), (2, "qpc", 1400)):
            prior = [dict(p) for p in clear]
            prior[idx][field] = value
            self.assertIsNone(collect(prior + points, 2400))
        self.assertIsNone(collect([dict(e, revision=-1) for e in clear] + points, 2400))
        self.assertIsNone(collect(clear + points[:1] + points[2:], 2400))
        self.assertIsNone(collect(clear + points + points[1:2], 2400))
        self.assertIsNone(collect(clear + edit(1, 0, 1600) + points[2:], 2400))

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

    def test_sender_clock_keeps_overlap_and_preserves_original_interval(self):
        sample = dict(input_qpc=1000, menu_arrival_qpc=4000)
        current = dict(sample, input_sent_qpc=2300)
        scenario = dict(name="git", cache_miss=dict(observations=[sample]),
                        cache_hit=dict(observations=[current]))
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            points = edit(1, 4, 3000) + [
                dict(event="editor_key_received", revision=1, frame_id=None, qpc=2100),
                dict(event="editor_group_first_key", revision=1, frame_id=None, qpc=1500),
                dict(event="editor_first_decoded", revision=1, frame_id=None, qpc=1200),
                dict(event="editor_read_drained", revision=1, frame_id=None, qpc=1400),
                dict(event="editor_menu_written", revision=1, frame_id=3, qpc=3900),
            ]
            for mode in ("hit", "miss"):
                (root / f"git-{mode}-0.jsonl").write_text("\n".join(map(json.dumps, points)), encoding="utf-8")
            old, new = TRACE["analyze"](dict(scenarios=[scenario]), root, 1_000_000)
        self.assertNotIn("input__input_sent", old["native_spans_ms"])
        self.assertEqual(old["spans_ms"], new["spans_ms"])
        spans = new["native_spans_ms"]
        self.assertEqual(spans["input__editor_key_received"], 1.1)
        self.assertEqual(spans["input__input_sent"], 1.3)
        self.assertEqual(spans["input_sent__editor_key_received"], -0.2)
        self.assertEqual(spans["input_sent__editor_group_first_key"], -0.8)
        self.assertEqual(spans["editor_group_first_key__editor_key_received"], 0.6)
        self.assertEqual(spans["input_sent__editor_first_decoded"], -1.1)
        self.assertEqual(spans["editor_first_decoded__editor_read_drained"], 0.2)
        self.assertEqual(spans["editor_read_drained__editor_group_first_key"], 0.1)

    def test_confirmation_needs_one_ordered_read_from_the_same_revision(self):
        keys = ("first_decoded", "read_drained", "group_first_key", "key_received",
                "native_dispatch", "native_complete", "confirmed")
        events = [dict(event="editor_" + key, frame_id=None, revision=4, qpc=1010 + step * 10)
                  for step, key in enumerate(keys)]

        def split(points, sent=1025):
            return TRACE["confirmation_spans"](points, 4, 1000, sent, 1_000_000)

        spans = split([dict(events[0], revision=3), *reversed(events)])
        self.assertEqual(len(spans), 8)
        self.assertEqual(spans["input_sent__editor_first_decoded"], -.015)
        self.assertAlmostEqual(sum(spans.values()), .07)
        for sent in (None, True, 999, 1025.0):
            self.assertIsNone(split(events, sent))
        for index, point in enumerate(events):
            with self.subTest(key=keys[index]):
                self.assertIsNone(split(events + [point]))
                self.assertIsNone(split(events[:index] + events[index + 1:]))
                for change in (dict(frame_id=1), dict(revision=5), dict(qpc=False),
                               dict(qpc=999), dict(qpc=point["qpc"] - 11)):
                    self.assertIsNone(split(events[:index] + [dict(point, **change)] + events[index + 1:]))
        same_tick = [dict(e, qpc=1000) for e in events]
        self.assertEqual(sum(split(same_tick, 1000).values()), 0)

    def test_reader_clocks_require_both_unique_ticks_from_the_current_read(self):
        def tick(name, stamp, rev=1, frame=None):
            return dict(event="editor_" + name, qpc=stamp, revision=rev, frame_id=frame)

        def split(*points):
            return TRACE["reader_spans"](points, 1, 1000, 1300, 1700, 1_000_000)

        decoded, drained = tick("first_decoded", 1100), tick("read_drained", 1500)
        self.assertEqual(split(decoded, drained, tick("read_drained", 1501, 2)), {
            "input_sent__editor_first_decoded": -0.2,
            "editor_first_decoded__editor_read_drained": 0.4,
            "editor_read_drained__editor_group_first_key": 0.2,
        })
        for points in ((), (decoded,), (drained,), (decoded, drained, drained),
                       (decoded, tick("read_drained", 1500, 2)),
                       (decoded, tick("read_drained", 1500, frame=3)),
                       (tick("first_decoded", 999), drained),
                       (tick("first_decoded", 1501), drained),
                       (decoded, tick("read_drained", 1701)),
                       (decoded, tick("read_drained", "not a tick"))):
            self.assertEqual(split(*points), {})

    def test_group_clock_does_not_cross_inputs_or_follow_last_key(self):
        sample = dict(input_qpc=1000, input_sent_qpc=1200, menu_arrival_qpc=4000)
        scenario = dict(name="git", cache_miss=dict(observations=[sample]),
                        cache_hit=dict(observations=[sample]))
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for mode, tick in (("hit", 900), ("miss", 2101)):
                points = edit(1, 4, 3000) + [
                    dict(event="editor_key_received", revision=1, frame_id=None, qpc=2100),
                    dict(event="editor_group_first_key", revision=1, frame_id=None, qpc=tick),
                    dict(event="editor_menu_written", revision=1, frame_id=3, qpc=3900),
                ]
                (root / f"git-{mode}-0.jsonl").write_text("\n".join(map(json.dumps, points)), encoding="utf-8")
            rows = TRACE["analyze"](dict(scenarios=[scenario]), root, 1_000_000)
        for row in rows:
            self.assertEqual(row["native_spans_ms"]["input_sent__editor_key_received"], 0.9)
            self.assertNotIn("editor_group_first_key__editor_key_received", row["native_spans_ms"])


if __name__ == "__main__":
    unittest.main()
