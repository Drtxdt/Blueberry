"""Offline draft preparation with synthetic editor timings, packages and desktop data."""
import hashlib
import io
import json
from pathlib import Path
import runpy
import sys
import tarfile
import unittest

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
STAGE = runpy.run_path(str(SCRIPTS / "stage-linux-release.py"))
DESK = runpy.run_path(str(Path(__file__).with_name("test_desktop_worksheet.py")))
FAKE = runpy.run_path(str(SCRIPTS / "test-unix-benchmarks.py"))["fixture"]
COMMIT = DESK["COMMIT"]
VERSION = STAGE["GATES"]["VERSION"]


def sha(data):
    return hashlib.sha256(data).hexdigest()


@unittest.skipUnless(sys.platform == "linux", "The release worker uses the Linux installer reader")
class LinuxDraftTests(unittest.TestCase):
    def setUp(self):
        desktop = DESK["DesktopWorksheetTests"]()
        desktop.setUp()
        self.addCleanup(desktop.doCleanups)
        root = desktop.win.parent
        self.evidence = root / "evidence.json"
        self.source, self.native, self.out = (root / n for n in ("dist", "ci", "out"))
        for path in (self.source, self.native, self.out):
            path.mkdir()
        stem = f"blueberry-v{VERSION}-{COMMIT[:8]}-linux-x86_64"
        bundle = self.source / (stem + ".tar.gz")
        files = dict.fromkeys(runpy.run_path(str(SCRIPTS / "manage-linux.py"))["FILES"], b"fixture")
        files["blueberry"] = b"\x7fELF\x02\x01" + bytes(12) + b"\x3e\x00"
        files["manage-linux.py"] = (SCRIPTS / "manage-linux.py").read_bytes()
        manifest = dict(format=1, target="x86_64-unknown-linux-gnu", version=VERSION,
                        build=dict(commit=COMMIT, dirty=False, profile="release", allocation_diagnostics=False),
                        files={k: sha(v) for k, v in files.items()})
        files["manifest.json"] = json.dumps(manifest).encode()
        with tarfile.open(bundle, "w:gz") as archive:
            for name, data in files.items():
                item = tarfile.TarInfo("blueberry/" + name)
                item.size = len(data)
                item.mode = 0o755 if name == "blueberry" else 0o644
                archive.addfile(item, io.BytesIO(data))
        manager = self.source / "manage-linux.py"
        info = self.source / (stem + ".json")
        manager.write_bytes(files[manager.name])
        info.write_bytes(files["manifest.json"])
        (self.source / "SHA256SUMS").write_bytes("".join(
            f"{sha(p.read_bytes())}  {p.name}\n" for p in (bundle, manager, info)).encode())
        self.win = desktop.win
        desktop.identity = STAGE["DESKTOP"]["artifacts"](self.win, bundle, COMMIT)
        desktop.record = STAGE["DESKTOP"]["worksheet"](desktop.identity)
        desktop.fill_fixture()
        digest = sha(bundle.read_bytes())
        linux = dict(package_sha256=digest, desktop=desktop.record, wsl_reports={})
        self.data = dict(version=VERSION, source_commit=COMMIT, ci=dict(run_id=17), linux=linux,
                         manual_acceptance=desktop.record["manual_acceptance"])
        self.receipt = dict(complete=True, package=digest, commit=COMMIT, rig="ubuntu24-17-1", exits={}, results={})
        for mode in STAGE["MODES"]:
            raw = FAKE()
            raw.update(sha256=manifest["files"]["blueberry"], shell=mode)
            raw["context"].update(editor="zsh" if mode == "zle" else mode.removesuffix("-auto"),
                                  package=digest, commit=COMMIT, rig=self.receipt["rig"])
            self.receipt["exits"][mode] = 0
            self.receipt["results"][mode] = STAGE["UNIX"]["verify"](raw, digest, raw["sha256"], COMMIT)
            (self.native / (mode + ".json")).write_text(json.dumps(raw))
            raw.update(machine="test-microsoft-standard-WSL2")
            raw["context"].update(rig="wsl")
            wsl = root / (mode + ".json")
            wsl.write_text(json.dumps(raw))
            linux["wsl_reports"][mode] = dict(report=wsl.name, sha256=sha(wsl.read_bytes()))

    def stage(self):
        self.evidence.write_text(json.dumps(self.data))
        (self.native / "collection.json").write_text(json.dumps(self.receipt))
        STAGE["stage"](self.evidence, self.win, self.source, self.native, self.out, COMMIT, "17")

    def test_exact_bytes_and_no_overwrite(self):
        self.stage()
        contents = lambda folder: {p.name: p.read_bytes() for p in folder.iterdir()}
        self.assertEqual(contents(self.out), contents(self.source))
        with self.assertRaisesRegex(ValueError, "overwrite"):
            self.stage()

    def test_mixed_rigs_incomplete_and_replaced_assets(self):
        self.receipt["exits"]["zle"] = 1
        with self.assertRaisesRegex(ValueError, "Unsuccessful"):
            self.stage()
        self.receipt["exits"]["zle"] = 0
        wsl = self.data["linux"]["wsl_reports"]["fish"]
        original = wsl.copy()
        wsl.update(report="ci/fish.json", sha256=sha((self.native / "fish.json").read_bytes()))
        with self.assertRaisesRegex(ValueError, "interchanged"):
            self.stage()
        wsl.update(original)
        self.data["linux"]["desktop"]["desktop"][0]["tasks"]["ime"] = None
        with self.assertRaisesRegex(ValueError, "pending"):
            self.stage()
        (self.source / "manage-linux.py").write_bytes(b"replaced")
        with self.assertRaisesRegex(ValueError, "installer differs"):
            self.stage()
        self.assertFalse(list(self.out.iterdir()))

    def test_recompute_raw_samples_even_when_receipt_claims_success(self):
        p = self.native / "pwsh-auto.json"
        report = json.loads(p.read_bytes())
        report["menu"]["cold"]["git"].pop()
        p.write_text(json.dumps(report))
        with self.assertRaises(ValueError):
            self.stage()
        self.assertFalse(list(self.out.iterdir()))
