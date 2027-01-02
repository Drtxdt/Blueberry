"""Single bounded graph observation, embedded by ros_graph.rs on Linux."""
from contextlib import ExitStack
import os
import select
import sys
import time

# Reserve time for teardown under the parent process's two-second cap.
# Start the clock before importing the middleware and creating a participant.
STARTED = time.monotonic()
progress = None
cancel_on_eof = False
rejoining = False
fresh_nodes = False
after_empty_topic = False


def mark(phase):
    # Only the parent provides a private progress file. A killed observer
    # cannot report its last phase via its normal successful response.
    if progress is not None:
        try:
            progress.write(f"{phase} {int((time.monotonic() - STARTED) * 1000)}\n".encode("ascii"))
        except OSError:
            pass

# -I excludes the current directory, PYTHONPATH and user site packages.
# The parent retained only canonical paths from the active system distro.
if __name__ == "__main__":
    cancel_on_eof = sys.argv[3:4] == ["--cancel-on-eof"]
    fresh_nodes = cancel_on_eof and sys.argv[1] == "node" and sys.argv[4:] == ["--fresh-nodes"]
    after_empty_topic = (cancel_on_eof and sys.argv[1] == "topic"
                         and sys.argv[4:] == ["--after-empty-topic"])
    rejoining = fresh_nodes or after_empty_topic or (cancel_on_eof and sys.argv[4:] == ["--rejoin"])
    if len(sys.argv) >= 3:
        try:
            progress = open(sys.argv[2], "xb", buffering=0)
        except OSError:
            pass
    mark("imports")
    sys.path[:0] = os.environ["PYTHONPATH"].split(os.pathsep)
import rclpy


def names(node, kind):
    if kind == "node":
        return {ns.rstrip("/") + "/" + name
                for name, ns in node.get_node_names_and_namespaces()
                if name != node.get_name()}
    if kind == "topic":
        entries = node.get_topic_names_and_types()
    elif kind == "service":
        own = node.get_fully_qualified_name() + "/"
        entries = ((name, t) for name, t in node.get_service_names_and_types()
                   if not name.startswith(own))
    elif kind == "action":
        from rclpy.action.graph import get_action_names_and_types
        entries = get_action_names_and_types(node)
    else:
        raise ValueError("unexpected graph resource")
    return {name for name, _ in entries if not any(p.startswith("_") for p in name.split("/"))}


# Peer nodes can advertise their management services before their application
# endpoints. Show those names, but do not use them as an early-ready signal.
MANAGEMENT = ("/describe_parameters", "/get_parameter_types", "/get_parameters",
              "/list_parameters", "/set_parameters", "/set_parameters_atomically",
              "/get_type_description", "/get_logger_levels", "/set_logger_levels")
SYSTEM_TOPICS = {"/rosout", "/parameter_events"}


def has_application(kind, current):
    if kind == "service":
        return any(not name.endswith(MANAGEMENT) for name in current)
    if kind == "topic":
        return bool(current - SYSTEM_TOPICS)
    return bool(current)


def settled(kind, current, age, stable):
    if age >= 1.15:
        return True
    # A lone listener is common while another participant is still joining.
    # Use the remaining observation window, without extending either deadline.
    if kind == "node" and len(current) == 1:
        return False
    minimum = {"node": 1., "service": .75}.get(kind, .40)
    return age >= minimum and stable >= .20 and has_application(kind, current)


def needs_rejoin(kind, current, hint):
    if kind == "node":
        # A recent application topic merits another attempt when only a
        # listener is visible. Never use another domain's node names.
        return hint and len(current) <= 1
    if kind == "topic":
        # Our observers disable rosout. Seeing it in this domain indicates
        # another participant, even without a preceding cancelled lookup.
        return (hint or "/rosout" in current) and not has_application(kind, current)
    return False


def discovery_node(context=None, suffix=""):
    return rclpy.create_node("blueberry_discovery_" + str(os.getpid()) + suffix,
                             context=context, start_parameter_services=False,
                             enable_rosout=False, use_global_arguments=False)


