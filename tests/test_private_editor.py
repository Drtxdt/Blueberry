"""Keep the pinned editor, its runtime identity and the pwsh adapter in sync."""
import json
from pathlib import Path
import re
import runpy
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
VENDOR = ROOT / "vendor" / "psreadline"
PREPARE = runpy.run_path(str(ROOT / "scripts" / "prepare-editor.py"))
RENDER = PREPARE["render_integration"]


class PrivateEditorTests(unittest.TestCase):
    def test_compiler_pin_matches_bootstrap_and_invalidates_the_cache(self):
        sdk = json.loads((ROOT / "global.json").read_bytes())["sdk"]
        self.assertEqual(sdk["rollForward"], "disable")
        bootstrap = (ROOT / "scripts/bootstrap-windows.ps1").read_text(encoding="utf8")
        self.assertIn("dotnet-sdk-" + sdk["version"] + "-win-x64.zip", bootstrap)
        self.assertIn("-p:IncludeSourceRevisionInInformationalVersion=false", PREPARE["RELEASE_FLAGS"])
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            script = root / "scripts/prepare-editor.py"
            for name in ("scripts/prepare-editor.py", "global.json", "vendor/psreadline/upstream.json",
                         "vendor/psreadline/EditorIntegration.cs", "vendor/psreadline/patches/2.0.0.patch",
                         "vendor/psreadline/patches/2.4.5.patch"):
                target = root / name
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes((ROOT / name).read_bytes())
            digest = runpy.run_path(str(script))["source_digest"]
            original = PREPARE["source_digest"]()
            self.assertEqual(digest(), original)
            (root / "global.json").write_text('{"sdk":{"version":"8.0.100"}}')
            self.assertNotEqual(digest(), original)

    def test_patch_identity(self):
        patch = json.loads((VENDOR / "upstream.json").read_bytes())["patch"]
        self.assertRegex(patch, r"^blueberry-editor-v[0-9]+\.[0-9]+$")
        template = (VENDOR / "EditorIntegration.cs").read_bytes()
        self.assertNotIn(b"blueberry-editor-v", template)
        for tag in (patch, "blueberry-editor-v90.12"):
            with self.subTest(tag=tag):
                integration = RENDER(template, tag).decode("utf8")
                self.assertNotIn("@EDITOR_PATCH@", integration)
                reported = re.findall(r'EditorIntegrationPatch\s*\{\s*get\s*\{\s*return\s*"([^"]+)"', integration)
                self.assertEqual(reported, [tag])

    def test_bad_version_or_marker_fails_before_build(self):
        token = b'"@EDITOR_PATCH@"'
        for template in (b"", b'"blueberry-editor-v1.0"', token + token):
            with self.assertRaises(ValueError):
                RENDER(template, "blueberry-editor-v1.0")
        for tag in ("", "v1.20", "blueberry-editor-v1x20", 'blueberry-editor-v1.20"'):
            with self.assertRaises(ValueError):
                RENDER(token, tag)

    def test_linux_adapter_uses_the_build_input_even_if_another_module_loads_first(self):
        template = (ROOT / "shell" / "adapters" / "enhanced.ps1").read_text(encoding="utf8")
        self.assertEqual(template.count("'@EDITOR_PATCH@'"), 1)
        self.assertNotIn("blueberry-editor-v", template)
        self.assertNotIn("EditorIntegrationPatch", template)


if __name__ == "__main__":
    unittest.main()
