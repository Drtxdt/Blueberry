"""Cursor-aware PTY model for PowerShell, including CSI S and alternate screens."""
import re

import pyte


class Screen(pyte.Screen):
    scroll_count = 0

    def scroll_up(self, count=None, **kwargs):
        # CSI S scrolls the entire region without moving the visible cursor.
        pos = self.cursor.x, self.cursor.y
        self.cursor.y = self.margins.top if self.margins else 0
        self.delete_lines(count or 1)
        self.cursor.x, self.cursor.y = pos
        self.scroll_count += count or 1


class Stream(pyte.ByteStream):
    csi = dict(pyte.ByteStream.csi, S="scroll_up")


# Fish 4.0 switches keyboard protocols around bindings. These CSI controls
# set kitty flags and xterm modifyOtherKeys, without printing any cells.
# pyte otherwise draws the digits from CSI = 5 u as ordinary input.
_KEYBOARD_MODES = (b"\033[=0u", b"\033[=5u", b"\033[>4;0m", b"\033[>4;1m")
_PENDING = {code[:i] for code in (*_KEYBOARD_MODES, b"\033[?1049h", b"\033[?1049l")
            for i in range(1, len(code))}


class TerminalScreen:
    def __init__(self, width, height):
        self.screen = Screen(width, height)
        self.stream = Stream(self.screen)
        self.partial = b""
        self.primary = None

    def feed(self, chunk):
        data = self.partial + chunk
        start = data.rfind(b"\033")
        if start >= 0 and data[start:] in _PENDING:
            self.partial, data = data[start:], data[:start]
        else:
            self.partial = b""
        for code in _KEYBOARD_MODES:
            data = data.replace(code, b"")
        for part in re.split(rb"(\033\[\?1049[hl])", data):
            if part == b"\033[?1049h":
                assert self.primary is None
                self.primary = self.screen, self.stream
                self.screen = Screen(self.screen.columns, self.screen.lines)
                self.stream = Stream(self.screen)
            elif part == b"\033[?1049l":
                self.screen, self.stream = self.primary
                self.primary = None
            elif part:
                self.stream.feed(part)
