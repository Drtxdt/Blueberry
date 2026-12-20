"""Collect one frozen pair of Zsh trials in an isolated, offline test environment."""
import argparse
import hashlib
import json
from pathlib import Path
import runpy
import shutil
import tempfile
from datetime import datetime, timezone

SCRIPTS = Path(__file__).resolve().parent
TRIAL = runpy.run_path(str(SCRIPTS / "compare-typing.py"))
AUDIT = runpy.run_path(str(SCRIPTS.parent / "docs/validation/audit-holdout.py"))
UNIX = runpy.run_path(str(SCRIPTS / "verify-unix-benchmarks.py"))
require = AUDIT["require"]
digest = TRIAL["digest"]

# Fixed, trusted setup in an offline Jammy container only. The plan must
# never provide a shell program, paths to source or arbitrary variables.
INITIALIZE = {
    "plain": b"",
    "jammy-humble": (
        b"export CONDA_CHANGEPS1=false && source /opt/ros/humble/setup.zsh && "
        b"source /candidate/miniconda3/etc/profile.d/conda.sh && conda activate base && "
        b"[[ $CONDA_PREFIX = /candidate/miniconda3 && $ROS_DISTRO = humble ]] && "
        b"python -m pip --version >/dev/null && ros2 --help >/dev/null && "
    ),
}


def observe(term, mode, task):
    typed, suffix = task["typed"], task["suffix"]
    require(typed and (typed + suffix).isprintable(), "Expected printable ZLE input")
    screen = TRIAL["TerminalScreen"](120, 30)
    screen.feed(b"BB> ")
    manual = mode in TRIAL["TRIGGER"]
    row = dict(id=task["id"], typed=typed, suffix=suffix, labels=[])

    def wait(predicate, seconds):
        offset = 0

        def receive(raw):
            nonlocal offset
            chunk = raw[offset:]
            offset = len(raw)
            screen.feed(chunk)
            return predicate()

        term.read(receive, seconds, partial=True)

    def line():
        return TRIAL["line_at"](screen.screen, 0).rstrip(" ")

    # Allow earlier automatic suggestions to settle before the final key.
    # The suffix is part of the editable line, never an executed command.
    before = typed[:-1] + suffix
    if before:
        term.write(before.encode() + b"\x02" * len(suffix))
        wait(lambda: False, .18)
        require(screen.primary is None and line() == ("BB> " + before).rstrip(" "), "Prefix not visible")
    path = task.get("path", False)
    # Incremental renderers may keep a single selected match entirely
    # unchanged. Mark that case separately from a menu painted after input.
    prior = TRIAL["labels"](screen.screen, mode, path=path) if not manual else []
    screen.screen.dirty.clear()
    written = term.write(typed[-1].encode())
    target = ("BB> " + typed + suffix).rstrip(" ")
    if manual:
        wait(lambda: line() == target, 2)
        require(line() == target, "Final key was not echoed")
        trigger = term.write(TRIAL["TRIGGER"][mode])
    else:
        trigger = written
    row["after_input_ns"] = trigger - written

    selected = False
    step = 0

    def check():
        nonlocal selected, step
        if manual != (screen.primary is not None):
            # Credit a unique insertion only after reading the real buffer.
            return (mode.startswith("psc-") and line() != target
                    and line().startswith("BB> ") and AUDIT["matches"](task, line()[4:]))
        if not manual and line() != target:
            return False
        entries = TRIAL["labels"](screen.screen, mode, path=path)
        retained = not manual and not screen.screen.dirty.difference({0})
        if retained and not (entries == prior and len(entries) == 1
                             and entries[0][1] and entries[0][0] in task["labels"]):
            return False
        if "visible_ns" not in row:
            row["labels"] = [name for name, _ in entries]
            row["retained"] = retained
        for pos, (name, active) in enumerate(entries):
            if name not in task["labels"]:
                continue
            if "visible_ns" not in row:
                row["visible_ns"] = term.received - trigger
                step = pos
                selected = active
                return True
            if active:
                selected = True
                return True
        return False

    wait(check, 1.5)
    if step and not selected:
        for _ in range(step):
            term.write(TRIAL["DOWN"])
        wait(check, .5)
    if selected and (screen.primary is not None) == manual:
        # The peer's Enter key must only reach a confirmed alternate screen.
        row["accept_ns"] = term.write(TRIAL["ACCEPT"][mode]) - trigger
    if screen.primary is not None:
        if "accept_ns" not in row:
            term.write(b"\x03")
        term.read(TRIAL["bench"]["END"])
    term.write(TRIAL["CAPTURE"])
    finish, raw = term.read(b"\x1e")
    require(b"\x1d" in raw, "Missing ZLE buffer witness")
    row["buffer"] = raw.rsplit(b"\x1d", 1)[-1].split(b"\x1e", 1)[0].decode()
    row["buffer_ns"] = finish - trigger
    term.read(b"\0", .04, partial=True)
    AUDIT["observation"](task, mode, row)
    return row


