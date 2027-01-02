"""Reproduce out-of-order endpoint discovery without a ROS installation."""
from contextlib import redirect_stdout
from io import BytesIO, StringIO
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


progress = BytesIO()
mark = probe["mark"]
with patch.dict(mark.__globals__, time=clock, STARTED=-.25, progress=progress):
    mark("observation")
    assert progress.getvalue() == b"observation 250\n"


def unavailable_progress(_):
    raise OSError("unavailable diagnostics")


with patch.dict(mark.__globals__, progress=SimpleNamespace(write=unavailable_progress)):
    mark("teardown")


# A cancelled observer releases its own participant. No call to the
# snapshot or publishing path may use data from the previous domain.
for stop_at in range(3):
    events = []
    lifecycle = SimpleNamespace(
        init=lambda **kw: events.append("init"),
        try_shutdown=lambda: events.append("shutdown"),
    )
    def create():
        events.append("create")
        return SimpleNamespace(destroy_node=lambda: events.append("destroy"))

    run = probe["run"]
    with patch.dict(run.__globals__, rclpy=lifecycle, discovery_node=create,
                    cancelled=lambda: len(events) >= stop_at):
        run("topic")
    assert events == ([], ["init", "shutdown"],
                      ["init", "create", "destroy", "shutdown"])[stop_at], events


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
assert simulate("topic", [(.01, "/rosout")], startup=.95) == {"/rosout"}
assert clock.now >= 1.15, "a system-only graph cannot finish early"
assert simulate("action", []) == set()
assert clock.now >= 1.15
# One participant never receives an application endpoint. Its peer sees
# both the application and the observer. Hide both observers' own entries.
first = SimpleNamespace(get_fully_qualified_name=lambda: "/first")
peer = SimpleNamespace(get_fully_qualified_name=lambda: "/second")


def delayed_topic(*, remote_log):
    # The first participant only learns about infrastructure topics.
    # Measure the delay from the second participant's *own* join, not from
    # when the first one started. A later handshake cannot fit this delay.
    joined = []
    infra = {"/parameter_events", "/rosout"} if remote_log else {"/parameter_events"}
    clock.now = 0
    output = StringIO()
    observe = probe["observe"]

    def secondary(stack, suffix):
        if suffix == "_rejoin":
            # Even a failed last attempt must leave the second observer
            # running long enough to deliver its delayed endpoint.
            assert remote_log and .60 <= clock.now < .80
            joined.append(clock.now)
            raise RuntimeError("only two contexts")
        assert suffix == "_peer"
        joined.append(clock.now)
        return peer

    def sample(node, resource):
        assert resource == "topic"
        visible = set(infra)
        if node is peer and clock.now - joined[0] >= .80:
            visible.add("/camera")
        return visible

    with patch.dict(observe.__globals__, time=clock, names=sample,
                    add_observer=secondary), redirect_stdout(output):
        observe(first, "topic", started=-.35)
    assert set(output.getvalue().splitlines()) == infra | {"/camera"}
    assert len(joined) == (2 if remote_log else 1) and .20 <= joined[0] < .30
    assert 1.15 <= clock.now < 1.21


delayed_topic(remote_log=False)
delayed_topic(remote_log=True)


def split_graph(kind, early=False, unsupported=False, slow_topic=False):
    observed = []
    clock.now = 0
    output = StringIO()
    observe = probe["observe"]

    def secondary(stack, suffix):
        assert suffix == "_peer"
        if kind == "node":
            assert .08 <= clock.now < .2, "node discovery handshakes should overlap but be staggered"
        elif kind == "topic":
            assert .20 <= clock.now < .30, "reserve time for the second participant"
        else:
            assert clock.now >= .5
        observed.append("started")
        if slow_topic:
            clock.now += .16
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
        if early or (node is peer and (slow_topic or clock.now >= .80)):
            rows.add("/plant")
        return rows

    with patch.dict(observe.__globals__, time=clock, names=sample,
                    add_observer=secondary), redirect_stdout(output):
        observe(first, kind, started=-1.05 if slow_topic else None)
    return observed, set(output.getvalue().splitlines())


for kind in ("topic", "service", "action"):
    assert split_graph(kind) == (["started", "closed"], {"/plant"})
    assert 1.0 <= clock.now < 1.21
