"""Compare reviewed PowerShell edits in separate, empty Windows x64 ConPTY sessions.

Use an isolated test account, verified local tools and nonpersonal fixtures.
Task bytes never become part of the profile. The only newline sent outside
setup goes to a confirmed PSCompletions picker with an editor-level CR guard.
"""

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import tempfile
import time
import zipfile

from conpty_session import ConPTY, clean_environment
from study_builds import PSC_806

HERE = Path(__file__).resolve().parent
AUDIT = runpy.run_path(str(HERE.parent / "audit-holdout.py"))
require = AUDIT["require"]
read = AUDIT["read"]
PROMPT = "TARGET> "
F6 = "\x1b[17~"
F10 = "\x1b[21~"
# VK_RETURN, scan 28. The same down/up pair as tests/input_protocol.rs.
# Only for the direct host's static setup line, never a measured edit.
SETUP_ENTER = "\x1b[13;28;13;1;0;1_\x1b[13;28;13;0;0;1_"
TRIGGER = {"manual": F6, "psc-f6": F6, "psc-tab": "\t"}
# A provider can still own the console for several seconds after a miss.
# This budget applies only to cancellation, never to finding a match.
LATE_PICKER_SECONDS = 12
STOCK = r"""
$ErrorActionPreference = 'Stop'
if (!(Get-Module PSReadLine)) { Import-Module -Name $env:STOCK }
$stockAssembly = [Microsoft.PowerShell.PSConsoleReadLine].Assembly.Location
if ((Get-FileHash -LiteralPath $stockAssembly).Hash -ne $env:STOCK_SHA256) { throw 'Wrong editor' }
. (Join-Path $env:PSC_HOME 'PSCompletions.ps1') -SkipMigration
"""
PROFILE = r"""
$ErrorActionPreference = 'Stop'
[IO.File]::WriteAllText("$env:READY.phase", 'entered')
# The fixture script lives in the disposable root. Construct its private
# history path without first resolving a provider cmdlet in a cold shell.
$fixtureHistory = [IO.Path]::Combine($PSScriptRoot, 'history.txt')
Set-PSReadLineOption -HistorySaveStyle SaveNothing -HistorySavePath $fixtureHistory
[IO.File]::WriteAllText("$env:READY.phase", 'history')
$fixtureOptions = Get-PSReadLineOption
if ($fixtureOptions.HistorySaveStyle -ne 'SaveNothing' -or
    $fixtureOptions.HistorySavePath -ne $fixtureHistory) { throw 'Unexpected fixture history settings' }
if ($fixtureOptions.PSObject.Properties['PredictionSource']) {
    Set-PSReadLineOption -PredictionSource None
}
function global:prompt { 'TARGET> ' }
if ($env:IS_PEER -eq '1') {
    if ($PSCompletions.version -ne '8.0.6' -or
        !(Get-PSReadLineKeyHandler -Bound | Where-Object {
            $_.Key -eq $env:TEST_KEY -and $_.Function -eq 'PSCompletionsMenuComplete'
        })) { throw 'Unexpected peer or trigger' }
}
[IO.File]::WriteAllText("$env:READY.phase", 'bindings')
Set-PSReadLineKeyHandler -Key Enter -ScriptBlock {
    [IO.File]::WriteAllText(([IO.Path]::Combine($pwd.Path, 'rejected')), 'CR')
    [Microsoft.PowerShell.PSConsoleReadLine]::RevertLine()
}
Set-PSReadLineKeyHandler -Key F10 -ScriptBlock {
    $text = ''
    $cursor = 0
    [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$text, [ref]$cursor)
    $ticks = [Diagnostics.Stopwatch]::GetTimestamp()
    [Microsoft.PowerShell.PSConsoleReadLine]::RevertLine()
    [IO.File]::AppendAllText($env:CAPTURE, "$ticks>$text" + [Environment]::NewLine)
}
[IO.File]::WriteAllText($env:READY, "$( (Get-Module PSReadLine).Version )>$([Diagnostics.Stopwatch]::Frequency)>$([Diagnostics.Stopwatch]::GetTimestamp())")
"""


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def visible(rows, peer, path=False):
    """Only selectable rows count. Ignore prompt, details, footer and preview."""
    pattern = r"^\s*▍(>?) +([^ │▍]+)" if peer else r"^│([› ]) +[^ │]+ +([^ │]+)"
    result = []
    for row in rows:
        match = re.match(pattern, row)
        if match:
            label = match[2]
            if path:
                label = re.split("[│▍]", row[match.start(2):], maxsplit=1)[0].rstrip()
            result.append((label, bool(match[1].strip())))
    return result


