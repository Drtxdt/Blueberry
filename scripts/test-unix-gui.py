"""Headless X11 only. Run in the disposable GUI test image without host sockets."""

import hashlib
import json
import os
import subprocess as sp
import sys
import time
from pathlib import Path

from PIL import ImageGrab
from unix_ide_fixture import fixture, settings

root = Path("/tmp/isolated")
if (
    os.environ.get("DISPLAY")
    or os.environ.get("WAYLAND_DISPLAY")
    or not Path("/.dockerenv").exists()
):
    raise SystemExit("Requires an isolated, headless container")
root.mkdir(mode=0o700)
os.chdir(root)
os.environ.update(
    HOME=str(root),
    USER="ubuntu",
    SHELL="/usr/bin/zsh",
    XDG_RUNTIME_DIR=str(root / "runtime"),
    XDG_CONFIG_HOME=str(root / ".config"),
    XDG_CACHE_HOME=str(root / ".cache"),
    BLUEBERRY_LANG="zh-CN",
    LANG="C.UTF-8",
    LC_ALL="C.UTF-8",
    skip_global_compinit="1",
    BLUEBERRY_NO_HISTORY="1",
    ZDOTDIR=str(root),
)
Path(os.environ["XDG_RUNTIME_DIR"]).mkdir(mode=0o700)
fixture(root)
cfg = settings(root, language="zh-CN")
(root / ".zshrc").write_text(
    r"""
unset HISTFILE
SAVEHIST=0
PROMPT='bb> '
export CONDA_DEFAULT_ENV=base CONDA_PREFIX="$HOME/base" CONDA_EXE="$HOME/base/bin/conda"
export PATH="$CONDA_PREFIX/bin:/usr/bin:/bin" AMENT_PREFIX_PATH="$HOME/ros"
conda() { :; }
_bb_gui_test_read() {
  print -rN -- "$CURSOR" "$BUFFER" "$POSTDISPLAY" >| "$HOME/bb.tmp"
  command mv -- "$HOME/bb.tmp" "$HOME/readout"
}
zle -N _bb_gui_test_read
bindkey '^X^G' _bb_gui_test_read
_bb_gui_test_ready() { print -r -- "$COLUMNS" >> "$HOME/started" }
autoload -Uz add-zle-hook-widget
add-zle-hook-widget line-init _bb_gui_test_ready
preexec() { [[ $1 == 'exit 0' ]] || print -r -- unexpected > "$HOME/executed" }
"""
)
name = sys.argv[1]
bin_path = "/blueberry"
apps = {
    "gnome-terminal": ["gnome-terminal", "--wait", "--"],
    "konsole": ["konsole", "--nofork", "--separate", "-e"],
    "kitty": ["kitty", "--config", "NONE", "--title", "bb-test"],
}
out = Path("/evidence")


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def check(*args):
    return sp.check_output(args, timeout=5, text=True).strip()


def x(*args):
    return check("xdotool", *args)


def wait(pred):
    deadline = time.monotonic() + 14
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise AssertionError(("terminal exited", proc.returncode))
        if pred():
            return
        time.sleep(0.05)
    raise AssertionError("GUI timeout")


def shot(stage):
    if os.environ.get("DISPLAY"):
        ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).save(
            out / (name + "-" + stage + ".png")
        )


def keyboard(*args):
    assert x("getactivewindow") == win
    x(*args)


def inspect(expected, label=None):
    path = root / "readout"
    path.unlink(missing_ok=True)
    keyboard("key", "ctrl+x", "ctrl+g")
    wait(path.exists)
    point, line, menu, _ = path.read_text().split("\0", 3)
    assert line.rstrip(" ") == expected and int(point) == len(line), (
        expected,
        point,
        line,
    )
    if label:
        selected = [row for row in menu.splitlines() if "›" in row]
        assert len(selected) == 1 and label in selected[0], (line, menu[:160])
    assert not (root / "executed").exists()
    return menu


with sp.Popen(
    ["Xvfb", "-displayfd", "1", "-screen", "0", "1440x900x24", "-nolisten", "tcp"],
    stdout=sp.PIPE,
    text=True,
) as xserver:
    os.environ["DISPLAY"] = ":" + str(int(xserver.stdout.readline()))
    try:
        check("dbus-update-activation-environment", "--all")
        wm = sp.Popen(["openbox"])
        time.sleep(0.4)
        proc = sp.Popen(
            apps[name] + [bin_path, "--config", str(cfg), "run", "--shell", "zsh"]
        )
        wait((root / "started").exists)
        time.sleep(0.5)
        win = x("getactivewindow")
        window_class = check("xprop", "-id", win, "WM_CLASS")
        assert name.lower() in window_class.lower(), window_class
        x("windowsize", win, "1140", "640")
        time.sleep(0.3)
        keyboard("type", "--delay", "35", "git sw")
        time.sleep(0.5)
        shot("wide")
        with sp.Popen(["xmessage", "-center", "Focus probe"]) as other:
            wait(lambda: x("getactivewindow") != win)
            x("windowactivate", "--sync", win)
            other.terminate()
        time.sleep(0.2)
        menu = inspect("git sw", "switch")
        assert "│" in menu
        keyboard("key", "Tab")
        time.sleep(0.25)
        inspect("git switch")
        keyboard("key", "ctrl+c")
        time.sleep(0.3)
        inspect("")
        x("windowsize", win, "425", "470")
        time.sleep(0.3)
        keyboard("type", "--delay", "35", "conda env exp")
        time.sleep(0.4)
        shot("narrow")
        inspect("conda env exp", "export")
        keyboard("key", "Tab")
        time.sleep(0.25)
        inspect("conda env export")
        keyboard("key", "ctrl+c")
        time.sleep(0.3)
        inspect("")
        x("windowsize", win, "1050", "620")
        time.sleep(0.25)
        pasted = "grep -n 错误 ./no"
        with sp.Popen(
            ["xclip", "-selection", "clipboard", "-in", "-quiet"], stdin=sp.PIPE
        ) as clip:
            clip.stdin.write(pasted.encode())
            clip.stdin.close()
            try:
                time.sleep(0.25)
                keyboard("key", "ctrl+shift+v")
                time.sleep(0.45)
                shot("paste")
                inspect(pasted, "notes.txt")
                keyboard("key", "Tab")
                time.sleep(0.25)
                inspect("grep -n 错误 ./notes.txt")
                keyboard("key", "ctrl+c")
                time.sleep(0.3)
                inspect("")
            finally:
                clip.terminate()
        keyboard("type", "--delay", "35", "exit 0")
        inspect("exit 0")
        keyboard("key", "Return")
        code = proc.wait(timeout=10)
        assert code == 0 and not (root / "executed").exists(), code
        versions = check("dpkg-query", "-W", name, "zsh", "fonts-noto-cjk", "xvfb")
        report = {
            "terminal": name,
            "window": window_class,
            "versions": versions.splitlines(),
            "executable_sha256": digest(bin_path),
            "container": "Xvfb",
            "language": "zh-CN",
            "checks": ["split", "narrow", "focus", "paste", "insert", "cancel", "exit"],
            "screenshots": {
                stage: digest(out / (name + "-" + stage + ".png"))
                for stage in ["wide", "narrow", "paste"]
            },
        }
        with (out / (name + ".json")).open("x", encoding="utf-8") as f:
            json.dump(report, f, indent=2)
        print(
            name, "wide, narrow, focus, paste, cancel, buffer and exit OK", flush=True
        )
    except BaseException:
        shot("failure")
        raise
    finally:
        xserver.terminate()