assert split_graph("topic", early=True) == ([], {"/plant"})
assert split_graph("topic", early=True, slow_topic=True) == ([], {"/plant"})
assert split_graph("topic", slow_topic=True) == (["started", "closed"], {"/plant"})
# Creation took 1.05 s, the second handshake took .16 s. Require at least
# .20 s stable and leave room for middleware and interpreter teardown.
assert .56 <= clock.now < .70
assert split_graph("node") == (["started", "closed"], {"/listener", "/plant"})
assert 1.0 <= clock.now < 1.21
assert split_graph("node", unsupported=True) == (["started", "closed"], {"/listener"})
assert split_graph("topic", unsupported=True) == (["started", "closed"], set())
assert 1.15 <= clock.now < 1.21
with patch.dict(probe["snapshot"].__globals__, names=lambda n, k: {"/first", "/second", "/real"}):
    assert probe["snapshot"]([first, peer], "node") == {"/real"}


def rejoin_graph(kind="topic", *, hint=True, startup=.32, known=None,
                 cancelled_at=5., failed_peer=0, recovery_visible=True, recovery_delay=0.,
                 after_empty=False, known_at=.46, fresh=False):
    clock.now = 0.0
    joins, closes = [], []
    active = [first]
    observers = [first, peer, SimpleNamespace(get_fully_qualified_name=lambda: "/third")]
    output = StringIO()

    def join(stack, suffix):
        joins.append((suffix, clock.now))
        if len(joins) == failed_peer:
            raise RuntimeError("context unavailable")
        stack.callback(closes.append, suffix)
        active.append(observers[len(joins)])
        return active[-1]

    def sample(node, resource):
        if resource == "node":
            # Observers can see one another before any other participant.
            seen = {other.get_fully_qualified_name()
                    for other in active if other is not node}
            if kind == "topic" or (node is observers[2] and recovery_visible and clock.now >= .92
                                   and clock.now - joins[-1][1] >= recovery_delay):
                seen.add("/orchard")
            if known and kind == "node" and clock.now >= .46:
                seen.update({known} if isinstance(known, str) else known)
            return seen
        assert resource == "topic"
        values = {"/parameter_events"}
        if known and clock.now >= known_at:
            values.update({known} if isinstance(known, str) else known)
        if node is observers[2] and recovery_visible and clock.now >= .92:
            values.add("/camera")
        return values

    def spin(node, timeout_sec):
        assert 0 < timeout_sec <= .04
        if kind == "topic" and hint and len(active) == 3:
            clock.now += timeout_sec
            assert clock.now <= 1.25
        else:
            advance(node, timeout_sec)

    observe = probe["observe"]
    with patch.dict(observe.__globals__, time=clock, names=sample,
                    rclpy=SimpleNamespace(spin_once=spin),
                    cancelled=lambda: clock.now >= cancelled_at,
                    rejoining=hint, after_empty_topic=after_empty, fresh_nodes=fresh,
                    add_observer=join), redirect_stdout(output):
        observe(first, kind, started=-startup, include_related=kind == "topic")
    assert closes == [s for i, (s, _) in reversed(list(enumerate(joins, 1))) if i != failed_peer]
    if kind == "topic" and hint and len(active) == 3 and not recovery_visible:
        assert clock.now == 1.25
    else:
        assert clock.now < 1.21
    return [s for s, _ in joins], set(output.getvalue().splitlines())


one, two = ["_peer"], ["_peer", "_rejoin"]
system = {"/parameter_events"}
assert rejoin_graph() == (two, system | {"/camera", "node\t/orchard"})
assert rejoin_graph(hint=False) == (one, system)
assert rejoin_graph(startup=.66) == (one, system)
# With no hint after a domain change, /rosout still signals a
# participant other than our observers, not an application publisher.
both_system_topics = system | {"/rosout"}
for hint in (False, True):
    logged = dict(known="/rosout", hint=hint)
    assert rejoin_graph(**logged) == (two, both_system_topics | {"/camera", "node\t/orchard"})
    assert rejoin_graph(**logged, startup=.66) == (one, both_system_topics)
    assert rejoin_graph(**logged, failed_peer=1) == (one, both_system_topics)
    for limits in (dict(recovery_visible=False), dict(failed_peer=2)):
        assert rejoin_graph(**logged, **limits) == (two, both_system_topics)
    assert rejoin_graph(**logged, cancelled_at=.96) == (two, set())
    assert rejoin_graph(known={"/rosout", "/fruit"}, hint=hint) == (
        one, both_system_topics | {"/fruit", "node\t/orchard"})
