"""Record synthetic Next sessions in a private tmux pane. Require real buffer and clean exit."""

import importlib.util
import json
import re
import sys
import time
from pathlib import Path
from tempfile import TemporaryDirectory

scripts = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location(
    "tmux_session", scripts / "test-unix-tmux.py"
)
session = importlib.util.module_from_spec(spec)
spec.loader.exec_module(session)
if len(sys.argv) != 4:
    sys.exit("usage: capture-next.py EXECUTABLE {zh-CN,en-US} NEW_DIRECTORY")
exe = Path(sys.argv[1]).resolve(strict=True)
language = sys.argv[2]
if language not in {"en-US", "zh-CN"}:
    raise ValueError(language)
out = Path(sys.argv[3])
out.mkdir()
cols, rows = 104, 18
# The Git and Docker stubs guard against accidentally submitting example commands.
frames = []
with TemporaryDirectory(prefix="next-demo-") as tmp:
    home = Path(tmp)
    env = {
        "HOME": tmp,
        "USER": "tester",
        "LANG": "C.UTF-8",
        "LC_ALL": "C.UTF-8",
        "SHELL": "/bin/bash",
        "BLUEBERRY_NO_HISTORY": "1",
        "TERM": "xterm-256color",
        "BLUEBERRY_LANG": language,
        "XDG_CONFIG_HOME": tmp,
        "XDG_CACHE_HOME": tmp,
        "PATH": tmp + ":/usr/bin:/bin",
        "HISTFILE": "/dev/null",
        "PS1": "demo $ ",
        "PROMPT": "demo $ ",
        "ZDOTDIR": tmp,
        "GIT_CONFIG_NOSYSTEM": "1",
    }
    cfg = home / "cfg.toml"
    cfg.write_text(
        f'[ui]\nlanguage="{language}"\n[unix]\nautomatic=false\n[learning]\nenabled=false\n'
    )
    for name in ("docker", "git"):
        stub = home / name
        stub.write_text(
            '#!/bin/sh\ncase "$1" in switch|sw|run) touch "$HOME/submitted";; esac\nexit 1\n'
        )
        stub.chmod(0o700)
    with session.isolated_server(tmp, env) as tmux:
        tmux(
            "new-session",
            "-d",
            "-x",
            str(cols),
            "-y",
            str(rows),
            "/bin/sh",
            "-c",
            '"$@"; rc=$?; printf "%s" "$rc" > "$HOME/rc"; exit "$rc"',
            "next-demo",
            str(exe),
            "--config",
            str(cfg),
            "run",
            "--integration",
            "enhanced",
            "--no-profile",
            "--shell",
            "bash",
        )
        tmux("set-option", "-w", "remain-on-exit", "on")

        def keys(*keys):
            tmux("send-keys", *keys)

        def record(label, needle, active, wait=2.2):
            until = time.monotonic() + 6
            while time.monotonic() < until:
                capture = tmux(
                    "display-message",
                    "-p",
                    "#{alternate_on} #{cursor_x} #{cursor_y}",
                    ";",
                    "capture-pane",
                    "-p",
                    "-e",
                )
                info, content = capture.split("\n", 1)
                text = re.sub(r"\x1b\[[0-9;]*m", "", content)
                if needle in text and int(info[0]) == active:
                    break
                time.sleep(0.04)
            else:
                raise AssertionError((needle, info, text[:1490]))
            if (
                (home / "submitted").exists()
                or tmp in text
                or "\x1b" in text
                or (not active and not text.startswith("demo $ "))
            ):
                raise AssertionError("Unexpected command, path or escape sequence")
            if language == "en-US" and re.search(r"[\u3400-\u9fff]", text):
                raise AssertionError(
                    (
                        "Untranslated English row",
                        [
                            l.strip()
                            for l in text.splitlines()
                            if re.search(r"[\u3400-\u9fff]", l)
                        ],
                    )
                )
            print(label, info, flush=True)
            frames.append((label, wait, info, content))
            (out / f"{len(frames):02}.ansi").write_text(content, encoding="utf8")

        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            if tmux("capture-pane", "-p").strip():
                break
            time.sleep(0.04)
        else:
            raise TimeoutError("Waiting for the initial demo prompt")
        keys("-l", "unset PROMPT_COMMAND; PS1='demo $ '")
        keys("Enter")
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            if tmux("capture-pane", "-p").rstrip().endswith("demo $"):
                break
            time.sleep(0.04)
        else:
            raise TimeoutError("Waiting for the demo prompt")
        keys("C-l")
        time.sleep(0.1)
        keys("-l", "git sw")
        record("git sw", "git sw", 0, 1.35)
        keys("F6")
        record("F6", "switch", 1)
        keys("Right")
        record("→", "--quiet", 1)
        keys("BTab")
        record("Shift+Tab", "switch", 1, 1.25)
        keys("Tab")
        record("Tab", "git switch", 0, 1.6)
        keys("C-c")
        time.sleep(0.15)
        keys("-l", "docker run -p 8080:80 --name web nginx")
        record("Ctrl+C", "8080:80 --name web nginx", 0, 1.9)
        keys("F7")
        record("F7", "命令" if language == "zh-CN" else "Edit", 1)
        keys("Enter")
        record("Enter", "主机端口" if language == "zh-CN" else "Host port", 1)
        keys("Enter")
        record("Enter", "填写参数" if language == "zh-CN" else "Argument", 1)
        keys("-l", "3000")
        record("3000", "3000:80", 1, 2.5)
        keys("Enter")
        record("Enter", "docker run -p 3000:80 --name web nginx", 0, 3.0)
        keys("C-c")
        time.sleep(0.2)
        keys("-l", "exit 23")
        keys("Enter")
        until = time.monotonic() + 7
        while time.monotonic() < until:
            if (home / "rc").is_file() and (home / "rc").read_text() == "23":
                break
            time.sleep(0.03)
        else:
            raise AssertionError("Unexpected exit code")
        if (home / "submitted").exists():
            raise RuntimeError("An example was submitted to the shell")
(out / "frames.json").write_text(
    json.dumps(frames, ensure_ascii=False), encoding="utf8"
)
