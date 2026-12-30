"""Exercise real Unix line editors through a PTY. No user startup files."""
import argparse
import fcntl
import os
from pathlib import Path
import pty
import re
import select
import shutil
import signal
import struct
import sys
import tempfile
import termios
import time


def plain(data):
    return re.sub(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\].*?(?:\x07|\x1b\\)|[=>])", "", data.decode(errors="replace"))


# Wait for the new edit itself. Interrupts can arrive well before Zsh
# finishes running precmd, and echoed text need not reach the next BUFFER.
ZLE_READY = "\x1b]9009;empty-edit\x07"
ZLE_PROBE = r"""
_bb_empty_edit() {
    if [[ -z $BUFFER && $CURSOR == 0 ]]; then
        printf '\033]9009;empty-edit\007'
    else
        printf '\033]9009;dirty-edit\007'
    fi
}
autoload -Uz add-zle-hook-widget
add-zle-hook-widget line-init _bb_empty_edit
"""

ZLE_AUTOMATIC = r"""
_bb_check_edit() {
    print -rn -- "$CURSOR"$'\0'"$BUFFER" >| "$HOME/line" || return 1
    printf '\033]9009;checked\007'
}
zle -N _bb_check_edit
bindkey $'\e[21~' _bb_check_edit
git() { : >| "$HOME/executed"; printf 'UNEXPECTED=<%s>\n' "$@" }
"""


class Session:
    def __init__(self, exe, shell, root, auto=False, profile=False, width=100, config=""):
        cfg = root / "settings.toml"
        cfg.write_text("schema_version = 2\n"+config+"\n[learning]\nenabled=false\n[unix]\nautomatic=" +
                       ("true" if auto else "false") + "\n", encoding="utf8")
        self.data = bytearray()
        self.fish = shell == "fish"
        self.zsh = shell == "zsh"
        self.query_tail = b""
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            self.fd = 0
            self.resize(width)
            os.chdir(root)
            env = dict(PATH=os.environ["PATH"], HOME=str(root), TERM="xterm-256color",
                       LANG="C.UTF-8", LC_ALL="C.UTF-8", USER="tester", BLUEBERRY_NO_HISTORY="1",
                       XDG_CACHE_HOME=str(root/"cache"), XDG_CONFIG_HOME=str(root/"config"),
                       PS1="bb> ", PROMPT="bb> ", HISTFILE="/dev/null", SHELL=shutil.which(shell))
            argv = [exe, "--config", str(cfg), "run", "--integration", "enhanced", "--shell", shell]
            if not profile:
                argv.append("--no-profile")
            try:
                os.execve(exe, argv, env)
            except OSError as e:
                os.write(2, str(e).encode())
                os._exit(1)
        # Wait for the editor instead of assuming a fixed startup duration.
        if shell == "fish":
            self.poll(.5)
        else:
            self.expect("\x1b[?2004h", 8, raw=True)
        setup = ""
        if self.zsh:
            (root / "probe.zsh").write_text(ZLE_PROBE + (ZLE_AUTOMATIC if auto else ""))
            setup = 'source "$HOME/probe.zsh"; '
        self.send(setup + "printf 'BB%s\\n' READY\r")
        self.expect("BBREADY", 8)
        self.wait_prompt(.2)

    def wait_prompt(self, delay):
        if self.zsh:
            self.expect(ZLE_READY, raw=True)
        else:
            self.poll(delay)

    def resize(self, width):
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 28, width, 0, 0))

    def send(self, text):
        self.data.clear()
        os.write(self.fd, text.encode())

    def poll(self, timeout):
        until = time.monotonic() + timeout
        while (remaining := until-time.monotonic()) > 0:
            if not select.select([self.fd], [], [], remaining)[0]:
                break
            try:
                chunk = os.read(self.fd, 65536)
            except OSError:
                break
            if not chunk:
                break
            if self.fish:
                # Fish 4 can wait for the terminal's DA1 response before
                # accepting input. Queries may straddle PTY reads.
                stream = self.query_tail + chunk
                self.query_tail = stream[-3:]
                for _ in range(stream.count(b"\x1b[0c")):
                    os.write(self.fd, b"\x1b[?1;2c")
            self.data.extend(chunk)
        return plain(self.data)

    def expect(self, fragment, wait=4, raw=False):
        until = time.monotonic() + wait
        while time.monotonic() < until:
            text = self.poll(.035)
            if fragment in (self.data.decode(errors="replace") if raw else text):
                return text
        raise AssertionError(f"missing {fragment!r}, got {plain(self.data).replace(chr(9472),str())[-1050:]!r}")

    def cancel(self):
        self.send("\x03")
        self.wait_prompt(.2)

    def close(self):
        if self.zsh and sys.exc_info()[0] is not None:
            # Preserve the first failure if the editor has already died.
            self.hangup()
            return
        try:
            self.cancel()
            self.send("exit\r")
            self.poll(.18)
        finally:
            self.hangup()

    def hangup(self):
        os.close(self.fd)
        for _ in range(25):
            if os.waitpid(self.pid, os.WNOHANG)[0]:
                return
            time.sleep(.025)
        os.kill(self.pid, signal.SIGTERM)
        os.waitpid(self.pid, 0)


