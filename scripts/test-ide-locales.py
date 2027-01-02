"""Verify localized visible text and the unsubmitted buffer on the same input."""
import argparse
from contextlib import contextmanager
from pathlib import Path
import runpy
import tempfile

from unix_ide_fixture import fixture
from unix_pwsh_screen import TerminalScreen


@contextmanager
def editor_session(exe, shell, root, **ui):
    adapter = shell if shell in ("zsh", "pwsh") else "overlay"
    test = runpy.run_path(str(Path(__file__).with_name(f"test-{adapter}-ide.py")))
    if shell == "pwsh":
        editor = test["Session"](exe, root, **ui)
    else:
        fixture(root)
        if shell == "zsh":
            editor = test["Editor"](exe, root, False, **ui)
        else:
            editor = test["Editor"](exe, shell, root, **ui)
    try:
        if shell == "pwsh":
            editor.send(marker=b"bb> ", timeout=12)
        else:
            editor.send(b"", test.get("READY", b"bb> "), wait=12)
        editor.send()
        yield editor
    finally:
        editor.close()


def check(exe, shell, root, language, descriptions):
    with editor_session(exe, shell, root, language=language, descriptions=descriptions) as editor:
        # A user completer with no Blueberry candidates still owns Tab.
        # Fish can already show the completion in gray. Inspect its real
        # buffer to distinguish that native suggestion from an insertion.
        # A menu for the earlier "b" prefix is valid. Force that frame,
        # then verify it has actually disappeared on the final input.
        # Searching all historical PTY bytes would count a cleared frame.
        if shell == "pwsh":
            editor.send("b", b"F7 ")
            editor.send("bnative blue-n")
            editor.send()
            screen = editor.screen
        else:
            terminal = TerminalScreen(126, 38)
            terminal.feed(editor.send("b", b"F7 ", wait=5))
            terminal.feed(editor.send("bnative blue-n"))
            terminal.feed(editor.send(wait=.12))
            screen = terminal.screen
        remaining = [row for row in screen.display if "F7 " in row or "› " in row]
        assert not remaining, (shell, language, descriptions, remaining)
        editor.check("bbnative blue-n")
        editor.send(b"\t")
        editor.check("bbnative blue-native-option")
        if shell == "pwsh":
            editor.cancel()
        elif shell == "zsh":
            editor.new()
        else:
            editor.send(b"\025")
        for typed, value, zh, en in [
            ("conda env exp", "export", "导出环境定义", "Export the environment"),
            ("python -m pip install --req", "--requirement", "从文件读取依赖", "Read requirements"),
            ("conda remove --al", "--all", "删除整个目标环境", "Delete the entire environment"),
        ]:
            if shell == "pwsh":
                editor.show(typed, value)
                screen = editor.screen
            else:
                terminal = TerminalScreen(126, 38)
                terminal.feed(editor.send(typed, b"F7 ", wait=5))
                terminal.feed(editor.send(wait=.12))
                screen = terminal.screen
            visible = "\n".join(row.rstrip() for row in screen.display)
            selected = [row for row in screen.display if "›" in row]
            assert len(selected) == 1 and value in selected[0], (typed, selected)
            assert ("Tab Insert" if language == "en-US" else "Tab 填入") in visible, visible
            expected, other = (en, zh) if language == "en-US" else (zh, en)
            assert (expected in visible) == descriptions and other not in visible, visible
            editor.send(b"\t")
            editor.check(typed.rsplit(" ", 1)[0] + " " + value)
            if shell == "pwsh":
                editor.cancel()
            elif shell == "zsh":
                editor.new()
            else:
                editor.send(b"\025")
        check_form(editor, shell, language)


def check_form(editor, shell, language):
    terminal = editor.terminal if shell == "pwsh" else TerminalScreen(126, 38)

    def key(keys, expected, step=None):
        # Only advance a form when the alternative screen owns the input.
        if keys == b"\r":
            assert terminal.primary is not None
        if shell == "pwsh":
            editor.send(keys, expected.encode(), timeout=5)
            editor.send()
        else:
            terminal.feed(editor.send(keys, expected.encode(), wait=5))
            terminal.feed(editor.send(wait=.08))
        if expected.startswith("\033"):
            return
        rows = terminal.screen.display
        assert any("›" in row and expected in row for row in rows), (shell, expected, rows[:7])
        if step:
            assert any(step in row for row in rows), (shell, step, rows[:7])

    open_hub, close_hub = "\033[?1049h", "\033[?1049l"
    key(b"\033[18~", open_hub)
    key(b"yxjd", "Run a ROS 2 node" if language == "en-US" else "运行 ROS 2 节点")
    key(b"\t", "demo_nodes_cpp", "1/2")
    key(b"\r", "talker", "2/2")
    key(b"\033[Z", "demo_nodes_cpp", "1/2")
    key(b"\r", "talker", "2/2")
    key(b"\r", close_hub)
    assert terminal.primary is None
    editor.check("ros2 run demo_nodes_cpp talker")
    # A new form never erases the original buffer if the user cancels.
    key(b"\033[18~", open_hub)
    key(b"yxqdwj", "Launch a ROS 2 application" if language == "en-US" else "启动 ROS 2 应用")
    key(b"\t", "composition", "1/2")
    key(b"\r", "composition_demo.launch.py", "2/2")
    key(b"\033", close_hub)
    assert terminal.primary is None
    editor.check("ros2 run demo_nodes_cpp talker")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("shell", nargs="+", choices=["bash", "fish", "zsh", "pwsh"])
    args = parser.parse_args()
    for shell in args.shell:
        for language in ("zh-CN", "en-US"):
            for descriptions in (True, False):
                print(shell, language, "descriptions", descriptions, flush=True)
                with tempfile.TemporaryDirectory(prefix="bb-locale-") as td:
                    check(str(args.exe.resolve()), shell, Path(td), language, descriptions)
