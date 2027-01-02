"""Visible PTY measurements on Linux/WSL. No timing hooks inside the product.

Use a new output filename per run. Short runs and incomplete trials are never
qualified. A cold session has no on-disk command index. A warm one must keep
the same file after discovery. No OS page cache is flushed.
"""
import argparse
import errno
import fcntl
import hashlib
import json
import math
import os
from pathlib import Path
import pty
import re
import select
import shutil
import signal
import statistics
import struct
import subprocess
import sys
import tempfile
import termios
import time

# Both sides of a Zsh comparison must ignore insecure completion directories
# without consenting to load them or prompting for a key inside the trial.
COMPINIT = "autoload -Uz compinit && compinit -i -D"
now = time.perf_counter_ns
ansi = re.compile(rb"\x1b(?:\[[0-?]*[ -/]*[@-~]|\].*?(?:\x07|\x1b\\)|[=>])")
F6 = b"\x1b[17~"
DOWN = b"\x1b[B"
END = b"\x1b[?1049l"
TASKS = {"root": "", "git": "git switch ", "cargo": "cargo build --features ",
         "js": "npm run ", "path": "cd ", "fuzzy": ""}


def prepare_zsh_comparison(root, env):
    # On Ubuntu, /etc/zsh/zshrc may run compinit before the fixture's
    # .zshrc. Use one audited invocation on each side of the comparison.
    env["skip_global_compinit"] = "1"
    (root / ".zshrc").write_text(COMPINIT + " || exit 1\n")


def p95(rows):
    return sorted(rows)[math.ceil(len(rows)*.95)-1]


def isolated_build(parser, exe):
    exe = exe.resolve()
    # Side-by-side editions choose their data directory from the executable
    # name, even when the PTY has a private HOME and XDG_CACHE_HOME.
    if exe.stem.lower() in ("blueberry-next", "blueberry-dev"):
        parser.error("Use an uninstalled copy named blueberry to isolate the on-disk cache")
    return exe


def evidence_metadata(args, data):
    # These checks run outside every timed interval. Use a non-identifying
    # test rig label. Do not capture the hostname, PATH or profile paths.
    import platform
    import tarfile
    from datetime import datetime, timezone

    if not re.fullmatch(r"[a-zA-Z0-9_-]{1,48}", args.rig):
        raise ValueError("Supply a short anonymized rig label")
    with args.bundle.open("rb") as stream:
        digest = hashlib.sha256()
        while part := stream.read(1024 * 1024):
            digest.update(part)
        stream.seek(0)
        with tarfile.open(fileobj=stream, mode="r:gz") as package:
            manifest = json.load(package.extractfile("blueberry/manifest.json"))
            exe = package.extractfile("blueberry/blueberry")
            if (manifest["target"] != "x86_64-unknown-linux-gnu"
                    or manifest["files"]["blueberry"] != data["sha256"]
                    or hashlib.sha256(exe.read()).hexdigest() != data["sha256"]
                    or manifest["build"]["dirty"] or manifest["build"]["profile"] != "release"
                    or manifest["build"]["allocation_diagnostics"]):
                raise ValueError("Use the exact release executable in the specified package")
    editor = "zsh" if args.shell == "zle" else args.shell.removesuffix("-auto")
    with tempfile.TemporaryDirectory() as empty:
        version = subprocess.check_output([shutil.which(editor) or editor, "--version"], text=True,
                                          cwd=empty, timeout=10, env=dict(PATH=os.environ["PATH"],
                                          HOME=empty, LANG="C.UTF-8", POWERSHELL_TELEMETRY_OPTOUT="1",
                                          POWERSHELL_UPDATECHECK="Off")).splitlines()[0]
    distro = platform.freedesktop_os_release()
    data["context"] = dict(schema=1, rig=args.rig, package=digest.hexdigest(),
                           commit=manifest["build"]["commit"], editor=editor, version=version,
                           terminal="pty/xterm-256color", language="zh-CN", columns=120, rows=30,
                           distro=distro.get("PRETTY_NAME"), machine_arch=platform.machine(),
                           scenario_order=list(TASKS), started_utc=datetime.now(timezone.utc).isoformat())


