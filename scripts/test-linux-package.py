"""Exercise one GNU package in an isolated home, including the real profile path."""
import argparse
import fcntl
import hashlib
import io
import json
import os
from pathlib import Path
import pty
import runpy
import shutil
import signal
import struct
import subprocess
import sys
import tarfile
import tempfile
import termios

from unix_pwsh_screen import TerminalScreen

HERE = Path(__file__).resolve().parent
PWSH = runpy.run_path(str(HERE / "test-pwsh-ide.py"))
ZSH = runpy.run_path(str(HERE / "test-zsh-ide.py"))
OTHER = runpy.run_path(str(HERE / "test-overlay-ide.py"))
PROFILES = {
    "bash": (".bashrc", OTHER["BASH"]),
    "zsh": (".zshrc", "PROMPT='bb> '\n" + ZSH["PROFILE"]),
    "fish": (".config/fish/config.fish", OTHER["FISH"]),
    "pwsh": (".config/powershell/Microsoft.PowerShell_profile.ps1", PWSH["PROFILE"]),
}


class Installed(PWSH["Session"]):
    def send(self, keys=b"", marker=None, *, timeout=None):
        if self.shell == "pwsh":
            return super().send(keys, marker, timeout=timeout)
        # Fish probes the terminal's primary attributes. Respond as in
        # the live overlay tests rather than simulating PSReadLine queries.
        data = OTHER["Editor"].send(self, keys, *([marker] if marker else []), wait=timeout)
        self.terminal.feed(data)
        return data

    def __init__(self, command, env, root):
        self.root = root
        self.shell = Path(env["SHELL"]).name
        self.pid, self.fd = pty.fork()
        if not self.pid:
            signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGINT})
            signal.signal(signal.SIGINT, signal.SIG_DFL)
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 32, 122, 0, 0))
            os.chdir(root)
            os.execvpe(command[0], command, env)
        self.terminal = TerminalScreen(122, 32)
        self.tail = b""


def interactive(root, env, command, shell):
    counter = root / "loaded"
    counter.unlink(missing_ok=True)
    session = Installed(command, dict(env, SHELL=shutil.which(shell)), root)
    try:
        # Wait for the visible profile prompt on every distro. The ZLE
        # line-init marker belongs to the dedicated widget tests.
        session.send(marker=b"bb> ", timeout=20)
        session.send(timeout=.2)
        assert counter.read_text().strip() == "once", (shell, counter.read_text())
        session.send("git sw", b"F7 ", timeout=10)
        session.send()
        assert any("switch" in row for row in session.screen.display), session.screen.display
        session.send(b"\t")
        session.send(b"\033[21~", b"\033]9009;read\007")
        if shell == "fish":
            value, pos = OTHER["read_snapshot"](root, shell)
            assert value.rstrip(" ") == "git switch" and pos == len(value), (pos, value)
            # A mode repaint can leave the physical cursor at the start
            # even when the buffer and the new menu are both correct.
            session.send(b"\x15", timeout=.12)
            session.send("grep --i", b"F7 ")
            session.send()
            session.send("g", b"F7 ")
            session.send()
            screen = session.screen
            prompt = "bb> grep --ig"
            assert screen.display[screen.cursor.y].startswith(prompt), screen.display
            assert screen.cursor.x == len(prompt), (screen.cursor.x, prompt)
            assert any("--ignore-case" in row for row in screen.display), screen.display
            session.send(b"\t")
            session.send(b"\033[21~", b"\033]9009;read\007")
            value, pos = OTHER["read_snapshot"](root, shell)
            assert value.rstrip(" ") == "grep --ignore-case" and pos == len(value), (pos, value)
        else:
            raw = (root / "line").read_bytes()
            assert raw.rstrip().endswith(b"git switch"), (shell, raw)
    finally:
        session.close()


def variant(archive, output, case):
    # A second, valid digest with the same build exercises an upgrade even
    # when no old public GNU release is available. Never publish this fixture.
    with tarfile.open(archive, "r:gz") as source, tarfile.open(output, "w:gz", compresslevel=1) as dest:
        for item in source:
            data = source.extractfile(item).read()
            if item.name == "blueberry/README.md":
                if case == "traversal":
                    item.name = "../sentinel"
                elif case == "link":
                    item.type = tarfile.SYMTYPE
                    item.linkname = "../sentinel"
                elif case == "duplicate":
                    dest.addfile(item, io.BytesIO(data))
                elif case == "tamper":
                    data = b"!" + data[1:]
            if item.name == "blueberry/blueberry" and case == "permissions":
                item.mode = 0o4755
            dest.addfile(item, io.BytesIO(data))
    return hashlib.sha256(output.read_bytes()).hexdigest()


