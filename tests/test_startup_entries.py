import hashlib
import importlib.util
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch

spec = importlib.util.spec_from_file_location("entries", Path(__file__).resolve().parents[1] / "scripts/measure-startup-entries.py")
entries = importlib.util.module_from_spec(spec)
spec.loader.exec_module(entries)


class StartupAttribution(unittest.TestCase):
    def test_parent_clocks_are_paired_and_cannot_change_the_launch_total(self):
        fields = ("launch", "conpty_loaded", "pty_opened", "command_ready", "spawn_return", "prompt")
        plain = dict(zip(fields, [1, 2, 8, 9, 15, 19]))
        candidate = dict(zip(fields, [30, 34, 40, 41, 47, 60]))
        pair = dict(plain=plain, candidate=candidate)
        spans = entries.parent_spans(pair, 2000)
        self.assertEqual(len(spans), 10)
        self.assertEqual(spans["plain_conpty_loaded__plain_pty_opened"], 3)
        self.assertEqual(spans["command_ready__spawn_return"], 3)
        for prefix, total in [("plain_", 9), ("", 15)]:
            self.assertEqual(sum(spans[f"{prefix}{a}__{prefix}{b}"]
                                 for a, b in zip(fields, fields[1:])), total)
        self.assertEqual(entries.parent_spans({"candidate": {"launch": 1}}, 1000), {})
        for invalid in ({}, dict(plain, pty_opened=None), dict(plain, command_ready=True)):
            with self.assertRaisesRegex(ValueError, "incomplete plain"):
                entries.parent_spans(dict(pair, plain=invalid), 2000)
        with self.assertRaisesRegex(ValueError, "unordered candidate"):
            entries.parent_spans(dict(pair, candidate=dict(candidate, pty_opened=42)), 2000)

    def test_profile_requires_a_hook_from_this_launch_and_the_file_bootstrap(self):
        stages = ("profile_hook_entry blueberry_process_entry run_maintenance_begin run_maintenance_end "
                  "run_options_ready direct_start direct_resources_ready direct_spawn_begin direct_spawn_return "
                  "direct_script_enter direct_module_lookup direct_module_imported direct_module_loaded direct_hello "
                  "child_environment_published direct_environment_received worker_index_started worker_index_finished").split()
        events = [{"event": stage, "qpc": i + 10} for i, stage in enumerate(stages)]
        report = {"qpc_frequency_hz": 1000, "actual_entry": "isolated_automatic_profile",
                  "startup_qpc": [{"candidate": {"launch": 5, "prompt": 25, "key_sent": 30, "echo": 32,
                                                  "visible_static": 40, "complete_static": 50}}]}
        trace = Mock(spec=Path)
        trace.name = "trace.jsonl"
        trace.read_text.side_effect = ["\n".join(map(json.dumps, rows)) for rows in
                                      (events, events[1:], [dict(e, qpc=e["qpc"] - 100) for e in events])]
        spans = entries.attribute(report, trace)
        self.assertEqual(spans["direct_script_enter__direct_module_loaded"], 3)
        self.assertLess(spans["visible_static__worker_index_finished"], 0)
        self.assertNotIn("launch__conpty_loaded", spans)
        with self.assertRaisesRegex(ValueError, "missing=.*profile_hook_entry"):
            entries.attribute(report, trace)
        with self.assertRaisesRegex(ValueError, "does not match"):
            entries.attribute(report, trace)

        trace.read_text.side_effect = None
        trace.read_text.return_value = "\n".join(map(json.dumps, events))
        pair = report["startup_qpc"][0]
        pair["candidate"].update(conpty_loaded=6, pty_opened=8, command_ready=9, spawn_return=14)
        pair["plain"] = dict(pair["candidate"])
        updated = entries.attribute(report, trace)
        self.assertEqual(updated["launch__blueberry_process_entry"], spans["launch__blueberry_process_entry"])
        self.assertEqual(updated["command_ready__blueberry_process_entry"], 2)
        pair["candidate"]["command_ready"] = 11
        with self.assertRaisesRegex(ValueError, "host precedes"):
            entries.attribute(report, trace)


