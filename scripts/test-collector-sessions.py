"""Exercise public edits only. No review, sealed data or peer installation is needed."""

import argparse
from pathlib import Path
import runpy
from types import SimpleNamespace

CHECK = runpy.run_path(str(Path(__file__).with_name("collect-zsh-holdout.py")))
TRIAL, AUDIT = CHECK["TRIAL"], CHECK["AUDIT"]
CASES = [
    ("git sw", "switch", "", ["git switch"]),
    ("git sw", "switch", " --", ["git switch --"]),
    ("grep --ig", "--ignore-case", "", ["grep --ignore-case"]),
    ("python -m pip ins", "install", "", ["python -m pip install"]),
    ("conda env exp", "export", "", ["conda env export"]),
    ("ros2 ru", "run", "", ["ros2 run"]),
    ("cd ./项", "项目 文件", "", ["cd './项目 文件/'", "cd ./项目\\ 文件/"]),
]


def exercise(exe, shell, lang, mode):
    cases = CASES[:]
    if shell == "pwsh":
        cases = cases[:-1] + [
            ("cd ./项", "项目 文件", "", ['cd "./项目 文件/"']),
            ("Get-Ch", "Get-ChildItem", "", ["Get-ChildItem"]),
            ("Get-Date | Get-Ch", "Get-ChildItem", "", ["Get-Date | Get-ChildItem"]),
            # Send the prefix and enough Ctrl+B keys in one write to
            # exercise a deferred render ending in a cursor movement.
            ("Get-Item -ea:Si", "-ea:SilentlyContinue", " | Out-String",
             ["Get-Item -ea:SilentlyContinue | Out-String"]),
        ]
    tasks = [dict(id=n, typed=typed, labels=[label], suffix=suffix, buffers=buffers,
                  path=typed.startswith("cd "))
             for n, (typed, label, suffix, buffers) in enumerate(cases, 1)]
    args = SimpleNamespace(setup="fresh", exe=exe)
    rows = CHECK["session"](args, mode, lang, tasks, shell=shell, directories=["项目 文件"])
    assert len(rows) == len(tasks)
    for t, row in zip(tasks, rows):
        score = AUDIT["observation"](t, mode, row)
        assert score["top3"] and score["correct"], (shell, mode, lang, t["typed"], row)
    print(shell, mode, lang, len(rows), "edits verified", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("--shell", choices=["bash", "zsh", "fish", "pwsh"])
    parser.add_argument("--mode", choices=["manual", "auto"])
    parser.add_argument("--language", choices=["zh-CN", "en-US"])
    opts = parser.parse_args()
    exe = opts.executable.resolve(strict=True)
    for editor in [opts.shell] if opts.shell else ("bash", "zsh", "fish"):
        for name in [opts.mode] if opts.mode else ("manual", "auto"):
            for lang in [opts.language] if opts.language else ("zh-CN", "en-US"):
                exercise(exe, editor, lang, name)
