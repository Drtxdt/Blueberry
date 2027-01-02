"""Public, synthetic observations for the short Windows CI diagnostic."""
import json
from pathlib import Path
import runpy
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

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

    def test_runtime_comparison_only_changes_the_b_child(self):
        environment = SCRIPT["comparison_environment"]
        parent = {"OTHER": "unchanged"}
        self.assertEqual(environment(parent, "B"),
                         dict(parent, DOTNET_TC_CallCountingDelayMs="0"))
        self.assertEqual(parent, {"OTHER": "unchanged"})
        self.assertEqual(environment(parent, "A"), parent)
        with self.assertRaisesRegex(ValueError, "Invalid tiering"):
            environment(parent, "C")
        for name in ("DOTNET_TC_CallCountingDelayMs", "complus_tc_callcountingdelayms",
                     "COMPlus_TieredCompilation", "DOTNET_TieredPGO"):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "inherited"):
                environment({name: "1"}, "B")

    def test_disable_tiering_is_a_distinct_isolated_b_arm(self):
        environment = SCRIPT["comparison_environment"]
        parent = {"OTHER": "unchanged"}
        self.assertEqual(environment(parent, "B", "disabled"),
                         dict(parent, DOTNET_TieredCompilation="0"))
        self.assertEqual(environment(parent, "A", "disabled"), parent)
        self.assertEqual(parent, {"OTHER": "unchanged"})
        with self.assertRaisesRegex(ValueError, "Invalid tiering experiment"):
            environment(parent, "B", "arbitrary")
        for name in ("dotnet_tieredcompilation", "COMPlus_TieredPGO", "DOTNET_TC_CallCountingDelayMs"):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "inherited"):
                environment({name: ""}, "B", "disabled")

    def test_setup_clocks_require_the_same_ten_untraced_queries(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for scenario in self.report["scenarios"]:
                for mode in ("hit", "miss"):
                    group = scenario["cache_" + mode]
                    for i in range(3):
                        pair = root / scenario["name"] / f"pair-{i}"
                        pair.mkdir(parents=True, exist_ok=True)
                        batch = group["observations"][i * 10:i * 10 + 10]
                        setup = [dict(batch[0], complete_candidate_menu=12),
                                 dict(batch[0], input_qpc=900, command="PRIVATE_EDIT")]
                        rows = [dict(sample=k, complete=True, observation=r)
                                for k, r in enumerate(setup + batch, -2)]
                        record = pair / f"observations-{mode}-{i}.jsonl"
                        record.write_text("\n".join(map(json.dumps, rows)), encoding="utf-8")
            clocks = SCRIPT["setup_clocks"](self.report, root)
            self.assertEqual(len(clocks), 12)
            self.assertNotIn("PRIVATE", json.dumps(clocks))
            self.assertNotIn("input_qpc", json.dumps(clocks))
            for group in clocks.values():
                self.assertEqual(len(group), 3)
                self.assertEqual(group[2]["initial"]["complete_candidate_menu"], 12)
                self.assertEqual(group[2]["control"]["complete_candidate_menu"], 4)
            for i, changed in ((-1, {"complete": False}), (0, {"sample": -1}),
                               (0, {"observation": batch[0]}),
                               (1, {"observation": dict(batch[0], input_echo=-1)}),
                               (2, {"observation": dict(batch[0], navigation=90)})):
                altered = rows.copy()
                altered[i] = dict(rows[i], **changed)
                record.write_text("\n".join(map(json.dumps, altered)), encoding="utf-8")
                with self.subTest(i=i), self.assertRaises(ValueError):
                    SCRIPT["setup_clocks"](self.report, root)

    def test_runtime_series_pins_identity_and_omits_private_fields(self):
        compare = SCRIPT["tiering_comparison"]
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            args = SimpleNamespace(profile="ps7-2.4.5", shell=folder / "pwsh.exe",
                                   output=folder / "comparison.json", tiering_comparison="call-counting")
            args.shell.write_bytes(b"pwsh")
            config = folder / "pwsh.runtimeconfig.json"
            settings = {"System.Runtime.TieredCompilation": True}
            config.write_text(json.dumps(dict(runtimeOptions=dict(configProperties=settings))))
            (folder / "evidence/blueberry-beta-metrics-1/data").mkdir(parents=True)
            conditions = []
            report = dict(self.report, parent_path_pathext_sha256="PRIVATE_PATH",
                          power_policy="PRIVATE_POWER", profile_sha256="PRIVATE_PROFILE",
                          terminal_columns=120, terminal_rows=30)

            def observe(opts, *, arm):
                conditions.append(arm)
                result = dict(commit=COMMIT, shell="7.6.11", exe_sha256=EXE,
                              editor_sha256=DLL, conpty_sha256="d" * 64, descriptions=True)
                if len(conditions) == 3:
                    result.update(change)
                return result, report, folder

            with patch.dict(compare.__globals__, _observe=observe, setup_clocks=lambda *_: {}):
                for change in (dict(shell="7.7.0"), dict(editor_sha256="0" * 64),
                               dict(conpty_sha256="e" * 64), dict(commit="PRIVATE_PATH")):
                    conditions.clear()
                    with self.subTest(change=change), self.assertRaises(ValueError):
                        compare(args)
                    self.assertFalse(args.output.exists())
                change = {}
                conditions.clear()
                compare(args)
                self.assertEqual(conditions, list("ABBA"))
                data = json.loads(args.output.read_bytes())
                self.assertTrue(data["diagnostic_only"])
                self.assertEqual([row["arm"] for row in data["runs"]], list("ABBA"))
                self.assertNotIn("PRIVATE", json.dumps(data))
                self.assertNotIn("passed", data)
                with self.assertRaises(ValueError):
                    compare(args)
                self.assertEqual(json.loads(args.output.read_bytes()), data)
                self.assertEqual(conditions, list("ABBA"))
                self.assertEqual(data["settings"]["B"], "DOTNET_TC_CallCountingDelayMs=0")
                conditions.clear()
                args.tiering_comparison = "disabled"
                args.output = folder / "disabled.json"
                for tfm in ("", "net8.0", "unsupported"):
                    config.write_text(json.dumps(dict(runtimeOptions=dict(tfm=tfm, configProperties=settings))))
                    with self.subTest(tfm=tfm), self.assertRaisesRegex(ValueError, ".NET 9 or later"):
                        compare(args)
                    self.assertFalse(args.output.exists())
                    self.assertEqual(conditions, [])
                config.write_text(json.dumps(dict(runtimeOptions=dict(tfm="net10.0", configProperties=settings))))
                compare(args)
                self.assertEqual(conditions, list("ABBA"))
                alternate = json.loads(args.output.read_bytes())
                self.assertEqual(alternate["settings"], {"A": "inherited", "B": "DOTNET_TieredCompilation=0"})
                self.assertEqual(alternate["runs"], data["runs"])
                self.assertNotIn("PRIVATE", json.dumps(alternate))

    def test_separate_trace_keeps_setup_and_unmatched_hot_timings(self):
        self.report.update(trace="enabled_diagnostic", diagnostic_only=True)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for scenario in self.report["scenarios"]:
                name = scenario["name"]
                for mode in ("hit", "miss"):
                    group = scenario["cache_" + mode]
                    for session in range(3):
                        pair = root / name / f"pair-{session}"
                        pair.mkdir(parents=True, exist_ok=True)
                        trace = root / f"{name}-{mode}-{session}.jsonl"
                        events = [dict(event="PRIVATE_EVENT")]
                        for index, stage in enumerate(("first_decoded", "read_drained", "group_first_key",
                                                       "key_received", "native_dispatch", "native_complete")):
                            events.append(dict(event="editor_" + stage, revision=4, qpc=40100 + index * 100,
                                               frame_id=None, private="PRIVATE_PAYLOAD"))
                        # Only the second hot query has a matching frame.
                        for event, clock in (("direct_layout_start", 41100), ("direct_layout_end", 41200),
                                             ("direct_query_dispatch", 41500)):
                            events.append(dict(event=event, revision=4, qpc=clock, frame_id=None))
                        for event, clock in (("editor_confirmed", 41000), ("direct_frame_ready", 41900),
                                             ("direct_frame_sent", 42050),
                                             ("editor_frame_received", 42000), ("editor_refresh_enter", 42100),
                                             ("editor_menu_written", 42900)):
                            events.append(dict(event=event, revision=4, qpc=clock,
                                               frame_id=None if event == "editor_confirmed" else 7))
                        trace.write_text("\n".join(map(json.dumps, events)), encoding="utf-8")
                        batch = group["observations"][session * 10:session * 10 + 10]
                        setup = [dict(batch[0], complete_candidate_menu=12), batch[0].copy()]
                        records = []
                        for i, sample in enumerate(setup + batch, -2):
                            start = 5000 if i == -2 else 10000 * (i + 3)
                            sample.update(input_qpc=start, input_sent_qpc=start + 200,
                                          first_candidate_arrival_qpc=start + 3000,
                                          menu_arrival_qpc=start + sample["complete_candidate_menu"] * 1000,
                                          command="PRIVATE_EDIT")
                            records.append(dict(sample=i, complete=True, observation=sample))
                        raw = pair / f"observations-{mode}-{session}.jsonl"
                        raw.write_text("\n".join(map(json.dumps, records)), encoding="utf-8")

            def collect():
                return SCRIPT["editor_timings"](self.report, EXE, COMMIT, "ps51-2.0.0", root, root, 1000000)

            out = collect()
            self.assertEqual(out["trace"], "enabled_diagnostic")
            self.assertTrue(out["diagnostic_only"])
            self.assertNotIn("observations", out)
            self.assertNotIn("PRIVATE", json.dumps(out))
            self.assertNotIn("input_qpc", json.dumps(out))
            self.assertEqual(len(out["sessions"]), 12)
            for sessions in out["sessions"].values():
                self.assertEqual([s["first_hot_ordinal"] for s in sessions], [1, 11, 21])
                for s in sessions:
                    self.assertEqual(s["initial"]["complete_candidate_menu"], 12)
                    self.assertEqual(s["control"]["complete_candidate_menu"], 4)
                    self.assertEqual(len(s["hot"]), 10)
                    self.assertIsNone(s["hot"][0]["first_candidate_spans_ms"])
                    self.assertIsNone(s["hot"][0]["delivery_spans_ms"])
                    self.assertIsNone(s["hot"][0]["navigation_spans_ms"])
                    self.assertEqual(s["hot"][0]["navigation"], 5)
                    self.assertIsNone(s["hot"][0]["confirmation_spans_ms"])
                    self.assertIsNone(s["control"]["confirmation_spans_ms"])
                    chain = s["hot"][1]["confirmation_spans_ms"]
                    self.assertEqual(chain["input_sent__editor_first_decoded"], -.1)
                    self.assertEqual(len(chain), 8)
                    self.assertAlmostEqual(sum(chain.values()), 1)
                    parts = s["hot"][1]["first_candidate_spans_ms"]
                    self.assertEqual(parts["input__editor_confirmed"], 1)
                    self.assertAlmostEqual(sum(parts.values()), 3)
                    delivery = s["hot"][1]["delivery_spans_ms"]
                    self.assertEqual(len(delivery), 6)
                    self.assertEqual(delivery["direct_frame_sent__editor_frame_received"], -.05)
                    self.assertAlmostEqual(sum(delivery.values()), parts["editor_confirmed__direct_frame_ready"]
                                           + parts["direct_frame_ready__editor_frame_received"])
            records[2], records[3] = records[3], records[2]
            raw.write_text("\n".join(map(json.dumps, records)), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "reordered"):
                collect()

    def test_trace_requires_identity_and_an_independent_traced_run(self):
        report = dict(self.report, trace="enabled_diagnostic", diagnostic_only=True)
        for extra in (dict(diagnostic_only=False), dict(trace="disabled"),
                      dict(probe_source_dirty=True), dict(transport_degraded=True)):
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                SCRIPT["editor_timings"](dict(report, **extra), EXE, COMMIT, "ps51-2.0.0", None, None, 1)
        report["probe_conpty"]["sha256"] = "PRIVATE_PATH"
        with self.assertRaisesRegex(ValueError, "identity"):
            SCRIPT["editor_timings"](report, EXE, COMMIT, "ps51-2.0.0", None, None, 1)

    def test_signed_navigation_gaps_and_only_allowed_finite_durations(self):
        spans = dict(input__editor_frame_received=1, editor_frame_received__editor_refresh_enter=2,
                     editor_refresh_enter__arrival=2, input__sent=1.1, sent__editor_frame_received=-0.1,
                     editor_menu_written__arrival=-0.2, local="PRIVATE_PATH")
        sample = dict(self.first["observations"][0], sample=0, navigation_spans_ms=spans)
        public = SCRIPT["public_timing"](sample)["navigation_spans_ms"]
        self.assertNotIn("local", public)
        self.assertEqual(public["sent__editor_frame_received"], -0.1)
        for invalid in (True, float("inf"), "PRIVATE_TEXT"):
            spans["input__sent"] = invalid
            with self.subTest(value=invalid), self.assertRaises(ValueError):
                SCRIPT["public_timing"](sample)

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
