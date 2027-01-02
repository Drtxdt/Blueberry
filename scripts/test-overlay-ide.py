"""Observe the native Bash and Fish buffers in isolated PTYs. No test
completion is submitted. F10 is a read-only test hook in the fixture."""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import pty
import re
import select
import shutil
import signal
import struct
import tempfile
import termios
import time

from unix_ide_fixture import cases, fixture, settings

F6, F7, F10 = b"\033[17~", b"\033[18~", b"\033[21~"
DOWN, TAB, ESC = b"\033[B", b"\t", b"\033"
END = b"\033[?1049l"
READ = b"\033]9009;read\007"
ANSI = re.compile(rb"\x1b(?:\[[0-?]*[ -/]*[@-~]|\].*?(?:\x07|\x1b\\)|[=>])")

BASH = r"""
PS1='bb> '
unset HISTFILE
conda() { :; }
alias grep='grep --color=auto'
complete -W 'blue-native-option' bbnative
# Simulate a late reply from a timed-out request. It must not apply to
# the first Tab, even if the synthetic edit has a valid shape.
if [[ -p ${BLUEBERRY_EDITOR_SOCKET%/*}/overlay.out ]]; then
    printf '0\tedit\t5\tstale\0' >"${BLUEBERRY_EDITOR_SOCKET%/*}/overlay.out"
fi
_bb_read() {
    printf '%s\0%s' "$READLINE_POINT" "$READLINE_LINE" > "$HOME/line"
    printf '\033]9009;read\007' >/dev/tty
}
bind -x '"\e[21~":_bb_read'
"""

FISH_BASE = r"""
set -g fish_greeting
set -g fish_history ''
function fish_prompt
    printf 'bb> '
end
function conda
end
complete -c bbnative -f -a blue-native-option
function _bb_read
    begin
        printf '%s\0' (commandline -C)
        commandline -b
    end > "$HOME/line"
    printf '\033]9009;read\007' >/dev/tty
end
"""
FISH_READ = r"bind \e\[21~ _bb_read"
FISH = FISH_BASE + FISH_READ + "\n"


def read_snapshot(root, shell):
    """Read the completed widget record without normalizing the edit."""
    pos, value = (root / "line").read_bytes().decode("utf-8").split("\0", 1)
    if shell == "fish":
        # commandline -b adds exactly one delimiter, even on an empty line.
        # A preceding newline or carriage return belongs to the user.
        assert value.endswith("\n"), "incomplete Fish widget record"
        value = value[:-1]
    return value, int(pos)


class Editor:
    def __init__(self, exe, shell, root, vi=False, *, fish_setup="", fish_config=FISH,
                 automatic=True, **ui):
        self.root, self.shell = root, shell
        (root/".bashrc").write_text(("set -o vi\n" if vi else "")+BASH)
        (root/".config/fish").mkdir(parents=True)
        if shell == "fish":
            # On first launch Fish 3.x and 4.x can leave an orphaned man
            # indexer writing to this temporary HOME after the shell exits.
            # Supply empty data/cache directories. The native test completer
            # below is still installed through Fish's own complete command.
            for base in (root/".local/share", root/"cache"):
                (base/"fish/generated_completions").mkdir(parents=True, exist_ok=True)
        (root/".config/fish/config.fish").write_text(
            ("fish_vi_key_bindings\n" if vi else "")+fish_config+fish_setup)
        cfg = settings(root, **ui)
        if not automatic:
            with cfg.open("a") as stream:
                stream.write("[unix]\nautomatic=false\n")
        program = shutil.which(shell)
        assert program
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGINT})
            signal.signal(signal.SIGINT, signal.SIG_DFL)
            os.chdir(root)
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 38, 126, 0, 0))
            env = dict(HOME=str(root), PATH=f"{root}/base/bin:{Path(program).parent}:/usr/bin:/bin",
                       SHELL=program, TERM="xterm-256color", LANG="C.UTF-8", LC_ALL="C.UTF-8",
                       HISTFILE="/dev/null", PS1="bb> ", USER="tester", BLUEBERRY_NO_HISTORY="1",
                       XDG_CONFIG_HOME=str(root/".config"), XDG_CACHE_HOME=str(root/"cache"),
                       CONDA_DEFAULT_ENV="base", CONDA_PREFIX=str(root/"base"),
                       CONDA_EXE=str(root/"base/bin/conda"), AMENT_PREFIX_PATH=str(root/"ros"),
                       BLUEBERRY_LANG="zh-CN")
            os.execve(exe, [exe, "--config", str(cfg), "run", "--shell", program], env)
        self.tail = b""

    def send(self, keys=b"", *markers, wait=None):
        if keys:
            os.write(self.fd, keys.encode() if isinstance(keys, str) else keys)
        deadline = time.monotonic()+(wait if wait is not None else 5 if markers else .045)
        data = b""
        while (left := deadline-time.monotonic()) > 0:
            if not select.select([self.fd], [], [], left)[0]:
                break
            part = os.read(self.fd, 65536)
            if not part:
                break
            stream = self.tail+part
            self.tail = stream[-3:]
            for _ in range(stream.count(b"\033[0c")):
                os.write(self.fd, b"\033[?1;2c")
            data += part
            text = ANSI.sub(b"", data)
            if markers and all(m in data or m in text for m in markers):
                return data
        if markers:
            raise AssertionError(f"{self.shell}: missing {markers!r}, got {ANSI.sub(b'',data)[-390:]!r}")
        return data

    def snapshot(self, prefix=b""):
        self.send(prefix + F10, READ)
        # Wait for the read-only widget to relinquish terminal control before
        # sending a signal key. Its marker is emitted inside the widget.
        self.send(wait=.035)
        return read_snapshot(self.root, self.shell)

    def check(self, expected, point=None):
        value, pos = self.snapshot()
        assert value.rstrip(" ") == expected.rstrip(" "), (self.shell, expected, value)
        assert pos == (len(value) if point is None else point), (pos, expected)
        return value

    def select(self, prefix, target):
        start = time.monotonic()
        self.send(prefix, "›".encode(), target.encode(), b"F7 ")
        elapsed = (time.monotonic()-start)*1000
        self.send(wait=.04)
        return round(elapsed, 3)

    def close(self):
        try:
            self.send(b"\003", wait=.2)
            self.send(b"\004", wait=.25)
        except OSError:
            pass
        os.close(self.fd)
        for _ in range(40):
            if os.waitpid(self.pid, os.WNOHANG)[0]:
                return
            time.sleep(.05)
        os.kill(self.pid, signal.SIGKILL)
        os.waitpid(self.pid, 0)
        raise AssertionError("editor did not exit")

