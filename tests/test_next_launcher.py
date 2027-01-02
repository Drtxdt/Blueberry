"""Check the actual generated launchers without importing a user's startup files."""

import os
import shutil
import subprocess
import sys
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory


@unittest.skipUnless(sys.platform.startswith("linux"), "Linux launcher")
class NextLauncherTests(unittest.TestCase):
    def test_private_fish_and_native_shell_arguments(self):
        script = Path(__file__).resolve().parents[1] / "scripts/prepare-next.sh"
        with TemporaryDirectory() as folder:
            root = Path(folder)
            exe = root / "fake-cli"
            exe.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n')
            exe.chmod(0o700)
            dest = root / "带 空格"
            subprocess.run(
                ["bash", script, exe, dest], check=True, stdout=subprocess.PIPE
            )

            # Hide the machine's Fish, even on CI where it's preinstalled.
            programs = root / "bin"
            programs.mkdir()
            (programs / "dirname").symlink_to(shutil.which("dirname"))
            private = dest / "private/bin/fish"
            private.parent.mkdir(parents=True)
            private.symlink_to(exe)
            flags = ["--config", "one --no-profile two.toml"]
            prefix = ["run", "--integration", "enhanced", "--shell"]

            def invoke(name, *args):
                return subprocess.check_output(
                    [dest / ("launch-" + name), *args],
                    env=dict(os.environ, PATH=str(programs)),
                    encoding="utf-8",
                ).splitlines()

            self.assertEqual(
                invoke("fish", *flags),
                prefix + [str(private), "--no-profile", *flags],
            )
            self.assertEqual(
                invoke("fish", *flags, "--no-profile"),
                prefix + [str(private), *flags, "--no-profile"],
            )
            (programs / "fish").symlink_to(exe)
            for shell in ("bash", "zsh", "fish"):
                self.assertEqual(invoke(shell, *flags), prefix + [shell, *flags])


if __name__ == "__main__":
    unittest.main()
