"""Actual worker failures, gate failures, timeouts, and stale-owner receipts."""
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
from types import SimpleNamespace
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts/run-benchmark-batch.py"
SPEC = importlib.util.spec_from_file_location("batch", SCRIPT)
BATCH = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BATCH)


class BatchTests(unittest.TestCase):
    def test_detached_launch_denial_is_recorded_without_fallback(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            plan = root / "plan.json"
            BATCH.write(plan, dict(schema=1, tasks=[dict(name="first", argv=[sys.executable, "-c", "pass"],
                cwd=str(root), timeout_seconds=5, report=str(root / "report.json"),
                completion_field="measurement_complete")]))
            with mock.patch.object(BATCH, "os", SimpleNamespace(name="nt", replace=os.replace)), \
                    mock.patch.object(BATCH.subprocess, "Popen", side_effect=PermissionError("breakaway denied")) as launch:
                with self.assertRaises(PermissionError):
                    BATCH.detach(plan, root / "batch")
                self.assertEqual(launch.call_count, 1)
                self.assertEqual(launch.call_args.kwargs["creationflags"], 0x01000008)
                receipt = BATCH.read(root / "batch.launch.json")
                self.assertEqual(receipt["status"], "failed")
                self.assertFalse(receipt["measurement_complete"])
                self.assertFalse((root / "batch").exists())
                with self.assertRaises(FileExistsError):
                    BATCH.detach(plan, root / "batch")
                self.assertEqual(launch.call_count, 1)

    def execute(self, root, source, timeout=10):
        report = root / "report.json"
        task = dict(name="first", argv=[sys.executable, "-c", source], cwd=str(root),
                    timeout_seconds=timeout, report=str(report), completion_field="measurement_complete",
                    accepted_exit_codes=[0, 1])
        plan = root / "plan.json"
        BATCH.write(plan, dict(schema=1, tasks=[task]))
        process = subprocess.run([sys.executable, str(SCRIPT), "--plan", str(plan), "--output", str(root / "batch")],
                                 capture_output=True, timeout=20)
        return process, BATCH.read(root / "batch/batch.json")

    def test_complete_gate_failure_is_a_valid_measurement(self):
        with tempfile.TemporaryDirectory() as tmp:
            process, receipt = self.execute(Path(tmp), "import pathlib,sys; pathlib.Path('report.json').write_text('{\"measurement_complete\":true,\"passed\":false}'); sys.exit(1)")
            self.assertEqual(process.returncode, 0, process.stderr)
            self.assertTrue(receipt["measurement_complete"])
            self.assertEqual(receipt["results"][0]["exit_code"], 1)

    def test_missing_or_incomplete_report_is_invalid(self):
        for source in ["pass", "import pathlib; pathlib.Path('report.json').write_text('{\"measurement_complete\":false}')"]:
            with self.subTest(source=source), tempfile.TemporaryDirectory() as tmp:
                process, receipt = self.execute(Path(tmp), source)
                self.assertNotEqual(process.returncode, 0)
                self.assertFalse(receipt["measurement_complete"])
                self.assertEqual(receipt["status"], "invalid")

    def test_timeout_kills_owned_descendant(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = "import subprocess,sys,time; p=subprocess.Popen([sys.executable,'-c','import time; time.sleep(60)']); open('child.json','w').write(str(p.pid)); time.sleep(60)"
            process, receipt = self.execute(root, source, 3)
            self.assertNotEqual(process.returncode, 0)
            self.assertEqual(receipt["status"], "invalid")
            pid = int((root / "child.json").read_text())
            self.assertIsNone(BATCH.process_identity(pid), "Descendant survived timeout")

    @unittest.skipUnless(os.name == "nt", "Windows Job owner-death semantics")
    def test_abrupt_coordinator_exit_cleans_tree_and_is_inspectable(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = "import subprocess,sys,time; p=subprocess.Popen([sys.executable,'-c','import time; time.sleep(60)']); open('child.json','w').write(str(p.pid)); time.sleep(60)"
            task = dict(name="first", argv=[sys.executable, "-c", source], cwd=str(root),
                        timeout_seconds=60, report=str(root / "report.json"),
                        completion_field="measurement_complete")
            plan = root / "plan.json"
            BATCH.write(plan, dict(schema=1, tasks=[task]))
            process = subprocess.Popen([sys.executable, str(SCRIPT), "--plan", str(plan), "--output", str(root / "batch")],
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            try:
                import time
                deadline = time.monotonic() + 10
                while True:
                    try:
                        pid = int((root / "child.json").read_text())
                        break
                    except (FileNotFoundError, ValueError):
                        self.assertLess(time.monotonic(), deadline, "Worker did not publish its PID")
                        time.sleep(.02)
            finally:
                process.kill()
                process.wait(timeout=10)
            # Kernel Job cleanup may finish just after the owner is signalled.
            deadline = time.monotonic() + 5
            while BATCH.process_identity(pid) is not None and time.monotonic() < deadline:
                time.sleep(.02)
            self.assertIsNone(BATCH.process_identity(pid), "Descendant survived owner exit")
            receipt = BATCH.inspect(root / "batch")
            self.assertEqual(receipt["status"], "interrupted")
            self.assertFalse(receipt["measurement_complete"])
            self.assertEqual(receipt["results"][0]["status"], "interrupted")
            self.assertFalse(receipt["results"][0]["worker_alive"])

    def test_inspection_reconciles_dead_owner_without_replacing_reports(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            receipt = dict(status="running", owner=dict(pid=4294967, created=0), measurement_complete=False, results=[])
            BATCH.write(root / "batch.json", receipt)
            result = BATCH.inspect(root)
            self.assertEqual(result["status"], "interrupted")
            self.assertFalse(result["measurement_complete"])

    def test_inspection_does_not_guess_when_windows_refuses_identity(self):
        for step in ("OpenProcess", "GetExitCodeProcess", "GetProcessTimes"):
            with self.subTest(step=step), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                path = root / "batch.json"
                BATCH.write(path, dict(status="running", owner=dict(pid=1234, created=1),
                                       measurement_complete=False, results=[]))
                before = path.read_bytes()
                kernel = mock.Mock()
                kernel.OpenProcess.return_value = None if step == "OpenProcess" else 42

                def exit_code(handle, code):
                    code._obj.value = 259
                    return step != "GetExitCodeProcess"

                kernel.GetExitCodeProcess.side_effect = exit_code
                kernel.GetProcessTimes.return_value = False
                with mock.patch.object(BATCH, "os", SimpleNamespace(name="nt", replace=os.replace)), \
                        mock.patch.object(BATCH.ctypes, "WinDLL", create=True, return_value=kernel), \
                        mock.patch.object(BATCH.ctypes, "get_last_error", create=True, return_value=5), \
                        mock.patch.object(BATCH.ctypes, "WinError", create=True,
                                          return_value=PermissionError("access denied")), \
                        self.assertRaises(PermissionError):
                    BATCH.inspect(root)
                self.assertEqual(path.read_bytes(), before)
                if step != "OpenProcess":
                    kernel.CloseHandle.assert_called_once_with(42)

    def test_procfs_denial_does_not_mean_process_exit(self):
        with mock.patch.object(BATCH, "os", SimpleNamespace(name="posix")), \
                mock.patch.object(Path, "read_text", side_effect=PermissionError), \
                self.assertRaises(PermissionError):
            BATCH.process_identity(1234)

    def test_inspection_preserves_completion_during_owner_lookup(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "batch.json"
            owner = dict(pid=1234, created=1)
            BATCH.write(path, dict(status="running", owner=owner, measurement_complete=False))
            completed = dict(status="completed", owner=owner, measurement_complete=True)

            def finished(pid):
                BATCH.write(path, completed)
                return None

            with mock.patch.object(BATCH, "process_identity", side_effect=finished):
                self.assertEqual(BATCH.inspect(root), completed)
            self.assertEqual(BATCH.read(path), completed)

    def test_inspection_keeps_live_owner_and_rejects_recycled_identity(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            identity = BATCH.process_identity(os.getpid())
            BATCH.write(root / "batch.json", dict(status="running", owner=identity, measurement_complete=False))
            self.assertEqual(BATCH.inspect(root)["status"], "running")
            identity["created"] = 0
            BATCH.write(root / "batch.json", dict(status="running", owner=identity, measurement_complete=False))
            self.assertEqual(BATCH.inspect(root)["status"], "interrupted")

    def test_inspection_reconciles_legacy_interrupted_child(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            completed = dict(status="completed", report_sha256="retained")
            BATCH.write(root / "batch.json", dict(status="interrupted", owner=dict(pid=4294967, created=0),
                        interrupted_at_utc="retained-time", measurement_complete=False,
                        results=[completed, dict(status="running", worker=dict(pid=4294966, created=0))]))
            receipt = BATCH.inspect(root)
            self.assertEqual(receipt["results"][0], completed)
            self.assertEqual(receipt["results"][1]["status"], "interrupted")
            self.assertEqual(receipt["results"][1]["stopped_at_utc"], "retained-time")
            self.assertFalse(receipt["results"][1]["worker_alive"])

    def test_wrong_dependency_is_rejected_before_spawn(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            task = dict(name="first", argv=[sys.executable], cwd=str(root), timeout_seconds=1, report=str(root / "missing"))
            plan = dict(schema=1, tasks=[task], dependencies=[dict(path=str(SCRIPT), sha256="0" * 64)])
            with self.assertRaisesRegex(AssertionError, "identity mismatch"):
                BATCH.validate(plan)


if __name__ == "__main__":
    unittest.main()