def exercise(e):
    e.send(b"", b"bb> ", wait=12)
    e.send(wait=.12)
    timings = {}
    for prefix, expected in cases():
        print("checking", e.shell, prefix, flush=True)
        target = expected.split()[-1].strip("'").rstrip("/").split("/")[-1]
        timings[prefix] = e.select(prefix, target)
        e.send(TAB)
        e.check(expected)
        e.send(b"\025")
        e.select(prefix, target)
        e.send(F6, target.encode())
        e.send(TAB, END)
        e.send(wait=.1)
        e.check(expected)
        e.send(b"\025")
        e.select(prefix, target)
        e.send(ESC, wait=.7)
        e.check(prefix)
        e.send(b"\025")

    # Deleting the typo must invalidate the stale prefix and update the
    # live menu, even when the editor does not repaint its full prompt.
    e.send("git swz", wait=.1)
    e.send(b"\x7f", b"switch", b"F7 ")
    e.send(TAB)
    e.check("git switch")
    e.send(b"\025")
    e.select("git sw", "switch")
    e.send(DOWN+TAB)
    e.check("git show")
    e.send(b"\x1f")
    e.check("git sw")
    e.send(b"\025")
    e.select("git sw", "switch")
    e.send(DOWN, b"2/", "›".encode())
    e.send(TAB)
    e.check("git show")
    e.send(b"\025")
    if e.shell == "bash":
        # Readline uses the same display callback for edits and SIGWINCH.
        # Redraw the selected row, then check what Tab actually inserts.
        e.select("git sw", "switch")
        e.send(DOWN, b"2/2", b"show", b"F7 ")
        e.send(wait=.04)
        fcntl.ioctl(e.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 34, 112, 0, 0))
        e.send(b"", b"2/2", b"show", "›".encode(), b"F7 ")
        e.send(TAB)
        e.check("git show")
        # Resizing the accepted buffer must not open a fresh menu.
        fcntl.ioctl(e.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 38, 126, 0, 0))
        assert b"F7 " not in e.send(wait=.2)
        e.check("git show")
        e.send(b"\025")
    e.select("grep --ig", "--ignore-case")
    e.send(TAB+b"abc")
    e.send(wait=.04)
    e.check("grep --ignore-case abc")
    e.send(b"\025")
    e.select("git sw", "switch")
    e.send(b"\003", wait=.24)
    e.check("")
    e.select("echo '中文🫐' | git sw", "switch")
    e.send(TAB)
    e.check("echo '中文🫐' | git switch")
    e.send(b"\025")
    e.send("grep --ig abc")
    e.send(b"\033[D"*4, b"ignore-case", b"F7 ")
    e.send(TAB)
    e.check("grep --ignore-case abc", len("grep --ignore-case"))
    # Fish 3.3 without the distribution's bindings has no Ctrl+E.
    # Cancel the entire edit, including the verified suffix.
    e.send(b"\003", wait=.23)
    e.check("")
    e.select("git sw", "switch")
    e.send(F7, "编辑当前命令".encode())
    e.send(ESC, END)
    e.send(wait=.1)
    e.check("git sw")
    e.send(b"\025")
    # This fixture command starts the shell's nested, masked reader. Its
    # simulated input must never appear as candidates or literal echo.
    e.send("read -s answer\r", wait=.38)
    try:
        hidden = e.send("git sw", wait=.24)
        assert b"git sw" not in hidden and b"switch" not in hidden and b"F7 " not in hidden
    finally:
        e.send(b"\003", wait=.32)
    e.select("git sw", "switch")
    e.send(b"\003", wait=.22)
    e.check("")
    return timings