class DiagnosticWarmup(unittest.TestCase):
    changed = ('blueberry: fresh isolated cache was not built: {"cache":"inventory_changed",'
               '"complete":true,"count":2546,"error":null,"source":"system module export metadata"}\n')

    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.output = Path(temp.name) / "000-profile.json"
        self.traces = Path(temp.name) / "000-profile-trace"
        self.traces.mkdir()
        self.scratch = self.output.parent / "scratch"
        self.scratch.mkdir()

    def probe(self, messages, warm=True):
        def invoke(cmd, *, stdout, **kwargs):
            message = next(messages)
            if message:
                stdout.write(message)
                raise subprocess.CalledProcessError(1, cmd)
            self.output.write_text("{}", encoding="utf-8")

        with patch.object(entries.subprocess, "run", side_effect=invoke):
            return entries.run_diagnostic(["probe"], self.output, self.traces, warm, self.scratch if warm else None)

    def test_warm_receipt_distinguishes_inventory_changes_without_copying_exports(self):
        root = self.output.parent
        folder = root / "blueberry-product-probe-1/warm-localappdata/Blueberry/cache/system-commands"
        folder.mkdir(parents=True)
        output = "C\\tcanary\\tFunction"
        for key in ("a"*64, "b"*64):
            doc = dict(identity=key, output=output, sha256=hashlib.sha256(output.encode()).hexdigest())
            (folder / (key + ".json")).write_text(json.dumps(doc), encoding="utf-8")
        (folder / ("c"*64 + ".json")).write_text(json.dumps(doc), encoding="utf-8")
        (folder / ("d"*64 + ".json")).write_text("{", encoding="utf-8")
        self.assertEqual(entries.cache_receipt(root), dict(distinct_valid_keys=2, invalid_records=2))
        self.assertEqual(entries.cache_receipt(root, {"blueberry-product-probe-1"}),
                         dict(distinct_valid_keys=0, invalid_records=0))

    def test_timed_rebuild_is_not_a_preparation_error(self):
        miss = 'blueberry: unexpected cache state in pair 0: {"cache":"rebuild","complete":true}\n'
        with self.assertRaises(subprocess.CalledProcessError):
            self.probe(iter([miss, ""]))
        self.assertFalse(self.output.with_suffix(".retry.log").exists())
        self.assertEqual(json.loads(self.output.with_suffix(".cache.json").read_bytes()),
                         dict(distinct_valid_keys=0, invalid_records=0))

    def test_only_untimed_inventory_churn_can_restart_once(self):
        self.assertTrue(self.probe(iter([self.changed, ""])))
        self.assertEqual(self.output.with_suffix(".log").read_text(encoding="utf-8"), self.changed)
        self.assertTrue(self.output.with_suffix(".retry.log").is_file())
        self.assertTrue(self.output.is_file())

    def test_repeated_churn_remains_a_failure(self):
        with self.assertRaises(subprocess.CalledProcessError):
            self.probe(iter([self.changed, self.changed]))
        self.assertEqual(self.output.with_suffix(".retry.log").read_text(encoding="utf-8"), self.changed)

    def test_cold_failures_are_final(self):
        with self.assertRaises(subprocess.CalledProcessError):
            self.probe(iter([self.changed]), warm=False)

    def test_output_report_prevents_a_retry(self):
        self.output.touch()
        with self.assertRaises(subprocess.CalledProcessError):
            self.probe(iter([self.changed]))

    def test_success_does_not_repeat(self):
        self.assertFalse(self.probe(iter([""])))
        self.assertFalse(self.output.with_suffix(".retry.log").exists())

    def test_trace_data_prevents_a_retry(self):
        (self.traces / "sample.jsonl").touch()
        with self.assertRaises(subprocess.CalledProcessError):
            self.probe(iter([self.changed]))

    def test_unrelated_errors_and_partial_inventories_are_final(self):
        for text in ["inventory_changed", self.changed + "another failure",
                     self.changed.replace("true", "false"), self.changed.replace("null", '"io"')]:
            with self.subTest(message=text):
                log = self.output.with_suffix(".log")
                log.write_text(text, encoding="utf-8")
                self.assertFalse(entries.inventory_changed_before_timing(log))