def child_pids(process):
    # Children can be reparented to another thread when their creator exits.
    # Rescan this process from scratch on thread churn. Never skip a missing
    # process, drop an unreadable list or restart the CPU measurement window.
    tasks = process/"task"
    leader = tasks/process.name
    for _ in range(5):
        threads = set(tasks.iterdir())
        if leader not in threads:
            raise RuntimeError(f"missing thread group leader for {process}")
        children = set()
        for thread in threads:
            try:
                children.update(map(int, (thread/"children").read_text().split()))
            except (FileNotFoundError, ProcessLookupError):
                if thread == leader or thread in set(tasks.iterdir()):
                    raise
                break
        else:
            if threads == set(tasks.iterdir()):
                return sorted(children)
    raise RuntimeError(f"thread list did not stabilize for {process}")


def fixture(root):
    tools = root/"tools"
    tools.mkdir()
    subprocess.run(["git", "init", "-q", "-b", "main", "."], cwd=root, check=True,
                   env={"PATH": "/usr/bin:/bin", "HOME": str(root), "GIT_CONFIG_NOSYSTEM": "1"})
    manifest = '[package]\nname="bb"\nversion="0.1.0"\n[features]\n'
    scripts = {}
    for i in range(10):
        for suffix in "abc":
            item = str(i)+suffix
            for kind in ["root", "fuzzy"]:
                cmd = tools/f"ssbeta-{kind}-{item}"
                cmd.write_text("#!/bin/sh\nexit 1\n")
                cmd.chmod(0o700)
            (root/".git/refs/heads"/f"ssbeta-git-{item}").write_text("a"*40+"\n")
            manifest += f"ssbeta-cargo-{item}=[]\n"
            scripts[f"ssbeta-js-{item}"] = "false"
            (root/f"ssbeta-path-{item}").mkdir()
    (root/"Cargo.toml").write_text(manifest)
    (root/"package.json").write_text(json.dumps({"scripts": scripts}))


def task_input(kind, index):
    target = f"ssbeta-{kind}-{index}"
    line = (TASKS[kind]+(f"ssbf{index}" if kind=="fuzzy" else target)).encode()
    return target, line


class ExitTimeout(RuntimeError):
    """The owner was not reaped by the deadline, even if its PTY hung up."""

    def __init__(self, shell, enhanced, hangup, observations):
        side = "enhanced" if enhanced else "plain"
        self.details = dict(side=side, hangup=hangup, **observations)
        super().__init__(f"{shell} ({side}) did not exit cleanly: {self.details}")


class ExitOutput:
    # Check only fixed protocol markers on the output side. A literal match
    # does not prove the shell executed a command. Never log the bytes.
    markers = {"literal_exit": b"exit 0", "paste_off": b"\x1b[?2004l",
               "paste_on": b"\x1b[?2004h"}

    def __init__(self):
        self.tail = b""
        self.counts = dict(output_bytes=0, **dict.fromkeys(self.markers, 0))

    def feed(self, part):
        self.counts["output_bytes"] += len(part)
        stream = self.tail + part
        for name, marker in self.markers.items():
            self.counts[name] += stream.count(marker) - self.tail.count(marker)
        self.tail = stream[1-max(map(len, self.markers.values())):]