assert rejoin_graph(known="/fruit") == (one, system | {"/fruit", "node\t/orchard"})
assert rejoin_graph(failed_peer=1) == (one, system)
assert rejoin_graph(failed_peer=2) == (two, system)
assert rejoin_graph(recovery_visible=False) == (two, system)
assert rejoin_graph(cancelled_at=.44) == (one, set())
assert rejoin_graph(cancelled_at=.56) == (two, set())
assert rejoin_graph(known="/rosout", hint=False, cancelled_at=.56) == (one, set())
assert rejoin_graph(cancelled_at=.96) == (two, set())

# The previous topic view can authorize a join, but only a newly observed
# node can become a result. A lone listener cannot prove the publisher
# has arrived. Seeing two nodes does not warrant another participant.
assert rejoin_graph("node") == (two, {"/orchard"})
# The final participant may receive a publisher's announcement 600 ms
# after joining. Keep both previous views until the original deadline.
assert rejoin_graph("node", recovery_delay=.60) == (two, {"/orchard"})
assert rejoin_graph("node", recovery_delay=.80) == (two, set())
assert rejoin_graph("node", recovery_visible=False) == (two, set())
assert rejoin_graph("node", hint=False) == (one, set())
pair = {"/listener", "/orchard"}
assert rejoin_graph("node", known="/listener") == (two, pair)
assert rejoin_graph("node", known="/listener", recovery_delay=.60) == (two, pair)
assert rejoin_graph("node", known=pair) == (one, pair)
for limits in (dict(hint=False), dict(startup=.66)):
    assert rejoin_graph("node", known="/listener", **limits) == (one, {"/listener"})
for limits in (dict(recovery_visible=False), dict(failed_peer=2)):
    assert rejoin_graph("node", known="/listener", **limits) == (two, {"/listener"})
assert rejoin_graph("node", known="/listener", cancelled_at=.96) == (two, set())
assert rejoin_graph("node", startup=.66) == (one, set())
assert rejoin_graph("node", failed_peer=1) == (one, set())
assert rejoin_graph("node", failed_peer=2) == (two, set())
assert rejoin_graph("node", cancelled_at=.44) == (one, set())
assert rejoin_graph("node", cancelled_at=.56) == (two, set())
assert rejoin_graph("node", cancelled_at=.96) == (two, set())


def late_join(kind, *, delay=.60, cost=.12, startup=.30, cancel=5., listener=False,
              recent=False, peer_cost=0., transient=False, hint=True, after_empty=False,
              listener_at=0., listener_until=5., joins=None):
    # A real DDS participant can spend part of the observation window
    # joining. The 600 ms announcement interval starts after that call.
    now = SimpleNamespace(seconds=0.)
    now.monotonic = lambda: now.seconds
    output = StringIO()
    joined = []
    closed = []
    third = SimpleNamespace(get_fully_qualified_name=lambda: "/third")

    def join(stack, suffix):
        stack.callback(closed.append, suffix)
        if joins is not None:
            joins.append((suffix, now.seconds))
        if suffix == "_peer":
            now.seconds += peer_cost
            return peer
        assert suffix == "_rejoin"
        now.seconds += cost
        joined.append(now.seconds)
        return third

    def spin(node, timeout_sec):
        assert 0 < timeout_sec <= .04
        now.seconds += timeout_sec
        assert now.seconds <= 1.25

    def sample(node, resource):
        assert resource == kind
        if kind == "topic":
            current = {"/parameter_events"}
            if listener:
                current.add("/rosout")
        else:
            present = listener and listener_at <= now.seconds < listener_until
            current = {"/listener"} if present or (transient and now.seconds <= .05) else set()
        if node is third and now.seconds >= joined[0] + delay:
            current.add("/camera" if kind == "topic" else "/orchard")
        return current

    observe = probe["observe"]
    with patch.dict(observe.__globals__, time=now, names=sample, rejoining=hint, fresh_nodes=recent,
                    after_empty_topic=after_empty, rclpy=SimpleNamespace(spin_once=spin),
                    add_observer=join,
                    cancelled=lambda: now.seconds >= cancel), redirect_stdout(output):
        observe(first, kind, started=-startup)
    assert len(joined) == 1 and closed == ["_rejoin", "_peer"]
    return set(output.getvalue().splitlines()), now.seconds


