"""Single bounded graph observation, embedded by ros_graph.rs on Linux."""
import os
import sys
import time

# -I excludes the current directory, PYTHONPATH and user site packages.
# The parent retained only canonical paths from the active system distro.
if __name__ == "__main__":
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


def settled(kind, current, age, stable):
    if age >= 1.15:
        return True
    if stable < .20:
        return False
    if kind == "service":
        return age >= .75 and any(not name.endswith(MANAGEMENT) for name in current)
    if kind == "node":
        # A quiet listener is a valid result but may be the first peer to arrive.
        return age >= 1.0 and bool(current)
    return age >= .40 and bool(current - {"/rosout", "/parameter_events"})


def observe(node, kind):
    # Every new participant must discover its peers. A single fixed-time
    # sample can be empty while DDS is still exchanging endpoint data.
    start = changed = time.monotonic()
    previous = set()
    while True:
        current = names(node, kind)
        now = time.monotonic()
        if current != previous:
            previous = current
            changed = now
        if settled(kind, current, now - start, now - changed):
            for name in sorted(current)[:4096]:
                if "\n" not in name and "\r" not in name:
                    print(name)
            return
        rclpy.spin_once(node, timeout_sec=.04)


if __name__ == "__main__":
    rclpy.init(args=[])
    try:
        observer = rclpy.create_node("blueberry_discovery_" + str(os.getpid()),
                                     start_parameter_services=False, enable_rosout=False,
                                     use_global_arguments=False)
        try:
            observe(observer, sys.argv[1])
        finally:
            observer.destroy_node()
    finally:
        rclpy.try_shutdown()