def fish_packet_recovery(exe):
    # Exercise the real request and reply FIFOs without echoing a huge
    # buffer to the PTY. No synthetic command is submitted.
    setup = r"""
function _bb_capture_frame
    set -g __blueberry_in "$HOME/insert-fifo"
    printf '\033]9009;capturing\007' >/dev/tty
end
bind \e\[23~ _bb_capture_frame
function _bb_missing
    # A missing FIFO must not turn into a regular file containing the edit.
    set -g __blueberry_in "$HOME/missing-pipe"
    printf '\033]9009;missing\007' >/dev/tty
end
bind \e\[19~ _bb_missing
function _bb_invalid_packets
    __blueberry_update
    set -g __blueberry_in "$__blueberry_request"
    printf '%s' "$__blueberry_request" > "$HOME/request-path"
    set -l large (string repeat -n 45000 中)
    printf '45000\n%s\nfish\t%s\t%s\t%s\t%s\0' "$large" $fish_pid $COLUMNS $LINES "$PWD" >"$__blueberry_in"
    printf 'take\t45000\t%s\t%s\0' "$PWD" "$large" >"$__blueberry_in"
    read -lz first <"$__blueberry_out"
    printf 'next\t2\t%s\tg\xff\0' "$PWD" >"$__blueberry_in"
    read -lz second <"$__blueberry_out"
    printf 'auto\t%s\t80\t30\t3\t%s\t中🫐\0' $fish_pid "$PWD" >"$__blueberry_in"
    printf 'take\t3\t%s\t中🫐\0' "$PWD" >"$__blueberry_in"
    read -lz third <"$__blueberry_out"
    printf '\033]9009;%s;%s;%s\007' "$first" "$second" "$third" >/dev/tty
end
bind \e\[20~ _bb_invalid_packets
"""
    with tempfile.TemporaryDirectory(prefix="bb-fish-records-") as td:
        root = Path(td)
        fixture(root)
        editor = Editor(str(exe), "fish", root, fish_setup=setup)
        try:
            editor.send(b"", b"bb> ", wait=12)
            editor.send(wait=.12)
            # Capture a real insertion on a separate FIFO. The mode
            # repaint on older Fish and the newer direct binding must
            # both send a character offset and the live prompt geometry.
            fifo = root / "insert-fifo"
            os.mkfifo(fifo, 0o600)
            with os.fdopen(os.open(fifo, os.O_RDONLY | os.O_NONBLOCK), "rb") as stream:
                editor.send(b"\033[23~", b"\033]9009;capturing\007")
                # Some releases give these characters their own preset
                # bindings. Check the last frame after each native edit,
                # before a subsequent character could refresh a stale menu.
                line = ""
                for char in "中;|&<>) ":
                    line += char
                    assert editor.snapshot(char.encode()) == (line, len(line))
                    packet = f"{len(line)}\n{line}\nfish\t{os.tcgetpgrp(editor.fd)}\t126\t38\t{root}"
                    data = stream.read()
                    assert data and data.endswith(b"\0") and data.split(b"\0")[-2] == packet.encode(), char
                editor.send(b"\033[19~", b"\033]9009;missing\007")
            editor.send(b"\025")
            editor.check("")
            # Exercise the actual insert and space bindings with a missing
            # pipe, as well as the explicit update below.
            editor.send("git sw", wait=.12)
            editor.send(b"\033[20~", b"\033]9009;native;native;native\007")
            assert not (root/"missing-pipe").exists(), "editor contents written to a file"
            editor.check("git sw")
            editor.send(b"\025")
            editor.select("git sw", "switch")
            # Put the final edit and a resize in one atomic FIFO write. A
            # resize alone cannot start a query or revive a cancelled menu.
            pipe = Path((root/"request-path").read_text())
            assert pipe.is_fifo()
            owner = os.tcgetpgrp(editor.fd)
            snapshot = f"6\t{root}\tgit sw"
            resize = f"resize\t{owner}\t116\t34\t{snapshot}\0".encode()
            insert = f"6\ngit sw\nfish\t{owner}\t126\t38\t{root}\0".encode()
            direct = f"auto\t{owner}\t126\t38\t{snapshot}\0".encode()
            with pipe.open("wb", buffering=0) as out:
                for edit in (insert, direct):
                    for batch, show in ((b"clear\0"+resize, False),
                                        (edit+b"clear\0"+resize, False),
                                        (edit+resize+resize, True)):
                        assert len(batch) <= os.fpathconf(out, "PC_PIPE_BUF")
                        assert out.write(batch) == len(batch)
                        if show:
                            editor.send(b"", "›".encode(), b"switch", b"F7 ")
                        else:
                            assert b"F7 " not in editor.send(wait=.15)
                        editor.check("git sw")
            editor.send(TAB)
            editor.check("git switch")
        finally:
            editor.close()