def exercise(folder, root, shells):
    (archive,) = folder.glob("*.tar.gz")
    manager = folder / "manage-linux.py"
    subprocess.run(["sha256sum", "-c", "SHA256SUMS"], cwd=folder, check=True)
    sha = hashlib.sha256(archive.read_bytes()).hexdigest()
    print("archive", sha, flush=True)
    env = dict(PATH=os.environ["PATH"], HOME=str(root), XDG_CONFIG_HOME=str(root / ".config"),
               XDG_CACHE_HOME=str(root / ".cache"), BB_CASE=str(root), USER="tester",
               LANG="C.UTF-8", TERM="xterm-256color", BLUEBERRY_LANG="zh-CN",
               POWERSHELL_UPDATECHECK="Off", POWERSHELL_TELEMETRY_OPTOUT="1")

    def manage(*args, fail=False, interrupt=False):
        command = [sys.executable, "-I", manager, *args]
        if interrupt:
            # Crash just before replacing the active link in a separate process.
            code = ("import os,pathlib,runpy,sys;old=pathlib.Path.replace;"
                    "pathlib.Path.replace=lambda p,d: os._exit(88) if d.name=='current' else old(p,d);"
                    "sys.argv=sys.argv[1:];runpy.run_path(sys.argv[0],run_name='__main__')")
            command[2:2] = ["-c", code]
        result = subprocess.run(command, cwd=root, env=env, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=30)
        expected = 88 if interrupt else 1 if fail else 0
        assert result.returncode == expected, (args, result.returncode, result.stdout)
        return result.stdout

    candidate = root / ".local/opt/blueberry-next-gnu"
    entry = candidate / "current/blueberry-next"
    untouched = root / ".local/opt/blueberry-next/config/config.toml"
    untouched.parent.mkdir(parents=True)
    untouched.write_bytes(b"existing")
    trial = root / "trial.tar.gz"
    sentinel = root / "sentinel"
    sentinel.write_bytes(b"untouched")
    manage("install", archive, "--sha256", "0"*64, fail=True)
    for case in ["traversal", "link", "duplicate", "tamper", "permissions"]:
        wrong = variant(archive, trial, case)
        manage("install", trial, "--sha256", wrong, fail=True)
        assert not entry.exists() and sentinel.read_bytes() == b"untouched"
    install = ("install", archive, "--sha256", sha)
    manage(*install)
    previous = entry.resolve()
    manage(*install)
    assert entry.resolve() == previous
    assert json.loads(manage("status"))["current"] == "versions/" + sha
    assert os.stat(entry).st_mode & 0o7777 == 0o700
    subprocess.run(["ldd", entry], check=True)
    config = candidate / "config/config.toml"
    saved = config.read_bytes() + b"\n# preserved\n"
    config.write_bytes(saved)
    workbench = candidate / "config/workbench.json"
    workbench.write_bytes(b"user owned")
    profiles = []
    for shell in shells:
        profile, script = PROFILES[shell]
        path = root / profile
        path.parent.mkdir(exist_ok=True, parents=True)
        counter = ('"once" >> "$HOME/loaded"' if shell == "pwsh" else 'echo once >> "$HOME/loaded"')
        data = (counter + "\n" + script.rstrip()).encode()
        path.write_bytes(data)
        path.chmod(0o640)
        profiles.append((shell, path, data))
        interactive(root, env, [str(entry), "run", "--shell", shell], shell)
        assert path.read_bytes() == data
        manage("enable", shell)
        manage("enable", shell)
        assert path.read_bytes().count(b"# >>> Blueberry GNU") == 1
        print(shell, "standalone, autostart enabled", flush=True)

    prior = {path: path.read_bytes() for _, path, _ in profiles}
    newer = variant(archive, trial, "upgrade")
    assert sha != newer
    upgrade = ("install", trial, "--sha256", newer)
    manage(*upgrade, interrupt=True)
    assert entry.resolve() == previous
    subprocess.run([entry, "config", "check"], env=env, check=True)
    manage(*upgrade)
    assert entry.resolve() != previous
    assert all(path.read_bytes() == prior[path] for path in prior)
    for shell, path, data in profiles:
        interactive(root, env, [shell], shell)
        script = ('if ($env:BLUEBERRY_BIN) { exit 91 }' if shell == "pwsh" else
                  'not set -q BLUEBERRY_BIN' if shell == "fish" else 'test -z "$BLUEBERRY_BIN"')
        subprocess.run([shell, "-c", script], env=env, cwd=root, check=True, timeout=10)
        print(shell, "ordinary interactive and non-interactive startup passed", flush=True)
    manage("rollback")
    assert entry.resolve() == previous and config.read_bytes() == saved
    assert workbench.read_bytes() == b"user owned"
    for shell, path, data in profiles:
        path.write_bytes(prior[path].replace(b"# <<< Blueberry GNU", b"# <<< Edited by user"))
        manage("disable", shell, fail=True)
        assert b"Edited by user" in path.read_bytes()
        path.write_bytes(prior[path] + b"\n# later")
        manage("disable", shell)
        manage("disable", shell)
        assert path.read_bytes() == data + b"\n# later"
        assert os.stat(path).st_mode & 0o777 == 0o640
        manage("enable", shell)
    other = previous.parent / "operator.txt"
    other.write_text("unmanaged")
    manage("uninstall")
    assert json.loads(manage("status"))["current"] is None
    assert not entry.exists() and not previous.exists()
    assert all(path.read_bytes() == data + b"\n# later" for _, path, data in profiles)
    assert config.read_bytes() == saved and workbench.read_bytes() == b"user owned"
    assert untouched.read_bytes() == b"existing" and other.read_text() == "unmanaged"
    manage(*install)
    assert entry.is_file() and config.read_bytes() == saved
    assert other.read_text() == "unmanaged"
    manage("uninstall")
    assert not entry.exists() and other.read_text() == "unmanaged"
    print("upgrade, crash, rollback, uninstall, reinstall, unchanged data passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("shells", nargs="*", default=list(PROFILES))
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="blueberry 用户 ") as home:
        exercise(args.folder.resolve(), Path(home), args.shells)
