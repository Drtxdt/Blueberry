"""Run the shipped Linux pwsh integration in an isolated interactive PTY.

Requires pwsh 7.6, pyte and a Linux build with BLUEBERRY_LINUX_EDITOR=1.
F10 inspects PSReadLine's own UTF-16 cursor and buffer, never submits them.
"""
import argparse
import errno
import fcntl
import hashlib
import json
import os
from pathlib import Path
import pty
import re
import select
import shutil
import signal
import struct
import tempfile
import termios
import time

from unix_pwsh_screen import TerminalScreen
from unix_ide_fixture import fixture, settings

POLICY_KEYS = (
    "DOTNET_STARTUP_HOOKS", "DOTNET_TieredPGO",
    "DOTNET_TC_CallCountingDelayMs", "COMPlus_TC_CallCountingDelayMs",
    "DOTNET_TC_CallCountThreshold", "COMPlus_TC_CallCountThreshold",
)

PROFILE = r"""
# Check the user profile and a child it starts, before the editor's init.ps1.
# Use only synthetic, isolated variables and an absolute native program.
[IO.File]::WriteAllText("$HOME/host-policy", "@HOST_POLICY@")
/bin/sh -c 'printf "%s" "@CHILD_POLICY@" > "$HOME/child-policy"'
# The adapter must leave these profile additions alone, including empty
# entries and spaces, and strip its own module path before the first prompt.
$env:PSModulePath = "$HOME/先 加::" + $env:PSModulePath + ":$HOME/后 加"
if ($env:BB_TEST_DETACH) { $env:BLUEBERRY_EDITOR_SOCKET = "$HOME/missing-socket" }
function global:prompt { 'bb> ' }
Set-PSReadLineOption -HistorySaveStyle SaveNothing -PredictionSource None
Set-Alias -Name berrydev -Value Get-Item -Scope Global
Register-ArgumentCompleter -Native -CommandName bbnative -ScriptBlock {
    [System.Management.Automation.CompletionResult]::new('blue-native-option')
}
Set-PSReadLineKeyHandler -Chord Ctrl+z -Function Undo
Set-PSReadLineKeyHandler -Chord F10 -ScriptBlock {
    $line = $null
    $point = 0
    [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$line, [ref]$point)
    [IO.File]::WriteAllText("$HOME/line", "$point|$line")
    [Console]::Write("\x1b]9009;read\x07")
}
""".replace(r"\x1b", chr(27)).replace(r"\x07", chr(7))
PROFILE = PROFILE.replace("@HOST_POLICY@", "|".join("$env:" + name for name in POLICY_KEYS))
PROFILE = PROFILE.replace("@CHILD_POLICY@", "|".join("$" + name for name in POLICY_KEYS))


