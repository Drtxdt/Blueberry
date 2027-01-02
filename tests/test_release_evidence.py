"""Checks that a release cannot pass with missing, slow or mismatched evidence."""

import hashlib
import importlib.util
import json
import os
import subprocess
import sys
import textwrap
import shutil
import statistics as raw_statistics
import unittest
import uuid
import zipfile
from pathlib import Path

MODULE_PATH = Path(__file__).resolve().parents[1] / "scripts/verify-release-evidence.py"
SPEC = importlib.util.spec_from_file_location("release_evidence", MODULE_PATH)
validator = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(validator)


def statistics(value, count):
    return {"samples": [value] * count, "median": value, "p95": value, "unit": "ms"}


def nested_probe(transport, variant, shell, editor, runtime, commit, digest):
    """A short, complete beta-probe run that misses the direct host's reference limits."""
    def series(latency, count=30):
        return dict(statistics(latency, count), available=True)

    scenarios = []
    for name in sorted(validator.SCENARIOS):
        dynamic = name in ("cargo", "git", "js", "path")
        stages = dict(input_echo=1.0, first_menu=2.0, first_candidate_menu=6.0,
                      complete_candidate_menu=32.0, navigation=0.5)
        extra = series(32.0) if dynamic else dict(available=False, missing=True, samples=[], unit="ms")
        group = dict(
            queries=30, sessions=3, actual_host_mode=["nested"] * 3, actual_transport=[transport] * 3,
            automatic_menu=[False] * 3, shell_versions=[shell] * 3, psreadline_versions=[editor] * 3,
            native_observers=[None] * 3, hot_preparation_status=[{"source": "nested_adapter_readiness"}] * 3,
            first_query=series(45.0, 3), first_dynamic_query=series(45.0, 3) if dynamic else extra,
            editors=[dict(conpty=runtime, terminal_restore="reserved_below_input")] * 3,
            transport_ineligible_hot_queries=0,
            missing=dict(input_echo=0, first_menu=0, first_candidate_menu=0, dynamic_complete_menu=0),
            observations=[dict(stages, dynamic_complete_menu=32.0 if dynamic else None)] * 30,
            dynamic_complete_menu=extra, transport_eligible_dynamic_complete_menu=extra,
            transport_eligible_complete_candidate_menu=series(32.0), transport_eligible_first_candidate_menu=series(6.0),
            **{key: series(value) for key, value in stages.items()})
        acceptance = dict(status="failed", metric="complete_candidate_menu", expected_samples=30,
                          observed_samples=30, p95_limit_ms=20.0, first_candidate_p95_ms=6.0,
                          navigation_p95_ms=0.5, statistics=series(32.0))
        pairs = [dict(session=i, queries=10, miss_complete=True, hit_complete=True, rewritten_on_hit=False,
                      miss_transport=[transport], hit_transport=[transport]) for i in range(3)]
        scenarios.append(dict(name=name, dynamic=dynamic, cache=dict(pairs=pairs), cache_hit=group, cache_miss=group,
                              acceptance=dict(cache_miss=acceptance, cache_hit=acceptance)))
    return dict(
        schema=2, candidate_stage_schema=2, scenarios=scenarios, diagnostic_only=False,
        probe_source_commit=commit, probe_source_dirty=False, probe_build_profile="release",
        probe_executable_sha256=digest, profile_mode="preserved", no_history=True,
        descriptions=variant != "osc_without_descriptions", queries_per_session=10, samples_per_cache_mode=30,
        sessions_per_cache_mode=3, minimum_acceptance_samples_per_cache_mode=300,
        acceptance_sample_count_ok=False, actual_transports=[transport] * 36,
        overall=dict(first_query=series(45.0, 36), first_dynamic_query=series(45.0, 24),
                     input_echo=series(1.0, 360), complete_dynamic_menu=series(32.0, 240)),
        target=dict(status="failed", reasons=["short batch", "slow aggregate"] + ["slow cell"] * 12,
                    complete_dynamic_menu=series(32.0, 240), complete_dynamic_menu_p95_ms=32.0,
                    hot_menu=series(32.0, 360), hot_menu_p95_ms=32.0,
                    limits=dict(startup_increment_p50_ms=50.0, first_candidate_p95_ms=8.0,
                                hot_menu_p95_ms=20.0, navigation_p95_ms=8.0)))


class StandaloneEditorTests(unittest.TestCase):
    def setUp(self):
        def digest(data):
            return hashlib.sha256(data).hexdigest()

        self.members = {}
        self.bridge = b"bridge"
        self.editors = dict(direct_module_tree=1, files=[],
                            standalone_cache={"version": 1, "bridge_sha256": digest(self.bridge)})
        for version in ("2.0.0", "2.4.5"):
            root = f"direct-editors/{version}/PSReadLine/{version}/"
            self.members[root + "direct-bridge.dll"] = self.bridge
            source = {"PSReadLine.psd1": b"@{\r\nRootModule = 'PSReadLine.psm1'\r\n}",
                      "PSReadLine.psm1": b"# Original script\r\n",
                      "netstd/support.dll": version.encode("ascii")}
            for name, data in source.items():
                self.editors["files"].append(dict(version=version, path=name, sha256=digest(data)))
                self.members[root + name] = data
            self.members[root + "PSReadLine.psd1"] = (
                b"@{\r\nRequiredAssemblies = 'direct-bridge.dll'\r\nRootModule = 'PSReadLine.psm1'\r\n}")
            self.members[root + "PSReadLine.psm1"] += (
                b"\r\n[Blueberry.Direct.Bridge]::PrepareDirectModule([Microsoft.PowerShell.PSConsoleReadLine])\r\n")
        self.root = "direct-editors/2.4.5/PSReadLine/2.4.5/"

    @staticmethod
    def check(files, editors):
        from io import BytesIO
        buf = BytesIO()
        with zipfile.ZipFile(buf, "w") as output:
            for path, content in files.items():
                output.writestr(path, content)
        with zipfile.ZipFile(buf) as archive:
            validator.check_direct_editors(archive, editors)

    def test_standalone_tree_or_legacy_package(self):
        self.check(self.members, self.editors)
        self.check({}, {})
        with self.assertRaisesRegex(ValueError, "missing build identity"):
            self.check(self.members, {})
        with self.assertRaisesRegex(ValueError, "unknown standalone"):
            self.check(self.members, dict(self.editors, direct_module_tree=2))

    def test_exact_members_and_contents(self):
        for name in ("PSReadLine.psd1", "PSReadLine.psm1", "netstd/support.dll", "direct-bridge.dll"):
            key = self.root + name
            with self.subTest(file=name):
                contents = dict(self.members)
                contents[key] = b"changed" + contents[key]
                with self.assertRaisesRegex(ValueError, "content mismatch"):
                    self.check(contents, self.editors)
                del contents[key]
                with self.assertRaisesRegex(ValueError, "files differ"):
                    self.check(contents, self.editors)
        with self.assertRaisesRegex(ValueError, "files differ"):
            self.check({**self.members, self.root + "extra.psm1": b""}, self.editors)

    def test_standalone_templates_must_load_the_bridge(self):
        for name in ("PSReadLine.psd1", "PSReadLine.psm1"):
            with self.subTest(file=name), self.assertRaisesRegex(ValueError, "missing"):
                self.check({**self.members, self.root + name: b""}, self.editors)