def fish_insert_context(exe):
    # Change PWD within the same prompt. Shell metacharacters are data,
    # including when an insert binding is installed as a literal command.
    setup = r"""
bind ';' 'commandline -i -- _'
function _bb_move
    builtin cd -- "$HOME"/work*
    printf '\033]9009;moved\007' >/dev/tty
end
function _bb_geometry
    if not string match -qr '^(3\.|4\.0\.)' -- "$version"
        printf '%s\n' "$__blueberry_geometry" > "$HOME/size"
    end
    printf '\033]9009;size\007' >/dev/tty
end
bind \e\[19~ _bb_move
bind \e\[20~ _bb_geometry
"""
    with tempfile.TemporaryDirectory(prefix="bb-fish-context-") as td:
        root = Path(td)
        fixture(root)
        # The NUL-terminated insert trailer must preserve literal backslashes,
        # glob characters and a trailing space when the live directory changes.
        folder = root / r"work 中 '%s; $sample \n*?[abc] "
        (folder / "blueberry_orchard").mkdir(parents=True)
        editor = Editor(str(exe), "fish", root, fish_setup=setup)
        try:
            editor.send(b"", b"bb> ", wait=12)
            editor.send(wait=.12)
            editor.send(b"\033[20~", b"\033]9009;size\007")
            # Older Fish uses repaint-mode without caching geometry. Its
            # command line and cursor still have to survive the same edits.
            if (root / "size").exists():
                for width, height in [(126, 38), (126, 24), (85, 24)]:
                    fcntl.ioctl(editor.fd, termios.TIOCSWINSZ, struct.pack("HHHH", height, width, 0, 0))
                    editor.send(wait=.12)
                    editor.send(b"\033[20~", b"\033]9009;size\007")
                    expected = f"fish\t{os.tcgetpgrp(editor.fd)}\t{width}\t{height}\n"
                    assert (root / "size").read_text() == expected
            # An explicit user binding wins over the preset delimiter.
            editor.send("x;")
            editor.check("x_")
            editor.send(b"\025")
            editor.send(b"\033[19~", b"\033]9009;moved\007")
            editor.select("cd ./blueberry_or", "blueberry_orchard")
            editor.send(TAB)
            editor.check("cd ./blueberry_orchard/")
            # Insert in the middle, not just move to an existing prefix.
            # Both the cursor and the whole original buffer must survive
            # the fast insert hook, including the non-ASCII suffix.
            editor.send(b"\025")
            prefix, suffix = "grep ", " 中文🫐"
            editor.send(prefix + suffix)
            editor.send(b"\033[D" * len(suffix))
            editor.check(prefix + suffix, len(prefix))
            editor.select("--ig", "--ignore-case")
            editor.send(TAB)
            editor.check("grep --ignore-case" + suffix, len("grep --ignore-case"))
        finally:
            editor.close()


def fish_commands(exe):
    with tempfile.TemporaryDirectory(prefix="bb-fish-commands-") as td:
        root = Path(td)
        fixture(root)
        editor = Editor(str(exe), "fish", root)
        try:
            editor.send(b"", b"bb> ", wait=12)
            editor.send(wait=.12)
            # A foreground program must receive Ctrl+C. Re-arm on the
            # next prompt, without treating its input as an editor event.
            editor.send("""/bin/sh -c 'echo BB""RUN; exec sleep 30'\r""", b"BBRUN")
            editor.send(wait=.12)
            editor.send(b"\x03", b"bb> ", wait=5)
            editor.send(wait=.15)
            editor.select("git sw", "switch")
            editor.send(b"\x03", wait=.25)
            editor.check("")
            # Fish 3.6/3.7 may only call expand-abbr on every printable
            # character if abbr is empty. Add one *after* the first prompt.
            result = editor.send(
                "if builtin -q abbr; or functions -q abbr; abbr --add bbcustom 'git switch'; "
                "else; printf 'BB%s\\n' NOABBR; end; printf 'BB%s\\n' ABBRDONE\r", b"BBABBRDONE")
            editor.send(wait=.25)
            editor.send("bbcustom", wait=.14)
            editor.check("bbcustom")
            editor.send(" ", wait=.2)
            # A standalone Fish 3.3 binary without the distribution's
            # functions has no abbr command. It still inserts a space.
            value = editor.check("bbcustom " if b"BBNOABBR" in result else "git switch")
            assert value.endswith(" "), value
            editor.send(b"\x03", wait=.24)
            editor.check("")
        finally:
            editor.close()