FISH_PROBE = (
    r"function __bb_native_line; commandline -b >$HOME/native-line; "
    r"and printf '\0' >>$HOME/native-line; end; "
    r"bind \e\[21~ __bb_native_line; and printf 'BB%s\n' FISHLINE" + "\r"
)


def fish_witness(session, root, key, name):
    # Fish and the asynchronous overlay can write to the same tty in the
    # middle of an OSC marker. Keep probe replies separate from the screen,
    # pump real terminal output, and wait for a complete, fresh record.
    witness = root / name
    witness.unlink(missing_ok=True)
    session.send(key)
    deadline = time.monotonic() + 4
    while time.monotonic() < deadline:
        session.poll(.035)
        try:
            data = witness.read_bytes()
        except FileNotFoundError:
            continue
        if data.endswith(b"\0"):
            assert b"\0" not in data[:-1], f"multiple Fish replies for {name}"
            return data[:-1].decode("utf-8")
    raise AssertionError(f"missing Fish reply for {name}")


def fish_line(session, root):
    # Queue the readback on the same editor after the preceding key. A
    # prediction or the suffix of a partially drawn completion is not proof
    # that Fish has returned from its native completer.
    line = fish_witness(session, root, "\x1b[21~", "native-line")
    assert line.endswith("\n"), "incomplete commandline output"
    return line[:-1]


def fish_partial_insert(exe):
    # Model a binding stopped after a cursor or a line write, before the
    # Fish trailer. No synthetic key is submitted as a command here.
    with tempfile.TemporaryDirectory(prefix="bb-fish-partial-") as name:
        root = Path(name)
        s = Session(exe, "fish", root, auto=True)
        try:
            s.send(r"function __bb_cut; begin; commandline -C; "
                   r"if test $argv[1] = line; commandline -b; end; "
                   r'end >"$__blueberry_in"; and printf "%s\0" "$argv[1]" >$HOME/cut; end; '
                   r"bind \e\[19~ '__bb_cut cursor'; bind \e\[20~ '__bb_cut line'; " + FISH_PROBE)
            s.expect("BBFISHLINE")
            for marker, key in (("cursor", "\x1b[19~"), ("line", "\x1b[20~")):
                s.send("git sw")
                s.expect("switch")
                assert fish_line(s, root) == "git sw"
                assert fish_witness(s, root, key, "cut") == marker
                s.send("i")
                s.expect("switch")
                s.expect("F7 ")
                assert fish_line(s, root) == "git swi"
                s.send("\t")
                assert fish_line(s, root).rstrip(" ") == "git switch"
                s.cancel()
                assert fish_line(s, root) == ""
            print("PASS fish next edit after partial cursor and line packets", flush=True)
        except BaseException:
            s.hangup()
            raise
        s.close()


