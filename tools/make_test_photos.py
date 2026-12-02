"""Makes test photos of parts lying on the marker sheet, in tests/drawings/photo/.

Each photo is rendered, not taken: the marker sheet (docs/marker-sheet-a4.pdf, from
tools/make_marker_sheet.py) on a table, a flat part of known shape and thickness lying on it,
seen by a phone camera (26 mm equivalent lens) from a known place. Rays from the camera hit the
part's top face, its walls or the sheet, so the photo has true perspective: the top face looks
bigger than the foot, and walls show on the side away from the camera. Then light falls off
across the sheet, the image is blurred a little, noise is added and it is saved as a JPEG.

  photo-plate.jpg     the gasket plate (120 x 80, R8 corners, four 10 mm holes, a 40 x 20
                      window), 6 thick, turned 12 degrees on the sheet, the camera tilted. The
                      JPEG says its 35 mm equivalent focal length (EXIF), as phones do.
  photo-bracket.jpg   an L-shaped plate (100 x 70 with a 45 x 35 corner cut out, two 8 mm
                      holes), 5 thick, the camera well off to one side, so a wall shows; no
                      EXIF, harsher light.
  photo-shrunk.jpg    the L plate on a sheet printed "fit to page" (97%), on a dark speckled
                      worktop: the paper measures wider than the squares say, which gives the
                      print scale.

Run from the repository root:  python tools/make_test_photos.py
(needs pdftoppm from poppler, and pip install numpy pillow)
"""

import math
import subprocess
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "tests" / "drawings" / "photo"
SHEET = ROOT / "docs" / "marker-sheet-a4.pdf"
PX = 10  # sheet texture pixels per mm
W_MM, H_MM = 210, 297


def sheet_texture():
    with tempfile.TemporaryDirectory() as tmp:
        subprocess.run(["pdftoppm", "-r", str(25.4 * PX), "-gray", "-png", "-singlefile", str(SHEET), f"{tmp}/s"], check=True)
        img = Image.open(f"{tmp}/s.png").convert("L")
    img = img.resize((W_MM * PX, H_MM * PX))
    return np.asarray(img, dtype=np.float32) / 255.0  # row 0 is the top of the sheet (y = 297)


def rounded_rect(x0, y0, x1, y1, r, n=24):
    pts = []
    for cx, cy, a0 in [(x1 - r, y0 + r, -90), (x1 - r, y1 - r, 0), (x0 + r, y1 - r, 90), (x0 + r, y0 + r, 180)]:
        for k in range(n + 1):
            a = math.radians(a0 + 90 * k / n)
            pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    return pts


def circle(cx, cy, r, n=96):
    return [(cx + r * math.cos(2 * math.pi * k / n), cy + r * math.sin(2 * math.pi * k / n)) for k in range(n)]


def place(loops, angle, dx, dy):
    a = math.radians(angle)
    c, s = math.cos(a), math.sin(a)
    return [[(dx + x * c - y * s, dy + x * s + y * c) for x, y in loop] for loop in loops]


def part_mask(loops):
    """The part's footprint on the sheet, PX per mm, row 0 at the top. The first loop is the
    outline; the rest are holes."""
    img = Image.new("L", (W_MM * PX, H_MM * PX), 0)
    d = ImageDraw.Draw(img)
    to_px = lambda loop: [(x * PX, (H_MM - y) * PX) for x, y in loop]
    d.polygon(to_px(loops[0]), fill=255)
    for hole in loops[1:]:
        d.polygon(to_px(hole), fill=0)
    return np.asarray(img) > 127


def look_at(cam, target):
    f = np.array(target, float) - np.array(cam, float)
    f /= np.linalg.norm(f)
    right = np.cross(f, [0.0, 1.0, 0.0])
    right /= np.linalg.norm(right)
    down = np.cross(f, right)
    return np.stack([right, down, f])  # rows: camera x (right), y (down), z (forward)