def capture(term, frequency, trigger):
    """Time GetBufferState in the child, before disk I/O, using the Windows QPC clock."""
    def records():
        try:
            text = term.lines.read_text(encoding="utf-8")
        except (FileNotFoundError, PermissionError):
            return []
        return text.splitlines() if text.endswith("\n") else []

    require(not (term.home / "rejected").exists(), "Unexpected Enter outside menu")
    term.send(F10)
    require(term.wait(lambda: len(records()) > term.count), "Missing buffer witness")
    lines = records()
    require(len(lines) == term.count + 1 and not (term.home / "rejected").exists(), "Unpaired witness")
    term.count += 1
    ticks, value = lines[-1].split(">", 1)
    clock = int(ticks) * 10**9 // frequency
    require(trigger < clock <= time.perf_counter_ns(), "Unrelated buffer clock")
    return value, clock - trigger


def prompt(view):
    return next((line[len(PROMPT):] for line in reversed(view) if line.startswith(PROMPT)), None)


def observe(term, mode, task, frequency):
    typed, suffix = task["typed"], task["suffix"]
    before = typed[:-1] + suffix
    edit = typed + suffix
    row = dict(id=task["id"], typed=typed, suffix=suffix, labels=[])

    def echoed(view, text):
        return prompt(view) == text.rstrip(" ")

    if before:
        term.send(before + "\x1b[D" * len(suffix))
        require(term.wait(lambda: echoed(term.view(), before)), "Prefix not echoed")
        term.drain(.18)
    require(not term.peer or not visible(term.view(), True), "Previous menu still visible")
    previous = term.frames
    written = term.send(typed[-1])
    trigger = written
    if mode in TRIGGER:
        # ConPTY removes trailing blanks from the projected rows. A space
        # needs a cursor witness as well as an echo after the final write.
        def final_echo():
            if term.received <= written or not echoed(term.view(), edit):
                return False
            if typed.endswith(" "):
                from wcwidth import wcswidth

                return term.scr.cursor.x == wcswidth(PROMPT + typed)
            return True

        require(term.wait(final_echo), "Last character not echoed")
        previous = term.frames
        trigger = term.send(TRIGGER[mode])
    row["after_input_ns"] = trigger - written
    selected = False
    step = None

    def check():
        nonlocal step, selected
        view = term.view() if term.peer else term.lastview
        stamp = term.received if term.peer else term.frame_ns
        if stamp <= trigger or not term.peer and term.frames <= previous:
            return False
        if step is None and stamp - trigger > AUDIT["MENU_NS"]:
            return False
        entries = visible(view, term.peer, task.get("path", False))
        if not echoed(view, edit):
            # The peer can also insert a sole match directly. Don't invent
            # a visible rank. Confirm the actual buffer with the same F10.
            if term.peer and not entries:
                line = prompt(view)
                return line is not None and AUDIT["matches"](task, line)
            return False
        if "visible_ns" not in row:
            row["labels"] = [name for name, _ in entries]
            if not any(name in task["labels"] for name in row["labels"]):
                return False
            row["visible_ns"] = stamp - trigger
        offset = AUDIT["selection_offset"](entries, task["labels"])
        if offset is None:
            return False
        selected = offset == 0
        if step is None:
            step = offset
            return True
        return selected

    matched = term.wait(check, AUDIT["MENU_NS"] / 1e9)
    if step and not selected:
        term.send(("\x1b[B" if step > 0 else "\x1b[A") * abs(step))
        matched = term.wait(check, .5)
    if not matched:
        row["timed_out"] = True
        if term.peer and not visible(term.view(), True) and echoed(term.view(), edit):
            # A late picker can swallow F10. Wait only to cancel it, without
            # calling check again or giving a delayed edit any credit.
            term.wait(lambda: visible(term.view(), True) or
                      (prompt(term.view()) is not None and not echoed(term.view(), edit)),
                      LATE_PICKER_SECONDS)
    if selected:
        row["accept_ns"] = term.send("\r" if term.peer else "\t") - trigger
        # Allow the external picker to return control before submitting F10.
        # An automatic directory edit may already be showing the children.
        # Do not count the time spent waiting for that second menu to close.
        term.wait(lambda: (not term.peer or not visible(term.view(), True))
                  and not echoed(term.view(), edit), .5)
    elif visible(term.view(), term.peer):
        term.send("\x1b")
        if term.peer:
            require(term.wait(lambda: not visible(term.view(), True) and prompt(term.view()) is not None),
                    "Picker did not close after cancellation")
        term.drain(.18)
    row["buffer"], row["buffer_ns"] = capture(term, frequency, trigger)
    term.drain(.04)
    AUDIT["observation"](task, mode, row)
    return row


