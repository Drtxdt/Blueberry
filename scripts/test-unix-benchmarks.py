"""Synthetic boundary tests for the offline verifier. Never write qualification data."""
import copy
from contextlib import redirect_stderr, redirect_stdout
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tarfile
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

api = runpy.run_path(str(Path(__file__).with_name("verify-unix-benchmarks.py")))
sha, binary, commit = "0" * 64, "1" * 64, "2" * 40


def fixture():
    states = api["STATES"]
    tasks = api["TASKS"]
    context = dict(schema=1, editor="fish", package=sha, commit=commit, scenario_order=list(tasks),
                   language="zh-CN", terminal="pty/xterm-256color", columns=120, rows=30,
                   machine_arch="x86_64", rig="fixture", distro="test", version="test",
                   started_utc="2026-01-01T00:00:00+00:00")
    report = dict(machine="test", shell="fish-auto", context=context, sha256=binary,
                  status="passed", units=["first_ms", "complete_ms", "navigation_ms"],
                  limits_ok=True, menu={}, idle={}, startup={}, sessions=[])
    for state in states:
        index = dict(complete=True, commands=5, scan_ms=1, seed=state == "warm")
        for n in (1, 2):
            report["startup"][f"{state}-{n}"] = [
                dict(order="AB" if i % 2 == 0 else "BA", index=index, initial_menu=[1, 2, 1],
                     plain=3, enhanced=53, delta=50) for i in range(30)]
        report["sessions"].extend(dict(mode=state, index=index, sample_base=i,
                                       untimed_preconditions={k: [1, 2, 1] for k in tasks})
                                  for i in range(0, 300, 10))
        report["menu"][state] = {k: [[8, 20, 8] for _ in range(300)] for k in tasks}
        report["idle"][state] = [dict(sample_base=i, seconds=30, processes=2, ticks_start=3,
                                      ticks_end=3, ticks_per_second=100, cpu_one_core=0)
                                 for i in range(0, 50, 10)]
    return report


def check(data):
    return api["verify"](data, sha, binary, commit)


@unittest.skipUnless(sys.platform.startswith("linux"), "requires Linux PTYs")
class ExitProtocol(unittest.TestCase):
    def run_editor(self, shell, status=0, leftover=False):
        import tty
        terminal = runpy.run_path(str(Path(__file__).with_name("benchmark-unix.py")))["Terminal"]
        with tempfile.TemporaryDirectory() as directory:
            term = terminal.__new__(terminal)
            term.session = Path(directory)
            if leftover:
                (term.session / "blueberry-shell-stale").mkdir()
            term.shell = shell
            term.enhanced = True
            term.cancel = lambda: None
            # Simulate a query split between the last cancel read and exit.
            term.device_query_tail = b"\x1b["
            if shell == "pwsh":
                screen = SimpleNamespace(cursor=SimpleNamespace(x=3, y=1))
                term.terminal = SimpleNamespace(screen=screen, feed=lambda data: None)
                end, expected = b"6n", b"\x1b[2;4R"
            else:
                end, expected = b"0c", b"\x1b[?1;2c"
            term.fd, slave = os.openpty()
            tty.setraw(slave)
            term.pid = os.fork()
            if not term.pid:
                try:
                    os.close(term.fd)

                    def expect(data):
                        while data:
                            part = os.read(slave, len(data))
                            if not part or not data.startswith(part):
                                os._exit(21)
                            data = data[len(part):]

                    expect(b"exit 0\r")
                    os.write(slave, end)
                    expect(expected)
                    os._exit(status)
                finally:
                    os._exit(22)
            os.close(slave)
            term.close()

    def test_answer_terminal_queries_until_the_editor_exits(self):
        for shell in ("pwsh", "fish"):
            with self.subTest(shell=shell):
                self.run_editor(shell)

    def test_exit_status_and_cleanup_are_still_required(self):
        with self.assertRaisesRegex(RuntimeError, "abnormally"):
            self.run_editor("pwsh", status=1)
        with self.assertRaisesRegex(RuntimeError, "session behind"):
            self.run_editor("pwsh", leftover=True)


