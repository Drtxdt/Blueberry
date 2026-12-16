"""ConPTY comparison on synthetic, history-free inputs. Requires paired_conpty and pyte.
Use only a verified Gallery 8.0.6 distribution and nonpersonal test packages.
"""

import argparse
import hashlib
import json
import os
import queue
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

import pyte
from conpty_stream import terminal_text, visible_rows
from wcwidth import wcwidth

here = Path(__file__).resolve().parent
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument(
    "--shell",
    type=Path,
    required=True,
    help="PowerShell 7.6.10 (pwsh.exe) or Windows PowerShell 5.1 (powershell.exe)",
)
parser.add_argument(
    "--blueberry", type=Path, required=True, help="Clean Windows Release build"
)
parser.add_argument(
    "--module", type=Path, required=True, help="Extracted PSCompletions 8.0.6 nupkg"
)
parser.add_argument(
    "--data",
    type=Path,
    required=True,
    help="New isolated PSC data with official packages",
)
parser.add_argument(
    "--out", type=Path, required=True, help="New and empty destination for results"
)
parser.add_argument(
    "--relay",
    type=Path,
    help="Override the built Rust test program for this mode",
)
parser.add_argument(
    "--timing", action="store_true", help="Measure the frozen shared first choices"
)
args = parser.parse_args()
profile, name = (
    ("release", "paired_latency") if args.timing else ("debug", "paired_conpty")
)
relay = (
    args.relay or here.parents[2] / "target" / profile / "examples" / f"{name}.exe"
).resolve()
if not relay.is_file():
    parser.error(f"Missing {profile} fixture program: {relay}")
root = args.out.resolve()
module = args.module.resolve(strict=True)
fixture = args.data.resolve(strict=True)
engine = args.blueberry.resolve(strict=True)
shell = args.shell.resolve(strict=True)
if shell.name.lower() not in ("powershell.exe", "pwsh.exe"):
    parser.error("Unknown shell executable")
if root.exists():
    parser.error("Use a new results directory")
if sys.flags.optimize:
    parser.error("Verification requires assertions, do not use python -O")
if not (fixture / "settings.json").is_file():
    parser.error("Missing PSC settings.json")
if any(
    p.is_symlink() or getattr(p, "is_junction", lambda: False)()
    for p in fixture.rglob("*")
):
    parser.error("Unexpected links in test fixture")
hashes = {
    "PSCompletions.ps1": "810C0434393A44D225F02AB2A2906F5E276ED983743DCA4BC2111E3A2971BE4C",
    "bin/windows-x64/psc.exe": "51174F80E0D609C902BB0CF2BEB7308596AFBC78ABA58486C0D58749060CAD48",
    "bin/windows-x64/psc-menu.exe": "172402284F368C882FDD9BF70E43BD8BFFF5541CCC4A1BFFF988EA9563C786FD",
}


def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest().upper()


for f, h in hashes.items():
    assert sha(module / f) == h
manifest = json.loads((here / "packages.json").read_text(encoding="utf8"))
actual = {
    p.relative_to(fixture).as_posix(): sha(p)
    for p in (fixture / "completions").rglob("*")
    if p.is_file()
}
if actual != manifest:
    parser.error(
        "Different external package contents. This comparison requires the same package snapshots."
    )
root.mkdir(parents=True)
script = r"""
$ErrorActionPreference='Stop'
Set-PSReadLineOption -HistorySaveStyle SaveNothing -HistorySavePath (Join-Path $pwd 'history.txt')
if ($PSVersionTable.PSVersion.Major -ge 7) {Set-PSReadLineOption -PredictionSource None}
if ($env:IS_PEER -eq '1'){. (Join-Path $env:PSC_HOME 'PSCompletions.ps1') -SkipMigration}
function global:prompt { 'TARGET> ' }
Set-PSReadLineKeyHandler -Key F10 -ScriptBlock {
    $text='';$cursor=0
    [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$text,[ref]$cursor)
    [Microsoft.PowerShell.PSConsoleReadLine]::RevertLine()
    [IO.File]::AppendAllText($env:CAPTURE,">"+$text+[Environment]::NewLine)
}
Set-PSReadLineKeyHandler -Key Enter -ScriptBlock { [Microsoft.PowerShell.PSConsoleReadLine]::RevertLine() }
[IO.File]::WriteAllText($env:READY, (Get-Module PSReadLine).Version.ToString())
"""
F10 = "\x1b[21~"


