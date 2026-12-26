"""Native graph readiness never retries a product operation."""

from pathlib import Path
import runpy
import sys
from threading import Barrier
from types import SimpleNamespace
import unittest
from unittest.mock import patch


@unittest.skipUnless(sys.platform == "linux", "ROS graph tests run in isolated Linux containers")
class NativeGraphTests(unittest.TestCase):
    def test_node_diagnostic_is_independent_and_redacted(self):
        diagnose = runpy.run_path(str(Path(__file__).resolve().parents[1] / "scripts/test-ros2-graph.py"))["node_diagnostic"]
        node = SimpleNamespace(
            get_node_names_and_namespaces=lambda: [("bb_orchid_node", "/")],
            get_service_names_and_types=lambda: [("/bb_orchid_service", []), ("/private", [])],
        )
        with patch.dict("os.environ", ROS_DISTRO="lyrical"), \
                patch("subprocess.check_output", return_value=b"/bb_orchid_node_extra\n/private\n") as call:
            self.assertEqual(diagnose(node), {
                "listener_node": True, "listener_service": True, "cli_node": False,
            })
        call.assert_called_once_with([Path("/opt/ros/lyrical/bin/ros2"), "node", "list",
                                      "--no-daemon", "--spin-time", "0.60"], timeout=4)

    def observe(self, native, steady, step=1.0):
        wait = runpy.run_path(str(Path(__file__).resolve().parents[1] / "scripts/test-ros2-graph.py"))["wait_for_graph"]
        clock = SimpleNamespace(now=0)
        clock.monotonic = lambda: clock.now

        def spin(node, timeout_sec):
            clock.now += step

        node = SimpleNamespace(count_publishers=lambda _: steady)
        with patch.dict(sys.modules, rclpy=SimpleNamespace(spin_once=spin)), \
                patch.dict(wait.__globals__, native_visible=native, time=clock):
            return wait(node)

    def test_no_extra_probe_if_the_first_succeeds(self):
        result = self.observe(lambda: True, 1)
        self.assertEqual(len(result["attempts"]), 1)
        self.assertEqual(result["attempts"][0]["concurrent"], 1)

    def test_overlapping_native_processes_only_after_asymmetric_miss(self):
        attempts = iter([1, 2, 3])
        both = Barrier(2, timeout=2)

        def native():
            n = next(attempts)
            if n != 1:
                both.wait()
            return n == 3

        result = self.observe(native, 1)
        rows = result["attempts"]
        self.assertEqual([row["concurrent"] for row in rows], [1, 2, 2])
        self.assertEqual(sum(row["cli"] for row in rows), 1)

    def test_visibility_must_be_confirmed_by_both_before_deadline(self):
        for fresh, steady, step in [(False, 1, 1), (True, 0, 1), (True, 1, 10.01)]:
            with self.subTest(fresh=fresh, steady=steady, step=step):
                with self.assertRaises(AssertionError) as failed:
                    self.observe(lambda: fresh, steady, step)
                rows = failed.exception.args[0][1]
                self.assertEqual(len(rows), 1 if step > 10 else 9)

    def test_probe_error_is_not_a_miss(self):
        def failed():
            raise TimeoutError()

        with self.assertRaises(TimeoutError):
            self.observe(failed, 1)


if __name__ == "__main__":
    unittest.main()
