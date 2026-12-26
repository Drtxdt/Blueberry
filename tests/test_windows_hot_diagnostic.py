"""Public, synthetic observations for the short Windows CI diagnostic."""
import json
from pathlib import Path
import runpy
import unittest

SCRIPT = runpy.run_path(str(Path(__file__).resolve().parents[1] / "scripts/diagnose-windows-hot.py"))
EXE = "A" * 64
COMMIT = "b" * 40
DLL = "c" * 64
PATCH = "fixture"


def series(n, value):
    return dict(median=value, p95=value, samples=[value] * n)


def measurement():
    n = SCRIPT["COUNT"]
    clock = {key: index + 1 for index, key in enumerate(SCRIPT["STAGES"])}
    return dict(shell_versions=["5.1.1"] * 3, psreadline_versions=["2.0.0"] * 3,
                editors=[dict(mode="editor_hooks_v1", patch=PATCH, fallback_reason=None,
                              dll_sha256=DLL) for _ in range(3)],
                observations=[clock.copy() for _ in range(n)],
                **{key: series(n, value) for key, value in clock.items()})


def summarize(report):
    return SCRIPT["summarize"](report, EXE, COMMIT, "ps51-2.0.0")


class Diagnostic(unittest.TestCase):
    def setUp(self):
        conpty = dict(mode="pinned", package="test", version="1.0", sha256="d" * 64, files={})
        self.report = dict(build="release", platform="windows", arch="x86_64", shell="powershell.exe",
                           source_commit=COMMIT, probe_source_commit=COMMIT, source_dirty=False,
                           probe_source_dirty=False, probe_executable_sha256=EXE, executable_sha256=EXE,
                           transport="pipe", host_mode="direct", transport_degraded=False,
                           descriptions=False, trace="disabled", no_history=True, candidate_stage_schema=2,
                           acceptance_sample_count_ok=False, samples_per_cache_mode=30, queries_per_session=10,
                           probe_conpty=conpty, product_conpty=conpty, machine_id="PRIVATE_SENTINEL",
                           private_editors=dict(patch=PATCH, files=[dict(version="2.0.0", sha256=DLL,
                                                path="Microsoft.PowerShell.PSReadLine2.dll")]),
                           scenarios=[dict(name=k, cache_hit=measurement(), cache_miss=measurement(),
                                           same_pwsh_baseline=dict(input_echo_control=series(10, 11)))
                                      for k in SCRIPT["REVIEW"]["SCENARIOS"]])
        self.first = self.report["scenarios"][0]["cache_miss"]

    def test_short_run_preserves_outliers_without_promoting_results(self):
        self.first["observations"][-1]["navigation"] = 100
        self.first["navigation"]["samples"][-1] = 100
        out = summarize(self.report)
        self.assertTrue(out["diagnostic_only"])
        self.assertNotIn("passed", out)
        self.assertNotIn("PRIVATE_SENTINEL", json.dumps(out))
        self.assertEqual(len(out["observations"]), 12)
        self.assertEqual(max(max(g["navigation"]["samples"]) for g in out["observations"].values()), 100)
        self.assertEqual(sum(map(len, out["native_echo_controls"].values())), 60)

    def test_wrong_editor_blocks_collection(self):
        self.first["editors"][0]["dll_sha256"] = EXE
        with self.assertRaises(ValueError):
            summarize(self.report)

    def test_uses_requested_description_setting_without_changing_ci_default(self):
        self.report["descriptions"] = True
        with self.assertRaisesRegex(ValueError, "observation mode"):
            summarize(self.report)
        out = SCRIPT["summarize"](self.report, EXE, COMMIT, "ps51-2.0.0", descriptions=True)
        self.assertIs(out["descriptions"], True)
        with self.assertRaisesRegex(ValueError, "description setting"):
            SCRIPT["description_mode"]("2.4.5", 0)

    def test_wrong_mode_blocks_collection(self):
        for attr, value in (("trace", "enabled_diagnostic"), ("probe_source_dirty", True),
                            ("transport_degraded", True), ("source_commit", "a" * 40)):
            with self.subTest(attr=attr), self.assertRaises(ValueError):
                summarize(dict(self.report, **{attr: value}))

    def test_reject_mismatched_clock_or_control_count(self):
        self.first["observations"][0]["input_echo"] = 0
        with self.assertRaises(ValueError):
            summarize(self.report)
        self.first["observations"][0]["input_echo"] = 1
        self.report["scenarios"][0]["same_pwsh_baseline"]["input_echo_control"]["samples"].pop()
        with self.assertRaises(ValueError):
            summarize(self.report)


if __name__ == "__main__":
    unittest.main()