def prepare(root, dirs):
    (root / "tools").mkdir()
    for directory in dirs:
        path = Path(directory)
        require(not path.is_absolute() and ".." not in path.parts and path.parts
                and not any(s.startswith(".") for s in path.parts), "Invalid path fixture")
        (root / path).mkdir(parents=True, exist_ok=True)


def collect(args):
    raw = args.plan.read_bytes()
    require(hashlib.sha256(raw).hexdigest() == args.plan_sha256, "Different trial plan")
    plan = AUDIT["read"](raw)
    tasks = AUDIT["validate"](plan, AUDIT["read"]((AUDIT["BASE"] / "holdout-v1.json").read_bytes()))
    require(digest(args.deck) == plan["deck_sha256"], "Wrong source deck")
    require(plan["shell"] == "zsh" and tasks, "A Zsh review is required")
    require(all((t["typed"] + t["suffix"]).isprintable() for t in tasks), "Non-printable input")
    args.setup = plan["setup"]
    initialize = INITIALIZE[plan["fixture"]]
    if plan["pair"][1] != "rfig" and args.setup == "configured":
        require(plan["mappings"] and plan["packages"], "Configured PSCompletions needs package mappings")
    if plan["pair"][1] == "rfig":
        TRIAL["check_rfig"](args.peer)
        args.rfig = args.peer
        peer, version = args.rfig / "rfig", "0.3.1"
        packages = {}
    else:
        args.psc = args.peer
        packages = TRIAL["check_psc"](args, plan["mappings"])
        peer, version = args.psc / "bin/linux-x64/psc", "8.0.6"
    require(plan["peer_version"] == version and plan["packages"] == packages, "Peer setup changed")
    binary = UNIX["checked_payload"](args.bundle, plan["package"], plan["commit"])
    require(shutil.which("zsh"), "Zsh unavailable")
    shell = Path(shutil.which("zsh"))
    result = dict(plan_sha256=args.plan_sha256, started_utc=datetime.now(timezone.utc).isoformat(),
                  packages=packages, fixture=plan["fixture"], commit=plan["commit"], runs=[])
    with tempfile.TemporaryDirectory(prefix="bb-observe-") as root:
        args.exe = Path(root) / "blueberry"
        args.exe.write_bytes(binary)
        args.exe.chmod(0o700)
        with args.output.open("x", encoding="utf-8") as out:
            try:
                for lang in ("zh-CN", "en-US"):
                    for n in (1, 2):
                        pair = plan["pair"] if n == 1 else reversed(plan["pair"])
                        for mode in pair:
                            for path, label in ((args.exe, "blueberry"), (peer, "peer"), (shell, "editor")):
                                require(digest(path) == plan[label], "Executable changed")
                            print(lang, n, mode, flush=True)
                            run = dict(language=lang, round=n, mode=mode, rows=[],
                                       editor=digest(shell), executable=digest(
                                           args.exe if mode == plan["pair"][0] else peer))
                            result["runs"].append(run)
                            TRIAL["session"](args, mode, lang, tasks, observe=observe, rows=run["rows"],
                                             initialize=initialize,
                                             prepare=lambda p: prepare(p, plan.get("directories", [])))
            except BaseException as exc:
                result["failed"] = type(exc).__name__
                raise
            finally:
                json.dump(result, out, ensure_ascii=False, indent=2)
                out.write("\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("plan", "deck", "bundle", "peer", "output"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--plan-sha256", required=True)
    collect(parser.parse_args())
