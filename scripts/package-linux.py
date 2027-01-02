"""Build a Linux x86_64 GNU bundle from a clean, editor-enabled release build."""
import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TRIPLE = "x86_64-unknown-linux-gnu"


def sha(data):
    return hashlib.sha256(data).hexdigest()


def run(*args, **opts):
    return subprocess.check_output(args, cwd=ROOT, text=True, **opts).strip()


def package(binary, notices, output):
    commit = run("git", "rev-parse", "HEAD")
    if run("git", "status", "--porcelain", "--untracked-files=normal"):
        raise ValueError("Build the package from a clean checkout")
    with tempfile.TemporaryDirectory() as home:
        env = dict(os.environ, HOME=home, XDG_CONFIG_HOME=home, XDG_CACHE_HOME=home)
        for shell in ("bash", "zsh", "fish", "pwsh"):
            info = json.loads(run(binary, "doctor", "--shell", shell, "--json", env=env))
            build = info["build"]
            if (build["commit"] != commit or build["dirty"] or build["profile"] != "release"
                    or build["allocation_diagnostics"] or info["platform"] != "linux"
                    or info["arch"] != "x86_64" or not info["shell_capabilities"]["automatic_supported"]):
                raise ValueError(f"Wrong build or incomplete editor for {shell}")
    elf = run("readelf", "-dW", binary, env=dict(os.environ, LC_ALL="C"))
    libs = sorted(re.findall(r"\(NEEDED\).*?\[(.*?)\]", elf))
    if not libs or set(libs) - {"libc.so.6", "libm.so.6", "libgcc_s.so.1", "ld-linux-x86-64.so.2"}:
        raise ValueError(f"Unexpected dependencies {libs}")
    versions = re.findall(r"GLIBC_(\d+)\.(\d+)", run("readelf", "-VW", binary))
    glibc = max((int(a), int(b)) for a, b in versions)
    if glibc > (2, 35):
        raise ValueError("Build on Ubuntu 22.04 with glibc 2.35 or older")
    text = notices.read_text(encoding="utf-8")
    for marker in [f"--filter-platform {TRIPLE}", "Include dev dependencies: False",
                   "[PSReadLine 2.4.5 ", "[Microsoft.PowerShell.Pager ", "@withfig/autocomplete"]:
        if marker not in text:
            raise ValueError(f"Missing notice for {marker}")
    if "LICENSE TEXT MISSING" in text or "Microsoft.Windows.Console.ConPTY" in text:
        raise ValueError("Notices are incomplete or for another target")
    files = {"blueberry": binary.read_bytes(), "THIRD-PARTY-NOTICES.txt": notices.read_bytes(),
             "LICENSE": (ROOT / "LICENSE").read_bytes(),
             "README.md": (ROOT / "docs/linux-package.md").read_bytes(),
             "psreadline.json": (ROOT / "vendor/psreadline/upstream.json").read_bytes(),
             "editor.json": (ROOT / "target/private-editor/linux.json").read_bytes(),
             "manage-linux.py": (ROOT / "scripts/manage-linux.py").read_bytes()}
    meta = dict(format=1, version=info["version"], target=TRIPLE, build=build,
                source=f"https://github.com/Drtxdt/Blueberry/tree/{commit}",
                libraries=libs, glibc_symbols=".".join(map(str, glibc)),
                files={name: sha(data) for name, data in files.items()})
    files["manifest.json"] = (json.dumps(meta, sort_keys=True, indent=2) + "\n").encode()
    stamp = int(run("git", "show", "-s", "--format=%ct", "HEAD"))
    output.mkdir(parents=True, exist_ok=True)
    stem = f"blueberry-v{info['version']}-{commit[:8]}-linux-x86_64"
    tar = output / (stem + ".tar.gz")
    with tar.open("wb") as raw, gzip.GzipFile(filename="", fileobj=raw, mode="wb", mtime=stamp) as stream:
        with tarfile.open(fileobj=stream, mode="w", format=tarfile.USTAR_FORMAT) as archive:
            for name, data in sorted(files.items()):
                member = tarfile.TarInfo("blueberry/" + name)
                member.mode = 0o755 if name == "blueberry" else 0o644
                member.size = len(data)
                member.mtime = stamp
                archive.addfile(member, io.BytesIO(data))
    manager = output / "manage-linux.py"
    manager.write_bytes(files[manager.name])
    manifest = output / (stem + ".json")
    manifest.write_bytes(files["manifest.json"])
    sums = "".join(f"{sha(item.read_bytes())}  {item.name}\n" for item in (tar, manager, manifest))
    (output / "SHA256SUMS").write_text(sums, encoding="utf-8")
    print(sums, end="")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("notices", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    package(args.binary.resolve(), args.notices, args.output)
