"""The Fish profiler must preserve session boundaries without exporting source."""
from pathlib import Path
import runpy
import sys
import unittest


@unittest.skipUnless(sys.platform == "linux", "Fish diagnostics require a Linux PTY")
class DispatchProfileTests(unittest.TestCase):
    def setUp(self):
        script = Path(__file__).resolve().parents[1] / "scripts/diagnose-fish-f6.py"
        module = runpy.run_path(str(script))
        self.counts = module["profile_counts"]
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
        self.assertEqual(self.counts(rows, 3), [0, 1, 2])

    def test_native_control_requires_its_own_marker(self):
        rows = []
        for kind in self.order:
            if kind == "git":
                rows.append("4\t10\t-> complete -c git -a known\n")
            rows.append("5\t5\t> __fish_f6_probe\n")
        self.assertEqual(self.counts(rows, 1, native=True), [1])
        with self.assertRaises(RuntimeError):
            self.counts(rows, 1)

    def test_partial_or_extra_menus_invalidate_the_profile(self):
        for delta in (-1, 1):
            rows = ["9\t10\t> __blueberry_edit menu\n"] * (len(self.order) + delta)
            with self.assertRaises(RuntimeError):
                self.counts(rows, 1)


if __name__ == "__main__":
    unittest.main()