def fish_orphan_reply(exe):
    # Lose the read side of a real Tab transaction. The normal worker
    # still sends its accepted edit to the private FIFO. Ctrl+C cancels
    # this line, then the next Tab must use only its own reply.
    with tempfile.TemporaryDirectory(prefix="blueberry-fish-reply-") as name:
        root = Path(name)
        s = Session(exe, "fish", root, auto=True)
        try:
            s.send(r"function __bb_nop; end; "
                   r"function __bb_orphan; set -l out $__blueberry_out; set -l seq $__blueberry_sequence; "
                   r"set -g __blueberry_out /dev/null; __blueberry_action take __bb_nop; "
                   r"set -g __blueberry_out $out; printf '%s %s\0' $seq $__blueberry_sequence >$HOME/orphan; end; "
                   r"bind \e\[20~ __bb_orphan; " + FISH_PROBE)
            s.expect("BBFISHLINE")
            assert fish_line(s, root) == ""

            def leave_reply():
                s.send("git sw")
                s.expect("switch")
                ids = fish_witness(s, root, "\x1b[20~", "orphan")
                before, after = map(int, ids.split())
                assert after == before + 1, "missing abandoned Tab request"
                assert fish_line(s, root) == "git sw"
                s.cancel()
                assert fish_line(s, root) == ""

            leave_reply()
            s.send("git log --one")
            s.expect("oneline")
            s.send("\t")
            line = fish_line(s, root)
            assert line.rstrip(" ") == "git log --oneline", f"Tab after cancellation left {line!r}"
            s.cancel()
            assert fish_line(s, root) == ""

            # The next request can have the same line and cursor, but a
            # different action. Retire two stale edits before moving down.
            leave_reply()
            leave_reply()
            s.send("git sw")
            s.expect("switch")
            s.send("\x1b[B")
            s.expect("2/2")
            assert fish_line(s, root) == "git sw"
            s.send("\t")
            line = fish_line(s, root)
            assert line.rstrip(" ") == "git show", f"Navigation used an abandoned edit: {line!r}"
            s.cancel()
            assert fish_line(s, root) == ""
            print("PASS fish Tab and navigation after abandoned replies and Ctrl+C", flush=True)
        finally:
            s.hangup()


def fish_cancel(exe, automatic):
    # A prompt that runs an external command can take SIGINT away from
    # the line editor. Exercise the gap immediately after leaving F6.
    with tempfile.TemporaryDirectory(prefix="blueberry-fish-cancel-") as name:
        root = Path(name)
        s = Session(exe, "fish", root, auto=automatic)
        try:
            s.send("function fish_prompt; command sleep 0.08; printf 'slow> '; end; "
                   "function git; printf 'UNEXPECTED_SUBMISSION'; end; " + FISH_PROBE)
            s.expect("BBFISHLINE")
            s.expect("slow> ")
            s.poll(.15)
            for key, width in (("\x03", 55), ("\x1b", 100)):
                s.send("git sw")
                s.poll(.15)
                s.send("\x1b[17~")
                s.expect("\x1b[?1049h", raw=True)
                s.expect("switch")
                s.resize(width)
                s.poll(.18)
                s.send(key)
                s.expect("\x1b[?1049l", raw=True)
                # No intervening edit, delay, or extra interrupt. Never
                # submit the command to find out if the buffer was cleared.
                s.cancel()
                after = fish_line(s, root)
                assert after == "", f"Ctrl+C after menu return left {after!r}"
            s.send("git sw")
            s.poll(.15)
            s.send("\x1b[17~")
            s.expect("\x1b[?1049h", raw=True)
            s.expect("switch")
            s.send("\x03")
            s.expect("\x1b[?1049l", raw=True)
            assert fish_line(s, root) == "git sw", "first Ctrl+C must only dismiss F6"
            s.cancel()
            assert fish_line(s, root) == ""
            print("PASS fish slow prompt / F6 cancellation / Ctrl+C", automatic, flush=True)
        finally:
            s.close()