def setup(home, peer, lang, v, exe):
    sh = shell
    env = {
        k: os.environ[k]
        for k in [
            "SYSTEMROOT",
            "WINDIR",
            "COMSPEC",
            "SYSTEMDRIVE",
            "PATHEXT",
            "PROCESSOR_ARCHITECTURE",
            "NUMBER_OF_PROCESSORS",
            "PROGRAMFILES",
            "PROGRAMDATA",
            "COMMONPROGRAMFILES",
        ]
        if k in os.environ
    }
    for k in [
        "TMP",
        "TEMP",
        "APPDATA",
        "LOCALAPPDATA",
        "USERPROFILE",
        "HOME",
        "BLUEBERRY_DEV_HOME",
    ]:
        d = home / k
        d.mkdir()
        env[k] = str(d)
    env.update(
        PATH=str(sh.parent) + ";" + os.environ["SYSTEMROOT"] + r"\System32",
        BLUEBERRY_NO_HISTORY="1",
        POWERSHELL_UPDATECHECK="Off",
        POWERSHELL_TELEMETRY_OPTOUT="1",
        TERM="xterm-256color",
        BLUEBERRY_LANG=lang,
        IS_PEER=str(int(peer)),
        CAPTURE=str(home / "lines"),
        READY=str(home / "ok"),
    )
    (home / "init.ps1").write_text(script, encoding="utf-8-sig")
    if peer:
        target = home / "psc"
        target.mkdir()
        shutil.copytree(fixture / "completions", target / "completions")
        shutil.copyfile(fixture / "settings.json", target / "settings.json")
        settings = target / "settings.json"
        data = json.loads(settings.read_text(encoding="utf8"))
        data["config"]["language"] = lang
        settings.write_text(json.dumps(data, ensure_ascii=False), encoding="utf8")
        env["PSCOMPLETIONS_DATA_DIR"] = str(target)
        env["PSC_HOME"] = str(module)
        cmd = [
            str(sh),
            "-NoProfile",
            "-NoLogo",
            "-NoExit",
            "-File",
            str(home / "init.ps1"),
        ]
    else:
        cmd = [
            str(exe),
            "run",
            "--no-profile",
            "--host-mode",
            "direct",
            "--shell",
            str(sh),
            "--psreadline-version",
            ("2.4.5" if v == "7" else "2.0.0"),
            "--data-dir",
            str(home / "bb"),
        ]
    return cmd, env


