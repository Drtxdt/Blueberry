"""Offline validation of the Linux thread attribution diagnostic."""
from pathlib import Path
import runpy
import sys
import unittest


@unittest.skipUnless(sys.platform == "linux", "Linux PTY and /proc")
class ProfileTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tools = runpy.run_path(str(Path(__file__).resolve().parents[1] / "scripts/diagnose-pwsh-idle.py"))

    def test_names_are_aggregated(self):
        group = self.tools["thread_group"]
        self.assertEqual(group(".NET Tiered Com", True), "tiered_compilation")
        self.assertEqual(group(".NET TP Worker", True), "thread_pool")
        self.assertEqual(group(".NET Finalizer", True), "garbage_collection")
        self.assertEqual(group("private text", True), "other_editor")
        self.assertEqual(group("private text", False), "blueberry")

    def test_thread_exit_and_id_reuse_keep_independent_tree_ticks(self):
        a = (1, [(100, 1)], 42, {(100, 1, 20): ("blueberry", 15), (100, 2, 50): ("other_editor", 27)})
        b = (3, [(100, 1)], 49, {(100, 1, 20): ("blueberry", 16), (100, 2, 70): ("thread_pool", 3)})
        self.assertEqual(self.tools["interval"](a, b), dict(seconds=2, tree_ticks=7,
                         thread_ticks={"blueberry": 1, "thread_pool": 3}, exited_threads=1))

    def test_bad_tree_or_clock_rejected(self):
        before = (1, [1], 14, {})
        for after in ((1, [1], 17, {}), (5, [2], 17, {}), (5, [1], 13, {})):
            with self.assertRaises(RuntimeError):
                self.tools["interval"](before, after)


if __name__ == "__main__":
    unittest.main()