# Recover a topic after cancellation. Only the last participant receives
# the announcement, 600 ms after a 40 or 120 ms join. Both system topics count
# as a partial view. Preserve cancellation and the parent teardown reserve.
assert late_join("topic", cost=.04)[0] == system | {"/camera"}
assert late_join("topic", cost=.04, listener=True)[0] == both_system_topics | {"/camera"}
assert late_join("topic")[0] == system | {"/camera"}
assert late_join("topic", listener=True)[0] == both_system_topics | {"/camera"}
assert late_join("topic", cancel=1.18)[0] == set()
assert late_join("topic", cost=.18, delay=.80) == (system, 1.25)
assert late_join("topic", startup=.43)[1] < 1.18
# Joining quickly does not imply that a publisher is already visible.
# A topic arriving 700 ms after a fast join is inside the existing
# recovery budget. Stop polling immediately if the request is cancelled.
assert late_join("topic", cost=.005, delay=.70)[0] == system | {"/camera"}
assert late_join("topic", cost=.005, delay=.70, listener=True)[0] == both_system_topics | {"/camera"}
assert late_join("topic", cost=.005, delay=.70, cancel=1.17)[0] == set()
assert late_join("topic", cost=.005, delay=.80) == (system, 1.25)
assert late_join("topic", cost=.005, delay=.70, startup=.43)[0] == system
# Ordinary /rosout discovery has no preceding cancellation.
assert late_join("topic", cost=.04, listener=True, hint=False)[0] == both_system_topics


# The first two participants never see a publisher after switching back
# from an empty domain. The last one needs 800 ms after its own join.
def after_empty_join(**options):
    return late_join("topic", after_empty=True, cost=.005, **options)


# The real middleware can spend 80 ms creating the peer and another
# 100 ms on the final join. Start the announcement clock after both.
for peer_cost in (.065, .08, .095):
    assert late_join("topic", after_empty=True, delay=.80,
                     peer_cost=peer_cost, cost=.10)[0] == system | {"/camera"}
    assert late_join("topic", after_empty=True, delay=.80, peer_cost=peer_cost,
                     cost=.10, cancel=1.1)[0] == set()
assert after_empty_join(delay=.80)[0] == system | {"/camera"}
assert after_empty_join(delay=.80, cancel=1.05)[0] == set()
assert after_empty_join(delay=.96) == (system, 1.25)
assert after_empty_join(delay=.80, listener=True) == (both_system_topics, 1.25)
assert after_empty_join(delay=.80, startup=.43)[0] == system
# A slow peer still gets at least two spins before the earlier join.
assert after_empty_join(delay=.80, peer_cost=.20) == (system, 1.25)
assert rejoin_graph(after_empty=True, failed_peer=1) == (one, system)
assert rejoin_graph(after_empty=True, failed_peer=2) == (two, system)
assert rejoin_graph(after_empty=True, cancelled_at=.30) == (one, set())
assert rejoin_graph(after_empty=True, cancelled_at=.44) == (two, set())
assert rejoin_graph(after_empty=True, known="/fruit", known_at=.28) == (
    one, system | {"/fruit", "node\t/orchard"})


def late_node_join(**options):
    return late_join("node", **options)


assert late_node_join()[0] == {"/orchard"}
assert late_node_join(listener=True)[0] == {"/listener", "/orchard"}
assert late_node_join(delay=.80, cost=.17) == (set(), 1.25)
assert late_node_join(cost=.28)[0] == set()
assert late_node_join(startup=.55)[1] < 1.21
assert late_node_join(cancel=1.17)[0] == set()

# A recent independent topic view can shorten a completely silent node
# lookup. A slow second join must still leave the third its usual window.
names, elapsed = late_node_join(recent=True, delay=2.)
assert not names and 1. <= elapsed < 1.05
# Keep a full 600 ms after the third join. The peer gets a one-spin
# head start only with a fresh multi-node observation and fast startup.
for recent, startup, first_spin in ((True, .30, .04), (False, .30, .08), (True, .42, .08)):
    joins = []
    late_node_join(recent=recent, startup=startup, joins=joins)
    assert joins[0] == ("_peer", first_spin)
