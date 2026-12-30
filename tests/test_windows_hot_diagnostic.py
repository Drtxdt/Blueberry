"""Public, synthetic observations for the short Windows CI diagnostic."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

SCRIPT = runpy.run_path(str(Path(__file__).resolve().parents[1] / "scripts/diagnose-windows-hot.py"))
PILOT = runpy.run_path(str(Path(__file__).resolve().parents[1] / "scripts/review-windows-pilot.py"))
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
                first_query=dict(unit="ms", **series(3, 12)),
                hot_preparation_wait=dict(unit="ms", **series(3, 30)),
                hot_preparation_status=[dict(path="PRIVATE_SETUP")] * 3,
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

    def test_first_hot_queries_follow_initial_queries_and_keep_their_clocks(self):
        self.first["first_query"].update(median=12, p95=20, samples=[12, 20, 10])
        self.first["hot_preparation_wait"].update(median=30, p95=45, samples=[15, 30, 45])
        self.first["observations"][10]["input_echo"] = 0.5
        self.first["input_echo"]["samples"][10] = 0.5
        result = summarize(self.report)
        label = self.report["scenarios"][0]["name"] + "/cache_miss"
        starts = result["session_starts"][label]
        self.assertEqual([s["first_hot_ordinal"] for s in starts], [1, 11, 21])
        self.assertEqual([s["initial_complete_menu_ms"] for s in starts], [12, 20, 10])
        self.assertEqual([s["preparation_wait_ms"] for s in starts], [15, 30, 45])
        self.assertEqual([s["first_hot_after_echo_ms"] for s in starts], [2, 2.5, 2])
        self.assertEqual(sum(s["hot_count"] for s in starts), 30)
        self.assertEqual(len(result["observations"][label]["input_echo"]["samples"]), 30)
        self.assertNotIn("PRIVATE_SETUP", json.dumps(result))

    def test_session_clocks_require_one_nonnegative_ms_sample_per_session(self):
        for field in ("first_query", "hot_preparation_wait"):
            original = self.first[field]
            for bad in (dict(unit="ms", **series(2, 2)), dict(unit="ms", **series(3, -1)),
                        dict(unit="seconds", **series(3, 1))):
                with self.subTest(field=field, invalid=bad), self.assertRaises(ValueError):
                    self.first[field] = bad
                    summarize(self.report)
            self.first[field] = original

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

    def test_pilot_binds_the_six_reports_and_preserves_startup_order(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            self.make_pilot(root)
            result = self.review_pilot(root)
            self.assertIs(result["diagnostic_only"], True)
            self.assertNotIn("PRIVATE_SENTINEL", json.dumps(result))
            self.assertNotIn("profile_sha256", json.dumps(result))
            self.assertEqual(len(result["inputs"]), 6)
            nav = result["navigation"]["combined"]
            self.assertEqual([nav["first"]["n"], nav["later"]["n"]], [72, 648])
            for group in result["startup"].values():
                self.assertEqual(group["pairs"], 10)
                self.assertEqual(group["over_50"], 5)
                self.assertEqual(group["median_ms"], 20)
                self.assertEqual(group["plain_earlier"]["input_ms"], 60)
                self.assertEqual(group["candidate_earlier"]["input_ms"], -20)
                self.assertEqual(group["plain_earlier"]["after_prompt_ms"], 10)

    def test_pilot_rejects_wrong_build_and_mixed_inputs(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            self.make_pilot(root)
            with self.assertRaisesRegex(ValueError, "Different pilot build"):
                self.review_pilot(root, commit="f" * 40)
            with self.assertRaisesRegex(ValueError, "different executable"):
                self.review_pilot(root, digest="e" * 64)
            for name, key, bad in [
                ("off", "source_commit", "a" * 40),
                ("on", "descriptions", False),
                ("warm-profile", "probe_source_commit", "a" * 40),
                ("cold-direct", "probe_executable_sha256", "b" * 64),
                ("warm-direct", "machine_id", "other"),
                ("cold-profile", "profile_sha256", "0" * 64),
                ("cold-profile", "local_cache_state", "warm"),
                ("warm-direct", "actual_entry", "isolated_automatic_profile"),
                ("cold-direct", "startup_orders", [["candidate", "plain"], ["plain", "candidate"]] * 5),
                ("warm-profile", "plain_editors", []),
                ("cold-profile", "editors", [dict(dll_sha256="0" * 64)] * 10),
                ("warm-profile", "paired_first_input_delta", self.clocks(-20, 60)),
                ("cold-profile", "candidate_first_prompt", self.clocks(200, 70)),
            ]:
                path = root / (name + ".json")
                original = path.read_bytes()
                with self.subTest(name=name, key=key):
                    report = json.loads(original)
                    report[key] = bad
                    path.write_text(json.dumps(report), encoding="utf-8")
                    with self.assertRaises(ValueError):
                        self.review_pilot(root)
                path.write_bytes(original)

    @staticmethod
    def clocks(a, b):
        return dict(unit="ms", median=(a + b) / 2, p95=max(a, b), samples=[a, b] * 5)

    @staticmethod
    def review_pilot(root, commit=COMMIT, digest=EXE):
        return PILOT["review"](commit, digest, "ps51-2.0.0", root / "off.json", root / "on.json", root)

    def make_pilot(self, root):
        common = dict(self.report, power_policy="test", terminal_columns=120, terminal_rows=30,
                      profile_sha256="e" * 64, probe_build_profile="release")
        for mode in ("off", "on"):
            (root / (mode + ".json")).write_text(json.dumps(dict(common, descriptions=mode == "on")), encoding="utf-8")
        del common["scenarios"]
        del common["descriptions"]
        common["profile_sha256"] = "f" * 64
        for state in ("cold", "warm"):
            for entry, actual in (("direct", "direct_executable"), ("profile", "isolated_automatic_profile")):
                report = dict(common, iterations=10, actual_entry=actual, local_cache_state=state,
                              local_appdata_isolated=True, os_cache_cleared=False, editor_eligible=True,
                              actual_host_modes=["direct"] * 10, actual_transports=["pipe"] * 10,
                              actual_automatic_menu=[True] * 10, shell_versions=["5.1.1"] * 10,
                              psreadline_versions=["2.0.0"] * 10, editors=[self.first["editors"][0]] * 10,
                              plain_editors=[dict(dll_sha256="0" * 64)] * 10,
                              startup_orders=[["plain", "candidate"], ["candidate", "plain"]] * 5,
                              plain_first_prompt=self.clocks(90, 90), candidate_first_prompt=self.clocks(140, 70),
                              plain_first_input=self.clocks(100, 100), candidate_first_input=self.clocks(160, 80),
                              paired_first_input_delta=self.clocks(60, -20))
                (root / f"{state}-{entry}.json").write_text(json.dumps(report), encoding="utf-8")


if __name__ == "__main__":
    unittest.main()