def fish_handoff(exe, automatic):
    # Hold the end of the real binding open on a private pipe. Ctrl+C must
    # reach Fish's next read even when the shell is late returning to it.
    with tempfile.TemporaryDirectory(prefix="blueberry-fish-handoff-") as name:
        root = Path(name)
        release = root / "release"
        os.mkfifo(release, 0o600)
        s = Session(exe, "fish", root, auto=automatic)
        gate = os.open(release, os.O_RDWR | os.O_NONBLOCK)
        try:
            s.send(r"functions -c __blueberry_edit __bb_saved; "
                   r"function __blueberry_edit; __bb_saved $argv; "
                   r"printf 'ready\0' >$HOME/handoff; read -l resume <$HOME/release; end; "
                   r"set -gx BB_TEST_NAME placeholder; " + FISH_PROBE)
            s.expect("BBFISHLINE")
            assert fish_line(s, root) == ""
            initial = termios.tcgetattr(s.fd)
            for key, expected in (("\x1b", ""), ("\x03", ""), ("\x1b", "CUSTOM")):
                if expected:
                    s.send(r"bind \cc 'commandline -r CUSTOM'; printf 'BB%s\n' CUSTOM" + "\r")
                    s.expect("BBCUSTOM")
                s.send("echo $BB_TEST\x1b[17~")
                s.expect("\x1b[?1049h", raw=True)
                s.expect("BB_TEST_NAME")
                assert fish_witness(s, root, key, "handoff") == "ready"
                assert b"\x1b[?1049l" in s.data
                # Leave the binding blocked throughout cancel(), including
                # PTY delivery. The release must not race the line discipline.
                s.cancel()
                os.write(gate, b"go\n")
                after = fish_line(s, root)
                assert after == expected, f"Ctrl+C during menu return left {after!r}"
                assert termios.tcgetattr(s.fd) == initial, "Fish terminal attributes changed"
            print("PASS fish menu handoff / custom interrupt / tty restore", automatic, flush=True)
        finally:
            os.write(gate, b"go\n")
            os.close(gate)
            s.hangup()