def add_observer(stack, suffix):
    # A separate DDS participant can receive a peer announcement that the
    # first participant missed. Keep the existing views until the same deadline.
    from rclpy.context import Context
    context = Context()
    context.init(args=[])
    stack.callback(context.try_shutdown)
    peer = discovery_node(context, suffix)
    stack.callback(peer.destroy_node)
    return peer


def snapshot(nodes, kind):
    current = set()
    for node in nodes:
        current.update(names(node, kind))
    # Each observer may see the other one's node and management services.
    if len(nodes) > 1 and kind in ("node", "service"):
        own = {n.get_fully_qualified_name() for n in nodes}
        if kind == "node":
            current -= own
        else:
            current = {name for name in current if name.rpartition("/")[0] not in own}
    return current


def emit(nodes, kind, current, include_related):
    # Leave space for middleware warnings under the process output cap.
    # The requested resource always takes precedence over related resources.
    remaining = 192 * 1024
    count = 0

    def write(values, prefix):
        nonlocal remaining, count
        for name in sorted(values):
            if not name.isascii() or not name.isprintable() or len(name) > 256:
                continue
            size = len(prefix) + len(name) + 1
            if count >= 4096 or (prefix and size > remaining):
                return False
            print(prefix + name)
            count += 1
            remaining -= size
        return True

    if not write(current, "") or not include_related or not has_application(kind, current):
        return
    # A second short-lived participant can miss an announcement that was
    # visible here. Read the same participants' local graph before teardown.
    # No additional process, subscription or user-supplied filter.
    resources = ("topic", "service") if kind == "node" else ("node",)
    for resource in resources:
        if count >= 4096 or remaining <= 0 or cancelled():
            break
        try:
            related = snapshot(nodes, resource)
        except (AttributeError, RuntimeError, OSError):
            continue
        if resource == "topic":
            related -= SYSTEM_TOPICS
        elif resource == "service":
            # Parameter and logger services may be announced before the
            # application. They are only useful in a direct service query.
            related = {name for name in related if not name.endswith(MANAGEMENT)}
        if not write(related, resource + "\t"):
            break


def cancelled():
    # Only the Rust observer launch provides this pipe. Never sample
    # interactive input. EOF lets both contexts leave via their finally blocks.
    return cancel_on_eof and bool(select.select([0], [], [], 0)[0])


