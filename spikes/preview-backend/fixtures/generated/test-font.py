#!/usr/bin/env python3
"""Generates ``test-font.ttf`` — the minimal TrueType font used by the
font-preview unit tests in ``crates/zuki-preview``.

The glyph shapes are deliberately crude (filled rectangles); the tests
only need a parseable font with a name table, advances and ink. Family
is "Test", subfamily "Regular" — the preview tests assert on them.

Coverage: space, A B C a b c, 0-9. Everything else (the pangram, most
punctuation) is intentionally missing so the specimen's missing-glyph
boxes are exercised too.

Usage:  python3 test-font.py <output.ttf>
"""

import sys

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen

UPM = 1000


def rect(pen, x0, y0, x1, y1):
    pen.moveTo((x0, y0))
    pen.lineTo((x1, y0))
    pen.lineTo((x1, y1))
    pen.lineTo((x0, y1))
    pen.closePath()


def build():
    letters = ["A", "B", "C", "a", "b", "c"]
    digits = [str(d) for d in range(10)]
    chars = letters + digits
    glyph_order = [".notdef", "space"] + chars

    fb = FontBuilder(UPM, isTTF=True)
    fb.setupGlyphOrder(glyph_order)
    cmap = {ord(c): c for c in chars}
    fb.setupCharacterMap(cmap)

    glyphs = {}
    advances = {}
    for name in glyph_order:
        pen = TTGlyphPen(None)
        if name == ".notdef":
            rect(pen, 80, 80, 520, 720)
            advance = 600
        elif name == "space":
            advance = 250
        else:
            rect(pen, 100, 100, 900, 700)
            advance = 700
        glyphs[name] = pen.glyph()
        advances[name] = (advance, 0)

    fb.setupGlyf(glyphs)
    fb.setupHorizontalMetrics(advances)
    fb.setupHorizontalHeader(ascent=800, descent=-200)
    fb.setupNameTable({"familyName": "Test", "styleName": "Regular"})
    fb.setupOS2(
        sTypoAscender=800,
        sTypoDescender=-200,
        sTypoLineGap=0,
        usWinAscent=800,
        usWinDescent=200,
    )
    fb.setupPost()
    return fb.font


def main():
    if len(sys.argv) != 2:
        sys.exit(f"usage: {sys.argv[0]} <output.ttf>")
    font = build()
    font.save(sys.argv[1])
    print(f"wrote {sys.argv[1]}")


if __name__ == "__main__":
    main()
