"""Paired Bash / Zsh / Fish PTY trials with an isolated PSCompletions 8.0.6.

The editor's capture binding observes the edited buffer without submitting it.
Only the test fixture enters a command (to install the widget). Keep the peer
installation isolated. Do not point this at a personal data directory.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import runpy
import shutil
import shlex
import statistics
import tempfile

tools = runpy.run_path(str(Path(__file__).with_name("benchmark-unix.py")))
Terminal, now, ansi = (tools[k] for k in ("Terminal", "now", "ansi"))
END, DOWN = tools["END"], tools["DOWN"]
# First two examples per tool, shared unchanged between packages and locales.
TASKS = [
    ("git sw", "switch"), ("git sta", "status"), ("cargo bu", "build"),
    ("cargo tes", "test"), ("npm ins", "install"), ("npm ru", "run"),
    ("uv sy", "sync"), ("uv ve", "venv"), ("docker ps", "ps"),
    ("docker im", "images"), ("pip ins", "install"), ("pip un", "uninstall"),
    ("tmux new-s", "new-session"), ("tmux list-s", "list-sessions"),
    ("ssh -p", "-p"), ("ssh -i", "-i"), ("curl --out", "--output"),
    ("curl --hea", "--header"), ("systemctl sta", "status"),
    ("systemctl res", "restart"), ("cmake --bu", "--build"),
    ("cmake --ins", "--install"), ("apt ins", "install"), ("apt upd", "update"),
    ("rg --hid", "--hidden"), ("rg --ig", "--ignore-case"),
    # Separate holdout added after the initial CMake --install trial.
    ("git rev-p", "rev-parse"), ("cargo cl", "clippy"), ("npm uni", "uninstall"),
    ("uv ru", "run"), ("docker pu", "pull"), ("pip li", "list"),
    ("tmux kill-s", "kill-session"), ("ssh -F", "-F"), ("curl --loc", "--location"),
    ("systemctl ena", "enable"), ("cmake --pre", "--preset"),
    ("apt se", "search"), ("rg --fol", "--follow"),
]
HASH = {"psc": "452ca70b844aeff07a69f1b355fb867bd9af5f98b16520a5516becd8e8143e0b",
        "psc-menu": "d03fd86d5f78c4910b96d9ea9c50fa484ad96c332cb69355966e6afc2bce0f9b"}
CAPTURE = b"\x1b[21~"
# Previously seen developer tasks, independent of the sealed evaluation.
# Use actual package IDs. The executable typed in the shell can be an alias.
WORKFLOW_PACKAGES = {"python": "python3", "python3": "python3", "conda": "conda",
                     "grep": "grep@GNU", "ls": "ls@GNU", "pip": "pip"}
WORKFLOWS = [
    ("python --ver", "--version"), ("python3 --he", "--help"),
    ("python -m pip ins", "install"), ("python3 -m pip sho", "show"),
    ("python -m pip install --req", "--requirement"),
    ("python -m venv --sys", "--system-site-packages"),
    ("python3 -m pytest --col", "--collect-only"),
    ("conda act", "activate"), ("conda cre", "create"),
    ("conda env cr", "create"), ("conda env exp", "export"),
    ("conda env export --from", "--from-history"),
    ("conda env update --pru", "--prune"), ("conda list --rev", "--revisions"),
    ("conda run --no-ca", "--no-capture-output"), ("conda install --cha", "--channel"),
    ("grep --ig", "--ignore-case"), ("grep --line-n", "--line-number"),
    ("grep --rec", "--recursive"), ("grep --col", "--color"),
    ("ls --al", "--all"), ("ls --hu", "--human-readable"),
    ("ls --gro", "--group-directories-first"), ("ls --so", "--sort"),
    ("pip ins", "install"), ("pip sho", "show"), ("pip unin", "uninstall"),
    ("pip install --no-d", "--no-deps"),
]
INSTALL = (br"""__bb_read() { printf '\035%s\036' "$READLINE_LINE"; READLINE_LINE=""; READLINE_POINT=0; }; """
           br"""bind -x '"\e[21~":__bb_read'; printf 'BB%s\n' ARMED"""+b"\r")


ZLE_INSTALL = (br"""__bb_read() { printf '\035%s\036' "$BUFFER"; BUFFER=""; CURSOR=0; }; """
               br"""zle -N __bb_read; bindkey $'\e[21~' __bb_read; printf 'BB%s\n' ARMED"""+b"\r")
FISH_INSTALL = (br"""function __bb_read; printf '\035%s\036' (commandline -b | string collect); """
                br"""commandline -r ''; commandline -f repaint; end; """
                br"""if string match -q '3.*' "$version"; bind \e\[21~ __bb_read; """
                br"""else; bind f10 __bb_read; end; and printf 'BB%s\n' ARMED"""+b"\r")
BRIDGES = {
    "zsh": "6bbb7efa2c61a59b6850ae5ad11cb86ae7506a75bc15331f8e3756b5e48854b6",
    "bash": "b1eda9c4f68426022830df62d2d7c5f15a5374ddb3e77a205a18e974d0ed5c3f",
    "fish": "dbeea3e0aced72ccb14a49a1217a11a5edf0db3198c714a144ff0ec3129e6b9c",
}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def labels(raw, peer):
    text = ansi.sub(b"", raw).decode(errors="replace")
    if peer:
        # Each cell of the left column starts with the vertical marker.
        return re.findall(r"▍(?:>)?[ ]+([^ \r\n│▍]+)", text)
    result = []
    for line in text.splitlines():
        if line.startswith(("│› ", "│  ")):
            parts = line[3:].split("│")[0].split()
            if len(parts) >= 2:
                result.append(parts[1])
    return result


def trial(t, peer, line, expected, *, allow_direct=False):
    t.write(line.encode())
    if t.shell == "fish":
        t.read(lambda raw: line.encode() in ansi.sub(b"", raw))
    else:
        t.read(line.encode())
    start = t.write(b"\t" if peer else tools["F6"])
    first = None

    def frame(raw):
        nonlocal first
        options = labels(raw, peer)
        if options and first is None:
            first = t.received
        # Wait for the initial full frame. A single read may also carry the
        # first repaint. Only inspect the first rendered item list.
        if peer:
            return b"\x1b[?1049h" in raw and raw.count(b"\x1b[?25l") >= 2
        return b"Esc " in raw

    _, raw = t.read(frame, 1.5, partial=True)
    menu = b"\x1b[?1049h" in raw and END not in raw
    options = labels(raw, peer)
    target = line.rsplit(" ", 1)[0]+" "+expected
    rank = options.index(expected)+1 if expected in options else None
    record = dict(line=line, target=target, visible=options, rank=rank,
                  first_ms=(first-start)/1e6 if first else None,
                  top3=bool(rank and rank<=3), keys=None, complete_ms=None)
    if menu:
        if rank:
            for _ in range(rank-1):
                t.write(DOWN)
                t.read(b"\x1b[?25l" if peer else b"Esc ")
            # Tab and Enter are sent only to a positively identified menu.
            t.write(b"\r" if peer else b"\t")
        else:
            t.write(b"\x03")
        t.read(END)
    t.write(CAPTURE)
    finish, raw = t.read(b"\x1e")
    if b"\x1d" not in raw:
        raise RuntimeError(f"missing start of {t.shell} editor capture")
    picked = raw.split(b"\x1d")[-1].split(b"\x1e")[0].decode(errors="replace")
    record["buffer"] = picked
    # An editor may immediately fill a unique match without showing a
    # menu. Credit the buffer but do not invent a rank or a visibility time.
    direct = allow_direct and not menu and picked.rstrip(" ") == target and line != target
    record["correct"] = bool((rank or direct) and picked.rstrip(" ") == target)
    if allow_direct:
        record["direct"] = direct
    if record["correct"]:
        record.update(keys=(1 if direct else 1+rank),
                      complete_ms=None if direct else (finish-start)/1e6)
    return record


def session(opts, base, language, peer, count):
    with tempfile.TemporaryDirectory(prefix="bbpaired-") as tmp:
        root = Path(tmp)
        tools["fixture"](root)
        if opts.suite == "contexts":
            # Measure static Docker options without reading a live daemon.
            docker = root/"tools/docker"
            docker.write_text("#!/bin/sh\nexit 1\n")
            docker.chmod(0o700)
        other = None
        if peer:
            other = root/"psc"
            shutil.copytree(base, other, ignore=shutil.ignore_patterns("home", "temp"))
            path = other/"data/settings.json"
            settings = json.loads(path.read_text())
            settings["config"]["language"] = language
            path.write_text(json.dumps(settings, ensure_ascii=False))
        t = Terminal(opts.exe, opts.shell, root, root/"cache", enhanced=not peer,
                     psc=other if opts.shell == "bash" else None, language=language)
        try:
            if peer and opts.shell != "bash":
                t.cancel()
                data = shlex.quote(str(other/"data"))
                entry = shlex.quote(str(other/("PSCompletions."+opts.shell)))
                if opts.shell == "fish":
                    setup = (f"set -gx PSCOMPLETIONS_DATA_DIR {data}; source {entry}; "
                             "and test \"$_PSC_DEPS_OK\" = 1; and bind tab | string match -q '*_psc_complete*'; and ")
                else:
                    setup = f"export PSCOMPLETIONS_DATA_DIR={data}; source {entry} && "
                t.write((setup+"printf 'BB%s\\n' LOADED\r").encode())
                t.read(b"BBLOADED", 10)
                t.read(b"\x1b[?2004h", .3, partial=True)
            t.cancel()
            t.write({"bash": INSTALL, "zsh": ZLE_INSTALL, "fish": FISH_INSTALL}[opts.shell])
            t.read(b"BBARMED")
            t.read(b"\0", .04, partial=True)
            rows = []
            for line, target in TASKS[:count]:
                rows.append(trial(t, peer, line, target, allow_direct=opts.suite == "workflows"))
            return rows
        finally:
            t.close()


def measure(opts):
    base = opts.peer.resolve()
    for name, expected in HASH.items():
        if digest(base/"bin/linux-x64"/name) != expected:
            raise ValueError(f"Unrecognized peer {name}")
    packages = {p.parent.name:p.read_text().strip()
                for p in (base/"data/completions").glob("*/.update")}
    catalog = json.loads((base/"data/temp/completions.json").read_text())
    bridge = digest(base/("PSCompletions."+opts.shell))
    if bridge != BRIDGES[opts.shell]:
        raise ValueError(f"Unrecognized {opts.shell} bridge")
    result = dict(shell=opts.shell, suite=opts.suite, build=digest(opts.exe), peer="PSCompletions 8.0.6",
                  peer_hash=HASH, peer_catalog_count=catalog["count"],
                  peer_bridge=bridge, packages=packages,
                  sessions=[])
    shell = shutil.which(opts.shell)
    if not shell:
        raise ValueError("Missing " + opts.shell)
    result["shell_sha256"] = digest(Path(shell))
    if opts.suite == "workflows":
        aliases = json.loads((base/"data/settings.json").read_text())["alias"]
        for command, package in WORKFLOW_PACKAGES.items():
            if (package not in packages or packages[package] != catalog["update"].get(package)
                    or command not in aliases.get(package, [])):
                raise ValueError(f"Missing or stale mapping for {command} in {package}")
        result["command_packages"] = WORKFLOW_PACKAGES
        result["catalog_sha256"] = digest(base/"data/temp/completions.json")
    for lang in ("zh-CN", "en-US"):
        for repeat in range(opts.rounds):
            for peer in ([False, True] if repeat%2==0 else [True, False]):
                name = "PSCompletions" if peer else "Blueberry"
                rows = session(opts, base, lang, peer, opts.count)
                result["sessions"].append(dict(language=lang, round=repeat+1, tool=name, rows=rows))
                # Dynamic menus can display names from the user's machine.
                # Keep ranks and successful buffers, never unrelated names.
                if opts.suite in ("contexts", "workflows"):
                    for row in rows:
                        row.pop("visible")
                        if not row["correct"]:
                            row.pop("buffer")
                timings = [r["first_ms"] for r in rows if r["first_ms"] is not None]
                print(name, lang, len(rows), "top3", sum(r["top3"] for r in rows),
                      "correct", sum(r["correct"] for r in rows), "timed", len(timings),
                      "median_ms", statistics.median(timings) if timings else None, flush=True)
                if opts.count < len(TASKS) and opts.suite == "shared":
                    print([(r["line"], r["visible"][:4], r["buffer"]) for r in rows])
    return result


def context_tasks():
    source = Path(__file__).resolve().parents[1]/"tests/fixtures/context-quality.txt"
    return [tuple(row.split("|", 1)) for row in source.read_text(encoding="utf8").splitlines()
            if row and not row.startswith("[")]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("peer", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--shell", choices=sorted(BRIDGES), default="bash")
    parser.add_argument("--suite", choices=["shared", "contexts", "workflows"], default="shared")
    parser.add_argument("--count", type=int)
    parser.add_argument("--rounds", type=int, default=2)
    args = parser.parse_args()
    args.exe = tools["isolated_build"](parser, args.exe)
    if args.suite == "contexts":
        TASKS = context_tasks()
    elif args.suite == "workflows":
        TASKS = WORKFLOWS
    if args.count is None:
        args.count = len(TASKS)
    if not 0 < args.count <= len(TASKS) or args.rounds < 1:
        parser.error("Invalid trial count")
    with args.output.open("x") as out:
        json.dump(measure(args), out, indent=2, ensure_ascii=False)
        out.write("\n")
