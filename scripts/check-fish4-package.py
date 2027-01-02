"""Exercise the Fish 4 binding separately from Ubuntu's default Fish 3.

Use the same GNU package as the eight-mode job. Both Fish modes retain the
full benchmark defaults. The echo and F6 probes never contribute to a gate.
"""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
VERIFY = runpy.run_path(str(HERE / "verify-unix-benchmarks.py"))
ARCHIVE = "8f643d10ad1abb0ef7072764c01ceb5cf61b2d373fda400cf60f0bad69b7e095"
FISH = "95f99899a210debeb483a6d63cc4d713b394037581833ec19c32f3cfd07f78ee"


def fish_payload(archive):
    raw = archive.read_bytes()
    if hashlib.sha256(raw).hexdigest() != ARCHIVE:
        raise ValueError("Unexpected Fish 4.9.3 archive")
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:xz") as package:
        entry, = package.getmembers()
        if entry.name != "fish" or not entry.isfile():
            raise ValueError("Expected one regular Fish executable")
        payload = package.extractfile(entry).read()
    if hashlib.sha256(payload).hexdigest() != FISH:
        raise ValueError("Unexpected Fish executable")
    return payload


def run(args):
    payload = VERIFY["checked_payload"](args.bundle, args.sha256, args.commit)
    binary = hashlib.sha256(payload).hexdigest()
    fish = fish_payload(args.archive)
    out = args.output
    out.mkdir(parents=True, exist_ok=False)
    record = dict(commit=args.commit, package=args.sha256, executable=binary, fish=FISH,
                  archive=ARCHIVE, rig=args.rig, complete=False, exits={}, results={})
    with tempfile.TemporaryDirectory(prefix="bb-fish4-") as tmp:
        directory = Path(tmp) / "bin"
        directory.mkdir()
        exe = Path(tmp) / "blueberry"
        for path, data in ((directory / "fish", fish), (exe, payload)):
            path.write_bytes(data)
            path.chmod(0o700)
        env = dict(os.environ, PATH=str(directory) + os.pathsep + os.environ["PATH"])

        def trial(script, *options, check=True, native=False):
            entry = "--native" if native else exe
            return subprocess.run([sys.executable, "-B", HERE / script, entry, *options],
                                  env=env, check=check).returncode

        try:
            trial("test-overlay-ide.py", "fish")
            for script in ("test-unix-sessions.py", "test-unix-tmux.py"):
                trial(script, "fish", "--repeat", "60")
            for mode in ("fish-auto", "fish"):
                path = out / (mode + ".json")
                record["exits"][mode] = trial("benchmark-unix.py", mode, path,
                                               "--bundle", args.bundle, "--rig", args.rig, check=False)
            for mode, code in record["exits"].items():
                raw = json.loads((out / (mode + ".json")).read_bytes(), object_pairs_hook=VERIFY["unique"])
                result = VERIFY["verify"](raw, args.sha256, binary, args.commit)
                if (raw["shell"] != mode or raw["context"]["rig"] != args.rig
                        or raw["context"]["version"] != "fish, version 4.9.3"
                        or code != int(not result["passed"])):
                    raise ValueError("Wrong editor, trial or benchmark exit status")
                record["results"][mode] = result
            record["complete"] = True
        finally:
            with (out / "collection.json").open("x", encoding="utf-8") as f:
                json.dump(record, f, indent=2, allow_nan=False)
                f.write("\n")
        trial("diagnose-fish-input.py", out / "echo.json")
        trial("diagnose-fish-f6.py", out / "f6.json")
        # Fish profiling is deliberately separate from both the matrix and
        # the original dispatch probe. Only counts leave its temporary HOME.
        trial("diagnose-fish-f6.py", out / "profile-counts.json", "--profile", "--sessions", "12")
        # The native control starts Fish with just a marker binding. There is
        # no menu to time and no subtraction from either qualification run.
        trial("diagnose-fish-f6.py", out / "native-f6.json", native=True)
        trial("diagnose-fish-f6.py", out / "native-counts.json", "--profile", "--sessions", "12",
              native=True)
        # Do not permute any input or add counters in the qualification runs.
        trial("diagnose-fish-order.py", out / "edit-order.json")
    return int(any(record["exits"].values()))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--rig", required=True)
    raise SystemExit(run(parser.parse_args()))
