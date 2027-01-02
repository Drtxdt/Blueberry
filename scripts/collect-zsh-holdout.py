"""Observe a frozen Zsh, Bash, Fish or pwsh pair in an isolated, offline Linux environment."""
import argparse
import hashlib
import json
from pathlib import Path
import runpy
import shutil
import tempfile
from datetime import datetime, timezone
import pwsh_observer

SCRIPTS = Path(__file__).resolve().parent
TRIAL = runpy.run_path(str(SCRIPTS / "compare-typing.py"))
AUDIT = runpy.run_path(str(SCRIPTS.parent / "docs/validation/audit-holdout.py"))
UNIX = runpy.run_path(str(SCRIPTS / "verify-unix-benchmarks.py"))
require = AUDIT["require"]
digest = TRIAL["digest"]
# Some synchronous widgets run a provider on each byte of a queued
# prefix. This limit is solely for proving that the prefix was entered.
# The final key, navigation and cancellation keep their own clocks.
PREFIX_SETUP_SECONDS = 20

# Fixed, trusted setup in an offline Jammy container only. The plan must
# never provide a shell program, paths to source or arbitrary variables.
INITIALIZE = {
    "plain": b"",
    "jammy-humble": (
        b"export CONDA_CHANGEPS1=false && source /opt/ros/humble/setup.zsh && "
        b"source /candidate/miniconda3/etc/profile.d/conda.sh && conda activate base && "
        b"[[ $CONDA_PREFIX = /candidate/miniconda3 && $ROS_DISTRO = humble ]] && "
        b'python -m pip --version >/dev/null && ros2 --help >/dev/null 2>"$HOME/.ros-cli-errors" && '
        b'test ! -s "$HOME/.ros-cli-errors" && '
    ),
}


def fixture_script(shell, fixture, peer):
    # Only static code enters the test session. Never interpolate fields from
    # an individual task into an executable setup command.
    require(shell in TRIAL["paired"]["BRIDGES"] or shell == "pwsh", "Unknown editor")
    require(peer != "rfig" or shell == "zsh", "This rfig bridge requires Zsh")
    if fixture == "jammy-humble-py310":
        # Conda 23.11 base ships Python 3.8 here. Keep its CLI active, but
        # use the same Jammy Python and pip for every editor and every tool.
        if shell == "pwsh":
            return pwsh_observer.HUMBLE_PY310.encode()
        setup = fixture_script(shell, "jammy-humble", peer)
        if shell == "fish":
            return (setup + b"set -gx VIRTUAL_ENV /candidate/venv && set -gx PATH $VIRTUAL_ENV/bin $PATH && "
                    b"test (command -s python3) = /candidate/venv/bin/python3 && "
                    b"test (command -s pip3) = /candidate/venv/bin/pip3 && pip3 --version >/dev/null && ")
        extra = b'export VIRTUAL_ENV=/candidate/venv && export PATH="$VIRTUAL_ENV/bin:$PATH" && '
        if shell == "bash":
            # The peer reads complete -p directly. Register the stock lazy
            # handlers on both sides without asking for any task candidates.
            extra += (
                b"source /usr/share/bash-completion/bash_completion && "
                b"for prog in git make curl gcc diff cat cut date grep head ln mv sort tail uniq xargs "
                b"readlink python3 pip3 conda ros2; do complete -p \"$prog\" >/dev/null 2>&1 || "
                b"_completion_loader \"$prog\" >/dev/null 2>&1 || :; done && unset prog && "
                b"complete -p git >/dev/null && "
            )
        return (setup + extra + b'test "$(command -v python3)" = /candidate/venv/bin/python3 && '
                b'test "$(command -v pip3)" = /candidate/venv/bin/pip3 && pip3 --version >/dev/null && ')
    require(fixture in INITIALIZE, "Unknown fixture")
    if fixture == "plain":
        return b""
    if shell == "pwsh":
        return pwsh_observer.HUMBLE.encode()
    if shell == "fish":
        # Humble provides no setup.fish. Import only path and ROS metadata
        # from its clean bash environment, then use Conda's native fish hook.
        return (
            b"begin; for item in (/bin/bash --noprofile --norc -c "
            b"'source /opt/ros/humble/setup.bash && env -0' | string split0); "
            b"set -l pair (string split -m1 = -- $item); switch $pair[1]; "
            b"case PATH PYTHONPATH AMENT_PREFIX_PATH COLCON_PREFIX_PATH CMAKE_PREFIX_PATH "
            b"LD_LIBRARY_PATH PKG_CONFIG_PATH 'ROS_*'; set -gx $pair[1] \"$pair[2]\"; end; end; end; "
            b"set -gx CONDA_CHANGEPS1 false && source /candidate/miniconda3/etc/fish/conf.d/conda.fish && "
            b"conda activate base && test \"$CONDA_PREFIX\" = /candidate/miniconda3 && "
            b'test "$ROS_DISTRO" = humble && python -m pip --version >/dev/null && '
            b'ros2 --help >/dev/null 2>"$HOME/.ros-cli-errors" && test ! -s "$HOME/.ros-cli-errors" && '
        )
    if shell == "bash":
        return INITIALIZE[fixture].replace(b"setup.zsh", b"setup.bash")
    return INITIALIZE[fixture]