class ReleaseEvidenceTests(unittest.TestCase):
    def test_diagnostic_or_unfrozen_probe_cannot_qualify(self):
        environment = dict(machine_id='machine', power_policy='balanced', profile_sha256='a', terminal_rows=30, terminal_columns=120)
        report = dict(environment, source_commit='abc', source_dirty=False, trace='disabled', os_cache_cleared=False)
        validator.check_frozen_report(report, 'abc', environment, 'fixture')
        for fields in (dict(diagnostic_only=True), dict(probe_build_profile='debug', probe_source_dirty=False),
                       dict(probe_build_profile='release', probe_source_dirty=True)):
            with self.subTest(fields=fields), self.assertRaises(Exception):
                validator.check_frozen_report(dict(report, **fields), 'abc', environment, 'fixture')
        validator.check_frozen_report(dict(report, probe_build_profile='release', probe_source_dirty=False), 'abc', environment, 'fixture')

    def test_real_ci_artifact_layout_preserves_bytes_and_rejects_duplicates(self):
        workflow = (MODULE_PATH.parent.parent / '.github/workflows/release.yml').read_text(encoding='utf-8')
        section = workflow.split('name: Normalize the original CI artifact layout', 1)[1]
        code = textwrap.dedent(section.split("python3 - <<'PY'", 1)[1].split('\n          PY', 1)[0])
        assets = self.root / 'release-assets'
        nested = assets / 'dist/ci'
        nested.mkdir(parents=True)
        tag = 'v' + validator.VERSION
        names = [f'blueberry-{tag}-windows-x64.zip', f'blueberry-{tag}-windows-x64.zip.sha256', f'blueberry-{tag}-release.json']
        for index, name in enumerate(names):
            (nested / name).write_bytes(bytes([index, 0, 255]))
        (assets / 'install.ps1').write_bytes(b'original installer')
        environment = dict(os.environ, RELEASE_TAG=tag)
        for _ in range(2):
            result = subprocess.run([sys.executable, '-c', code], cwd=self.root, env=environment, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            for index, name in enumerate(names):
                self.assertEqual((assets / name).read_bytes(), bytes([index, 0, 255]))
            self.assertEqual((assets / 'install.ps1').read_bytes(), b'original installer')
        (nested / names[0]).write_bytes(b'ambiguous')
        self.assertNotEqual(subprocess.run([sys.executable, '-c', code], cwd=self.root, env=environment, capture_output=True).returncode, 0)
        self.assertEqual((assets / names[0]).read_bytes(), bytes([0, 0, 255]))
        (nested / names[0]).unlink()
        (assets / names[0]).unlink()
        self.assertNotEqual(subprocess.run([sys.executable, '-c', code], cwd=self.root, env=environment, capture_output=True).returncode, 0)

    @unittest.skipIf(os.name == 'nt', 'Release shell simulation runs in the required Linux format job')
    def test_draft_creation_retry_and_published_release_protection(self):
        workflow = (MODULE_PATH.parent.parent / '.github/workflows/release.yml').read_text(encoding='utf-8')
        code = textwrap.dedent(workflow.split('name: Create or update unpublished draft with the measured bytes', 1)[1].split('run: |', 1)[1])
        binary = self.root / 'bin'
        binary.mkdir()
        gh = binary / 'gh'
        gh.write_text('''#!/usr/bin/env bash
set -euo pipefail
echo "$*" >> "$MOCK_ROOT/calls"
case "$1 $2" in
  'release view') test -f "$MOCK_ROOT/state" || exit 1; cat "$MOCK_ROOT/state" ;;
  'release create') [[ " $* " == *" --draft "* ]]; echo '{"isDraft":true}' > "$MOCK_ROOT/state" ;;
  'release upload') cp "$4" "$MOCK_ROOT/remote/$(basename "$4")" ;;
  'release download') cp "$MOCK_ROOT"/remote/* "$MOCK_ROOT/draft-verification/" ;;
  *) exit 90 ;;
esac
''', encoding='utf-8')
        gh.chmod(0o755)
        (self.root / 'remote').mkdir()
        assets = self.root / 'release-assets'
        assets.mkdir()
        (assets / 'package.zip').write_bytes(b'immutable CI bytes')
        (self.root / 'release-notes.md').write_text('notes')
        environment = dict(os.environ, PATH=str(binary)+os.pathsep+os.environ['PATH'],
                           MOCK_ROOT=str(self.root), RELEASE_TAG='v'+validator.VERSION)
        for _ in range(2):
            result = subprocess.run(['bash','-c',code], cwd=self.root, env=environment, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((self.root / 'draft-verification/package.zip').read_bytes(), b'immutable CI bytes')
        (self.root / 'state').write_text('{"isDraft":false}')
        (self.root / 'calls').write_text('')
        result = subprocess.run(['bash','-c',code], cwd=self.root, env=environment, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn('release upload', (self.root / 'calls').read_text())
        self.assertNotIn('release create', (self.root / 'calls').read_text())

    def test_tag_and_manual_resolution_use_exact_evidence_run(self):
        workflow = (MODULE_PATH.parent.parent / '.github/workflows/release.yml').read_text(encoding='utf-8')
        section = workflow.split('name: Resolve exact CI run from pinned version evidence', 1)[1]
        code = textwrap.dedent(section.split("python3 - <<'PY'", 1)[1].split('\n          PY', 1)[0])
        fixture = {"version": validator.VERSION, "source_commit": self.commit, "ci": {"run_id": 123}}
        evidence = self.root / 'pinned-evidence.json'
        output = self.root / 'env'
        environment = dict(os.environ, RELEASE_TAG='v'+validator.VERSION, TAG_SHA=self.commit,
                           EVIDENCE_REF='b'*40, GITHUB_ENV=str(output))
        for manual, version, commit, passed in [('', validator.VERSION, self.commit, True),
                ('123', validator.VERSION, self.commit, True), ('456', validator.VERSION, self.commit, False),
                ('', '99.0.0', self.commit, False), ('', validator.VERSION, 'c'*40, False)]:
            fixture.update(version=version, source_commit=commit)
            evidence.write_text(json.dumps(fixture), encoding='utf-8')
            environment['MANUAL_CI_RUN_ID'] = manual
            result = subprocess.run([sys.executable, '-c', code], cwd=self.root, env=environment,
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode == 0, passed, result.stderr)
            if passed:
                self.assertIn('CI_RUN_ID=123\n', output.read_text())
        evidence.unlink()
        self.assertNotEqual(subprocess.run([sys.executable, '-c', code], cwd=self.root, env=environment,
                                          capture_output=True).returncode, 0)

    def setUp(self):
        scratch = Path(__file__).resolve().parents[1] / "target/release-evidence-tests"
        scratch.mkdir(parents=True, exist_ok=True)
        self.root = scratch / uuid.uuid4().hex
        self.root.mkdir()
        self.addCleanup(shutil.rmtree, self.root, ignore_errors=True)
        self.commit = "a" * 40
        self.conpty = validator.read_json(MODULE_PATH.parent.parent / "vendor/conpty/upstream.json")
        self.runtime = {**self.conpty, "mode": "pinned"}
        self.exe = b"MZ synthetic release fixture"
        self.exe_hash = hashlib.sha256(self.exe).hexdigest().upper()
        self.beta6_exe = b"MZ synthetic public beta.6 fixture"
        self.beta6_hash = hashlib.sha256(self.beta6_exe).hexdigest().upper()
        self.beta6_package = self.root / "blueberry-v0.5.0-beta.6-windows-x64.zip"
        with zipfile.ZipFile(self.beta6_package, "w") as archive:
            archive.writestr("blueberry.exe", self.beta6_exe)
        self.package = self.root / f"blueberry-v{validator.VERSION}-windows-x64.zip"
        editors = validator.read_json(MODULE_PATH.parent.parent / 'vendor/psreadline/upstream.json')
        editors['files'] = [{"version": version, "path": path, "sha256": 'F'*64} for version, path in
                            [('2.0.0', 'Microsoft.PowerShell.PSReadLine2.dll'), ('2.4.5', 'Microsoft.PowerShell.PSReadLine.dll')]]
        manifest = {
            "version": validator.VERSION,
            "platform": "windows-x64",
            "build": {"default_host_mode": "direct", "conpty": self.conpty, "commit":self.commit,
                      "dirty":False, "profile":"release", "private_editors":editors},
            "files": [{"path": "blueberry.exe", "sha256": self.exe_hash}],
        }
        with zipfile.ZipFile(self.package, "w") as archive:
            archive.writestr("blueberry.exe", self.exe)
            archive.writestr("release.json", json.dumps(manifest))
        self.external_manifest = self.root / f"blueberry-v{validator.VERSION}-release.json"
        self.external_manifest.write_text(json.dumps(manifest), encoding="utf-8")
        self.evidence = {
            "schema": 2,
            "version": validator.VERSION,
            "source_commit": self.commit,
            "build_identity": manifest['build'],
            "package_sha256": validator.sha256_file(self.package),
            "executable_sha256": self.exe_hash,
            "startup_reports": {},
            "hot_reports": {},
            "comparison_reports": {},
            "nested_compatibility_reports": {},
            "environments": {},
            "resource_reports": {},
            "ci": {"source_commit": self.commit, "status": "success", "branch": "main", "event": "push", "run_id": 123, "package_sha256": validator.sha256_file(self.package)},
            "manual_acceptance": {
                "executable_sha256": self.exe_hash,
                "source_commit": self.commit,
                "source_dirty": False,
                "package_sha256": validator.sha256_file(self.package),
                "installation": {task: True for task in validator.INSTALL_TASKS},
                "windows_terminal": {task: True for task in validator.TERMINAL_TASKS},
                "windows_terminal_matrix": {
                    profile: {"executable_sha256": self.exe_hash, "terminal_version": "1.24.test",
                              "shell_version": shell_major + "1.0", "psreadline_version": editor,
                              **{mode: {task: True for task in validator.CURRENT_TERMINAL_TASKS} for mode in ("direct", "nested")}}
                    for profile, (_, shell_major, editor) in validator.PROFILES.items()
                },
                "vscode_ps7_direct": {"executable_sha256": self.exe_hash, "terminal_version": "1.test",
                                      "shell_version": "7.6.0", "psreadline_version": "2.4.5",
                                      "tasks": {task: True for task in validator.VSCODE_TASKS}},
                "user_trials": [
                    {
                        "id": f"participant-{index}",
                        "executable_sha256": self.exe_hash,
                        "tasks": {task: True for task in validator.USER_TASKS},
                    }
                    for index in range(8)
                ],
                "public_beta6_sha256": self.beta6_hash,
                "inshellisense_sha256": "B" * 64,
            },
        }
        for profile, (shell, shell_major, psreadline) in validator.PROFILES.items():
            environment = {"profile_sha256": "D" * 64, "machine_id": "fixed-test-machine", "power_policy": "fixed-test-policy", "terminal_rows": 30, "terminal_columns": 120}
            self.evidence["environments"][profile] = environment
            shell_version = shell_major + "1.0"
            order = list(validator.COMPARISON_MODES)
            rotated = lambda index: order[index % 4:] + order[:index % 4]
            comparison = {
                "probe_conpty": self.runtime,
                "schema": 2,
                **environment,
                "profile": profile,
                "source_commit": self.commit,
                "source_dirty": False,
                "shell": "C:\\Windows\\" + shell,
                "shell_version": shell_version,
                "psreadline_version": psreadline,
                "profile_mode": "with_profile",
                "trace": "disabled",
                "terminal_rows": 30,
                "terminal_columns": 120,
                "os_cache_cleared": False,
                "machine_id": "fixed-test-machine",
                "power_policy": "fixed-test-policy",
                "startup_pairs": 30,
                "hot_samples_per_mode": 300,
                "startup_orders": [rotated(index) for index in range(30)],
                "hot_session_orders": {
                    name: {
                        cache_mode: [rotated(index) for index in range(30)]
                        for cache_mode in ("cache_hit", "cache_miss")
                    }
                    for name in validator.SCENARIOS
                },
                "modes": {
                    mode: {
                        "sha256": {
                            "plain": None,
                            "beta6": self.beta6_hash,
                            "candidate": self.exe_hash,
                            "inshellisense": "B" * 64,
                        }[mode],
                        "transport": {"beta6": "osc", "candidate": "pipe"}.get(mode, "not_applicable"),
                        "host_mode": {"beta6": "nested", "candidate": "direct"}.get(mode, "not_applicable"),
                        "entry": {"path": mode + ".exe", "sha256": {"plain": "E" * 64, "beta6": self.beta6_hash, "candidate": self.exe_hash, "inshellisense": "B" * 64}[mode]},
                        "dependencies": [{"path": "PSReadLine.dll", "sha256": "F" * 64}],
                        "transport_degraded": False if mode in ("beta6", "candidate") else None,
                        "startup": statistics(10.0, 30),
                        "hot": {
                            name: {
                                cache_mode: {"input_echo": statistics(10.0, 300), "menu": None if mode == "plain" else statistics(10.0, 300), "cache_capability": "not_applicable" if mode == "plain" else "supported"}
                                for cache_mode in ("cache_hit", "cache_miss")
                            }
                            for name in validator.SCENARIOS
                        },
                    }
                    for mode in validator.COMPARISON_MODES
                },
            }
            comparison_name = f"comparison-{profile}.json"
            (self.root / comparison_name).write_text(json.dumps(comparison), encoding="utf-8")
            self.evidence["comparison_reports"][profile] = comparison_name
            startup = {
                "probe_conpty": self.runtime, "product_conpty": self.conpty,
                "schema": 3,
                "measurement": "complete_product",
                "source_commit": self.commit,
                "source_dirty": False,
                **environment,
                "trace": "disabled", "os_cache_cleared": False,
                "host_mode": "direct", "actual_host_modes": ["direct"] * 30, "actual_transports": ["pipe"] * 30,
                "build": "release",
                "platform": "windows",
                "arch": "x86_64",
                "executable_sha256": self.exe_hash,
                "shell": "C:\\Windows\\" + shell,
                "adapter_source": "embedded",
                "profile_mode": "with_profile",
                "no_profile": False,
                "iterations": 30,
                "shell_versions": [shell_version] * 30,
                "psreadline_versions": [psreadline] * 30,
                "paired_first_input_delta": statistics(10.0, 30),
                "plain_first_input": statistics(100.0, 30), "candidate_first_input": statistics(110.0, 30),
                "first_key_echo": statistics(10.0, 30), "first_static_candidate": statistics(10.0, 30),
                "first_dynamic_candidate": statistics(10.0, 30), "actual_automatic_menu": [True] * 30,
                "startup_orders": [["plain", "candidate"] if index % 2 == 0 else ["candidate", "plain"] for index in range(30)],
            }
            startup_name = f"startup-{profile}.json"
            (self.root / startup_name).write_text(json.dumps(startup), encoding="utf-8")
            self.evidence["startup_reports"][profile] = startup_name
            cells = self.evidence.setdefault("startup_entry_reports", {}).setdefault(profile, {})
            for entry in ("direct_executable", "isolated_automatic_profile"):
                for cache in ("cold", "warm"):
                    batches = cells[f"{entry}/{cache}"] = []
                    for batch in range(2):
                        name = f"{profile}-{entry}-{cache}-{batch}.json"
                        batches.append(name)
                        report = dict(startup, actual_entry=entry, editor_eligible=True, local_cache_state=cache,
                                      local_appdata_isolated=True, scratch_directory=name,
                                      system_metadata_observations=[{"cache": "hit" if cache == "warm" else "rebuild"}] * 30)
                        (self.root / name).write_text(json.dumps(report), encoding="utf-8")
            self.evidence["hot_reports"][profile] = {}
            for variant, (transport, descriptions) in validator.VARIANTS.items():
                scenarios = []
                for name in validator.SCENARIOS:
                    measurement = {
                        "input_echo": statistics(1.0, 300), "first_menu": statistics(3.0, 300), "first_candidate_menu": statistics(5.0, 300),
                        "complete_candidate_menu": statistics(10.0, 300), "navigation": statistics(4.0, 300),
                        "shell_versions": [shell_version] * 30,
                        "psreadline_versions": [psreadline] * 30,
                        "actual_transport": [transport] * 30,
                        "actual_host_mode": ["direct"] * 30, "automatic_menu": [True] * 30,
                    }
                    acceptance = {
                        "status": "passed",
                        "observed_samples": 300,
                        "expected_samples": 300,
                        "statistics": statistics(10.0, 300),
                    }
                    scenarios.append({
                        "name": name,
                        "cache_miss": measurement,
                        "cache_hit": measurement,
                        "acceptance": {"cache_miss": acceptance, "cache_hit": acceptance},
                    })
                hot = {
                    "probe_conpty": self.runtime, "product_conpty": self.conpty,
                    "schema": 2,
                    "candidate_stage_schema": 2 if validator.V1_GATES else 1,
                    "source_commit": self.commit, **environment,
                    "source_dirty": False,
                    "host_mode": "direct", "os_cache_cleared": False,
                    "build": "release",
                    "platform": "windows",
                    "arch": "x86_64",
                    "executable_sha256": self.exe_hash,
                    "shell": "C:\\Windows\\" + shell,
                    "transport": transport,
                    "descriptions": descriptions,
                    "trace": "disabled",
                    "profile_mode": "preserved",
                    "transport_degraded": False,
                    "target": {"status": "passed"},
                    "samples_per_cache_mode": 300,
                    "scenarios": scenarios,
                }
                hot_name = f"hot-{profile}-{variant}.json"
                (self.root / hot_name).write_text(json.dumps(hot), encoding="utf-8")
                self.evidence["hot_reports"][profile][variant] = hot_name
            self.evidence["nested_compatibility_reports"][profile] = {}
            for variant, transport in validator.NESTED_VARIANTS.items():
                nested = {
                    "probe_conpty": self.runtime, "product_conpty": self.conpty,
                    "source_commit": self.commit, **environment,
                    "source_dirty": False,
                    "build": "release", "platform": "windows", "arch": "x86_64",
                    "executable_sha256": self.exe_hash, "shell": "C:\\Windows\\" + shell,
                    "host_mode": "nested", "transport": transport, "transport_degraded": False,
                    "trace": "disabled", "os_cache_cleared": False,
                }
                if validator.V1_GATES:
                    nested.update(nested_probe(transport, variant, shell_version, psreadline, self.runtime,
                                               self.commit, self.exe_hash))
                else:
                    nested.update(correctness_status="passed", samples_per_group=30, groups={
                        name: {mode: statistics(32.0, 30) for mode in ("cache_hit", "cache_miss")}
                        for name in validator.SCENARIOS})
                filename = f"nested-{profile}-{variant}.json"
                (self.root / filename).write_text(json.dumps(nested), encoding="utf-8")
                self.evidence["nested_compatibility_reports"][profile][variant] = filename
            raw_name = f"resource-raw-{profile}.json"
            raw = dict(schema=2, measurement_complete=True, collection_errors=[], qpc_frequency=1000,
                       elapsed_seconds=30, root_pid=10, root_started_utc="created",
                       samples=[dict(qpc=1000 + second*1000, processes=[dict(pid=10, started_utc="created",
                            cpu_seconds=second/1000, working_set_bytes=1024, private_bytes=512)]) for second in range(31)],
                       deltas=[dict(pid=10, cpu_percent_one_core=.1)])
            (self.root / raw_name).write_text(json.dumps(raw), encoding="utf-8")
            resource_sessions = []
            for repeat in range(5):
                for mode in validator.COMPARISON_MODES:
                    raw_name = f"resource-raw-{profile}-{repeat}-{mode}.json"
                    raw["root_started_utc"] = f"created-{repeat}-{mode}"
                    for sample in raw["samples"]:
                        sample["processes"][0]["started_utc"] = raw["root_started_utc"]
                    (self.root / raw_name).write_text(json.dumps(raw), encoding="utf-8")
                    resource_sessions.append(dict(mode=mode, repeat=repeat, status="completed", raw_report=raw_name,
                        report=raw_name, raw_sha256=validator.sha256_file(self.root / raw_name),
                        program_sha256={"candidate": self.exe_hash, "beta6": self.beta6_hash, "inshellisense": "B"*64}.get(mode),
                        summary=validator._resources.summarize(raw)))
            resource_name = f"resources-{profile}.json"
            resource = dict(schema=2, formal=True, measurement_complete=True, profile=profile,
                            source_commit=self.commit, source_dirty=False, executable_sha256=self.exe_hash,
                            **environment, trace="disabled", os_cache_cleared=False, requested_seconds=30,
                            sessions_per_mode=5, sessions=resource_sessions)
            (self.root / resource_name).write_text(json.dumps(resource), encoding="utf-8")
            self.evidence["resource_reports"][profile] = resource_name
        self.evidence_path = self.root / "evidence.json"
        self.save_evidence()

    def save_evidence(self):
        self.evidence_path.write_text(json.dumps(self.evidence), encoding="utf-8")

    def test_complete_matching_release_passes(self):
        self.assertEqual(
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package), self.exe_hash
        )

    def test_public_release_rejects_manual_candidate_ci(self):
        self.evidence["ci"]["event"] = "workflow_dispatch"
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "CI package record"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_candidate_requires_explicit_branch_and_complete_successful_ci(self):
        branch = "codex/v053-reliability-performance"
        self.evidence["delivery_kind"] = "unpublished_candidate"
        self.evidence["ci"]["branch"] = branch
        names = ["format", "Core / ubuntu-24.04", "Core / macos-15", "Core / windows-2022",
                 "Native ConPTY mouse / windows-2025", "Windows PowerShell 5.1 / PSReadLine 2.0.0",
                 "Windows PowerShell 5.1 / PSReadLine 2.4.5", "PowerShell 7 / PSReadLine 2.4.5 / osc",
                 "PowerShell 7 / PSReadLine 2.4.5 / pipe", "package"]
        data = {"run": {"id": 123, "head_sha": self.commit, "head_branch": branch,
                        "event": "push", "name": "Blueberry CI", "conclusion": "success"},
                "jobs": [{"name": name, "conclusion": "success"} for name in names]}
        path = self.root / "candidate-ci.json"
        def save():
            path.write_text(json.dumps(data), encoding="utf-8")
            self.evidence["functional_ci"] = {"report": path.name, "sha256": validator.sha256_file(path)}
            self.save_evidence()
        def verify():
            return validator.verify(self.evidence_path, self.package, self.commit,
                                    self.beta6_package, candidate_branch=branch)
        save()
        self.assertEqual(verify(), self.exe_hash)
        data["jobs"].extend({"name": name, "conclusion": "skipped"}
                            for name in ("evidence-upload", "stability", "startup-cache"))
        save()
        self.assertEqual(verify(), self.exe_hash)
        data["jobs"][-1]["conclusion"] = "failure"
        save()
        with self.assertRaisesRegex(ValueError, "CI matrix"):
            verify()
        data["jobs"][-1]["conclusion"] = "skipped"
        save()
        data["run"]["event"] = "workflow_dispatch"
        self.evidence["ci"]["event"] = "workflow_dispatch"
        save()
        self.assertEqual(verify(), self.exe_hash)
        for event in ("pull_request", "schedule"):
            data["run"]["event"] = event
            self.evidence["ci"]["event"] = event
            save()
            with self.assertRaisesRegex(ValueError, "CI package record"):
                verify()
        data["run"]["event"] = "push"
        self.evidence["ci"]["event"] = "workflow_dispatch"
        save()
        with self.assertRaisesRegex(ValueError, "successful final"):
            verify()
        self.evidence["ci"]["event"] = "push"
        data["jobs"] = data["jobs"][:-3]
        complete_jobs = data["jobs"]
        data["jobs"] = [{"name": "format", "conclusion": "success"}]
        save()
        with self.assertRaisesRegex(ValueError, "CI matrix"):
            verify()
        data["jobs"] = complete_jobs
        save()
        with self.assertRaisesRegex(ValueError, "cannot authorize a public release"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        with self.assertRaisesRegex(ValueError, "explicit codex branch"):
            validator.verify(self.evidence_path, self.package, self.commit,
                             self.beta6_package, candidate_branch="main")
        data["jobs"][-1]["conclusion"] = "failure"
        save()
        with self.assertRaisesRegex(ValueError, "CI matrix"):
            verify()
        data["jobs"][-1]["conclusion"] = "success"
        data["run"]["head_branch"] = "codex/other"
        save()
        with self.assertRaisesRegex(ValueError, "successful final"):
            verify()
        data["run"]["head_branch"] = branch
        save()
        self.evidence["manual_acceptance"]["windows_terminal"]["ime"] = False
        self.save_evidence()
        with self.assertRaises(ValueError):
            verify()

    def test_optimization_resource_side_cannot_replace_final_matrix(self):
        path = self.root / next(iter(self.evidence['resource_reports'].values()))
        report = json.loads(path.read_text(encoding='utf-8'))
        report['mode_scope'] = 'candidate_only'
        path.write_text(json.dumps(report), encoding='utf-8')
        with self.assertRaisesRegex(ValueError, 'Optimization-only resources'):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_raw_artifact_logs_and_binary_records_preserve_bytes(self):
        records = {"raw/session.log": b"all observations, including slow samples\n",
                   "raw/diagnostic.zip": b"opaque original diagnostic bytes\x00\xff"}
        files = {}
        for name, content in records.items():
            path = self.root / name
            path.parent.mkdir(exist_ok=True)
            path.write_bytes(content)
            files[name] = validator.sha256_file(path)
        self.evidence["raw_artifacts"] = [{"run_id": 1, "artifact_id": 2,
                                           "sha256": "A"*64, "files": files}]
        self.save_evidence()
        self.assertEqual(validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package), self.exe_hash)
        output = self.root / "raw-bundle.zip"
        validator.bundle(self.evidence_path, output)
        with zipfile.ZipFile(output) as archive:
            for name, content in records.items():
                self.assertEqual(archive.read(name), content)
        (self.root / "raw/session.log").write_text("changed")
        with self.assertRaisesRegex(ValueError, "raw artifact member hash"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_measured_private_dll_identity_mismatch_blocks_release(self):
        self.evidence['build_identity']['private_editors']['files'][0]['sha256'] = 'E'*64
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, 'private dependency identity'):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_native_package_cannot_release_without_its_terminal_dependency(self):
        manifest = json.loads(self.external_manifest.read_text(encoding='utf-8'))
        manifest['build']['companion_overlay_interface'] = 4
        raw = json.dumps(manifest)
        with zipfile.ZipFile(self.package, 'w') as archive:
            archive.writestr('blueberry.exe', self.exe)
            archive.writestr('release.json', raw)
        self.external_manifest.write_text(raw, encoding='utf-8')
        self.evidence['build_identity'] = manifest['build']
        self.evidence['package_sha256'] = validator.sha256_file(self.package)
        self.evidence['ci']['package_sha256'] = self.evidence['package_sha256']
        self.evidence['manual_acceptance']['package_sha256'] = self.evidence['package_sha256']
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, 'fixed Terminal dependency'):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_core_native_support_does_not_require_bundled_terminal(self):
        manifest = json.loads(self.external_manifest.read_text(encoding='utf-8'))
        manifest['build']['companion_overlay_interface'] = 4
        manifest['package_kind'] = 'core'
        raw = json.dumps(manifest)
        with zipfile.ZipFile(self.package, 'w') as archive:
            archive.writestr('blueberry.exe', self.exe)
            archive.writestr('release.json', raw)
        self.external_manifest.write_text(raw, encoding='utf-8')
        self.evidence['build_identity'] = manifest['build']
        self.evidence['package_sha256'] = validator.sha256_file(self.package)
        self.evidence['ci']['package_sha256'] = self.evidence['package_sha256']
        self.evidence['manual_acceptance']['package_sha256'] = self.evidence['package_sha256']
        self.save_evidence()
        self.assertEqual(validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package), self.exe_hash)

    def test_wrong_frozen_build_and_missing_private_editor_matrix_block_release(self):
        original = json.loads(self.external_manifest.read_text(encoding='utf-8'))
        for mutation, error in [('commit', 'frozen release source'), ('editors', 'DLL matrix'), ('allocation', 'diagnostic executable')]:
            manifest = json.loads(json.dumps(original))
            if mutation == 'commit':
                manifest['build']['commit'] = 'b'*40
            elif mutation == 'editors':
                manifest['build']['private_editors']['files'].pop()
            else:
                manifest['build']['allocation_diagnostics'] = True
            self.evidence['build_identity'] = manifest['build']
            raw = json.dumps(manifest)
            with zipfile.ZipFile(self.package, 'w') as archive:
                archive.writestr('blueberry.exe', self.exe)
                archive.writestr('release.json', raw)
            self.external_manifest.write_text(raw, encoding='utf-8')
            self.evidence['package_sha256'] = validator.sha256_file(self.package)
            self.evidence['ci']['package_sha256'] = self.evidence['package_sha256']
            self.save_evidence()
            with self.assertRaisesRegex(ValueError, error):
                validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    @unittest.skipIf(validator.VERSION in validator.PERFORMANCE_WAIVERS, "Historical waiver applies")
    def test_unapproved_candidate_cannot_reuse_last_performance_waiver(self):
        self.evidence["performance_waiver"] = {"version": "0.5.3", "status": "deferred_by_user", "passed": False}
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "No performance waiver authorized"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    @unittest.skipUnless(validator.VERSION in validator.PERFORMANCE_WAIVERS, "This release has no performance fallback")
    def test_performance_deferral_preserves_functional_and_identity_gates(self):
        self.evidence["performance_waiver"] = {
            "version": validator.VERSION, "status": "deferred_by_user", "passed": False,
            "authorization": validator.PERFORMANCE_AUTHORIZATION.get(validator.VERSION, "如果没有bug先直接发版吧，性能以后再优化"),
            "limitations": "Startup target missed; full performance matrix deferred.",
        }
        if validator.VERSION == "0.5.3":
            waiver = self.evidence["performance_waiver"]
            waiver["measurement_complete"] = True
            waiver["optimization_rounds"] = []
            for number in range(1, 4):
                comparisons = []
                for repeat in range(2):
                    path = self.root / f"round-{number}-ab-{repeat}.json"
                    path.write_text(json.dumps({"measurement_complete": True, "same_conditions": True}), encoding="utf-8")
                    comparisons.append({"report": path.name, "sha256": validator.sha256_file(path)})
                path = self.root / f"round-{number}.json"
                path.write_text(json.dumps({"round": number, "measurement_complete": True, "diagnostic_only": True,
                                            "independent_ab_reports": comparisons}), encoding="utf-8")
                waiver["optimization_rounds"].append({"round": number, "status": "completed", "report": path.name,
                                                     "sha256": validator.sha256_file(path)})
            path = self.root / self.evidence["startup_reports"]["ps51-2.0.0"]
            report = validator.read_json(path)
            for metric in ("candidate_first_input", "paired_first_input_delta"):
                values = [value + 200 for value in report[metric]["samples"]]
                report[metric] = {"samples": values, "median": raw_statistics.median(values), "p95": sorted(values)[-2]}
            path.write_text(json.dumps(report), encoding="utf-8")
        else:
            for field in ("startup_reports", "hot_reports", "comparison_reports", "nested_compatibility_reports"):
                self.evidence[field] = {}
        names = ["format", "Core / ubuntu-24.04", "Core / macos-15", "Core / windows-2022",
                 "Native ConPTY mouse / windows-2025", "Windows PowerShell 5.1 / PSReadLine 2.0.0",
                 "Windows PowerShell 5.1 / PSReadLine 2.4.5", "PowerShell 7 / PSReadLine 2.4.5 / osc",
                 "PowerShell 7 / PSReadLine 2.4.5 / pipe", "package"]
        data = {"run": {"id": 123, "head_sha": self.commit, "head_branch": "main",
                        "event": "push", "name": "Blueberry CI", "conclusion": "success"},
                "jobs": [{"name": name, "conclusion": "success"} for name in names]}
        path = self.root / "functional-ci.json"
        def save():
            path.write_text(json.dumps(data), encoding="utf-8")
            self.evidence["functional_ci"] = {"report": path.name, "sha256": validator.sha256_file(path)}
            self.save_evidence()
        save()
        if validator.VERSION == "0.5.3":
            self.evidence["performance_waiver"]["measurement_complete"] = False
            save()
            with self.assertRaisesRegex(ValueError, "complete valid formal"):
                validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
            self.evidence["performance_waiver"]["measurement_complete"] = True
            save()
        self.assertEqual(validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package), self.exe_hash)
        data["jobs"].append({"name": "evidence-upload", "conclusion": "skipped"})
        save()
        self.assertEqual(validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package), self.exe_hash)
        data["jobs"][-1]["conclusion"] = "failure"
        save()
        with self.assertRaisesRegex(ValueError, "CI matrix"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        data["jobs"].pop()
        save()
        validator.bundle(self.evidence_path, self.root / "evidence.zip")
        with zipfile.ZipFile(self.root / "evidence.zip") as archive:
            self.assertIn(path.name, archive.namelist())
        data["jobs"][-1]["conclusion"] = "failure"
        save()
        with self.assertRaisesRegex(ValueError, "CI matrix"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        data["jobs"][-1]["conclusion"] = "success"
        self.evidence["manual_acceptance"]["windows_terminal"]["ime"] = False
        save()
        with self.assertRaisesRegex(ValueError, "windows_terminal"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        self.evidence["manual_acceptance"]["windows_terminal"]["ime"] = True
        self.evidence["performance_waiver"]["passed"] = True
        save()
        with self.assertRaisesRegex(ValueError, "cannot claim a pass"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        self.evidence["performance_waiver"]["passed"] = False
        manual = self.evidence["manual_acceptance"]
        manual["windows_terminal"] = {}
        manual["windows_terminal_waiver"] = {
            "version": validator.VERSION, "status": "waived_by_user", "executed": False, "passed": False,
            "authorization": "本次也免除人工检查，按自动回归结果发布",
        }
        save()
        if validator.VERSION not in validator.TERMINAL_WAIVERS:
            with self.assertRaisesRegex(ValueError, "manual terminal waiver"):
                validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
            del manual["windows_terminal_waiver"]
            manual["windows_terminal"] = {task: True for task in validator.TERMINAL_TASKS}
            save()
        self.assertEqual(validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package), self.exe_hash)
        manual["installation"]["rollback"] = False
        save()
        with self.assertRaisesRegex(ValueError, "installation"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        manual["installation"]["rollback"] = True
        manual["windows_terminal_waiver"] = {
            "version": validator.VERSION, "status": "waived_by_user", "executed": True, "passed": False,
            "authorization": "本次也免除人工检查，按自动回归结果发布",
        }
        save()
        with self.assertRaisesRegex(ValueError, "non-execution"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_conpty_fallback_or_changed_runtime_blocks_release(self):
        path = self.root / self.evidence["startup_reports"]["ps51-2.0.0"]
        report = validator.read_json(path)
        report["probe_conpty"]["mode"] = "system"
        path.write_text(json.dumps(report), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "verified probe ConPTY missing"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        report["probe_conpty"]["mode"] = "pinned"
        report["probe_conpty"]["sha256"] = "0" * 64
        path.write_text(json.dumps(report), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "probe ConPTY identity mismatch"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    @unittest.skipUnless(validator.REQUIRE_FULL_MATRIX and validator.VERSION != "0.5.3", "Historical startup policy")
    def test_new_release_needs_both_startup_entries(self):
        self.evidence.pop("startup_entry_reports")
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "entry|startup"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_automatic_entry_can_block_an_otherwise_passing_package(self):
        profile = "ps7-2.4.5"
        batches = self.evidence["startup_entry_reports"][profile]["isolated_automatic_profile/warm"]
        path = self.root / batches[1]
        original = json.loads(path.read_text())
        for changes, error in [
            ({"candidate_first_input": statistics(419.39, 30),
              "paired_first_input_delta": statistics(319.39, 30)}, "exceeds 50"),
            ({"actual_automatic_menu": [False] * 30}, "automatic direct menu"),
            ({"system_metadata_observations": []}, "observed cache differs"),
        ]:
            path.write_text(json.dumps(dict(original, **changes)))
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                validator.check_entry_batches(self.evidence, self.root, profile, self.commit, self.exe_hash, self.conpty)

    def test_ci_record_must_match_the_downloaded_run(self):
        run_id=self.evidence["ci"]["run_id"]
        validator.verify(self.evidence_path,self.package,self.commit,self.beta6_package,run_id)
        with self.assertRaisesRegex(ValueError,"different CI run"):
            validator.verify(self.evidence_path,self.package,self.commit,self.beta6_package,run_id+1)

    def test_explicit_user_waiver_does_not_waive_terminal_or_install(self):
        manual = self.evidence["manual_acceptance"]
        manual["user_trials"] = []
        manual["owner_acceptance"] = {"executable_sha256": self.exe_hash,
                                      "tasks": dict.fromkeys(validator.USER_TASKS, True)}
        manual["user_trial_waiver"] = {"status": "waived_by_user", "version": validator.VERSION,
                                      "executed": False, "reason": "User explicitly skips external trials for this version."}
        self.save_evidence()
        if validator.VERSION not in validator.USER_TRIAL_WAIVERS:
            with self.assertRaisesRegex(ValueError, "No user trial waiver"):
                validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
            return
        validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        manual["windows_terminal"]["ime"] = False
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "incomplete manual acceptance"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_waiver_cannot_claim_pass_or_execution(self):
        manual = self.evidence["manual_acceptance"]
        manual["user_trials"] = []
        manual["user_trial_waiver"] = {"status": "passed", "version": validator.VERSION, "executed": False, "reason": "skipped"}
        self.save_evidence()
        reason = "explicitly record" if validator.VERSION in validator.USER_TRIAL_WAIVERS else "No user trial waiver"
        with self.assertRaisesRegex(ValueError, reason):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    @unittest.skipUnless(validator.V1_GATES, "1.0 uses raw nested probe reports")
    def test_nested_probe_rejects_incomplete_or_inconsistent_evidence(self):
        profile, variant = "ps7-2.4.5", "osc_without_descriptions"
        path = self.root / self.evidence["nested_compatibility_reports"][profile][variant]
        raw = path.read_text(encoding="utf-8")
        for field, bad in (
            ("correctness_status", "passed"), ("probe_source_commit", "0" * 40),
            ("descriptions", True), ("samples_per_cache_mode", 29), ("actual_transports.0", "pipe"),
            ("samples_per_cache_mode", 10001), ("scenarios.0.cache_miss.first_query.samples", []),
            ("scenarios.0.cache_hit.first_dynamic_query.median", 7), ("overall.first_query.p95", 14),
            ("overall.first_dynamic_query.samples.0", 22), ("overall.input_echo.samples.2", 3),
            ("overall.complete_dynamic_menu.median", 9), ("target.reasons", []),
            ("scenarios.1.name", "cargo"), ("scenarios.0.cache.pairs.1.rewritten_on_hit", True),
            ("scenarios.0.cache.pairs.1.hit_transport.0", "pipe"),
            ("scenarios.0.cache_hit.shell_versions.1", "5.1"), ("scenarios.0.cache_hit.psreadline_versions.0", "2.0.0"),
            ("scenarios.0.cache_miss.actual_host_mode.2", "direct"),
            ("scenarios.0.cache_miss.editors.0.conpty.mode", "system"),
            ("scenarios.0.cache_hit.hot_preparation_status", []), ("scenarios.0.cache_hit.missing.input_echo", 1),
            ("scenarios.0.cache_hit.observations", []), ("scenarios.0.cache_hit.observations.0.navigation", None),
            ("scenarios.0.cache_hit.observations.1.dynamic_complete_menu", None),
            ("scenarios.0.cache_miss.first_candidate_menu.samples.2", 32.0),
            ("scenarios.0.cache_miss.transport_eligible_complete_candidate_menu.samples.2", 1.0),
            ("scenarios.0.cache_miss.navigation.p95", 2.0), ("scenarios.0.acceptance.cache_hit.status", "passed"),
            ("target.hot_menu.samples.1", 17.0), ("target.complete_dynamic_menu_p95_ms", 19.0),
            ("target.limits.hot_menu_p95_ms", 40.0), ("target.status", "passed"),
        ):
            with self.subTest(field=field):
                report = json.loads(raw)
                owner = report
                parts = [int(k) if k.isdigit() else k for k in field.split(".")]
                for key in parts[:-1]:
                    owner = owner[key]
                owner[parts[-1]] = bad
                path.write_text(json.dumps(report), encoding="utf-8")
                with self.assertRaises(ValueError):
                    validator.check_nested(path, self.exe_hash, profile, variant)

    def test_nested_32_ms_is_reported_without_failing_direct_gate(self):
        validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        del self.evidence["nested_compatibility_reports"]["ps7-2.4.5"]["osc_without_descriptions"]
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "nested compatibility variants incomplete"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_profile_or_source_change_invalidates_reports(self):
        path = self.root / self.evidence["hot_reports"]["ps7-2.4.5"]["pipe_with_descriptions"]
        report = json.loads(path.read_text(encoding="utf-8"))
        report["profile_sha256"] = "A" * 64
        path.write_text(json.dumps(report), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "environment changed"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        report["profile_sha256"] = "D" * 64
        report["source_commit"] = "b" * 40
        path.write_text(json.dumps(report), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "source commit mismatch"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_false_plain_menu_and_adapter_only_startup_are_rejected(self):
        path = self.root / self.evidence["comparison_reports"]["ps7-2.4.5"]
        report = json.loads(path.read_text(encoding="utf-8"))
        report["modes"]["plain"]["hot"]["git"]["cache_hit"]["menu"] = statistics(10.0, 300)
        path.write_text(json.dumps(report), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "not applicable"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        path = self.root / self.evidence["startup_reports"]["ps7-2.4.5"]
        report = json.loads(path.read_text(encoding="utf-8"))
        report["measurement"] = "adapter_only"
        path.write_text(json.dumps(report), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "complete product"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_disabled_direct_menu_and_unsuccessful_ci_reject_release(self):
        path = self.root / self.evidence["hot_reports"]["ps7-2.4.5"]["pipe_with_descriptions"]
        report = json.loads(path.read_text(encoding="utf-8"))
        report["scenarios"][0]["cache_hit"]["automatic_menu"][0] = False
        path.write_text(json.dumps(report), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "automatic direct menu unavailable"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        self.evidence["ci"]["status"] = "failure"
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "successful frozen main CI"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_slow_startup_and_missing_variant_block_release(self):
        startup_path = self.root / self.evidence["startup_reports"]["ps7-2.4.5"]
        startup = json.loads(startup_path.read_text(encoding="utf-8"))
        startup["paired_first_input_delta"] = statistics(50.1, 30)
        startup["candidate_first_input"] = statistics(150.1, 30)
        startup_path.write_text(json.dumps(startup), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "exceeds 50"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        startup["paired_first_input_delta"] = statistics(10.0, 30)
        startup["candidate_first_input"] = statistics(110.0, 30)
        startup_path.write_text(json.dumps(startup), encoding="utf-8")
        del self.evidence["hot_reports"]["ps7-2.4.5"]["pipe_with_descriptions"]
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "variants incomplete"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_package_or_report_hash_mismatch_blocks_release(self):
        self.evidence["executable_sha256"] = "B" * 64
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "EXE SHA-256 mismatch"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        self.evidence["executable_sha256"] = self.exe_hash
        self.evidence["package_sha256"] = "B" * 64
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "package SHA-256 mismatch"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_startup_summary_cannot_hide_slow_product_or_missing_first_key(self):
        path = self.root / self.evidence["startup_reports"]["ps7-2.4.5"]
        report = json.loads(path.read_text(encoding="utf-8"))
        report["candidate_first_input"] = statistics(300.0, 30)
        path.write_text(json.dumps(report), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "delta disagrees"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        report["candidate_first_input"] = statistics(110.0, 30)
        report["first_key_echo"]["samples"].pop()
        path.write_text(json.dumps(report), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "expected 30 samples"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_profile_entry_cannot_replace_direct_entry_samples(self):
        path = self.root / self.evidence["startup_reports"]["ps7-2.4.5"]
        report = json.loads(path.read_text(encoding="utf-8"))
        report["actual_entry"] = "isolated_automatic_profile"
        path.write_text(json.dumps(report), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "cannot substitute for direct startup"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_startup_requires_alternation_and_enabled_menu(self):
        path = self.root / self.evidence["startup_reports"]["ps7-2.4.5"]
        report = json.loads(path.read_text(encoding="utf-8"))
        report["startup_orders"][1] = ["plain", "candidate"]
        path.write_text(json.dumps(report), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "not alternating"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        report["startup_orders"][1] = ["candidate", "plain"]
        report["actual_automatic_menu"][0] = False
        path.write_text(json.dumps(report), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "menu unavailable"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    @unittest.skipUnless(validator.V1_GATES, "New 1.0 performance limits")
    def test_slow_or_missing_navigation_and_first_candidate_block_release(self):
        profile, variant = "ps7-2.4.5", "pipe_with_descriptions"
        path = self.root / self.evidence["hot_reports"][profile][variant]
        original = path.read_text()
        for stage, value in (("first_candidate_menu", 8.01), ("navigation", 8.01), ("navigation", -1), ("navigation", None)):
            report = json.loads(original)
            report["scenarios"][0]["cache_hit"][stage] = statistics(value, 300) if value is not None else None
            path.write_text(json.dumps(report))
            with self.subTest(stage=stage, value=value), self.assertRaisesRegex(ValueError, stage):
                validator.check_hot(path, self.exe_hash, profile, variant)

    @unittest.skipUnless(validator.V1_GATES, "New 1.0 performance limits")
    def test_one_idle_session_at_limit_fails_with_consistent_raw_counters(self):
        path = self.root / self.evidence["resource_reports"]["ps7-2.4.5"]
        report = json.loads(path.read_text())
        session = next(row for row in report["sessions"] if row["mode"] == "candidate")
        raw_path = self.root / session["raw_report"]
        raw = json.loads(raw_path.read_text())
        for second, sample in enumerate(raw["samples"]):
            sample["processes"][0]["cpu_seconds"] = second * .005
        raw["deltas"][0]["cpu_percent_one_core"] = .5
        raw_path.write_text(json.dumps(raw))
        session.update(raw_sha256=validator.sha256_file(raw_path), summary=validator._resources.summarize(raw))
        path.write_text(json.dumps(report))
        with self.assertRaisesRegex(ValueError, "idle CPU"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_slow_hot_group_blocks_release(self):
        hot_path = self.root / self.evidence["hot_reports"]["ps7-2.4.5"]["pipe_with_descriptions"]
        hot = json.loads(hot_path.read_text(encoding="utf-8"))
        hot["scenarios"][0]["acceptance"]["cache_hit"]["statistics"] = statistics(20.1, 300)
        hot_path.write_text(json.dumps(hot), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "exceeds 20"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_unlisted_package_file_blocks_release(self):
        with zipfile.ZipFile(self.package, "a") as archive:
            archive.writestr("unexpected.txt", "extra")
        self.evidence["package_sha256"] = validator.sha256_file(self.package)
        self.evidence["ci"]["package_sha256"] = self.evidence["package_sha256"]
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "manifest file list mismatch"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_missing_manual_task_blocks_release(self):
        self.evidence["manual_acceptance"]["user_trials"][0]["tasks"]["exit_restore"] = False
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "incomplete tasks"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    @unittest.skipUnless(validator.REQUIRE_FULL_MATRIX, "Historical terminal policy")
    def test_resize_and_each_host_require_final_package_manual_results(self):
        matrix = self.evidence["manual_acceptance"]["windows_terminal_matrix"]
        for profile in validator.PROFILES:
            for mode in ("direct", "nested"):
                matrix[profile][mode]["live_resize"] = False
                self.save_evidence()
                with self.assertRaisesRegex(ValueError, "incomplete manual resize"):
                    validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
                matrix[profile][mode]["live_resize"] = True
        self.evidence["manual_acceptance"]["package_sha256"] = "F" * 64
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "another package"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    @unittest.skipUnless(validator.REQUIRE_FULL_MATRIX, "Historical terminal policy")
    def test_rgb_pass_cannot_replace_all_history_attribute_restoration(self):
        matrix = self.evidence["manual_acceptance"]["windows_terminal_matrix"]
        for profile in validator.PROFILES:
            for mode in ("direct", "nested"):
                tasks = matrix[profile][mode]
                self.assertTrue(tasks["history_rgb"])
                self.assertTrue(tasks["live_resize"])
                for result in (None, False, "not_executed"):
                    with self.subTest(profile=profile, mode=mode, result=result):
                        if result is None:
                            tasks.pop("history_attributes")
                        else:
                            tasks["history_attributes"] = result
                        self.save_evidence()
                        with self.assertRaisesRegex(ValueError, "incomplete manual resize"):
                            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
                        tasks["history_attributes"] = True

    @unittest.skipUnless(validator.REQUIRE_FULL_MATRIX, "Historical terminal policy")
    def test_vscode_compatibility_is_independent_of_terminal_acceptance(self):
        self.evidence["manual_acceptance"]["vscode_ps7_direct"]["tasks"]["ctrl_c"] = False
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "VS Code PS7 direct acceptance"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_manual_acceptance_from_another_exe_blocks_release(self):
        self.evidence["manual_acceptance"]["user_trials"][0]["executable_sha256"] = "C" * 64
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "wrong EXE"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_external_manifest_must_match_packaged_bytes(self):
        self.external_manifest.write_text('{"version":"changed"}', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "manifests differ"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_report_paths_reject_windows_and_parent_traversal(self):
        self.evidence["startup_reports"]["ps7-2.4.5"] = "..\\outside.json"
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "safe relative"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        self.evidence["startup_reports"]["ps7-2.4.5"] = "../outside.json"
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "safe relative"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_missing_or_mismatched_comparison_blocks_release(self):
        del self.evidence["comparison_reports"]["ps7-2.4.5"]
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "comparison profile matrix incomplete"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        self.evidence["comparison_reports"]["ps7-2.4.5"] = "comparison-ps7-2.4.5.json"
        comparison_path = self.root / self.evidence["comparison_reports"]["ps7-2.4.5"]
        comparison = json.loads(comparison_path.read_text(encoding="utf-8"))
        comparison["modes"]["beta6"]["sha256"] = "C" * 64
        comparison_path.write_text(json.dumps(comparison), encoding="utf-8")
        self.save_evidence()
        with self.assertRaisesRegex(ValueError, "binary hash mismatch"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_public_beta6_bytes_must_match_recorded_release(self):
        with zipfile.ZipFile(self.beta6_package, "w") as archive:
            archive.writestr("blueberry.exe", b"MZ altered beta.6")
        with self.assertRaisesRegex(ValueError, "public beta.6 EXE hash mismatch"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_missing_comparison_samples_or_false_transport_blocks_release(self):
        comparison_path = self.root / self.evidence["comparison_reports"]["ps7-2.4.5"]
        comparison = json.loads(comparison_path.read_text(encoding="utf-8"))
        comparison["modes"]["plain"]["hot"]["git"]["cache_hit"]["input_echo"]["samples"].pop()
        comparison_path.write_text(json.dumps(comparison), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "expected 300 samples"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        comparison["modes"]["plain"]["hot"]["git"]["cache_hit"] = {"input_echo": statistics(10.0, 300), "menu": None, "cache_capability": "not_applicable"}
        comparison["modes"]["inshellisense"]["transport"] = "pipe"
        comparison_path.write_text(json.dumps(comparison), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "incorrect transport label"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        comparison["modes"]["inshellisense"]["transport"] = "not_applicable"
        comparison["modes"]["candidate"]["transport_degraded"] = True
        comparison_path.write_text(json.dumps(comparison), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "transport degraded"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)

    def test_comparator_without_candidates_retains_timeouts_not_fake_latencies(self):
        path = self.root / self.evidence["comparison_reports"]["ps7-2.4.5"]
        comparison = json.loads(path.read_text(encoding="utf-8"))
        comparison["schema"] = 3
        comparison.update(formal=True, passed=True)
        measurement = comparison["modes"]["inshellisense"]["hot"]["root"]["cache_miss"]
        measurement.update(menu=None, cache_capability="not_applicable", menu_status="not_observed_in_capability_probe", capability_probes=[])
        for index in range(3):
            line = f"ssbeta-root-{index}"
            raw = {"passed": False, "program_sha256": "B" * 64,
                   "actual_shell": {"shell": "7.6.0", "psreadline": "2.4.5"},
                   "queries": [{"line": line, "expected": line, "failed": True, "menu": None,
                                "elapsed_ms": 20001, "input_echo": 12.0, "observations": [{"ms": 12.0, "screen": line}]}]}
            raw_path = self.root / f"capability-{index}.json"
            raw_path.write_text(json.dumps(raw), encoding="utf-8")
            measurement["capability_probes"].append({"report": raw_path.name, "sha256": validator.sha256_file(raw_path), "line": line, "expected": line})
        path.write_text(json.dumps(comparison), encoding="utf-8")
        validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        bundled = self.root / 'capability-evidence.zip'
        validator.bundle(self.evidence_path, bundled)
        with zipfile.ZipFile(bundled) as archive:
            self.assertTrue(all(f'capability-{index}.json' in archive.namelist() for index in range(3)))
        comparison["modes"]["candidate"]["hot"]["root"]["cache_miss"] = measurement
        path.write_text(json.dumps(comparison), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "product menu samples cannot be waived"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)
        comparison["modes"]["candidate"]["hot"]["root"]["cache_miss"] = {"input_echo": statistics(10.0, 300), "menu": statistics(10.0, 300), "cache_capability": "supported"}
        path.write_text(json.dumps(comparison), encoding="utf-8")
        raw_path.write_text("{}", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "capability evidence hash mismatch"):
            validator.verify(self.evidence_path, self.package, self.commit, self.beta6_package)


if __name__ == "__main__":
    unittest.main()
