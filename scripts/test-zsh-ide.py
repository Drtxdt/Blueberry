"""Black-box tests for the live ZLE editor. No test line is ever submitted.

The opt-in --daily run sources the existing .zshrc. Its expectations require
the author's Conda base and ROS Humble demo packages. No profile is modified.
"""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import pty
import re
import select
import signal
import struct
import tempfile
import termios
import time

F6, F9, F10 = b"\033[17~", b"\033[20~", b"\033[21~"
TAB, DOWN, RIGHT, ESC = b"\t", b"\033[B", b"\033[C", b"\033"
END = b"\033[?1049l"
READY = b"\033]9009;editor-ready\007"
PROFILE = r"""
unset HISTFILE
SAVEHIST=0
unsetopt INC_APPEND_HISTORY SHARE_HISTORY
# Bracketed paste is a terminal preference, not an editor lifecycle event.
_bb_test_ready() { printf '\033]9009;editor-ready\007' }
autoload -Uz add-zle-hook-widget
add-zle-hook-widget line-init _bb_test_ready
_bb_test_read() {
    local cols=0
    [[ $POSTDISPLAY == *'│'*'│'*'│'* ]] && cols=1
    print -rn -- "$CURSOR"$'\0'"$cols"$'\0'"$BUFFER" >| "$BB_CASE/line"
    printf '\033]9009;read\007'
}
_bb_test_change() {
    if [[ -n $BB_REAL ]]; then
        if [[ $CONDA_DEFAULT_ENV == base ]]; then
            conda deactivate
        else
            conda activate base
        fi
    elif [[ $CONDA_DEFAULT_ENV == base ]]; then
        export CONDA_DEFAULT_ENV=other CONDA_PREFIX="$BB_CASE/other"
        # The runner itself can have /usr/bin/python. Keep the python3-only
        # fixture independent of the distribution and installed aliases.
        export PATH="$CONDA_PREFIX/bin"
        unset AMENT_PREFIX_PATH
    else
        export CONDA_DEFAULT_ENV=base CONDA_PREFIX="$BB_CASE/base"
        export PATH="$CONDA_PREFIX/bin:/usr/bin:/bin" AMENT_PREFIX_PATH="$BB_CASE/ros"
    fi
    zle .send-break
}
zle -N _bb_test_read
zle -N _bb_test_change
bindkey $'\e[21~' _bb_test_read
bindkey $'\e[20~' _bb_test_change
"""
CLEAN = r"""
export CONDA_DEFAULT_ENV=base CONDA_PREFIX="$BB_CASE/base" CONDA_EXE="$BB_CASE/base/bin/conda"
export PATH="$CONDA_PREFIX/bin:/usr/bin:/bin" AMENT_PREFIX_PATH="$BB_CASE/ros"
conda() { :; }
alias grep='grep --color=auto'
"""
DAILY = r"""
unset ZDOTDIR
source "$HOME/.zshrc"
"""


def fixture(root):
    for name in ["base/bin/python", "base/bin/ros2", "other/bin/python3",
                 "ros/lib/demo_nodes_cpp/talker"]:
        file = root / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text("exit 23\n")
        file.chmod(0o755)
    for name in ["base/conda-meta/history", "other/conda-meta/history",
                 "base/lib/python3.10/site-packages/ide_orchid/__main__.py",
                 "base/lib/python3.10/site-packages/pip/__main__.py",
                 "other/lib/python3.10/site-packages/ide_tangerine/__main__.py",
                 "ros/share/ament_index/resource_index/packages/demo_nodes_cpp",
                 "ros/share/ament_index/resource_index/packages/composition",
                 "ros/share/composition/launch/composition_demo.launch.py", "notes.txt"]:
        file = root / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.touch()
    (root / "项目 文件").mkdir()