class Session:
    # The installed-package probe also uses send() with its own constructor.
    policy_names = ()

    def __init__(self, exe, root, *, runtime=None, **ui):
        self.root = root
        self.policy_names = tuple(name for name in (*POLICY_KEYS, "BB_TEST_DETACH")
                                  if name in (runtime or {}))
        profile = root / ".config/powershell/Microsoft.PowerShell_profile.ps1"
        profile.parent.mkdir(parents=True)
        profile.write_text(PROFILE)
        fixture(root)
        config = settings(root, **ui)
        pwsh = shutil.which("pwsh")
        assert pwsh
        self.pid, self.fd = pty.fork()
        if not self.pid:
            signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGINT})
            signal.signal(signal.SIGINT, signal.SIG_DFL)
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 32, 122, 0, 0))
            os.chdir(root)
            env = dict(PATH=f"{Path(pwsh).parent}:{root}/base/bin:/usr/bin:/bin", LANG="C.UTF-8",
                       AMENT_PREFIX_PATH=str(root/"ros"),
                       CONDA_PREFIX=str(root/"base"), CONDA_DEFAULT_ENV="base",
                       CONDA_EXE=str(root/"base/bin/conda"),
                       TERM="xterm-256color", HOME=str(root), USER="tester", SHELL=pwsh,
                       XDG_CONFIG_HOME=str(root / ".config"), XDG_CACHE_HOME=str(root / ".cache"),
                       POWERSHELL_UPDATECHECK="Off", POWERSHELL_TELEMETRY_OPTOUT="1",
                       BLUEBERRY_LANG="zh-CN", BB_PEAR="not-a-completion-value")
            env.update(runtime or {})
            os.execve(exe, [exe, "--config", str(config), "run", "--shell", pwsh], env)
        self.terminal = TerminalScreen(122, 32)
        self.tail = b""

    @property
    def screen(self):
        return self.terminal.screen

    def send(self, keys=b"", marker=None, *, timeout=None):
        if isinstance(keys, str):
            keys = keys.encode()
        if keys:
            os.write(self.fd, keys)
        data = b""
        started = time.monotonic()
        end = started + (timeout if timeout else 6 if marker else .07)
        stopped = "deadline"
        while (remain := end - time.monotonic()) > 0 and select.select([self.fd], [], [], remain)[0]:
            try:
                part = os.read(self.fd, 65536)
            except OSError as error:
                if error.errno != errno.EIO:
                    raise
                stopped = "pty-eio"
                break
            if not part:
                stopped = "pty-eof"
                break
            data += part
            self.terminal.feed(part)
            for _ in range((self.tail + part).count(b"\x1b[6n")):
                pos = self.screen.cursor
                os.write(self.fd, f"\x1b[{pos.y+1};{pos.x+1}R".encode())
            self.tail = (self.tail + part)[-3:]
            if marker and marker in data:
                break
        assert b"not-a-completion-value" not in data
        if marker and marker not in data:
            if marker == b"bb> " and not keys:
                # Distinguish a slow first prompt from a closed PTY. Keep
                # only stage markers, never the profile or environment values.
                raise AssertionError("missing initial prompt", {
                    "policy_keys": self.policy_names,
                    "stopped": stopped,
                    "wait_ms": round((time.monotonic() - started) * 1000, 3),
                    "bytes_received": len(data),
                    "banner_seen": b"PowerShell " in data,
                    "cursor_queries": data.count(b"\033[6n"),
                    "profile_started": (self.root/"host-policy").is_file(),
                    "child_marker": (self.root/"child-policy").is_file(),
                })
            raise AssertionError((marker, [s.strip()[:78] for s in self.screen.display if s.strip()][-6:]))
        return data

    def show(self, text, target):
        self.send(text, b"F7 ")
        self.send()
        lines = [row for row in self.screen.display if "›" in row]
        assert len(lines) == 1 and target in lines[0], (text, target, lines)

    def check(self, expected, point=None):
        self.send(b"\033[21~", b"\033]9009;read\007")
        pos, value = (self.root / "line").read_text().split("|", 1)
        assert value.rstrip(" ") == expected.rstrip(" "), (value, expected)
        if point is None:
            point = len(value.encode("utf-16-le")) // 2
        assert int(pos) == point, (pos, point)
        self.send()

    def cancel(self):
        self.send(b"\003", b"bb> ")
        self.send()

    def expect_exit(self, keys, code, timeout):
        # PTY hangup can precede a waitable exit. Submit once and share
        # the original budget between draining output and reaping the host.
        started = time.monotonic()
        deadline = started + timeout
        output = self.send(keys, timeout=timeout)
        drained = time.monotonic()
        while True:
            pid, status = os.waitpid(self.pid, os.WNOHANG)
            if pid:
                self.pid = None
                actual = os.waitstatus_to_exitcode(status)
                assert actual == code, (actual, code)
                return
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                # The budget covers typing too. A partial echo alone does
                # not tell us whether the shell executed the command.
                details = {
                    "policy_keys": self.policy_names,
                    "drain_ms": round((drained - started) * 1000, 3),
                    "elapsed_ms": round((time.monotonic() - started) * 1000, 3),
                    "bytes_received": len(output),
                    "cursor_queries": output.count(b"\033[6n"),
                }
                if code == 47:
                    command = keys.rstrip(b"\r").decode("ascii")
                    visible = "\n".join(self.screen.display)
                    details["visible_prefix"] = max(i for i in range(len(command) + 1)
                                                    if command[:i] in visible)
                    details["input_length"] = len(command)
                    details["once_marker"] = (self.root/"once").is_file()
                raise AssertionError(f"pwsh host did not exit with code {code} within {timeout}s",
                                     details)
            time.sleep(min(.005, remaining))

    def close(self):
        if self.pid:
            try:
                os.killpg(self.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            os.waitpid(self.pid, 0)
        os.close(self.fd)

    def run(self):
        data = self.send(marker=b"bb> ", timeout=12)
        assert b"PowerShell 7.6." in data, "Missing the expected pwsh banner"
        assert b"Another PSReadLine module was loaded first." not in data, "Private editor patch mismatch"
        assert b"WARNING" not in data, "Unexpected warning before the first prompt"
        self.send()
        self.send(b"/bin/sh -c 'printf %s \"$PSModulePath\" > \"$HOME/child-modules\"'\r", b"bb> ")
        modules = (self.root / "child-modules").read_text().split(":")
        assert modules[:2] == [str(self.root / "先 加"), ""]
        assert modules[-1] == str(self.root / "后 加")
        assert not any("blueberry-shell-" in p or "bb-sh-" in p for p in modules), modules
        for text, label, expected in [
            ("git sw", "switch", "git switch"),
            ("Get-Ch", "Get-ChildItem", "Get-ChildItem"),
            ("get-ch", "Get-ChildItem", "Get-ChildItem"),
            ("python -m pip install --req", "--requirement", "python -m pip install --requirement"),
            ("python -m pip show orchid", "orchid-sdk", "python -m pip show orchid-sdk"),
            ("conda env update -n rob", "robot", "conda env update -n robot"),
            ("conda list -n robot robot-o", "robot-orchid", "conda list -n robot robot-orchid"),
            ("ros2 run demo_nodes_cpp tal", "talker", "ros2 run demo_nodes_cpp talker"),
            ("ros2 interface show orchid_msgs/msg/Fl", "Flower", "ros2 interface show orchid_msgs/msg/Flower"),
            ("berryd", "berrydev", "berrydev"),
            ("$env:BB_P", "$env:BB_PEAR", "$env:BB_PEAR"),
            ("Get-Date | Get-Ch", "Get-ChildItem", "Get-Date | Get-ChildItem"),
            ("cd ./项", "项目 文件", 'cd "./项目 文件/"'),
            ("'蓝莓🍇' | git sw", "switch", "'蓝莓🍇' | git switch"),
        ]:
            self.show(text, label)
            self.send(b"\t")
            self.check(expected, len(expected) - 1 if text.startswith("cd ") else None)
            self.cancel()
        self.show("git sw", "switch")
        self.send(b"\x1b[B\t")
        self.check("git show")
        self.cancel()
        # Keep enough rows for PSReadLine to reflow its prompt and make
        # sure the compact menu still shows the actual selection.
        for width in (44, 122):
            self.screen.resize(lines=32, columns=width)
            fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 32, width, 0, 0))
            self.show("git sw", "switch")
            self.send(b"\t")
            self.check("git switch")
            self.cancel()
        self.show("git sw", "switch")
        self.send(b"\x1b[D")
        self.check("git sw", 5)
        self.send(b"\x1b[C", b"F7 ")
        self.send(b"\t")
        self.send(b"\x1a")
        self.check("git sw")
        self.cancel()
        self.show("git sw", "switch")
        self.send(b"\x1b", timeout=.35)
        self.check("git sw")
        self.cancel()
        for key in [b"\x1b[17~", b"\x1b[18~"]:
            self.show("git sw", "switch")
            self.send(key, b"\x1b[?1049h")
            self.send(b"\x1b", b"\x1b[?1049l")
            self.check("git sw")
            self.cancel()
        # Reuse the relay across prompts, Unicode cursors and a working
        # directory change. A cancellation must not leak into the next menu.
        self.show("'蓝莓🍇' | git sw", "switch")
        self.send(b"\x1b[17~", b"switch")
        self.send(b"\t", b"\x1b[?1049l")
        self.check("'蓝莓🍇' | git switch")
        self.cancel()
        sub = self.root / "工作目录"
        sub.mkdir()
        (sub / "unique-demo").mkdir()
        self.send("Set-Location -LiteralPath './工作目录'\r", b"bb> ")
        self.show("cd ./uniq", "unique-demo")
        self.send(b"\x1b[17~", b"unique-demo")
        self.send(b"\t", b"\x1b[?1049l")
        self.check("cd ./unique-demo/")
        self.cancel()
        self.send("Set-Location ..\r", b"bb> ")
        # Force the editor past the bottom of the window. A scroll during
        # refresh must not call back into the console input reader.
        start = self.screen.scroll_count
        for _ in range(self.screen.lines + 2):
            self.show("git sw", "switch")
            row = self.screen.display[self.screen.cursor.y]
            assert "bb> git sw" in row, row
            self.send(b"\t")
            self.check("git switch")
            self.cancel()
        assert self.screen.scroll_count > start
        # Submit only this known fixture and an explicit exit. A replay writes
        # another line, and a swallowed interrupt fails the prompt deadline.
        self.send(b"/bin/sh -c 'echo started >> started; echo BB\"\"RUN; exec sleep 30'\r",
                  b"BBRUN")
        self.cancel()
        self.show("git sw", "switch")
        self.cancel()
        self.show("git sw", "switch")
        self.send(b"\x1b[17~", b"switch")
        self.send(b"\x03", b"\x1b[?1049l")
        self.check("git sw")
        self.cancel()
        self.expect_exit(b"exit 23\r", 23, timeout=1)
        assert (self.root / "started").read_text().splitlines() == ["started"]
        assert not list(self.root.rglob("PSReadLine.psd1"))

    def changed_endpoint(self):
        # A connection established before profiles cannot override a later
        # change. The missing endpoint must leave the original editor usable.
        data = self.send(marker=b"bb> ", timeout=12)
        assert b"Native editing is active" in data
        self.send(b"git sw")
        self.check("git sw")
        self.cancel()
        self.expect_exit(b"exit 0\r", 0, timeout=2)

    def abrupt_exit(self):
        self.send(marker=b"bb> ", timeout=12)
        self.show("git sw", "switch")
        self.cancel()
        self.expect_exit(b"[IO.File]::AppendAllText('once','1'); [Environment]::Exit(47)\r",
                         47, timeout=2)
        assert (self.root / "once").read_text() == "1"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    args = parser.parse_args()
    for scenario, policy in [
        (Session.run, {}),
        (Session.changed_endpoint, {"BB_TEST_DETACH": "1"}),
        (Session.abrupt_exit, {"DOTNET_TieredPGO": "1"}),
        (Session.abrupt_exit, {"DOTNET_TC_CallCountingDelayMs": "0"}),
        (Session.abrupt_exit, {"COMPlus_TC_CallCountingDelayMs": "0x20"}),
        (Session.abrupt_exit, {"DOTNET_TC_CallCountThreshold": "0x40"}),
        (Session.abrupt_exit, {"COMPlus_TC_CallCountThreshold": "0x60"}),
    ]:
        expected = "|".join(policy.get(name, "") for name in POLICY_KEYS)
        with tempfile.TemporaryDirectory() as home:
            editor = Session(str(args.exe.resolve()), Path(home), runtime=policy)
            try:
                scenario(editor)
                for name in ("host-policy", "child-policy"):
                    assert (Path(home)/name).read_text() == expected, name
            finally:
                editor.close()
    print(json.dumps(dict(sha256=hashlib.sha256(args.exe.read_bytes()).hexdigest(),
                          shell="pwsh", status="passed")))
