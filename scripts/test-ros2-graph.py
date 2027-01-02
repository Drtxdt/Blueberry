"""Exercise the production Bash adapter and the real, isolated ROS graph.

Run under a sourced system ROS environment in a network-isolated container
or with ROS_LOCALHOST_ONLY=1 and an unused domain. No user files are edited.
"""
import argparse
import contextlib
from concurrent.futures import ThreadPoolExecutor
import fcntl
import hashlib
import json
import os
from pathlib import Path
import pty
import re
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time

ANSI = re.compile(rb"\x1b(?:\[[0-?]*[ -/]*[@-~]|\].*?(?:\x07|\x1b\\)|[=>78])")
PROMPT = b"bb> "
INIT = r"""
PS1='bb> '
unset HISTFILE
printf %s "$BLUEBERRY_EDITOR_SOCKET" > "$HOME/editor"
printf %s "$BASHPID" > "$HOME/shell-pgid"
_bb_read() {
    printf '%s\0%s' "$READLINE_POINT" "$READLINE_LINE" > "$HOME/line"
    printf '\033]9009;read\007' >/dev/tty
}
bind -x '"\e[21~":_bb_read'
"""
NODE = """
import rclpy
from std_msgs.msg import String
from std_srvs.srv import Trigger
rclpy.init()
n = rclpy.create_node("bb_orchid_node")
publisher = n.create_publisher(String,"/bb_orchid_topic",10)
service = n.create_service(Trigger,"/bb_orchid_service",lambda q,r:r)
try:
    from example_interfaces.action import Fibonacci
except ModuleNotFoundError as exc:
    if exc.name != 'example_interfaces':
        raise
    action = None  # Minimal ros-core images have no action definitions.
else:
    from rclpy.action import ActionServer
    action = ActionServer(n, Fibonacci, '/bb_orchid_action', lambda goal: Fibonacci.Result())
print('action' if action is not None else 'started',flush=True)
try:
    rclpy.spin(n)
except (KeyboardInterrupt,rclpy.executors.ExternalShutdownException):
    pass
finally:
    if action is not None:
        action.destroy()
    n.destroy_node()
    rclpy.try_shutdown()
"""


def native_visible():
    cli = Path("/opt/ros")/os.environ["ROS_DISTRO"]/"bin/ros2"
    actual = subprocess.check_output(
        [cli, "topic", "list", "--no-daemon", "--spin-time", "0.60"], timeout=4)
    return b"/bb_orchid_topic" in actual.splitlines()


def node_diagnostic(listener):
    # Failure-only diagnostic. Topic readiness alone cannot tell us if two
    # native node observers can see the publisher. Do not log graph names.
    cli = Path("/opt/ros")/os.environ["ROS_DISTRO"]/"bin/ros2"
    established = ("bb_orchid_node", "/") in listener.get_node_names_and_namespaces()
    actual = subprocess.check_output(
        [cli, "node", "list", "--no-daemon", "--spin-time", "0.60"], timeout=4)
    service = any(name == "/bb_orchid_service" for name, _ in listener.get_service_names_and_types())
    return dict(listener_node=established, listener_service=service,
                cli_node=b"/bb_orchid_node" in actual.splitlines())


def wait_for_graph(listener):
    import rclpy
    start = time.monotonic()
    checks = []
    parallel = False
    # Keep the same 600 ms observation and the ten-second readiness deadline.
    # Serial CLI invocations can reuse the same DDS participant index. If
    # only the long-lived listener has seen the publisher, overlap the next
    # pair of native observers so they occupy separate participant slots.
    with ThreadPoolExecutor(max_workers=2) as pool:
        while time.monotonic() < start + 10 and len(checks) < 9:
            rclpy.spin_once(listener, timeout_sec=.1)
            count = min(2 if parallel else 1, 9 - len(checks))
            probes = [pool.submit(native_visible) for _ in range(count)]
            found = [probe.result() for probe in probes]
            steady = listener.count_publishers("/bb_orchid_topic")
            elapsed = time.monotonic() - start
            checks.extend(dict(cli=value, listener=steady, concurrent=count, elapsed_ms=round(elapsed * 1000))
                          for value in found)
            if steady and any(found) and elapsed <= 10:
                return dict(resource="native_precondition", elapsed_ms=round(elapsed * 1000), attempts=checks,
                            loopback_peer=os.environ.get("ROS_STATIC_PEERS") == "127.0.0.1")
            parallel = bool(steady) and not any(found)
    raise AssertionError(("Publisher not visible to native ROS", checks))