def fish_trailing_line(exe):
    # Keep the cursor and the entire first line unchanged while a user
    # binding appends an empty line. Never execute the edited buffer.
    setup = r"""
function _bb_extend
    set -l point (commandline -C)
    set -l text (commandline -b)
    commandline -r -- "$text"\n
    commandline -C "$point"
end
function _bb_declined
    printf yes > "$HOME/declined"
end
bind \e\[23~ '__blueberry_action take _bb_declined'
bind \e\[24~ _bb_extend
"""
    with tempfile.TemporaryDirectory(prefix="bb-fish-trailing-") as td:
        root = Path(td)
        fixture(root)
        editor = Editor(str(exe), "fish", root, fish_setup=setup)
        try:
            editor.send(b"", b"bb> ", wait=12)
            editor.send(wait=.12)
            for action in (b"\033[23~", TAB, b"\x1f"):
                editor.select("git sw", "switch")
                if action == b"\x1f":
                    editor.send(TAB)
                    editor.check("git switch")
                text, point = editor.snapshot()
                editor.send(b"\033[24~")
                assert editor.snapshot() == (text + "\n", point)
                editor.send(action)
                line, cursor = editor.snapshot()
                if action == TAB:
                    # Native completion can edit the prefix before the cursor.
                    assert line.endswith("\n") and cursor < len(line)
                elif action == b"\x1f":
                    # The previous completion is no longer the latest edit.
                    assert line.startswith("git switch")
                else:
                    assert (root/"declined").read_bytes() == b"yes"
                    assert (line, cursor) == (text + "\n", point)
                editor.send(b"\003", wait=.25)
                editor.check("")
        finally:
            editor.close()


def fish_foreground_snapshot(exe):
    # Feed a deliberate trailing newline through the native buffer. A
    # command substitution that trims it could apply a single-line edit.
    setup = r"""
function _bb_two_lines
    commandline -r -- 'git sw
'
    printf '\033]9009;two-lines\007' >/dev/tty
end
function _bb_late
    set -g BLUEBERRY_BIN "$HOME/reply"
    __blueberry_edit menu
    printf '\033]9009;returned\007' >/dev/tty
end
function bbfruit_apricot
end
function _bb_replace_function
    functions -e bbfruit_apricot
    function bbfruit_plum
    end
    printf '\033]9009;changed\007' >/dev/tty
end
function _bb_restore_function
    functions -e bbfruit_plum
    function bbfruit_apricot
    end
    printf '\033]9009;restored\007' >/dev/tty
end
bind \e\[19~ _bb_replace_function
bind \e\[20~ _bb_restore_function
bind \e\[23~ _bb_late
bind \e\[24~ _bb_two_lines
"""
    returned = b"\033]9009;returned\007"
    for automatic in (False, True):
        with tempfile.TemporaryDirectory(prefix="bb-fish-snapshot-") as td:
            root = Path(td)
            fixture(root)
            editor = Editor(str(exe), "fish", root, fish_setup=setup, automatic=automatic)
            try:
                editor.send(b"", b"bb> ", wait=12)
                editor.send(wait=.12)
                # No intervening prompt. F6 must see the new function in
                # either mode. Only inspect text on the alternate screen.
                start = b"\033[?1049h"
                editor.send("bbfruit_")
                frame = editor.send(F6, start, b"Esc ")
                assert b"bbfruit_apricot" in ANSI.sub(b"", frame.split(start, 1)[1])
                editor.send(ESC, END)
                editor.send(wait=.12)
                editor.check("bbfruit_")
                editor.send(b"\033[19~", b"\033]9009;changed\007")
                frame = editor.send(F6, start, b"Esc ")
                visible = ANSI.sub(b"", frame.split(start, 1)[1])
                assert b"bbfruit_plum" in visible and b"bbfruit_apricot" not in visible
                editor.send(TAB, END)
                editor.send(wait=.12)
                editor.check("bbfruit_plum")
                # Cancellation can return to the reader without a new
                # fish_prompt event. A temporary name must not leak there.
                editor.send(b"\033[20~", b"\033]9009;restored\007")
                editor.send(wait=.12)
                editor.send(b"\003", wait=.25)
                editor.check("")
                if automatic:
                    frame = editor.send("bbfruit_", b"bbfruit_apricot")
                    assert b"bbfruit_plum" not in ANSI.sub(b"", frame)
                    editor.check("bbfruit_")
                    editor.send(b"\003", wait=.25)
                editor.send(F7, "工作台".encode())
                editor.send(ESC, END)
                editor.send(wait=.12)
                editor.check("")
                editor.send("echo 中文🍇")
                editor.send(F7, "工作台".encode())
                editor.send(ESC, END)
                editor.send(wait=.12)
                editor.check("echo 中文🍇")
                editor.send(b"\003", wait=.25)
                editor.send(b"\033[24~", b"\033]9009;two-lines\007")
                editor.send(wait=.12)
                result = editor.send(F6+F10, READ)
                assert b"\033[?1049h" not in result
                editor.send(wait=.12)
                editor.send(b"\003", wait=.25)
                editor.check("")

                # Simulate a reply for a different cursor, then different
                # text. The last reply proves the fixture can apply an edit.
                editor.send("git sw")
                for snapshot, expected in (("5\tgit sw", "git sw"), ("6\tgit sh", "git sw"),
                                           ("6\tgit sw", "git switch")):
                    stub = root/"reply"
                    stub.write_text("#!/bin/sh\ncat >/dev/null\n"
                                    f"printf '{snapshot}\\t10\\tgit switch\\n'\n")
                    stub.chmod(0o700)
                    editor.send(b"\033[23~", returned)
                    editor.send(wait=.12)
                    editor.check(expected)
            finally:
                editor.close()