def verify_fixture(root, setup, mappings, settings):
    manifest = read((HERE / "packages.json").read_bytes())
    if setup == "fresh":
        manifest = {k: v for k, v in manifest.items() if k.startswith("completions/psc/")}
    files = {p.relative_to(root).as_posix(): digest(p).upper()
             for p in (root / "completions").rglob("*") if p.is_file()}
    require(files == manifest, "Unexpected completion package contents")
    if setup == "fresh":
        require(not mappings and not settings, "Fresh trial cannot have preconfigured packages")
        return {}
    path = root / "settings.json"
    require(digest(path) == settings and mappings, "Missing mappings or different settings")
    data = read(path.read_bytes())
    require(data["config"]["trigger_key"] == "Tab" and data["config"]["enable_native_completion"] == 1,
            "Expected default Tab and native completion")
    packages = {}
    for name, package in mappings.items():
        key = f"completions/{package}/.update"
        require(key in manifest and name in data["alias"][package], "Package alias not installed")
        packages[package] = (root / key).read_text(encoding="utf-8").strip()
    return packages


def prepare_peer(args, env, home, lang, mode):
    data = home / "psc"
    editor = "Microsoft.PowerShell.PSReadLine" + ("2" if args.version == "2.0.0" else "") + ".dll"
    env.update(PSCOMPLETIONS_DATA_DIR=str(data), PSC_HOME=str(args.module), STOCK=str(args.stock),
               PSModulePath=str(args.stock.parents[2]) + ";" + str(args.shell.parent / "Modules"),
               STOCK_SHA256=digest(args.stock.parent / editor),
               TEST_KEY="F6" if mode == "psc-f6" else "Tab")
    source = args.module if args.setup == "fresh" else args.data
    shutil.copytree(source / "completions", data / "completions")
    path = data / "settings.json"
    if args.setup == "fresh":
        # Seed only the bundled psc package, without migrating any personal
        # settings. The measured shell must still open its own first picker.
        subprocess.run([args.shell, "-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
                        STOCK + "$PSCompletions.initialize()"], cwd=home, env=env, check=True, timeout=30)
        require_fresh(data)
        settings = read(path.read_bytes())
    else:
        settings = read((source / "settings.json").read_bytes())
    settings["config"]["language"] = lang
    if mode == "psc-f6":
        settings["config"]["trigger_key"] = "F6"
    path.write_text(json.dumps(settings, ensure_ascii=False), encoding="utf-8")


def require_fresh(data):
    require({d.name for d in (data / "completions").iterdir() if d.is_dir()} == {"psc"},
            "Unexpected packages in fresh installation")