@contextlib.contextmanager
def observer():
    # Readiness is a real second ROS participant discovering the publisher.
    # A process that merely created its node need not be visible to DDS yet.
    import rclpy
    rclpy.init()
    n = rclpy.create_node("bb_listener")
    try:
        # All fresh CLI processes have exited before any Blueberry query.
        ready = wait_for_graph(n)
        try:
            yield ready
        except Exception:
            # Diagnose discovery by a fresh vs established DDS participant.
            # Never retry a menu or mask the original failure.
            print(json.dumps(ready), file=sys.stderr)
            try:
                print(json.dumps(dict(listener=n.count_publishers("/bb_orchid_topic"),
                                      cli=native_visible())), file=sys.stderr)
            except Exception as diagnostic:
                print("Secondary ROS probe failed", type(diagnostic).__name__, file=sys.stderr)
            try:
                print(json.dumps(node_diagnostic(n)), file=sys.stderr)
            except Exception as diagnostic:
                print("Node diagnostic failed", type(diagnostic).__name__, file=sys.stderr)
            raise
    finally:
        n.destroy_node()
        rclpy.try_shutdown()


@contextlib.contextmanager
def graph(root):
    with subprocess.Popen([sys.executable, "-B", "-c", NODE], cwd=root,
                          stdout=subprocess.PIPE, text=True) as proc:
        try:
            assert select.select([proc.stdout], [], [], 10)[0]
            status = proc.stdout.readline().strip()
            assert status in ("started", "action"), status
            yield status == "action"
        finally:
            proc.send_signal(signal.SIGINT)
            try:
                proc.wait(4)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


