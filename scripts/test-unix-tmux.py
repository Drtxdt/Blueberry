"""Run the enhanced shell behind an isolated tmux server and inspect its actual pane."""
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import time


def exercise(exe, shell):
    with TemporaryDirectory(prefix="blueberry-tmux-") as tmp:
        env = dict(PATH=os.environ["PATH"], HOME=tmp, USER="tester",
                   LANG="C.UTF-8", SHELL="/bin/bash", BLUEBERRY_NO_HISTORY="1",
                   XDG_CONFIG_HOME=tmp, XDG_CACHE_HOME=tmp, TERM="xterm-256color")
        # Keep an unexpected submission local and observable even on failure.
        stub = Path(tmp)/"git"
        # Fish's stock prompt probes the repository with git rev-parse.
        # Only an actual attempt to run the line under test is a submission.
        stub.write_text("""#!/bin/sh
case "$1" in
    sw|switch) echo UNEXPECTED_SUBMISSION; touch "$HOME/submitted" ;;
    *) exit 1 ;;
esac
""")
        stub.chmod(0o700)
        env["PATH"] = tmp+os.pathsep+env["PATH"]
        cfg = Path(tmp)/"config.toml"
        cfg.write_text("[unix]\nautomatic=false\n[learning]\nenabled=false\n")
        sock = str(Path(tmp)/"tmux.sock")
        def tmux(*args, check=True):
            return subprocess.run(["tmux", "-f", "/dev/null", "-S", sock, *args],
                                  capture_output=True, text=True, check=check,
                                  timeout=7, cwd=tmp, env=env).stdout
        def wait_for(expected):
            until = time.monotonic()+7
            while time.monotonic()<until:
                view = tmux("capture-pane", "-p", "-J")
                if expected in view or expected in view.replace("\n", ""):
                    return
                time.sleep(.04)
            raise AssertionError((shell, expected, view[-1300:]))
        try:
            tmux("new-session", "-d", "-x", "110", "-y", "26", exe,
                 "--config", str(cfg), "run", "--integration", "enhanced", "--no-profile", "--shell", shell)
            time.sleep(.45)
            tmux("send-keys", "-l", "git sw")
            wait_for("git sw")
            tmux("send-keys", "F6")
            wait_for("switch")
            tmux("resize-window", "-x", "55", "-y", "16")
            wait_for("switch")
            tmux("send-keys", "Tab")
            # The menu header itself previews "git switch". Require the
            # shell view after the alternate screen has actually closed.
            until = time.monotonic()+7
            while time.monotonic()<until:
                view = tmux("capture-pane", "-p", "-J")
                active = tmux("display-message", "-p", "#{alternate_on}").strip()
                if active == "0" and "git switch" in view.replace("\n", "") and "Blueberry" not in view:
                    break
                time.sleep(.04)
            else:
                raise AssertionError((shell, "native line after Tab", view[-1000:]))
            tmux("send-keys", "C-c")
            until = time.monotonic()+7
            while time.monotonic()<until:
                view = tmux("capture-pane", "-p", "-J").strip()
                if "UNEXPECTED_SUBMISSION" in view:
                    raise AssertionError((shell, "submitted buffer", view))
                if view and "git switch" not in view.splitlines()[-1]:
                    break
                time.sleep(.04)
            else:
                raise AssertionError((shell, "line not cancelled", view))
            tmux("send-keys", "-l", "printf 'BB%s\\n' RESTORED")
            tmux("send-keys", "Enter")
            wait_for("BBRESTORED")
            if (Path(tmp)/"submitted").exists():
                raise AssertionError((shell, "submitted buffer"))
            print("PASS tmux", shell, "resize / accept / interrupt",flush=True)
        finally:
            tmux("kill-server", check=False)


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("shells", nargs="*", default=["bash","zsh","fish"])
    parser.add_argument("--repeat", type=int, default=1)
    args = parser.parse_args()
    if args.repeat < 1:
        parser.error("Expected a positive repetition count")
    for name in args.shells:
        for i in range(args.repeat):
            exercise(str(args.exe.resolve()), name)