class Editor:
    def __init__(self, exe, root, daily):
        self.root = root
        self.daily = daily
        (root / ".zshrc").write_text((DAILY if daily else CLEAN) + PROFILE)
        cfg = root / "settings.toml"
        cfg.write_text("schema_version=2\n[learning]\nenabled=false\n[history]\nprivate=true\n")
        self.pid, self.fd = pty.fork()
        if not self.pid:
            # A runner can launch the test with a blocked or ignored SIGINT.
            # Establish an ordinary foreground terminal before starting Zsh.
            signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGINT})
            signal.signal(signal.SIGINT, signal.SIG_DFL)
            attrs = termios.tcgetattr(0)
            attrs[6][termios.VINTR] = b"\003"
            termios.tcsetattr(0, termios.TCSANOW, attrs)
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 38, 126, 0, 0))
            os.chdir(root)
            env = dict(os.environ) if daily else dict(
                HOME=str(root), PATH="/usr/bin:/bin", USER="tester", SHELL="/usr/bin/zsh",
                PS1="bb> ", PROMPT="bb> ", skip_global_compinit="1",
            )
            env.update(BB_CASE=str(root), BB_REAL="1" if daily else "", LANG="C.UTF-8",
                       LC_ALL="C.UTF-8", BLUEBERRY_NO_HISTORY="1", BLUEBERRY_LANG="zh-CN",
                       XDG_CACHE_HOME=str(root/"cache"), ZDOTDIR=str(root),
                       TERM="xterm-256color", HISTFILE="/dev/null")
            os.execve(exe, [exe, "--config", str(cfg), "run", "--shell", "zsh",
                            "--integration", "enhanced"], env)

    def send(self, keys=b"", until=None, wait=.09):
        if keys:
            os.write(self.fd, keys.encode() if isinstance(keys, str) else keys)
        data = b""
        deadline = time.monotonic()+wait
        while time.monotonic() < deadline:
            if not select.select([self.fd], [], [], max(0, deadline-time.monotonic()))[0]:
                break
            data += os.read(self.fd, 65536)
            if b"\033[6n" in data:
                os.write(self.fd, b"\033[2;1R")
                data = data.replace(b"\033[6n", b"")
            if until and (until in data or until in re.sub(rb"\033\[[0-9;?]*[a-zA-Z]", b"", data)):
                break
        if until and until not in data and until not in re.sub(rb"\033\[[0-9;?]*[a-zA-Z]",b"",data):
            detail = "" if self.daily else f" in isolated PTY {data[-420:]!r}"
            raise AssertionError("missing editor marker " + repr(until) + detail)
        assert b"bad substitution" not in data and b"bad math expression" not in data
        return data

    def check(self, expected, menu=None, point=None):
        self.send(F10, b"9009;read", 2)
        pos, visible, value = (self.root/"line").read_text().split("\0", 2)
        # Never log unrelated terminal contents in a user's profile.
        if value.rstrip(" ") != expected.rstrip(" ") or int(pos) != (len(value) if point is None else point):
            detail = "" if self.daily else f" (isolated value {value!r})"
            raise AssertionError(f"edit mismatch for {expected!r}, actual length {len(value)}, cursor {pos}" + detail)
        if menu is not None:
            assert int(visible) == menu, f"unexpected menu visibility for {expected!r}"

    def new(self):
        # Clear the current edit without restarting the prompt between each
        # observation. Check real Ctrl+C separately with the menu open.
        self.send(b"\025", wait=.045)
        self.check("", False)

    def select(self, prefix, target):
        start = time.monotonic()
        data = self.send(prefix, b"F7 ", 4)
        elapsed = (time.monotonic()-start)*1000
        plain = re.sub(rb"\033\[[0-9;?]*[a-zA-Z]", b"", data)
        if target.encode() not in plain:
            data += self.send(until=target.encode(), wait=5)
            elapsed = (time.monotonic()-start)*1000
        assert "›".encode() in data
        self.send(wait=.025)
        self.check(prefix, True)
        return round(elapsed, 3)

    def close(self):
        try:
            self.send(b"\003", wait=.15)
            self.send(b"\004", wait=.2)
        except OSError:
            pass
        for _ in range(40):
            if os.waitpid(self.pid, os.WNOHANG)[0]:
                break
            time.sleep(.05)
        else:
            os.kill(self.pid, signal.SIGKILL)
            os.waitpid(self.pid, 0)
        os.close(self.fd)


