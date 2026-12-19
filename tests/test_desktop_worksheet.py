"""The worksheet never turns an unobserved desktop session into a pass."""
import io
import json
from pathlib import Path
import runpy
import tarfile
import tempfile
import unittest
import zipfile
from hashlib import sha256

D = runpy.run_path(str(Path(__file__).resolve().parents[1]/"scripts/desktop-acceptance.py"))
COMMIT = "a" * 40


class DesktopWorksheetTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.win, self.gnu = Path(folder.name)/"win.zip", Path(folder.name)/"gnu.tar.gz"
        build = dict(commit=COMMIT, profile="release", dirty=False, allocation_diagnostics=False)
        version = D["GATES"]["VERSION"]
        row = dict(path="blueberry.exe", sha256=sha256(b"exe").hexdigest())
        with zipfile.ZipFile(self.win, "w") as z:
            z.writestr("blueberry.exe", b"exe")
            z.writestr("release.json", json.dumps(dict(version=version, build=build, files=[row],
                                                       platform="windows-x64")))
        meta = dict(version=version, build=build, target="x86_64-unknown-linux-gnu",
                    files=dict(blueberry=sha256(b"elf").hexdigest()))
        with tarfile.open(self.gnu, "w:gz") as tar:
            for name, data in (("manifest.json", json.dumps(meta).encode()), ("blueberry", b"elf")):
                entry = tarfile.TarInfo("blueberry/"+name)
                entry.size = len(data)
                tar.addfile(entry, io.BytesIO(data))
        self.identity = D["artifacts"](self.win, self.gnu, COMMIT)
        self.record = D["worksheet"](self.identity)

    def fill_fixture(self):
        for row in self.record["desktop"]:
            row.update(dict.fromkeys(D["DETAILS"], "fixture"))
            row["tasks"] = dict.fromkeys(D["TASKS"], True)
        manual = self.record["manual_acceptance"]
        manual.update(public_beta6_sha256="a"*64, inshellisense_sha256="b"*64)
        for name in ("installation", "windows_terminal"):
            manual[name] = dict.fromkeys(manual[name], True)
        for key, profile in manual["windows_terminal_matrix"].items():
            profile.update(terminal_version="fixture", shell_version="7.6" if "ps7" in key else "5.1")
            for mode in ("direct", "nested"):
                profile[mode] = dict.fromkeys(profile[mode], True)
        manual["vscode_ps7_direct"].update(terminal_version="fixture", shell_version="7.6")
        for key in ("vscode_ps7_direct", "owner_acceptance"):
            manual[key]["tasks"] = dict.fromkeys(manual[key]["tasks"], True)
        D["check"](self.record, self.identity)

    def test_template_is_blank_and_keeps_owner_checks(self):
        self.assertTrue(all(v is None for row in self.record["desktop"] for v in row["tasks"].values()))
        with self.assertRaises(ValueError):
            D["check"](self.record, self.identity)
        self.fill_fixture()
        self.record["manual_acceptance"]["owner_acceptance"]["tasks"]["explain"] = None
        with self.assertRaisesRegex(ValueError, "owner acceptance"):
            D["check"](self.record, self.identity)

    def test_different_source_and_repacked_artifacts_fail(self):
        with self.assertRaises(ValueError):
            D["artifacts"](self.win, self.gnu, "b"*40)
        self.fill_fixture()
        with zipfile.ZipFile(self.win, "a") as z:
            z.writestr("extra", b"repacked")
        other = D["artifacts"](self.win, self.gnu, COMMIT)
        with self.assertRaisesRegex(ValueError, "identity changed"):
            D["check"](self.record, other)

    def test_false_and_missing_cannot_be_hidden_by_an_extra_run(self):
        self.fill_fixture()
        rows = self.record["desktop"]
        rows.append(dict(rows[0]))
        rows[0] = dict(rows[0], tasks=dict(rows[0]["tasks"], ime=False))
        with self.assertRaisesRegex(ValueError, "pending or failed"):
            D["check"](self.record, self.identity)
        rows.pop(0)
        rows.pop(0)
        with self.assertRaisesRegex(ValueError, "Missing desktop"):
            D["check"](self.record, self.identity)

    def test_remote_wsl_checks_the_linux_binary(self):
        self.fill_fixture()
        remote = next(r for r in self.record["desktop"] if r["host"] == "remote-wsl")
        remote["executable_sha256"] = self.identity["windows"]["executable_sha256"]
        with self.assertRaisesRegex(ValueError, "wrong binary"):
            D["check"](self.record, self.identity)