def observe(node, kind, *, started=None, include_related=False):
    # The parent bounds the whole process, including imports and shutdown.
    start = changed = time.monotonic()
    # Seeing only system topics after one stability window is not evidence
    # that discovery is complete, even when the first participant started
    # quickly. Leave time for a late endpoint on the second participant.
    backup_after = .20 if kind == "topic" else .50
    # Stagger the last join earlier for cancelled topic lookups, too.
    # A fresh participant can spend several spins joining the domain.
    rejoin_after = .48 if rejoining else .60
    # A topic observer saw multiple nodes within the last half second.
    # Waiting for a missing publisher can outlive that independent view
    # even when the new participants already see a lone listener.
    recent = (kind == "node" and rejoining and fresh_nodes and started is not None
              and start - started <= .40)
    # After an empty view only the final participant may receive a late
    # publisher announcement. Bring its handshake forward within the same
    # budget, unless startup was slow or another participant is visible.
    empty = (kind == "topic" and after_empty_topic and started is not None
             and start - started <= .40)
    early_after = rejoin_after
    rejoin_until = None
    previous = set()
    nodes = [node]
    attempted = False
    attempted_rejoin = False
    with ExitStack() as stack:
        while not cancelled():
            current = snapshot(nodes, kind)
            now = time.monotonic()
            if empty and ("/rosout" in current or has_application(kind, current)):
                empty = False
            if recent and (len(current) > 1 or (previous and current != previous)):
                # Never shorten after a node disappeared or was replaced.
                recent = False
            if current != previous:
                previous = current
                changed = now
            # If import/initialization was slow, return an already stable
            # application result before teardown hits the parent deadline.
            # Require three successful joins, one second of observation
            # and a stable, incomplete view. The last join still gets its
            # usual post-join interval. Only the parent may supply peers.
            stable = now - changed
            partial = recent and rejoin_until is not None and now - start >= 1. and stable >= .20
            if (rejoin_until is not None and now < rejoin_until
                    and (partial or now - start >= 1.15)
                    and needs_rejoin(kind, current, rejoining)):
                # A listener or system topic alone is not the publisher.
                # Check cancellation between spins and keep the teardown reserve.
                rclpy.spin_once(node, timeout_sec=min(.04, rejoin_until - now))
                continue
            closing = (started is not None and now - started >= 1.60
                       and now - start >= .40 and stable >= .20 and has_application(kind, current))
            if closing or partial or settled(kind, current, now - start, stable):
                mark("snapshot")
                emit(nodes, kind, current, include_related)
                return
            # A visible node can be a long-lived listener. It tells us
            # nothing about whether this participant saw the publisher.
            # Consult a second view within the existing node settle time,
            # without passing the user's filter to the discovery process.
            # Normally offset node handshakes by two spin intervals.
            # With recent peers use one, leaving the final participant
            # its announcement window even if the second join is slow.
            peer_after = .12 if empty else backup_after
            if kind == "node":
                peer_after = .04 if recent else .08
            join_after = early_after if empty else rejoin_after
            if (not attempted and peer_after <= now - start < .85
                    and (kind == "node" or not has_application(kind, current))):
                if cancelled():
                    return
                attempted = True
                mark("second")
                try:
                    nodes.append(add_observer(stack, "_peer"))
                    if empty and time.monotonic() - start <= .24:
                        # Stagger by at least 80 ms. A slow peer keeps
                        # the regular schedule, including the teardown reserve.
                        early_after = .32
                except (ImportError, AttributeError, RuntimeError, OSError):
                    # Some middleware permits only one context. Keep sampling
                    # the original observer if a second one is unavailable.
                    pass
                mark("resumed")
                if recent:
                    # Participant creation can itself span several spins.
                    continue
            # One final staggered join at most, even if creation fails.
            elif (not attempted_rejoin and len(nodes) == 2
                  and (.20 if recent else join_after) <= now - start < .80
                  and started is not None and now - started < 1.10
                  and needs_rejoin(kind, current, rejoining)):
                attempted_rejoin = True
                if cancelled():
                    return
                mark("rejoin")
                try:
                    nodes.append(add_observer(stack, "_rejoin"))
                    if rejoining:
                        # Even a fast topic rejoin may still
                        # have no application endpoints at the normal cutoff.
                        # Use the remaining observation budget only while
                        # that view is incomplete. Keep the teardown reserve.
                        rejoin_until = min(start + 1.25, started + 1.60)
                        if kind == "node":
                            rejoin_until = min(rejoin_until, time.monotonic() + .60)
                    mark("joined")
                except (ImportError, AttributeError, RuntimeError, OSError):
                    pass
                mark("resumed")
            timeout = .04
            if empty and not attempted_rejoin and len(nodes) == 2:
                remaining = early_after - (time.monotonic() - start)
                if remaining > 0:
                    timeout = min(timeout, remaining)
            rclpy.spin_once(node, timeout_sec=timeout)


def run(kind):
    if cancelled():
        return
    mark("init")
    rclpy.init(args=[])
    try:
        if cancelled():
            return
        mark("participant")
        observer = discovery_node()
        try:
            mark("observation")
            observe(observer, kind, started=STARTED, include_related=True)
        finally:
            mark("teardown")
            observer.destroy_node()
    finally:
        rclpy.try_shutdown()


if __name__ == "__main__":
    run(sys.argv[1])
    mark("exit")
    if progress is not None:
        progress.close()