def check_fish_history_suggestion(editor, enabled):
    # The tail exists only in the temporary Fish history. The screen may
    # show it, but the read-only widget must still see just the typed prefix.
    editor.send(wait=.05)
    editor.send(b"\003", wait=.2)
    editor.check("")
    for prefix, tail, menu in (("echo bb-private-", "orchard-trail", None),
                               ("git sw", "itch bb-private-orchard", b"switch")):
        if enabled:
            editor.send(prefix, tail.encode())
        else:
            assert tail.encode() not in ANSI.sub(b"", editor.send(prefix, wait=.3))
        if menu:
            # Dismissing F6 must neither insert the prediction early nor
            # prevent Fish from accepting it with its native Right arrow.
            editor.send(F6, menu)
            editor.send(ESC, END)
            editor.send(wait=.1)
        editor.check(prefix)
        editor.send(b"\033[C", wait=.1)
        editor.check(prefix + tail if enabled else prefix)
        editor.send(b"\003", wait=.2)
        editor.check("")
    editor.send("bbnative blue-n")
    editor.send(TAB, wait=.15)
    editor.check("bbnative blue-native-option")


def fish_inline_preference(exe):
    # Capture only synthetic settings, never the user's editor or history.
    readout = r"""
printf '%s\n' "$fish_autosuggestion_enabled" > "$HOME/before"
function _bb_options
    printf '%s\n' "$fish_autosuggestion_enabled" > "$HOME/after"
    if set -q __blueberry_geometry
        printf yes > "$HOME/queued"
    end
    printf '\033]9009;options\007' >/dev/tty
end
bind \e\[23~ _bb_options
"""
    for automatic, value in ((True, None), (True, "1"), (True, "0"),
                             (False, None), (False, "1"), (False, "0")):
        with tempfile.TemporaryDirectory(prefix="bb-fish-options-") as td:
            root = Path(td)
            fixture(root)
            setup = "" if value is None else f"set -g fish_autosuggestion_enabled {value}\n"
            if not automatic:
                history = root/".local/share/fish/bb_fixture_history"
                history.parent.mkdir(parents=True, exist_ok=True)
                history.write_text("- cmd: echo bb-private-orchard-trail\n  when: 1609459200\n"
                                   "- cmd: git switch bb-private-orchard\n  when: 1609459201\n")
                setup += """
if string match -q '4.*' -- "$version"
    set -g fish_history bb_fixture
    printf yes > "$HOME/history-fixture"
end
"""
            editor = Editor(str(exe), "fish", root, fish_setup=setup+readout, automatic=automatic)
            try:
                editor.send(b"", b"bb> ", wait=12)
                editor.send(wait=.1)
                editor.send(b"\033[23~", b"\033]9009;options\007")
                before = (root/"before").read_text().strip()
                after = (root/"after").read_text().strip()
                queued = (root/"queued").exists()
                assert not queued or automatic
                assert after == (before or "0" if queued else before), (automatic, before, after)
                if automatic:
                    editor.select("git sw", "switch")
                    editor.send(TAB)
                    editor.check("git switch")
                else:
                    editor.send("git sw")
                    editor.send(F6, b"switch")
                    editor.send(TAB, END)
                    editor.send(wait=.1)
                    editor.check("git switch")
                    editor.send(b"\033[23~", b"\033]9009;options\007")
                    assert (root/"after").read_text().strip() == before
                    if (root/"history-fixture").exists():
                        check_fish_history_suggestion(editor, value != "0")
            finally:
                editor.close()


