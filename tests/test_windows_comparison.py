"""Offline controls for Windows CI, using only synthetic output."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest
import xml.etree.ElementTree as ET

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
EDITORS = runpy.run_path(str(SCRIPTS / "compare-editor-results.py"))
HOT = runpy.run_path(str(SCRIPTS / "compare-windows-builds.py"))
HOST = runpy.run_path(str(SCRIPTS / "windows-host-context.py"))


class HostContext(unittest.TestCase):
    def test_cpu_includes_idle_once_and_rejects_invalid_readings(self):
        cpu = HOST["cpu_percent"]
        self.assertEqual(cpu((10, 20, 30), (40, 60, 50)), 50.0)
        for after in (None, (10, 20, 30), (40, 21, 32), (10, 18, 50), (8, 30, 50)):
            self.assertIsNone(cpu((10, 20, 30), after))

    def test_boundary_readings_are_separate_and_do_not_swallow_failure(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "1-A.host.json"
            states = iter([({"overlay": "balanced"}, None), ({"overlay": "efficiency"}, None)])
            with self.assertRaisesRegex(RuntimeError, "failed probe"):
                with HOST["record"](path, lambda: next(states)):
                    raise RuntimeError("failed probe")
            data = json.loads(path.read_bytes())
            self.assertTrue(data["diagnostic_only"])
            self.assertFalse(data["completed"])
            self.assertEqual(data["start"]["overlay"], "balanced")
            self.assertEqual(data["end"]["overlay"], "efficiency")
            self.assertIsNone(data["system_cpu_percent"])
            with self.assertRaises(FileExistsError), HOST["record"](path):
                self.fail("existing record reused")


class EditorComparison(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        for variant in ("2.0.0", "2.0.0-original"):
            for layout in ("en-US", "fr-FR"):
                self.write_run(variant, layout)

    def write_run(self, variant, layout, swap=False, dll=None):
        path = self.root / variant / "TestResults" / layout
        path.mkdir(parents=True, exist_ok=True)
        doc = ET.Element("TestRun")
        results = ET.SubElement(doc, "Results")
        skipped = "cut" if swap else "paste"
        cases = ["type"] * 99 + ["cut", "paste"]
        if variant.endswith("-original"):
            cases.reverse()
        for name in cases:
            ET.SubElement(results, "UnitTestResult", testName=name,
                          outcome="NotExecuted" if name == skipped else "Passed")
        ET.ElementTree(doc).write(path / "upstream.trx")
        digest = dll or ("a" if variant.endswith("-original") else "b") * 64
        summary = dict(module={"Microsoft.PowerShell.PSReadLine2.dll": digest},
                       runtime={"sha256": "c" * 64}, layout=layout, coverage_eligible=True,
                       failed=0, total=101, passed=100, executed=100, skipped=[skipped])
        (path / "summary.json").write_text(json.dumps(summary), encoding="utf-8")

    def test_order_is_irrelevant_but_skipping_a_different_case_is_not(self):
        EDITORS["compare"](self.root, "2.0.0")
        self.write_run("2.0.0", "en-US", swap=True)
        with self.assertRaisesRegex(ValueError, "unexpected test outcomes"):
            EDITORS["compare"](self.root, "2.0.0")

    def test_same_module_on_both_sides_is_not_a_control(self):
        for layout in ("en-US", "fr-FR"):
            self.write_run("2.0.0", layout, dll="a" * 64)
        with self.assertRaisesRegex(ValueError, "different editors"):
            EDITORS["compare"](self.root, "2.0.0")


class WindowsComparison(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.paths = []

        def constant(value):
            return dict(samples=[value] * 30, median=value, p95=value)

        for index, arm in enumerate("ABBABAAB"):
            path = Path(folder.name) / f"{index}.json"
            self.paths.append(path)
            stages = {key: constant(v) for key, v in zip(HOT["PROBE"]["STAGES"], (1, 2, 3, 4, 1))}
            report = dict(profile="ps51-2.0.0", shell="5.1", descriptions=False,
                          exe_sha256=arm * 64, commit=arm * 40, conpty_sha256="c" * 64,
                          editor_sha256=arm * 64, raw_sha256=str(index) * 64,
                          samples_per_cache=30, diagnostic_only=True, units="ms",
                          native_echo_controls={k: [1] * 10 for k in HOT["CHECK"]["SCENARIOS"]},
                          observations={k: stages for k in HOT["GROUPS"]})
            path.write_text(json.dumps(report), encoding="utf-8")

    def compare(self):
        return HOT["compare"](self.paths, "A" * 64, "B" * 64)

    def test_opt_in_setting_is_required_for_every_block(self):
        for path in self.paths:
            data = json.loads(path.read_bytes())
            data["profile"] = "ps51-2.4.5"
            path.write_text(json.dumps(data), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "observation mode"):
            self.compare()
        result = HOT["compare"](self.paths, "A" * 64, "B" * 64, descriptions=False)
        self.assertIs(result["descriptions"], False)
        data["descriptions"] = True
        path.write_text(json.dumps(data), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "observation mode"):
            HOT["compare"](self.paths, "A" * 64, "B" * 64, descriptions=False)

    def test_pool_edits_and_subtract_paired_timestamps_before_p95(self):
        path = self.paths[0]
        d = json.loads(path.read_bytes())
        row = d["observations"]["git/cache_hit"]
        for stage in ("first_candidate_menu", "complete_candidate_menu"):
            row[stage].update(samples=[12] * 7 + row[stage]["samples"][7:], p95=12)
        for stage in ("input_echo", "first_menu"):
            row[stage].update(samples=[9] * 6 + row[stage]["samples"][6:], p95=9)
        path.write_text(json.dumps(d), encoding="utf-8")
        result = self.compare()
        g = result["pooled"]["A"]["git/cache_hit"]
        self.assertEqual((g["n"], g["first_p95"], g["first_over8"]), (120, 12, 7))
        self.assertEqual((g["echo_p95"], g["after_echo_p95"]), (1, 3))
        self.assertEqual(result["pooled"]["B"]["git/cache_hit"]["first_p95"], 3)

    def test_navigation_is_paired_with_its_own_session_before_pooling(self):
        data = json.loads(self.paths[0].read_bytes())
        # First moves [3, 10, 15] have median 10, the rest have median
        # 4. Subtracting those medians would give 6 instead of 2.
        samples = [3] + [1] * 9 + [10] + [20] * 9 + [15] + [4] * 9
        for group in data["observations"].values():
            group["navigation"].update(samples=samples, median=4, p95=20)
        self.paths[0].write_text(json.dumps(data), encoding="utf-8")
        result = self.compare()
        nav = result["blocks"][0]["navigation"]
        self.assertEqual(nav["first"], dict(n=36, median=10, p95=15, over8=24))
        self.assertEqual(nav["later"], dict(n=324, median=4, p95=20, over8=108))
        self.assertEqual(nav["within_session_delta_median"], 2)
        self.assertEqual(result["navigation"]["A"]["first"]["n"], 144)
        self.assertEqual(result["navigation"]["A"]["later"]["over8"], 108)
        self.assertEqual(result["navigation"]["B"]["first"]["over8"], 0)
        self.assertEqual(result["pooled"]["A"]["git/cache_hit"]["nav_p95"], 20)

    def test_navigation_needs_complete_sessions(self):
        with self.assertRaisesRegex(ValueError, "complete sessions"):
            HOT["navigation_stats"]([3] * 19)

    def test_reject_reuse_or_swapped_blocks(self):
        self.paths[1], self.paths[0] = self.paths[0], self.paths[1]
        with self.assertRaisesRegex(ValueError, "order"):
            self.compare()
        self.paths[1], self.paths[0] = self.paths[0], self.paths[1]
        self.paths[1] = self.paths[2]
        with self.assertRaisesRegex(ValueError, "Reused"):
            self.compare()

    def test_reject_a_single_misaligned_clock_and_a_different_terminal(self):
        path = self.paths[-1]
        d = json.loads(path.read_bytes())
        d["observations"]["root/cache_miss"]["first_menu"]["samples"][0] = .5
        path.write_text(json.dumps(d), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "clock order"):
            self.compare()
        d["conpty_sha256"] = "f" * 64
        path.write_text(json.dumps(d), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "environment"):
            self.compare()