def edit_visible(screen, shell, text, suffix):
    expected = "BB> " + text + suffix
    line = TRIAL["line_at"](screen, 0)
    if shell != "fish":
        if line.rstrip(" ") != expected.rstrip(" "):
            return False
        if not text.endswith(" "):
            return True
        # A control-only response looks identical to a trailing space on a
        # padded terminal row. Wait for the cursor to cross the new column.
        from wcwidth import wcswidth
        return screen.cursor.y == 0 and screen.cursor.x == wcswidth("BB> " + text)
    # Fish can suggest a path in dim text after the editable buffer. Do not
    # count the ghost text as a typed key. The real cursor must have moved
    # to the matching column, including when the suffix or a glyph is wide.
    from wcwidth import wcswidth
    return (line.startswith(expected) and screen.cursor.y == 0
            and screen.cursor.x == wcswidth("BB> " + text))


def observe(term, mode, task):
    typed, suffix = task["typed"], task["suffix"]
    require(typed and (typed + suffix).isprintable(), "Expected printable single-line input")
    screen = TRIAL["TerminalScreen"](120, 30)
    screen.feed(b"BB> ")
    manual = mode in TRIAL["TRIGGER"]
    shell = getattr(term, "shell", "zsh")
    overlay = mode == "auto" and shell in ("bash", "fish", "pwsh")
    row = dict(id=task["id"], typed=typed, suffix=suffix, labels=[])

    def wait(predicate, seconds, *, need_frame=True):
        offset = 0
        matched = False

        def receive(raw):
            nonlocal offset, matched
            chunk = raw[offset:]
            offset = len(raw)
            screen.feed(chunk)
            if overlay and need_frame:
                # Unlike ZLE, the overlay clears and redraws the list on
                # every edit. A shell echo can arrive before its clear. Wait
                # for a newly painted selection, even for a unique hit.
                _, marker, frame = raw.rpartition(b"\x1b7")
                if not marker or "›".encode() not in frame or b"\x1b[0m\x1b8" not in frame:
                    return False
            matched = predicate()
            return matched

        term.read(receive, seconds, partial=True)
        return matched

    def line():
        return TRIAL["line_at"](screen.screen, 0).rstrip(" ")

    # Allow earlier automatic suggestions to settle before the final key.
    # The suffix is part of the editable line, never an executed command.
    before = typed[:-1] + suffix
    if before:
        if shell == "pwsh":
            # PSReadLine uses UTF-16 offsets. Don't steer into the middle
            # of a surrogate pair or assume that one Ctrl+B always suffices.
            require(all(ord(c) <= 0xffff for c in suffix), "Unsupported PowerShell suffix")
        term.write(before.encode() + b"\x02" * len(suffix))
        wait(lambda: False, .18)

        def prefix_visible():
            return screen.primary is None and edit_visible(screen.screen, shell, typed[:-1], suffix)

        if not prefix_visible():
            # Some synchronous widgets are still handling earlier keys.
            # Finish setup before sending the timed key, even for a prefix
            # with no matches (hence no new overlay frame).
            require(wait(prefix_visible, PREFIX_SETUP_SECONDS, need_frame=False), "Prefix not visible")
            wait(lambda: False, .18)
        require(prefix_visible(), "Prefix not visible")
    path = task.get("path", False)
    # Incremental renderers may keep a single selected match entirely
    # unchanged. Mark that case separately from a menu painted after input.
    prior = TRIAL["labels"](screen.screen, mode, path=path) if not manual else []
    screen.screen.dirty.clear()
    written = term.write(typed[-1].encode())
    target = ("BB> " + typed + suffix).rstrip(" ")
    if manual:
        wait(lambda: edit_visible(screen.screen, shell, typed, suffix), 2)
        require(edit_visible(screen.screen, shell, typed, suffix), "Final key was not echoed")
        trigger = term.write(TRIAL["TRIGGER"][mode])
    else:
        trigger = written
    row["after_input_ns"] = trigger - written

    selected = False
    step = None

    def check():
        nonlocal selected, step
        if step is None and term.received - trigger > AUDIT["MENU_NS"]:
            return False
        if manual != (screen.primary is not None):
            # Credit a unique insertion only after reading the real buffer.
            if not (mode.startswith("psc-") and line() != target
                    and line().startswith("BB> ") and AUDIT["matches"](task, line()[4:])):
                return False
            # Fish can already be predicting the entire target while the
            # peer is starting. F10 must not be sent into that pending menu.
            if shell != "fish":
                return True
            actual = line()[4:]
            prefix = actual[:len(actual) - len(suffix)]
            return any(edit_visible(screen.screen, shell, value, suffix)
                       for value in (prefix, prefix + " "))
        if not manual and not edit_visible(screen.screen, shell, typed, suffix):
            return False
        entries = TRIAL["labels"](screen.screen, mode, path=path)
        retained = not manual and not overlay and not screen.screen.dirty.difference({0})
        if retained and not (entries == prior and len(entries) == 1
                             and entries[0][1] and entries[0][0] in task["labels"]):
            return False
        if "visible_ns" not in row:
            row["labels"] = [name for name, _ in entries]
            row["retained"] = retained
            if not any(name in task["labels"] for name in row["labels"]):
                return False
            row["visible_ns"] = term.received - trigger
        offset = AUDIT["selection_offset"](entries, task["labels"])
        if offset is None:
            return False
        selected = offset == 0
        if step is None:
            step = offset
            return True
        return selected

    matched = wait(check, AUDIT["MENU_NS"] / 1e9)
    if step and not selected:
        for _ in range(abs(step)):
            term.write(TRIAL["DOWN"] if step > 0 else b"\x1b[A")
        matched = wait(check, .5)
    if not matched:
        row["timed_out"] = True
        if manual and screen.primary is None:
            # Preserve the miss. A late alternate screen must receive cancel
            # before the editor can read F10. Never accept during cleanup.
            wait(lambda: screen.primary is not None, 2)
    if selected and (screen.primary is not None) == manual:
        # The peer's Enter key must only reach a confirmed alternate screen.
        row["accept_ns"] = term.write(TRIAL["ACCEPT"][mode]) - trigger
    if screen.primary is not None:
        if "accept_ns" not in row:
            term.write(b"\x03")
        _, raw = term.read(TRIAL["bench"]["END"])
        require(pwsh_observer.REJECTED not in raw, "Picker closed before confirmation")
    term.write(TRIAL["CAPTURE"])
    finish, raw = term.read(b"\x1e")
    require(b"\x1d" in raw and pwsh_observer.REJECTED not in raw, "Missing editor buffer witness")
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