class Term:
    def __init__(self, home, peer, lang, v, exe):
        cmd, env = setup(home, peer, lang, v, exe)
        self.home = home
        self.peer = peer
        self.scr = pyte.Screen(120, 30)
        self.stream = pyte.Stream(self.scr)
        self.count = 0
        self.frames = 0
        self.lastview = []
        self.part = ""
        self.lines = home / "lines"
        self.q = queue.Queue()
        self.proc = subprocess.Popen(
            [str(relay), *cmd],
            cwd=home,
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
        )
        self.scr.write_process_input = self.reply

        def read():
            try:
                for txt in terminal_text(self.proc.stdout):
                    self.q.put((time.perf_counter(), txt))
            except (OSError, ValueError) as error:
                self.q.put((time.perf_counter(), error))
            finally:
                self.q.put((time.perf_counter(), None))

        self.th = threading.Thread(target=read, daemon=True)
        self.th.start()

    def ready(self):
        if not self.peer:
            assert self.wait(lambda: any(">" in l for l in self.view()), 10), (
                self.view()[-4:]
            )
            self.send(". .\\init.ps1\r")
        assert self.wait(
            lambda: (
                (self.home / "ok").exists() and any("TARGET>" in l for l in self.view())
            ),
            10,
        ), self.view()[-7:]
        self.drain(0.22)
        return (self.home / "ok").read_text(encoding="utf8")

    def view(self):
        return list(visible_rows(self.scr, wcwidth))

    def pump(self, timeout):
        try:
            _, chunk = self.q.get(timeout=max(0, timeout))
        except queue.Empty:
            return False
        if isinstance(chunk, Exception):
            raise chunk
        if chunk is None:
            raise EOFError("Terminal ended before the comparison completed")
        if self.peer:
            self.stream.feed(chunk)
        else:
            end = "\x1b]1337;BlueberryFrame\x07"
            chunk = self.part + chunk
            self.part = ""
            while end in chunk:
                part, chunk = chunk.split(end, 1)
                self.stream.feed(part + end)
                self.frames += 1
                self.lastview = self.view()
            for i in range(min(len(end) - 1, len(chunk)), 0, -1):
                if chunk.endswith(end[:i]):
                    self.part = chunk[-i:]
                    chunk = chunk[:-i]
                    break
            if chunk:
                self.stream.feed(chunk)
        return True

    def reply(self, txt):
        # pyte parses even a cursor request split across pipe reads.
        self.send(txt.replace("\x9b", "\x1b["))

    def wait(self, test, seconds=2):
        end = time.perf_counter() + seconds
        while time.perf_counter() < end:
            if test():
                return True
            self.pump(min(0.015, end - time.perf_counter()))
        return test()

    def drain(self, seconds):
        end = time.perf_counter() + seconds
        while time.perf_counter() < end:
            self.pump(end - time.perf_counter())

    def settled(self):
        # Let already queued redisplays reach the observed screen. We measure
        # buffer correctness, not time. A missing target stays in the results.
        stop = time.monotonic() + 1.0
        while time.monotonic() < stop and self.pump(0.09):
            pass

    def send(self, txt):
        t = time.perf_counter()
        self.proc.stdin.write(txt.encode("utf-8"))
        self.proc.stdin.flush()
        return t

    def close(self):
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=10)
            if self.proc.returncode:
                raise RuntimeError(f"ConPTY relay exited with {self.proc.returncode}")
        finally:
            if self.proc.poll() is None:
                self.proc.kill()
                self.proc.wait()
            self.th.join(timeout=2)
            self.proc.stdout.close()


def run(peer, v, exe, fn, lang="zh-CN"):
    with tempfile.TemporaryDirectory(dir=root, ignore_cleanup_errors=True) as d:
        t = Term(Path(d), peer, lang, v, exe)
        try:
            version = t.ready()
            return fn(t, version)
        finally:
            t.close()


def tasks():
    return json.loads((here / "questions.json").read_text(encoding="utf8"))


def options(t, snapshot=None):
    if t.peer:
        return [m[1] for s in t.view() if (m := re.search(r"▍>? +([^ \r\n│▍]+)", s))]
    out = []
    for r in t.view() if snapshot is None else snapshot:
        if r.startswith(("│› ", "│  ")):
            cols = r[3:].split("│")[0].split()
            if len(cols) > 1:
                out.append(cols[1])
    return out


