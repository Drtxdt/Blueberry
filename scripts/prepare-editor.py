"""Build the two pinned, session-private PSReadLine modules (never at product startup)."""
import argparse
import hashlib
import io
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parent.parent
VENDOR = ROOT / "vendor" / "psreadline"
OUTPUT = ROOT / "target" / "private-editor"
# The released modules ship without PDBs. Avoid embedding an absolute
# CodeView path that discloses the build directory and changes the DLL.
# The cache is keyed by editor sources, not by the enclosing checkout.
# .NET 8 otherwise appends that checkout's HEAD to InformationalVersion.
RELEASE_FLAGS = ("-p:DebugType=none", "-p:DebugSymbols=false", "-p:Deterministic=true",
                 "-p:IncludeSourceRevisionInInformationalVersion=false")


def source_digest():
    digest = hashlib.sha256()
    inputs = [ROOT / "global.json", VENDOR / "upstream.json", VENDOR / "EditorIntegration.cs",
              VENDOR / "patches/2.0.0.patch", VENDOR / "patches/2.4.5.patch", Path(__file__).resolve()]
    for path in sorted(inputs):
        digest.update((path.relative_to(ROOT).as_posix() + "\0").encode())
        digest.update(path.read_bytes())
    return digest.hexdigest()


def render_integration(template, patch_tag):
    # Share the version in upstream.json with the shell adapter. A compiled
    # editor with an older literal would be rejected at the first prompt.
    marker = b'"@EDITOR_PATCH@"'
    if not re.fullmatch(r"blueberry-editor-v[0-9]+\.[0-9]+", patch_tag):
        raise ValueError("Invalid private editor patch version")
    if template.count(marker) != 1:
        raise ValueError("Expected exactly one editor patch placeholder")
    return template.replace(marker, b'"' + patch_tag.encode("ascii") + b'"')


