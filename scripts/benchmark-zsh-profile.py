"""Compare two ZLE builds with fixed inputs in clean or opt-in everyday profiles.

The daily run sources the user's .zshrc. It needs Conda base, ROS 2 demo
packages and the author's test bindings. The files only contain known
inputs, setup metadata, program digests, counts and numeric timings.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import runpy
import subprocess
import tempfile

from unix_ide_fixture import cases, fixture

ZLE = runpy.run_path(str(Path(__file__).with_name("test-zsh-ide.py")))
INPUTS = ("conda activate b", "python -m pip install --req", "ros2 launch composition comp")


def digest(exe):
    return hashlib.sha256(exe.read_bytes()).hexdigest()


def run(args, out):
    builds = {"base": args.base.resolve(), "candidate": args.candidate.resolve()}
    checksums = {name: digest(path) for name, path in builds.items()}
    if checksums["base"] == checksums["candidate"]:
        raise ValueError("Expected different baseline and candidate programs")
    groups = []
    expected = dict(cases(args.daily))
    report = dict(started_utc=datetime.now(timezone.utc).isoformat(), sha256=checksums,
                  zsh=subprocess.check_output(["/usr/bin/zsh", "--version"], text=True).strip(),
                  daily=args.daily, language="zh-CN", terminal="pty/xterm-256color", columns=126, rows=38,
                  samples=30, task_order=INPUTS, groups=groups, completed=False)
    try:
        for name in ("base", "candidate", "candidate", "base"):
            if digest(builds[name]) != checksums[name]:
                raise ValueError("Program changed during the comparison")
            group = dict(build=name, visible_ms={}, accepted={})
            groups.append(group)
            with tempfile.TemporaryDirectory(prefix="bb-zle-profile-") as tmp:
                root = Path(tmp)
                fixture(root)
                editor = ZLE["Editor"](str(builds[name]), root, args.daily)
                try:
                    editor.send(until=ZLE["READY"], wait=20)
                    for prefix in INPUTS:
                        rows = group["visible_ms"][prefix] = []
                        group["accepted"][prefix] = 0
                        edit = expected[prefix]
                        for _ in range(report["samples"]):
                            rows.append(editor.select(prefix, edit.split()[-1]))
                            editor.send(ZLE["TAB"])
                            editor.check(edit, False)
                            group["accepted"][prefix] += 1
                            editor.new()
                        print(name, prefix, "P95", sorted(rows)[28], flush=True)
                finally:
                    editor.close()
        report["completed"] = all(digest(p) == checksums[n] for n, p in builds.items())
        if not report["completed"]:
            raise ValueError("Program changed during the comparison")
    finally:
        json.dump(report, out, ensure_ascii=False, indent=2)
        out.write("\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--daily", action="store_true", help="Source your existing .zshrc inside the PTY")
    args = parser.parse_args()
    with args.output.open("x", encoding="utf-8") as out:
        run(args, out)
