"""Prepare a blank, local desktop acceptance worksheet bound to both original packages."""
import argparse
import hashlib
import json
from pathlib import Path
import runpy
import tarfile
import zipfile

GATES = runpy.run_path(str(Path(__file__).with_name("verify-release-evidence.py")))
require = GATES["require"]
HOSTS = ("windows-terminal", "vscode", "remote-wsl", "gnome", "konsole", "kitty")
CONFIGS = ("clean", "daily")
TASKS = ("ime", "cursor", "selection", "paste", "focus", "font_zoom", "small_window",
         "shortcuts", "nested_program")
DETAILS = ("terminal_version", "shell", "shell_version", "language", "ime_name", "display_scale")


def unique(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), "Duplicate manifest field")
    return result


def artifacts(windows, linux, commit):
    """Read manifests and hash the exact executable members. Never run or unpack them."""
    require(GATES["HEX40"].fullmatch(commit), "Expected full source commit")
    with zipfile.ZipFile(windows) as archive:
        names = archive.namelist()
        require(names.count("blueberry.exe") == names.count("release.json") == 1,
                "Missing or ambiguous Windows release")
        win = json.loads(archive.read("release.json"), object_pairs_hook=unique)
        exe = GATES["sha256_zip_member"](archive, "blueberry.exe")
        rows = [row for row in win["files"] if row["path"] == "blueberry.exe"]
        require(win["platform"] == "windows-x64" and len(rows) == 1 and rows[0]["sha256"].upper() == exe,
                "Wrong Windows EXE or platform")
    with tarfile.open(linux, "r:gz") as archive:
        paths = ("blueberry/manifest.json", "blueberry/blueberry")
        for path in paths:
            matches = [item for item in archive.getmembers() if item.name == path]
            require(len(matches) == 1 and matches[0].isfile(), "Missing or ambiguous GNU release")
        gnu = json.load(archive.extractfile(paths[0]), object_pairs_hook=unique)
        with archive.extractfile(paths[1]) as stream:
            binary = hashlib.file_digest(stream, "sha256").hexdigest()
        require(gnu["target"] == "x86_64-unknown-linux-gnu" and gnu["files"]["blueberry"] == binary,
                "Wrong GNU executable or target")
    for manifest in (win, gnu):
        build = manifest["build"]
        require(manifest["version"] == GATES["VERSION"] and build["commit"] == commit
                and build["dirty"] is False and build["profile"] == "release"
                and build["allocation_diagnostics"] is False, "Package build identity mismatch")
    return {"version": GATES["VERSION"], "source_commit": commit,
            "windows": {"package_sha256": GATES["sha256_file"](windows), "executable_sha256": exe},
            "linux": {"package_sha256": GATES["sha256_file"](linux), "executable_sha256": binary.upper()}}


def pending(keys):
    return dict.fromkeys(sorted(keys))


def worksheet(identity):
    exe = identity["windows"]["executable_sha256"]
    require(identity["version"] in GATES["USER_TRIAL_WAIVERS"] and identity["version"].startswith("1.0.0"),
            "This worksheet targets the 1.0.0 release only")
    profiles = {}
    for key, (_, _, version) in GATES["PROFILES"].items():
        profiles[key] = dict(executable_sha256=exe, terminal_version="", shell_version="",
                             psreadline_version=version, terminal_package_sha256="",
                             terminal_executable_sha256="", direct=pending(GATES["CURRENT_TERMINAL_TASKS"]),
                             nested=pending(GATES["CURRENT_TERMINAL_TASKS"]))
    manual = dict(**identity["windows"], source_commit=identity["source_commit"],
                  public_beta6_sha256="", inshellisense_sha256="",
                  installation=pending(GATES["INSTALL_TASKS"]), windows_terminal=pending(GATES["TERMINAL_TASKS"]),
                  windows_terminal_matrix=profiles,
                  vscode_ps7_direct=dict(terminal_version="", shell_version="", psreadline_version="2.4.5",
                                         executable_sha256=exe, tasks=pending(GATES["VSCODE_TASKS"])),
                  owner_acceptance=dict(executable_sha256=exe, tasks=pending(GATES["USER_TASKS"])),
                  user_trials=[], user_trial_waiver=dict(status="waived_by_user", version=identity["version"],
                                                        executed=False, passed=False,
                                                        reason="Author waived external trials for 1.0 only."))
    rows = []
    for host in HOSTS:
        platform = "windows" if host in ("windows-terminal", "vscode") else "linux"
        for config in CONFIGS:
            rows.append(dict(host=host, config=config, executable_sha256=identity[platform]["executable_sha256"],
                             **dict.fromkeys(DETAILS, ""), tasks=pending(TASKS), notes=""))
    return dict(schema=1, artifacts=identity, manual_acceptance=manual, desktop=rows)


def check(record, identity):
    require(record["schema"] == 1 and record["artifacts"] == identity, "Artifact identity changed")
    required = {(host, config) for host in HOSTS for config in CONFIGS}
    for row in record["desktop"]:
        key = row["host"], row["config"]
        require(key[0] in HOSTS and key[1] in CONFIGS, "Unknown terminal or configuration")
        platform = "windows" if key[0] in ("windows-terminal", "vscode") else "linux"
        require(row["executable_sha256"] == identity[platform]["executable_sha256"], f"{key} wrong binary")
        require(all(isinstance(row[name], str) and row[name].strip() for name in DETAILS),
                f"{key} missing desktop details")
        require(set(row["tasks"]) == set(TASKS) and all(v is True for v in row["tasks"].values()),
                f"{key} has pending or failed checks")
        required.discard(key)
    require(not required, f"Missing desktop checks: {sorted(required)}")
    win = identity["windows"]
    evidence = dict(package_sha256=win["package_sha256"], manual_acceptance=record["manual_acceptance"])
    GATES["check_manual_acceptance"](evidence, win["executable_sha256"], identity["source_commit"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("prepare", "check"))
    parser.add_argument("windows", type=Path)
    parser.add_argument("linux", type=Path)
    parser.add_argument("commit")
    parser.add_argument("record", type=Path)
    args = parser.parse_args()
    try:
        identity = artifacts(args.windows, args.linux, args.commit)
        if args.action == "prepare":
            with args.record.open("x", encoding="utf-8") as stream:
                json.dump(worksheet(identity), stream, ensure_ascii=False, indent=2)
                stream.write("\n")
            print("Blank worksheet created. No desktop result recorded.")
        else:
            check(GATES["read_json"](args.record), identity)
            print("Manual worksheet complete. Run the full release checks separately.")
    except (ValueError, OSError, KeyError, TypeError, AttributeError, zipfile.BadZipFile, tarfile.TarError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
