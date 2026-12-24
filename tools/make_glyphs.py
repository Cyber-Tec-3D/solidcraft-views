"""Writes src/glyphs.rs: the characters a dimension is written with, each as a small picture of
its ink, from several free fonts and a single-stroke font drawn here, for the scan reader to match
printed numbers against (classic template matching: no machine learning).

Each picture is the glyph's own ink box, scaled to GW x GH cells, each cell its share of ink
(0 to 255). With it: the box's width over its height, its height over the font's digit height,
and how far its foot sits above the digits' foot (over the digit height), which tell a point from
a zero and a degree sign from a dot.

Fonts: DejaVu Sans (a Verdana-like sans, as many textbooks print), FreeSans (a Helvetica clone,
as many CAD programs print), their bold, condensed and oblique faces; and a single-stroke font
like the ISO 3098 lettering CAD programs draw, upright and slanted 15 degrees, and its narrow
face upright (digits and signs). All free to use:
DejaVu (Bitstream Vera licence), FreeSans (GPL with font exception); the stroke font is drawn
here.

Run from the repository's root: python3 tools/make_glyphs.py
"""

import math
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

GW, GH = 12, 16
BIG = 160  # the size glyphs are drawn at before scaling down

# What each character reads as: the diameter sign in either of its forms, and the times sign
# as an x.
CHARS = {
    "0": "0", "1": "1", "2": "2", "3": "3", "4": "4", "5": "5", "6": "6", "7": "7", "8": "8", "9": "9",
    "R": "R", "Ø": "Ø", "⌀": "Ø", "x": "x", "X": "x", "×": "x", "M": "M",
    "°": "°", ".": ".",
}
# The capitals of the notes a drawing's numbers come with ("THIRD ANGLE PROJECTION", "6 THK",
# "THRU"), read as words of their own: never as part of a number.
LETTERS = "ACDEFGHIJKLNOPSTUY"
CHARS.update({c: c for c in LETTERS})