class Shell:
    def __init__(self, exe, root):
        self.root = root
        self.events = []
        self.menu_warning = False
        (root/".bashrc").write_text(INIT)
        # Do not let user Python files shadow system graph modules.
        project = root/"project"
        project.mkdir()
        (project/"rclpy.py").write_text("raise RuntimeError('workspace module imported')\n")
        self.config = root/"settings.toml"
        self.configure(None)
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.chdir(project)
            signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGINT})
            signal.signal(signal.SIGINT, signal.SIG_DFL)
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 36, 130, 0, 0))
            env = dict(os.environ, SHELL="/bin/bash", TERM="xterm-256color",
                       HISTFILE="/dev/null", PS1="bb> ", BLUEBERRY_NO_HISTORY="1")
            os.execve(exe, [exe, "--config", str(self.config), "run",
                            "--integration", "enhanced", "--shell", "bash"], env)

    def configure(self, enabled, manual=False):
        tmp = self.root/"next.toml"
        cfg = "schema_version=2\n[learning]\nenabled=false\n[history]\nprivate=true\n"
        if enabled is not None:
            cfg += "[tools.ros2]\nlive_discovery="+str(enabled).lower()+"\n"
            if manual:
                cfg += 'resources="manual"\n'
        tmp.write_text(cfg)
        tmp.replace(self.config)

    def receive(self, needle=None, timeout=4):
        end = time.monotonic()+timeout
        data = b""
        while time.monotonic() < end:
            if not select.select([self.fd], [], [], max(0, end-time.monotonic()))[0]:
                break
            data += os.read(self.fd, 65536)
            if needle and (needle in data or needle in ANSI.sub(b"", data)):
                break
        self.menu_warning |= b"automatic menu unavailable" in data
        if needle and needle not in data and needle not in ANSI.sub(b"", data):
            raise AssertionError((needle, ANSI.sub(b"", data)[-500:],
                                  self.report.read_text() if hasattr(self, "report")
                                  and self.report.exists() else None))
        return data

    def failure_state(self):
        # Observe only. In particular no extra key, retry or wait: a later
        # edit could hide a missing request at the previous prompt.
        state = {
            "resource": "editor_diagnostic",
            "menu_warning": self.menu_warning,
            "previous": self.events[-1:] or [],
        }
        if hasattr(self, "socket"):
            state.update(editor_socket=self.socket.is_socket(),
                         overlay_input=self.socket.with_name("overlay.in").is_fifo(),
                         overlay_output=self.socket.with_name("overlay.out").is_fifo(),
                         report_present=self.report.is_file())
        try:
            state["shell_foreground"] = os.tcgetpgrp(self.fd) == int((self.root/"shell-pgid").read_text())
            state["canonical"] = bool(termios.tcgetattr(self.fd)[3] & termios.ICANON)
        except (OSError, ValueError, termios.error):
            pass
        return state

    def start(self):
        self.receive(PROMPT)
        self.socket = Path((self.root/"editor").read_text())
        self.report = self.socket.with_name("ros2.json")

    def clear(self):
        os.write(self.fd, b"\x03")
        self.receive(PROMPT)
        self.receive(timeout=.06)

    def domain(self, domain):
        os.write(self.fd, f"export ROS_DOMAIN_ID={domain}\r".encode())
        self.receive(PROMPT)
        self.receive(timeout=.08)

    def query(self, line, expected, live=False):
        self.receive(timeout=.06)
        os.write(self.fd, line.encode())
        label = expected.split()[-1].encode()
        self.receive(label)
        if live:
            self.event("ready")
            assert self.events[-1]["refresh_sent"] is True, self.events[-1]
            if self.events[-1]["resource"] == "topic":
                event = self.events[-1]
                assert event["application_topics"] + event["additional_topics"] > 0, event
            if self.events[-1]["resource"] == "service":
                event = self.events[-1]
                assert event["observed"] + event["additional_services"] > 0, event
            if self.events[-1]["resource"] == "node":
                event = self.events[-1]
                assert event["observed"] + event["additional_nodes"] > 0, event
        os.write(self.fd, b"\t\x1b[21~")
        self.receive(b"\x1b]9009;read\x07")
        point, text = (self.root/"line").read_bytes().split(b"\0")
        assert text.rstrip() == expected.encode() and int(point) == len(text), (point, text)
        self.clear()

    def event(self, expected):
        end = time.monotonic()+4
        while time.monotonic() < end:
            try:
                obj = json.loads(self.report.read_bytes())
                if obj["status"] == expected:
                    keys = {"resource", "elapsed_ms", "status", "observed", "refresh_sent"}
                    if obj["resource"] == "topic":
                        keys |= {"topic_after_cancel", "topic_after_empty", "topic_after_node"}
                        assert type(obj["topic_after_node"]) is bool
                        assert type(obj["topic_after_cancel"]) is bool
                        assert type(obj["topic_after_empty"]) is bool
                        assert not (obj["topic_after_cancel"] and obj["topic_after_empty"])
                    if expected == "ready" and obj["resource"] == "topic":
                        keys |= {"application_topics", "additional_topics"}
                        assert 0 <= obj["application_topics"] <= obj["observed"]
                        assert 0 <= obj["additional_topics"] <= 4096 - obj["observed"]
                        if obj["additional_topics"]:
                            assert obj["topic_after_node"]
                    if expected == "ready" and obj["resource"] == "service":
                        keys.add("additional_services")
                        assert 0 <= obj["additional_services"] <= 4096 - obj["observed"]
                    if expected == "ready" and obj["resource"] == "node":
                        keys |= {"additional_nodes", "related_nodes_age_ms", "node_after_topic",
                                 "fresh_nodes_hint"}
                        assert 0 <= obj["additional_nodes"] <= 4096 - obj["observed"]
                        age = obj["related_nodes_age_ms"]
                        assert age is None or (type(age) is int and age >= 0)
                        assert not obj["additional_nodes"] or (age is not None and age < 2000)
                        assert type(obj["node_after_topic"]) is bool
                        assert type(obj["fresh_nodes_hint"]) is bool
                        if obj["fresh_nodes_hint"]:
                            assert obj["node_after_topic"] and age is not None
                    if obj["resource"] == "topic" or (expected == "ready" and obj["resource"] == "node"):
                        keys |= {"rejoin_started_ms", "rejoin_joined_ms"}
                        start, joined = obj["rejoin_started_ms"], obj["rejoin_joined_ms"]
                        if start is not None:
                            if obj["resource"] == "node":
                                assert obj["node_after_topic"]
                            assert type(start) is int and 0 <= start <= 2000
                        if joined is not None:
                            assert start is not None and type(joined) is int and start <= joined <= 2000
                    if expected == "discarded" and "last_stage" in obj:
                        keys |= {"last_stage", "stage_started_ms"}
                        assert obj["last_stage"] in {
                            "imports", "init", "participant", "observation", "second",
                            "rejoin", "joined", "resumed", "snapshot", "teardown", "exit",
                        }
                        assert type(obj["stage_started_ms"]) is int
                        assert 0 <= obj["stage_started_ms"] <= 2000
                    assert set(obj) == keys
                    if expected == "ready":
                        assert 0 <= obj["observed"] <= 4096
                    else:
                        assert obj["observed"] is None
                    if expected == "discarded":
                        assert obj["refresh_sent"] is False
                    self.events.append(obj)
                    self.report.unlink()
                    return
            except (FileNotFoundError, ValueError):
                pass
            time.sleep(.025)
        raise AssertionError((expected, self.report.read_bytes() if self.report.exists() else None))

    def missing(self, disabled=False):
        os.write(self.fd, b"ros2 topic echo /bb_or")
        if disabled:
            data = self.receive(timeout=.9)
            assert not self.report.exists(), "disabled discovery started a query"
        else:
            self.event("ready")
            assert self.events[-1]["additional_topics"] == 0, self.events[-1]
            data = self.receive(timeout=.2)
        assert b"/bb_orchid_topic" not in ANSI.sub(b"", data), "stale topic"
        self.clear()

    def explain_missing_topic(self, message):
        # Re-open the just-observed graph with a nonmatching prefix.
        # The explanation must be visible in the manual menu, not selectable
        # as a completion, and Esc must restore the untouched editor.
        original = b"ros2 topic echo /bb_no_such_prefix"
        os.write(self.fd, original + b"\x1b[17~")
        data = self.receive(message.encode())
        assert b"/bb_orchid_topic" not in ANSI.sub(b"", data)
        os.write(self.fd, b"\x1b")
        self.receive(b"\x1b[?1049l")
        self.receive(timeout=.12)
        os.write(self.fd, b"\x1b[21~")
        self.receive(b"\x1b]9009;read\x07")
        point, text = (self.root/"line").read_bytes().split(b"\0")
        assert text == original and int(point) == len(original)
        self.clear()

    def revoke_open_menu(self):
        self.configure(True, manual=True)
        os.write(self.fd, b"ros2 topic echo /bb_or")
        data = self.receive(timeout=.4)
        assert b"bb_orchid_topic" not in ANSI.sub(b"", data)
        assert not self.report.exists()
        os.write(self.fd, b"\x1b[17~")
        self.receive(b"/bb_orchid_topic")
        self.event("ready")
        assert self.events[-1]["topic_after_cancel"]
        self.configure(False)
        self.receive("实时发现已关闭".encode())
        os.write(self.fd, b"\x1b")
        self.receive(b"\x1b[?1049l")
        self.receive(timeout=.12)
        os.write(self.fd, b"\x1b[21~")
        self.receive(b"\x1b]9009;read\x07")
        assert (self.root/"line").read_bytes().split(b"\0")[1] == b"ros2 topic echo /bb_or"
        self.clear()

    def close(self):
        os.close(self.fd)
        end = time.monotonic()+3
        while not os.waitpid(self.pid, os.WNOHANG)[0]:
            if time.monotonic() >= end:
                os.kill(self.pid, signal.SIGKILL)
                os.waitpid(self.pid, 0)
                raise AssertionError("shell did not stop")
            time.sleep(.02)