class Boundaries(unittest.TestCase):
    def test_fish4_keeps_both_modes_and_an_echo_probe_cannot_hide_a_miss(self):
        runner = runpy.run_path(str(Path(__file__).with_name("check-fish4-package.py")))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = SimpleNamespace(archive=root / "editor", bundle=root / "b.tar.gz",
                                   output=root / "out", commit=commit, sha256=sha, rig="fixture")
            args.archive.write_bytes(b"not a verified shell")
            with self.assertRaisesRegex(ValueError, "archive"):
                runner["fish_payload"](args.archive)
            calls = []

            def trial(argv, **kwargs):
                script = Path(argv[2]).name
                native = argv[3] == "--native"
                if native:
                    self.assertEqual(script, "diagnose-fish-f6.py")
                else:
                    self.assertEqual(Path(argv[3]).read_bytes(), b"product")
                    self.assertEqual((Path(argv[3]).parent / "bin/fish").read_bytes(), b"editor")
                calls.append(script)
                if script != "benchmark-unix.py":
                    if script.startswith("test-unix-"):
                        self.assertEqual(argv[4:], ["fish", "--repeat", "60"])
                    if script == "diagnose-fish-order.py":
                        self.assertEqual(argv[4:], [args.output / "edit-order.json"])
                    if script == "diagnose-fish-f6.py":
                        i = calls.count(script) - 1
                        self.assertEqual(native, i >= 2)
                        reports = ("f6.json", "profile-counts.json", "native-f6.json", "native-counts.json")
                        options = ["--profile", "--sessions", "12"] if i % 2 else []
                        self.assertEqual(argv[4:], [args.output / reports[i], *options])
                    return subprocess.CompletedProcess(argv, 0)
                self.assertEqual(argv[6:], ["--bundle", args.bundle, "--rig", args.rig])
                report = fixture()
                report.update(shell=argv[4], sha256=hashlib.sha256(b"product").hexdigest())
                report["context"]["version"] = "fish, version 4.9.3"
                failed = argv[4] == "fish-auto"
                if failed:
                    report["menu"]["cold"]["cargo"] = [[8.001, 10, 1]] * 300
                    report.update(status="failed", limits_ok=False)
                Path(argv[5]).write_text(json.dumps(report), encoding="utf-8")
                return subprocess.CompletedProcess(argv, int(failed))

            with patch.dict(runner["VERIFY"], checked_payload=lambda *a: b"product"), \
                    patch.dict(runner["run"].__globals__, fish_payload=lambda p: b"editor"), \
                    patch.object(subprocess, "run", side_effect=trial):
                self.assertEqual(runner["run"](args), 1)
                self.assertEqual(calls[-8:], ["benchmark-unix.py"] * 2 +
                                 ["diagnose-fish-input.py"] + ["diagnose-fish-f6.py"] * 4 +
                                 ["diagnose-fish-order.py"])
                record = json.loads((args.output / "collection.json").read_bytes())
                self.assertTrue(record["complete"])
                self.assertEqual(record["exits"], {"fish-auto": 1, "fish": 0})
                self.assertFalse(record["results"]["fish-auto"]["passed"])
                self.assertTrue(record["results"]["fish"]["passed"])
                with self.assertRaises(FileExistsError):
                    runner["run"](args)

    def test_index_timing_is_complete_and_matches_the_original_clock(self):
        row = dict(complete=True, seed=False, commands=3, scan_ms=7.0)
        api["index"](row, "cold")
        row.update(discovery_ms=4.2, publication_ms=.2, persistence_ms=2.6)
        api["index"](row, "cold")
        for change in (dict(scan_ms=5), dict(publication_ms=-1), dict(persistence_ms=float("nan"))):
            with self.assertRaises(ValueError):
                api["index"](dict(row, **change), "cold")
        del row["persistence_ms"]
        with self.assertRaises(ValueError):
            api["index"](row, "cold")

    def test_package_and_full_matrix(self):
        # No shipped bytes, hashes or timing reports in this fixture.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bundle = root / "fake.tar.gz"
            binary_data = b"test fixture"
            digest = hashlib.sha256(binary_data).hexdigest()
            manifest = dict(target="x86_64-unknown-linux-gnu", files=dict(blueberry=digest),
                            build=dict(commit=commit, dirty=False, profile="release",
                                       allocation_diagnostics=False))
            with tarfile.open(bundle, "w:gz") as archive:
                for name, data in [("manifest.json", json.dumps(manifest).encode()), ("blueberry", binary_data)]:
                    member = tarfile.TarInfo("blueberry/" + name)
                    member.size = len(data)
                    archive.addfile(member, io.BytesIO(data))
            package = hashlib.sha256(bundle.read_bytes()).hexdigest()
            paths = []
            report = fixture()
            editors = {**api["AUTO"], **api["MANUAL"]}
            for mode, editor in editors.items():
                report.update(shell=mode, sha256=digest)
                report["context"].update(editor=editor, package=package)
                paths.append(root / (mode + ".json"))
                paths[-1].write_text(json.dumps(report), encoding="utf-8")

            def verify(files=paths, expected=package, revision=commit):
                return api["evaluate"](bundle, files, expected, revision)

            self.assertEqual(set(verify()), set(editors))
            runner = runpy.run_path(str(Path(__file__).with_name("measure-linux-package.py")))
            self.assertEqual(set(runner["MODES"]), set(editors))
            calls = []

            def observe(argv, **kwargs):
                exe, mode, path = Path(argv[3]), argv[4], Path(argv[5])
                self.assertEqual(exe.read_bytes(), binary_data)
                self.assertEqual(argv[6:], ["--bundle", str(bundle), "--rig", "fixture"])
                calls.append(mode)
                path.write_bytes((root / (mode + ".json")).read_bytes())
                return subprocess.CompletedProcess(argv, 1 if mode == "zle" else 0)

            output = root / "out"
            with patch.object(subprocess, "run", side_effect=observe), redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
                with self.assertRaises(ValueError):
                    runner["collect"](bundle, sha, commit, "fixture", output)
                self.assertFalse(calls)
                self.assertFalse(runner["collect"](bundle, package, commit, "fixture", output))
                self.assertEqual(tuple(calls), runner["MODES"])
                receipt = json.loads((output / "collection.json").read_bytes())
                self.assertTrue(receipt["complete"])
                self.assertEqual(receipt["exits"]["zle"], 1)
                self.assertEqual(set(receipt["results"]), set(editors))
                with self.assertRaises(FileExistsError):
                    runner["collect"](bundle, package, commit, "fixture", output)
            for call in (lambda: verify(paths[:-1]), lambda: verify(paths + paths[:1]),
                         lambda: verify(expected=sha), lambda: verify(revision="9"*40)):
                with self.assertRaises(ValueError):
                    call()
            for change in (dict(rig="other"), dict(version="other"), dict(commit="0"*40)):
                bad = copy.deepcopy(report)
                bad["context"].update(change)
                paths[-1].write_text(json.dumps(bad), encoding="utf-8")
                with self.assertRaises(ValueError):
                    verify()
            paths[-1].write_text('{"shell":"pwsh",' + json.dumps(report)[1:], encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "Duplicate JSON keys"):
                verify()

    def test_ambiguous_or_linked_payload_rejected_before_execution(self):
        with tempfile.TemporaryDirectory() as tmp:
            bundle = Path(tmp) / "bad.tar.gz"
            for kind in ("duplicate", "linked"):
                with tarfile.open(bundle, "w:gz") as archive:
                    meta = tarfile.TarInfo("blueberry/manifest.json")
                    meta.size = 2
                    archive.addfile(meta, io.BytesIO(b"{}"))
                    item = tarfile.TarInfo("blueberry/blueberry")
                    if kind == "linked":
                        item.type = tarfile.SYMTYPE
                        item.linkname = "manifest.json"
                    else:
                        archive.addfile(item)
                    archive.addfile(item)
                with self.assertRaisesRegex(ValueError, "regular blueberry"):
                    api["checked_payload"](bundle, hashlib.sha256(bundle.read_bytes()).hexdigest(), commit)

    def test_recompute(self):
        report = fixture()
        self.assertTrue(check(report)["passed"])
        for field in range(3):
            case = copy.deepcopy(report)
            for row in case["menu"]["warm"]["cargo"][:15]:
                row[field] += .001
            self.assertTrue(check(case)["passed"])
            case["menu"]["warm"]["cargo"][15][field] += .001
            with self.assertRaises(ValueError):
                check(case)
            case.update(limits_ok=False, status="failed")
            self.assertFalse(check(case)["passed"])

    def test_strict_idle(self):
        report = fixture()
        report["idle"]["cold"][1]["ticks_end"] = 18
        with self.assertRaises(ValueError):
            check(report)
        report["idle"]["cold"][1]["cpu_one_core"] = .5
        report.update(limits_ok=False, status="failed")
        self.assertFalse(check(report)["passed"])

    def test_invalid(self):
        for mutate in (
            lambda r: r.update(status="pilot"), lambda r: r.update(sha256=sha),
            lambda r: r["context"].update(commit=binary),
            lambda r: r["menu"]["warm"]["git"].pop(),
            lambda r: r["menu"]["cold"]["path"][5].__setitem__(0, float("nan")),
            lambda r: r["sessions"].pop(),
            lambda r: r["startup"]["cold-2"].pop(),
            lambda r: r["startup"]["warm-2"][1].update(order="AB"),
            lambda r: r["startup"]["warm-2"][1].update(delta=0),
            lambda r: r["idle"]["warm"][0].update(seconds=29.999),
            lambda r: r["idle"]["warm"][1].update(sample_base=0),
        ):
            report = fixture()
            mutate(report)
            with self.assertRaises(ValueError):
                check(report)


if __name__ == "__main__":
    unittest.main()
