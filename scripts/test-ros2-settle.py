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


def simulate(kind, events, startup=None):
    clock.now = 0.0
    observe = probe["observe"]
    output = StringIO()
    with patch.dict(observe.__globals__, time=clock, names=lambda n, k: {
        name for at, name in events if clock.now >= at
    }), redirect_stdout(output):
        observe(None, kind, started=-startup if startup is not None else None)
    return set(output.getvalue().splitlines())


management = "/listener/list_parameters"
actual = "/plant/start"
assert simulate("service", [(.01, management), (.85, actual)]) == {management, actual}
assert clock.now >= 1.05
assert simulate("node", [(.1, "/plant")], startup=.95) == {"/plant"}
assert .65 <= clock.now < .75
assert simulate("service", [(.01, management)], startup=1.25) == {management}
assert clock.now >= 1.15
assert simulate("service", [(.01, management)]) == {management}
assert clock.now >= 1.15
assert simulate("node", [(.1, "/listener"), (.81, "/plant")]) == {"/listener", "/plant"}
assert simulate("node", [(.01, "/listener"), (1.10, "/plant")]) == {"/listener", "/plant"}
assert 1.15 <= clock.now < 1.21
assert simulate("node", [(.01, "/listener"), (1.21, "/plant")]) == {"/listener"}
assert 1.15 <= clock.now < 1.21
assert simulate("node", [(.01, "/listener"), (.02, "/plant")]) == {"/listener", "/plant"}
assert 1.0 <= clock.now < 1.05
assert simulate("topic", [(.01, "/rosout"), (.9, "/camera")]) == {"/rosout", "/camera"}
assert simulate("action", []) == set()
assert clock.now >= 1.15
# One participant never receives an application endpoint. Its peer sees
# both the application and the observer. Hide both observers' own entries.
first = SimpleNamespace(get_fully_qualified_name=lambda: "/first")
peer = SimpleNamespace(get_fully_qualified_name=lambda: "/second")


def split_graph(kind, early=False, unsupported=False):
    observed = []
    clock.now = 0
    output = StringIO()
    observe = probe["observe"]

    def secondary(stack):
        if kind == "node":
            assert .08 <= clock.now < .2, "node discovery handshakes should overlap but be staggered"
        else:
            assert clock.now >= .5
        observed.append("started")
        stack.callback(observed.append, "closed")
        if unsupported:
            raise RuntimeError("only one context")
        return peer

    def sample(node, resource):
        assert resource == kind
        rows = set()
        if kind == "node":
            # A long-running listener is already visible. The publisher's
            # node is announced only to a different participant.
            rows.add("/listener")
            if observed and not unsupported:
                rows.add("/second" if node is first else "/first")
        if kind == "service":
            rows.add(("/second" if node is first else "/first") + "/get_parameters")
        if early or (node is peer and clock.now >= .80):
            rows.add("/plant")
        return rows

    with patch.dict(observe.__globals__, time=clock, names=sample,
                    second_observer=secondary), redirect_stdout(output):
        observe(first, kind)
    return observed, set(output.getvalue().splitlines())


for kind in ("topic", "service", "action"):
    assert split_graph(kind) == (["started", "closed"], {"/plant"})
    assert 1.0 <= clock.now < 1.21
assert split_graph("topic", early=True) == ([], {"/plant"})
assert split_graph("node") == (["started", "closed"], {"/listener", "/plant"})
assert 1.0 <= clock.now < 1.21
assert split_graph("node", unsupported=True) == (["started", "closed"], {"/listener"})
assert split_graph("topic", unsupported=True) == (["started", "closed"], set())
assert 1.15 <= clock.now < 1.21
with patch.dict(probe["snapshot"].__globals__, names=lambda n, k: {"/first", "/second", "/real"}):
    assert probe["snapshot"]([first, peer], "node") == {"/real"}


def emitted(kind, current, sample):
    output = StringIO()
    with patch.dict(probe["emit"].__globals__, names=sample), redirect_stdout(output):
        probe["emit"]([first, peer], kind, current, True)
    return output.getvalue().splitlines()


def related(node, kind):
    assert kind == "node"
    return {"/first", "/second", "/grower", "/bad\n/name", "/bad\t/name"}


def unavailable(node, kind):
    raise RuntimeError("graph unavailable")


def topics(node, kind):
    assert kind == "topic"
    return {"/rosout", "/parameter_events", "/fruit", "/bad\t/topic"}


assert emitted("topic", {"/fruit"}, related) == ["/fruit", "node\t/grower"]
assert emitted("service", {actual}, unavailable) == [actual]
assert emitted("node", {"/plant"}, topics) == ["/plant", "topic\t/fruit"]
assert emitted("node", {"/plant"}, unavailable) == ["/plant"]
assert emitted("node", set(), topics) == []
assert emitted("service", {management}, related) == [management]
assert emitted("topic", set(), related) == []
full = {f"/topic_{i}" for i in range(4096)}
assert emitted("topic", full, related) == sorted(full)
print("ROS 2 delayed, missing, management-only, split and empty graph observations passed")