def render(loops, thickness, cam, target, size=(1800, 2400), light=(0.78, 1.0), seed=1, printed=1.0, table=None):
    tex = sheet_texture()
    mask = part_mask(loops)
    w, h = size
    diag = math.hypot(w, h)
    f = 26.0 / 43.27 * diag
    R = look_at(cam, target)
    u, v = np.meshgrid(np.arange(w) + 0.5, np.arange(h) + 0.5)
    dirs = np.stack([(u - w / 2) / f, (v - h / 2) / f, np.ones_like(u)], axis=-1) @ R  # world
    C = np.array(cam, float)

    def hit(z):
        s = (z - C[2]) / dirs[..., 2]
        return C[0] + s * dirs[..., 0], C[1] + s * dirs[..., 1]

    def inside(x, y):
        i = np.clip(((H_MM - y) * PX).astype(int), 0, H_MM * PX - 1)
        j = np.clip((x * PX).astype(int), 0, W_MM * PX - 1)
        ok = (x >= 0) & (x < W_MM) & (y >= 0) & (y < H_MM)
        return ok & mask[i, j], i, j, ok

    top, _, _, _ = inside(*hit(thickness))
    wall = np.zeros_like(top)
    for z in np.linspace(thickness, 0.0, 16):
        wall |= inside(*hit(z))[0]
    wall &= ~top
    x0, y0 = hit(0.0)
    _, _, _, on_sheet = inside(x0, y0)
    # What is printed, shrunk about the page's middle when printed "fit to page".
    px_, py_ = (x0 - W_MM / 2) / printed + W_MM / 2, (y0 - H_MM / 2) / printed + H_MM / 2
    i = np.clip(((H_MM - py_) * PX).astype(int), 0, H_MM * PX - 1)
    j = np.clip((px_ * PX).astype(int), 0, W_MM * PX - 1)
    printed_on = (px_ >= 0) & (px_ < W_MM) & (py_ >= 0) & (py_ < H_MM)
    paper = np.where(printed_on, tex[i, j], 1.0)
    lit = light[0] + (light[1] - light[0]) * np.clip((x0 / W_MM + y0 / H_MM) / 2, 0, 1)
    if table is None:
        under = 0.42 * lit
    else:
        # A dark worktop with light flecks.
        rng_t = np.random.default_rng(7)
        flecks = rng_t.random((64, 64))
        fi = (np.floor(x0 / 6).astype(int) % 64, np.floor(y0 / 6).astype(int) % 64)
        under = np.where(flecks[fi] > 0.85, 0.55, table) * lit
    img = np.where(on_sheet, paper * lit, under)
    img = np.where(wall, 0.22, img)
    img = np.where(top, 0.36 + 0.06 * (x0 / W_MM), img)
    rng = np.random.default_rng(seed)
    img = np.clip(img + rng.normal(0, 0.015, img.shape), 0, 1)
    out = Image.fromarray((img * 255).astype(np.uint8), "L").convert("RGB")
    return out.filter(ImageFilter.GaussianBlur(0.8))


def plate():
    outline = rounded_rect(0, 0, 120, 80, 8)
    holes = [circle(x, y, 5) for x in (15, 105) for y in (15, 65)]
    window = [(40, 30), (80, 30), (80, 50), (40, 50)][::-1]
    return [outline] + holes + [window]


def bracket():
    outline = [(0, 0), (100, 0), (100, 35), (55, 35), (55, 70), (0, 70)]
    holes = [circle(20, 50, 4), circle(80, 17.5, 4)]
    return [outline] + holes


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    img = render(place(plate(), 12, 50, 95), 6.0, cam=(130, 110, 340), target=(105, 150, 0))
    exif = Image.Exif()
    exif_ifd = exif.get_ifd(0x8769)
    exif_ifd[0xA405] = 26  # FocalLengthIn35mmFilm
    img.save(OUT / "photo-plate.jpg", quality=90, exif=exif)
    img = render(place(bracket(), -25, 60, 130), 5.0, cam=(10, 185, 310), target=(100, 140, 0), light=(0.62, 1.0), seed=2)
    img.save(OUT / "photo-bracket.jpg", quality=85)
    img = render(place(bracket(), 70, 140, 110), 5.0, cam=(110, 140, 330), target=(105, 150, 0), seed=3, printed=0.97, table=0.12)
    img.save(OUT / "photo-shrunk.jpg", quality=88)
    for f in sorted(OUT.iterdir()):
        print(f"wrote tests/drawings/photo/{f.name} ({f.stat().st_size // 1024} KB)")


if __name__ == "__main__":
    main()
