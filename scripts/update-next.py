"""Replace just the executable of the original prepare-next.sh installation."""
import argparse
import fcntl
import os
from pathlib import Path
import runpy
import subprocess
import tempfile

# Keep the standalone GNU package manager independent of this development tool.
manager = runpy.run_path(str(Path(__file__).with_name("manage-linux.py")))
private, regular = manager["private"], manager["regular"]
require, sha = manager["require"], manager["sha"]


def verified(path, expected):
    regular(path)
    data = path.read_bytes()
    require(sha(data) == expected, f"Unexpected SHA-256 for {path.name}")
    return data


def save_backup(data, digest):
    parent = Path.home() / ".cache" / "blueberry-cross"
    saved = parent / "saved-next"
    parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    private(parent)
    saved.mkdir(mode=0o700, exist_ok=True)
    private(saved)
    backup = saved / digest
    if not os.path.lexists(backup):
        # Publish the complete file without replacing a previous backup.
        with tempfile.TemporaryDirectory(dir=saved) as staging:
            copy = Path(staging) / digest
            manager["atomic"](copy, data, 0o700)
            os.link(copy, backup)
    verified(backup, digest)
    return backup


def update(source, expected, installed):
    root = Path.home() / ".local/opt/blueberry-next"
    live = root / "blueberry-next"
    config = root / "config/config.toml"
    private(root)
    lock = os.open(root, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        private(root / "config")
        private(root / "cache")
        regular(config)
        for shell in ("bash", "zsh", "fish"):
            regular(root / ("launch-" + shell))
        previous = verified(live, installed)
        candidate = verified(source, expected)
        require(expected != installed, "Next is already at the requested version")
        with tempfile.TemporaryDirectory(dir=root) as staging:
            target = Path(staging) / live.name
            manager["atomic"](target, candidate, 0o700)
            subprocess.run([target, "--config", config, "config", "check"],
                           check=True, timeout=30, stdout=subprocess.DEVNULL)
            verified(target, expected)
            backup = save_backup(previous, installed)
            verified(live, installed)
            target.replace(live)
        verified(live, expected)
        return backup
    finally:
        os.close(lock)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("--source-sha256", required=True)
    parser.add_argument("--installed-sha256", required=True)
    args = parser.parse_args()
    try:
        print(update(args.source, args.source_sha256.lower(), args.installed_sha256.lower()))
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Next update failed: {error}\n")
