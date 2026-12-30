"""Run the enhanced shell behind an isolated tmux server and inspect its actual pane."""
import os
import subprocess
import time
from contextlib import contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory


@contextmanager
def isolated_server(tmp, env):
    # The kill-server client may return while a daemonized server is still
    # reaping the pane and touching HOME. Own the server until it exits.
    sock = str(Path(tmp) / "tmux.sock")
    options = ["-f", "/dev/null", "-S", sock]

    def tmux(*args, check=True):
        # A client must never spawn another server on startup or teardown.
        return subprocess.run(
            ["tmux", "-N", *options, *args], cwd=tmp, env=env,
            capture_output=True, text=True, check=check, timeout=7,
        ).stdout

    with subprocess.Popen(["tmux", "-D", *options], cwd=tmp, env=env) as server:
        try:
            deadline = time.monotonic() + 7
            while time.monotonic() < deadline:
                if server.poll() is not None:
                    raise RuntimeError(("tmux server exited during startup", server.returncode))
                if Path(sock).is_socket() and tmux(
                    "display-message", "-p", "#{pid}", check=False
                ).strip() == str(server.pid):
                    break
                time.sleep(0.02)
            else:
                raise TimeoutError("tmux server did not become ready")
            yield tmux
        finally:
            if server.poll() is None:
                try:
                    tmux("kill-server", check=False)
                    server.wait(timeout=7)
                finally:
                    if server.poll() is None:
                        server.kill()
                        server.wait()


def exercise(exe, shell, automatic=False, *, second=False):
    accepted = "git show" if second else "git switch"
    with TemporaryDirectory(prefix="blueberry-tmux-") as tmp:
        env = {
            "PATH": os.environ["PATH"], "HOME": tmp, "USER": "tester",
            "LANG": "C.UTF-8", "SHELL": "/bin/bash", "BLUEBERRY_NO_HISTORY": "1",
            "XDG_CONFIG_HOME": tmp, "XDG_CACHE_HOME": tmp, "TERM": "xterm-256color",
        }
        # Keep an unexpected submission local and observable even on failure.
        stub = Path(tmp)/"git"
        # Fish's stock prompt probes the repository with git rev-parse.
        # Only an actual attempt to run the line under test is a submission.
        stub.write_text("""#!/bin/sh
case "$1" in
    sw|switch|show) echo UNEXPECTED_SUBMISSION; touch "$HOME/submitted" ;;
    *) exit 1 ;;
esac
""")
        stub.chmod(0o700)
        env["PATH"] = tmp+os.pathsep+env["PATH"]
        cfg = Path(tmp)/"config.toml"
        cfg.write_text(f"[unix]\nautomatic={str(automatic).lower()}\n[learning]\nenabled=false\n")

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
        with isolated_server(tmp, env) as tmux:
            # Some tmux builds report pane_dead before or without a status.
            # Capture the actual child return code with a waiting parent.
            # All variable paths stay in argv, never in the script.
            wait_child = '"$@"; code=$?; printf "%s" "$code" >"$HOME/pane.exit"; exit "$code"'
            tmux("new-session", "-d", "-x", "110", "-y", "26",
                 "/bin/sh", "-c", wait_child, "blueberry-test", exe,
                 "--config", str(cfg), "run", "--integration", "enhanced", "--no-profile", "--shell", shell)
            tmux("set-option", "-w", "remain-on-exit", "on")
            time.sleep(.45)
            if shell == "fish":
                # A cursor snapshot alone cannot distinguish a stale prompt
                # from a live command. F10 only observes the edit buffer.
                tmux("send-keys", "-l", r"""function _bb_observe; commandline -b > "$HOME/line.tmp"; command mv "$HOME/line.tmp" "$HOME/line"; end; bind \e\[21~ _bb_observe; printf 'BB%s\n' OBSERVER""")
                tmux("send-keys", "Enter")
                wait_for("BBOBSERVER")
            tmux("send-keys", "-l", "git sw")
            wait_for("git sw")
            if automatic:
                wait_for("F7 ")
                wait_for("switch")
                tmux("send-keys", "Down")
                wait_for("2/2")
                if not second:
                    tmux("send-keys", "Up")
                    wait_for("1/2")
            else:
                tmux("send-keys", "F6")
            wait_for("switch")
            tmux("resize-window", "-x", "55", "-y", "16")
            wait_for("switch")
            if second:
                # Reflowed remnants of a wide frame may still say "switch".
                # Require the second row in the new one-column menu, then
                # verify that Tab really inserts the highlighted command.
                until = time.monotonic()+7
                while time.monotonic()<until:
                    view = tmux("capture-pane", "-p")
                    if "2/2" in view and any(
                        "›" in line and "show" in line and line.endswith("│")
                        for line in view.splitlines()
                    ):
                        break
                    time.sleep(.04)
                else:
                    raise AssertionError((shell, "selection after resize", view[-1300:]))
            tmux("send-keys", "Tab")
            # The menu header itself previews "git switch". Require the
            # shell view after the alternate screen has actually closed.
            until = time.monotonic()+7
            while time.monotonic()<until:
                active, current, view = editor_row()
                if not active and current.endswith(accepted) and "Blueberry" not in view:
                    break
                time.sleep(.04)
            else:
                raise AssertionError((shell, "native line after Tab", view[-1000:]))
            if shell == "fish":
                # The stock prompt can still be running its VCS probe after a
                # resize. SIGINT at that point can interrupt the prompt job
                # instead of the editor. Verify a reversible native edit first.
                # Fish --no-config doesn't guarantee Home/End bindings.
                for key, expected in (("x", (accepted + "x", accepted + " x")),
                                      ("BSpace", (accepted,))):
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
                if not active and current and not current.endswith(accepted):
                    break
                time.sleep(.04)
            cancelled = not active and current and not current.endswith(accepted)
            if shell == "fish":
                tmux("send-keys", "F10")
                evidence = Path(tmp)/"line"
                until = time.monotonic()+7
                while not evidence.exists() and time.monotonic()<until:
                    time.sleep(.02)
                assert evidence.exists(), (shell, "editor unavailable after Ctrl+C", view)
                assert evidence.read_bytes() in (b"", b"\n"), (shell, "uncancelled native buffer", evidence.read_bytes(), view)
            if not cancelled:
                raise AssertionError((shell, "line not cancelled on screen", current, view))
            tmux("send-keys", "-l", "printf 'BB%s\\n' RESTORED")
            tmux("send-keys", "Enter")
            wait_for("BBRESTORED")
            tmux("send-keys", "-l", "exit 23")
            tmux("send-keys", "Enter")
            until = time.monotonic() + 7
            while time.monotonic() < until:
                state = tmux("display-message", "-p", "#{pane_dead} #{pane_dead_status}").strip()
                if state.split()[0] == "1":
                    break
                time.sleep(.04)
            else:
                raise AssertionError((shell, "clean exit", state, tmux("capture-pane", "-p")))
            status = (Path(tmp) / "pane.exit").read_text()
            if status != "23" or state not in ("1", "1 23"):
                raise AssertionError((shell, "exit status", status, state))
            if (Path(tmp)/"submitted").exists():
                raise AssertionError((shell, "submitted buffer"))
    print("PASS tmux", shell, "automatic" if automatic else "manual", accepted,
          "resize / accept / interrupt / exit", flush=True)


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
            exercise(str(args.exe.resolve()), name, automatic=True)
        if name in ("bash", "fish"):
            exercise(str(args.exe.resolve()), name, automatic=True, second=True)
