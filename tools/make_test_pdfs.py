"""Prints test drawings to vector PDF, as a CAD program's PDF output would, in tests/drawings/pdf/.

Each PDF is one of the DXF test drawings, so the part it shows, and its volume, are known. Line
weights are ISO 128's: visible outlines 0.5 mm, everything else 0.25 mm. The DXF's entities are
drawn with reportlab: lines and polylines as paths, circles and arcs as Bézier
curves, hidden and centre lines with dash patterns, dimensions and inserted blocks broken into
the lines, filled arrowheads and text they are drawn with, and text as text. Variants:

  plate-with-holes.pdf      1:1, "SCALE 1:1" in the title block
  block-with-pocket.pdf     drawn half size, "SCALE 1:2"
  l-bracket.pdf             no scale note (read as 1:1)
  countersunk-block.pdf     on a page turned 90 degrees (/Rotate 90)
  mounting-bracket.pdf      hidden and centre lines drawn as separate dash strokes, as AutoCAD
                            prints linetypes; its title block, an inserted block, says
                            "SCALE 1:1"
  cover-plate.pdf           saved with compressed object streams (PDF 1.5)
  two-page-plate.pdf        the plate on page 2, after a cover sheet of notes in a frame (page 1)
  flange-plate-inch.pdf     the inch flange plate printed half size, no scale note: read in
                            inches at 1:2 from its dimensions
  stroked-dims-block.pdf    the block printed half size, no scale note, its numbers drawn as
                            lines with a stroke font (no text in the file)
  stroked-gasket-plate.pdf  the one-view gasket plate, all its lettering (its "6 MM PLATE" note
                            among it) drawn with the stroke font
  staircase-plate.pdf       the plate, its circles printed as short lines on a 0.06 pt grid
                            (a staircase, as LibreCAD prints curves)
  staircase-bracket.pdf     the mounting bracket so, its R3 corner a staircase arc
  outlined-arrows-block.pdf the countersunk block printed at 2.5:1, no scale note, its
                            arrowheads filled and outlined ("B"), over 6 mm long
  sectioned-block.pdf       the sectioned block (a full section with its hatching as lines),
                            printed for the scan of it on a busy sheet (make_test_scans.py)

Run from the repository root:  python tools/make_test_pdfs.py   (needs: pip install ezdxf reportlab pikepdf)
"""

import math
from pathlib import Path

import ezdxf
import pikepdf
from ezdxf import bbox
from reportlab.lib.pagesizes import A3, landscape
from reportlab.pdfgen import canvas

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "tests" / "drawings" / "pdf"
PT = 72 / 25.4  # points per millimetre

DASHES = {"HIDDEN": [3, 1.5], "CENTER": [12, 2, 2, 2]}


def xy(v):
    return (v[0], v[1])


def linetype(doc, e):
    lt = e.dxf.get("linetype", "BYLAYER")
    if lt.upper() in ("BYLAYER", "BYBLOCK"):
        layer = doc.layers.get(e.dxf.layer) if doc.layers.has_entry(e.dxf.layer) else None
        lt = layer.dxf.linetype if layer else "CONTINUOUS"
    lt = lt.upper()
    if any(k in lt for k in ("CENTER", "CENTRE", "DASHDOT")):
        return "CENTER"
    if any(k in lt for k in ("HIDDEN", "DASH", "ISO02")):
        return "HIDDEN"
    return "CONTINUOUS"


# A narrow single-stroke font, as CAD programs' stroke fonts print lettering: each character on
# a 4 x 6 grid (6 the digits' height), its curves printed as many short straight lines.
def _arc(cx, cy, rx, ry, a0, a1, n=12):
    return [(cx + rx * math.cos(math.radians(a0 + (a1 - a0) * i / n)), cy + ry * math.sin(math.radians(a0 + (a1 - a0) * i / n))) for i in range(n + 1)]


