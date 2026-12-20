"""Exercise source Next upgrades and rollback with a disposable Linux user."""
import fcntl
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def trial(home):
    root = home / ".local/opt/blueberry-next"
    root.mkdir(mode=0o700, parents=True)
    (root / "config").mkdir()
    (root / "cache").mkdir()
    config = root / "config/config.toml"
    config.write_bytes(b"schema_version = 2\n")
    live = root / "blueberry-next"
    source = home / "candidate"
    probe = b'#!/bin/sh\n[ "$1" = --config ] && [ "$2" = "$HOME/.local/opt/blueberry-next/config/config.toml" ] && [ "$3 $4" = "config check" ] && grep -qx "schema_version = 2" "$2"\n'
    live.write_bytes(probe)
    live.chmod(0o700)
    source.write_bytes(probe + b"# updated\n")
    old, new = digest(live), digest(source)
    saved = home / ".cache/blueberry-cross/saved-next"
    backup = saved / old
    kept = {"config/config.toml": digest(config)}
    for name in ["launch-bash", "launch-zsh", "launch-fish", "cache/user", "unmanaged"]:
        (root / name).write_text("preserve")
        kept[name] = digest(root / name)

    def attempt(ok, src=source, want=new, current=old):
        before = digest(live)
        result = subprocess.run(
            [sys.executable, "-B", Path(__file__).with_name("update-next.py"), src,
             "--source-sha256", want.upper(), "--installed-sha256", current],
            env=dict(os.environ, HOME=str(home)), capture_output=True, text=True, timeout=45,
        )
        assert (result.returncode == 0) == ok, result.stderr
        assert digest(live) == (want if ok else before)
        if ok:
            assert result.stdout.strip() == str(saved / current)
            assert digest(saved / current) == current
            assert live.stat().st_mode & 0o777 == 0o700

    attempt(False, want="0"*64)
    attempt(False, current="0"*64)
    config.write_text("incompatible\n")
    attempt(False)
    config.write_text("schema_version = 2\n")
    lock = os.open(root, os.O_DIRECTORY)
    try:
        fcntl.flock(lock, fcntl.LOCK_EX)
        attempt(False)
    finally:
        os.close(lock)
    assert not backup.exists()
    saved.mkdir(mode=0o700, parents=True)
    backup.symlink_to(live)
    attempt(False)
    assert backup.is_symlink()
    backup.unlink()
    backup.write_text("do not replace")
    attempt(False)
    assert backup.read_text() == "do not replace"
    backup.unlink()
    attempt(True)
    attempt(True, backup, old, new)
    attempt(True)
    assert all(digest(root / name) == value for name, value in kept.items())
    assert not any(p.name.startswith("tmp") for p in root.iterdir())


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        trial(Path(tmp))
    print("Source Next refusal, update, rollback and repeat update passed")
