"""Draws the test drawings in tests/drawings/ as a CAD program would save them.

Run from the repository root after changing it:  python tools/make_test_drawings.py
Needs ezdxf (pip install ezdxf). The plugin never runs this; it only reads its output.

Every drawing is in millimetres, with outlines on OUTLINE, hidden edges on HIDDEN (linetype
HIDDEN), centre lines on CENTER (linetype CENTER), dimensions on DIMS and the border and title
on BORDER, on an A4 sheet with a title block. block-with-pocket also gives a few lines their
linetype directly instead of by layer.
"""

from pathlib import Path

import ezdxf


def true_values(doc):
    """Dimension styles as a millimetre drawing has them. ezdxf's defaults are for drawings in
    metres read in centimetres: values shown times 100 and marks a fraction of a millimetre.
    Here: values as they are, without trailing zeros; tick marks and arrowheads 2.5 mm, text
    3 mm, extension lines starting 1 mm from the part and running 2 mm past the dimension line."""
    for style in doc.dimstyles:
        style.dxf.dimlfac = 1
        style.dxf.dimzin = 8
        style.dxf.dimasz = 2.5
        style.dxf.dimtxt = 3.0
        style.dxf.dimexo = 1.0
        style.dxf.dimexe = 2.0


OUT = Path(__file__).resolve().parent.parent / "tests" / "drawings"


def new_drawing():
    doc = ezdxf.new("R2010", setup=True)  # setup=True adds the standard linetypes
    true_values(doc)
    doc.header["$INSUNITS"] = 4  # millimetres
    doc.header["$MEASUREMENT"] = 1  # metric
    for name, linetype, color in [
        ("OUTLINE", "CONTINUOUS", 7),
        ("HIDDEN", "HIDDEN", 1),
        ("CENTER", "CENTER", 3),
        ("DIMS", "CONTINUOUS", 4),
        ("BORDER", "CONTINUOUS", 8),
    ]:
        doc.layers.add(name, linetype=linetype, color=color)
    return doc, doc.modelspace()


def rect(msp, x, y, w, h, layer="OUTLINE"):
    msp.add_lwpolyline([(x, y), (x + w, y), (x + w, y + h), (x, y + h)], close=True,
                       dxfattribs={"layer": layer})


def line(msp, a, b, layer="OUTLINE", linetype=None):
    attribs = {"layer": layer}
    if linetype:
        attribs["linetype"] = linetype
    msp.add_line(a, b, dxfattribs=attribs)


def border(msp, title, x=-40, y=-40, w=297, h=210, note=None):
    """An A4 sheet's border with its lower-left corner at (x, y), and a title block against its
    lower edge. `note` adds a projection note to the title block, as many drawings have."""
    rect(msp, x, y, w, h, "BORDER")
    rect(msp, x + w - 100, y, 100, 25, "BORDER")
    msp.add_text(title, height=4, dxfattribs={"layer": "BORDER"}).set_placement((x + w - 95, y + 15))
    if note:
        msp.add_text(note, height=2.5, dxfattribs={"layer": "BORDER"}).set_placement((x + w - 95, y + 5))


def dim_linear(msp, base, p1, p2, angle=0, store_value=False):
    """store_value writes the measured value into the file (code 42), as AutoCAD does. Without
    it the plugin has to measure the dimension from its points, as for files from some other
    programs."""
    dim = msp.add_linear_dim(base=base, p1=p1, p2=p2, angle=angle, dxfattribs={"layer": "DIMS"})
    dim.render()
    if store_value:
        dim.dimension.dxf.actual_measurement = dim.dimension.get_measurement()


def plate_with_holes():
    """100 x 60 x 6 plate with four 8 mm through holes 10 mm in from each edge.
    Third-angle: top view above the front view, as the title block says."""
    doc, msp = new_drawing()
    # Front view, origin at its bottom-left corner.
    rect(msp, 0, 0, 100, 6)
    for x in (10, 90):
        line(msp, (x - 4, 0), (x - 4, 6), "HIDDEN")
        line(msp, (x + 4, 0), (x + 4, 6), "HIDDEN")
        line(msp, (x, -3), (x, 9), "CENTER")
    # Top view, 30 above the front view.
    ty = 36
    rect(msp, 0, ty, 100, 60)
    for x in (10, 90):
        for y in (10, 50):
            msp.add_circle((x, ty + y), 4, dxfattribs={"layer": "OUTLINE"})
            line(msp, (x - 7, ty + y), (x + 7, ty + y), "CENTER")
            line(msp, (x, ty + y - 7), (x, ty + y + 7), "CENTER")
    # This drawing stores its dimensions' values, as AutoCAD does; the other two do not.
    dim_linear(msp, (0, -12), (0, 0), (100, 0), store_value=True)
    dim_linear(msp, (112, 0), (100, 0), (100, 6), angle=90, store_value=True)
    dim_linear(msp, (-14, ty), (0, ty), (0, ty + 60), angle=90, store_value=True)
    dim_linear(msp, (0, ty + 70), (0, ty + 60), (10, ty + 50), store_value=True)
    msp.add_diameter_dim(center=(90, ty + 50), radius=4, angle=45,
                         dxfattribs={"layer": "DIMS"}).render()
    border(msp, "PLATE WITH HOLES", note="THIRD ANGLE PROJECTION")
    return doc


