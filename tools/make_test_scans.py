"""Makes test scans of drawings, in tests/drawings/scan/, from the test PDFs.

Each scan is one of the test PDFs rendered to an image, so the part it shows, and its volume,
are known. Each is rendered at four times its resolution and scaled down, so lines have soft
edges and true widths, as a scanner gives. Variants:

  plate-with-holes.png      200 dpi PNG, the resolution written in the file
  l-bracket.png             200 dpi PNG
  block-with-pocket.jpg     200 dpi JPEG (quality 85), drawn at 1:2
  mounting-bracket.jpg      150 dpi JPEG (quality 75), turned 1.2 degrees, with speckle and a
                            grey cast, as a quick scan of a print comes out
  sectioned-busy.png        the sectioned block (its front view a full section, hatched at 45
                            degrees to the outline's corners) at 200 dpi on the same busy sheet:
                            its hatching and the panel's must be set aside, the outline's
                            corners the hatching took closed again, and the bore cut 18 deep
  busy-sheet.png            the mounting bracket at 200 dpi with a busy sheet around it: a
                            hatched panel, a shaded block and a page of notes, as textbook
                            sheets have. Thousands of traced lines: it checks the reader stays
                            within its fuel, and the bracket is still read
  field-sketch.jpg          150 dpi JPEG of a plate sketched in one view, turned 0.8 degrees; its
                            thickness is given in the import form
  plate-at-angle.jpg        the plate printed on A3, photographed at an angle on a dark desk: the
                            page tipped 22 degrees back and turned 12 degrees, seen by a camera
                            with a 3800 pixel focal length through the photo's middle (4000 x
                            3000 pixels, a phone's 12 megapixels; JPEG), light falling off to one
                            side; no resolution in the file. It must open as the flat scan does
  plate-no-dpi.png          the plate at 150 dpi, the resolution not written in the file, as web
                            images and screenshots come: it is worked out from the A3 page
  countersunk-block.png     200 dpi PNG of the countersunk block (its page turned): its
                            countersink's 90° angle, an arc between arrowheads by its number
  gasket-plate.png          200 dpi PNG of a plate drawn in one view, with round corners that
                            its dimensions' extension lines touch
  plate-screen-dpi.jpg      the plate at 150 dpi saved saying 72 dpi, as images saved for the
                            web say whatever their size: the page, not the file, gives its size
  corner-plate-web.png      a plate in one view as dimensioning exercises come off the web: every
                            line 0.3 mm, drawn at 1:2.9, 150 dpi, cropped to the drawing (no
                            border), 336 x 596 pixels; radius leaders touch its corners
  link-web.jpg              a link as textbook modelling exercises draw it (two bosses, a web
                            whose arcs run smoothly into them, a slot, the bosses' circles drawn
                            whole), top and front views at 1:1.25, outlines 0.8 mm and thin
                            lines 0.3, hidden lines in long dashes with gaps of 0.6 mm (a pixel
                            or two, run together by the ink), as textbooks print them, 89 dpi,
                            JPEG: where an arc
                            runs into a boss the two lines are one smudge for a long way
  one-weight-plate.png      the plate at 200 dpi with every line printed 0.35 mm (outlines,
                            dimensions, centre lines), as many hand drawings and some CAD prints
                            come: no weights to tell the part from its dimensions
  one-weight-bracket.png    the mounting bracket the same way (three views, hidden lines)
  textbook-bracket.jpg      a sheet in a textbook's style, as such sheets come off the web: A4
                            at 89 dpi, JPEG, the resolution not in the file; a bracket at 1:2 in
                            three views (third-angle), its front view a hatched half section, with
                            a shaded pictorial whose edges are heavier than the outlines, outlines
                            and thin lines close in weight (0.8 and 0.55 mm), a border with
                            centring marks and a title block with the projection symbol. Drawn
                            here with reportlab, not from a test PDF

  eared-block.jpg           a block with two ears, a hole through each, on a sheet in the same
                            textbook style (A4, 89 dpi, JPEG, 1:2): its top view a section
                            through the holes, hatched only in the ears either side of each hole,
                            the holes' walls visible lines there
  eared-dims.jpg            the same block dimensioned as the textbook's flanges are (150 dpi): its
                            80 between the holes' centre lines in the section, its 2-Ø12 with
                            the number outside and the arrows pointing in at the walls
  sharp-plate.png           200 dpi PNG of a 6 mm plate in one view whose 40 is drawn to a virtual
                            sharp: thin lines carry a slanted edge and a step's top past the R15
                            blend between them to where they meet

Run from the repository root after tools/make_test_pdfs.py:  python tools/make_test_scans.py
(needs pdftoppm from poppler, and pip install pillow reportlab)
"""

import math
import random
import subprocess
import tempfile
from pathlib import Path

from PIL import Image, ImageFilter
from reportlab.lib.pagesizes import A4
from reportlab.pdfgen import canvas

Image.MAX_IMAGE_PIXELS = None  # the pages are rendered big on purpose, then scaled down

ROOT = Path(__file__).resolve().parent.parent
PDFS = ROOT / "tests" / "drawings" / "pdf"
OUT = ROOT / "tests" / "drawings" / "scan"