class Terminal:
    def __init__(self, exe, name, root, cache, enhanced=True, *, psc=None, language="zh-CN",
                 zsh_compinit=False):
        self.enhanced = enhanced
        self.auto = name == "zle" or name.endswith("-auto")
        self.shell = "zsh" if name == "zle" else name.removesuffix("-auto")
        self.device_query_tail = b""
        if self.shell == "pwsh":
            # PSReadLine asks for the actual cursor position. Track it even
            # during startup, before accepting the first echoed character.
            from unix_pwsh_screen import TerminalScreen
            self.terminal = TerminalScreen(120, 30)
        self.root = root
        self.session = root/"runtime"
        self.session.mkdir(mode=0o700, exist_ok=True)
        self.cache = cache/"Blueberry/unix-commands.json"
        cfg = root/"settings.toml"
        cfg.write_text("[unix]\nautomatic="+str(self.auto).lower()+"\n")
        shell_exe = shutil.which(self.shell)
        if not shell_exe:
            raise ValueError("Missing "+self.shell)
        # The same controlled, absolute PATH is given to both sides. Keep real
        # system tools, exclude the developer's shell scripts and Windows mounts.
        paths = [str(root/"tools"), str(Path(shell_exe).parent), "/usr/bin", "/bin"]
        env = dict(TMPDIR=str(self.session), HOME=str(root), USER="tester", SHELL=shell_exe, HISTFILE="/dev/null",
                   XDG_CONFIG_HOME=str(root/"config"), XDG_CACHE_HOME=str(cache),
                   LANG="C.UTF-8", LC_ALL="C.UTF-8", TERM="xterm-256color",
                   PS1="BB> ", PROMPT="BB> ", PATH=":".join(dict.fromkeys(paths)),
                   BLUEBERRY_NO_HISTORY="1", BLUEBERRY_LANG=language)
        if self.shell == "pwsh":
            env.update(POWERSHELL_UPDATECHECK="Off", POWERSHELL_TELEMETRY_OPTOUT="1")
        if psc:
            env["PSCOMPLETIONS_DATA_DIR"] = str(psc/"data")
            cmd = [shell_exe, "--noprofile", "--rcfile", str(psc/"PSCompletions.bash"), "-i"]
        elif enhanced:
            cmd = [exe, "--config", str(cfg), "run", "--integration", "enhanced",
                   "--no-profile", "--shell", shell_exe]
            if zsh_compinit:
                if self.shell != "zsh":
                    raise ValueError("compinit requires Zsh")
                # Only comparative runs opt in. Initialize native completion
                # in the fixture profile before the enhanced adapter loads.
                prepare_zsh_comparison(root, env)
                cmd.remove("--no-profile")
        else:
            (root/"empty").touch()
            cmd = [shell_exe]+{"bash": ["--noprofile", "--rcfile", str(root/"empty"), "-i"],
                               "zsh": ["-dfi"], "fish": ["--no-config", "-i"],
                               "pwsh": ["-NoProfile"]}[self.shell]
        self.started = now()
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            try:
                os.chdir(root)
                fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 120, 0, 0))
                os.execve(cmd[0], cmd, env)
            finally:
                os._exit(127)
        self.prompt = b"> " if self.shell in ("fish", "pwsh") else b"\x1b[?2004h"
        try:
            self.read(self.prompt)
            self.write(b"Q")
            self.start_ms = (self.read(b"Q")[0]-self.started)/1e6
        except BaseException:
            self.close()
            raise

    def write(self, data):
        started = now()
        if os.write(self.fd, data) != len(data):
            raise RuntimeError("short write")
        return started

    def respond(self, part):
        if self.shell == "pwsh":
            self.terminal.feed(part)
            stream = self.device_query_tail + part
            self.device_query_tail = stream[-3:]
            for _ in range(stream.count(b"\x1b[6n")):
                cursor = self.terminal.screen.cursor
                self.write(f"\x1b[{cursor.y+1};{cursor.x+1}R".encode())
        if self.shell == "fish":
            # Fish 4 ends terminal capability discovery with DA1, including
            # after the first prompt. A query may straddle two PTY reads.
            stream = self.device_query_tail + part
            self.device_query_tail = stream[-3:]
            for _ in range(stream.count(b"\x1b[0c")):
                self.write(b"\x1b[?1;2c")

    def read(self, expected, timeout=5, *, partial=False):
        end = time.monotonic()+timeout
        data = b""
        stamp = now()
        while (left := end-time.monotonic()) > 0:
            if not select.select([self.fd], [], [], left)[0]:
                break
            part = os.read(self.fd, 65536)
            stamp = now()
            if not part:
                break
            self.respond(part)
            data += part
            self.received = stamp
            if expected(data) if callable(expected) else expected in data:
                return stamp, data
        if partial:
            return stamp, data
        raise RuntimeError(f"missing {expected!r} in {self.shell} {ansi.sub(b'',data).decode(errors='replace')[-360:]!r}")

    def cancel(self):
        if self.shell == "pwsh":
            self.write(b"\x03")
            self.read(self.prompt)
        else:
            self.write(b"\x15")
        # Line editors end bind -x / repaint asynchronously. Drain the actual
        # erase sequence outside the timing interval before the next trigger.
        self.read(b"\x00", .008, partial=True)

    def request_exit(self):
        self.write(b"exit 0\r")

    def session_dirs(self):
        # The wrapper keeps the same private parent for long socket paths.
        return (p for p in self.session.iterdir()
                if p.name.startswith(("blueberry-shell-", "bb-sh-")))

    def close(self):
        # A run is only valid if the wrapped editor actually exited and the
        # owner removed its session. A forced exit used to leave an index
        # behind that could be mistaken for the next cold start.
        reaped = False
        try:
            if sys.exc_info()[0] is not None:
                # The editor may still be in a menu. Never submit that buffer.
                return
            self.cancel()
            self.request_exit()
            deadline = time.monotonic() + 3
            hangup = False
            output = ExitOutput()
            while time.monotonic() < deadline:
                pid, status = os.waitpid(self.pid, os.WNOHANG)
                if pid:
                    reaped = True
                    if not os.WIFEXITED(status) or os.WEXITSTATUS(status) != 0:
                        raise RuntimeError(f"{self.shell} exited abnormally (wait status {status})")
                    if any(self.session_dirs()):
                        raise RuntimeError(f"{self.shell} left a session behind")
                    return
                # Keep acting as a terminal after submitting exit. A cursor
                # or capability query can straddle the final cancel read.
                # EOF on the PTY is not evidence of a successful shutdown.
                if hangup:
                    time.sleep(.005)
                elif select.select([self.fd], [], [], .005)[0]:
                    try:
                        part = os.read(self.fd, 65536)
                        if part:
                            self.respond(part)
                            output.feed(part)
                        else:
                            hangup = True
                    except OSError as error:
                        if error.errno != errno.EIO:
                            raise
                        hangup = True
            raise ExitTimeout(self.shell, self.enhanced, hangup, output.counts)
        finally:
            os.close(self.fd)
            if not reaped:
                try:
                    os.kill(self.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                os.waitpid(self.pid, 0)

    def index_state(self, mode):
        for _ in range(1000):
            reports = [d/"index.json" for d in self.session_dirs() if (d/"index.json").is_file()]
            if reports:
                if len(reports) != 1:
                    raise RuntimeError("ambiguous session directory")
                state = json.loads(reports[0].read_text())
                if not state["complete"] or state["seed"] != (mode == "warm"):
                    raise RuntimeError(f"unexpected discovery state {state}")
                self.cache.stat()
                return state
            time.sleep(.005)
        raise RuntimeError("index unavailable")

    def tree(self):
        pids = [self.pid]
        total = rss = 0
        identity = []
        for pid in pids:
            task = Path(f"/proc/{pid}")
            pids.extend(child_pids(task))
            fields = (task/"stat").read_text().rsplit(") ", 1)[1].split()
            # utime, stime, cutime, cstime include short-lived children reaped
            # between the two samples. Do not divide by logical processor count.
            total += sum(map(int, fields[11:15]))
            identity.append((pid, fields[19]))
            rss += int(fields[21])*os.sysconf("SC_PAGE_SIZE")
        return sorted(identity), total, rss

    def measure(self, kind, index):
        target, line = task_input(kind, index)
        marker = "›".encode()
        expected = target.encode()
        started = self.write(line)
        if not self.auto:
            self.read(str(index).encode())
            started = self.write(F6)
        first = None

        def complete(data):
            nonlocal first
            if self.auto and self.shell != "zsh":
                data = data.rsplit(b"\x1b7", 1)[-1].replace(b"\x1b[1B", b"\n")
            text = ansi.sub(b"", data).replace(b"\r", b"")
            # Separate candidate rows from the preview. Require the actual
            # marked row and both alternatives in the visible list.
            rows = text.split(b"\n")[0 if self.auto else 2:]
            if self.auto and self.shell != "zsh":
                # ssbf2 also matches grub-mkpasswd-pbkdf2 on Ubuntu runners.
                # Preserve the real PATH and every query. Before the last
                # digit, all 30 fixtures still match. Only accept a frame
                # with all three exact alternatives for the final prefix.
                count = re.search(rb"\b1/(\d+) .*?F7 ", text)
                if count is None or not 3 <= int(count[1]) < 30:
                    return False
                if kind != "fuzzy" and int(count[1]) != 3:
                    return False
                if any(expected+suffix not in text for suffix in (b"a", b"b", b"c")):
                    return False
            if first is None and any(marker in row and expected in row for row in rows):
                first = self.received
            return (first is not None and expected+b"b" in text and b"1/" in text and
                    (b"F7 " if self.auto else b"Esc ") in text)

        finished, frame = self.read(complete)
        final_frame = frame.rsplit(b"\x1b7", 1)[-1] if self.auto and self.shell != "zsh" else frame
        shown = re.findall(re.escape(expected)+b"[abc]", ansi.sub(b"", final_frame))
        order = list(dict.fromkeys(shown))
        if len(order) < 2:
            raise RuntimeError(f"missing second row for {kind}")
        nav = self.write(DOWN)

        def moved(data):
            if self.auto and self.shell != "zsh":
                lines = ansi.sub(b"", data.replace(b"\x1b[1B", b"\n")).splitlines()
                return any(marker in r and order[1] in r.split("│".encode())[:2][-1]
                           for r in lines) and any(b"2/" in r and b"F7 " in r for r in lines)
            text = ansi.sub(b"", data)
            if self.auto:
                # ZLE emits a delta: erase the first marker, move down one
                # row, draw the marker, then update the visible index to 2.
                if b"\x1b[1B\r"+marker in data and marker+b"\r2" in text:
                    return True
                # In a split frame ZLE often inserts/deletes a line or
                # reuses a suffix. For a delta, verify the actual screen
                # including the left column and updated position, never
                # the preview alone. self.received remains the read time.
                if b"2" in text and re.search(rb"\x1b\[\d+A",data):
                    import pyte
                    screen = pyte.Screen(120,30)
                    pyte.ByteStream(screen).feed(b"BB> "+frame+data)
                    left = [r.split(" │ ",1)[0] for r in screen.display]
                    if any("›" in r and order[1].decode() in r for r in left) and any(
                        r.startswith("2/") and "F7 " in r for r in screen.display
                    ):
                        return True
            return any(marker in r and order[1] in r for r in text.split(b"\n")[0 if self.auto else 2:])

        arrived, _ = self.read(moved)
        if not self.auto:
            self.write(b"\x03")
            self.read(END)
            # Let the native shell regain ownership of the device. This is
            # after measured navigation, before clearing the next line.
            self.read(b"\x00", .005, partial=True)
        self.cancel()
        return [(first-started)/1e6, (max(finished, first)-started)/1e6, (arrived-nav)/1e6]


def run(opts, root, report):
    index = root/"cache"
    for mode in ("cold", "warm"):
        if mode == "warm":
            s = Terminal(opts.exe, opts.shell, root, index)
            try:
                s.cancel()
                for _ in range(1000):
                    if s.cache.is_file():
                        break
                    time.sleep(.01)
                saved = s.cache.stat().st_mtime_ns
            finally:
                s.close()
        for batch in range(opts.batches):
            pairs = []
            report["startup"][f"{mode}-{batch+1}"] = pairs
            for i in range(opts.pairs):
                cache = index if mode == "warm" else root/f"new-{batch}-{i}"
                pair = {"order": "AB" if i % 2 == 0 else "BA"}
                for candidate in ([False, True] if i % 2 == 0 else [True, False]):
                    term = Terminal(opts.exe, opts.shell, root, cache, candidate)
                    try:
                        pair["enhanced" if candidate else "plain"] = term.start_ms
                        if candidate:
                            term.cancel()
                            pair["initial_menu"] = term.measure("git", i % 10)
                            pair["index"] = term.index_state(mode)
                    finally:
                        term.close()
                pair["delta"] = pair["enhanced"]-pair["plain"]
                pairs.append(pair)
            median = statistics.median(r["delta"] for r in pairs)
            print(opts.shell, mode, batch+1, "startup", round(median, 3), flush=True)
            report["limits_ok"] &= median <= 50

        rows = {k: [] for k in TASKS}
        report["menu"][mode] = rows
        report["idle"][mode] = []
        for base in range(0, opts.samples, 10):
            cache = index if mode == "warm" else root/f"sample-{base}"
            if (cache/"Blueberry/unix-commands.json").exists() != (mode == "warm"):
                raise RuntimeError("unexpected initial cache state")
            s = Terminal(opts.exe, opts.shell, root, cache)
            try:
                s.cancel()
                state = s.index_state(mode)
                warmup = {kind:s.measure(kind, 0) for kind in TASKS}
                report["sessions"].append(dict(mode=mode, index=state, sample_base=base,
                                                untimed_preconditions=warmup))
                for i in range(min(10, opts.samples-base)):
                    for kind in TASKS:
                        rows[kind].append(s.measure(kind, i))
                if mode=="warm" and saved != s.cache.stat().st_mtime_ns:
                    raise RuntimeError("warm index unexpectedly rewritten")
                if base//10 < opts.idle_count:
                    time.sleep(.25)
                    ids, ticks, rss = s.tree()
                    start = now()
                    time.sleep(opts.idle_seconds)
                    after, end, _ = s.tree()
                    seconds = (now()-start)/1e9
                    if ids != after:
                        raise RuntimeError("process tree changed during sampling")
                    cpu = 100*(end-ticks)/os.sysconf("SC_CLK_TCK")/seconds
                    report["idle"][mode].append(dict(
                        seconds=seconds, cpu_one_core=cpu, ticks_start=ticks, ticks_end=end,
                        ticks_per_second=os.sysconf("SC_CLK_TCK"), sample_base=base,
                        rss_bytes=rss, processes=len(ids)))
                    report["limits_ok"] &= cpu < .5
            finally:
                s.close()
        for kind, values in rows.items():
            stats = list(map(p95, zip(*values)))
            report["limits_ok"] &= all(v <= limit for v, limit in zip(stats, (8,20,8)))
            print(opts.shell, mode, kind, [round(v, 3) for v in stats], flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("shell", choices=["bash","zsh","fish","zle","bash-auto","fish-auto","pwsh","pwsh-auto"])
    parser.add_argument("output", type=Path)
    parser.add_argument("--bundle", type=Path, help="GNU package to bind to the measurements")
    parser.add_argument("--rig", help="Anonymized rig label, e.g. wsl-a")
    for name, value in dict(batches=2, pairs=30, samples=300, idle_count=5, idle_seconds=30).items():
        parser.add_argument("--"+name.replace("_","-"), type=int, default=value)
    args = parser.parse_args()
    args.exe = isolated_build(parser, args.exe)
    if bool(args.bundle) != bool(args.rig):
        parser.error("Use --bundle and --rig together")
    if min(args.batches,args.pairs,args.samples)<1 or min(args.idle_count,args.idle_seconds)<0:
        parser.error("Invalid sample counts")
    full = (args.batches>=2 and args.pairs>=30 and args.samples>=300
            and args.idle_count>=5 and args.idle_seconds>=30)
    data = dict(shell=args.shell, machine=os.uname().release,
                sha256=hashlib.sha256(args.exe.read_bytes()).hexdigest(),
                units=["first_ms","complete_ms","navigation_ms"],
                startup={}, menu={}, sessions=[], idle={}, limits_ok=True,
                status="incomplete")
    if args.bundle:
        evidence_metadata(args, data)
    with args.output.open("x") as output:
        try:
            with tempfile.TemporaryDirectory(prefix="bbbench-") as path:
                fixture(Path(path))
                run(args, Path(path), data)
            data["status"] = ("passed" if data["limits_ok"] else "failed") if full else "pilot"
        except ExitTimeout as error:
            data["exit_timeout"] = error.details
            raise
        finally:
            json.dump(data, output, ensure_ascii=False)
            output.write("\n")
    if data["status"]=="failed":
        raise SystemExit(1)
