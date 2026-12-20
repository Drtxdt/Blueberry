"""Visible Zsh PTY comparison on known, frozen Git and GNU grep inputs.

Only use synthetic, isolated installations. No measured line is submitted.
Manual triggers and menus as you type have separate clocks. All started
trials, including missed menus, remain in their declared groups.
"""

import argparse
import hashlib
import json
import re
import runpy
import shutil
import subprocess
import tempfile
from pathlib import Path

from unix_pwsh_screen import TerminalScreen

SCRIPTS = Path(__file__).resolve().parent
paired = runpy.run_path(str(SCRIPTS / "compare-bash.py"))
bench = paired["tools"]
F6, CAPTURE, DOWN = bench["F6"], paired["CAPTURE"], paired["DOWN"]
MODES = ("auto", "rfig", "manual", "psc-tab", "psc-f6")
TRIGGER = {"manual": F6, "psc-tab": b"\t", "psc-f6": F6}
ACCEPT = {
    "rfig": b"\x1b[C",
    "auto": b"\t",
    "manual": b"\t",
    "psc-tab": b"\r",
    "psc-f6": b"\r",
}
TASK_HASH = "a7d033821c4377d855592780890394fe9c98a3c3beecbc5d7d408499f453fecd"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def line_at(screen, y):
    # ZLE redraws can leave an empty continuation cell while overwriting
    # wide glyphs. pyte 0.8's display property indexes its first character.
    return "".join(screen.buffer[y][x].data for x in range(screen.columns))


def labels(screen, mode, *, path=False):
    # The first line of the alternate Blueberry screen is a preview.
    # Never count previews, right-column help, source/usage or status text.
    entries = []
    for number in range(1, screen.lines):
        row = line_at(screen, number)
        if mode == "rfig":
            match = re.match(r"^([→ ]) +\S+ +(\S+)", row)
        elif mode.startswith("psc"):
            match = re.match(r"^▍(>?) +([^ │]+)", row)
        else:
            match = re.match(
                r"^│([› ]) +\S+ +(\S+)",
                "│" + row.split("│", 2)[1] if row.startswith("│") else "",
            )
        if match:
            # Paths can contain spaces. Only the left column is selectable.
            label = match.string[match.start(2):].split("│", 1)[0].rstrip() if path else match[2]
            entries.append((label, bool(match[1].strip())))
    return entries


def trial(t, mode, task):
    typed = task["typed"]
    manual = mode in TRIGGER
    screen = TerminalScreen(120, 30)
    screen.feed(b"BB> ")
    record = {
        "typed": typed,
        "timed": task["timed"],
        "rank": None,
        "status": "missing",
        "correct": False,
    }
    written = t.write(typed.encode())
    if manual:
        _, raw = t.read(typed.encode())
        screen.feed(raw)
        trigger = t.write(TRIGGER[mode])
    else:
        trigger = written
    record["after_input_ns"] = trigger - written

    def see(expect_selected=False, wait=1.5):
        used = 0
        found = None

        def check(raw):
            nonlocal used, found
            screen.feed(raw[used:])
            used = len(raw)
            if manual != (screen.primary is not None):
                return False
            if not manual and line_at(screen.screen, 0).rstrip() != "BB> " + typed:
                return False
            rows = labels(screen.screen, mode)
            for n, (value, selected) in enumerate(rows):
                if value in task["accept"] and (selected or not expect_selected):
                    found = (t.received, n + 1, selected)
                    return True
            return False

        t.read(check, wait, partial=True)
        return found

    hit = see()
    sent = False
    if hit:
        visible, rank, selected = hit
        record.update(rank=rank, visible_ns=visible - trigger, status="navigation")
        for step in range(rank - 1):
            if selected:
                break
            t.write(DOWN)
            if step == rank - 2:
                selected = bool(see(True, 0.5))
        # Only the verified alternate-screen selection can receive Enter.
        if selected and (screen.primary is not None) == manual:
            record["accept_ns"] = t.write(ACCEPT[mode]) - trigger
            sent = True
            record["status"] = "incorrect"
    had_menu = screen.primary is not None
    if manual and had_menu:
        if not sent:
            t.write(b"\x03")
        t.read(bench["END"])
    t.write(CAPTURE)
    finish, raw = t.read(b"\x1e")
    if b"\x1d" not in raw:
        raise RuntimeError("Missing ZLE buffer witness")
    actual = raw.split(b"\x1d")[-1].split(b"\x1e")[0].decode()
    acceptable = actual.rstrip(" ") in [
        typed.split()[0] + " " + w for w in task["accept"]
    ]
    if sent and acceptable:
        record.update(
            buffer=actual, correct=True, status="ok", fill_ns=finish - trigger
        )
    elif mode.startswith("psc") and not had_menu and not hit and acceptable and actual.rstrip(" ") != typed:
        # Native completion may insert a unique match without opening a menu.
        # Credit the real edit, never invent its rank or a menu clock.
        record.update(buffer=actual, correct=True, status="direct")
    if not record["correct"] and re.fullmatch(r"(?:git|grep) [-a-z= ]{1,40}", actual):
        record["buffer"] = actual
    t.read(b"\0", 0.04, partial=True)
    return record


