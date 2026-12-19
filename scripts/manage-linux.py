"""Manage a private Blueberry installation. Never runs a shell or changes PATH."""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile

FILES = {"blueberry", "THIRD-PARTY-NOTICES.txt", "LICENSE", "README.md",
         "psreadline.json", "editor.json", "manage-linux.py"}
SHELLS = ("bash", "zsh", "fish", "pwsh")
ACTIVE = "current"
HEADER = b"# >>> Blueberry GNU "
DEFAULTS = b"""schema_version = 2
[quick_fix]
observe = false
[history]
record = false
native = false
"""


def require(test, message):
    if not test:
        raise ValueError(str(message))


def sha(data):
    return hashlib.sha256(data).hexdigest()


def checked(files):
    info = json.loads(files["manifest.json"])
    require(info["format"] == 1 and info["target"] == "x86_64-unknown-linux-gnu"
            and set(info["files"]) == FILES and re.fullmatch("[a-f0-9]{40}", info["build"]["commit"])
            and not info["build"]["dirty"] and info["build"]["profile"] == "release"
            and not info["build"]["allocation_diagnostics"], "Unsupported manifest")
    for name in FILES:
        require(sha(files[name]) == info["files"][name], f"SHA-256 mismatch for {name}")
    header = files["blueberry"][:20]
    require(header[:6] == b"\x7fELF\x02\x01" and header[18:] == b"\x3e\x00", "Expected Linux x86_64")
    return info


def unpack(bundle, digest):
    require(re.fullmatch("[a-fA-F0-9]{64}", digest), "Supply the expected archive SHA-256")
    files = {}
    with bundle.open("rb") as stream:
        h = hashlib.sha256()
        while block := stream.read(1024 * 1024):
            h.update(block)
        require(h.hexdigest() == digest.lower(), "Archive SHA-256 mismatch")
        stream.seek(0)
        with tarfile.open(fileobj=stream, mode="r:gz") as archive:
            for item in archive:
                name = item.name.removeprefix("blueberry/")
                require(name in FILES | {"manifest.json"} and item.name == "blueberry/" + name
                        and name not in files and item.type == tarfile.REGTYPE and not item.linkname
                        and not item.pax_headers and 0 < item.size <= (128 if name == "blueberry" else 4) * 2**20
                        and item.mode == (0o755 if name == "blueberry" else 0o644),
                        f"Unexpected archive member {item.name!r}")
                files[name] = archive.extractfile(item).read()
    return files, checked(files)


def atomic(path, content, mode=0o600):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        temp = Path(tmp.name)
    try:
        with temp.open("wb") as stream:
            stream.write(content)
            os.fchmod(stream.fileno(), mode)
            os.fsync(stream.fileno())
        temp.replace(path)
    finally:
        temp.unlink(missing_ok=True)


def regular(path):
    st = path.lstat()
    require(stat.S_ISREG(st.st_mode) and st.st_uid == os.getuid() and st.st_nlink == 1,
            f"Expected an owned file without links at {path}")
    return stat.S_IMODE(st.st_mode)


def private(path):
    st = path.lstat()
    require(stat.S_ISDIR(st.st_mode) and st.st_uid == os.getuid() and not st.st_mode & 0o022,
            f"Unsafe directory {path}")


def relative(name):
    require(re.fullmatch(r"versions/[0-9a-f]{64}(?:-\d+)?", name), "Unexpected version path")
    return name


