"""Regression checks for the PTY collector, independent of product timing."""

from pathlib import Path
import runpy
import shutil
import socket
import sys
import tempfile
import unittest
from unittest import mock


@unittest.skipUnless(sys.platform == "linux", "Linux PTY collector")
class UnixBenchmarkTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        script = Path(__file__).resolve().parents[1] / "scripts/benchmark-unix.py"
        collector = runpy.run_path(str(script))
        cls.terminal = collector["Terminal"]
        cls.child_pids = staticmethod(collector["child_pids"])

    def test_fish_answers_a_split_query_once_and_handles_repaints(self):
        term = self.terminal.__new__(self.terminal)
        term.shell = "fish"
        term.device_query_tail = b""
        master, fish = socket.socketpair()
        with master, fish:
            term.fd = master.fileno()
            fish.settimeout(1)
            fish.sendall(b"\x1b[0")
            term.read(b"0")
            fish.sendall(b"c>")
            term.read(b">")
            fish.sendall(b"\x1b[0c>")
            term.read(b">")
            master.shutdown(socket.SHUT_WR)
            with fish.makefile("rb") as replies:
                self.assertEqual(replies.read(), b"\x1b[?1;2c" * 2)

    def test_rechecks_every_thread_if_a_worker_exits(self):
        with tempfile.TemporaryDirectory() as tmp:
            tasks = Path(tmp)/"100/task"
            main = tasks/"100"
            worker = tasks/"101"
            main.mkdir(parents=True)
            worker.mkdir()
            (main/"children").write_text("102 ")
            original = Path.read_text

            def read(path):
                if path.parent == worker:
                    worker.rmdir()
                    (main/"children").write_text("102 103 ")
                return original(path)

            with mock.patch.object(Path, "read_text", read):
                self.assertEqual(self.child_pids(tasks.parent), [102, 103])

    def test_missing_process_and_unreadable_child_lists_fail_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            process = Path(tmp)/"100"
            with self.assertRaises(FileNotFoundError):
                self.child_pids(process)
            main = process/"task/100"
            main.mkdir(parents=True)
            with self.assertRaises(FileNotFoundError):
                self.child_pids(process)
            (main/"children").write_text("")
            worker = process/"task/101"
            worker.mkdir()
            with self.assertRaises(FileNotFoundError):
                self.child_pids(process)
            with mock.patch.object(Path, "read_text", side_effect=PermissionError):
                with self.assertRaises(PermissionError):
                    self.child_pids(process)

    def run_exit(self, trap):
        if not shutil.which("bash"):
            self.skipTest("needs Bash")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            term = self.terminal(None, "bash", root, root/"cache", enhanced=False)
            try:
                term.cancel()
                term.write(b"trap '" + trap + b"' EXIT; printf 'BB%s\\n' ARMED\r")
                term.read(b"BBARMED")
                (term.session/"blueberry-shell-test").mkdir()
            finally:
                term.close()

    def test_waits_for_the_owner_to_remove_its_index(self):
        # Longer than the previous grace period. This must finish naturally.
        self.run_exit(b'sleep .5; rmdir "$TMPDIR/blueberry-shell-test"')

    def test_exit_failure_and_stale_index_each_invalidate_a_run(self):
        with self.assertRaisesRegex(RuntimeError, "exited abnormally"):
            self.run_exit(b"exit 17")
        with self.assertRaisesRegex(RuntimeError, "left a session behind"):
            self.run_exit(b"true")


if __name__ == "__main__":
    unittest.main()