def bridge_script(shell, mode):
    """Source the verified bridge. Keep its primary binding for Tab trials."""
    if shell == "fish":
        setup = ('set -gx PSCOMPLETIONS_DATA_DIR "$HOME/psc/data"; '
                 'source "$HOME/psc/PSCompletions.fish" && test "$_PSC_DEPS_OK" = 1 && '
                 "bind tab | string match -q '*_psc_complete*' && ")
        if mode == "psc-f6":
            setup += "bind f6 _psc_complete && "
    elif shell == "bash":
        setup = ('export PSCOMPLETIONS_DATA_DIR="$HOME/psc/data"; '
                 'source "$HOME/psc/PSCompletions.bash" && (( _PSC_DEPS_OK )) && '
                 r"""bind -X | grep -F '"\C-i": "_psc_complete"' >/dev/null && """)
        if mode == "psc-f6":
            setup += r"""bind -x '"\e[17~":_psc_complete' && """
    elif shell == "zsh":
        setup = 'export PSCOMPLETIONS_DATA_DIR="$HOME/psc/data"; source "$HOME/psc/PSCompletions.zsh" && '
        if mode == "psc-f6":
            setup += 'bindkey "^[[17~" _psc_complete && '
    else:
        raise ValueError("Unsupported PSCompletions bridge")
    return setup


def initialize_fresh(other, root, shell="zsh"):
    # Run the unmodified bridge's offline first-use initialization. Retain
    # its defaults except for the requested language in the measured shell.
    env = dict(HOME=str(root), PATH="/usr/bin:/bin", LANG="C.UTF-8",
               PSCOMPLETIONS_DATA_DIR=str(other / "data"))
    flags = {"zsh": ["-dfc"], "bash": ["--noprofile", "--norc", "-c"], "fish": ["--no-config", "-c"]}
    subprocess.run(
        [shutil.which(shell), *flags[shell], f'source "$HOME/psc/PSCompletions.{shell}" && _psc_init'],
        cwd=root, env=env, timeout=20, check=True,
    )
    require_fresh(other)


def require_fresh(other):
    installed = {p.name for p in (other / "data/completions").iterdir() if p.is_dir()}
    if installed != {"psc"}:
        raise ValueError("Unexpected packages in a fresh offline installation")


def session(args, mode, lang, tasks, *, observe=trial, prepare=None, rows=None, initialize=b"", shell="zsh"):
    if shell not in paired["BRIDGES"] or (shell != "zsh" and mode == "rfig"):
        raise ValueError("Unsupported editor for this trial")
    with tempfile.TemporaryDirectory(prefix="bb-typing-") as home:
        root = Path(home)
        if prepare:
            prepare(root)
        else:
            bench["fixture"](root)
        compinit = shell == "zsh" and args.setup != "legacy"
        setup = bench["COMPINIT"] + " && " if compinit else ""
        if mode == "rfig":
            env = {
                "HOME": home,
                "LANG": "C.UTF-8",
                "SHELL": shutil.which("zsh"),
                "PATH": f"{root}/tools:/usr/bin:/bin",
            }
            subprocess.run(
                [args.rfig / "rfig", "init"], check=True, timeout=30, cwd=root, env=env
            )
            shutil.copyfile(args.rfig / "rfig.zsh", root / "rfig.zsh")
            setup += 'source "$HOME/rfig.zsh" && '
        if mode.startswith("psc"):
            other = root / "psc"
            ignore = ["temp", "home"]
            if args.setup == "fresh":
                ignore.append("data")
            shutil.copytree(args.psc, other, ignore=shutil.ignore_patterns(*ignore))
            if args.setup == "fresh":
                initialize_fresh(other, root, shell)
            path = other / "data/settings.json"
            opts = json.loads(path.read_text())
            opts["config"]["language"] = lang
            path.write_text(json.dumps(opts, ensure_ascii=False))
            setup += bridge_script(shell, mode)
        if mode in ("auto", "manual"):
            setup = ""
        if shell == "fish":
            # Keep the first-launch manual-page indexer out of the temporary
            # home. Otherwise it can outlive the editor and race cleanup.
            for base in (root / ".local/share", root / "cache"):
                (base / "fish/generated_completions").mkdir(parents=True, exist_ok=True)
            # A fixed, single-line prompt on both sides preserves screen
            # coordinates across commandline -f repaint and capture.
            setup = "function fish_prompt; printf 'BB> '; end; " + setup
        automatic = "zle" if shell == "zsh" else shell + "-auto"
        term = bench["Terminal"](
            args.exe,
            automatic if mode == "auto" else shell,
            root,
            root / "cache",
            enhanced=mode in ("auto", "manual"),
            language=lang,
            zsh_compinit=compinit,
        )
        try:
            term.cancel()
            widget = paired[{"zsh": "ZLE_INSTALL", "bash": "INSTALL", "fish": "FISH_INSTALL"}[shell]]
            if initialize or shell != "zsh":
                # Do not signal readiness if the selected environment failed.
                opening, closing = (b"begin; ", b"; end") if shell == "fish" else (b"{ ", b"; }")
                widget = opening + widget.rstrip(b"\r") + closing + b" || exit 1\r"
            term.write(setup.encode() + initialize + widget)
            term.read(b"BBARMED", 10)
            term.read(b"\0", 0.16, partial=True)
            if rows is None:
                rows = []
            for task in tasks:
                row = observe(term, mode, task)
                rows.append(row)
                if observe is trial and row["status"] != "ok":
                    print(mode, row["typed"], row["status"], row["rank"], flush=True)
            if args.setup == "fresh" and mode.startswith("psc"):
                require_fresh(other)
            if observe is trial:
                print(mode, lang, len(rows), sum(r["correct"] for r in rows), flush=True)
            return rows
        finally:
            term.close()


