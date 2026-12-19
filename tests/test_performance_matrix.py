"""Exercise the actual matrix runner with deterministic fake probe reports."""
import json
import shutil
import subprocess
import tempfile
import unittest
import sys
from pathlib import Path

SHELL = shutil.which('pwsh')
ROOT = Path(__file__).resolve().parents[1]


@unittest.skipUnless(SHELL, 'PowerShell 7 is required')
class MatrixTests(unittest.TestCase):
    def test_formal_fixture_rejects_project_ancestor_before_launch(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'Cargo.toml').write_text('[workspace]\n', encoding='utf-8')
            output = root / 'nested' / 'results'
            command = [SHELL, '-NoProfile', '-File', str(ROOT / 'scripts/run-editor-matrix.ps1'),
                       '-Executable', SHELL, '-Probe', SHELL, '-Original200', SHELL,
                       '-Original245', SHELL, '-OutputDirectory', str(output),
                       '-Shell7', SHELL, '-Formal', '-Samples', '300', '-StartupPairs', '30',
                       '-ExpectedExecutableSha256', 'A'*64, '-ExpectedProbeSha256', 'A'*64]
            result = subprocess.run(command, capture_output=True, timeout=30)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('neutral directory outside project ancestors', result.stderr.decode('utf-8', errors='replace'))
            self.assertFalse(output.exists())

    def run_matrix(self, continue_on_failure=True, corrupt='', native_json=False):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            probe = root / 'probe.ps1'
            probe.write_text('''
$hash='A'*64
if($args[0] -eq 'doctor') {
    @{build=@{dirty=$false;commit=('C'*40);private_editors=@{patch='test';files=@(@{version='2.0.0';path='Microsoft.PowerShell.PSReadLine2.dll';sha256=$hash},@{version='2.4.5';path='Microsoft.PowerShell.PSReadLine.dll';sha256=$hash})};conpty=@{sha256=$hash}}}|ConvertTo-Json -Depth 10
    exit 0
}
$output=$args[[Array]::IndexOf($args,'--output')+1]
$count=2
$stats=@{samples=@(60,60);median=60;p95=60}
$report=@{probe_conpty=@{mode='pinned';sha256=$hash};product_conpty=@{sha256=$hash}}
$report.executable_sha256=(Get-FileHash $PSCommandPath).Hash
$report.source_commit='C'*40
$version=if($env:BLUEBERRY_TEST_PSREADLINE_MODULE -like '*200*') {'2.0.0'} else {'2.4.5'}
$shellVersion=if($output -like '*ps7-245*') {'7.6.0'} else {'5.1.0'}
$editor=@{mode='editor_hooks_v1';dll_sha256=$hash;patch='test';fallback_reason=$null}
if($args[0] -eq 'product-probe') {
    $module=$env:BLUEBERRY_TEST_PSREADLINE_MODULE
    $dll=Join-Path (Split-Path $module) 'Microsoft.PowerShell.PSReadLine.dll'
    if($module -like '*200*') {$dll=Join-Path (Split-Path $module) 'Microsoft.PowerShell.PSReadLine2.dll'}
    $actual=(Get-FileHash $dll).Hash
    $report.plain_editors=@(@{dll_sha256=$actual},@{dll_sha256=$actual})
    $report.editor_eligible=$true
    $report.paired_first_input_delta=$stats
    $report.editors=@($editor,$editor)
    $report.psreadline_versions=@($version,$version)
    $report.shell_versions=@($shellVersion,$shellVersion)
} else {
    $report.transport_degraded=$false
    $report.candidate_stage_schema=2
    $session=@{editors=@($editor);psreadline_versions=@($version);shell_versions=@($shellVersion);input_echo=@{samples=@(1,1);median=1;p95=1};first_menu=@{samples=@(2,2);median=2;p95=2};first_candidate_menu=@{samples=@(2,2);median=2;p95=2};complete_candidate_menu=$stats}
    $session.navigation=@{samples=@(8,8);median=8;p95=8}
    $report.scenarios=@(foreach($name in @('root','git','cargo','js','path','fuzzy')) {
        @{name=$name;cache_miss=$session;cache_hit=$session;acceptance=@{cache_miss=@{observed_samples=2;expected_samples=2;statistics=$stats;status='failed'};cache_hit=@{observed_samples=2;expected_samples=2;statistics=$stats;status='failed'}}}
    })
}
CORRUPTION
$report|ConvertTo-Json -Depth 20|Set-Content -LiteralPath $output -Encoding utf8
'''.replace('CORRUPTION', corrupt), encoding='utf-8')
            modules = []
            for version, dll in [('200', 'Microsoft.PowerShell.PSReadLine2.dll'), ('245', 'Microsoft.PowerShell.PSReadLine.dll')]:
                directory = root / version
                directory.mkdir()
                (directory / dll).write_bytes(b'original')
                module = directory / 'PSReadLine.psd1'
                module.write_text('@{}')
                modules.append(module)
            runner = ROOT / 'scripts/run-editor-matrix.ps1'
            if native_json:
                identity = dict(build=dict(dirty=False, commit='C'*40,
                    private_editors=dict(patch='test', files=[dict(version=version, path=dll, sha256='A'*64)
                        for version, dll in [('2.0.0', 'Microsoft.PowerShell.PSReadLine2.dll'),
                                             ('2.4.5', 'Microsoft.PowerShell.PSReadLine.dll')]]),
                    conpty=dict(sha256='A'*64)), help_cache=[dict(error='错误："oops" 🚀')])
                code = 'import sys;sys.stdout.buffer.write(' + repr(json.dumps(identity, ensure_ascii=False)) + '.encode("utf-8"))'
                source = probe.read_text(encoding='utf-8')
                line = next(line for line in source.splitlines() if '|ConvertTo-Json -Depth 10' in line)
                source = source.replace(line, "    & '" + sys.executable.replace("'", "''") + "' -c '" + code.replace("'", "''") + "'")
                probe.write_text(source, encoding='utf-8')
                launcher = root / 'gbk-coordinator.ps1'
                launcher.write_text("[Console]::OutputEncoding=[Text.Encoding]::GetEncoding(936)\ntry { & '" +
                    str(runner).replace("'", "''") + "' @args } finally { if ([Console]::OutputEncoding.CodePage -ne 936) { throw 'Caller encoding changed' } }\n", encoding='utf-8')
                runner = launcher
            output = root / 'results'
            command = [SHELL, '-NoProfile', '-File', str(runner),
                       '-Executable', str(probe), '-Probe', str(probe), '-Original200', str(modules[0]),
                       '-Original245', str(modules[1]), '-OutputDirectory', str(output),
                       '-Shell7', 'unused', '-Shell51', 'unused', '-Samples', '2', '-StartupPairs', '2']
            if continue_on_failure:
                command.append('-ContinueOnGateFailure')
            result = subprocess.run(command, capture_output=True, timeout=60)
            self.assertNotEqual(result.returncode, 0)
            self.assertTrue((output / 'matrix.json').exists(), result.stderr.decode('utf-8', errors='replace'))
            return json.loads((output / 'matrix.json').read_text(encoding='utf-8-sig'))

    def test_slow_measurements_complete_all_groups_without_passing(self):
        result = self.run_matrix()
        self.assertTrue(result['measurement_complete'])
        self.assertFalse(result['automated_performance_passed'])
        self.assertEqual(len(result['results']), 9)
        self.assertEqual(len(result['gate_errors']), 75)

    def test_native_utf8_doctor_is_decoded_in_gbk_coordinator(self):
        result = self.run_matrix(native_json=True)
        self.assertTrue(result['measurement_complete'])
        self.assertEqual(len(result['results']), 9)

    def test_default_stops_after_first_threshold_failure(self):
        result = self.run_matrix(False)
        self.assertFalse(result['measurement_complete'])
        self.assertEqual(len(result['results']), 1)

    def test_invalid_identity_counts_and_statistics_are_fatal(self):
        for corrupt in ["$report.probe_conpty.sha256='B'*64",
                        "$report.executable_sha256='B'*64", "$report.source_commit='D'*40",
                        "$stats.samples=@(60)", "$stats.median=1", "$stats.p95=[double]::NaN"]:
            with self.subTest(corrupt=corrupt):
                result = self.run_matrix(corrupt=corrupt)
                self.assertFalse(result['measurement_complete'])
                self.assertEqual(len(result['results']), 1)

    def test_wrong_hot_editor_is_not_a_valid_slow_sample(self):
        result = self.run_matrix(corrupt="if($args[0] -eq 'beta-probe') { $editor.dll_sha256='B'*64 }")
        self.assertFalse(result['measurement_complete'])
        self.assertEqual(len(result['results']), 2)
        self.assertIn('editor identity mismatch', result['gate_error'])

    def test_invalid_hot_latency_and_status_stop_collection(self):
        for corrupt, message in [
            ("$stats.samples=@(-1,-1); $stats.median=-1; $stats.p95=-1", 'negative hot latency'),
            ("$report.scenarios[0].acceptance.cache_miss.status='passed'", 'inconsistent acceptance status'),
        ]:
            with self.subTest(corrupt=corrupt):
                result = self.run_matrix(corrupt="if($args[0] -eq 'beta-probe') { " + corrupt + " }")
                self.assertFalse(result['measurement_complete'])
                self.assertEqual(len(result['results']), 2)
                self.assertIn(message, result['gate_error'])

    def test_fast_first_candidate_cannot_replace_complete_timing(self):
        result = self.run_matrix(corrupt="if($args[0] -eq 'beta-probe') { $session.complete_candidate_menu=@{samples=@(70,70);median=70;p95=70} }")
        self.assertFalse(result['measurement_complete'])
        self.assertIn('gate is not based on complete candidates', result['gate_error'])

    def test_slow_first_candidate_or_navigation_retains_every_group(self):
        for stage in ('first_candidate_menu', 'navigation'):
            with self.subTest(stage=stage):
                result = self.run_matrix(corrupt="if($args[0] -eq 'beta-probe') { "
                    "$stats.samples=@(20,20); $stats.p95=20; $stats.median=20; "
                    f"$session.{stage}=@{{samples=@(8,8.02);median=8.01;p95=8.02}} }}")
                self.assertTrue(result['measurement_complete'])
                self.assertFalse(result['automated_performance_passed'])
                self.assertEqual(len(result['results']), 9)
                self.assertEqual(sum(stage + ' P95 exceeds 8 ms' in e for e in result['gate_errors']), 72)

    def test_old_navigation_schema_is_rejected(self):
        result = self.run_matrix(corrupt="if($args[0] -eq 'beta-probe') { $report.candidate_stage_schema=1 }")
        self.assertFalse(result['measurement_complete'])
        self.assertIn('requires schema 2', result['gate_error'])

    def test_missing_and_negative_navigation_are_not_timing_failures(self):
        for change, expected in [("$session.Remove('navigation')", 'navigation sample count'),
                                 ("$session.navigation=@{samples=@(-1,1);median=0;p95=1}", 'negative navigation')]:
            with self.subTest(change=change):
                result = self.run_matrix(corrupt="if($args[0] -eq 'beta-probe') { " + change + " }")
                self.assertFalse(result['measurement_complete'])
                self.assertIn(expected, result['gate_error'])


if __name__ == '__main__':
    unittest.main()
