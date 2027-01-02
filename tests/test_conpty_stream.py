"""Windows comparison observation regressions. No Windows runtime required."""

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock

source = (
    Path(__file__).resolve().parents[1]
    / "docs"
    / "validation"
    / "powershell"
    / "conpty_stream.py"
)
spec = importlib.util.spec_from_file_location("conpty_stream", source)
stream = importlib.util.module_from_spec(spec)
spec.loader.exec_module(stream)


def decode(*reads):
    pipe = Mock()
    pipe.read1.side_effect = [*reads, b""]
    return "".join(stream.terminal_text(pipe))


class ConptyStream(unittest.TestCase):
    def test_archived_comparisons_are_complete_and_reproducible(self):
        folder = source.parent
        self.assertEqual(
            len(list((folder / "observations").glob("conpty-framed-*.json"))), 16
        )
        subprocess.run(
            [sys.executable, "-B", str(folder / "audit.py")],
            capture_output=True,
            check=True,
        )

    def test_timing_keeps_all_cases_in_the_denominator(self):
        folder = source.parent
        script = folder / "paired_timing.py"
        self.assertEqual(len(list((folder / "timings").glob("timing-*.json"))), 16)
        result = subprocess.run(
            [sys.executable, "-B", str(script)],
            capture_output=True,
            check=True,
        )
        self.assertEqual(result.stdout.count(b"/224"), 4)
        with tempfile.TemporaryDirectory() as tmp:
            for path in (folder / "timings").glob("timing-51-*.json"):
                row = json.loads(path.read_text(encoding="utf-8"))
                if path.name.endswith("1-zh-CN-next.json"):
                    row["rows"][1] = [False, None, None, None]
                (Path(tmp) / path.name).write_text(json.dumps(row), encoding="utf-8")
            result = subprocess.run(
                [sys.executable, "-B", str(script), tmp],
                capture_output=True,
                check=True,
            )
            self.assertIn(b"next confirmed 223/224", result.stdout)
            self.assertEqual(result.stdout.count(b"first median"), 1)

    def test_audit_requires_the_same_reader_for_both_engines(self):
        folder = source.parent
        with tempfile.TemporaryDirectory() as tmp:

            def audit():
                return subprocess.run(
                    [sys.executable, "-B", str(folder / "audit.py"), tmp],
                    capture_output=True,
                    check=False,
                )

            reports = list((folder / "observations").glob("conpty-framed-51-*.json"))
            self.assertEqual(len(reports), 8)
            for path in reports:
                item = json.loads(path.read_text(encoding="utf-8"))
                item["relay_sha256"] = "A" * 64
                (Path(tmp) / path.name).write_text(json.dumps(item), encoding="utf-8")
            result = audit()
            self.assertEqual(result.returncode, 0, result.stderr)
            for path in Path(tmp).glob("*-psc.json"):
                item = json.loads(path.read_text(encoding="utf-8"))
                item["relay_sha256"] = "B" * 64
                path.write_text(json.dumps(item), encoding="utf-8")
            self.assertNotEqual(audit().returncode, 0)

    def test_partial_wide_repaint_preserves_column_and_following_marker(self):
        rows = [
            ["中", "", "›", "e\u0301", " ", " "],
            ["x", "", "›", "中", "", "a"],
            ["", "中", "", "", "›", "b"],
            [" ", " ", "", "", " ", " "],
        ]
        screen = SimpleNamespace(
            buffer=[[SimpleNamespace(data=c) for c in row] for row in rows],
            lines=len(rows),
            columns=len(rows[0]),
        )
        self.assertEqual(
            list(stream.visible_rows(screen, lambda c: 2 if c == "中" else 1)),
            ["中›e\u0301", "x ›中a", " 中 ›b"],
        )
        self.assertEqual([[c.data for c in row] for row in screen.buffer], rows)

    def test_preserves_the_first_two_ranks_at_a_4096_byte_read_boundary(self):
        for glyph in ["│", "›", "−", "中", "🫐"]:
            for split in range(1, len(glyph.encode())):
                with self.subTest(glyph=glyph, split=split):
                    text = " " * (4096 - split) + glyph + " --staged\r\n│  − --stat"
                    data = text.encode()
                    self.assertEqual(decode(data[:4096], data[4096:]), text)

    def test_bytewise_frames_and_cursor_reports(self):
        text = "\x1b[6n│› − --staged\r\n│  − --stat\x1b]1337;BlueberryFrame\x07"
        self.assertEqual(decode(*(bytes([b]) for b in text.encode())), text)

    def test_incomplete_or_damaged_ranks_are_not_counted(self):
        for chunk in [b"\xff", "›".encode()[:2], "│��� − --staged".encode()]:
            with self.subTest(chunk=chunk), self.assertRaises(ValueError):
                decode(chunk)


if __name__ == "__main__":
    unittest.main()