def examine(t, line, expected, suite):
    pre = "TARGET> " + line
    match = lambda: any(s.startswith(pre) for s in t.view())
    target = line.rsplit(" ", 1)[0] + " " + expected
    t.drain(0.02)
    frame = t.frames
    t.send(line)
    assert t.wait(match, 2), (line, t.view()[-4:])
    if t.peer:
        t.send("\t")

    def complete_view():
        if t.peer:
            return bool(options(t))
        return (
            t.frames > frame
            and any(s.startswith(pre) for s in t.lastview)
            and bool(options(t, t.lastview))
            and not any("正在加载" in s or "Loading" in s for s in t.lastview)
        )

    found = t.wait(complete_view, 2.5 if t.count else 5)
    if found:
        t.settled()
    names = (
        options(t)
        if t.peer
        else (
            options(t, t.lastview)
            if t.frames > frame and any(s.startswith(pre) for s in t.lastview)
            else []
        )
    )
    if suite == "cmdlet":
        # The native PS menu can display "Headers" for "-Headers". Only the
        # displayed label is normalized. Verify the leading '-' in the buffer.
        names = [
            expected
            if n.casefold().removeprefix("-") == expected.casefold().removeprefix("-")
            else n
            for n in names
        ]
    rank = 1 + names.index(expected) if expected in names else None
    if rank:
        for _ in range(rank - 1):
            last = t.frames
            t.send("\x1b[B")
            if t.peer:
                t.settled()
            else:
                t.wait(lambda last=last: t.frames > last, 0.6)
        t.send("\r" if t.peer else "\t")
        t.wait(lambda: any(s.startswith("TARGET> " + target) for s in t.view()), 0.55)
        t.settled()
    elif names:
        t.send("\x1b")
        t.drain(0.18)

    def captures():
        try:
            return t.lines.read_text(encoding="utf8").splitlines()
        except (FileNotFoundError, PermissionError):
            return []

    t.send(F10)
    if not t.wait(lambda: len(captures()) > t.count, 0.9):
        t.send("\x1b")
        t.drain(0.2)
        t.send(F10)
        if not t.wait(lambda: len(captures()) > t.count, 0.6):
            raise RuntimeError(f"Editor capture timed out for {line!r}")
    t.count += 1
    result = captures()[-1][1:]
    ok = (
        result.rstrip(" ").casefold() == target.casefold()
        if suite == "cmdlet"
        else result.rstrip(" ") == target
    ) and (rank is not None or not names and line != target)
    t.drain(0.04)
    return {
        "line": line,
        "expected": expected,
        "suite": suite,
        "rank": rank,
        "top3": bool(rank and rank <= 3),
        "correct": ok,
        "visible": len(names),
        "keys": (rank + int(t.peer)) if rank and ok else None,
        "buffer": result
        if ok or result in (target, target + " ", line, line + " ", "")
        else "[other]",
    }


def compare(t, v):
    return {
        "editor": v,
        "tests": [examine(t, line, expected, s) for line, expected, s in tasks()],
    }


def main(v):
    exe = engine
    for order in [1, 2]:
        for lang in ["zh-CN", "en-US"]:
            for peer in [False, True] if order == 1 else [True, False]:
                key = "psc" if peer else "next"
                suffix = f"{v}-{order}-{lang}-{key}.json"
                if args.timing:
                    from paired_timing import measure

                    filename = root / f"timing-{suffix}"
                    with tempfile.TemporaryDirectory(
                        dir=root, ignore_cleanup_errors=True
                    ) as d:
                        home = Path(d)
                        cmd, env = setup(home, peer, lang, v, exe)
                        row = measure(home, relay, cmd, env)
                else:
                    filename = root / f"conpty-framed-{suffix}"
                    row = run(peer, v, exe, compare, lang)
                assert row["editor"] == ("2.0.0" if v == "51" else "2.4.5")
                row.update(
                    engine=key,
                    hashes=hashes if peer else {"exe": sha(exe)},
                    relay_sha256=sha(relay),
                    language=lang,
                    order=order,
                )
                if args.timing:
                    print(
                        filename.name,
                        sum(r[0] for r in row["rows"][1:]),
                        "of 56",
                        flush=True,
                    )
                else:
                    print(
                        filename.name,
                        *(sum(r[k] for r in row["tests"]) for k in ["correct", "top3"]),
                        [r["line"] for r in row["tests"] if not r["correct"]][:10],
                        flush=True,
                    )
                data = json.dumps(
                    row, indent=None if args.timing else 2, ensure_ascii=False
                )
                if args.timing:
                    data = data.replace("], [", "],\n[")
                filename.write_text(data + "\n", encoding="utf8", newline="\n")


if __name__ == "__main__":
    main("7" if shell.name.lower() == "pwsh.exe" else "51")
