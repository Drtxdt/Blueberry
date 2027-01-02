"""Public, synthetic screens only. These tests never start a child shell."""
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

BASE = Path(__file__).resolve().parents[1] / "docs" / "validation" / "powershell"
with patch.object(sys, "path", [str(BASE), *sys.path]):
    import holdout_windows as windows


class Console:
    """Inject a screen only when the observer waits for the next output."""

    def __init__(self, peer, frames):
        self.peer = peer
        self.pending = iter(frames)
        self.frames = self.frame_ns = self.received = 0
        self.lastview = []
        self.keys = []
        self.waits = []

    def drain(self, seconds):
        pass

    def send(self, value):
        self.keys.append(value)
        self.clock = 100 * len(self.keys)
        return self.clock

    def view(self):
        return self.lastview

    def wait(self, test, seconds=2):
        self.waits.append(seconds)
        if test():
            return True
        for rows in self.pending:
            if rows is None:
                return False
            self.frames += 1
            self.lastview = rows
            self.received = self.frame_ns = self.clock + 10
            if test():
                return True
        return False


class WindowsHoldoutTests(unittest.TestCase):
    def test_setup_submits_once_after_echo_and_checks_the_ready_file(self):
        with tempfile.TemporaryDirectory() as home:
            ready = Path(home) / "ok"
            ready.touch()
            t = Console(False, [[r"PS C:\test> . .\init"], [r"PS C:\test> . .\init.ps1"], ["TARGET>"]])
            t.lastview = [r"PS C:\test>"]
            windows.start_fixture(t, ready)
            self.assertEqual(t.keys, [r". .\init.ps1", windows.SETUP_ENTER])
            self.assertEqual(t.frames, 3)
            self.assertTrue(all(0 < seconds <= 15 for seconds in t.waits))
            t = Console(True, [])
            t.lastview = ["TARGET>"]
            windows.start_fixture(t, ready)
            self.assertEqual(t.keys, [])
            ready.unlink()
            with self.assertRaisesRegex(ValueError, "No fixture prompt"):
                windows.start_fixture(t, ready)
            self.assertEqual(t.keys, [])

    def test_setup_does_not_submit_an_unconfirmed_line_or_log_it(self):
        with tempfile.TemporaryDirectory() as home:
            ready = Path(home) / "ok"
            for pending, expected, reason in (
                ([[r"PS C:\private> . .\init"], None], [r". .\init.ps1"], "No setup echo"),
                ([[r"PS C:\private> . .\init.ps1"], None], [r". .\init.ps1", windows.SETUP_ENTER], "No fixture prompt"),
            ):
                ready.with_suffix(".phase").write_bytes(b"private")
                t = Console(False, pending)
                t.lastview = [r"PS C:\private>"]
                with self.assertRaisesRegex(ValueError, reason) as exc:
                    windows.start_fixture(t, ready)
                self.assertNotIn("private", str(exc.exception))
                self.assertIn("phase=none", str(exc.exception))
                self.assertEqual(t.keys, expected)
            ready.with_suffix(".phase").write_bytes(b"bindings")
            t = Console(False, [[r"PS C:\private> . .\init.ps1"], None])
            t.lastview = [r"PS C:\private>"]
            with self.assertRaisesRegex(ValueError, "phase=bindings"):
                windows.start_fixture(t, ready)
            self.assertEqual(t.keys, [r". .\init.ps1", windows.SETUP_ENTER])
            t = Console(False, [None])
            t.lastview = ["<unrelated message>"]
            with self.assertRaisesRegex(ValueError, "No console prompt"):
                windows.start_fixture(t, ready)
            self.assertEqual(t.keys, [])

    def test_only_selectable_rows(self):
        rows = ["TARGET> git sw", "│›  ⎇ switch  │ git switch", "│   ⎇ show  │ switch",
                "│             │ 示例：git", "1/2 · F1 详情"]
        self.assertEqual(windows.visible(rows, False), [("switch", True), ("show", False)])
        self.assertFalse(windows.visible(rows, True))
        self.assertEqual(windows.visible(["▍> 项目 文件   ▍ 预览"], True, True), [("项目 文件", True)])
        self.assertEqual(windows.visible(["│›   项目 文件  │ a b"], False, True), [("项目 文件", True)])

    def exercise(self, mode, result, frames, suffix=""):
        t = Console(mode.startswith("psc"), [["TARGET> git s" + suffix], *frames])
        task = dict(id=1, typed="git sw", suffix=suffix, labels=["switch"], buffers=["git switch" + suffix])
        with patch.object(windows, "capture", return_value=(result, 900)):
            row = windows.observe(t, mode, task, 1)
        return t.keys, row, windows.AUDIT["observation"](task, mode, row)

    def test_navigation_requires_active_selection(self):
        keys, row, score = self.exercise("psc-f6", "git switch --", [
            ["TARGET> git sw --"],
            ["TARGET> git sw --", "▍> sweep", "▍  switch"],
            ["TARGET> git sw --", "▍  sweep", "▍> switch"],
            ["TARGET> git switch --"],
        ], " --")
        self.assertEqual(keys, ["git s --" + "\x1b[D" * 3, "w", windows.F6, "\x1b[B", "\r"])
        self.assertEqual((row["after_input_ns"], row["visible_ns"], row["accept_ns"]), (100, 10, 200))
        self.assertEqual((score["correct"], score["top3"]), (1, 1))

    def test_no_enter_if_no_selection_or_direct_edit(self):
        keys, row, score = self.exercise("psc-tab", "git sw", [
            ["TARGET> git sw"], ["TARGET> git sw", "▍> sweep", "▍  switch"], None,
            ["TARGET> git sw"],
        ])
        self.assertNotIn("\r", keys)
        self.assertNotIn("accept_ns", row)
        self.assertEqual((score["correct"], score["top3"]), (0, 1))
        keys, row, score = self.exercise("psc-tab", "git switch", [
            ["TARGET> git sw"], ["TARGET> git switch"],
        ])
        self.assertNotIn("\r", keys)
        self.assertNotIn("visible_ns", row)
        self.assertEqual((score["correct"], score["top3"], score["direct"]), (1, 0, 1))

    def test_navigate_from_the_visible_selection_in_both_directions(self):
        for rows, key, rank in [
            (["▍  switch", "▍> sweep"], "\x1b[A", 1),
            (["▍  swap", "▍> sweep", "▍  switch"], "\x1b[B", 3),
        ]:
            with self.subTest(key=key):
                final = ["▍> switch" if "switch" in r else r.replace(">", " ") for r in rows]
                keys, row, score = self.exercise("psc-f6", "git switch", [
                    ["TARGET> git sw"], ["TARGET> git sw", *rows],
                    ["TARGET> git sw", *final], ["TARGET> git switch"],
                ])
                self.assertEqual(keys[-2:], [key, "\r"])
                self.assertEqual(row["labels"].index("switch") + 1, rank)
                self.assertEqual((row["visible_ns"], score["correct"]), (10, 1))

    def test_wait_for_one_selection_without_retiming_the_first_match(self):
        keys, row, score = self.exercise("auto", "git switch", [
            ["TARGET> git sw", "│   ⎇ switch", "│   ⎇ sweep"],
            ["TARGET> git sw", "│›  ⎇ switch", "│›  ⎇ sweep"],
            ["TARGET> git sw", "│›  ⎇ switch", "│   ⎇ sweep"],
            ["TARGET> git switch"],
        ])
        self.assertEqual(keys, ["git s", "w", "\t"])
        self.assertEqual((row["visible_ns"], score["correct"]), (10, 1))
        keys, row, score = self.exercise("psc-tab", "git sw", [
            ["TARGET> git sw"], ["TARGET> git sw", "▍> sweep", "▍> switch"], None,
            ["TARGET> git sw"],
        ])
        self.assertNotIn("\r", keys)
        self.assertEqual((score["top3"], score["correct"]), (1, 0))

    def test_late_picker_is_cancelled_before_capture_without_credit(self):
        keys, row, score = self.exercise("psc-tab", "git sw", [
            ["TARGET> git sw"], None, ["TARGET> git sw", "▍> switch"], ["TARGET> git sw"],
        ])
        self.assertEqual(keys, ["git s", "w", "\t", "\x1b"])
        self.assertTrue(row["timed_out"])
        self.assertEqual((score["top3"], score["correct"], score["trigger_visible"]), (0, 0, None))
        keys, row, score = self.exercise("psc-tab", "git switch", [
            ["TARGET> git sw"], None, ["TARGET> git switch"],
        ])
        self.assertEqual(keys, ["git s", "w", "\t"])
        self.assertEqual((score["direct"], score["correct"], score["trigger_buffer"]), (0, 0, None))

    def test_extra_wait_is_only_for_cancellation(self):
        t = Console(True, [["TARGET> git s"], ["TARGET> git sw"], None,
                           ["TARGET> git sw", "▍> switch"], ["TARGET> git sw"]])
        task = dict(id=1, typed="git sw", suffix="", labels=["switch"], buffers=["git switch"])
        with patch.object(windows, "capture", return_value=("git sw", 6_000_000_000)):
            row = windows.observe(t, "psc-tab", task, 1)
        self.assertEqual(t.waits, [2, 2, 1.5, 12, 2])
        self.assertTrue(row["timed_out"])
        self.assertEqual(row["labels"], [])
        self.assertNotIn("accept_ns", row)
        self.assertEqual(t.keys[-1], "\x1b")

    def test_do_not_capture_into_a_stuck_menu(self):
        with self.assertRaisesRegex(ValueError, "did not close"):
            self.exercise("psc-tab", "git sw", [
                ["TARGET> git sw"], None, ["TARGET> git sw", "▍> switch"], None,
            ])

    def test_stale_frame_does_not_count(self):
        keys, row, score = self.exercise("auto", "git sw", [
            ["TARGET> git s", "│›  ⎇ switch"], ["TARGET> git sw", "│›  ⎇ sweep"],
        ])
        self.assertEqual(row["after_input_ns"], 0)
        self.assertNotIn("\t", keys)
        self.assertNotIn("visible_ns", row)
        self.assertEqual((score["correct"], score["top3"]), (0, 0))

    def test_clock_guard_and_full_line_witness(self):
        with tempfile.TemporaryDirectory() as tmp:
            t = Console(False, [])
            t.home = Path(tmp)
            t.count = 0
            t.lines = t.home / "lines"
            clock = time.perf_counter_ns()
            t.lines.write_text(f"{clock}>git switch > test 中文 \n", encoding="utf-8")
            self.assertEqual(windows.capture(t, 10**9, clock - 10), ("git switch > test 中文 ", 10))
            t.count = 0
            with self.assertRaisesRegex(ValueError, "clock"):
                windows.capture(t, 10**9, clock + 1)
            (t.home / "rejected").touch()
            with self.assertRaisesRegex(ValueError, "Enter"):
                windows.capture(t, 10**9, 1)


if __name__ == "__main__":
    unittest.main()
