import hashlib
import importlib.util
import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import urllib.error
import zipfile

spec = importlib.util.spec_from_file_location(
    "original_editor", Path(__file__).resolve().parents[1] / "scripts/prepare-original-editor.py")
editor = importlib.util.module_from_spec(spec)
spec.loader.exec_module(editor)


class OriginalEditorTests(unittest.TestCase):
    def test_verified_gallery_cdn_recovers_blocked_api_and_preserves_cache(self):
        archive = io.BytesIO()
        with zipfile.ZipFile(archive, "w") as package:
            package.writestr("PSReadLine.psd1", "fixture")
        data = archive.getvalue()
        for version in editor.HASHES.copy():
            api = "https://www.powershellgallery.com/api/v2/package/PSReadLine/" + version
            cdn = f"https://cdn.powershellgallery.com/packages/psreadline.{version}.nupkg"
            for error in (urllib.error.HTTPError(api, 403, "Forbidden", {}, None),
                          urllib.error.HTTPError(api, 503, "Unavailable", {}, None),
                          urllib.error.URLError("unreachable"), TimeoutError()):
                with self.subTest(version=version, error=error), tempfile.TemporaryDirectory() as root:
                    with patch.dict(editor.HASHES, {version: hashlib.sha256(data).hexdigest()}), \
                            patch.object(editor.urllib.request, "urlopen",
                                         side_effect=[error, io.BytesIO(data)]) as fetch:
                        manifest = editor.prepare(version, root)
                        self.assertEqual(manifest.read_bytes(), b"fixture")
                        self.assertEqual(editor.prepare(version, root), manifest)
                        self.assertEqual([c.args[0] for c in fetch.call_args_list], [api, cdn])

    def test_bad_download_cannot_change_the_pin_or_trigger_another_fetch(self):
        blocked = urllib.error.HTTPError("gallery", 403, "Forbidden", {}, None)
        for replies in ([io.BytesIO(b"invalid")], [blocked, io.BytesIO(b"invalid")]):
            with tempfile.TemporaryDirectory() as root, \
                    patch.object(editor.urllib.request, "urlopen", side_effect=replies) as fetch:
                with self.assertRaisesRegex(ValueError, "digest mismatch"):
                    editor.prepare("2.4.5", root)
                self.assertEqual(fetch.call_count, len(replies))
                self.assertEqual(list(Path(root).iterdir()), [])

    def test_missing_package_and_unknown_version_fail_closed(self):
        missing = urllib.error.HTTPError("gallery", 404, "Not found", {}, None)
        with tempfile.TemporaryDirectory() as root, \
                patch.object(editor.urllib.request, "urlopen", side_effect=missing) as fetch:
            with self.assertRaises(KeyError):
                editor.prepare("unlisted", root)
            fetch.assert_not_called()
            with self.assertRaises(urllib.error.HTTPError):
                editor.prepare("2.4.5", root)
            self.assertEqual(fetch.call_count, 1)
            self.assertEqual(list(Path(root).iterdir()), [])

    def test_corrupt_cache_cannot_replace_installed_module(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            manifest = root / "PSReadLine/2.4.5/PSReadLine.psd1"
            manifest.parent.mkdir(parents=True)
            manifest.write_bytes(b"existing")
            (root / "2.4.5.nupkg").write_bytes(b"corrupt")
            with self.assertRaisesRegex(ValueError, "digest mismatch"):
                editor.prepare("2.4.5", root)
            self.assertEqual(manifest.read_bytes(), b"existing")

    def test_all_member_paths_checked_before_extraction(self):
        archive = io.BytesIO()
        with zipfile.ZipFile(archive, "w") as package:
            package.writestr("PSReadLine.psd1", "replacement")
            package.writestr("../outside", "invalid")
        data = archive.getvalue()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "2.4.5.nupkg").write_bytes(data)
            with patch.dict(editor.HASHES, {"2.4.5": hashlib.sha256(data).hexdigest()}):
                with self.assertRaisesRegex(ValueError, "Unsafe package member"):
                    editor.prepare("2.4.5", root)
            self.assertFalse((root / "PSReadLine/2.4.5/PSReadLine.psd1").exists())


if __name__ == "__main__":
    unittest.main()