def check(exe, shell):
    with tempfile.TemporaryDirectory(prefix="blueberry-pty-") as name:
        root = Path(name)
        (root/"native-tab-file").touch()
        (root/"select-A").touch()
        (root/"select-B").touch()
        (root/"package.json").write_text('{"scripts":{"build-web":"false","build-docs":"false"}}')
        s = Session(exe, shell, root)
        try:
            if shell == "fish":
                s.send(FISH_PROBE)
                s.expect("BBFISHLINE")
            s.send("echo native-tab-f\t")
            text = s.poll(.35)
            if shell == "fish":
                completed = fish_line(s, root)
                assert completed in ("echo native-tab-file", "echo native-tab-file "), repr(completed)
                text += plain(s.data)
            assert "Blueberry" not in text and "ile" in text, repr(text[-240:])
            s.cancel()
            if shell == "fish":
                after = fish_line(s, root)
                assert after == "", f"native Ctrl+C left {after!r}"
                s.send("function git; printf 'ARGV=<%s>\\n' $argv; end; functions -q git; and printf 'BB%s\\n' GITBOUND\r")
                s.expect("BBGITBOUND")
                s.send("function bbtestfunction; end; set -gx BB_TEST_NAME NEVEREXPOSE; "
                       "functions -q bbtestfunction; and printf 'BB%s\\n' FUNCTIONBOUND\r")
                s.expect("BBFUNCTIONBOUND")
            else:
                s.send("git() { printf 'ARGV=<%s>\\n' \"$@\"; }\r")
                s.wait_prompt(.18)
                # Split the literal so the command's own echo cannot signal readiness.
                prompt = "; PS1='BB''EDIT> '" if shell == "bash" else ""
                s.send("bbtestfunction() { :; }; export BB_TEST_NAME=NEVEREXPOSE" + prompt + "\r")
            if shell == "bash":
                s.expect("BBEDIT> ")
            else:
                s.wait_prompt(.2)
            for query,target in [("bbtestfun","bbtestfunction"),("echo $BB_TEST","BB_TEST_NAME"),("ls --hum","--human-readable")]:
                s.send(query)
                s.poll(.15)
                s.send("\x1b[17~")
                s.expect(target)
                assert "NEVEREXPOSE" not in plain(s.data)
                s.send("\x1b")
                s.expect("\x1b[?1049l",raw=True)
                if shell == "bash":
                    # Ctrl+C can enable bracketed paste twice. Wait for the new
                    # prompt before sending input that Readline might flush.
                    s.send("\x03")
                    s.expect("\nBBEDIT> ")
                else:
                    s.cancel()
            s.send("echo '中文🫐' | git sw")
            s.poll(.1)
            s.send("\x1b[17~")
            s.expect("switch")
            s.send("\t")
            s.expect("\x1b[?1049l",raw=True)
            assert "ARGV=<switch>" not in plain(s.data)
            s.send("\r")
            s.expect("ARGV=<switch>")
            s.wait_prompt(.2)
            s.send("git sw")
            s.poll(.12)
            s.send("\x1b[17~")
            s.expect("switch")
            s.send("\x1b[C")
            s.expect("--quiet")
            s.send("\x1b[Z")
            s.expect("switch")
            s.send("^sx*ch\x1b[D\x1b[D\x1b[D\x7fw")
            s.expect("git switch")
            s.send("\t")
            s.expect("\x1b[?1049l",raw=True)
            s.cancel()
            s.send("echo ./select-")
            s.poll(.15)
            s.send("\x1b[17~")
            s.expect("select-B")
            s.send("\x14\x1b[<0;5;5M\x1b[<0;5;5m\x14")
            s.expect("已选 2")
            s.send("\r")
            s.expect("\x1b[?1049l",raw=True)
            s.send("\r")
            s.expect("./select-A ./select-B")
            s.wait_prompt(.15)
            s.send("cargo test --release -p")
            s.poll(.2)
            s.send("\x1b[18~")
            s.expect("编辑当前命令")
            s.send("\x1b[B\r")
            s.expect("缺少工作区包")
            s.send("\x1b")
            s.expect("\x1b[?1049l",raw=True)
            s.cancel()
            s.send("docker run -p 8080:80 --name web nginx")
            s.poll(.15)
            s.send("\x1b[18~")
            s.expect("编辑当前命令")
            s.send("\r")
            s.expect("主机端口")
            s.send("\r")
            s.expect("填写参数")
            s.send("3000")
            s.expect("3000:80")
            s.send("\r")
            s.expect("\x1b[?1049l",raw=True)
            s.cancel()
            s.send("npm run bu")
            s.poll(.2)
            s.send("\x1b[17~")
            s.expect("build-web")
            s.resize(55)
            s.poll(.18)
            s.send("\x03")
            s.expect("\x1b[?1049l",raw=True)
            s.cancel()
            if shell == "fish":
                after = fish_line(s, root)
                assert after == "", f"Ctrl+C after resize left {after!r}"
            s.send("printf 'OK%s\\n' 123\r")
            s.expect("OK123")
            if s.zsh:
                s.expect(ZLE_READY, raw=True)
            print("PASS",shell,"native Tab / menu / inspect / edit / resize / interrupt",flush=True)
        finally:
            s.close()


def languages(exe):
    with tempfile.TemporaryDirectory(prefix="blueberry-language-") as name:
        s=Session(exe,"bash",Path(name),width=104, config="[ui]\nlanguage='en-US'\n[tools.git]\nlanguage='zh-CN'")
        try:
            for cmd,text in [("cargo tes","Run tests"),("cargo test --","Usage: --"),("git sw","F1 详情")]:
                s.send(cmd)
                s.poll(.12)
                s.send("\x1b[17~")
                s.expect(text)
                if cmd.startswith("cargo"):
                    frame = plain(s.data)
                    assert "格式：" not in frame
                    assert frame.count("F1 Details") == 1
                s.send("\x1b")
                s.expect("\x1b[?1049l",raw=True)
                s.cancel()
            s.send("docker run -p 8080:80 --name web nginx")
            s.poll(.15)
            s.send("\x1b[18~")
            s.expect("Edit command")
            assert "创建 Git" not in plain(s.data)
            assert plain(s.data).count("Esc Cancel") == 1
            s.send("\r")
            s.expect("Host port")
            assert "Enter Edit" in plain(s.data) and "Enter Confirm" not in plain(s.data)
            assert "Container port" in plain(s.data) and "后台运行" not in plain(s.data)
            s.send("\r")
            s.expect("Argument: Host port")
            s.send("3000")
            s.expect("3000:80")
            s.send("\x1b")
            s.expect("\x1b[?1049l", raw=True)
            s.cancel()
            print("PASS English workbench, field preview and Git Chinese override",flush=True)
        finally:
            s.close()


