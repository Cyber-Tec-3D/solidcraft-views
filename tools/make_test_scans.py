"""Makes test scans of drawings, in tests/drawings/scan/, from the test PDFs.

Each scan is one of the test PDFs rendered to an image, so the part it shows, and its volume,
are known. Each is rendered at four times its resolution and scaled down, so lines have soft
edges and true widths, as a scanner gives. Variants:

  plate-with-holes.png      200 dpi PNG, the resolution written in the file
  l-bracket.png             200 dpi PNG
  block-with-pocket.jpg     200 dpi JPEG (quality 85), drawn at 1:2
  mounting-bracket.jpg      150 dpi JPEG (quality 75), turned 1.2 degrees, with speckle and a
                            grey cast, as a quick scan of a print comes out
  busy-sheet.png            the mounting bracket at 200 dpi with a busy sheet around it: a
                            hatched panel, a shaded block and a page of notes, as textbook
                            sheets have. Thousands of traced lines: it checks the reader stays
                            within its fuel, and the bracket is still read
  field-sketch.jpg          150 dpi JPEG of a plate sketched in one view, turned 0.8 degrees; its
                            thickness is given in the import form
  plate-no-dpi.png          the plate at 150 dpi, the resolution not written in the file, as web
                            images and screenshots come: it is worked out from the A3 page
  gasket-plate.png          200 dpi PNG of a plate drawn in one view, with round corners that
                            its dimensions' extension lines touch

Run from the repository root after tools/make_test_pdfs.py:  python tools/make_test_scans.py
(needs pdftoppm from poppler, and pip install pillow)
"""

import random
import subprocess
import tempfile
from pathlib import Path

from PIL import Image, ImageFilter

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


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    render(PDFS / "plate-with-holes.pdf", 200).save(OUT / "plate-with-holes.png", dpi=(200, 200))
    render(PDFS / "l-bracket.pdf", 200).save(OUT / "l-bracket.png", dpi=(200, 200))
    render(PDFS / "block-with-pocket.pdf", 200).save(OUT / "block-with-pocket.jpg", quality=85, dpi=(200, 200))
    roughen(render(PDFS / "mounting-bracket.pdf", 150), 1.2).save(OUT / "mounting-bracket.jpg", quality=75, dpi=(150, 150))
    busy(render(PDFS / "mounting-bracket.pdf", 200)).save(OUT / "busy-sheet.png", dpi=(200, 200))
    render(PDFS / "gasket-plate.pdf", 200).save(OUT / "gasket-plate.png", dpi=(200, 200))
    render(PDFS / "plate-with-holes.pdf", 150).save(OUT / "plate-no-dpi.png")
    roughen(render(PDFS / "field-sketch.pdf", 150), 0.8, seed=3).save(OUT / "field-sketch.jpg", quality=80, dpi=(150, 150))
    for f in sorted(OUT.iterdir()):
        print(f"wrote tests/drawings/scan/{f.name} ({f.stat().st_size // 1024} KB)")


if __name__ == "__main__":
    main()