def exercise(exe, root, *, require_action=False):
    shell = Shell(exe, root)
    try:
        shell.start()
        shell.missing(disabled=True)
        shell.query("ros2 topic ec", "ros2 topic echo")
        shell.query("ros2 topic echo --on", "ros2 topic echo --once")
        shell.query("ros2 topic echo --qos-reliability rel", "ros2 topic echo --qos-reliability reliable")
        shell.query("ros2 pkg create --build-type ament_p", "ros2 pkg create --build-type ament_python")
        shell.query("ros2 interface show std_msgs/msg/Str", "ros2 interface show std_msgs/msg/String")
        shell.query("ros2 pkg prefix std_ms", "ros2 pkg prefix std_msgs")
        assert not shell.report.exists()
        shell.configure(True)
        with graph(root) as has_action, observer() as ready:
            shell.events.append(ready)
            if require_action:
                assert has_action, "requested action test has no example_interfaces"
            # Cover both a cold node lookup and switching from a topic
            # to its publisher. Neither query may rely on a daemon.
            shell.query("ros2 node info /bb_or", "ros2 node info /bb_orchid_node", True)
            assert not shell.events[-1]["node_after_topic"]
            assert not shell.events[-1]["fresh_nodes_hint"]
            shell.query("ros2 topic echo /", "ros2 topic echo /bb_orchid_topic", True)
            assert not shell.events[-1]["topic_after_cancel"]
            assert not shell.events[-1]["topic_after_empty"]
            shell.explain_missing_topic("请缩短前缀")
            shell.query("ros2 topic echo /bb_orchid_topic std_msgs/msg/Str",
                        "ros2 topic echo /bb_orchid_topic std_msgs/msg/String")
            shell.query("ros2 node info /bb_or", "ros2 node info /bb_orchid_node", True)
            shell.query("ros2 service type /bb_orchid_s", "ros2 service type /bb_orchid_service", True)
            if has_action:
                shell.query("ros2 action info /bb_or", "ros2 action info /bb_orchid_action", True)
            shell.domain(72)
            shell.missing()
            shell.explain_missing_topic("未发现应用话题")
            shell.domain(71)
            shell.query("ros2 topic echo /bb_or", "ros2 topic echo /bb_orchid_topic", True)
            assert shell.events[-1]["topic_after_empty"]
            assert not shell.events[-1]["topic_after_node"]
            assert not shell.events[-1]["topic_after_cancel"]
            os.write(shell.fd, b"ros2 node info /bb_or")
            time.sleep(.12)
            shell.configure(False)
            shell.event("discarded")
            assert b"/bb_orchid_node" not in ANSI.sub(b"", shell.receive(timeout=.5))
            shell.clear()
            shell.missing(disabled=True)
            shell.revoke_open_menu()
            shell.query("ros2 interface show std_srvs/srv/Trig",
                        "ros2 interface show std_srvs/srv/Trigger")
        shell.configure(True)
        time.sleep(2.1)
        shell.missing()
        os.write(shell.fd, b"export ROS_SECURITY_STRATEGY=Enforce\r")
        shell.receive(PROMPT)
        shell.receive(timeout=.08)
        os.write(shell.fd, b"ros2 topic echo /bb_or")
        shell.event("not-sourced")
        shell.clear()
        shell.query("ros2 topic ec", "ros2 topic echo")
        return shell.events
    except Exception:
        print(json.dumps(shell.failure_state()), file=sys.stderr)
        raise
    finally:
        shell.close()