STROKE_FONT = {
    "0": [_arc(2, 3, 2, 3, 0, 360, 28)],
    "1": [[(1, 5), (2, 6), (2, 0)]],
    "2": [_arc(2, 4.2, 2, 1.8, 165, -30, 10) + [(0, 0), (4, 0)]],
    "3": [_arc(2, 4.6, 1.8, 1.4, 160, -90, 12), _arc(2, 1.6, 2, 1.6, 90, -160, 12)],
    "4": [[(3, 0), (3, 6), (0, 1.8), (4, 1.8)]],
    "5": [[(3.8, 6), (0.3, 6), (0.1, 3.4)] + _arc(2, 2, 2, 2, 125, -150, 14)],
    "6": [_arc(2, 3, 2, 3, 70, 180, 8) + _arc(2, 2, 2, 2, 180, 540, 20)],
    "7": [[(0, 6), (4, 6), (1.2, 0)]],
    "8": [_arc(2, 4.6, 1.7, 1.4, 0, 360, 20), _arc(2, 1.6, 2, 1.6, 0, 360, 20)],
    "9": [_arc(2, 4, 2, 2, 0, 360, 20) + _arc(2, 3, 2, 3, 0, -110, 8)],
    ".": [_arc(0.3, 0.3, 0.3, 0.3, 0, 360, 6)],
    ":": [_arc(0.3, 0.3, 0.3, 0.3, 0, 360, 6), _arc(0.3, 3.3, 0.3, 0.3, 0, 360, 6)],
    # Capitals, for notes.
    "A": [[(0, 0), (2, 6), (4, 0)], [(0.7, 2), (3.3, 2)]],
    "C": [_arc(2.2, 3, 2.2, 3, 50, 310, 16)],
    "D": [[(0, 0), (0, 6), (1.8, 6)] + _arc(1.8, 3, 2.2, 3, 90, -90, 12) + [(0, 0)]],
    "E": [[(4, 6), (0, 6), (0, 0), (4, 0)], [(0, 3), (3, 3)]],
    "G": [_arc(2.2, 3, 2.2, 3, 50, 340, 16) + [(4.2, 2.5), (2.5, 2.5)]],
    "H": [[(0, 0), (0, 6)], [(4, 0), (4, 6)], [(0, 3), (4, 3)]],
    "I": [[(2, 0), (2, 6)]],
    "K": [[(0, 0), (0, 6)], [(4, 6), (0, 2)], [(1.3, 3.2), (4, 0)]],
    "L": [[(0, 6), (0, 0), (4, 0)]],
    "M": [[(0, 0), (0, 6), (2, 2.5), (4, 6), (4, 0)]],
    "N": [[(0, 0), (0, 6), (4, 0), (4, 6)]],
    "O": [_arc(2, 3, 2, 3, 0, 360, 28)],
    "P": [[(0, 0), (0, 6), (2.5, 6)] + _arc(2.5, 4.5, 1.5, 1.5, 90, -90, 8) + [(0, 3)]],
    "R": [[(0, 0), (0, 6), (2.5, 6)] + _arc(2.5, 4.5, 1.5, 1.5, 90, -90, 8) + [(0, 3)], [(2, 3), (4, 0)]],
    "S": [_arc(2, 4.5, 1.9, 1.5, 20, 270, 10) + _arc(2, 1.5, 2, 1.5, 90, -160, 10)],
    "T": [[(0, 6), (4, 6)], [(2, 6), (2, 0)]],
    "U": [[(0, 6), (0, 2)] + _arc(2, 2, 2, 2, 180, 360, 10) + [(4, 6)]],
}


