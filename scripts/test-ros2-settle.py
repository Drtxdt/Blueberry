"""Reproduce out-of-order endpoint discovery without a ROS installation."""
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
import runpy
import sys
from types import SimpleNamespace
from unittest.mock import patch

clock = SimpleNamespace(now=0.0)
clock.monotonic = lambda: clock.now


def advance(node, timeout_sec):
    clock.now += timeout_sec
    assert clock.now <= 1.21, "graph query did not finish"


with patch.dict(sys.modules, rclpy=SimpleNamespace(spin_once=advance)):
    probe = runpy.run_path(str(Path(__file__).resolve().parents[1]/"src/unix/ros_graph.py"))


def simulate(kind, events):
    clock.now = 0.0
    observe = probe["observe"]
    output = StringIO()
    with patch.dict(observe.__globals__, time=clock, names=lambda n, k: {
        name for at, name in events if clock.now >= at
    }), redirect_stdout(output):
        observe(None, kind)
    return set(output.getvalue().splitlines())


management = "/listener/list_parameters"
actual = "/plant/start"
assert simulate("service", [(.01, management), (.85, actual)]) == {management, actual}
assert clock.now >= 1.05
assert simulate("service", [(.01, management)]) == {management}
assert clock.now >= 1.15
assert simulate("node", [(.1, "/listener"), (.81, "/plant")]) == {"/listener", "/plant"}
assert simulate("topic", [(.01, "/rosout"), (.9, "/camera")]) == {"/rosout", "/camera"}
assert simulate("action", []) == set()
assert clock.now >= 1.15
print("ROS 2 delayed, management-only and empty graph observations passed")
