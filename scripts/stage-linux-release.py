"""Validate the GNU payload and both PTY matrices before staging any Linux assets."""
import argparse
import json
from pathlib import Path
import runpy

HERE = Path(__file__).resolve().parent
DESKTOP = runpy.run_path(str(HERE / "desktop-acceptance.py"))
GATES = DESKTOP["GATES"]
UNIX = runpy.run_path(str(HERE / "verify-unix-benchmarks.py"))
MODES = UNIX["AUTO"].keys() | UNIX["MANUAL"].keys()
require = GATES["require"]
read = GATES["read_json"]


def assets(source, commit, version, expected):
    """Never execute an artifact's own installer. Use the checked-out reader."""
    manager = runpy.run_path(str(HERE / "manage-linux.py"))
    stem = f"blueberry-v{version}-{commit[:8]}-linux-x86_64"
    bundle = source / (stem + ".tar.gz")
    installer = source / "manage-linux.py"
    manifest = source / (stem + ".json")
    sums = source / "SHA256SUMS"
    paths = [bundle, installer, manifest, sums]
    require(set(source.iterdir()) == set(paths) and all(p.is_file() and not p.is_symlink() for p in paths),
            "Missing or unexpected GNU package files")
    files, info = manager["unpack"](bundle, expected)
    require(info["version"] == version and info["build"]["commit"] == commit, "Wrong GNU release")
    require(installer.read_bytes() == files["manage-linux.py"] == (HERE / "manage-linux.py").read_bytes(),
            "GNU installer differs from source or archive")
    require(manifest.read_bytes() == files["manifest.json"] and read(manifest) == info, "Wrong GNU manifest")
    require(sums.read_bytes() == "".join(
        f"{GATES['sha256_file'](p).lower()}  {p.name}\n" for p in paths[:-1]).encode(), "Wrong GNU checksums")
    return paths


def check_measurements(bundle, native, evidence_root, linux, commit, run_id):
    digest = linux["package_sha256"].lower()
    receipt = read(native / "collection.json")
    require(receipt["complete"] is True and receipt["package"] == digest and receipt["commit"] == commit,
            "Wrong or incomplete GNU measurement receipt")
    require(receipt["rig"].startswith(f"ubuntu24-{run_id}-"), "Wrong native CI run")
    exits = receipt["exits"]
    require(exits.keys() == MODES and all(type(v) is int and v == 0 for v in exits.values()),
            "Unsuccessful Linux measurement process")
    require(linux["wsl_reports"].keys() == MODES, "Missing WSL measurements")
    for is_wsl in (False, True):
        reports = []
        for mode in sorted(MODES):
            if is_wsl:
                item = linux["wsl_reports"][mode]
                path = GATES["report_path"](evidence_root, item["report"])
                require(GATES["sha256_file"](path) == item["sha256"].upper(), "WSL raw report changed")
            else:
                path = native / (mode + ".json")
            raw = read(path)
            require(raw["shell"] == mode, "Wrong editor mode")
            require(("microsoft" in raw["machine"].lower()) == is_wsl, "Linux and WSL results interchanged")
            if not is_wsl:
                require(raw["context"]["rig"] == receipt["rig"], "Different Linux rig")
            reports.append(path)
        summary = UNIX["evaluate"](bundle, reports, digest, commit)
        require(all(r["passed"] for r in summary.values()), "An editor missed a performance target")
        if not is_wsl:
            require(summary == receipt["results"], "Linux summary differs from raw samples")


def stage(evidence_path, windows, source, native, output, commit, run_id):
    data = read(evidence_path)
    require(data["source_commit"] == commit and data["version"] == GATES["VERSION"]
            and str(data["ci"]["run_id"]) == run_id, "Wrong source, version or CI run")
    linux = data["linux"]
    paths = assets(source, commit, data["version"], linux["package_sha256"])
    identity = DESKTOP["artifacts"](windows, paths[0], commit)
    record = linux["desktop"]
    require(record["manual_acceptance"] == data["manual_acceptance"], "Conflicting desktop results")
    DESKTOP["check"](record, identity)
    check_measurements(paths[0], native, evidence_path.resolve().parent, linux, commit, run_id)
    require(not any((output / p.name).exists() for p in paths), "Refusing to overwrite an asset")
    for source_path in paths:
        with (output / source_path.name).open("xb") as target:
            target.write(source_path.read_bytes())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("evidence", "windows", "source", "native", "output"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--ci-run-id", required=True)
    args = parser.parse_args()
    stage(args.evidence, args.windows, args.source, args.native, args.output, args.commit, args.ci_run_id)
