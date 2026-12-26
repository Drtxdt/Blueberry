"""Measure automatic completion across a PATH switch and a large directory.

No profile, history, mounted home or external tools are needed by the fixture.
The two switches execute fixed setup files in a temporary home. The synthetic
commands are never submitted. This diagnostic is separate from qualification.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import tempfile

from unix_pwsh_screen import TerminalScreen

HERE = Path(__file__).resolve().parent
BENCH = runpy.run_path(str(HERE / "benchmark-unix.py"))
VERIFY = runpy.run_path(str(HERE / "verify-unix-benchmarks.py"))
MODES = ("zle", "bash-auto", "fish-auto", "pwsh-auto")
PREFIX = "bbprobe-local-"


def fixture(root, shell, entries):
    for sub in ("tools", "current", "dense"):
        (root / sub).mkdir()
    stub = root / "tools" / (PREFIX + "original")
    stub.write_text("#!/bin/sh\nexit 1\n")
    stub.chmod(0o700)
    os.link(stub, root / "current" / (PREFIX + "switched"))
    for i in range(entries):
        os.link(stub, root / "dense" / f"bbnoise-{i:05d}")
    (root / "dense" / "bbproject-target").mkdir()
    for name, bins in [("switch", ["dense", "current"]), ("restore", ["tools"])]:
        paths = [f"$HOME/{sub}" for sub in bins] + ["/usr/bin", "/bin"]
        # The PATH contains only the test tools and system executables.
        sentinel = f"BB_{name.upper()}_READY"
        if shell == "fish":
            script = f"set -gx PATH {' '.join(paths)}\necho {sentinel}\n"
        elif shell == "pwsh":
            script = f'$env:PATH="{":".join(paths)}"\nWrite-Output {sentinel}\n'
        else:
            script = f'export PATH="{":".join(paths)}"\nprintf "%s\\n" {sentinel}\n'
        (root / f"{name}.ps1").write_text(script)


class Observer(BENCH["Terminal"]):
    def __init__(self, *args):
        self.display = TerminalScreen(120, 30)
        super().__init__(*args)

    def read(self, expected, *args, **kwargs):
        if self.shell == "pwsh":
            self.display = self.terminal
            return super().read(expected, *args, **kwargs)
        offset = 0

        def feed(data):
            nonlocal offset
            self.display.feed(data[offset:])
            offset = len(data)
            return expected(data) if callable(expected) else expected in data

        return super().read(feed, *args, **kwargs)

    def change(self, name):
        source = "source" if self.shell == "fish" else "."
        started = self.write(f"{source} ./{name}.ps1\r".encode())
        marker = f"BB_{name.upper()}_READY".encode()
        ready, _ = self.read(lambda data: marker in data and self.prompt in data.split(marker, 1)[1])
        return (ready - started) / 1e6

    def observe(self, line, expected, stale=None):
        first = outdated = None
        started = self.write(line.encode())

        def visible(_):
            nonlocal first, outdated
            rows = self.display.screen.display
            if not any("F7 " in row for row in rows):
                return False
            labels = [row.split("›", 1)[1].split("│", 1)[0] for row in rows if "›" in row]
            elapsed = (self.received - started) / 1e6
            if stale and outdated is None and any(stale in row for row in labels):
                outdated = elapsed
            if first is None and any(expected in row for row in labels):
                first = elapsed
            return first is not None

        self.read(visible, 3, partial=True)
        self.cancel()
        return dict(first_ms=first, stale_ms=outdated)


def trial(exe, mode, entries):
    with tempfile.TemporaryDirectory(prefix="bbchange-") as tmp:
        root = Path(tmp)
        shell = "zsh" if mode == "zle" else mode.removesuffix("-auto")
        fixture(root, shell, entries)
        t = Observer(exe, mode, root, root / "cache")
        try:
            t.cancel()
            t.index_state("cold")
            data = {"baseline": t.observe(PREFIX, PREFIX + "original")}
            for name, expected, stale in (("switch", "switched", "original"),
                                          ("restore", "original", "switched")):
                ready = t.change(name)
                observed = t.observe(PREFIX, PREFIX + expected, PREFIX + stale)
                observed["prompt_ms"] = ready
                data[name] = observed
            for name in ("large_first", "large_repeat"):
                data[name] = t.observe("cd ./dense/bbpro", "bbproject-target")
            return data
        finally:
            t.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--rig", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--shell", choices=MODES)
    parser.add_argument("--entries", type=int, default=8192)
    parser.add_argument("--samples", type=int, default=3)
    args = parser.parse_args()
    if not 1 <= args.entries <= 50000 or args.samples < 1:
        parser.error("Invalid sample or entry count")
    raw = VERIFY["checked_payload"](args.bundle, args.sha256, args.commit)
    args.output.mkdir(parents=True, exist_ok=False)
    modes = (args.shell,) if args.shell else MODES
    with tempfile.TemporaryDirectory(prefix="bbchanges-tool-") as temp:
        exe = Path(temp) / "blueberry"
        exe.write_bytes(raw)
        exe.chmod(0o700)
        failed = False
        for mode in modes:
            args.shell = mode
            if not check(args, exe):
                failed = True
        return int(failed)


def check(args, exe):
    report = dict(sha256=hashlib.sha256(exe.read_bytes()).hexdigest(),
                  diagnostic_only=True, status="incomplete", entries=args.entries,
                  timeout_ms=3000, samples=args.samples, trials=[])
    BENCH["evidence_metadata"](args, report)
    report["context"]["scenario_order"] = ["baseline", "switch", "restore", "large_first", "large_repeat"]
    with (args.output / (args.shell + ".json")).open("x") as output:
        try:
            for _ in range(args.samples):
                row = trial(exe, args.shell, args.entries)
                report["trials"].append(row)
                print(args.shell, row, flush=True)
            ok = all(item["first_ms"] is not None and item["stale_ms"] is None
                     for row in report["trials"] for item in row.values())
            report["status"] = "passed" if ok else "failed"
        finally:
            json.dump(report, output, allow_nan=False, indent=2)
            output.write("\n")
    return ok


if __name__ == "__main__":
    raise SystemExit(main())