if __name__ == "__main__":
    arg = argparse.ArgumentParser(description=__doc__)
    arg.add_argument("exe", type=Path)
    arg.add_argument("--require-action", action="store_true")
    options = arg.parse_args()
    exe = options.exe.resolve(strict=True)
    assert os.environ["ROS_DISTRO"] in ("humble","jazzy","lyrical")
    with tempfile.TemporaryDirectory(prefix="bb-ros-") as base:
        os.environ.update(HOME=base, ROS_HOME=base, ROS_DOMAIN_ID="71",
                          XDG_CONFIG_HOME=base+"/.config",
                          XDG_CACHE_HOME=base+"/cache", LANG="C.UTF-8", LC_ALL="C.UTF-8")
        if os.environ["ROS_DISTRO"] == "humble":
            os.environ["ROS_LOCALHOST_ONLY"] = "1"
        else:
            os.environ.pop("ROS_LOCALHOST_ONLY", None)
            os.environ["ROS_AUTOMATIC_DISCOVERY_RANGE"] = "LOCALHOST"
            # The isolated test container has only lo. Supply a loopback
            # unicast peer to all participants, including the native CLI,
            # so discovery need not depend on a multicast-capable interface.
            os.environ.setdefault("ROS_STATIC_PEERS", "127.0.0.1")
        events = exercise(str(exe), Path(base), require_action=options.require_action)
    print(json.dumps(dict(sha256=hashlib.sha256(exe.read_bytes()).hexdigest(),
                          distro=os.environ["ROS_DISTRO"], events=events)))
