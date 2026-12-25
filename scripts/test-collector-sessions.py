"""Exercise public edits only. No review, sealed data or peer installation is needed."""

import argparse
import os
from pathlib import Path
import runpy
import shutil
import sys
import traceback
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[1]
WINDOWS = os.name == "nt"
if WINDOWS:
    sys.path.insert(0, str(ROOT / "docs/validation/powershell"))
    import holdout_windows
    AUDIT = holdout_windows.AUDIT
else:
    CHECK = runpy.run_path(str(Path(__file__).with_name("collect-zsh-holdout.py")))
    AUDIT = CHECK["AUDIT"]

GIT_SWITCH = ("git sw", "switch", "", ["git switch"])
UNIX = [
    GIT_SWITCH,
    ("git sw", "switch", " --", ["git switch --"]),
    ("grep --ig", "--ignore-case", "", ["grep --ignore-case"]),
    ("python -m pip ins", "install", "", ["python -m pip install"]),
    ("conda env exp", "export", "", ["conda env export"]),
    ("ros2 ru", "run", "", ["ros2 run"]),
    ("git restore --pathspec-from-file=paths.txt --pathspec-file", "--pathspec-file-nul", "",
     ["git restore --pathspec-from-file=paths.txt --pathspec-file-nul"]),
]
POSIX_PATH = ("cd ./项", "项目 文件", "", ["cd './项目 文件/'", "cd ./项目\\ 文件/"])
PYTHON = [
    ("python3 -X dev -m http.server --dir", "--directory", "", ["python3 -X dev -m http.server --directory"]),
    ("python -m json.tool --no-en", "--no-ensure-ascii", "", ["python -m json.tool --no-ensure-ascii"]),
    ("python -m pip install --req", "--requirement", "", ["python -m pip install --requirement"]),
    ("conda run --li", "--live-stream", "", ["conda run --live-stream"]),
    ("pip3 show --iso", "--isolated", "", ["pip3 show --isolated"]),
]
PIPELINE = [
    # Send the prefix and enough Ctrl+B keys in one write to exercise
    # a deferred render ending in a cursor movement.
    ("Get-Item -ea:Si", "-ea:SilentlyContinue", " | Out-String",
     ["Get-Item -ea:SilentlyContinue | Out-String"]),
    ("Get-Date | Get-Ch", "Get-ChildItem", "", ["Get-Date | Get-ChildItem"]),
]
TOP = ("Sort-Object -To", "-Top", "", ["Sort-Object -Top"])


def public_cases(shell):
    if WINDOWS:
        # Only PowerShell 7 has the LP alias. In 5.1 fuzzy matching
        # must show the full name, and PSPath is legal on both.
        label = "-LP" if shell == "pwsh" else "-LiteralPath"
        return [
            GIT_SWITCH, *PYTHON, *PIPELINE,
            ("Get-Content -LP", label, "", ["Get-Content " + label]),
            ("Get-Item -LP", label, "", ["Get-Item " + label]),
            ("Get-Item -PSPath", "-PSPath", "", ["Get-Item -PSPath"]),
            TOP if shell == "pwsh" else ("Get-HotFix -De", "-Description", "", ["Get-HotFix -Description"]),
        ]
    cases = UNIX + PYTHON
    if shell != "pwsh":
        return cases + [POSIX_PATH]
    return cases + [
        ("cd ./项", "项目 文件", "", ['cd "./项目 文件/"']),
        ("Get-Ch", "Get-ChildItem", "", ["Get-ChildItem"]),
        *PIPELINE, TOP,
    ]


def editors(opts):
    if not WINDOWS:
        for name in [opts.shell] if opts.shell else ("bash", "zsh", "fish"):
            yield name, SimpleNamespace(setup="fresh", exe=opts.executable)
        return
    for name in [opts.shell] if opts.shell else ("powershell", "pwsh"):
        shell = shutil.which(name + ".exe")
        if not shell:
            raise FileNotFoundError(f"Missing {name}.exe")
        versions = ("2.0.0", "2.4.5") if name == "powershell" else ("2.4.5",)
        for version in versions:
            yield name, SimpleNamespace(exe=opts.executable, relay=opts.relay.resolve(strict=True),
                                        version=version, shell=Path(shell), tool=[])


def explain_startup(error):
    # The registered comparison runner is frozen. On a public test failure
    # inspect its last screen without wrapping or retrying a timed operation.
    # Never log paths, commands, terminal output or the child environment.
    for frame, _ in traceback.walk_tb(error.__traceback__):
        if frame.f_code is not holdout_windows.session.__code__:
            continue
        term = frame.f_locals.get("term")
        if term is None:
            break
        rows = term.view()
        screen = " ".join(rows).casefold()
        markers = {
            "prompt": "ps ",
            "setup": "init.ps1",
            "target": "target>",
            "policy": "running scripts is disabled",
            "denied": "unauthorizedaccess",
            "missing": "commandnotfound",
            "module": "psreadline",
            "editor-option": "set-psreadlineoption",
            "editor-key": "set-psreadlinekeyhandler",
            "write": "writealltext",
            "command": "not recognized",
            "language": "constrainedlanguage",
            "unsigned": "not digitally signed",
            "bootstrap": "direct.ps1",
            "history": "history.txt",
            "parser": "parsererror",
            "continuation": ">>",
            "error": "fullyqualifiederrorid",
        }
        flags = [key for key, marker in markers.items() if marker in screen]
        print("ConPTY setup", len(rows), "rows", term.frames, "frames", flags, flush=True)
        break


def exercise(args, shell, lang, mode):
    tasks = [dict(id=n, typed=typed, labels=[label], suffix=suffix, buffers=buffers,
                  path=typed.startswith("cd "))
             for n, (typed, label, suffix, buffers) in enumerate(public_cases(shell), 1)]
    if WINDOWS:
        rows = []
        shell += "/" + args.version
        try:
            holdout_windows.session(args, lang, mode, tasks, rows, [])
        except ValueError as error:
            if str(error) in ("No console", "No fixture prompt"):
                print(shell, mode, lang, "setup failed", flush=True)
                explain_startup(error)
            raise
    else:
        rows = CHECK["session"](args, mode, lang, tasks, shell=shell, directories=["项目 文件"])
    if len(rows) != len(tasks):
        raise RuntimeError(f"Incomplete {shell} {lang} {mode} session")
    for task, row in zip(tasks, rows):
        score = AUDIT["observation"](task, mode, row)
        if not (score["top3"] and score["correct"]):
            raise AssertionError((shell, mode, lang, task["typed"], row))
    print(shell, mode, lang, len(rows), "edits verified", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("--shell", choices=["powershell", "pwsh"] if WINDOWS else ["bash", "zsh", "fish", "pwsh"])
    if WINDOWS:
        parser.add_argument("--relay", type=Path, default=ROOT / "target/debug/examples/paired_conpty.exe")
    parser.add_argument("--mode", choices=["manual", "auto"])
    parser.add_argument("--language", choices=["zh-CN", "en-US"])
    opts = parser.parse_args()
    opts.executable = opts.executable.resolve(strict=True)
    for editor, config in editors(opts):
        for name in [opts.mode] if opts.mode else ("manual", "auto"):
            for lang in [opts.language] if opts.language else ("zh-CN", "en-US"):
                exercise(config, editor, lang, name)