class Installation:
    def __init__(self, stable):
        self.name = "blueberry" if stable else "blueberry-next"
        self.root = Path.home() / ".local/opt" / (self.name + "-gnu")
        self.current = self.root / ACTIVE
        self.versions = self.root / "versions"
        self.stable = stable

    def prepare(self, create):
        if create:
            self.root.mkdir(mode=0o700, parents=True, exist_ok=True)
        private(self.root)
        owner = self.root / ".blueberry-gnu"
        if create and not any(self.root.iterdir()):
            atomic(owner, self.name.encode())
        regular(owner)
        require(owner.read_bytes() == self.name.encode(), f"Not a managed directory {self.root}")
        for directory in [self.versions] + ([] if self.stable else [self.root / "config", self.root / "cache"]):
            if create:
                directory.mkdir(mode=0o700, exist_ok=True)
            private(directory)

    def active(self):
        if self.current.is_symlink():
            return relative(os.readlink(self.current))
        require(not self.current.exists(), f"Unexpected file at {self.current}")
        return ""

    def inspect(self, key):
        directory = self.root / relative(key)
        private(directory)
        files = {}
        for name in FILES | {"manifest.json", "previous"}:
            path = directory / (self.name if name == "blueberry" else name)
            mode = regular(path)
            require(mode == (0o700 if name == "blueberry" else 0o600), f"Unexpected permissions at {path}")
            files[name] = path.read_bytes()
        if not self.stable:
            for link in ("config", "cache"):
                require(os.readlink(directory / link) == "../../" + link, f"Changed {link} link")
        previous = files.pop("previous").decode("ascii")
        if previous:
            relative(previous)
        return previous, checked(files), files

    def switch(self, key):
        self.inspect(key)
        exe = self.root / key / self.name
        subprocess.run([exe, "config", "check"], check=True, timeout=15)
        # The sole commit point. A killed process can leave an unreferenced
        # directory, never a partially installed active executable.
        with tempfile.TemporaryDirectory(dir=self.root) as tmp:
            pointer = Path(tmp) / ACTIVE
            pointer.symlink_to(key)
            pointer.replace(self.current)
        print(self.current / self.name)

    def install(self, bundle, digest):
        files, info = unpack(bundle, digest)
        if self.stable:
            require(re.fullmatch(r"\d+\.\d+\.\d+", info["version"]), "Use Next for pre-releases")
        old = self.active()
        if old:
            self.inspect(old)
        elif not self.stable:
            config = self.root / "config/config.toml"
            if not os.path.lexists(config):
                atomic(config, DEFAULTS)
            regular(config)
        base = "versions/" + digest.lower()
        key = base
        n = 0
        # A previous uninstall may have left unrelated files here. Do not
        # move them or treat them as a broken installation.
        while os.path.lexists(self.root / key):
            private(self.root / key)
            if os.path.lexists(self.root / key / "previous"):
                break
            n += 1
            key = f"{base}-{n}"
        directory = self.root / key
        if os.path.lexists(directory):
            _, _, existing = self.inspect(key)
            require(existing == files, "Installed files differ from package")
            if old == key:
                print(self.current / self.name)
                return
            atomic(directory / "previous", old.encode())
        else:
            with tempfile.TemporaryDirectory(dir=self.versions) as tmp:
                stage = Path(tmp) / "new"
                stage.mkdir(mode=0o700)
                for name, data in files.items():
                    if name == "blueberry":
                        atomic(stage / self.name, data, 0o700)
                    else:
                        atomic(stage / name, data)
                atomic(stage / "previous", old.encode())
                if not self.stable:
                    for link in ("config", "cache"):
                        (stage / link).symlink_to("../../" + link)
                stage.rename(directory)
        self.switch(key)

    def rollback(self):
        old, _, _ = self.inspect(self.active())
        require(old, "No previous version")
        self.switch(old)

    def profile(self, shell):
        record = self.root / ("profile-" + shell)
        if os.path.lexists(record):
            regular(record)
            return Path(os.fsdecode(record.read_bytes()))
        home = Path.home()
        config = Path(os.environ.get("XDG_CONFIG_HOME") or home / ".config")
        return {"bash": home / ".bashrc",
                "zsh": Path(os.environ.get("ZDOTDIR") or home) / ".zshrc",
                "fish": config / "fish/config.fish",
                "pwsh": config / "powershell/Microsoft.PowerShell_profile.ps1"}[shell]

    def hook(self, shell, created):
        # Prepend so the inner editor loads the user's profile once. The
        # wrapper sets BLUEBERRY_BIN. Skip noninteractive/command invocations.
        exe = f"$HOME/.local/opt/{self.name}-gnu/current/{self.name}"
        if shell in ("bash", "zsh"):
            test = ('! -v BASH_EXECUTION_STRING' if shell == "bash"
                    else '-z ${ZSH_EXECUTION_STRING+x} && $0 == *zsh')
            code = f"""if [[ $- == *i* && {test} && -z ${{BLUEBERRY_BIN-}} && -t 0 && -t 1 && -x "{exe}" ]]; then
    exec "{exe}" run --shell {shell}
fi"""
        elif shell == "fish":
            code = f"""if status is-interactive; and not set -q BLUEBERRY_BIN; and test -t 0; and test -t 1; and test -x "{exe}"
    if not string match -qr '^(-[a-zA-Z]*[cC]|--(init-)?command)(=|$)' (string split0 < /proc/$fish_pid/cmdline)
        exec "{exe}" run --shell fish
    end
end"""
        else:
            code = f"""if (-not $env:BLUEBERRY_BIN -and -not [Console]::IsInputRedirected -and
    -not [Console]::IsOutputRedirected -and $Host.Name -eq 'ConsoleHost' -and
    -not ([Environment]::GetCommandLineArgs() | Select-Object -Skip 1 | Where-Object {{ $_ -notin '-NoLogo','-NoExit','-Login' }}) -and
    (Test-Path -LiteralPath "{exe}" -PathType Leaf)) {{
    & "{exe}" run --shell pwsh
    exit $LASTEXITCODE
}}"""
        tag = f"{self.name} {shell} {'new' if created else 'existing'}"
        return HEADER + f"{tag} >>>\n{code}\n# <<< Blueberry GNU <<<\n".encode()

    def profile_change(self, shell, enable):
        path = self.profile(shell)
        created = not os.path.lexists(path)
        mode = 0o600 if created else regular(path)
        data = b"" if created else path.read_bytes()
        for new in (False, True):
            block = self.hook(shell, new)
            if data.startswith(block):
                if enable:
                    return
                remainder = data[len(block):]
                if new and not remainder:
                    return lambda: path.unlink()
                return lambda: atomic(path, remainder, mode)
        if HEADER in data or b"# <<< Blueberry GNU <<<" in data:
            raise ValueError(f"Conflicting or edited Blueberry hook at {path}")
        if enable:
            require(not data.startswith((b"#!", b"\xef\xbb\xbf", b"\xff\xfe", b"\xfe\xff")),
                    f"Use the standalone entry with this profile {path}")
            if shell == "pwsh":
                require(not re.search(rb"(?im)^\s*(using\s|param\s*\(|#requires|\[CmdletBinding)", data),
                        f"Use the standalone entry with this profile {path}")
            path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
            return lambda: atomic(path, self.hook(shell, created) + data, mode)

    def configure(self, shell, enable):
        if enable:
            self.inspect(self.active())
            require(shutil.which(shell), f"Missing shell {shell}")
        record = self.root / ("profile-" + shell)
        path = self.profile(shell)
        if not enable and not os.path.lexists(record):
            return
        plan = self.profile_change(shell, enable)
        if enable:
            atomic(record, os.fsencode(path.absolute()))
        if plan:
            plan()
        if not enable:
            record.unlink()
        print(path)

    def uninstall(self):
        # Do all validation before the first mutation. Leave user data,
        # unrecognised files, and partially staged temporary directories alone.
        active = self.active()
        if active:
            self.inspect(active)
        actions = {self.root / ("profile-" + shell): self.profile_change(shell, False)
                   for shell in SHELLS if os.path.lexists(self.root / ("profile-" + shell))}
        owned = []
        for directory in self.versions.iterdir():
            if re.fullmatch(r"[0-9a-f]{64}(?:-\d+)?", directory.name):
                private(directory)
                if os.path.lexists(directory / "previous"):
                    self.inspect("versions/" + directory.name)
                    owned.append(directory)
        for record, change in actions.items():
            if change:
                change()
            record.unlink()
        if active:
            self.current.unlink()
        for directory in owned:
            for name in FILES | {"manifest.json", "previous"}:
                (directory / (self.name if name == "blueberry" else name)).unlink()
            if not self.stable:
                for name in ("config", "cache"):
                    (directory / name).unlink()
            if not any(directory.iterdir()):
                directory.rmdir()
        print(f"Removed managed binaries. Retained user data in {self.root}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stable", action="store_true", help="Manage a stable release instead of Next")
    commands = parser.add_subparsers(dest="action", required=True)
    install = commands.add_parser("install")
    install.add_argument("archive", type=Path)
    install.add_argument("--sha256", required=True)
    for name in ("enable", "disable"):
        commands.add_parser(name).add_argument("shell", choices=SHELLS)
    for name in ("status", "rollback", "uninstall"):
        commands.add_parser(name)
    args = parser.parse_args()
    require(sys.platform == "linux" and platform.machine() == "x86_64", "Requires Linux x86_64")
    os.umask(0o077)
    app = Installation(args.stable)
    if args.action == "install":
        app.root.mkdir(mode=0o700, parents=True, exist_ok=True)
    private(app.root)
    fd = os.open(app.root, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        app.prepare(args.action == "install")
        if args.action == "install":
            app.install(args.archive, args.sha256)
        elif args.action == "status":
            active = app.active()
            if active:
                old, info, _ = app.inspect(active)
                print(json.dumps(dict(current=active, previous=old, version=info["version"],
                                      commit=info["build"]["commit"], entry=str(app.current / app.name))))
            else:
                print('{"current":null}')
        elif args.action in ("enable", "disable"):
            app.configure(args.shell, args.action == "enable")
        elif args.action == "rollback":
            app.rollback()
        else:
            app.uninstall()
    finally:
        os.close(fd)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, OSError, TypeError, tarfile.TarError, subprocess.SubprocessError) as exc:
        sys.exit(f"Blueberry: {exc}")
