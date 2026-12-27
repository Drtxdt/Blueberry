"""Run direct and automatic PowerShell startup on a disposable Windows profile."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import statistics
import subprocess


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest().upper()


def checked_profile(user, raw):
    path = Path(raw.strip())
    if (not path.is_absolute() or not path.resolve().is_relative_to(user.resolve())
            or path.name.lower() != "microsoft.powershell_profile.ps1" or path.exists() or path.is_symlink()):
        raise RuntimeError("Expected an unused profile inside the temporary user directory")
    return path


def prepare(base, shell, exe, original):
    base.mkdir()
    user = base / "user"
    # Desktop CLR also resolves known folders under USERPROFILE. A missing
    # directory can yield an empty path, sending ModuleAnalysisCache into
    # the working directory. Keep these apart from the per-pair app cache.
    for folder in (user / "Documents", user / "AppData" / "Local", user / "AppData" / "Roaming",
                   base / "app", base / "local", base / "temp"):
        folder.mkdir(parents=True)
    env = dict(os.environ, HOME=str(user), USERPROFILE=str(user), APPDATA=str(base / "app"),
               LOCALAPPDATA=str(base / "local"), TEMP=str(base / "temp"), TMP=str(base / "temp"),
               BLUEBERRY_TEST_PSREADLINE_MODULE=str(original), BLUEBERRY_NO_HISTORY="1",
               POWERSHELL_UPDATECHECK="Off")
    env["PSModulePath"] = os.pathsep.join(filter(None, (str(original.parents[2]), env.get("PSModulePath"))))
    query = [shell, "-NoProfile", "-NonInteractive", "-Command",
             "[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);[Console]::WriteLine($PROFILE.CurrentUserCurrentHost)"]
    path = checked_profile(user, subprocess.check_output(query, env=env).decode("utf-8"))
    path.parent.mkdir(parents=True, exist_ok=True)
    # PS7 searches Documents/PowerShell/Modules before the stock module
    # path. Install the private module outside that tree. Only the automatic
    # candidate gets the managed editor directory through the probe.
    prepared = base / "managed-profile.ps1"
    subprocess.run([exe, "startup", "enable", "--profile", prepared], env=env, check=True)
    with path.open("xb") as file:
        file.write(prepared.read_bytes())
    text = path.read_text(encoding="utf-8-sig")
    if not any(s in text for s in ("::StartProfile(", "blueberry-profile-bridge.dll", "::AttachProfile(", "profile-service ")):
        raise RuntimeError("Not a same-shell managed profile")
    fixture = base / "fixture.json"
    record = dict(schema=1, shell=str(shell), shell_sha256=sha(shell), executable=str(exe),
                  executable_sha256=sha(exe), profile=str(path), profile_sha256=sha(path),
                  managed_editor_root=str(base/"Modules"),
                  managed_block="generated same-shell Profile and installed user module",
                  observed_entry="PowerShell automatic CurrentUserCurrentHost profile inside a temporary user directory")
    fixture.write_text(json.dumps(record), encoding="utf-8")
    return env, fixture, record


def write(path, report):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(report, ensure_ascii=False, indent=2)+"\n", encoding="utf-8")
    os.replace(tmp, path)


def run(args):
    if os.name != "nt":
        raise RuntimeError("Windows x64 only")
    checks = runpy.run_path(str(Path(__file__).with_name("verify-release-evidence.py")))
    exe = args.exe.resolve(strict=True)
    digest = args.sha256.upper()
    if sha(exe) != digest:
        raise RuntimeError("Unexpected binary")
    build = json.loads(subprocess.check_output([exe, "doctor", "--json"]))["build"]
    if build.get("dirty") is not False or build.get("profile") != "release" or build.get("commit") != args.commit:
        raise RuntimeError("Build is not the requested clean commit")
    base = args.output.resolve()
    base.mkdir()
    receipt = base/"entries.json"
    cells = {}
    summary = dict(executable_sha256=digest, source_commit=args.commit, measurement_complete=False,
                   startup_entry_reports=cells, failures=[], batches=[])
    write(receipt, summary)
    for profile, name, original in (("ps51-2.0.0", args.ps51, args.original200),
                                    ("ps51-2.4.5", args.ps51, args.original245),
                                    ("ps7-2.4.5", args.ps7, args.original245)):
        folder = base/profile
        shell = name.resolve(strict=True)
        original = original.resolve(strict=True)
        editor = original.with_name("Microsoft.PowerShell.PSReadLine2.dll" if profile == "ps51-2.0.0"
                                    else "Microsoft.PowerShell.PSReadLine.dll")
        frozen = {f: sha(f) for f in (original, editor, shell, exe)}
        private = [item["sha256"].upper() for item in build["private_editors"]["files"]
                   if item["version"] == profile.split("-")[1] and item["path"] == editor.name]
        if len(private) != 1 or private[0] == frozen[editor]:
            raise RuntimeError("Expected distinct private and original editor binaries")
        env, fixture, info = prepare(folder, shell, exe, original)
        frozen.update({fixture: sha(fixture), Path(info["profile"]): info["profile_sha256"]})
        cells[profile] = {}
        for batch in (1, 2):
            for cache in ("cold", "warm"):
                order = ("direct", "profile") if batch == 1 else ("profile", "direct")
                for entry in order:
                    stem = f"{batch}-{cache}-{entry}"
                    dest = folder/(stem+".json")
                    cmd = [exe, "product-probe", "--host-executable", exe, "--shell", shell,
                           "--host-mode", "direct", "--iterations", "30", "--cache-state", cache, "--output", dest]
                    if entry == "profile":
                        cmd += ["--profile-entry", "--profile-fixture", fixture]
                    with (folder/(stem+".log")).open("xb") as log:
                        subprocess.run(cmd, env=env, stdout=log, stderr=log, check=True)
                    r = json.loads(dest.read_bytes())
                    expected = {"profile": "isolated_automatic_profile", "direct": "direct_executable"}[entry]
                    # Separate structural validity from timing so a slow group is
                    # retained and cannot prevent sampling the remaining groups.
                    checks["check_startup"](dest, digest, profile, enforce_gate=False, entry=expected)
                    if (r["local_cache_state"] != cache or r["iterations"] != 30
                            or not r["editor_eligible"] or not r["local_appdata_isolated"]
                            or len(r["plain_editors"]) != 30 or len(r["editors"]) != 30
                            or any(e["dll_sha256"].upper() != private[0] for e in r["editors"])
                            or any(e["dll_sha256"].upper() != frozen[editor] for e in r["plain_editors"])
                            or any(sha(f) != value for f, value in frozen.items())):
                        raise RuntimeError(f"{profile}/{stem}: dependency, editor or cache mismatch")
                    median = statistics.median(r["paired_first_input_delta"]["samples"])
                    key = expected+"/"+cache
                    cells[profile].setdefault(key, []).append(dest.relative_to(base).as_posix())
                    summary["batches"].append(dict(profile=profile, batch=batch, group=key,
                                                   report_sha256=sha(dest), delta_p50_ms=median))
                    print(profile, stem, round(median, 3), flush=True)
                    write(receipt, summary)
        try:
            checks["check_entry_batches"](summary, base, profile, args.commit, digest, build["conpty"])
        except ValueError as exc:
            summary["failures"].append(str(exc))
    summary["measurement_complete"] = True
    summary["passed"] = not summary["failures"]
    write(receipt, summary)
    if not summary["passed"]:
        raise SystemExit("Startup verification failed. See entries.json")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("exe", "output", "ps51", "ps7", "original200", "original245"):
        parser.add_argument("--"+option, type=Path, required=True)
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--commit", required=True)
    run(parser.parse_args())