def check_zsh_accept(session, root, expected):
    # Inspect the editor before cancelling. The menu can also display the
    # expected suffix, even when changing BUFFER failed.
    session.send("\x1b[21~")
    session.expect("\x1b]9009;checked\x07", raw=True)
    pos, line = (root / "line").read_text().split("\0")
    assert line in (expected, expected + " ") and int(pos) == len(line), (pos, line)
    assert not (root / "executed").exists(), "accept executed the command"
    session.cancel()


def automatic(exe, shell="zsh"):
    with tempfile.TemporaryDirectory(prefix="blueberry-zle-") as name:
        root = Path(name)
        s = Session(exe, shell, root, auto=True)
        try:
            if shell != "zsh":
                if shell == "fish":
                    s.send("function git; printf 'UNEXPECTED=<%s>\\n' $argv; end\r")
                else:
                    s.send("git() { printf 'UNEXPECTED=<%s>\\n' \"$@\"; }\r")
                s.poll(.3)
                s.send("git sw")
                s.expect("F7 ")
                s.send("\x1b[B")
                s.expect("2/2")
                s.send("\t")
                result = s.poll(.3)
                assert "how" in result and "UNEXPECTED=" not in result, repr(result[-250:])
                s.cancel()
                s.send("git log --one")
                s.expect("oneline")
                s.send("\x03")
                s.poll(.2)
                s.send("printf 'AFTER%s\\n' CANCEL\r")
                s.expect("AFTERCANCEL")
                print("PASS", shell, "automatic / accept without execution / cancel", flush=True)
                return
            for _ in range(3):
                s.send("git sw")
                s.expect("switch")
                s.send("\r")
                result = s.poll(.3)
                assert "itch" in result and "UNEXPECTED=" not in result, repr(result[-250:])
                check_zsh_accept(s, root, "git switch")
                s.send("git log --one")
                s.expect("oneline")
                s.send("\r")
                result = s.poll(.3)
                assert "line" in result and "UNEXPECTED=" not in result, repr(result[-250:])
                check_zsh_accept(s, root, "git log --oneline")
            s.send("git sw")
            s.expect("switch")
            s.send("\x1b[B")
            s.expect("›")
            s.send("\r")
            result=s.poll(.35)
            assert "how" in result and "UNEXPECTED=" not in result,repr(result)
            check_zsh_accept(s, root, "git show")
            print("PASS zsh automatic / accept without execution / cancel",flush=True)
        finally:
            s.close()


if __name__ == "__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("exe",type=Path)
    parser.add_argument("shells",nargs="*",default=["bash","zsh","fish"])
    parser.add_argument("--repeat", type=int, default=1)
    opts=parser.parse_args()
    if opts.repeat < 1:
        parser.error("Expected a positive repetition count")
    failed=[]
    for sh in opts.shells:
        try:
            if sh == "fish":
                fish_orphan_reply(str(opts.exe.resolve()))
                fish_partial_insert(str(opts.exe.resolve()))
                for mode in (False, True):
                    fish_cancel(str(opts.exe.resolve()), mode)
                    if sys.platform == "linux":
                        fish_handoff(str(opts.exe.resolve()), mode)
            for i in range(opts.repeat):
                check(str(opts.exe.resolve()),sh)
                if sh=="bash": languages(str(opts.exe.resolve()))
                automatic(str(opts.exe.resolve()), sh)
                print(f"{sh} session {i+1}/{opts.repeat}", flush=True)
        except Exception as error:
            failed.append(sh)
            print("FAIL",sh, str(error), flush=True)
    if failed:
        raise SystemExit(",".join(failed))
