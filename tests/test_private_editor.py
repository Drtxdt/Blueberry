"""Keep the pinned editor, its runtime identity and the pwsh adapter in sync."""
import json
from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[1]
VENDOR = ROOT / "vendor" / "psreadline"


class PrivateEditorTests(unittest.TestCase):
    def test_patch_identity(self):
        patch = json.loads((VENDOR / "upstream.json").read_bytes())["patch"]
        self.assertRegex(patch, r"^blueberry-editor-v[0-9]+\.[0-9]+$")
        integration = (VENDOR / "EditorIntegration.cs").read_text(encoding="utf8")
        reported = re.findall(r'EditorIntegrationPatch\s*\{\s*get\s*\{\s*return\s*"([^"]+)"', integration)
        self.assertEqual(reported, [patch])

    def test_linux_adapter_uses_the_build_input_even_if_another_module_loads_first(self):
        template = (ROOT / "shell" / "adapters" / "enhanced.ps1").read_text(encoding="utf8")
        self.assertEqual(template.count("'@EDITOR_PATCH@'"), 1)
        self.assertNotIn("blueberry-editor-v", template)
        self.assertNotIn("EditorIntegrationPatch", template)


if __name__ == "__main__":
    unittest.main()
