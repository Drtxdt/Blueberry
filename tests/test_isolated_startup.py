"""PowerShell entry measurements must leave the real profile and stock editor alone."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch

ENTRY = runpy.run_path(str(Path(__file__).resolve().parents[1]/"scripts/measure-local-startup.py"))
PROFILE = "Microsoft.PowerShell_profile.ps1"


class IsolatedEntryTests(unittest.TestCase):
    def test_rejects_an_ambient_relative_or_occupied_profile(self):
        with tempfile.TemporaryDirectory() as td:
            user = Path(td)/"user"
            user.mkdir()
            actual = user/PROFILE
            check = ENTRY["checked_profile"]
            self.assertEqual(check(user, str(actual)), actual)
            for path in ("", PROFILE, user/"profile.ps1", user.parent/PROFILE,
                         user/".."/"other"/PROFILE, user.parent/"user2"/PROFILE):
                with self.subTest(path=path), self.assertRaises(RuntimeError):
                    check(user, str(path))
            actual.write_text("existing", encoding="utf-8")
            with self.assertRaises(RuntimeError):
                check(user, str(actual))
            self.assertEqual(actual.read_text(encoding="utf-8"), "existing")

    def test_stock_user_never_searches_the_managed_module_directory(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            base = root/"fixture"
            user = base/"user"
            profile = user/"Documents"/"PowerShell"/PROFILE
            exe = root/"blueberry.exe"
            shell = root/"pwsh.exe"
            exe.write_bytes(b"candidate")
            shell.write_bytes(b"shell")
            stock = root/"stock"/"PSReadLine"/"2.4.5"/"PSReadLine.psd1"

            def install(cmd, env, check):
                self.assertEqual(cmd, [exe, "startup", "enable", "--profile", base/"managed-profile.ps1"])
                self.assertEqual(env["USERPROFILE"], str(user))
                self.assertEqual(env["BLUEBERRY_TEST_PSREADLINE_MODULE"], str(stock))
                self.assertTrue(check)
                cmd[-1].write_text("::StartProfile(", encoding="utf-8")

            def query(cmd, env):
                self.assertEqual(cmd[0], shell)
                # Already present before even the first profile lookup.
                for name, variable in (("Local", "LOCALAPPDATA"), ("Roaming", "APPDATA")):
                    folder = user / "AppData" / name
                    self.assertTrue(folder.is_dir())
                    self.assertTrue(Path(env[variable]).is_dir())
                    self.assertNotEqual(folder.resolve(), Path(env[variable]).resolve())
                return str(profile).encode()

            with patch("subprocess.check_output", side_effect=query), \
                    patch("subprocess.run", side_effect=install):
                env, path, record = ENTRY["prepare"](base, shell, exe, stock)
            self.assertEqual(json.loads(path.read_bytes()), record)
            self.assertFalse(Path(record["managed_editor_root"]).is_relative_to(user))
            self.assertNotIn(record["managed_editor_root"], env["PSModulePath"])
            self.assertEqual(record["profile_sha256"], ENTRY["sha"](profile))
            self.assertEqual(profile.read_bytes(), (base/"managed-profile.ps1").read_bytes())


if __name__ == "__main__":
    unittest.main()
