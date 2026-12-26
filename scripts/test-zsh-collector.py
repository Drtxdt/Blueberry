"""Public Unix editor frames and session dispatch. Run with python3-pyte."""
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
        self.waits = []

    def write(self, data):
        self.sent.append(data)
        self.received += 1
        return self.received

    def read(self, expected, timeout=5, partial=False):
        self.waits.append(timeout)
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
    def test_slow_prefix_wait_is_outside_the_final_keystroke(self):
        term = Replay([b"git"], [b" s --"], [], [ECHO + OLD], [CAPTURE], [])
        row = CHECK["observe"](term, "auto", TASK)
        self.assertEqual(term.waits[:4], [.18, 20, .18, 1.5])
        self.assertEqual(row["visible_ns"], 1)
        self.assertEqual(row["after_input_ns"], 0)
        self.assertEqual(row["buffer"], "git switch --")

    def test_synchronous_provider_still_times_out_after_prefix_recovery(self):
        term = Replay([b"gi"], [b"t", b" s --"], [], [ECHO], [CAPTURE], [])
        row = CHECK["observe"](term, "rfig", TASK)
        self.assertEqual(term.waits[:4], [.18, 20, .18, 1.5])
        self.assertEqual(term.sent, [PREFIX + b"\x02" * 3, b"w", TRIAL["CAPTURE"]])
        self.assertTrue(row["timed_out"])
        self.assertEqual(AUDIT["observation"](TASK, "rfig", row)["correct"], 0)

    def test_incomplete_or_replaced_prefix_cannot_trigger_a_trial(self):
        for frames in [([b"gi"], []), ([b"gi"], [b"t s --"], [b"x"])]:
            with self.subTest(frames=frames), self.assertRaisesRegex(ValueError, "Prefix not visible"):
                term = Replay(*frames)
                CHECK["observe"](term, "auto", TASK)
            self.assertEqual(term.sent, [PREFIX + b"\x02" * 3])

    def test_compinit_drops_unsafe_directory_and_keeps_system_completion(self):
        import shutil
        import subprocess

        with tempfile.TemporaryDirectory() as fd:
            # The enclosing directory stays private. Only the nested fixture
            # gets the unsafe mode checked by compaudit.
            loose = Path(fd) / "loose"
            loose.mkdir()
            (loose / "_untrusted").write_text("#compdef bb_untrusted\nreturn 1\n")
            loose.chmod(0o702)
            zsh = shutil.which("zsh")
            env = dict(HOME=fd, PATH="/usr/bin:/bin", TERM="xterm-256color")
            fpath = subprocess.check_output([zsh, "-dfc", 'print -rn -- "$FPATH"'],
                                            cwd=fd, env=env, timeout=8, text=True)
            env["FPATH"] = str(loose) + ":" + fpath
            TRIAL["bench"]["prepare_zsh_comparison"](Path(fd), env)
            self.assertEqual(env["skip_global_compinit"], "1")
            verify = '[[ -z ${_comps[bb_untrusted]-} && -n ${_comps[git]-} ]]'
            # Exercise the actual system startup files too. The previous
            # -dfc test could not see the earlier distro prompt.
            for flags, script in [("-ic", verify), ("-dfc", TRIAL["bench"]["COMPINIT"] + " && " + verify)]:
                result = subprocess.run([zsh, flags, script], timeout=8, text=True, env=env, cwd=fd,
                                        stdin=subprocess.DEVNULL, capture_output=True)
                self.assertNotIn("compinit:", result.stdout + result.stderr)
                self.assertEqual(result.returncode, 0, result.stderr)
            self.assertFalse(list(Path(fd).glob(".zcompdump*")))

    def test_shell_specific_setup_and_trigger(self):
        for shell, check in [("zsh", "source"), ("bash", "bind -X"), ("fish", "bind tab")]:
            with self.subTest(shell=shell):
                script = TRIAL["bridge_script"](shell, "psc-tab")
                self.assertIn("PSCompletions." + shell, script)
                self.assertIn(check, script)
                bound = TRIAL["bridge_script"](shell, "psc-f6")
                self.assertTrue(bound.startswith(script))
                self.assertIn("_psc_complete", bound[len(script):])
                self.assertEqual(CHECK["fixture_script"](shell, "plain", "psc-tab"), b"")
                setup = CHECK["fixture_script"](shell, "jammy-humble", "psc-tab")
                self.assertIn(b"ros2 --help", setup)
                self.assertIn(b'test ! -s "$HOME/.ros-cli-errors"', setup)
                self.assertIn(b"conda activate base", setup)
                if shell == "fish":
                    self.assertIn(b"string split0", setup)
                    self.assertIn(b"conda.fish", setup)
                else:
                    self.assertIn(b"setup." + shell.encode(), setup)

    def test_arbitrary_init_and_unsupported_pairs_blocked(self):
        for args in (("bash", "plain", "rfig"), ("fish", "plain", "rfig"),
                     ("bash", "x; exit", "psc-tab"), ("fish -c foo", "plain", "psc-tab")):
            with self.assertRaises(ValueError):
                CHECK["fixture_script"](*args)

    def test_python_fixture_preserves_conda_and_ros_for_both_sides(self):
        fixture = CHECK["fixture_script"]
        for shell in ("fish", "zsh", "bash", "pwsh"):
            setup = fixture(shell, "jammy-humble-py310", "psc-f6")
            self.assertEqual(setup, fixture(shell, "jammy-humble-py310", "auto"))
            for part in (b"/candidate/venv/bin/python3", b"/candidate/venv/bin/pip3",
                         b"conda activate base", b"ros2 --help"):
                self.assertIn(part, setup)
            self.assertEqual(shell == "bash", b"bash_completion" in setup)
            self.assertEqual(shell == "bash", b"_completion_loader" in setup)

    def test_each_shell_uses_its_own_editor_capture(self):
        from types import SimpleNamespace
        from unittest.mock import MagicMock, patch

        for shell, marker, auto in [("fish", b"commandline -b", "fish-auto"),
                                    ("bash", b"READLINE_LINE", "bash-auto"), ("zsh", b"$BUFFER", "zle")]:
            for mode in ("manual", "auto"):
                with self.subTest(shell=shell, mode=mode):
                    term = MagicMock()
                    factory = MagicMock(return_value=term)
                    with patch.dict(TRIAL["bench"], Terminal=factory):
                        TRIAL["session"](SimpleNamespace(setup="fresh", exe="/fake"), mode, "en-US", [],
                                         prepare=lambda p: None, observe=CHECK["observe"], shell=shell)
                    self.assertEqual(factory.call_args.args[1], auto if mode == "auto" else shell)
                    self.assertEqual(factory.call_args.kwargs["zsh_compinit"], shell == "zsh")
                    self.assertIn(marker, term.write.call_args.args[0])
                    term.close.assert_called_once()

    def test_no_automatic_credit_for_stale_list_and_only_echoed_input(self):
        old = OLD + "\r\n│  icon show      │".encode()
        term = Replay([PREFIX + old], [ECHO], [b"\x1dgit sw --\x1e"], [])
        row = CHECK["observe"](term, "auto", TASK)
        self.assertEqual(row["labels"], [])
        self.assertNotIn("visible_ns", row)
        self.assertNotIn("accept_ns", row)
        self.assertEqual(term.sent, [PREFIX + b"\x02" * 3, b"w", TRIAL["CAPTURE"]])

    def test_fish_keyboard_modes_never_become_edit_text(self):
        off = b"\x1b[?2004l\x1b[>4;0m\x1b[=0u\x1b>"
        on = b"\x1b[?2004h\x1b[>4;1m\x1b[=5u\x1b="
        edit = b"BB> " + off + b"0" + on + b"5" + off + b"u" + on
        for i in range(len(edit) + 1):
            screen = TRIAL["TerminalScreen"](120, 30)
            screen.feed(edit[:i])
            screen.feed(edit[i:])
            self.assertTrue(CHECK["edit_visible"](screen.screen, "fish", "05u", ""), i)
            self.assertEqual(TRIAL["line_at"](screen.screen, 0).rstrip(), "BB> 05u")
        for byte in b"\x1b[?1049h" + on + b"x" + off + b"\x1b[?1049l\x1b[1D":
            screen.feed(bytes([byte]))
        self.assertIsNone(screen.primary)
        self.assertFalse(CHECK["edit_visible"](screen.screen, "fish", "05u", ""))
        self.assertTrue(CHECK["edit_visible"](screen.screen, "fish", "05", "u"))

    def test_fish_ghost_text_requires_the_actual_cursor(self):
        screen = TRIAL["TerminalScreen"](120, 30)
        screen.feed("BB> git settings.toml\r\x1b[9C".encode())
        self.assertTrue(CHECK["edit_visible"](screen.screen, "fish", "git s", ""))
        self.assertFalse(CHECK["edit_visible"](screen.screen, "fish", "git se", ""))
        self.assertFalse(CHECK["edit_visible"](screen.screen, "zsh", "git s", ""))
        screen.feed("\r\x1b[KBB> cd 项目 文件\r\x1b[9C".encode())
        self.assertTrue(CHECK["edit_visible"](screen.screen, "fish", "cd 项", "目 文件"))

    def test_overlay_echo_and_clear_are_not_a_visible_selection(self):
        frame = b"\x1b7\x1b[1B\x1b[1G\x1b[2K"
        for shell in ("bash", "fish", "pwsh"):
            with self.subTest(shell=shell):
                prefix = PREFIX + b"\x1b[3D\x1b7" + OLD + b"\x1b8"
                echo = ECHO + b"\x1b[3D"
                term = Replay([prefix], [echo, frame + b"\x1b8",
                              frame + OLD[2:], b"\x1b[0m\x1b8"], [CAPTURE], [])
                term.shell = shell
                row = CHECK["observe"](term, "auto", TASK)
                self.assertEqual(row["visible_ns"], 4)
                self.assertFalse(row["retained"])
                self.assertEqual(term.sent[-2:], [b"\t", TRIAL["CAPTURE"]])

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

    def test_trailing_space_needs_a_cursor_witness(self):
        task = dict(TASK, typed="git ", suffix="", buffers=["git switch"])
        for shell in ("zsh", "bash", "fish", "pwsh"):
            with self.subTest(shell=shell):
                term = Replay([b"git"], [b"\x1b[0m", b" "],
                              ["\x1b[?1049h\r\n▍> switch".encode()],
                              [TRIAL["bench"]["END"]], [b"\x1dgit switch\x1e"], [])
                term.shell = shell
                row = CHECK["observe"](term, "psc-f6", task)
                self.assertEqual(row["after_input_ns"], 3)

    def test_observe_moves_from_selection_and_keeps_first_visibility(self):
        for initial, moved, key in [
            ("▍  switch\r\n▍> sweep", "▍> switch\r\n▍  sweep", b"\x1b[A"),
            ("▍  swap\r\n▍> sweep\r\n▍  switch", "▍  swap\r\n▍  sweep\r\n▍> switch", b"\x1b[B"),
        ]:
            with self.subTest(key=key):
                menu = b"\x1b[?1049h\r\n" + initial.encode()
                term = Replay([PREFIX], [ECHO], [menu], [b"\x1b[2;1H" + moved.encode()],
                              [TRIAL["bench"]["END"]], [CAPTURE], [])
                row = CHECK["observe"](term, "psc-f6", TASK)
                self.assertEqual(term.sent[-3:], [key, b"\r", TRIAL["CAPTURE"]])
                self.assertEqual(row["visible_ns"], 1)
                self.assertEqual(AUDIT["observation"](TASK, "psc-f6", row)["correct"], 1)

    def test_ambiguous_highlight_cannot_confirm_a_peer_selection(self):
        menu = "\x1b[?1049h\r\n▍> switch\r\n▍> sweep".encode()
        term = Replay([PREFIX], [ECHO], [menu], [TRIAL["bench"]["END"]],
                      [b"\x1dgit sw --\x1e"], [])
        row = CHECK["observe"](term, "psc-tab", TASK)
        self.assertEqual(term.sent[-2:], [b"\x03", TRIAL["CAPTURE"]])
        self.assertEqual(row["visible_ns"], 1)
        self.assertNotIn("accept_ns", row)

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
        term = Replay([PREFIX], [ECHO], ["\r\n▍> switch".encode()], [], [b"\x1dgit sw --\x1e"], [])
        row = CHECK["observe"](term, "psc-tab", TASK)
        self.assertNotIn(b"\r", term.sent)
        self.assertNotIn("accept_ns", row)
        self.assertEqual(AUDIT["observation"](TASK, "psc-tab", row)["correct"], 0)

    def test_late_picker_is_cancelled_and_late_insertion_cannot_score(self):
        menu = "\x1b[?1049h\r\n▍> switch".encode()
        term = Replay([PREFIX], [ECHO], [], [menu], [TRIAL["bench"]["END"]],
                      [b"\x1dgit sw --\x1e"], [])
        row = CHECK["observe"](term, "psc-tab", TASK)
        self.assertEqual(term.sent[-2:], [b"\x03", TRIAL["CAPTURE"]])
        self.assertTrue(row["timed_out"])
        self.assertNotIn("visible_ns", row)
        self.assertEqual(row["labels"], [])
        term = Replay([PREFIX], [ECHO], [], [b"\rBB> git switch --"], [CAPTURE], [])
        row = CHECK["observe"](term, "psc-f6", TASK)
        self.assertEqual(row["buffer"], "git switch --")
        self.assertIsNone(AUDIT["observation"](TASK, "psc-f6", row)["trigger_buffer"])

    def test_fish_ghost_does_not_trigger_capture_inside_peer(self):
        task = dict(TASK, typed="grep --ig", suffix="", buffers=["grep --ignore-case"], labels=["--ignore-case"])
        initial = b"grep --ignore-case \r\x1b[12C"
        echo = b"\r\x1b[13C"
        menu = "\x1b[?1049h\r\n▍> --ignore-case".encode()
        term = Replay([initial], [echo], [b"\x1b[?2004l", menu],
                      [TRIAL["bench"]["END"]], [b"\x1dgrep --ignore-case \x1e"], [])
        term.shell = "fish"
        row = CHECK["observe"](term, "psc-tab", task)
        self.assertEqual(term.sent[-2:], [b"\r", TRIAL["CAPTURE"]])
        self.assertEqual(row["visible_ns"], 2)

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

    def test_pwsh_uses_psreadline_and_an_explicit_environment(self):
        import pwsh_observer
        from types import SimpleNamespace
        from unittest.mock import MagicMock, patch

        setup = CHECK["fixture_script"]("pwsh", "jammy-humble", "psc-f6")
        self.assertIn(b"ros2 --help", setup)
        self.assertIn(b"conda activate base", setup)
        term = MagicMock()
        factory = MagicMock(return_value=term)
        with patch.dict(TRIAL["bench"], Terminal=factory):
            CHECK["session"](SimpleNamespace(exe="/fake"), "auto", "zh-CN", [],
                             shell="pwsh", initialize=setup)
            self.assertEqual(factory.call_args.args[1], "pwsh-auto")
            self.assertTrue(factory.call_args.kwargs["enhanced"])
            self.assertIn("::GetBufferState", pwsh_observer.PROFILE)
            term.write.assert_called_once_with(b". ./observer.ps1\r")
            term.close.assert_called_once()
            with self.assertRaises(ValueError):
                CHECK["session"](SimpleNamespace(exe="/fake"), "auto", "zh-CN", [],
                                 shell="pwsh", initialize=b"exit")
            self.assertEqual(factory.call_count, 1)

    def test_pwsh_unexpected_enter_never_counts_as_a_confirmation(self):
        import pwsh_observer

        menu = "\x1b[?1049h\r\n▍> switch".encode()
        term = Replay([PREFIX], [ECHO], [menu], [TRIAL["bench"]["END"]],
                      [pwsh_observer.REJECTED + CAPTURE])
        term.shell = "pwsh"
        with self.assertRaises(ValueError):
            CHECK["observe"](term, "psc-tab", TASK)

    def test_pwsh_rejects_a_surrogate_pair_in_the_suffix_before_typing(self):
        term = Replay()
        term.shell = "pwsh"
        with self.assertRaises(ValueError):
            CHECK["observe"](term, "manual", dict(TASK, suffix=" 🍇"))
        self.assertFalse(term.sent)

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
