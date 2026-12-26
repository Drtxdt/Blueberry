"""Isolated 120x30 Windows ConPTY session shared by the two PowerShell studies."""

import os
import queue
import subprocess
import threading
import time

from conpty_stream import terminal_text, visible_rows


def clean_environment(home, sh, peer, lang):
    env = {
        k: os.environ[k]
        for k in [
            "SYSTEMROOT",
            "WINDIR",
            "COMSPEC",
            "SYSTEMDRIVE",
            "PATHEXT",
            "PROCESSOR_ARCHITECTURE",
            "NUMBER_OF_PROCESSORS",
            "PROGRAMFILES",
            "PROGRAMDATA",
            "COMMONPROGRAMFILES",
        ]
        if k in os.environ
    }
    for k in [
        "TMP",
        "TEMP",
        "APPDATA",
        "LOCALAPPDATA",
        "USERPROFILE",
        "HOME",
        "BLUEBERRY_DEV_HOME",
    ]:
        d = home / k
        d.mkdir()
        env[k] = str(d)
    env.update(
        PATH=str(sh.parent) + ";" + os.environ["SYSTEMROOT"] + r"\System32",
        BLUEBERRY_NO_HISTORY="1",
        POWERSHELL_UPDATECHECK="Off",
        POWERSHELL_TELEMETRY_OPTOUT="1",
        TERM="xterm-256color",
        BLUEBERRY_LANG=lang,
        IS_PEER=str(int(peer)),
        CAPTURE=str(home / "lines"),
        READY=str(home / "ok"),
    )
    return env


class ConPTY:
    def __init__(self, home, peer, relay, cmd, env):
        import pyte

        self.received = 0
        self.frame_ns = 0
        self.home = home
        self.peer = peer
        self.scr = pyte.Screen(120, 30)
        self.stream = pyte.Stream(self.scr)
        self.count = 0
        self.frames = 0
        self.lastview = []
        self.part = ""
        self.lines = home / "lines"
        self.q = queue.Queue()
        self.proc = subprocess.Popen(
            [str(relay), *cmd],
            cwd=home,
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
        )
        self.scr.write_process_input = self.reply

        def read():
            try:
                for txt in terminal_text(self.proc.stdout):
                    self.q.put((time.perf_counter_ns(), txt))
            except (OSError, ValueError) as error:
                self.q.put((time.perf_counter_ns(), error))
            finally:
                self.q.put((time.perf_counter_ns(), None))

        self.th = threading.Thread(target=read, daemon=True)
        self.th.start()

    def view(self):
        from wcwidth import wcwidth

        return list(visible_rows(self.scr, wcwidth))

    def pump(self, timeout):
        try:
            self.received, chunk = self.q.get(timeout=max(0, timeout))
        except queue.Empty:
            return False
        if isinstance(chunk, Exception):
            raise chunk
        if chunk is None:
            raise EOFError("Terminal ended before the comparison completed")
        if self.peer:
            self.stream.feed(chunk)
        else:
            end = "\x1b]1337;BlueberryFrame\x07"
            chunk = self.part + chunk
            self.part = ""
            while end in chunk:
                part, chunk = chunk.split(end, 1)
                self.stream.feed(part + end)
                self.frames += 1
                self.frame_ns = self.received
                self.lastview = self.view()
            for i in range(min(len(end) - 1, len(chunk)), 0, -1):
                if chunk.endswith(end[:i]):
                    self.part = chunk[-i:]
                    chunk = chunk[:-i]
                    break
            if chunk:
                self.stream.feed(chunk)
        return True

    def reply(self, txt):
        # pyte parses even a cursor request split across pipe reads.
        self.send(txt.replace("\x9b", "\x1b["))

    def wait(self, test, seconds=2):
        end = time.perf_counter() + seconds
        while time.perf_counter() < end:
            if test():
                return True
            self.pump(min(0.015, end - time.perf_counter()))
        return test()

    def drain(self, seconds):
        end = time.perf_counter() + seconds
        while time.perf_counter() < end:
            self.pump(end - time.perf_counter())

    def settled(self):
        # Let already queued redisplays reach the observed screen. We measure
        # buffer correctness, not time. A missing target stays in the results.
        stop = time.monotonic() + 1.0
        while time.monotonic() < stop and self.pump(0.09):
            pass

    def send(self, txt):
        t = time.perf_counter_ns()
        self.proc.stdin.write(txt.encode("utf-8"))
        self.proc.stdin.flush()
        return t

    def close(self):
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=10)
            if self.proc.returncode:
                raise RuntimeError(f"ConPTY relay exited with {self.proc.returncode}")
        finally:
            if self.proc.poll() is None:
                self.proc.kill()
                self.proc.wait()
            self.th.join(timeout=2)
            self.proc.stdout.close()