def prepare(version, spec, dotnet, patch_tag):
    integration = render_integration((VENDOR / "EditorIntegration.cs").read_bytes(), patch_tag)
    source = OUTPUT / "src" / version
    archive = ROOT / "target" / "psreadline-upstream" / (version + ".zip")
    archive.parent.mkdir(parents=True, exist_ok=True)
    if not archive.exists():
        with urllib.request.urlopen(
            "https://codeload.github.com/PowerShell/PSReadLine/zip/" + spec["commit"], timeout=120
        ) as response:
            archive.write_bytes(response.read())
    data = archive.read_bytes()
    if hashlib.sha256(data).hexdigest() != spec["archive_sha256"]:
        raise ValueError("Upstream archive digest mismatch: " + version)
    # Re-extract only known archive members; never reuse a previously patched tree.
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        # The two pinned releases use different casing. Read the root notice
        # from the authenticated archive, never a leftover in the build tree.
        notice = {"2.0.0": "LICENSE", "2.4.5": "License.txt"}[version]
        license_bytes = z.read("PSReadLine-" + spec["commit"] + "/" + notice)
        if not license_bytes.strip():
            raise ValueError("Upstream license missing: " + version)
        for entry in z.infolist():
            relative = Path(entry.filename).relative_to("PSReadLine-" + spec["commit"])
            if not relative.parts or entry.is_dir():
                continue
            if ".." in relative.parts or relative.is_absolute():
                raise ValueError("Unsafe archive path")
            path = source / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(z.read(entry))
    patch = VENDOR / "patches" / (version + ".patch")
    subprocess.run(["git", "apply", "--ignore-space-change", str(patch)], cwd=source, check=True)
    (source / "PSReadLine" / "EditorIntegration.cs").write_bytes(integration)
    project = source / "PSReadLine" / "PSReadLine.csproj"
    if version == "2.0.0":
        text = project.read_text(encoding="utf-8-sig")
        text = text.replace('version="5.1.0-*"', 'version="5.1.0"')
        text = text.replace('version="4.5.0-*"', 'version="4.5.0"')
        project.write_text(text, encoding="utf-8")
    env = os.environ.copy()
    env.update(DOTNET_CLI_TELEMETRY_OPTOUT="1", DOTNET_NOLOGO="1",
               DOTNET_CLI_HOME=str(OUTPUT / "dotnet-home"), NUGET_PACKAGES=str(OUTPUT / "nuget"),
               NUGET_HTTP_CACHE_PATH=str(OUTPUT / "nuget-http"))
    framework = "net461" if version == "2.0.0" else "netstandard2.0"
    subprocess.run([dotnet, "build", str(project), "-c", "Release", "-f", framework, *RELEASE_FLAGS,
                    "--source", "https://api.nuget.org/v3/index.json",
                    "-p:TargetFrameworks=" + framework, "-p:RestoreIgnoreFailedSources=false",
                    "-p:InformationalVersion=" + version + "+" + patch_tag.replace("-", ".")],
                   cwd=ROOT, env=env, check=True)
    built = source / "PSReadLine" / "bin" / "Release" / framework
    module = OUTPUT / "modules" / version / "PSReadLine" / version
    module.mkdir(parents=True, exist_ok=True)
    # Match upstream's module layout, not its SDK build output directory.
    # .NET Framework builds also emit dozens of reference facades which are
    # not runtime assets and must not become session startup work.
    allowed = {"Microsoft.PowerShell.PSReadLine2.dll", "System.Runtime.InteropServices.RuntimeInformation.dll"} if version == "2.0.0" else {"Microsoft.PowerShell.PSReadLine.dll", "Microsoft.PowerShell.Pager.dll"}
    for file in module.glob("*.dll"):
        if file.name not in allowed:
            file.unlink()
    for file in built.iterdir():
        if file.name in allowed or file.suffix in (".psd1", ".psm1", ".ps1xml"):
            shutil.copyfile(file, module / file.name)
    stale_polyfill = module / "Microsoft.PowerShell.PSReadLine.Polyfiller.dll"
    if stale_polyfill.is_file():
        stale_polyfill.unlink()
    manifest = module / "PSReadLine.psd1"
    text = manifest.read_text(encoding="utf-8-sig").replace("ModuleVersion = '2.0'", "ModuleVersion = '2.0.0'")
    manifest.write_text(text, encoding="utf-8-sig")
    if version == "2.4.5":
        for framework, dest in [("netstandard2.0", "netstd"), ("net6.0", "net6plus")]:
            subprocess.run([dotnet, "build", str(source / "Polyfill" / "Polyfill.csproj"),
                            "-c", "Release", "-f", framework, *RELEASE_FLAGS,
                            "--source", "https://api.nuget.org/v3/index.json"], cwd=ROOT, env=env, check=True)
            target = module / dest
            target.mkdir(exist_ok=True)
            shutil.copyfile(source / "Polyfill" / "bin" / "Release" / framework /
                            "Microsoft.PowerShell.PSReadLine.Polyfiller.dll",
                            target / "Microsoft.PowerShell.PSReadLine.Polyfiller.dll")
        pager = OUTPUT / "nuget" / "microsoft.powershell.pager" / "1.0.0" / "lib" / "netstandard2.0" / "Microsoft.PowerShell.Pager.dll"
        shutil.copyfile(pager, module / pager.name)
    (module / "License.txt").write_bytes(license_bytes)
    if version == "2.4.5":
        shutil.copyfile(VENDOR / "PAGER-LICENSE.txt", module / "Pager-LICENSE.txt")
    else:
        for name in ("RUNTIME-LICENSE.txt", "RUNTIME-NOTICES.txt"):
            shutil.copyfile(VENDOR / name, module / name)
    return {"version": version, "commit": spec["commit"], "root": str(module),
            "files": [{"path": str(p.relative_to(module)).replace("\\", "/"),
                       "sha256": hashlib.sha256(p.read_bytes()).hexdigest()}
                      for p in sorted(module.rglob("*")) if p.is_file()]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dotnet", default="dotnet")
    args = parser.parse_args()
    lock = json.loads((VENDOR / "upstream.json").read_text())
    modules = [prepare(version, spec, args.dotnet, lock["patch"]) for version, spec in lock["versions"].items()]
    (OUTPUT / "manifest.json").write_text(json.dumps({"patch": lock["patch"], "source_sha256": source_digest(), "modules": modules}, indent=2), encoding="utf-8")
    print("Private editor modules ready: " + str(OUTPUT / "manifest.json"))


if __name__ == "__main__":
    main()