def start_fixture(term, ready):
    # Wait for the direct host's prompt, then its exact bootstrap echo.
    # Submit exactly once using the Windows key record. No fallback
    # keystrokes if the setup script or its prompt cannot be verified.
    setup = r". .\init.ps1"

    def wait(predicate, seconds, reason):
        if term.wait(predicate, seconds):
            return
        # Report only fixed flags and counts, never the prompt or paths.
        view = term.view()
        text = " ".join(view).casefold()
        flags = [name for name, marker in (
            ("setup", "init.ps1"), ("target", "target>"), ("editor", "psreadline"),
            ("denied", "unauthorizedaccess"), ("error", "fullyqualifiederrorid"),
            ("continuation", ">>"),
        ) if marker in text]
        phase = "none"
        try:
            with ready.with_suffix(".phase").open("rb") as handle:
                marker = handle.read(16)
            if marker in (b"entered", b"history", b"bindings"):
                phase = marker.decode("ascii")
        except OSError:
            pass
        cursor = getattr(getattr(term, "scr", None), "cursor", None)
        position = (cursor.x, cursor.y) if cursor else None
        raise ValueError(f"{reason} (ready={ready.is_file()}, phase={phase}, cursor={position}, rows={len(view)}, "
                         f"frames={term.frames}, flags={flags})")

    if not term.peer:
        wait(lambda: any(row.startswith("PS ") and row.endswith(">") for row in term.view()),
             15, "No console prompt")
    deadline = time.monotonic() + 15
    if not term.peer:
        term.send(setup)
        wait(lambda: any(row.endswith("> " + setup) for row in term.view()),
             deadline - time.monotonic(), "No setup echo")
        term.send(SETUP_ENTER)
    wait(lambda: ready.is_file() and "TARGET>" in term.view(),
         deadline - time.monotonic(), "No fixture prompt")