def render(pdf, dpi):
    """The page at `dpi`, rendered at four times that and scaled down, averaging: lines' edges
    come out soft and their widths true, as a scanner's optics make them. (Rendered straight at
    `dpi`, lines snap to whole pixels, which no scan does.)"""
    with tempfile.TemporaryDirectory() as tmp:
        subprocess.run(["pdftoppm", "-r", str(4 * dpi), "-gray", "-png", "-singlefile", str(pdf), f"{tmp}/page"], check=True)
        img = Image.open(f"{tmp}/page.png").convert("L")
        return img.resize((img.width // 4, img.height // 4), Image.BOX)


def roughen(img, angle, seed=1):
    """A quick scan: turned a little, slightly blurred, a grey cast and some specks."""
    img = img.rotate(angle, resample=Image.BICUBIC, expand=False, fillcolor=255)
    img = img.filter(ImageFilter.GaussianBlur(0.6))
    img = img.point(lambda v: int(v * 0.86 + 20))
    random.seed(seed)
    px = img.load()
    w, h = img.size
    for _ in range(w * h // 4000):
        x, y = random.randrange(w), random.randrange(h)
        px[x, y] = random.choice((60, 120))
    return img


def busy(img, seed=5):
    """Hatching, a solid shaded shape and many lines of notes, away from the views."""
    from PIL import ImageDraw
    d = ImageDraw.Draw(img)
    w, h = img.size
    # A hatched panel at the top right: 45 degree lines 1.5 mm apart.
    x0, y0, x1, y1 = int(w * 0.62), int(h * 0.08), int(w * 0.92), int(h * 0.40)
    d.rectangle([x0, y0, x1, y1], outline=0, width=4)
    step = 12
    for k in range(-(y1 - y0), x1 - x0, step):
        a = (x0 + max(k, 0), y0 + max(-k, 0))
        b = (x0 + min(k + (y1 - y0), x1 - x0), y0 + min(x1 - x0 - k, y1 - y0))
        d.line([a, b], fill=0, width=2)
    # A solid shaded block with a white hole in it.
    d.ellipse([int(w * 0.66), int(h * 0.46), int(w * 0.86), int(h * 0.62)], fill=40)
    d.ellipse([int(w * 0.73), int(h * 0.51), int(w * 0.79), int(h * 0.57)], fill=255)
    # Notes: many short words.
    random.seed(seed)
    words = "NOTES ALL DIMENSIONS IN MM REMOVE SHARP EDGES FINISH ZINC PLATE MATERIAL S275 DRAWN CHECKED".split()
    for row in range(14):
        text = " ".join(random.choice(words) for _ in range(6))
        d.text((int(w * 0.60), int(h * 0.66) + row * 22), text, fill=0)
    return img


def solve(a, b):
    """x with a x = b (Gaussian elimination, partial pivoting)."""
    n = len(b)
    m = [row[:] + [b[i]] for i, row in enumerate(a)]
    for c in range(n):
        p = max(range(c, n), key=lambda r: abs(m[r][c]))
        m[c], m[p] = m[p], m[c]
        for r in range(n):
            if r != c:
                f = m[r][c] / m[c][c]
                m[r] = [x - f * y for x, y in zip(m[r], m[c])]
    return [m[i][n] / m[i][i] for i in range(n)]


def photographed(page, tip, turn, f, size, seed=7):
    """The page photographed at an angle on a dark desk: tipped `tip` degrees back about its level
    middle line and turned `turn` degrees about its upright one, 1.25 focal lengths (`f`, pixels)
    from a camera looking through the middle of a photo `size` pixels, its light falling off to
    one side, and a little noise."""
    w, h = size
    pw, ph = page.size
    a, b = math.radians(tip), math.radians(turn)
    # The page's longer side seen 0.75 of the photo's width across, square on.
    k = 0.75 * w / pw

    def seen(x, y):
        x, y = (x - pw / 2) * k, (y - ph / 2) * k
        x1, z1 = x * math.cos(b), -x * math.sin(b)
        y2, z2 = y * math.cos(a) - z1 * math.sin(a), y * math.sin(a) + z1 * math.cos(a)
        z = z2 + 1.25 * f
        return w / 2 + f * x1 / z, h / 2 + f * y2 / z

    src = [(0, 0), (pw, 0), (pw, ph), (0, ph)]
    dst = [seen(*p) for p in src]
    # PIL's PERSPECTIVE maps each photo pixel to the page: the eight coefficients from the photo's
    # corners to the page's.
    rows, rhs = [], []
    for (x, y), (u, v) in zip(dst, src):
        rows.append([x, y, 1, 0, 0, 0, -u * x, -u * y])
        rhs.append(u)
        rows.append([0, 0, 0, x, y, 1, -v * x, -v * y])
        rhs.append(v)
    coeffs = solve(rows, rhs)
    shot = page.transform(size, Image.PERSPECTIVE, coeffs, resample=Image.BICUBIC, fillcolor=255)
    mask = Image.new("L", page.size, 255).transform(size, Image.PERSPECTIVE, coeffs, resample=Image.BILINEAR, fillcolor=0)
    desk = Image.new("L", size, 70)
    shot = Image.composite(shot, desk, mask)
    # Light falling off from left to right (paper 250 to about 215), and noise.
    random.seed(seed)
    px = shot.load()
    for y in range(h):
        for x in range(w):
            v = px[x, y] * (1.0 - 0.14 * x / w) + random.gauss(0, 3)
            px[x, y] = max(0, min(255, int(v)))
    return shot


MM = 72 / 25.4
THICK, THIN = 0.8, 0.55  # mm: close weights, as a textbook printed small comes out


def textbook_pdf(path):
    """A4 portrait sheet in a textbook's style, drawn at 1:2, third-angle: a bracket (base
    140 x 80 x 16 with R10 corners, a 50 mm boss standing to 50, a 30 mm bore through, two 12 mm
    holes 104 apart) in front (a half section, hatched), top and right views, with a shaded
    pictorial, border with centring marks, a page number box and a title block with the
    projection symbol. Outlines 0.8 mm, everything else 0.55 mm."""
    c = canvas.Canvas(str(path), pagesize=A4)
    c.setLineCap(0)
    c.setLineJoin(0)

    def w(mm, dash=None):
        c.setLineWidth(mm * MM)
        c.setDash([d * MM for d in dash] if dash else [])

    def L(a, b, width=THICK, dash=None):
        w(width, dash)
        c.line(a[0] * MM, a[1] * MM, b[0] * MM, b[1] * MM)

    def poly(pts, width=THICK, close=True, fill=None):
        p = c.beginPath()
        p.moveTo(pts[0][0] * MM, pts[0][1] * MM)
        for q in pts[1:]:
            p.lineTo(q[0] * MM, q[1] * MM)
        if close:
            p.close()
        if fill is not None:
            c.setFillGray(fill)
        w(width)
        c.drawPath(p, stroke=1 if width else 0, fill=1 if fill is not None else 0)
        c.setFillGray(0)

    def circ(ctr, r, width=THICK):
        w(width)
        c.circle(ctr[0] * MM, ctr[1] * MM, r * MM, stroke=1, fill=0)

    def text(at, s, size=3.5, angle=0, anchor="middle"):
        c.saveState()
        c.translate(at[0] * MM, at[1] * MM)
        c.rotate(angle)
        c.setFont("Helvetica", size * MM)
        tw = c.stringWidth(s, "Helvetica", size * MM)
        x = {"middle": -tw / 2, "start": 0, "end": -tw}[anchor]
        c.drawString(x, 0, s)
        c.restoreState()

    def arrow(tip, toward):
        dx, dy = toward[0] - tip[0], toward[1] - tip[1]
        n = math.hypot(dx, dy)
        ux, uy = dx / n, dy / n
        l, h = 3.0, 0.5
        pts = [tip, (tip[0] + ux * l - uy * h, tip[1] + uy * l + ux * h), (tip[0] + ux * l + uy * h, tip[1] + uy * l - ux * h)]
        poly(pts, width=0.1, fill=0)

    def hdim(x0, x1, y_feature, y_line, label, y_feature1=None):
        """A horizontal dimension between x0 and x1 (page mm), extension lines from the features."""
        y_feature1 = y_feature if y_feature1 is None else y_feature1
        s = 1 if y_line > y_feature else -1
        L((x0, y_feature + s * 1.5), (x0, y_line + s * 2), THIN)
        L((x1, y_feature1 + s * 1.5), (x1, y_line + s * 2), THIN)
        L((x0, y_line), (x1, y_line), THIN)
        arrow((x0, y_line), (x1, y_line))
        arrow((x1, y_line), (x0, y_line))
        text(((x0 + x1) / 2, y_line + 1.2), label)

    def vdim(y0, y1, x_feature, x_line, label, x_feature1=None):
        x_feature1 = x_feature if x_feature1 is None else x_feature1
        s = 1 if x_line > x_feature else -1
        L((x_feature + s * 1.5, y0), (x_line + s * 2, y0), THIN)
        L((x_feature1 + s * 1.5, y1), (x_line + s * 2, y1), THIN)
        L((x_line, y0), (x_line, y1), THIN)
        arrow((x_line, y0), (x_line, y1))
        arrow((x_line, y1), (x_line, y0))
        text((x_line - 1.2, (y0 + y1) / 2), label, angle=90)

    def leader(ctr, r, angle, label):
        """A diameter or radius leader: a line from outside the circle through to its edge."""
        a = math.radians(angle)
        edge = (ctr[0] + r * math.cos(a), ctr[1] + r * math.sin(a))
        far = (ctr[0] + (r + 12) * math.cos(a), ctr[1] + (r + 12) * math.sin(a))
        L(far, edge, THIN)
        arrow(edge, far)
        text((far[0] + 1, far[1] + 0.8), label, anchor="start" if math.cos(a) >= 0 else "end")

    CENTRE = [8, 1.5, 1.5, 1.5]
    HIDDEN = [2.5, 1.2]
    k = 0.5  # drawn at 1:2

    # Border, centring marks, page number box, title block.
    poly([(10, 10), (200, 10), (200, 287), (10, 287)], width=0.7)
    for a, b in [((105, 0), (105, 10)), ((105, 287), (105, 297)), ((0, 148.5), (10, 148.5)), ((200, 148.5), (210, 148.5))]:
        L(a, b, 0.7)
    poly([(185, 277), (200, 277), (200, 287), (185, 287)], width=0.5)
    text((192.5, 279.5), "12", size=5)
    poly([(10, 277), (75, 277), (75, 287), (10, 287)], width=0.5)
    poly([(50, 10), (200, 10), (200, 32), (50, 32)], width=0.7)
    for x in (88, 150, 168):
        L((x, 10), (x, 32), 0.5)
    for y in (17.3, 24.6):
        L((150, y), (180, y), 0.5)
    text((119, 27), "Title", size=4)
    for y, s in ((26.5, "Date"), (19.2, "Design"), (12, "Check")):
        text((159, y), s, size=3.5)
    text((184, 27), "Approve", size=3.5)
    # Third-angle projection symbol: the end view (two circles) on the side of the cone's
    # narrow end.
    circ((60, 21), 5, 0.5)
    circ((60, 21), 2.5, 0.5)
    poly([(70, 18.5), (82, 16), (82, 26), (70, 23.5)], width=0.5)
    L((68, 21), (84, 21), 0.3, CENTRE)

    # Front view (x, z), a half section on the right of its centre line.
    fx, fy = 72, 105

    def F(x, z):
        return (fx + x * k, fy + z * k)

    outline = [(-70, 0), (70, 0), (70, 16), (25, 16), (25, 50), (-25, 50), (-25, 16), (-70, 16)]
    poly([F(*p) for p in outline])
    # Cut faces, hatched at 45 degrees 3 mm apart (on the paper).
    for x0, x1, z0, z1 in [(15, 25, 16, 50), (15, 46, 0, 16), (58, 70, 0, 16)]:
        a, b = F(x0, z0), F(x1, z1)
        c.saveState()
        p = c.beginPath()
        p.rect(a[0] * MM, a[1] * MM, (b[0] - a[0]) * MM, (b[1] - a[1]) * MM)
        c.clipPath(p, stroke=0, fill=0)
        for t in range(-60, 60, 3):
            L((a[0] + t, a[1]), (a[0] + t + 60, a[1] + 60), THIN * 0.8)
        c.restoreState()
    L(F(15, 0), F(15, 50))
    L(F(46, 0), F(46, 16))
    L(F(58, 0), F(58, 16))
    L(F(0, -6), F(0, 56), THIN, CENTRE)
    for x in (-52, 52):
        L(F(x, -4), F(x, 20), THIN, CENTRE)
    hdim(F(-70, 0)[0], F(70, 0)[0], F(0, 0)[1], F(0, 0)[1] - 14, "140")
    hdim(F(-25, 0)[0], F(25, 0)[0], F(0, 50)[1], F(0, 50)[1] + 8, "Ø50")
    hdim(F(46, 0)[0], F(58, 0)[0], F(0, 0)[1], F(0, 0)[1] - 7, "Ø12")
    vdim(F(0, 0)[1], F(0, 16)[1], F(-70, 0)[0], F(-70, 0)[0] - 8, "16")
    vdim(F(0, 0)[1], F(0, 50)[1], F(-70, 0)[0], F(-70, 0)[0] - 16, "50", x_feature1=F(-25, 0)[0])

    # Top view (x, y), above the front view.
    tx, ty = fx, 175

    def T(x, y):
        return (tx + x * k, ty + y * k)

    r = 10
    pts = []
    for cx, cy, a0 in [(60, -30, -90), (60, 30, 0), (-60, 30, 90), (-60, -30, 180)]:
        for i in range(0, 91, 5):
            a = math.radians(a0 + i)
            pts.append(T(cx + r * math.cos(a), cy + r * math.sin(a)))
    poly(pts)
    circ(T(0, 0), 25 * k)
    circ(T(0, 0), 15 * k)
    for x in (-52, 52):
        circ(T(x, 0), 6 * k)
        L(T(x - 10, 0), T(x + 10, 0), THIN, CENTRE)
        L(T(x, -10), T(x, 10), THIN, CENTRE)
    L(T(-34, 0), T(34, 0), THIN, CENTRE)
    L(T(0, -34), T(0, 34), THIN, CENTRE)
    vdim(T(0, -40)[1], T(0, 40)[1], T(70, 0)[0], T(70, 0)[0] + 8, "80")
    hdim(T(-52, 0)[0], T(52, 0)[0], T(0, 40)[1], T(0, 40)[1] + 8, "104")
    leader(T(0, 0), 15 * k, 135, "Ø30")
    leader(T(60, 30), 10 * k, 45, "R10")

    # Right view (y, z), to the right of the front view.
    rx, ry = 160, fy

    def R(y, z):
        return (rx + y * k, ry + z * k)

    poly([R(*p) for p in [(-40, 0), (40, 0), (40, 16), (25, 16), (25, 50), (-25, 50), (-25, 16), (-40, 16)]])
    for y in (-15, 15):
        L(R(y, 0), R(y, 50), THIN, HIDDEN)
    for y in (-6, 6):
        L(R(y, 0), R(y, 16), THIN, HIDDEN)
    L(R(0, -6), R(0, 56), THIN, CENTRE)
    hdim(R(-40, 0)[0], R(40, 0)[0], R(0, 0)[1], R(0, 0)[1] - 14, "80")

    # A shaded pictorial (isometric) at the top right: faces filled grey, edges heavy.
    ox, oy, s = 150, 235, 0.32

    def I(x, y, z):
        return (ox + (x - y) * math.cos(math.radians(30)) * s, oy + ((x + y) * math.sin(math.radians(30)) + z) * s)

    top = [I(-70, -40, 16), I(70, -40, 16), I(70, 40, 16), I(-70, 40, 16)]
    poly([I(-70, -40, 0), I(70, -40, 0), I(70, -40, 16), I(-70, -40, 16)], width=1.0, fill=0.45)
    poly([I(-70, -40, 0), I(-70, 40, 0), I(-70, 40, 16), I(-70, -40, 16)], width=1.0, fill=0.25)
    poly(top, width=1.0, fill=0.8)
    # The boss: strips shaded across the cylinder, then its top.
    n = 24
    for i in range(n):
        a0 = math.radians(135 + 180 * i / n)
        a1 = math.radians(135 + 180 * (i + 1) / n)
        g = 0.2 + 0.6 * abs(math.cos(math.radians(180 * (i + 0.5) / n - 60)))
        q = [I(25 * math.cos(a0), 25 * math.sin(a0), 16), I(25 * math.cos(a1), 25 * math.sin(a1), 16),
             I(25 * math.cos(a1), 25 * math.sin(a1), 50), I(25 * math.cos(a0), 25 * math.sin(a0), 50)]
        poly(q, width=0, fill=g)
    rim = [I(25 * math.cos(math.radians(a)), 25 * math.sin(math.radians(a)), 50) for a in range(0, 360, 6)]
    poly(rim, width=1.0, fill=0.85)
    bore = [I(15 * math.cos(math.radians(a)), 15 * math.sin(math.radians(a)), 50) for a in range(0, 360, 6)]
    poly(bore, width=1.0, fill=0.15)
    for x in (-52, 52):
        hole = [I(x + 6 * math.cos(math.radians(a)), 6 * math.sin(math.radians(a)), 16) for a in range(0, 360, 10)]
        poly(hole, width=0.8, fill=0.1)
    c.showPage()
    c.save()


def eared_pdf(path, textbook_dims=False):
    """A4 portrait sheet in the same textbook style, at 1:2, third-angle: a block 100 x 40 x 20
    with two ears standing at the back of its ends (20 wide, 12 deep, to 45 high), each with a
    12 mm hole through it front to back, 35 up. The top view is drawn as a section through the
    holes: only the ears are cut, so it is hatched only either side of each hole (4 mm on the
    part, a hatch line or two), and the holes' walls are visible lines there, as the
    textbook bracket the issue came from draws its flanges' holes. The front view shows the
    holes as circles; the right view leaves their hidden lines out (only their centre line),
    so the section alone says how deep they go. Title block with the projection symbol.
    Outlines 0.8 mm, everything else 0.55 mm. Volume: see eared_volume.

    With `textbook_dims`, dimensioned as the textbook bracket's flanges are: the holes' 80
    between their centre lines in the section (whose holes have no centre there, only walls),
    not on the front view, and their 2-Ø12 with the number outside, the arrows pointing in at
    the walls from outside and the line running on to the number past the next wall's
    extension."""
    c = canvas.Canvas(str(path), pagesize=A4)
    c.setLineCap(0)
    c.setLineJoin(0)

    def w(mm, dash=None):
        c.setLineWidth(mm * MM)
        c.setDash([d * MM for d in dash] if dash else [])

    def L(a, b, width=THICK, dash=None):
        w(width, dash)
        c.line(a[0] * MM, a[1] * MM, b[0] * MM, b[1] * MM)

    def poly(pts, width=THICK):
        p = c.beginPath()
        p.moveTo(pts[0][0] * MM, pts[0][1] * MM)
        for q in pts[1:]:
            p.lineTo(q[0] * MM, q[1] * MM)
        p.close()
        w(width)
        c.drawPath(p, stroke=1, fill=0)

    def circ(ctr, r, width=THICK):
        w(width)
        c.circle(ctr[0] * MM, ctr[1] * MM, r * MM, stroke=1, fill=0)

    def text(at, s, size=3.5, angle=0):
        c.saveState()
        c.translate(at[0] * MM, at[1] * MM)
        c.rotate(angle)
        c.setFont("Helvetica", size * MM)
        c.drawString(-c.stringWidth(s, "Helvetica", size * MM) / 2, 0, s)
        c.restoreState()

    def arrow(tip, toward):
        dx, dy = toward[0] - tip[0], toward[1] - tip[1]
        n = math.hypot(dx, dy)
        ux, uy = dx / n, dy / n
        pts = [tip, (tip[0] + ux * 3 - uy * 0.5, tip[1] + uy * 3 + ux * 0.5), (tip[0] + ux * 3 + uy * 0.5, tip[1] + uy * 3 - ux * 0.5)]
        p = c.beginPath()
        p.moveTo(*(v * MM for v in pts[0]))
        for q in pts[1:]:
            p.lineTo(q[0] * MM, q[1] * MM)
        p.close()
        w(0.1)
        c.drawPath(p, stroke=1, fill=1)

    def hdim(x0, x1, y_feature, y_line, label):
        s = 1 if y_line > y_feature else -1
        for x in (x0, x1):
            L((x, y_feature + s * 1.5), (x, y_line + s * 2), THIN)
        L((x0, y_line), (x1, y_line), THIN)
        arrow((x0, y_line), (x1, y_line))
        arrow((x1, y_line), (x0, y_line))
        text(((x0 + x1) / 2, y_line + 1.2), label)

    def vdim(y0, y1, x_feature, x_line, label):
        s = 1 if x_line > x_feature else -1
        for y in (y0, y1):
            L((x_feature + s * 1.5, y), (x_line + s * 2, y), THIN)
        L((x_line, y0), (x_line, y1), THIN)
        arrow((x_line, y0), (x_line, y1))
        arrow((x_line, y1), (x_line, y0))
        text((x_line - 1.2, (y0 + y1) / 2), label, angle=90)

    CENTRE = [8, 1.5, 1.5, 1.5]
    k = 0.5

    poly([(10, 10), (200, 10), (200, 287), (10, 287)], width=0.7)
    poly([(50, 10), (200, 10), (200, 32), (50, 32)], width=0.7)
    text((119, 27), "Title", size=4)
    circ((60, 21), 5, 0.5)
    circ((60, 21), 2.5, 0.5)
    poly([(70, 18.5), (82, 16), (82, 26), (70, 23.5)], width=0.5)
    L((68, 21), (84, 21), 0.3, CENTRE)

    # Front view (x, z).
    fx, fy = 80, 110

    def F(x, z):
        return (fx + x * k, fy + z * k)

    poly([F(*p) for p in [(-50, 0), (50, 0), (50, 45), (30, 45), (30, 20), (-30, 20), (-30, 45), (-50, 45)]])
    for x in (-40, 40):
        circ(F(x, 35), 6 * k)
        L(F(x - 8, 35), F(x + 8, 35), THIN, CENTRE)
        L(F(x, 27), F(x, 43), THIN, CENTRE)
    hdim(F(-50, 0)[0], F(50, 0)[0], F(0, 0)[1], F(0, 0)[1] - 12, "100")
    if not textbook_dims:
        hdim(F(-40, 0)[0], F(40, 0)[0], F(0, 45)[1], F(0, 45)[1] + 10, "80")
    vdim(F(0, 0)[1], F(0, 20)[1], F(-50, 0)[0], F(-50, 0)[0] - 8, "20")
    vdim(F(0, 0)[1], F(0, 45)[1], F(-50, 0)[0], F(-50, 0)[0] - 16, "45")
    vdim(F(0, 0)[1], F(0, 35)[1], F(50, 0)[0], F(50, 0)[0] + 8, "35")

    # Top view (x, y), above: a section through the holes, cutting only the ears.
    tx, ty = fx, 175

    def T(x, y):
        return (tx + x * k, ty + y * k)

    poly([T(-50, -20), T(50, -20), T(50, 20), T(-50, 20)])
    for x0, x1 in ((-50, -30), (30, 50)):
        L(T(x0, 8), T(x1, 8))
    for x in (-46, -34, 34, 46):
        L(T(x, 8), T(x, 20))
    L(T(-30, 8), T(-30, 20))
    L(T(30, 8), T(30, 20))
    # The cut faces either side of each hole, hatched at 45 degrees 3 mm apart (on the paper),
    # as the textbook's: a line or two across each.
    for x0, x1 in ((-50, -46), (-34, -30), (30, 34), (46, 50)):
        a, b = T(x0, 8), T(x1, 20)
        c.saveState()
        p = c.beginPath()
        p.rect(a[0] * MM, a[1] * MM, (b[0] - a[0]) * MM, (b[1] - a[1]) * MM)
        c.clipPath(p, stroke=0, fill=0)
        for t in range(-10, 10):
            L((a[0] + 3 * t + 1, a[1]), (a[0] + 3 * t + 11, a[1] + 10), THIN * 0.8)
        c.restoreState()
    for x in (-40, 40):
        L(T(x, 4), T(x, 24), THIN, CENTRE)
    vdim(T(0, -20)[1], T(0, 20)[1], T(50, 0)[0], T(50, 0)[0] + 8, "40")
    vdim(T(0, 8)[1], T(0, 20)[1], T(-50, 0)[0], T(-50, 0)[0] - 8, "12")
    if not textbook_dims:
        hdim(T(-46, 0)[0], T(-34, 0)[0], T(0, 20)[1], T(0, 20)[1] + 8, "2-Ø12")
    else:
        # The 80 between the centre lines, carried up as extension lines.
        hdim(T(-40, 0)[0], T(40, 0)[0], T(0, 24)[1], T(0, 20)[1] + 18, "80")
        # 2-Ø12 outside: extension lines up from the right hole's walls, arrows in from outside,
        # the line running on right past the ear's edge to the number.
        y_line = T(0, 20)[1] + 8
        x0, x1 = T(34, 0)[0], T(46, 0)[0]
        for x in (x0, x1):
            L((x, T(0, 20)[1] + 1.5), (x, y_line + 2), THIN)
        L((x0 - 6, y_line), (x1 + 16, y_line), THIN)
        arrow((x0, y_line), (x0 - 4, y_line))
        arrow((x1, y_line), (x1 + 4, y_line))
        text((x1 + 11, y_line + 1.2), "2-Ø12")

    # Right view (y, z), to the right of the front view.
    rx, ry = 165, fy

    def R(y, z):
        return (rx + y * k, ry + z * k)

    poly([R(*p) for p in [(-20, 0), (20, 0), (20, 45), (8, 45), (8, 20), (-20, 20)]])
    # The holes' hidden lines are left out, as the textbook leaves them: the section shows them.
    L(R(4, 35), R(24, 35), THIN, CENTRE)
    hdim(R(-20, 0)[0], R(20, 0)[0], R(0, 0)[1], R(0, 0)[1] - 12, "40")
    c.showPage()
    c.save()


def eared_volume():
    """The eared block's volume: 89285.664 mm3."""
    return 100 * 40 * 20 + 2 * 20 * 12 * 25 - 2 * math.pi * 6 ** 2 * 12


R_SHARP = 15


def sharp_plate_geometry(at=40.0):
    """The sharp-plate's outline, part mm: 100 x 60, the right 60 stepping down to 20 high, the
    step's top meeting the slanted edge up to (30, 60) at (40, 20), where an R15 blends the two.
    Returns (outline corners with the sharp, the sharp, the blend's tangent points and centre,
    the angle between the two edges, the tangent distance)."""
    r = R_SHARP
    sharp = (at, 20.0)
    top = (30.0, 60.0)
    v = (top[0] - sharp[0], top[1] - sharp[1])
    n = math.hypot(*v)
    v = (v[0] / n, v[1] / n)
    phi = math.acos(v[0])  # between the step's top (along +x) and the slanted edge
    t = r / math.tan(phi / 2)
    t1 = (sharp[0] + t, sharp[1])
    t2 = (sharp[0] + t * v[0], sharp[1] + t * v[1])
    centre = (t1[0], t1[1] + r)
    return [(0, 0), (100, 0), (100, 20), sharp, top, (0, 60)], sharp, t1, t2, centre, phi, t


def sharp_plate_volume(at=40.0):
    """The plate's volume, 6 mm thick, its sharp `at` across: the sharp outline's area plus the
    blend's fill."""
    pts, _, _, _, _, phi, t = sharp_plate_geometry(at)
    area = 0.5 * abs(sum(pts[i][0] * pts[(i + 1) % len(pts)][1] - pts[(i + 1) % len(pts)][0] * pts[i][1] for i in range(len(pts))))
    return (area + t * R_SHARP - R_SHARP ** 2 * (math.pi - phi) / 2) * 6


def sharp_plate_pdf(path):
    """A4 sheet, 1:1: the sharp-plate in one view with the note "6 MM PLATE" under it. Its 40
    is drawn to the virtual sharp, as the textbook bracket's 33 is: thin lines carry the slanted
    edge and the step's top on past the R15 blend to where they meet, and the extension line
    goes up from the blend above it. Also 100, 60, 20 (the step), 30 (the top) and R15."""
    c = canvas.Canvas(str(path), pagesize=A4)
    c.setLineCap(0)
    c.setLineJoin(0)
    ox, oy = 55, 110

    def P(x, y):
        return ((ox + x) * MM, (oy + y) * MM)

    def L(a, b, width=THICK):
        c.setLineWidth(width * MM)
        c.line(*P(*a), *P(*b))

    def text(at, s, size=3.5, angle=0):
        c.saveState()
        c.translate(*P(*at))
        c.rotate(angle)
        c.setFont("Helvetica", size * MM)
        c.drawString(-c.stringWidth(s, "Helvetica", size * MM) / 2, 0, s)
        c.restoreState()

    def arrow(tip, toward):
        dx, dy = toward[0] - tip[0], toward[1] - tip[1]
        n = math.hypot(dx, dy)
        ux, uy = dx / n, dy / n
        pts = [tip, (tip[0] + ux * 3 - uy * 0.5, tip[1] + uy * 3 + ux * 0.5), (tip[0] + ux * 3 + uy * 0.5, tip[1] + uy * 3 - ux * 0.5)]
        p = c.beginPath()
        p.moveTo(*P(*pts[0]))
        for q in pts[1:]:
            p.lineTo(*P(*q))
        p.close()
        c.setLineWidth(0.1 * MM)
        c.drawPath(p, stroke=1, fill=1)

    def hdim(x0, x1, y_from, y_line, label):
        for x in (x0, x1):
            L((x, y_from + 1.5), (x, y_line + 2), THIN)
        L((x0, y_line), (x1, y_line), THIN)
        arrow((x0, y_line), (x1, y_line))
        arrow((x1, y_line), (x0, y_line))
        text(((x0 + x1) / 2, y_line + 1.2), label)

    def vdim(y0, y1, x_from, x_line, label):
        s = 1 if x_line > x_from else -1
        for y in (y0, y1):
            L((x_from + s * 1.5, y), (x_line + s * 2, y), THIN)
        L((x_line, y0), (x_line, y1), THIN)
        arrow((x_line, y0), (x_line, y1))
        arrow((x_line, y1), (x_line, y0))
        text((x_line - 1.2 * s, (y0 + y1) / 2), label, angle=90)

    pts, sharp, t1, t2, centre, phi, t = sharp_plate_geometry()
    r = R_SHARP
    # The outline, the blend in place of the sharp.
    L((0, 0), (100, 0))
    L((100, 0), (100, 20))
    L((100, 20), t1)
    L(t2, (30, 60))
    L((30, 60), (0, 60))
    L((0, 60), (0, 0))
    c.setLineWidth(THICK * MM)
    start = math.degrees(math.atan2(t2[1] - centre[1], t2[0] - centre[0]))
    c.arc((ox + centre[0] - r) * MM, (oy + centre[1] - r) * MM, (ox + centre[0] + r) * MM, (oy + centre[1] + r) * MM, start, -90 - start)
    # The two edges carried on past the blend to the sharp, thin.
    L(t2, sharp, THIN)
    L(t1, sharp, THIN)
    hdim(0, 100, -12, -12, "100")
    L((0, -1.5), (0, -14), THIN)
    L((100, -1.5), (100, -14), THIN)
    vdim(0, 60, 0, -12, "60")
    vdim(0, 20, 100, 112, "20")
    hdim(0, 30, 60, 70, "30")
    # The 40 to the sharp: its extension line up from just above the blend over it.
    over = centre[1] - math.sqrt(r * r - (sharp[0] - centre[0]) ** 2)
    L((0, 61.5), (0, 82), THIN)
    L((sharp[0], over + 1.5), (sharp[0], 82), THIN)
    L((0, 80), (sharp[0], 80), THIN)
    arrow((0, 80), (sharp[0], 80))
    arrow((sharp[0], 80), (0, 80))
    text((sharp[0] / 2, 81.2), "40")
    # R15: a leader from the open side, through the blend's centre to the middle of its arc.
    mid = math.radians((start - 90) / 2)
    tip = (centre[0] + r * math.cos(mid), centre[1] + r * math.sin(mid))
    far = (centre[0] - 12 * math.cos(mid), centre[1] - 12 * math.sin(mid))
    L(tip, far, THIN)
    arrow(tip, far)
    text((far[0] - 4 * math.cos(mid), far[1] - 4 * math.sin(mid) - 1.2), "R15")
    text((50, -25), "6 MM PLATE")
    c.showPage()
    c.save()


def textbook_volume():
    """The bracket's volume: 205623.360 mm3."""
    base = 140 * 80 * 16 - 4 * (100 - math.pi * 100 / 4) * 16
    return base + math.pi * 25 ** 2 * 34 - math.pi * 15 ** 2 * 50 - 2 * math.pi * 6 ** 2 * 16


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    render(PDFS / "plate-with-holes.pdf", 200).save(OUT / "plate-with-holes.png", dpi=(200, 200))
    render(PDFS / "l-bracket.pdf", 200).save(OUT / "l-bracket.png", dpi=(200, 200))
    render(PDFS / "block-with-pocket.pdf", 200).save(OUT / "block-with-pocket.jpg", quality=85, dpi=(200, 200))
    roughen(render(PDFS / "mounting-bracket.pdf", 150), 1.2).save(OUT / "mounting-bracket.jpg", quality=75, dpi=(150, 150))
    busy(render(PDFS / "mounting-bracket.pdf", 200)).save(OUT / "busy-sheet.png", dpi=(200, 200))
    busy(render(PDFS / "sectioned-block.pdf", 200)).save(OUT / "sectioned-busy.png", dpi=(200, 200))
    render(PDFS / "gasket-plate.pdf", 200).save(OUT / "gasket-plate.png", dpi=(200, 200))
    render(PDFS / "countersunk-block.pdf", 200).save(OUT / "countersunk-block.png", dpi=(200, 200))
    photographed(render(PDFS / "plate-with-holes.pdf", 200), 22, 12, 3800, (4000, 3000)).save(OUT / "plate-at-angle.jpg", quality=85)
    render(PDFS / "plate-with-holes.pdf", 150).save(OUT / "plate-no-dpi.png")
    render(PDFS / "plate-with-holes.pdf", 150).save(OUT / "plate-screen-dpi.jpg", quality=90, dpi=(72, 72))
    with tempfile.TemporaryDirectory() as tmp:
        from make_test_pdfs import PT, print_pdf
        drawings = ROOT / "tests" / "drawings"
        print_pdf(drawings / "plate-with-holes.dxf", Path(tmp) / "one-weight-plate.pdf", notes=["SCALE 1:1"], one_weight=0.35)
        render(Path(tmp) / "one-weight-plate.pdf", 200).save(OUT / "one-weight-plate.png", dpi=(200, 200))
        print_pdf(drawings / "real" / "mounting-bracket.dxf", Path(tmp) / "one-weight-bracket.pdf", one_weight=0.35)
        render(Path(tmp) / "one-weight-bracket.pdf", 200).save(OUT / "one-weight-bracket.png", dpi=(200, 200))
        print_pdf(drawings / "real" / "corner-plate.dxf", Path(tmp) / "corner-plate-web.pdf", scale=2.9, one_weight=0.3)
        web = render(Path(tmp) / "corner-plate-web.pdf", 150)
        box = Image.eval(web.convert("L"), lambda v: 255 - v).getbbox()
        web.crop((box[0] - 20, box[1] - 20, box[2] + 20, box[3] + 20)).save(OUT / "corner-plate-web.png", dpi=(150, 150))
        print_pdf(drawings / "real" / "link.dxf", Path(tmp) / "link-web.pdf", scale=1.25, weights=(0.8, 0.3), dash=PT, hidden=(4.5, 0.6))
        web = render(Path(tmp) / "link-web.pdf", 89)
        box = Image.eval(web.convert("L"), lambda v: 255 - v).getbbox()
        web.crop((box[0] - 15, box[1] - 15, box[2] + 15, box[3] + 15)).save(OUT / "link-web.jpg", quality=75, dpi=(89, 89))
        textbook_pdf(Path(tmp) / "textbook-bracket.pdf")
        render(Path(tmp) / "textbook-bracket.pdf", 89).save(OUT / "textbook-bracket.jpg", quality=75)
        eared_pdf(Path(tmp) / "eared-block.pdf")
        render(Path(tmp) / "eared-block.pdf", 89).save(OUT / "eared-block.jpg", quality=75)
        eared_pdf(Path(tmp) / "eared-dims.pdf", textbook_dims=True)
        render(Path(tmp) / "eared-dims.pdf", 150).save(OUT / "eared-dims.jpg", quality=80, dpi=(150, 150))
        sharp_plate_pdf(Path(tmp) / "sharp-plate.pdf")
        render(Path(tmp) / "sharp-plate.pdf", 200).save(OUT / "sharp-plate.png", dpi=(200, 200))
    roughen(render(PDFS / "field-sketch.pdf", 150), 0.8, seed=3).save(OUT / "field-sketch.jpg", quality=80, dpi=(150, 150))
    for f in sorted(OUT.iterdir()):
        print(f"wrote tests/drawings/scan/{f.name} ({f.stat().st_size // 1024} KB)")


if __name__ == "__main__":
    main()