def l_bracket():
    """L-shaped bracket: 60 wide, 50 tall, 30 deep, both legs 5 thick.
    First-angle: the top view is below the front view and the left view is right of it."""
    doc, msp = new_drawing()
    # Front view: the L as one closed polyline.
    msp.add_lwpolyline([(0, 0), (60, 0), (60, 5), (5, 5), (5, 50), (0, 50)], close=True,
                       dxfattribs={"layer": "OUTLINE"})
    # Top view, 20 below the front view, depth 30 running downwards.
    rect(msp, 0, -50, 60, 30)
    line(msp, (5, -50), (5, -20))
    # Left view (seen from the left, drawn to the right in first-angle), 20 right of the front.
    rect(msp, 80, 0, 30, 50)
    line(msp, (80, 5), (110, 5), "HIDDEN")
    dim_linear(msp, (0, 60), (0, 50), (60, 5))
    dim_linear(msp, (-12, 0), (0, 0), (0, 50), angle=90)
    dim_linear(msp, (70, 0), (60, 0), (60, 5), angle=90)
    dim_linear(msp, (0, 56), (0, 50), (5, 50))
    dim_linear(msp, (80, 58), (80, 50), (110, 50))
    border(msp, "L BRACKET", y=-80)
    return doc


def block_with_pocket():
    """80 x 50 x 30 block with a 40 x 20 pocket 10 deep, centred in its top face.
    Third-angle: top view above the front, right view to the right of the front."""
    doc, msp = new_drawing()
    # Front view.
    rect(msp, 0, 0, 80, 30)
    # The pocket's hidden edges: two by layer, one with the linetype set on the line itself.
    line(msp, (20, 20), (20, 30), "HIDDEN")
    line(msp, (60, 20), (60, 30), "HIDDEN")
    line(msp, (20, 20), (60, 20), "OUTLINE", linetype="HIDDEN")
    # Top view, 25 above the front view.
    rect(msp, 0, 55, 80, 50)
    rect(msp, 20, 70, 40, 20)
    # Right view, 25 right of the front view.
    rect(msp, 105, 0, 50, 30)
    line(msp, (120, 20), (120, 30), "HIDDEN")
    line(msp, (140, 20), (140, 30), "HIDDEN")
    line(msp, (120, 20), (140, 20), "OUTLINE", linetype="DASHED")
    dim_linear(msp, (0, -12), (0, 0), (80, 0))
    dim_linear(msp, (-12, 0), (0, 0), (0, 30), angle=90)
    dim_linear(msp, (105, -12), (105, 0), (155, 0))
    dim_linear(msp, (20, 112), (20, 90), (60, 90))
    dim_linear(msp, (68, 70), (60, 70), (60, 90), angle=90)
    dim_linear(msp, (166, 20), (155, 20), (155, 30), angle=90)
    border(msp, "BLOCK WITH POCKET")
    return doc


def open_top_view():
    """A 50 x 20 x 30 block whose top view is missing an edge, so it does not close up and is not
    taken for a view: the import gives the front view as a sketch. Third-angle, no border."""
    doc, msp = new_drawing()
    rect(msp, 0, 0, 50, 20)
    msp.add_lwpolyline([(0, 30), (0, 60), (50, 60), (50, 30)], dxfattribs={"layer": "OUTLINE"})
    return doc


def block_with_blind_hole():
    """60 x 40 x 20 block with a 10 mm hole 12 deep and a 20 x 20 pocket 5 deep, both from the top.
    The pocket is drawn as four separate lines, as many CAD programs save a rectangle. Third-angle,
    said in the title block."""
    doc, msp = new_drawing()
    # Front view.
    rect(msp, 0, 0, 60, 20)
    for x in (15, 25):
        line(msp, (x, 8), (x, 20), "HIDDEN")
    line(msp, (15, 8), (25, 8), "HIDDEN")
    line(msp, (20, 5), (20, 23), "CENTER")
    for x in (30, 50):
        line(msp, (x, 15), (x, 20), "HIDDEN")
    line(msp, (30, 15), (50, 15), "HIDDEN")
    # Top view, 25 above the front view.
    ty = 45
    rect(msp, 0, ty, 60, 40)
    msp.add_circle((20, ty + 20), 5, dxfattribs={"layer": "OUTLINE"})
    line(msp, (13, ty + 20), (27, ty + 20), "CENTER")
    line(msp, (20, ty + 13), (20, ty + 27), "CENTER")
    for a, b in [((30, ty + 10), (50, ty + 10)), ((50, ty + 10), (50, ty + 30)),
                 ((50, ty + 30), (30, ty + 30)), ((30, ty + 30), (30, ty + 10))]:
        line(msp, a, b)
    dim_linear(msp, (0, -12), (0, 0), (60, 0))
    dim_linear(msp, (-12, 0), (0, 0), (0, 20), angle=90)
    dim_linear(msp, (-12, ty), (0, ty), (0, ty + 40), angle=90)
    dim_linear(msp, (66, 8), (60, 8), (60, 20), angle=90)
    border(msp, "BLOCK WITH BLIND HOLE", note="THIRD ANGLE PROJECTION")
    return doc


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    for name, make in [("plate-with-holes", plate_with_holes), ("l-bracket", l_bracket),
                       ("block-with-pocket", block_with_pocket),
                       ("open-top-view", open_top_view), ("block-with-blind-hole", block_with_blind_hole)]:
        make().saveas(OUT / f"{name}.dxf")
        print(f"wrote tests/drawings/{name}.dxf")


if __name__ == "__main__":
    main()
