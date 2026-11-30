"""Makes test scans of drawings, in tests/drawings/scan/, from the test PDFs.

Each scan is one of the test PDFs rendered to an image, so the part it shows, and its volume,
are known. Variants:

  plate-with-holes.png      200 dpi PNG, the resolution written in the file
  l-bracket.png             200 dpi PNG
  block-with-pocket.jpg     200 dpi JPEG (quality 85), drawn at 1:2
  mounting-bracket.jpg      150 dpi JPEG (quality 75), turned 1.2 degrees, with speckle and a
                            grey cast, as a quick scan of a print comes out

Run from the repository root after tools/make_test_pdfs.py:  python tools/make_test_scans.py
(needs pdftoppm from poppler, and pip install pillow)
"""

import random
import subprocess
import tempfile
from pathlib import Path

from PIL import Image, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
PDFS = ROOT / "tests" / "drawings" / "pdf"
OUT = ROOT / "tests" / "drawings" / "scan"


def render(pdf, dpi):
    with tempfile.TemporaryDirectory() as tmp:
        subprocess.run(["pdftoppm", "-r", str(dpi), "-gray", "-png", "-singlefile", str(pdf), f"{tmp}/page"], check=True)
        return Image.open(f"{tmp}/page.png").convert("L").copy()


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


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    render(PDFS / "plate-with-holes.pdf", 200).save(OUT / "plate-with-holes.png", dpi=(200, 200))
    render(PDFS / "l-bracket.pdf", 200).save(OUT / "l-bracket.png", dpi=(200, 200))
    render(PDFS / "block-with-pocket.pdf", 200).save(OUT / "block-with-pocket.jpg", quality=85, dpi=(200, 200))
    roughen(render(PDFS / "mounting-bracket.pdf", 150), 1.2).save(OUT / "mounting-bracket.jpg", quality=75, dpi=(150, 150))
    for f in sorted(OUT.iterdir()):
        print(f"wrote tests/drawings/scan/{f.name} ({f.stat().st_size // 1024} KB)")


if __name__ == "__main__":
    main()