def session(args, mode, lang, tasks, *, shell, initialize=b"", rows=None, directories=()):
    def setup(root):
        prepare(root, directories)

    if shell == "pwsh":
        return pwsh_observer.session(args, mode, lang, tasks, prepare=setup, rows=rows,
                                     observe=observe, initialize=initialize, trial=TRIAL)
    return TRIAL["session"](args, mode, lang, tasks, prepare=setup, rows=rows,
                            observe=observe, initialize=initialize, shell=shell)


def collect(args):
    raw = args.plan.read_bytes()
    require(hashlib.sha256(raw).hexdigest() == args.plan_sha256, "Different trial plan")
    plan = AUDIT["read"](raw)
    tasks = AUDIT["validate"](plan, AUDIT["read"]((AUDIT["BASE"] / "holdout-v1.json").read_bytes()))
    require(digest(args.deck) == plan["deck_sha256"], "Wrong source deck")
    require(tasks, "No applicable tasks")
    editor = plan["shell"]
    require(all((t["typed"] + t["suffix"]).isprintable() for t in tasks), "Non-printable input")
    args.setup = plan["setup"]
    initialize = fixture_script(editor, plan["fixture"], plan["pair"][1])
    if plan["pair"][1] != "rfig" and args.setup == "configured":
        require(plan["mappings"] and plan["packages"], "Configured PSCompletions needs package mappings")
    if plan["pair"][1] == "rfig":
        TRIAL["check_rfig"](args.peer)
        args.rfig = args.peer
        peer, version = args.rfig / "rfig", "0.3.1"
        packages = {}
    else:
        args.psc = args.peer
        packages = TRIAL["check_psc"](args, plan["mappings"], shell=editor)
        peer, version = args.psc / "bin/linux-x64/psc", "8.0.6"
    require(plan["peer_version"] == version and plan["packages"] == packages, "Peer setup changed")
    binary = UNIX["checked_payload"](args.bundle, plan["package"], plan["commit"])
    require(shutil.which(editor), "Editor unavailable")
    shell = Path(shutil.which(editor))
    result = dict(plan_sha256=args.plan_sha256, started_utc=datetime.now(timezone.utc).isoformat(),
                  packages=packages, fixture=plan["fixture"], commit=plan["commit"], runs=[])
    if "package_manifest" in plan:
        AUDIT["check_packages"](args.peer / "data", plan)
        result["package_manifest"] = plan["package_manifest"]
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
                            session(args, mode, lang, tasks, rows=run["rows"], initialize=initialize,
                                    shell=editor, directories=plan.get("directories", []))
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