FONTS = [
    ("dejavu", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
    ("dejavu-bold", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
    ("dejavu-condensed", "/usr/share/fonts/truetype/dejavu/DejaVuSansCondensed.ttf"),
    ("dejavu-oblique", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Oblique.ttf"),
    ("freesans", "/usr/share/fonts/truetype/freefont/FreeSans.ttf"),
    ("freesans-bold", "/usr/share/fonts/truetype/freefont/FreeSansBold.ttf"),
    ("freesans-oblique", "/usr/share/fonts/truetype/freefont/FreeSansOblique.ttf"),
]

# The single-stroke font: each character as strokes on a grid 4 wide and 6 high (y up), arcs as
# many short steps. Shaped like ISO 3098 type B lettering.
def arc(cx, cy, rx, ry, a0, a1, n=16):
    return [(cx + rx * math.cos(math.radians(a0 + (a1 - a0) * k / n)), cy + ry * math.sin(math.radians(a0 + (a1 - a0) * k / n))) for k in range(n + 1)]


STROKES = {
    "0": [arc(2, 3, 2, 3, 0, 360, 32)],
    "1": [[(0.8, 4.6), (2.4, 6), (2.4, 0)]],
    "2": [arc(2, 4.3, 2, 1.7, 160, -20, 12) + [(0, 0), (4, 0)]],
    "3": [arc(2, 4.6, 1.8, 1.4, 160, -90, 14), arc(2, 1.6, 2, 1.6, 90, -160, 14)],
    "4": [[(3, 0), (3, 6), (0, 1.6), (4, 1.6)]],
    "5": [[(3.8, 6), (0.4, 6), (0.2, 3.4)] + arc(2, 2, 2, 2, 130, -150, 18)],
    "6": [arc(2, 3, 2, 3, 60, 180, 10) + arc(2, 2, 2, 2, 180, 540, 24)],
    "7": [[(0, 6), (4, 6), (1.4, 0)]],
    "8": [arc(2, 4.6, 1.7, 1.4, 0, 360, 24), arc(2, 1.6, 2, 1.6, 0, 360, 24)],
    "9": [arc(2, 4, 2, 2, 0, 360, 24) + arc(2, 3, 2, 3, 0, -120, 10)],
    "R": [[(0, 0), (0, 6), (2.6, 6)] + arc(2.6, 4.5, 1.4, 1.5, 90, -90, 10) + [(2.6, 3), (0, 3)], [(1.8, 3), (4, 0)]],
    "Ø": [arc(2, 3, 2, 2, 0, 360, 32), [(-0.2, 0.4), (4.2, 5.6)]],
    "x": [[(0, 0), (3, 4)], [(0, 4), (3, 0)]],
    "M": [[(0, 0), (0, 6), (2, 2), (4, 6), (4, 0)]],
    "°": [arc(0.8, 5.2, 0.8, 0.8, 0, 360, 16)],
    ".": [arc(0.3, 0.3, 0.3, 0.3, 0, 360, 8)],
    "A": [[(0, 0), (2, 6), (4, 0)], [(0.7, 2), (3.3, 2)]],
    "C": [arc(2.2, 3, 2.2, 3, 50, 310, 24)],
    "D": [[(0, 0), (0, 6), (1.6, 6)] + arc(1.6, 3, 2.4, 3, 90, -90, 16) + [(0, 0)]],
    "E": [[(4, 6), (0, 6), (0, 0), (4, 0)], [(0, 3), (3, 3)]],
    "F": [[(4, 6), (0, 6), (0, 0)], [(0, 3), (3, 3)]],
    "G": [arc(2.2, 3, 2.2, 3, 50, 340, 24) + [(4.3, 2.4), (2.4, 2.4)]],
    "H": [[(0, 0), (0, 6)], [(4, 0), (4, 6)], [(0, 3), (4, 3)]],
    "I": [[(0, 0), (0, 6)]],
    "J": [[(4, 6)] + arc(2, 2, 2, 2, 0, -180, 12)],
    "K": [[(0, 0), (0, 6)], [(4, 6), (0, 2)], [(1.4, 3.4), (4, 0)]],
    "L": [[(0, 6), (0, 0), (4, 0)]],
    "N": [[(0, 0), (0, 6), (4, 0), (4, 6)]],
    "O": [arc(2, 3, 2, 3, 0, 360, 32)],
    "P": [[(0, 0), (0, 6), (2.6, 6)] + arc(2.6, 4.5, 1.4, 1.5, 90, -90, 10) + [(2.6, 3), (0, 3)]],
    "S": [arc(2, 4.5, 1.9, 1.5, 20, 270, 14) + arc(2, 1.5, 2, 1.5, 90, -160, 14)],
    "T": [[(0, 6), (4, 6)], [(2, 6), (2, 0)]],
    "U": [[(0, 6), (0, 2)] + arc(2, 2, 2, 2, 180, 360, 14) + [(4, 6)]],
    "Y": [[(0, 6), (2, 3), (4, 6)], [(2, 3), (2, 0)]],
}


def stroked(ch, slant, narrow=1.0):
    """The stroke font's glyph drawn big, black on white, with the digits' foot and height;
    `narrow` scales its width (0.7: the narrow lettering of ISO 3098 type B that CAD programs
    draw)."""
    img = Image.new("L", (BIG * 2, BIG * 2), 255)
    d = ImageDraw.Draw(img)
    k = BIG / 6.0
    ox, oy = BIG / 2, BIG * 1.5
    width = max(2, int(k * 0.55))
    for stroke in STROKES[ch]:
        pts = [(ox + (x * narrow + y * math.tan(math.radians(slant))) * k, oy - y * k) for x, y in stroke]
        if len(pts) == 1:
            pts = pts * 2
        d.line(pts, fill=0, width=width, joint="curve")
        for p in pts[:: max(1, len(pts) - 1)]:
            d.ellipse([p[0] - width / 2, p[1] - width / 2, p[0] + width / 2, p[1] + width / 2], fill=0)
    return img, oy, 6 * k


def typeset(path, ch):
    """A font's glyph drawn big, black on white, with the digits' foot and height."""
    font = ImageFont.truetype(path, BIG)
    img = Image.new("L", (BIG * 3, BIG * 3), 255)
    d = ImageDraw.Draw(img)
    d.text((BIG, BIG), ch, font=font, fill=0)
    # The digits' foot and height: the 0's ink box.
    ref = Image.new("L", (BIG * 3, BIG * 3), 255)
    ImageDraw.Draw(ref).text((BIG, BIG), "0", font=font, fill=0)
    box = Image.eval(ref, lambda v: 255 - v).getbbox()
    return img, box[3], box[3] - box[1]


def picture(img, foot, height):
    box = Image.eval(img, lambda v: 255 - v).getbbox()
    if box is None:
        return None
    crop = Image.eval(img.crop(box), lambda v: 255 - v)
    cells = crop.resize((GW, GH), Image.BOX)
    w, h = box[2] - box[0], box[3] - box[1]
    return {
        "aspect": w / h,
        "height": h / height,
        "foot": (foot - box[3]) / height,
        "cells": list(cells.tobytes()),
    }


def main():
    rows = []
    for name, path in FONTS:
        if not Path(path).exists():
            raise SystemExit(f"missing font {path}")
        font = ImageFont.truetype(path, BIG)
        for ch, reads in CHARS.items():
            # Only glyphs the font has (a missing one draws as an empty box or nothing).
            if ch not in "0123456789" + LETTERS and font.getmask(ch).getbbox() == font.getmask("￿").getbbox():
                continue
            g = picture(*typeset(path, ch))
            if g:
                rows.append((reads, name, g))
    for slant in (0, 15):
        for ch in STROKES:
            g = picture(*stroked(ch, slant))
            if g:
                rows.append((CHARS.get(ch, ch), f"stroke-{slant}", g))
    # The narrow face, upright, digits and the signs that go with them.
    for ch in STROKES:
        if ch in "0123456789RØx.°":
            g = picture(*stroked(ch, 0, 0.7))
            if g:
                rows.append((CHARS.get(ch, ch), "stroke-narrow", g))
    out = [
        "//! The characters a dimension and its notes are written with, as pictures of their ink to",
        "//! match a scan's printed numbers and words against. Made by tools/make_glyphs.py: do not edit.",
        "",
        f"pub const GW: usize = {GW};",
        f"pub const GH: usize = {GH};",
        "",
        "pub struct Glyph {",
        "    /// What it reads as.",
        "    pub ch: char,",
        "    /// The font it is drawn from (for looking into a misreading).",
        "    #[allow(dead_code)]",
        "    pub font: &'static str,",
        "    /// Its ink box's width over its height.",
        "    pub aspect: f32,",
        "    /// Its height over the font's digit height.",
        "    pub height: f32,",
        "    /// How far its foot sits above the digits' foot, over the digit height.",
        "    pub foot: f32,",
        "    /// Its ink box in GW x GH cells, row by row from the top: each cell's share of ink, 0 to 255.",
        "    pub cells: [u8; GW * GH],",
        "}",
        "",
        "pub const GLYPHS: &[Glyph] = &[",
    ]
    for reads, name, g in rows:
        cells = ", ".join(str(v) for v in g["cells"])
        out.append(f"    Glyph {{ ch: {reads!r}, font: {name!r}, aspect: {g['aspect']:.4f}, height: {g['height']:.4f}, foot: {g['foot']:.4f}, cells: [{cells}] }},".replace("'", '"').replace('ch: "', "ch: '").replace('", font', "', font"))
    out.append("];")
    Path("src/glyphs.rs").write_text("\n".join(out) + "\n")
    print(f"wrote src/glyphs.rs: {len(rows)} glyphs")


if __name__ == "__main__":
    main()
