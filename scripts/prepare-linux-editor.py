"""Prepare the session-private pwsh editor for Linux. Never run in the interactive shell."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import subprocess

HERE = Path(__file__).resolve().parent
base = runpy.run_path(str(HERE / "prepare-editor.py"))
ROOT, VENDOR, OUTPUT = (base[key] for key in ("ROOT", "VENDOR", "OUTPUT"))
VERSION = "2.4.5"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dotnet", default="dotnet")
    parser.add_argument("--reuse-windows-editor", action="store_true",
                        help="Reuse the verified netstandard module in the Windows build tree")
    args = parser.parse_args()
    lock = json.loads((VENDOR / "upstream.json").read_text())
    source = base["source_digest"]()
    if args.reuse_windows_editor:
        windows = json.loads((OUTPUT / "manifest.json").read_text())
        if windows["source_sha256"] != source or windows["patch"] != lock["patch"]:
            raise ValueError("Rebuild the Windows private editor first")
        module = next(m for m in windows["modules"] if m["version"] == VERSION)
        directory = OUTPUT / "modules" / VERSION / "PSReadLine" / VERSION
        for item in module["files"]:
            if digest(directory / item["path"]) != item["sha256"]:
                raise ValueError("Private editor asset changed")
    else:
        module = base["prepare"](VERSION, lock["versions"][VERSION], args.dotnet, lock["patch"])

    project = ROOT / "shell/adapters/UnixBridge.csproj"
    env = dict(os.environ, DOTNET_CLI_TELEMETRY_OPTOUT="1", DOTNET_NOLOGO="1",
               DOTNET_CLI_HOME=str(OUTPUT / "dotnet-home"), NUGET_PACKAGES=str(OUTPUT / "nuget"))
    subprocess.run([args.dotnet, "build", str(project), "-c", "Release", "--artifacts-path",
                    str(OUTPUT / "linux"), *base["RELEASE_FLAGS"], "-p:NuGetAudit=false"], cwd=ROOT, env=env, check=True)
    dll = OUTPUT / "linux/bin/UnixBridge/release/UnixBridge.dll"
    module.pop("root", None)
    data = {"source_sha256": source, "modules": [module], "bridge": digest(dll),
            "inputs": {path.relative_to(ROOT).as_posix(): digest(path)
                       for path in [project, project.with_suffix(".cs"), project.with_name("StartupHook.cs"),
                                    Path(__file__).resolve()]}}
    (OUTPUT / "linux.json").write_text(json.dumps(data, indent=2), encoding="utf-8")
    print("Linux pwsh editor ready. Build with BLUEBERRY_LINUX_EDITOR=1.")


if __name__ == "__main__":
    main()