def session(args, lang, mode, tasks, rows, directories):
    from wcwidth import wcswidth

    peer = mode.startswith("psc-")
    with tempfile.TemporaryDirectory(prefix="bb-edits-", ignore_cleanup_errors=True) as name:
        home = Path(name)
        env = clean_environment(home, args.shell, peer, lang)
        if args.tool:
            env["PATH"] += ";" + ";".join(str(p.parent) for p in args.tool)
        for directory in directories:
            path = Path(directory)
            require(not path.anchor and path.parts and not any(
                part.startswith(".") or ":" in part for part in path.parts), "Invalid fixture directory")
            (home / path).mkdir(parents=True, exist_ok=True)
        script = home / "init.ps1"
        script.write_text((STOCK if peer else "") + PROFILE, encoding="utf-8-sig")
        if peer:
            prepare_peer(args, env, home, lang, mode)
            cmd = [args.shell, "-NoProfile", "-NoLogo", "-NoExit", "-File", script]
        else:
            config = home / "config.toml"
            enabled = "true" if mode == "auto" else "false"
            config.write_text(f'[completion]\nauto_trigger = {enabled}\n[keys]\ntrigger = "F6"\n',
                              encoding="utf-8")
            cmd = [args.exe, "--config", config, "run", "--no-profile", "--host-mode", "direct",
                   "--shell", args.shell, "--psreadline-version", args.version, "--data-dir", home / "bb"]
        start = time.perf_counter_ns()
        term = ConPTY(home, peer, args.relay, cmd, env)
        try:
            ready = home / "ok"
            start_fixture(term, ready)
            term.drain(.22)
            version, freq, ticks = ready.read_text(encoding="utf-8").split(">")
            require(version == args.version, "Different PSReadLine version")
            require(start < int(ticks) * 10**9 // int(freq) <= time.perf_counter_ns(), "Incompatible QPC")
            for task in tasks:
                line = task["typed"] + task["suffix"]
                require(line.isprintable() and all(ord(c) <= 0xffff for c in task["suffix"])
                        and 0 < wcswidth(PROMPT + line) < 120, "Unsupported input or suffix")
                rows.append(observe(term, mode, task, int(freq)))
            if peer and args.setup == "fresh":
                require_fresh(home / "psc")
        finally:
            term.close()


def payload(bundle, plan):
    require(digest(bundle) == plan["package"], "Different release archive")
    with zipfile.ZipFile(bundle) as archive:
        require(all(archive.namelist().count(n) == 1 for n in ("release.json", "blueberry.exe")),
                "Missing or duplicate package member")
        manifest = read(archive.read("release.json"))
        binary = archive.read("blueberry.exe")
    build = manifest["build"]
    require(manifest["platform"] == "windows-x64" and build["commit"] == plan["commit"]
            and not build["dirty"] and build["profile"] == "release" and not build["allocation_diagnostics"],
            "Unexpected source, profile or platform")
    hashes = [entry["sha256"].lower() for entry in manifest["files"] if entry["path"] == "blueberry.exe"]
    require(hashes == [plan["blueberry"]] and AUDIT["digest"](binary) == plan["blueberry"], "Wrong EXE")
    return binary


def verify_tools(args, plan):
    for key, path in [("editor", args.shell), ("relay", args.relay), ("blueberry", args.exe),
                      ("peer", args.module / "bin/windows-x64/psc.exe")]:
        require(digest(path) == plan[key], f"Changed {key} binary")
    for name, expected in PSC_806.items():
        require(digest(args.module / name).upper() == expected, "Wrong peer build")
    require({p.name: digest(p) for p in args.stock.parent.glob("*") if p.is_file()
             and p.suffix.lower() in (".psd1", ".psm1", ".ps1", ".dll")} == plan["stock"],
            "Changed PSReadLine distribution")
    require([[p.name, digest(p)] for p in args.tool] == plan.get("tools", []), "Changed tool fixture")
    data = args.module if args.setup == "fresh" else args.data
    require(data is not None, "Missing command fixture")
    if "package_manifest" in plan:
        AUDIT["check_packages"](data, plan)
    else:
        require(verify_fixture(data, args.setup, plan["mappings"], plan.get("settings"))
                == plan["packages"], "Different package mapping")


def collect(args):
    raw = args.plan.read_bytes()
    require(AUDIT["digest"](raw) == args.plan_sha256, "Changed review")
    plan = read(raw)
    tasks = AUDIT["validate"](plan, read((HERE.parent / "holdout-v1.json").read_bytes()))
    require(tasks and digest(args.deck) == plan["deck_sha256"], "Wrong source deck or no tasks")
    shells = {"powershell.exe": ("powershell", ["2.0.0", "2.4.5"]), "pwsh.exe": ("pwsh", ["2.4.5"])}
    shell, versions = shells[args.shell.name.lower()]
    args.version = plan["psreadline"]
    args.setup = plan["setup"]
    require(plan["fixture"] == "win-clean" and plan["shell"] == shell and args.version in versions
            and plan["pair"][1] in ("psc-tab", "psc-f6") and plan["peer_version"] == "8.0.6",
            "Unsupported comparison")
    report = dict(plan_sha256=args.plan_sha256, started_utc=datetime.now(timezone.utc).isoformat(),
                  packages=plan["packages"], fixture=plan["fixture"], commit=plan["commit"],
                  psreadline=args.version, relay=plan["relay"], runs=[])
    if "package_manifest" in plan:
        report["package_manifest"] = plan["package_manifest"]
    with tempfile.TemporaryDirectory(prefix="bb-archive-", ignore_cleanup_errors=True) as folder:
        args.exe = Path(folder) / "blueberry.exe"
        args.exe.write_bytes(payload(args.bundle, plan))
        with args.output.open("x", encoding="utf-8") as out:
            try:
                for lang in ("zh-CN", "en-US"):
                    for n in (1, 2):
                        for mode in plan["pair"] if n == 1 else reversed(plan["pair"]):
                            verify_tools(args, plan)
                            print(lang, n, mode, flush=True)
                            run = dict(language=lang, round=n, mode=mode, rows=[], editor=digest(args.shell),
                                       executable=plan["peer" if mode.startswith("psc-") else "blueberry"])
                            report["runs"].append(run)
                            session(args, lang, mode, tasks, run["rows"], plan.get("directories", []))
            except BaseException as exc:
                report["failed"] = type(exc).__name__
                raise
            finally:
                json.dump(report, out, ensure_ascii=False, indent=2)
                out.write("\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("plan", "deck", "bundle", "module", "shell", "stock", "relay", "output"):
        parser.add_argument(name, type=lambda p: Path(p).resolve())
    parser.add_argument("--data", type=lambda p: Path(p).resolve())
    parser.add_argument("--tool", type=lambda p: Path(p).resolve(), action="append", default=[])
    parser.add_argument("--plan-sha256", required=True)
    collect(parser.parse_args())
