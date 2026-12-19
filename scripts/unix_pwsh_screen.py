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


class TerminalScreen:
    def __init__(self, width, height):
        self.screen = Screen(width, height)
        self.stream = Stream(self.screen)
        self.partial = b""
        self.primary = None

    def feed(self, chunk):
        data = self.partial + chunk
        start = data.rfind(b"\033")
        if start >= 0 and b"\033[?1049".startswith(data[start:]):
            self.partial, data = data[start:], data[:start]
        else:
            self.partial = b""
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
