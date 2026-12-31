"""Makes the README's gallery: each picked test drawing beside the part the plugin makes of it.

    python tools/make_gallery.py [--cli path/to/solidcraft-cli]

Builds the plugin's designs for every test case (solidcraft-cli plugin test --out), then writes
docs/gallery/NAME-drawing.jpg (the drawing as given: a DXF drawn with ezdxf, a PDF's first page,
a scan or photo as it is) and docs/gallery/NAME-part.jpg (solidcraft-cli snapshot of the part).
Run scripts/build.sh first. Only drawings made by the scripts in tools/ go in: they are ours to
show.
"""
import argparse
import subprocess
import tempfile
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs" / "gallery"
DRAWINGS = ROOT / "tests" / "drawings"
# (picture name, test case, drawing under tests/drawings), in the README's order.
PICKS = [
    ("countersunk-block", "real-countersunk-block", "real/countersunk-block.dxf"),
    ("broken-dims-bracket", "pdf-broken-dims-bracket", "pdf/broken-dims-bracket.pdf"),
    ("textbook-bracket", "scan-textbook-bracket", "scan/textbook-bracket.jpg"),
    ("photo-plate", "photo-plate", "photo/photo-plate.jpg"),
    ("slotted-plate", "real-slotted-plate", "real/slotted-plate.dxf"),
    ("boss-plate", "real-boss-plate", "real/boss-plate.dxf"),
    ("blocks-and-curves", "real-blocks-and-curves", "real/blocks-and-curves.dxf"),
    ("eared-dims", "scan-eared-dims", "scan/eared-dims.jpg"),
    ("turned-shaft", "real-turned-shaft", "real/turned-shaft.dxf"),
    ("cross-pin", "real-cross-pin", "real/cross-pin.dxf"),
    ("flat-bracket", "real-flat-bracket", "real/flat-bracket.dxf"),
    ("pcd-counterbored-flange", "real-pcd-counterbored-flange", "real/pcd-counterbored-flange.dxf"),
    ("corner-note-plate", "real-corner-note-plate", "real/corner-note-plate.dxf"),
    ("spur-gear", "real-spur-gear", "real/spur-gear.dxf"),
    ("end-chamfer-shaft", "real-end-chamfer-shaft", "real/end-chamfer-shaft.dxf"),
    ("corner-note-bracket", "real-corner-note-bracket", "real/corner-note-bracket.dxf"),
    ("countersunk-bracket", "real-countersunk-bracket", "real/countersunk-bracket.dxf"),
]


def fit(img, w=640, h=480):
    img = img.convert("RGB")
    img.thumbnail((w, h), Image.LANCZOS)
    page = Image.new("RGB", (w, h), "white")
    page.paste(img, ((w - img.width) // 2, (h - img.height) // 2))
    return page


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cli", default="solidcraft-cli")
    args = ap.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        designs = tmp / "designs"
        subprocess.run([args.cli, "plugin", "test", str(ROOT / "dist" / "solidcraft-views"), "--out", str(designs)], check=True, capture_output=True)
        for name, case, drawing in PICKS:
            src = DRAWINGS / drawing
            if src.suffix == ".dxf":
                import ezdxf
                from ezdxf.addons.drawing import matplotlib as mpl

                mpl.qsave(ezdxf.readfile(src).modelspace(), str(tmp / f"{name}.png"), dpi=150, bg="#FFFFFF")
                img = Image.open(tmp / f"{name}.png")
            elif src.suffix == ".pdf":
                subprocess.run(["pdftoppm", "-r", "80", "-png", "-f", "1", "-l", "1", "-singlefile", str(src), str(tmp / name)], check=True)
                img = Image.open(tmp / f"{name}.png")
            else:
                img = Image.open(src)
            fit(img).save(OUT / f"{name}-drawing.jpg", quality=82)
            shot = tmp / f"{name}-part.png"
            subprocess.run([args.cli, "snapshot", str(designs / f"{case}.sc"), "--out", str(shot), "--width", "900", "--height", "675", "--no-grid", "--no-axes"], check=True, capture_output=True)
            fit(Image.open(shot)).save(OUT / f"{name}-part.jpg", quality=85)
            print(name)


if __name__ == "__main__":
    main()
