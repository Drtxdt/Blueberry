"""The Fish profiler must preserve session boundaries without exporting source."""
from pathlib import Path
import runpy
import sys
import tempfile
import unittest


@unittest.skipUnless(sys.platform == "linux", "Fish diagnostics require a Linux PTY")
class DispatchProfileTests(unittest.TestCase):
    def setUp(self):
        script = Path(__file__).resolve().parents[1] / "scripts/diagnose-fish-f6.py"
        module = runpy.run_path(str(script))
        self.intervals = module["profile_intervals"]
        self.loads = module["GitLoad"]
        self.dispatch = module["dispatch_by_session"]
        self.order = list(module["BENCH"]["TASKS"])

    def test_stalls_keep_warmups_and_session_boundaries(self):
        def session(warmup, *hot):
            return {"warmup": {"key": warmup},
                    "samples": [{"key": v} for v in (*hot, *([1] * (10 - len(hot))))]}

        rows = [session(8, 8), session(42), session(1, 32), session(26, 9), session(1, 9, 11)]
        self.assertEqual(self.dispatch(rows), {
            "sessions": 5, "warmup_over_8_ms": 2, "hot_over_8_ms": 4,
            "sessions_over_8_ms": 4, "sessions_with_repeated_delays": 2,
        })

    def test_short_sessions_or_invalid_clocks_do_not_count_as_fast(self):
        with self.assertRaises(ValueError):
            self.dispatch([])
        for delay in (-1, float("nan"), float("inf"), True):
            with self.assertRaises(ValueError):
                self.dispatch([{"warmup": {"key": 1}, "samples": [{"key": delay}] * 10}])
        with self.assertRaises(ValueError):
            self.dispatch([{"warmup": {"key": 1}, "samples": [{"key": 1}] * 9}])

    def test_only_the_interval_preceding_each_git_menu_counts(self):
        rows = ["Time\tSum\tCommand\n"]
        for cycle in (0, 1, 2):
            for task in self.order:
                rows.extend(["4\t10\t-> complete -c synthetic -a item\n"] *
                            (cycle if task == "git" else 5))
                rows.extend(["5\t5\t-> echo complete -c ignored\n",
                             "5\t5\t> __blueberry_edit menu\n"])
        self.assertEqual(self.intervals(rows, 3), [
            dict(preceding_complete_calls=n, preceding_complete_self_us=4 * n) for n in (0, 1, 2)
        ])

    def test_native_control_requires_its_own_marker(self):
        rows = []
        for kind in self.order:
            if kind == "git":
                rows.append("4\t10\t-> complete -c git -a known\n")
            rows.append("5\t5\t> __fish_f6_probe\n")
        self.assertEqual(self.intervals(rows, 1, native=True),
                         [dict(preceding_complete_calls=1, preceding_complete_self_us=4)])
        with self.assertRaises(RuntimeError):
            self.intervals(rows, 1)

    def test_partial_or_extra_menus_invalidate_the_profile(self):
        for delta in (-1, 1):
            rows = ["9\t10\t> __blueberry_edit menu\n"] * (len(self.order) + delta)
            with self.assertRaises(RuntimeError):
                self.intervals(rows, 1)

    def test_embedded_load_windows_count_only_complete_markers_and_export_no_debug_text(self):
        with tempfile.TemporaryDirectory() as directory:
            probe = self.loads(Path(directory) / "profile")
            event = probe.marker
            with probe.log.open("wb", buffering=0) as log:
                for chunk in (event, event + b"private", b"", b"other", event[:-1], event[-1:]):
                    log.write(chunk)
                    probe.mark()
                log.write(event)
            rows = [{}, {}]
            self.assertEqual(probe.attach(rows), 4)
            self.assertEqual(rows, [dict(git_load_before_f6=1, git_load_until_binding=0),
                                    dict(git_load_before_f6=0, git_load_until_binding=1)])
            self.assertFalse(probe.log.exists())

    def test_missing_or_reordered_offsets_do_not_count_as_fast_dispatches(self):
        with tempfile.TemporaryDirectory() as directory:
            for offsets in ([], [0, 3], [4, 2, 4], [0, 3, 6]):
                probe = self.loads(Path(directory) / "profile")
                probe.log.write_bytes(b"test")
                probe.offsets = offsets
                with self.assertRaises(RuntimeError):
                    probe.attach([{}])


if __name__ == "__main__":
    unittest.main()