def exercise(editor, daily):
    editor.send(until=READY, wait=20)
    tasks = [
        ("py", "python"), ("cond", "conda"), ("ros", "ros2"),
        ("cd ./项", "cd './项目 文件/'"), ("gre", "grep"), ("grep --ig", "grep --ignore-case"),
        ("grep -n 错误 ./no", "grep -n 错误 ./notes.txt"),
        ("python -m pi", "python -m pip"), ("conda activate b", "conda activate base"),
        ("ros2 ru", "ros2 run"), ("ros2 run demo_nodes_cp", "ros2 run demo_nodes_cpp"),
        ("ros2 run demo_nodes_cpp talk", "ros2 run demo_nodes_cpp talker"),
        ("ros2 launch composit", "ros2 launch composition"),
        ("ros2 launch composition comp", "ros2 launch composition composition_demo.launch.py"),
    ]
    if not daily:
        tasks += [("cd ~/项", "cd ~/'项目 文件/'"), ("python -m ide_orchi", "python -m ide_orchid")]
    timings = {}
    for prefix, expected in tasks:
        target = expected.split()[-1].strip("'").rstrip("/").split("/")[-1]
        print("testing", prefix, flush=True)
        timings[prefix] = editor.select(prefix, target)
        editor.send(TAB)
        editor.check(expected, False)
        editor.new()
        editor.select(prefix, target)
        editor.send(F6, target.encode(), 3)
        editor.send(TAB, END, 3)
        editor.send(wait=.08)
        editor.check(expected, False)
        editor.new()
        editor.select(prefix, target)
        editor.send(ESC, wait=.65)
        editor.check(prefix, False)
        editor.new()

    editor.select("grep --ig", "--ignore-case")
    editor.send(TAB+b"abc")
    editor.check("grep --ignore-case abc")
    editor.new()
    editor.select("grep --ig", "--ignore-case")
    # The F10 inspection widget prints its marker while it is still running.
    # Let ZLE return from that widget before sending a real terminal interrupt.
    editor.send(wait=.05)
    try:
        editor.send(b"\003", READY, 6)
    except AssertionError:
        state = termios.tcgetattr(editor.fd)
        print("SIGINT diagnostic", {"isig": bool(state[3] & termios.ISIG),
              "intr": repr(state[6][termios.VINTR]),
              "shell_foreground": os.tcgetpgrp(editor.fd) != editor.pid}, flush=True)
        raise
    editor.check("", False)
    editor.select("git sw", "switch")
    editor.send(DOWN)
    editor.send(TAB)
    editor.check("git show", False)
    editor.new()
    editor.select("python -m pi", "pip")
    editor.send(RIGHT)
    editor.check("python -m pi")
    editor.new()
    editor.send("grep -n ./no")
    editor.check("grep -n ./no", False)
    editor.new()
    editor.send("grep --ig abc")
    editor.send(b"\x1b[D"*4, b"ignore-case", 3)
    editor.send(TAB)
    editor.check("grep --ignore-case abc", False, len("grep --ignore-case"))
    editor.send(b"\005")
    editor.new()
    editor.send(F9, READY, 8)
    if not daily:
        editor.send("python -m ide_orchi")
        editor.check("python -m ide_orchi", False)
        editor.new()
        timings["switched"] = editor.select("python3 -m ide_tanger", "ide_tangerine")
        editor.send(TAB)
        editor.check("python3 -m ide_tangerine", False)
        editor.new()
        editor.select("pyth", "python3")
        editor.send(TAB)
        editor.check("python3", False)
        editor.new()
        editor.send("ros2 run demo_no")
        editor.check("ros2 run demo_no", False)
        editor.new()
    else:
        timings["switched"] = editor.select("pyth", "python3")
        editor.new()
    editor.send(F9, READY, 8)
    timings["restored"] = editor.select("py", "python")
    editor.send(TAB)
    editor.check("python", False)
    return timings


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--daily", action="store_true")
    args = parser.parse_args()
    exe = args.exe.resolve()
    with tempfile.TemporaryDirectory(prefix="bb-zle-") as td:
        base = Path(td)
        fixture(base)
        shell = Editor(str(exe), base, args.daily)
        try:
            result = exercise(shell, args.daily)
            print(json.dumps({"sha256": hashlib.sha256(exe.read_bytes()).hexdigest(),
                              "daily": args.daily, "visible_ms": result}, ensure_ascii=False))
        finally:
            shell.close()