names, elapsed = late_node_join(recent=True, peer_cost=.32, delay=2.)
assert not names and 1.079 <= elapsed < 1.09
names, elapsed = late_node_join(recent=True, peer_cost=.36, delay=2.)
assert not names and 1.119 <= elapsed < 1.13
assert late_node_join(recent=True, peer_cost=.32, delay=.465)[0] == {"/orchard"}
assert late_node_join(recent=True, peer_cost=.32, delay=.60)[0] == {"/orchard"}
assert late_node_join(recent=True, peer_cost=.32, delay=.60, cancel=1.10)[0] == set()
assert late_node_join(recent=True, peer_cost=.36, delay=.60)[0] == {"/orchard"}
assert late_node_join(recent=True, peer_cost=.36, delay=.60, cancel=1.10)[0] == set()
assert late_node_join(recent=True, listener=True)[0] == {"/listener", "/orchard"}
assert late_node_join(recent=True, transient=True)[0] == {"/orchard"}

# A topic view with multiple peers is already 430 ms old. With 300 ms
# startup and 160 ms shutdown, a full wait for a missing publisher outlives
# the independent view. Only one stable listener has appeared in this query.
for arrival in (0., .42):
    partial = dict(listener=True, listener_at=arrival, recent=True)
    names, elapsed = late_node_join(**partial, delay=2.)
    assert names == {"/listener"} and 1. <= elapsed < 1.05
    assert .43 + .30 + elapsed + .16 < 2.
    assert late_node_join(**partial, peer_cost=.32, delay=.60)[0] == pair
    assert not late_node_join(**partial, peer_cost=.32, delay=.60, cancel=1.10)[0]
    assert late_node_join(**partial, peer_cost=.32, cost=.38, delay=2.)[1] == 1.25
# Keep sampling a changing graph, including a newly arrived listener.
assert late_node_join(recent=True, listener=True, listener_until=.74, delay=2.)[1] >= 1.15
assert late_node_join(recent=True, listener=True, listener_at=.93, delay=.79)[0] == pair
assert late_node_join(listener=True, delay=2.)[1] >= 1.15
assert late_node_join(recent=True, listener=True, startup=.42, delay=2.) == (
    late_node_join(listener=True, startup=.42, delay=2.))
for failed, attempts in ((1, one), (2, two)):
    assert rejoin_graph("node", known="/listener", fresh=True, failed_peer=failed) == (
        attempts, {"/listener"})
    assert clock.now >= 1.15
# Slow startup already limits remaining observation time. Leave the cutoff
# unchanged on both sides of that boundary, including the final sample.
for delay, expected in ((.52, {"/orchard"}), (.60, set())):
    baseline = late_node_join(startup=.42, delay=delay)
    assert baseline[0] == expected
    assert late_node_join(recent=True, startup=.42, delay=delay) == baseline
assert late_node_join(recent=True, peer_cost=.32, cost=.38, delay=2.)[1] == 1.25
assert late_node_join(recent=True, peer_cost=.32, cancel=.70, delay=.10)[0] == set()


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


def endpoints(node, kind):
    if kind == "service":
        return {"/first/manage", "/second/log", "/grower/describe_parameters",
                "/grower/water", "/bad\t/service"}
    assert kind == "topic"
    return {"/rosout", "/parameter_events", "/fruit", "/bad\t/topic"}


def no_topics(node, kind):
    if kind == "topic":
        raise RuntimeError("topics unavailable")
    return endpoints(node, kind)


assert emitted("topic", {"/fruit"}, related) == ["/fruit", "node\t/grower"]
assert emitted("service", {actual}, unavailable) == [actual]
assert emitted("node", {"/plant"}, endpoints) == [
    "/plant", "topic\t/fruit", "service\t/grower/water"]
assert emitted("node", {"/plant"}, no_topics) == ["/plant", "service\t/grower/water"]
assert emitted("node", {"/plant"}, unavailable) == ["/plant"]
assert emitted("node", set(), endpoints) == []
assert emitted("service", {management}, related) == [management]
assert emitted("topic", set(), related) == []
full = {f"/topic_{i}" for i in range(4096)}
assert emitted("topic", full, related) == sorted(full)
assert emitted("node", full, endpoints) == sorted(full)
# Related resources share the remaining space, in topic then service order.
one_slot = set(sorted(full)[:-1])
assert emitted("node", one_slot, endpoints) == sorted(one_slot) + ["topic\t/fruit"]
print("ROS 2 delayed, missing, management-only, split and empty graph observations passed")