class Printer:
    def __init__(self, c, scale, origin, broken_dashes=False, one_weight=None, weights=(0.5, 0.25), dash=1.0, hidden=None, stroke_font=False, staircase=0.0, outlined_fills=False, broken_dims=False):
        self.broken_dims = broken_dims
        self.c, self.k, self.origin, self.broken = c, PT / scale, origin, broken_dashes
        self.outlined_fills = outlined_fills
        self.stroke_font = stroke_font
        self.staircase = staircase
        self.one_weight = one_weight
        self.weights = weights
        self.dash = dash
        self.hidden = hidden

    def p(self, x, y):
        return (x - self.origin[0]) * self.k + 20 * PT, (y - self.origin[1]) * self.k + 20 * PT

    def style(self, kind):
        # ISO 128 line weights: visible outlines thick (0.5 mm), everything else thin (0.25 mm):
        # hidden and centre lines, and dimensions ("THIN"); or the weights given.
        # Or every line one weight (mm), as many hand drawings and some CAD prints come.
        self.c.setLineWidth((self.one_weight or (self.weights[0] if kind == "CONTINUOUS" else self.weights[1])) * PT)
        pattern = list(self.hidden) if kind == "HIDDEN" and self.hidden else DASHES.get(kind)
        self.c.setDash([v * self.dash for v in pattern] if pattern and not self.broken else [])

    def line(self, a, b, kind):
        if self.broken and kind in DASHES:
            # AutoCAD-style: each dash its own stroke. Hidden: 3 mm on, 1.5 off; centre: 12 on,
            # 2 off, 2 on, 2 off (on the paper).
            (x0, y0), (x1, y1) = self.p(*a), self.p(*b)
            length = math.hypot(x1 - x0, y1 - y0)
            pattern = [3, 1.5] if kind == "HIDDEN" else [12, 2, 2, 2]
            t, k = 0.0, 0
            self.style("THIN")
            while t < length:
                step = pattern[k % len(pattern)] * PT
                if k % 2 == 0:
                    s, e = t / length, min(t + step, length) / length
                    self.c.line(x0 + (x1 - x0) * s, y0 + (y1 - y0) * s, x0 + (x1 - x0) * e, y0 + (y1 - y0) * e)
                t += step
                k += 1
            return
        self.style(kind)
        self.c.line(*self.p(*a), *self.p(*b))

    def stairs(self, x, y, rr, start, sweep):
        """A curve as LibreCAD prints it: short straight lines, their points rounded to a grid
        `staircase` points across."""
        g = self.staircase
        n = max(16, int(abs(sweep) / 360 * 2 * math.pi * rr / (2 * g)))
        pts = []
        for i in range(n + 1):
            a = math.radians(start + sweep * i / n)
            q = (round((x + rr * math.cos(a)) / g) * g, round((y + rr * math.sin(a)) / g) * g)
            if not pts or q != pts[-1]:
                pts.append(q)
        path = self.c.beginPath()
        path.moveTo(*pts[0])
        for q in pts[1:]:
            path.lineTo(*q)
        self.c.drawPath(path, stroke=1, fill=0)

    def arc(self, centre, r, start, end, kind):
        self.style(kind)
        x, y = self.p(*centre)
        rr = r * self.k
        sweep = (end - start) % 360 or 360
        if self.staircase:
            return self.stairs(x, y, rr, start, sweep)
        path = self.c.beginPath()
        path.arc(x - rr, y - rr, x + rr, y + rr, startAng=start, extent=sweep)
        self.c.drawPath(path, stroke=1, fill=0)

    def circle(self, centre, r, kind):
        self.style(kind)
        x, y = self.p(*centre)
        if self.staircase:
            return self.stairs(x, y, r * self.k, 0, 360)
        self.c.circle(x, y, r * self.k, stroke=1, fill=0)

    def fill(self, points):
        self.c.setDash([])
        path = self.c.beginPath()
        path.moveTo(*self.p(*points[0]))
        for q in points[1:]:
            path.lineTo(*self.p(*q))
        path.close()
        # (LibreCAD fills and outlines its arrowheads: the PDF's "B".)
        self.c.drawPath(path, stroke=1 if self.outlined_fills else 0, fill=1)

    def text(self, at, s, height, rotation=0.0, attach=7):
        """`attach`: where `at` is on the text, as MTEXT's attachment point says (1 top left, 2 top
        centre, ... 5 middle centre, ... 9 bottom right); 7, its bottom left, is TEXT's insertion
        point. `rotation`: degrees anticlockwise, as the drawing turns the text (a vertical
        dimension's number reads from the right)."""
        s = s.replace("%%c", "Ø").replace("%%d", "°").replace("\\P", " ")
        size = max(height * self.k, 4)
        width = self.c.stringWidth(s, "Helvetica", size)
        cap = 0.72 * size  # Helvetica's capitals and digits
        dx = -width * {1: 0, 2: 0.5, 3: 1}[(attach - 1) % 3 + 1]
        dy = -cap * {1: 1, 2: 0.5, 3: 0}[(attach - 1) // 3 + 1]
        self.c.saveState()
        self.c.translate(*self.p(*at))
        self.c.rotate(rotation)
        if self.stroke_font:
            # Drawn with the stroke font, every short line a path of its own: no text at all.
            u = cap / 6
            width = sum(5.4 * u if ch != "." else 1.6 * u for ch in s) - 1.4 * u
            dx = -width * {1: 0, 2: 0.5, 3: 1}[(attach - 1) % 3 + 1]
            self.c.setLineWidth(0.25 * PT)
            x = dx
            for ch in s:
                for stroke in STROKE_FONT.get(ch, []):
                    for a, b in zip(stroke, stroke[1:]):
                        self.c.line(x + a[0] * u, dy + a[1] * u, x + b[0] * u, dy + b[1] * u)
                x += 5.4 * u if ch != "." else 1.6 * u
        else:
            self.c.setFont("Helvetica", size)
            self.c.drawString(dx, dy, s)
        self.c.restoreState()

    def entity(self, doc, e, kind=None):
        t = e.dxftype()
        kind = kind or linetype(doc, e)
        if t == "LINE":
            self.line(xy(e.dxf.start), xy(e.dxf.end), kind)
        elif t == "CIRCLE":
            self.circle(xy(e.dxf.center), e.dxf.radius, kind)
        elif t == "ARC":
            self.arc(xy(e.dxf.center), e.dxf.radius, e.dxf.start_angle, e.dxf.end_angle, kind)
        elif t in ("LWPOLYLINE", "POLYLINE"):
            for v in e.virtual_entities():
                self.entity(doc, v, kind)
        elif t in ("SOLID", "TRACE"):
            pts = [xy(v) for v in e.vertices()]
            self.fill(pts[:3] if len(pts) < 4 or pts[2] == pts[3] else [pts[0], pts[1], pts[3], pts[2]])
        elif t in ("TEXT", "MTEXT"):
            text = e.plain_text() if t == "MTEXT" else e.dxf.text
            at = xy(e.dxf.insert)
            if t == "MTEXT":
                direction = e.dxf.get("text_direction")
                rotation = math.degrees(math.atan2(direction[1], direction[0])) if direction else e.dxf.get("rotation", 0.0)
                self.text(at, text, e.dxf.get("char_height", 3), rotation, e.dxf.get("attachment_point", 1))
            else:
                halign, valign = e.dxf.get("halign", 0), e.dxf.get("valign", 0)
                attach = {3: 1, 2: 4, 1: 7, 0: 7}[valign] + {0: 0, 1: 1, 4: 1, 2: 2}.get(halign, 0)
                if halign or valign:
                    at = xy(e.dxf.align_point)
                self.text(at, text, e.dxf.get("height", 3), e.dxf.get("rotation", 0.0), attach)
        elif t == "DIMENSION" and self.broken_dims:
            # Creo prints a dimension line in two, from each arrowhead in to a gap for the
            # number: a line with both ends at arrowheads is split around its middle.
            parts = list(e.virtual_entities())
            tips = [xy(p.dxf.insert) for p in parts if p.dxftype() == "INSERT"] + [xy(v) for p in parts if p.dxftype() == "SOLID" for v in p.vertices()]
            near = lambda q: any(math.dist(q, t) < 3.0 for t in tips)
            for v in parts:
                if v.dxftype() == "LINE" and near(xy(v.dxf.start)) and near(xy(v.dxf.end)):
                    a, b = xy(v.dxf.start), xy(v.dxf.end)
                    at = lambda f: (a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f)
                    self.line(a, at(0.35), "THIN")
                    self.line(at(0.65), b, "THIN")
                else:
                    self.entity(doc, v, "THIN")
        elif t in ("DIMENSION", "INSERT"):
            for v in e.virtual_entities():
                self.entity(doc, v, None if t == "INSERT" else "THIN")


def print_pdf(dxf, pdf, scale=1.0, notes=(), broken_dashes=False, rotate=False, one_weight=None, weights=(0.5, 0.25), dash=1.0, hidden=None, cover=False, stroked_notes=0, leaders=(), stroke_font=False, staircase=0.0, outlined_fills=False, broken_dims=False):
    """`dash`: the dash patterns' unit, in points (1: the patterns' numbers are points; PT: they
    are millimetres, as ISO 128 dashes on a printed page are). `hidden`: the hidden lines' own
    pattern (dash, gap), in the same unit, in place of the usual. `stroked_notes`: that many
    characters of notes drawn as strokes, not text, as Creo and some other programs print
    lettering (thousands of short lines, many of them slanted alike). `leaders`: notes on
    leaders, as Creo prints them: each (from, to, characters), points in drawing units, the
    leader a plain line from a point on the outline to the note, the note's characters drawn as
    strokes (closed letters among them: D, O, B) just past its end. `stroke_font`: all lettering
    drawn with a stroke font, as lines, with no text in the PDF. `staircase`: circles and arcs
    drawn as short lines with their points rounded to a grid that many points across, as LibreCAD
    prints them. `outlined_fills`: arrowheads filled and outlined ("B"), as LibreCAD prints them.
    `broken_dims`: dimension lines printed in two halves, a gap between them for the number, as
    Creo prints them."""
    doc = ezdxf.readfile(dxf)
    msp = doc.modelspace()
    # The drawing's lower-left corner on the paper's.
    box = bbox.extents(msp)
    origin = (box.extmin.x, box.extmin.y)
    c = canvas.Canvas(str(pdf), pagesize=landscape(A3))
    if cover:
        # A cover sheet: a frame, a title and notes, no views.
        w, h = landscape(A3)
        c.setLineWidth(0.7 * PT)
        c.rect(10 * PT, 10 * PT, w - 20 * PT, h - 20 * PT)
        c.setFont("Helvetica", 14)
        c.drawString(30 * PT, h - 40 * PT, "PLATE WITH HOLES - DRAWING SET")
        c.setFont("Helvetica", 10)
        for i, line in enumerate(["GENERAL NOTES", "1. ALL DIMENSIONS IN MM", "2. REMOVE SHARP EDGES", "3. MATERIAL: 6082-T6", "SHEET 2: VIEWS"]):
            c.drawString(30 * PT, h - (60 + 8 * i) * PT, line)
        c.showPage()
    printer = Printer(c, scale, origin, broken_dashes, one_weight, weights, dash, hidden, stroke_font, staircase, outlined_fills, broken_dims)
    for e in msp:
        printer.entity(doc, e)
    for i, note in enumerate(notes):
        printer.text((origin[0] + 5 * scale, origin[1] - 10 * scale - i * 6 * scale), note, 3.5 * scale)
    for start, end, count in leaders:
        printer.line(start, end, "CONTINUOUS")
        # D, O and B in turn, 3.5 mm high on the paper, starting where the leader ends.
        k = 1.0 / printer.k * PT  # drawing units per paper millimetre
        shapes = [
            [((0, 0), (0, 3.5)), ((0, 3.5), (1.5, 3.0)), ((1.5, 3.0), (2.0, 1.75)), ((2.0, 1.75), (1.5, 0.5)), ((1.5, 0.5), (0, 0))],
            [((0.5, 0), (1.5, 0)), ((1.5, 0), (2.0, 1.75)), ((2.0, 1.75), (1.5, 3.5)), ((1.5, 3.5), (0.5, 3.5)), ((0.5, 3.5), (0, 1.75)), ((0, 1.75), (0.5, 0))],
            [((0, 0), (0, 3.5)), ((0, 3.5), (1.6, 3.5)), ((1.6, 3.5), (1.6, 1.75)), ((1.6, 1.75), (0, 1.75)), ((0, 1.75), (2.0, 1.75)), ((2.0, 1.75), (2.0, 0)), ((2.0, 0), (0, 0))],
        ]
        for n in range(count):
            x0 = end[0] + (1.0 + n * 2.6) * k
            for a, b in shapes[n % 3]:
                printer.line((x0 + a[0] * k, end[1] + a[1] * k), (x0 + b[0] * k, end[1] + b[1] * k), "CONTINUOUS")
    if stroked_notes:
        # Characters 2.5 mm high, 2 mm apart, in lines of 120, across the top of the sheet,
        # each drawn as its strokes: A, N, Z, V, K and M in an irregular order, as words are.
        glyphs = [
            [((0, 0), (0.8, 2.5)), ((0.8, 2.5), (1.6, 0)), ((0.3, 1.0), (1.3, 1.0))],
            [((0, 0), (0, 2.5)), ((0, 2.5), (1.6, 0)), ((1.6, 0), (1.6, 2.5))],
            [((0, 2.5), (1.6, 2.5)), ((1.6, 2.5), (0, 0)), ((0, 0), (1.6, 0))],
            [((0, 2.5), (0.8, 0)), ((0.8, 0), (1.6, 2.5))],
            [((0, 0), (0, 2.5)), ((0, 1.1), (1.5, 2.5)), ((0.5, 1.6), (1.6, 0))],
            [((0, 0), (0, 2.5)), ((0, 2.5), (0.8, 1.2)), ((0.8, 1.2), (1.6, 2.5)), ((1.6, 2.5), (1.6, 0))],
        ]
        c.setLineWidth(0.25 * PT)
        for k in range(stroked_notes):
            x, y = (12 + (k % 120) * 2.0) * PT, (215 + (k // 120) * 3.5) * PT
            for a, b in glyphs[(k * 7 + k // 5) % 6]:
                c.line(x + a[0] * PT, y + a[1] * PT, x + b[0] * PT, y + b[1] * PT)
    c.showPage()
    c.save()
    if rotate:
        turn(pdf)


def turn(pdf):
    """Turns the page 90 degrees with /Rotate, drawing its content turned the other way, so it
    still looks the same: a PDF the reader has to turn upright."""
    with pikepdf.open(pdf, allow_overwriting_input=True) as p:
        page = p.pages[0]
        w, h = float(page.MediaBox[2]), float(page.MediaBox[3])
        page.MediaBox = [0, 0, h, w]
        page.Rotate = 90
        # Content drawn on the landscape page goes onto the portrait one turned 90 degrees
        # anticlockwise; the viewer turns it 90 degrees clockwise back.
        page.contents_add(pikepdf.Stream(p, f"q 0 1 -1 0 {h} 0 cm".encode()), prepend=True)
        page.contents_add(pikepdf.Stream(p, b"Q"))
        p.save(pdf)


def compress(pdf):
    with pikepdf.open(pdf, allow_overwriting_input=True) as p:
        p.save(pdf, object_stream_mode=pikepdf.ObjectStreamMode.generate, compress_streams=True)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    d = ROOT / "tests" / "drawings"
    print_pdf(d / "plate-with-holes.dxf", OUT / "plate-with-holes.pdf", notes=["SCALE 1:1"])
    print_pdf(d / "block-with-pocket.dxf", OUT / "block-with-pocket.pdf", scale=2.0, notes=["SCALE 1:2"])
    print_pdf(d / "l-bracket.dxf", OUT / "l-bracket.pdf")
    print_pdf(d / "real" / "mounting-bracket.dxf", OUT / "mounting-bracket.pdf", broken_dashes=True)
    print_pdf(d / "real" / "countersunk-block.dxf", OUT / "countersunk-block.pdf", notes=["SCALE 1:1"], rotate=True)
    print_pdf(d / "real" / "cover-plate.dxf", OUT / "cover-plate.pdf", notes=["SCALE 1:1"])
    compress(OUT / "cover-plate.pdf")
    print_pdf(d / "real" / "gasket-plate.dxf", OUT / "gasket-plate.pdf", notes=["SCALE 1:1"])
    print_pdf(d / "real" / "field-sketch.dxf", OUT / "field-sketch.pdf")
    print_pdf(d / "plate-with-holes.dxf", OUT / "two-page-plate.pdf", notes=["SCALE 1:1"], cover=True)
    print_pdf(d / "real" / "sectioned-block.dxf", OUT / "sectioned-block.pdf", notes=["SCALE 1:1"])
    print_pdf(d / "real" / "sectioned-block.dxf", OUT / "stroked-notes-block.pdf", notes=["SCALE 1:1"], stroked_notes=2400)
    print_pdf(d / "block-with-pocket.dxf", OUT / "leader-notes-block.pdf", notes=["SCALE 1:1"], leaders=[((80, 75), (95, 112), 12), ((0, 15), (-25, 42), 9), ((40, 0), (55, -14), 10)])
    # The block printed half size, no scale note, every number drawn as strokes: the scale only
    # its dimensions say.
    print_pdf(d / "block-with-pocket.dxf", OUT / "stroked-dims-block.pdf", scale=2.0, stroke_font=True)
    # The one-view gasket plate so: its "6 MM PLATE" note in strokes too.
    print_pdf(d / "real" / "gasket-plate.dxf", OUT / "stroked-gasket-plate.pdf", notes=["SCALE 1:1"], stroke_font=True)
    # The plate with its circles printed as LibreCAD prints them: short lines on a 0.06 pt grid.
    print_pdf(d / "plate-with-holes.dxf", OUT / "staircase-plate.pdf", notes=["SCALE 1:1"], staircase=0.06)
    # And the mounting bracket so: its rounded corner an arc of short lines between exact ones.
    print_pdf(d / "real" / "mounting-bracket.dxf", OUT / "staircase-bracket.pdf", staircase=0.06)
    # The countersunk block printed at 2.5:1, no scale note, its arrowheads filled and outlined
    # as LibreCAD prints them (over 6 mm long at that size).
    print_pdf(d / "real" / "countersunk-block.dxf", OUT / "outlined-arrows-block.pdf", scale=0.4, outlined_fills=True)
    print_pdf(d / "real" / "mounting-bracket.dxf", OUT / "broken-dims-bracket.pdf", broken_dims=True)
    print_pdf(d / "real" / "misread-thickness.dxf", OUT / "misread-thickness.pdf", scale=0.5)
    # The one-view turned shaft: its diameters' "Ø" printed as text.
    print_pdf(d / "real" / "turned-shaft.dxf", OUT / "turned-shaft.pdf")
    # The flat pattern with noted bends: its bend lines printed as centre-line dashes.
    print_pdf(d / "real" / "flat-bracket.dxf", OUT / "flat-bracket.pdf")
    # The inch flange plate printed half size (an inch is 12.7 mm of paper), no scale note: its
    # dimensions say both the scale and that they are in inches.
    print_pdf(d / "real" / "flange-plate-inch.dxf", OUT / "flange-plate-inch.pdf", scale=2 / 25.4)
    for f in sorted(OUT.glob("*.pdf")):
        print(f"wrote tests/drawings/pdf/{f.name}")


if __name__ == "__main__":
    main()