def fish_vi_shortcuts(exe):
    """Exercise the two native vi keymaps without submitting an edit."""
    from unix_pwsh_screen import TerminalScreen

    class ViEditor(Editor):
        def send(self, *args, **kwargs):
            data = super().send(*args, **kwargs)
            self.terminal.feed(data)
            return data

        def vi_line(self, mode, text, point=None):
            value = self.check(text, point)
            assert (self.root/"keymap").read_text() == mode, (mode, value)
            return value

    config = r"""
if functions -q fish_vi_key_bindings
    fish_vi_key_bindings
else
    printf missing > "$HOME/no-vi-functions"
end
""" + FISH_BASE + r"""
function _bb_vi_read
    printf '%s' "$fish_bind_mode" > "$HOME/keymap"
    _bb_read
end
bind -M insert \e\[21~ _bb_vi_read
bind -M default \e\[21~ _bb_vi_read
"""
    custom_keys = r"""
function _bb_vi_user
    printf '\033]9107;custom\007' >/dev/tty
end
bind -M insert \e\[17~ _bb_vi_user
bind -M default \e\[18~ _bb_vi_user
"""
    custom_marker = b"\033]9107;custom\007"
    start = b"\033[?1049h"
    for automatic in (False, True):
        for custom in (False, True):
            with tempfile.TemporaryDirectory(prefix="bb-fish-vi-") as td:
                root = Path(td)
                fixture(root)
                editor = ViEditor(str(exe), "fish", root, automatic=automatic,
                                  fish_config=config, fish_setup=custom_keys if custom else "")
                editor.terminal = TerminalScreen(126, 38)
                try:
                    editor.send(b"", b"bb> ", wait=12)
                    editor.send(wait=.2)
                    if (root/"no-vi-functions").exists():
                        # A standalone Fish 3 binary may lack fish-common.
                        print("SKIP Fish vi keymaps: fish_vi_key_bindings unavailable", flush=True)
                        return
                    editor.vi_line("insert", "")
                    editor.send("git sw", wait=.2)
                    editor.send(F7, start, "工作台".encode())
                    editor.send(ESC, END)
                    editor.send(wait=.12)
                    editor.vi_line("insert", "git sw")
                    if custom:
                        editor.send(F6, custom_marker)
                        editor.vi_line("insert", "git sw")
                    else:
                        editor.send(F6, start, b"switch")
                        editor.send(TAB, END)
                        editor.send(wait=.12)
                        editor.vi_line("insert", "git switch")
                    editor.send(b"\x03", wait=.25)
                    editor.vi_line("insert", "")

                    # A generic user binding can shadow the preset Escape
                    # even if Fish still lists its original vi handler.
                    if automatic:
                        editor.select("git sw", "switch")
                    else:
                        editor.send("git sw", wait=.18)
                    editor.vi_line("insert", "git sw")
                    display = "\n".join(editor.terminal.screen.display)
                    assert ("switch" in display and "F7 " in display) == automatic
                    editor.send(ESC, wait=.32)
                    editor.vi_line("default", "git sw", 5)
                    assert "F7 " not in "\n".join(editor.terminal.screen.display)
                    if custom:
                        editor.send(F7, custom_marker)
                    else:
                        editor.send(F7, start, "工作台".encode())
                        editor.send(ESC, END)
                        editor.send(wait=.12)
                    editor.vi_line("default", "git sw", 5)
                    # A geometry change with no visible menu must not turn
                    # the next real insert into a resize of a dismissed view.
                    editor.terminal.screen.resize(lines=34, columns=112)
                    fcntl.ioctl(editor.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 34, 112, 0, 0))
                    editor.send(wait=.24)
                    editor.vi_line("default", "git sw", 5)
                    assert "F7 " not in "\n".join(editor.terminal.screen.display)
                    editor.send("A", wait=.18)
                    editor.vi_line("insert", "git sw")
                    editor.send("i", wait=.24)
                    editor.vi_line("insert", "git swi")
                    display = "\n".join(editor.terminal.screen.display)
                    assert ("switch" in display and "F7 " in display) == automatic
                finally:
                    editor.close()


