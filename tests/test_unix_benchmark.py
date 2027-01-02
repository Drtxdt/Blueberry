"""Regression checks for the PTY collector, independent of product timing."""

import errno
from importlib.util import find_spec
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
        cls.exit_output = collector["ExitOutput"]
        cls.exit_timeout = collector["ExitTimeout"]
        cls.child_pids = staticmethod(collector["child_pids"])

    @unittest.skipUnless(find_spec("pyte"), "Fish diagnostic needs pyte")
    def test_cancel_observer_reports_only_event_deltas_and_foreground_state(self):
        scripts = Path(__file__).resolve().parents[1] / "scripts"
        with mock.patch.object(sys, "path", [str(scripts), *sys.path]):
            diag = runpy.run_path(str(scripts / "diagnose-fish-cancel.py"))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            record = root / "cancel-observer"
            record.write_bytes(b"12345\nx")
            observer = diag["CancelObserver"](root)
            before = observer.count()
            with mock.patch("os.tcgetpgrp", return_value=17), mock.patch("os.getpgid") as group:
                group.return_value = 17
                self.assertTrue(observer.in_foreground(3))
                group.assert_called_once_with(12345)
                group.return_value = 18
                self.assertFalse(observer.in_foreground(3))
            record.write_bytes(b"12345\nxx")
            after = observer.count()
            record.write_bytes(b"12345\nxxx")
            self.assertEqual(observer.report(before, after, True),
                             dict(fish_foreground_before_interrupt=True,
                                  events_before_read=1, events_total=2))
            with self.assertRaises(RuntimeError):
                observer.report(after, before, True)
            for bad in (b"12345\nx?", b"124\n", b"12345"):
                record.write_bytes(bad)
                with self.assertRaises(RuntimeError):
                    observer.count()

    @unittest.skipUnless(find_spec("pyte"), "Fish diagnostic needs pyte")
    def test_fish_cancel_records_the_failed_step_without_input(self):
        scripts = Path(__file__).resolve().parents[1] / "scripts"
        with mock.patch.object(sys, "path", [str(scripts), *sys.path]):
            diag = runpy.run_path(str(scripts / "diagnose-fish-cancel.py"))
        cls = diag["Editor"]
        t = cls.__new__(cls)
        t.packets = []
        t.progress = {}
        t.write = mock.Mock(return_value=0)
        t.drain = mock.Mock()
        t.snapshot = mock.Mock(return_value=(1, "c"))
        t.read = mock.Mock(side_effect=RuntimeError("raw terminal data"))
        with self.assertRaises(RuntimeError):
            t.attempt(8, "menu")
        self.assertEqual(t.progress, dict(ordinal=9, delay="menu", step="menu"))
        t.snapshot.return_value = (3, "abc")
        with self.assertRaises(RuntimeError):
            t.reset_line()
        self.assertEqual(t.progress, dict(ordinal=9, delay="menu", step="reset",
                                          expected_length=0, actual_length=3, cursor=3))

    @unittest.skipUnless(find_spec("pyte"), "Fish diagnostic needs pyte")
    def test_fish_cancel_distinguishes_residual_text_and_next_edit(self):
        scripts = Path(__file__).resolve().parents[1] / "scripts"
        with mock.patch.object(sys, "path", [str(scripts), *sys.path]):
            diag = runpy.run_path(str(scripts / "diagnose-fish-cancel.py"))
        schedule = diag["schedule"]
        self.assertEqual(sum(len(schedule(mode)) for mode in diag["ORDER"]), 300)
        for mode in ("native", "manual", "auto"):
            order = schedule(mode)
            self.assertEqual(order, order[::-1])
            self.assertEqual(order.count("echo"), 4)
            self.assertEqual(order.count("menu"), 4 if mode == "auto" else 0)
        classify = diag["classify"]
        partial = classify("cargo", (3, "car"), (4, "carX"))
        self.assertTrue(partial["appended"])
        self.assertFalse(partial["empty"] or partial["full"] or partial["next_clean"])
        self.assertNotIn("car", str(partial))
        self.assertTrue(classify("cargo", (5, "cargo"), (6, "cargoX"))["full"])
        self.assertFalse(classify("cargo", (1, ""), (1, "X"))["empty"])
        self.assertFalse(classify("cargo", (0, ""), (1, "Y"))["next_clean"])
        clean = classify("cargo", (0, ""), (1, "X"))
        self.assertTrue(clean["empty"] and clean["next_clean"])

    @unittest.skipUnless(find_spec("pyte"), "Fish diagnostic needs pyte")
    def test_fish_order_probe_changes_one_variable_per_arm(self):
        scripts = Path(__file__).resolve().parents[1] / "scripts"
        with mock.patch.object(sys, "path", [str(scripts), *sys.path]):
            diag = runpy.run_path(str(scripts / "diagnose-fish-order.py"))
        order = diag["ORDER"]
        self.assertEqual(order, order[::-1])
        for position in range(4):
            for arm in "ABCD":
                self.assertEqual(order[position::4].count(arm), 2)
        a, b, c, d = [list(diag["sequence"](arm)) for arm in "ABCD"]
        self.assertEqual(len(a), 66)
        self.assertEqual(a, d)
        self.assertEqual(a[:6], b[:6])
        self.assertEqual(b[6:], [(task, n, (digit + 3) % 10) for task, n, digit in a[6:]])
        self.assertEqual(sorted(a), sorted(c))
        self.assertEqual(a[32], ("cargo", 5, 4))
        self.assertEqual(b[32], ("cargo", 5, 7))
        self.assertEqual(c[30], a[32])
        self.assertEqual(c[32], ("root", 5, 4))

    @unittest.skipUnless(find_spec("pyte"), "Fish diagnostic needs pyte")
    def test_fish_order_probe_rejects_partial_replay_and_omits_terminal_text(self):
        scripts = Path(__file__).resolve().parents[1] / "scripts"
        with mock.patch.object(sys, "path", [str(scripts), *sys.path]):
            diag = runpy.run_path(str(scripts / "diagnose-fish-order.py"))
        summarize = diag["summarize"]
        plan = [("cargo", 0, 0)]
        times = [4, 4.5, 1]
        row, = summarize(plan, [("not-for-export", 3, times)], [None])
        self.assertEqual(row["ordinal"], 0)
        self.assertIsNone(row["counters"])
        self.assertNotIn("not-for-export", str(row))
        with self.assertRaisesRegex(RuntimeError, "Missing input echo"):
            summarize(plan, [("", None, times)], [None])
        with self.assertRaises(ValueError):
            summarize(plan, [], [None])
        with tempfile.TemporaryDirectory() as tmp:
            self.assertIsNone(diag["counters"](Path(tmp)))

    @unittest.skipUnless(find_spec("pyte"), "Fish diagnostic needs pyte")
    def test_fish_native_widget_distinguishes_missed_interrupt_windows(self):
        scripts = Path(__file__).resolve().parents[1] / "scripts"
        with mock.patch.object(sys, "path", [str(scripts), *sys.path]):
            diag = runpy.run_path(str(scripts / "diagnose-fish-cancel.py"))
        begin, end = diag["BEGIN"], diag["END"]
        phases = diag["PHASES"]
        self.assertEqual(phases, phases[::-1])
        self.assertEqual([phases.count(name) for name in ("idle", "running", "returned")],
                         [10, 10, 10])
        for phase, data, expected in (
            ("idle", b"", True), ("running", begin, True), ("returned", begin+end, True),
            ("running", begin+end, False), ("returned", end+begin, False),
            ("returned", begin+begin+end, False),
        ):
            with self.subTest(phase=phase, expected=expected):
                cls = diag["Editor"]
                t = cls.__new__(cls)
                t.packets, t.progress, t.observer = [], {}, mock.Mock()
                t.write, t.drain, t.expect = mock.Mock(), mock.Mock(), mock.Mock()
                t.read = mock.Mock(side_effect=lambda *a, **kw: t.packets.append(data))
                t.interrupt = mock.Mock(return_value={})
                row = t.phase_attempt(0, phase)
                self.assertEqual(row["matched_phase"], expected)
                self.assertEqual(row["end_before"], data.count(end))
                self.assertEqual(t.write.call_count, 1 if phase == "idle" else 2)
                if phase != "idle":
                    t.write.assert_called_with(diag["F9"])
                self.assertNotIn("Zxy", str(row))

    @unittest.skipUnless(find_spec("pyte"), "Fish diagnostic needs pyte")
    def test_fish_native_phases_exclude_product_and_require_all_windows(self):
        scripts = Path(__file__).resolve().parents[1] / "scripts"
        with mock.patch.object(sys, "path", [str(scripts), *sys.path]):
            diag = runpy.run_path(str(scripts / "diagnose-fish-cancel.py"))

        def sample(exe, fish, mode, run, *, observe_cancel, phases):
            self.assertIsNone(exe)
            self.assertEqual(mode, "native")
            self.assertTrue(phases and observe_cancel)
            run["attempts"].append(dict(empty=True, next_clean=True, vintr_enabled=True,
                                        matched_phase=False, fish_foreground_before_interrupt=True))

        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "result.json"
            args = ["probe", "--native-phases", str(output)]
            with (mock.patch.object(sys, "argv", args),
                  mock.patch.object(shutil, "which", return_value=sys.executable),
                  mock.patch.dict(diag["main"].__globals__, session=sample)):
                self.assertEqual(diag["main"](), 1)
                with self.assertRaises(FileExistsError):
                    diag["main"]()
            report = diag["json"].loads(output.read_text())
            self.assertIsNone(report["exe_sha256"])
            self.assertEqual((report["missed"], report["unsafe"]), (3, 0))
            self.assertNotIn(str(output), str(report))

    @unittest.skipUnless(find_spec("pyte"), "Fish diagnostic needs pyte")
    def test_fish_cancel_requires_visible_target_and_never_sends_enter(self):
        scripts = Path(__file__).resolve().parents[1] / "scripts"
        with mock.patch.object(sys, "path", [str(scripts), *sys.path]):
            diag = runpy.run_path(str(scripts / "diagnose-fish-cancel.py"))
        menu = diag["menu_visible"]
        frame = b"\x1b7testa testb testc 1/3 F7 "
        self.assertTrue(menu(frame, b"test"))
        self.assertFalse(menu(frame + b"\x1b7testa testb 1/3 F7 ", b"test"))
        self.assertFalse(menu(frame.replace(b"1/3 ", b"1/30 "), b"test"))
        cls = diag["Editor"]
        t = cls.__new__(cls)
        t.packets = [b"> "]

        def read(visible, timeout):
            self.assertFalse(visible(b"cargo\x1b[D"))
            self.assertFalse(visible(b"cargo\x1b[D\x1b7\r\ncargo\x1b8"))
            self.assertTrue(visible(b"cargo\x1b[D\x1b7\r\ncargo\x1b8\x1b[C"))

        t.read = read
        t.wait_echo(1, "cargo")
        with self.assertRaises(RuntimeError):
            t.write(b"exit 0\r")
        with self.assertRaises(RuntimeError):
            t.write(b"\n")
        with mock.patch.object(t, "drain"), mock.patch.object(t, "write") as write:
            t.request_exit()
            write.assert_called_once_with(b"\x04")

    @unittest.skipUnless(find_spec("pyte"), "Fish diagnostic needs pyte")
    def test_fish_echo_needs_the_full_line_before_the_edit_cursor(self):
        scripts = Path(__file__).resolve().parents[1] / "scripts"
        with mock.patch.object(sys, "path", [str(scripts), *sys.path]):
            diagnostic = runpy.run_path(str(scripts / "diagnose-fish-input.py"))
        cls = diagnostic["RecordingTerminal"]
        terminal = cls.__new__(cls)
        line = "git switch ssbeta-git-0"
        terminal.chunks = [
            (0, b"> "),
            (100_000, line.encode() + b"\x1b[D"),  # predicted suffix
            (200_000, b"\x1b7\r\n" + line.encode() + b"\x1b8"),  # preview
            (300_000, b"\x1b["),
            (400_000, b"C"),
            (600_000, b"\r\x1b[K> cargo"),
        ]
        terminal.edits = [(line, 0, 1, 5, None),
                          ("cargo build", 500_000, 5, 6, None)]
        self.assertEqual(list(terminal.replay()), [("git", 0.4, None), ("cargo", None, None)])
        with self.assertRaisesRegex(RuntimeError, "Incomplete git"):
            diagnostic["summarize"]([None, None, ("git", None, None)], 1)

    @unittest.skipUnless(find_spec("pyte"), "pwsh PTY fixture needs pyte")
    def test_pwsh_hangup_does_not_determine_exit_status(self):
        scripts = Path(__file__).resolve().parents[1] / "scripts"
        with mock.patch.object(sys, "path", [str(scripts), *sys.path]):
            cls = runpy.run_path(str(scripts / "test-pwsh-ide.py"))["Session"]
        session = cls.__new__(cls)
        session.pid = 42
        session.send = mock.Mock()
        with mock.patch("time.monotonic", side_effect=[10., 10.05, 10.1]), \
                mock.patch("time.sleep") as sleep, \
                mock.patch("os.waitpid", side_effect=[(0, 0), (42, 47 << 8)]):
            session.expect_exit(b"exit 47\r", 47, timeout=2)
        session.send.assert_called_once_with(b"exit 47\r", timeout=2)
        sleep.assert_called_once()
        self.assertIsNone(session.pid)

        # A wrong status still fails and must not prompt a second reap.
        session.pid = 42
        with mock.patch("os.waitpid", return_value=(42, 0)), self.assertRaises(AssertionError):
            session.expect_exit(b"exit 47\r", 47, timeout=2)
        self.assertIsNone(session.pid)

        # Reading output already exhausted the deadline. No extra grace
        # period and leave the live child to the existing cleanup path.
        session.pid = 42
        session.send = mock.Mock(return_value=b"PRIVATE\033[6n")
        session.terminal = mock.Mock()
        session.terminal.screen.display = ["bb> exit 4"]
        session.policy_names = ("DOTNET_TC_CallCountThreshold",)
        with tempfile.TemporaryDirectory() as td, \
                mock.patch("time.monotonic", side_effect=[10., 12., 12., 12.]), \
                mock.patch("time.sleep") as sleep, mock.patch("os.waitpid", return_value=(0, 0)), \
                self.assertRaisesRegex(AssertionError, "did not exit") as caught:
            session.root = Path(td)
            session.expect_exit(b"exit 47\r", 47, timeout=2)
        session.send.assert_called_once_with(b"exit 47\r", timeout=2)
        sleep.assert_not_called()
        self.assertEqual(session.pid, 42)
        self.assertNotIn("PRIVATE", str(caught.exception))
        self.assertNotIn("exit 4", str(caught.exception))
        self.assertEqual(caught.exception.args[1], {
            "policy_keys": session.policy_names, "drain_ms": 2000, "elapsed_ms": 2000,
            "bytes_received": 11, "cursor_queries": 1, "visible_prefix": 6,
            "input_length": 7, "once_marker": False,
        })

    @unittest.skipUnless(find_spec("pyte"), "pwsh PTY fixture needs pyte")
    def test_pwsh_missing_prompt_records_stages_without_terminal_contents(self):
        scripts = Path(__file__).resolve().parents[1] / "scripts"
        with mock.patch.object(sys, "path", [str(scripts), *sys.path]):
            cls = runpy.run_path(str(scripts / "test-pwsh-ide.py"))["Session"]
        # Installed provides its own constructor, so no policy names are set.
        session = cls.__new__(cls)
        session.fd, session.tail = 42, b""
        session.terminal = mock.Mock()
        banner = b"PowerShell 7.6.6\r\nPRIVATE"
        with tempfile.TemporaryDirectory() as td:
            session.root = Path(td)
            (session.root/"host-policy").write_bytes(b"PRIVATE")
            for stop, last in (("deadline", None), ("pty-eio", OSError(errno.EIO, "hangup")),
                               ("pty-eof", b"")):
                ready = [([42], [], []), ([42] if last is not None else [], [], [])]
                with self.subTest(stop=stop), mock.patch("select.select", side_effect=ready), \
                        mock.patch("os.read", side_effect=[banner, last]), \
                        self.assertRaisesRegex(AssertionError, "missing initial prompt") as caught:
                    session.send(marker=b"bb> ", timeout=12)
                self.assertNotIn("PRIVATE", str(caught.exception))
                info = caught.exception.args[1]
                self.assertEqual(info["stopped"], stop)
                self.assertEqual(info["policy_keys"], ())
                self.assertTrue(info["profile_started"])
                self.assertFalse(info["child_marker"])
                self.assertTrue(info["banner_seen"])
                self.assertEqual(info["bytes_received"], len(banner))

    def test_f6_diagnostic_distinguishes_colour_digits_from_git_text(self):
        scripts = Path(__file__).resolve().parents[1] / "scripts"
        receipt = runpy.run_path(str(scripts / "diagnose-fish-f6.py"))["git_receipt"]
        missing = {"digit_in_text": False, "target_in_text": False}
        for data in (b"git \r\x1b[29C", b"\x1b[92mgi", b"git\x1b[?2", b"\x1b]0;2\x07git"):
            self.assertEqual(receipt(data, 2), missing)
        self.assertEqual(receipt(b"git switch ssbeta-git-2", 3), missing)
        self.assertEqual(receipt(b"git \r\x1b[29Cswitch \r\x1b[36Cssbeta-git-2\r\x1b[48C", 2),
                         {"digit_in_text": True, "target_in_text": True})
        self.assertEqual(receipt(b"2", 2), {"digit_in_text": True, "target_in_text": False})

    def test_manual_fish_probe_timestamps_split_markers_at_first_full_receipt(self):
        scripts = Path(__file__).resolve().parents[1] / "scripts"
        probe = runpy.run_path(str(scripts / "diagnose-fish-f6.py"))
        cls = probe["ManualTerminal"]
        term = cls.__new__(cls)
        term.shell = "fish"
        term.fd = 7
        term.device_query_tail = b""
        chunks = [probe["KEY"][:-1], probe["KEY"][-1:] + probe["ALT"][:3],
                  probe["ALT"][3:], b"done"]
        clocks = [0, 1, 2_000_000, 4_000_000, 6_000_000, 7_000_000]
        with mock.patch.dict(probe["BENCH"]["Terminal"].read.__globals__,
                             now=mock.Mock(side_effect=clocks)), \
                mock.patch("os.write", return_value=len(probe["BENCH"]["F6"])), \
                mock.patch("os.read", side_effect=chunks), \
                mock.patch("select.select", return_value=([7], [], [])):
            term.write(probe["BENCH"]["F6"])
            term.read(b"done")
        self.assertIsNone(term.triggered)
        self.assertEqual(term.stages, {"key": 4, "alternate": 6})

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

    def test_exit_output_counts_split_markers_only_once(self):
        data = b"\x1b[?2004lexit 0\x1b[?2004hprivate\x1b[?2004lexit 0"
        expected = dict(output_bytes=len(data), literal_exit=2, paste_off=2, paste_on=1)
        for size in range(1, len(data) + 1):
            seen = self.exit_output()
            for pos in range(0, len(data), size):
                seen.feed(data[pos:pos + size])
            self.assertEqual(seen.counts, expected)

    def test_index_accepts_short_session_and_rejects_ambiguous_owners(self):
        term = self.terminal.__new__(self.terminal)
        with tempfile.TemporaryDirectory() as tmp:
            term.session = Path(tmp)
            term.cache = term.session / "cache"
            term.cache.touch()
            for name in ("bb-sh-test", "blueberry-shell-test"):
                directory = term.session / name
                directory.mkdir()
                (directory / "index.json").write_text('{"complete":true,"seed":false}')
                if name == "bb-sh-test":
                    self.assertTrue(term.index_state("cold")["complete"])
            with self.assertRaisesRegex(RuntimeError, "ambiguous session"):
                term.index_state("cold")

    def test_exit_timeout_is_incomplete_even_on_hangup(self):
        term = self.terminal.__new__(self.terminal)
        term.pid, term.fd, term.shell, term.enhanced = 42, 7, "fish", True
        term.device_query_tail = b""
        term.cancel = mock.Mock()
        term.write = mock.Mock()
        # The final query straddles reads. EOF arrives but the owner is
        # still running at the three-second deadline.
        chunks = [b"private\x1b[0", b"cexit 0", OSError(errno.EIO, "closed")]
        with mock.patch("os.read", side_effect=chunks), \
                mock.patch("os.close"), mock.patch("os.kill"), \
                mock.patch("os.waitpid", return_value=(0, 0)) as wait, \
                mock.patch("select.select", return_value=([7], [], [])), \
                mock.patch("time.monotonic", side_effect=[10, 10, 11, 12, 13]), \
                self.assertRaises(self.exit_timeout) as caught:
            term.close()
        term.cancel.assert_called_once_with()
        self.assertEqual(term.write.call_args_list, [mock.call(b"exit 0\r"), mock.call(b"\x1b[?1;2c")])
        self.assertEqual(wait.call_count, 4)
        self.assertNotIn("private", str(caught.exception))
        self.assertEqual(caught.exception.details, dict(
            side="enhanced", hangup=True, output_bytes=sum(map(len, chunks[:2])),
            literal_exit=1, paste_on=0, paste_off=0))

    def run_exit(self, trap, name="blueberry-shell-test"):
        if not shutil.which("bash"):
            self.skipTest("needs Bash")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            term = self.terminal(None, "bash", root, root/"cache", enhanced=False)
            try:
                term.cancel()
                term.write(b"trap '" + trap + b"' EXIT; printf 'BB%s\\n' ARMED\r")
                term.read(b"BBARMED")
                (term.session/name).mkdir()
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
        with self.assertRaisesRegex(RuntimeError, "left a session behind"):
            self.run_exit(b"true", "bb-sh-test")


if __name__ == "__main__":
    unittest.main()
