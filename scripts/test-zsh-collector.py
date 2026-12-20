"""Only public synthetic ZLE frames. Run with python3-pyte on Linux."""
from pathlib import Path
import runpy
import tempfile
import unittest

CHECK = runpy.run_path(str(Path(__file__).with_name("collect-zsh-holdout.py")))
TRIAL, AUDIT = CHECK["TRIAL"], CHECK["AUDIT"]
TASK = dict(id=1, typed="git sw", suffix=" --", labels=["switch"], buffers=["git switch --"])
PREFIX = b"git s --"
ECHO = b"\x1b[HBB> git sw --"
OLD = "\r\n│› icon switch    │".encode()
CAPTURE = b"\x1dgit switch --\x1e"


class Replay:
    """One collection of PTY chunks per read, with a monotonic test clock."""

    def __init__(self, *reads):
        self.reads = iter(reads)
        self.received = 0
        self.sent = []

    def write(self, data):
        self.sent.append(data)
        self.received += 1
        return self.received

    def read(self, expected, timeout=5, partial=False):
        data = b""
        for part in next(self.reads):
            self.received += 1
            data += part
            if expected(data) if callable(expected) else expected in data:
                return self.received, data
        if not partial:
            raise AssertionError("Script ended before the expected response")
        return self.received, data


class CollectorTests(unittest.TestCase):
    def test_no_automatic_credit_for_stale_list_and_only_echoed_input(self):
        old = OLD + "\r\n│  icon show      │".encode()
        term = Replay([PREFIX + old], [ECHO], [b"\x1dgit sw --\x1e"], [])
        row = CHECK["observe"](term, "auto", TASK)
        self.assertEqual(row["labels"], [])
        self.assertNotIn("visible_ns", row)
        self.assertNotIn("accept_ns", row)
        self.assertEqual(term.sent, [PREFIX + b"\x02" * 3, b"w", TRIAL["CAPTURE"]])

    def test_persistent_single_selection_must_still_edit_the_line(self):
        term = Replay([PREFIX + OLD], [ECHO], [b"\x1dgit sw --\x1e"], [])
        row = CHECK["observe"](term, "auto", TASK)
        self.assertTrue(row["retained"])
        self.assertEqual(row["visible_ns"], 1)
        self.assertIsNone(AUDIT["observation"](TASK, "auto", row)["trigger_buffer"])

    def test_path_keeps_spaces_and_ignores_documentation(self):
        for mode, row in [("auto", "│› ▰ 项目 文件    │ other │"), ("manual", "│› ▰ 项目 文件 │"),
                          ("rfig", "→ ● 项目 文件"), ("psc-tab", "▍> 项目 文件")]:
            screen = TRIAL["TerminalScreen"](120, 30)
            screen.feed(("\r\n" + row).encode())
            self.assertEqual(TRIAL["labels"](screen.screen, mode, path=True), [("项目 文件", True)])

    def test_differential_repaint_and_exact_suffix(self):
        old = OLD + "\r\n│  icon show      │".encode()
        term = Replay([PREFIX + old], [ECHO, b"\x1b[3;1H\x1b[2K"], [CAPTURE], [])
        row = CHECK["observe"](term, "auto", TASK)
        self.assertEqual(row["visible_ns"], 2)
        self.assertEqual(row["after_input_ns"], 0)
        self.assertEqual(term.sent[-2:], [b"\t", TRIAL["CAPTURE"]])
        self.assertEqual(AUDIT["observation"](TASK, "auto", row)["correct"], 1)
        self.assertEqual(AUDIT["observation"](TASK, "auto", dict(row, buffer="git switch"))["correct"], 0)

    def test_partial_menu_cannot_send_enter_on_the_primary_screen(self):
        term = Replay([PREFIX], [ECHO], ["\r\n▍> switch".encode()], [b"\x1dgit sw --\x1e"], [])
        row = CHECK["observe"](term, "psc-tab", TASK)
        self.assertNotIn(b"\r", term.sent)
        self.assertNotIn("accept_ns", row)
        self.assertEqual(AUDIT["observation"](TASK, "psc-tab", row)["correct"], 0)

    def test_alternate_screen_and_real_buffer_have_separate_clocks(self):
        menu = "\r\n▍> switch".encode()
        term = Replay([PREFIX], [ECHO], [b"\x1b[?104", b"9h" + menu],
                      [TRIAL["bench"]["END"]], [CAPTURE], [])
        row = CHECK["observe"](term, "psc-f6", TASK)
        self.assertEqual(term.sent[-2:], [b"\r", TRIAL["CAPTURE"]])
        self.assertLess(row["visible_ns"], row["accept_ns"])
        self.assertLess(row["accept_ns"], row["buffer_ns"])
        self.assertEqual(AUDIT["observation"](TASK, "psc-f6", row)["correct"], 1)

    def test_direct_completion_has_no_invented_visibility(self):
        term = Replay([PREFIX], [ECHO], [b"\rBB> git switch --"], [CAPTURE], [])
        row = CHECK["observe"](term, "psc-tab", TASK)
        self.assertNotIn(b"\r", term.sent)
        self.assertNotIn("visible_ns", row)
        self.assertEqual(AUDIT["observation"](TASK, "psc-tab", row)["direct"], 1)

    def test_reject_control_keys_and_out_of_tree_fixtures(self):
        for field in ("typed", "suffix"):
            term = Replay()
            with self.assertRaises(ValueError):
                CHECK["observe"](term, "auto", dict(TASK, **{field: "x\r"}))
            self.assertFalse(term.sent)
        for path in ("/absolute", "../up", ".zshrc", "a/../../b"):
            with tempfile.TemporaryDirectory() as home, self.assertRaises(ValueError):
                CHECK["prepare"](Path(home), [path])


if __name__ == "__main__":
    unittest.main()
