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
        def editor_row():
            # A joined capture (-J) can concatenate Fish's *previous* prompt
            # with the live one after reflow. Read the physical cursor row and
            # alternate-screen state together, before injecting another key.
            snapshot = tmux("display-message", "-p",
                            "#{alternate_on} #{cursor_y} #{cursor_x} #{pane_width}",
                            ";", "capture-pane", "-p")
            header, pane = snapshot.split("\n", 1)
            active, row, column, width = map(int, header.split())
            lines = pane.split("\n")
            if row >= len(lines):
                return active, "", pane
            # The fixture uses ASCII input. At 55 columns Fish's prompt may
            # leave only room for "git swi" before a soft wrap.
            current = lines[row][:column]
            if row and len(lines[row-1]) == width:
                current = lines[row-1] + current
            return active, current.rstrip(), pane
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
                active, current, view = editor_row()
                if not active and current.endswith("git switch") and "Blueberry" not in view:
                    break
                time.sleep(.04)
            else:
                raise AssertionError((shell, "native line after Tab", view[-1000:]))
            if shell == "fish":
                # The stock prompt can still be running its VCS probe after a
                # resize. SIGINT at that point can interrupt the prompt job
                # instead of the editor. Verify a reversible native edit first.
                # Fish --no-config doesn't guarantee Home/End bindings.
                for key, expected in (("x", ("git switchx", "git switch x")),
                                      ("BSpace", ("git switch",))):
                    tmux("send-keys", key)
                    until = time.monotonic()+7
                    while time.monotonic()<until:
                        active, current, view = editor_row()
                        if not active and current.endswith(expected):
                            break
                        time.sleep(.04)
                    else:
                        raise AssertionError((shell, "native edit", key, current, view))
            tmux("send-keys", "C-c")
            until = time.monotonic()+7
            while time.monotonic()<until:
                active, current, view = editor_row()
                if "UNEXPECTED_SUBMISSION" in view:
                    raise AssertionError((shell, "submitted buffer", view))
                if not active and current and not current.endswith("git switch"):
                    break
                time.sleep(.04)
            else:
                raise AssertionError((shell, "line not cancelled", current, view))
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
