"""Run all eight Linux editor modes on one verified, uninstalled GNU package."""
import argparse
import json
from pathlib import Path
import re
import runpy
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
VERIFIER = runpy.run_path(str(HERE / "verify-unix-benchmarks.py"))
MODES = ("fish-auto", "fish", "bash-auto", "zle", "bash", "zsh", "pwsh-auto", "pwsh")


def collect(bundle, sha256, commit, rig, output):
    if not re.fullmatch("[a-zA-Z0-9_-]{1,48}", rig):
        raise ValueError("Use a short, anonymized rig label")
    # Bind the executable to the producer's digest, not to a second local build.
    payload = VERIFIER["checked_payload"](bundle, sha256, commit)
    output.mkdir(parents=True, exist_ok=False)
    paths = []
    record = dict(package=sha256, commit=commit, rig=rig, exits={}, complete=False)
    with tempfile.TemporaryDirectory(prefix="blueberry-measure-") as root:
        exe = Path(root) / "blueberry"
        exe.write_bytes(payload)
        exe.chmod(0o700)
        for mode in MODES:
            report = output / (mode + ".json")
            paths.append(report)
            print("Measuring", mode, flush=True)
            # Retain the raw samples and continue with the other editors after
            # a missed threshold. The verifier refuses an interrupted mode.
            with (output / (mode + ".log")).open("xb") as log:
                trial = subprocess.run(
                    [sys.executable, "-B", str(HERE / "benchmark-unix.py"), str(exe), mode, str(report),
                     "--bundle", str(bundle), "--rig", rig],
                    stdout=log, stderr=subprocess.STDOUT, check=False,
                )
            record["exits"][mode] = trial.returncode
            (output / "collection.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
            if trial.returncode:
                print(f"{mode} exited {trial.returncode}, see {mode}.log", file=sys.stderr)
    summary = VERIFIER["evaluate"](bundle, paths, sha256, commit)
    record.update(complete=True, results=summary)
    (output / "collection.json").write_text(json.dumps(record, indent=2, allow_nan=False) + "\n", encoding="utf-8")
    for mode in MODES:
        print(mode, "pass" if summary[mode]["passed"] and not record["exits"][mode] else "FAIL")
    return not any(record["exits"].values()) and all(v["passed"] for v in summary.values())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--rig", required=True)
    args = parser.parse_args()
    if not collect(args.bundle.resolve(strict=True), args.sha256.lower(), args.commit, args.rig, args.output):
        sys.exit("A Linux measurement failed or missed a threshold")
