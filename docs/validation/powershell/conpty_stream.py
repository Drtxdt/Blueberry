"""Decode the raw ConPTY stream without assuming reads end on character boundaries."""

import codecs


def visible_rows(screen, width):
    """Project a pyte screen without changing its buffer during a partial repaint."""
    for y in range(screen.lines):
        line = screen.buffer[y]
        row = []
        wide = False
        for x in range(screen.columns):
            glyph = line[x].data
            if glyph:
                row.append(glyph)
            elif not wide:
                # A blank stub belongs to the preceding wide character. If its
                # lead was overwritten mid-frame it still occupies one column.
                row.append(" ")
            wide = bool(glyph) and width(glyph[0]) == 2
        text = "".join(row).rstrip()
        if text:
            yield text


def terminal_text(stream):
    decoder = codecs.getincrementaldecoder("utf-8")(errors="strict")
    while True:
        data = stream.read1(8192)
        text = decoder.decode(data, final=not data)
        # A lossy upstream decoder can turn a selection marker or a border
        # into U+FFFD. Such a screen cannot provide a trustworthy ranking.
        if "\ufffd" in text:
            raise ValueError("Replacement character in synthetic ConPTY output")
        if text:
            yield text
        if not data:
            return
