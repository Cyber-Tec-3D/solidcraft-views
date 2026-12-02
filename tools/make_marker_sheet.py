"""Makes the marker sheet to photograph parts on: docs/marker-sheet-a4.pdf.

A4, portrait. Four solid black squares, 20 mm, their centres 160 mm apart across and 247 mm
apart down (at 25 mm from the left, right and bottom edges and 25 mm from the top). The part
goes in the area between them: 12 to 198 mm across and 40 to 257 mm up, marked by small corner
ticks. A 100 mm scale bar between the bottom squares checks it printed at 100%.

The plugin's photo reader (src/photo.rs) has the same numbers: change both together.

Run from the repository root:  python tools/make_marker_sheet.py   (needs: pip install reportlab)
"""

from pathlib import Path

from reportlab.lib.units import mm
from reportlab.pdfgen import canvas

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs" / "marker-sheet-a4.pdf"

W, H = 210, 297
CENTRES = [(25, 25), (185, 25), (185, 272), (25, 272)]
SIDE = 20
AREA = (12, 40, 198, 257)


def main():
    OUT.parent.mkdir(parents=True, exist_ok=True)
    c = canvas.Canvas(str(OUT), pagesize=(W * mm, H * mm))
    c.setTitle("Model from Views: marker sheet (A4)")
    c.setFillGray(0)
    for x, y in CENTRES:
        c.rect((x - SIDE / 2) * mm, (y - SIDE / 2) * mm, SIDE * mm, SIDE * mm, stroke=0, fill=1)
    # Corner ticks of the area the part goes in, just outside it, light grey.
    c.setStrokeGray(0.6)
    c.setLineWidth(0.3 * mm)
    x0, y0, x1, y1 = AREA
    t = 4
    for (x, y, dx, dy) in [(x0, y0, 1, 1), (x1, y0, -1, 1), (x1, y1, -1, -1), (x0, y1, 1, -1)]:
        c.line((x - dx) * mm, (y - dy) * mm, (x - dx + dx * t) * mm, (y - dy) * mm)
        c.line((x - dx) * mm, (y - dy) * mm, (x - dx) * mm, (y - dy + dy * t) * mm)
    # A 100 mm scale bar with 10 mm ticks, and how to use the sheet.
    c.setStrokeGray(0)
    c.setLineWidth(0.3 * mm)
    bx, by = 55, 26
    c.line(bx * mm, by * mm, (bx + 100) * mm, by * mm)
    for k in range(11):
        h = 3 if k % 5 == 0 else 1.5
        c.line((bx + 10 * k) * mm, by * mm, (bx + 10 * k) * mm, (by + h) * mm)
    c.setFillGray(0)
    c.setFont("Helvetica", 7)
    c.drawCentredString((bx + 50) * mm, (by - 4) * mm, "100 mm: check it measures 100 mm. Print at 100% (actual size), not fit to page.")
    c.drawCentredString((bx + 50) * mm, (by + 6) * mm, "Model from Views marker sheet. Lay the part flat between the corner ticks, clear of the squares.")
    c.drawCentredString((bx + 50) * mm, (by + 9.5) * mm, "Photograph from above with the four squares in view, in even light without hard shadows.")
    c.showPage()
    c.save()
    print(f"wrote {OUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