def fish_prompt_binding(exe):
    # This hook runs after -C and before the adapter's first prompt hook.
    # A custom catch-all must not gain new, more specific user bindings.
    setup = r"""
function _bb_claim --on-event fish_prompt
    bind -M default '' self-insert
    bind --user -M default '' > "$HOME/claimed"
end
function _bb_maps
    bind --user -M default '' > "$HOME/active"
    bind --user -M default ';' > "$HOME/separator" 2>/dev/null
    printf '\033]9009;maps\007' >/dev/tty
end
bind \e\[20~ _bb_maps
"""
    with tempfile.TemporaryDirectory(prefix="bb-fish-prompt-") as td:
        root = Path(td)
        fixture(root)
        editor = Editor(str(exe), "fish", root, fish_setup=setup)
        try:
            editor.send(b"", b"bb> ", wait=12)
            editor.send(b"\033[20~", b"\033]9009;maps\007")
            claimed = (root / "claimed").read_bytes()
            assert claimed and (root / "active").read_bytes() == claimed
            assert not (root / "separator").read_bytes()
            assert editor.snapshot(b"x;") == ("x;", 2)
        finally:
            editor.close()


def fish_bindings(exe):
    # Changing bindings at the prompt must survive the preexec barrier.
    # Existing mode observers must never see a Blueberry-only bind mode.
    observe = r"""
function _user_mode --on-variable fish_bind_mode
    if test "$fish_bind_mode" = __blueberry_batch
        printf 'changed' > "$HOME/mode-conflict"
    end
end
"""
    # Inspect the installed keys on the first prompt. Checking in a command
    # would be too late, since preexec can temporarily remove bindings.
    inspect = r"""
function _bb_check_insert --on-event fish_prompt
    begin
        bind --user -M default ''
        bind --user -M default ' '
    end > "$HOME/insert-maps"
end
"""
    for config, setup in ((FISH, ""), (FISH, observe), (FISH_BASE, inspect)):
        with tempfile.TemporaryDirectory(prefix="bb-fish-bind-") as td:
            root = Path(td)
            fixture(root)
            editor = Editor(str(exe), "fish", root, fish_setup=setup, fish_config=config)
            try:
                editor.send(b"", b"bb> ", wait=12)
                editor.send(wait=.12)
                if config == FISH_BASE:
                    maps = (root / "insert-maps").read_text().splitlines()
                    assert len(maps) == 2 and all("self-insert" in key for key in maps)
                    assert all("-m " not in key and "--sets-mode" not in key for key in maps)
                    # Exercise an ordinary prompt before adding a read-only key.
                    editor.send("true\r", b"bb> ")
                    editor.send(wait=.22)
                    editor.select("git sw", "switch")
                    editor.send(b"\x03", wait=.24)
                    editor.send(FISH_READ+"\r", b"bb> ")
                    editor.send(wait=.22)
                # Send a read-only binding in the same write. Pending tty
                # input need not produce a replacement edit. The last prefix
                # must still be selectable and navigation must stay ordered.
                editor.send(b"git sw"+F10, READ, b"switch", b"F7 ", "›".encode())
                assert (root/"line").read_bytes() == b"6\0git sw\n"
                editor.send(wait=.04)
                editor.send(DOWN+TAB)
                editor.check("git show")
                editor.send(b"\x03", wait=.24)
                editor.check("")
                # Do not wait for each character to repaint. The hook may
                # coalesce a burst, but cannot skip the last character.
                for chunk in ("git ", "s", "w"):
                    editor.send(chunk, wait=.015)
                editor.check("git sw")
                editor.send(b"\x03", wait=.24)
                editor.check("")
                editor.select("echo '中🫐' | git sw", "switch")
                editor.send(TAB)
                editor.check("echo '中🫐' | git switch")
                editor.send(b"\x03", wait=.24)
                editor.check("")
                assert not (root/"mode-conflict").exists(), "custom observer saw a private mode"
                # Install a real user binding after launch, cross another
                # preexec boundary and inspect the buffer without executing it.
                editor.send("bind ' ' 'commandline -i -- _'\r", b"bb> ")
                editor.send(wait=.22)
                editor.send("true\r", b"bb> ")
                editor.send(wait=.22)
                editor.send("a b", wait=.16)
                editor.check("a_b")
            finally:
                editor.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("shell", choices=["bash", "fish"])
    args = parser.parse_args()
    exe = args.exe.resolve()
    with tempfile.TemporaryDirectory(prefix="bb-ide-") as td:
        root = Path(td)
        fixture(root)
        editor = Editor(str(exe), args.shell, root)
        try:
            times = exercise(editor)
            print(json.dumps(dict(sha256=hashlib.sha256(exe.read_bytes()).hexdigest(),
                                  shell=args.shell, visible_ms=times), ensure_ascii=False))
        finally:
            editor.close()
    if args.shell == "fish":
        fish_packet_recovery(exe)
        fish_insert_context(exe)
        fish_prompt_binding(exe)
        fish_bindings(exe)
        fish_commands(exe)
        fish_trailing_line(exe)
        fish_foreground_snapshot(exe)
        fish_inline_preference(exe)
        fish_vi_shortcuts(exe)