def check_rfig(directory):
    for name, value in {
        "rfig": "92c6e8d5364d73036013a0ce1dc4e8f50a7cda3ffdbb9be4d68b482514eb99f5",
        "rfig.zsh": "9ea6153ba2a86ed6da619bd0687305154d34d9bd635f11b0cadce6247decfe4d",
    }.items():
        if digest(directory / name) != value:
            raise ValueError("Expected pinned rfig v0.3.1")


def check_psc(args, mappings, *, shell="zsh"):
    for name, value in paired["HASH"].items():
        if digest(args.psc / "bin/linux-x64" / name) != value:
            raise ValueError("Expected pinned PSCompletions 8.0.6")
    bridges = paired["BRIDGES"]
    if shell == "pwsh":
        from pwsh_observer import ADAPTER
        if any(digest(args.psc / ("PSCompletions." + ext)) != value for ext, value in ADAPTER.items()):
            raise ValueError("Wrong PSCompletions PowerShell module")
    elif shell not in bridges or digest(args.psc / ("PSCompletions." + shell)) != bridges[shell]:
        raise ValueError("Wrong PSCompletions adapter")
    packages = {}
    if args.setup != "fresh":
        catalog = json.loads((args.psc / "data/temp/completions.json").read_bytes())
        aliases = json.loads((args.psc / "data/settings.json").read_bytes())["alias"]
        for cmd, pkg in mappings.items():
            if not re.fullmatch(r"[a-zA-Z0-9_+@.-]+", pkg) or pkg in (".", ".."):
                raise ValueError("Invalid package ID")
            packages[pkg] = (
                (args.psc / "data/completions" / pkg / ".update").read_text().strip()
            )
            if cmd not in aliases[pkg] or catalog["update"][pkg] != packages[pkg]:
                raise ValueError("Incomplete command mapping")
    return packages


def run(args):
    raw_tasks = args.tasks.read_bytes().replace(b"\r\n", b"\n")
    if hashlib.sha256(raw_tasks).hexdigest() != TASK_HASH:
        raise ValueError("The declared task set changed")
    tasks = json.loads(raw_tasks)["tasks"]
    if len(tasks) != 20 or sum(x["timed"] for x in tasks) != 19:
        raise ValueError("Incomplete task set")
    check_rfig(args.rfig)
    packages = check_psc(args, {"grep": "grep@GNU", "git": "git"})
    results = {
        "schema": 2,
        "setup": args.setup,
        "compinit": args.setup != "legacy",
        "task_hash": TASK_HASH,
        "blueberry": digest(args.exe),
        "editor": digest(Path(shutil.which("zsh"))),
        "shell": "zsh",
        "peers": ["PSCompletions 8.0.6", "rfig 0.3.1"],
        "packages": packages,
        "status": "incomplete",
        "runs": [],
    }
    with args.output.open("x") as out:
        try:
            for lang in ("zh-CN", "en-US"):
                for n in (1, 2):
                    for mode in (MODES if n == 1 else reversed(MODES)):
                        rows = session(args, mode, lang, tasks)
                        results["runs"].append(
                            {"language": lang, "round": n, "mode": mode, "rows": rows}
                        )
            results["status"] = "collected"
        finally:
            json.dump(results, out, ensure_ascii=False, indent=2)
            out.write("\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--setup", choices=("legacy", "fresh", "configured"), default="configured",
                        help="Fresh offline or configured packages with compinit. Legacy reproduces the earlier minimal profile.")
    for name in ("exe", "psc", "rfig", "tasks", "output"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    args.exe = bench["isolated_build"](parser, args.exe)
    args.psc = args.psc.resolve()
    args.rfig = args.rfig.resolve()
    run(args)
