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
