"""Draws test drawings in the styles real CAD programs save, in tests/drawings/real/.

Where tools/make_test_drawings.py draws tidy drawings, these copy what turns up in practice:
rectangles saved as four loose lines, fillets as separate arcs, title blocks inserted as blocks,
inch drawings, an AutoCAD R12 file with no units, typed dimension text ("2X %%c8 THRU"),
dimensions exploded into plain lines and text, and features the plugin does not handle yet
(a countersink, an angular dimension). Each function's docstring says what the part is.

Run from the repository root:  python tools/make_realistic_drawings.py   (needs: pip install ezdxf)
"""

import math
from pathlib import Path

import ezdxf

OUT = Path(__file__).resolve().parent.parent / "tests" / "drawings" / "real"

def true_values(doc, mm=1.0):
    """Dimension styles as a CAD program's drawing has them (see make_test_drawings.true_values),
    with filled arrowheads as most CAD output uses. `mm` is millimetres per drawing unit, so an
    inch drawing gets the same sizes in inches."""
    for style in doc.dimstyles:
        style.dxf.dimlfac = 1
        style.dxf.dimzin = 8
        style.dxf.dimasz = 2.5 / mm
        style.dxf.dimtxt = 3.0 / mm
        style.dxf.dimexo = 1.0 / mm
        style.dxf.dimexe = 2.0 / mm
        style.dxf.dimblk = ""  # closed filled arrowheads



def setup(version="R2018", units=4, metric=1, layers=None):
    doc = ezdxf.new(version, setup=True)
    true_values(doc, 25.4 if units == 1 else 1.0)
    if version != "R12":
        doc.header["$INSUNITS"] = units
    doc.header["$MEASUREMENT"] = metric
    for name, linetype, color in layers or []:
        doc.layers.add(name, linetype=linetype, color=color)
    return doc, doc.modelspace()


def line(msp, a, b, layer="0", linetype=None):
    attribs = {"layer": layer}
    if linetype:
        attribs["linetype"] = linetype
    msp.add_line(a, b, dxfattribs=attribs)


def box_lines(msp, x0, y0, x1, y1, layer="0"):
    """A rectangle as four separate lines, as many programs save one."""
    for a, b in [((x0, y0), (x1, y0)), ((x1, y0), (x1, y1)), ((x1, y1), (x0, y1)), ((x0, y1), (x0, y0))]:
        line(msp, a, b, layer)


def rounded_lines(msp, x0, y0, x1, y1, r, layer="0"):
    """A rectangle with round corners as separate lines and arcs."""
    line(msp, (x0 + r, y0), (x1 - r, y0), layer)
    line(msp, (x1, y0 + r), (x1, y1 - r), layer)
    line(msp, (x1 - r, y1), (x0 + r, y1), layer)
    line(msp, (x0, y1 - r), (x0, y0 + r), layer)
    for (cx, cy), start in [((x1 - r, y0 + r), 270), ((x1 - r, y1 - r), 0), ((x0 + r, y1 - r), 90), ((x0 + r, y0 + r), 180)]:
        msp.add_arc((cx, cy), r, start, start + 90, dxfattribs={"layer": layer})


def dim(msp, base, p1, p2, angle=0, text="<>", layer="DIM", store=True, override=None):
    d = msp.add_linear_dim(base=base, p1=p1, p2=p2, angle=angle, text=text, override=override, dxfattribs={"layer": layer})
    d.render()
    if store:
        d.dimension.dxf.actual_measurement = d.dimension.get_measurement()


def diameter(msp, centre, r, angle=45, text="<>", layer="DIM", location=None):
    """`location`: where its text goes, written level (clear of the views, with its leader to
    the hole), in place of along the leader at `angle`."""
    if location is not None:
        msp.add_diameter_dim(center=centre, radius=r, location=location, text=text, override={"dimtih": 1, "dimtoh": 1}, dxfattribs={"layer": layer}).render()
        return
    msp.add_diameter_dim(center=centre, radius=r, angle=angle, text=text, dxfattribs={"layer": layer}).render()


def mounting_bracket():
    """An L bracket, mm, first-angle, as a mid-range CAD program exports it: 80 wide, 40 deep,
    50 tall, base and upright 6 thick, an R3 fillet inside the bend. Two 8 mm holes through the
    base, a 10 mm hole through the upright. Rectangles as loose lines, the fillet a separate arc,
    hidden lines in ACAD_ISO02W100 and centre lines in CENTER2 set on each line, everything on
    layer 0. The border and title block are one inserted block, which the plugin does not read.
    The hole dimension's text is typed: "2X %%c8 THRU".
    Volume: 80x6 + 6x44 + the fillet's (9 - 9pi/4), times 40, less the three holes."""
    doc, msp = setup()
    hidden, centre = "ACAD_ISO02W100", "CENTER2"
    # Front view (X across, Z up), origin at the bend's outside corner.
    line(msp, (0, 0), (80, 0)); line(msp, (80, 0), (80, 6)); line(msp, (80, 6), (9, 6))
    msp.add_arc((9, 9), 3, 180, 270)
    line(msp, (6, 9), (6, 50)); line(msp, (6, 50), (0, 50)); line(msp, (0, 50), (0, 0))
    for x in (26, 34, 56, 64):
        line(msp, (x, 0), (x, 6), linetype=hidden)
    for z in (27, 37):
        line(msp, (0, z), (6, z), linetype=hidden)
    for x in (30, 60):
        line(msp, (x, -2), (x, 8), linetype=centre)
    line(msp, (-2, 32), (8, 32), linetype=centre)
    # Top view, first-angle: below the front, front edge at the bottom. Y = v + 65.
    box_lines(msp, 0, -65, 80, -25)
    line(msp, (6, -65), (6, -25))      # the upright's inside face
    line(msp, (9, -65), (9, -25))      # the fillet's tangent edge
    for x in (30, 60):
        msp.add_circle((x, -45), 4)
        line(msp, (x - 6, -45), (x + 6, -45), linetype=centre)
        line(msp, (x, -51), (x, -39), linetype=centre)
    for v in (-50, -40):
        line(msp, (0, v), (6, v), linetype=hidden)
    # Left view, first-angle: right of the front. Y runs right to left: Y = 145 - u.
    box_lines(msp, 105, 0, 145, 50)
    line(msp, (105, 6), (145, 6), linetype=hidden)  # the base's top, behind the upright
    msp.add_circle((125, 32), 5)
    line(msp, (118, 32), (132, 32), linetype=centre)
    line(msp, (125, 25), (125, 39), linetype=centre)
    for u in (121, 129):
        line(msp, (u, 0), (u, 6), linetype=hidden)
    # Dimensions.
    dim(msp, (0, -12), (0, 0), (80, 0), layer="0")
    dim(msp, (-12, 0), (0, 0), (0, 50), angle=90, layer="0")
    dim(msp, (90, 0), (80, 0), (80, 6), angle=90, layer="0")
    dim(msp, (0, 58), (0, 50), (6, 50), layer="0")
    msp.add_radius_dim(center=(9, 9), radius=3, angle=45, dxfattribs={"layer": "0"}).render()
    dim(msp, (90, -65), (80, -65), (80, -25), angle=90, layer="0")
    dim(msp, (0, -75), (0, -65), (30, -45), layer="0")
    dim(msp, (0, -82), (0, -65), (60, -45), layer="0")
    diameter(msp, (60, -45), 4, text="2X %%c8 THRU", layer="0", location=(78, -92))
    diameter(msp, (125, 32), 5, text="%%c10 THRU", layer="0", location=(112, 64))
    dim(msp, (155, 0), (145, 0), (125, 32), angle=90, layer="0")
    # Border and title block, inserted as a block.
    block = doc.blocks.new("A3_FRAME")
    block.add_lwpolyline([(0, 0), (400, 0), (400, 277), (0, 277)], close=True)
    block.add_lwpolyline([(250, 0), (400, 0), (400, 40), (250, 40)], close=True)
    block.add_text("MOUNTING BRACKET", height=5).set_placement((255, 25))
    block.add_text("1ST ANGLE PROJECTION   SCALE 1:1   MATERIAL: S275", height=2.5).set_placement((255, 10))
    msp.add_blockref("A3_FRAME", (-60, -120))
    return doc


def flange_plate_inch():
    """A square flange plate in inches, third-angle, ANSI style: 4.000 x 4.000 x .500, a 1.500
    bore through the middle and four .375 holes on a 3.000 bolt circle at 45 degrees. Dimension
    texts are typed ("4X %%c.375 THRU", "%%c3.000 B.C."), there is an angular dimension, and
    "THIRD ANGLE PROJECTION" is a note in model space. The border is a polyline on layer TITLE,
    half an inch inside an ANSI B sheet. Volume: 8 cubic inches less the bore and the holes."""
    doc, msp = setup(units=1, metric=0, layers=[("VISIBLE", "CONTINUOUS", 7), ("HIDDEN", "HIDDEN2", 1),
                                                 ("CENTER", "CENTER", 3), ("DIMS", "CONTINUOUS", 2),
                                                 ("TITLE", "CONTINUOUS", 8)])
    k = 1.5 / math.sqrt(2)
    holes_x = [2 - k, 2 + k]
    # Front view.
    msp.add_lwpolyline([(0, 0), (4, 0), (4, 0.5), (0, 0.5)], close=True, dxfattribs={"layer": "VISIBLE"})
    for x in [1.25, 2.75] + [h + s for h in holes_x for s in (-0.1875, 0.1875)]:
        line(msp, (x, 0), (x, 0.5), "HIDDEN")
    line(msp, (2, -0.15), (2, 0.65), "CENTER")
    # Top view, 1 inch above. Y = v - 1.5.
    msp.add_lwpolyline([(0, 1.5), (4, 1.5), (4, 5.5), (0, 5.5)], close=True, dxfattribs={"layer": "VISIBLE"})
    msp.add_circle((2, 3.5), 0.75, dxfattribs={"layer": "VISIBLE"})
    msp.add_circle((2, 3.5), 1.5, dxfattribs={"layer": "CENTER"})
    for hx in holes_x:
        for hy in (3.5 - k, 3.5 + k):
            msp.add_circle((hx, hy), 0.1875, dxfattribs={"layer": "VISIBLE"})
    line(msp, (2, 1.3), (2, 5.7), "CENTER")
    line(msp, (-0.2, 3.5), (4.2, 3.5), "CENTER")
    # Right view, 1 inch to the right. Y = u - 5.
    msp.add_lwpolyline([(5, 0), (9, 0), (9, 0.5), (5, 0.5)], close=True, dxfattribs={"layer": "VISIBLE"})
    for y in [1.25, 2.75] + [h + s for h in (2 - k, 2 + k) for s in (-0.1875, 0.1875)]:
        line(msp, (5 + y, 0), (5 + y, 0.5), "HIDDEN")
    # Dimensions.
    dim(msp, (0, -0.5), (0, 0), (4, 0), layer="DIMS")
    dim(msp, (-0.5, 0), (0, 0), (0, 0.5), angle=90, layer="DIMS")
    dim(msp, (-0.5, 1.5), (0, 1.5), (0, 5.5), angle=90, layer="DIMS")
    diameter(msp, (2, 3.5), 0.75, angle=60, text="%%c1.500 THRU", layer="DIMS")
    diameter(msp, (2 + k, 3.5 + k), 0.1875, angle=45, text="4X %%c.375 THRU", layer="DIMS")
    diameter(msp, (2, 3.5), 1.5, angle=200, text="%%c3.000 B.C.", layer="DIMS")
    msp.add_angular_dim_3p(base=(3.2, 4.0), center=(2, 3.5), p1=(3.5, 3.5), p2=(2 + k, 3.5 + k),
                           dxfattribs={"layer": "DIMS"}).render()
    msp.add_text("THIRD ANGLE PROJECTION", height=0.12, dxfattribs={"layer": "TITLE"}).set_placement((10, -2.6))
    msp.add_lwpolyline([(-3, -3), (13, -3), (13, 7), (-3, 7)], close=True, dxfattribs={"layer": "TITLE"})
    msp.add_lwpolyline([(9, -3), (13, -3), (13, -2), (9, -2)], close=True, dxfattribs={"layer": "TITLE"})
    return doc


def spacer_r12():
    """A spacer block saved as AutoCAD R12, as old drawings and some CAM programs still are: no
    units in the file, outlines as POLYLINE with VERTEX records, hidden lines DASHED. 50 x 30 x
    20 with an obround slot 20 long and 8 wide through it. Three views, third-angle, nothing
    saying so: the layout tells. The slot's length is dimensioned across its round ends, from
    points no sketch has. Volume: 30000 less the slot (12 x 8 + 16 pi) x 20."""
    doc, msp = setup(version="R12", metric=1, layers=[("OUTLINE", "CONTINUOUS", 7), ("HIDDEN", "DASHED", 1),
                                                       ("CENTRE", "CENTER", 3), ("DIM", "CONTINUOUS", 4)])
    msp.add_polyline2d([(0, 0), (50, 0), (50, 20), (0, 20)], close=True, dxfattribs={"layer": "OUTLINE"})
    for x in (15, 35):
        line(msp, (x, 0), (x, 20), "HIDDEN")
    line(msp, (25, -3), (25, 23), "CENTRE")
    msp.add_polyline2d([(0, 40), (50, 40), (50, 70), (0, 70)], close=True, dxfattribs={"layer": "OUTLINE"})
    msp.add_polyline2d([(19, 51, 0), (31, 51, 1), (31, 59, 0), (19, 59, 1)], format="xyb", close=True,
                       dxfattribs={"layer": "OUTLINE"})
    line(msp, (10, 55), (40, 55), "CENTRE")
    msp.add_polyline2d([(70, 0), (100, 0), (100, 20), (70, 20)], close=True, dxfattribs={"layer": "OUTLINE"})
    for u in (81, 89):
        line(msp, (u, 0), (u, 20), "HIDDEN")
    dim(msp, (0, -10), (0, 0), (50, 0), store=False)
    dim(msp, (-10, 0), (0, 0), (0, 20), angle=90, store=False)
    dim(msp, (110, 0), (100, 0), (100, 20), angle=90, store=False)
    dim(msp, (70, -10), (70, 0), (100, 0), store=False)
    dim(msp, (15, 78), (15, 55), (35, 55), store=False)
    dim(msp, (40, 51), (31, 51), (31, 59), angle=90, store=False)
    return doc


def countersunk_block():
    """A block with what the plugin does not recognise yet, first-angle, as the note says:
    60 x 40 x 20, a 3 mm chamfer along its front top edge, a counterbored hole (6 through,
    11 x 4 deep) and a countersunk hole (6 through, 12 x 90 degrees). The countersink's sides
    are hidden lines at 45 degrees. An angular dimension gives the countersink's angle.
    The part, exactly: 48000 less the chamfer (270), the counterbore, its hole, the countersunk
    hole and its cone."""
    doc, msp = setup(layers=[("VISIBLE", "CONTINUOUS", 7), ("HIDDEN", "HIDDEN", 1), ("CENTER", "CENTER", 3),
                             ("DIMENSIONS", "CONTINUOUS", 4)])
    # Front view.
    box_lines(msp, 0, 0, 60, 20, "VISIBLE")
    line(msp, (0, 17), (60, 17), "VISIBLE")   # the chamfer's lower edge
    for x in (14.5, 25.5):
        line(msp, (x, 16), (x, 20), "HIDDEN")
    line(msp, (14.5, 16), (25.5, 16), "HIDDEN")
    for x in (17, 23):
        line(msp, (x, 0), (x, 16), "HIDDEN")
    line(msp, (36, 20), (39, 17), "HIDDEN")
    line(msp, (48, 20), (45, 17), "HIDDEN")
    for x in (39, 45):
        line(msp, (x, 0), (x, 17), "HIDDEN")
    for x in (20, 42):
        line(msp, (x, -3), (x, 23), "CENTER")
    # Top view, first-angle: below the front. Y = v + 60.
    box_lines(msp, 0, -60, 60, -20, "VISIBLE")
    line(msp, (0, -57), (60, -57), "VISIBLE")  # the chamfer's upper edge
    for r in (5.5, 3):
        msp.add_circle((20, -40), r, dxfattribs={"layer": "VISIBLE"})
    for r in (6, 3):
        msp.add_circle((42, -40), r, dxfattribs={"layer": "VISIBLE"})
    # Left view, first-angle: right of the front, Y running right to left: u = 120 - Y.
    msp.add_lwpolyline([(80, 0), (120, 0), (120, 17), (117, 20), (80, 20)], close=True, dxfattribs={"layer": "VISIBLE"})
    for u in (105.5, 94.5):
        line(msp, (u, 16), (u, 20), "HIDDEN")
    for u in (103, 97):
        line(msp, (u, 0), (u, 17), "HIDDEN")
    msp.add_text("1ST ANGLE PROJECTION", height=3, dxfattribs={"layer": "VISIBLE"}).set_placement((80, -70))
    # Dimensions.
    dim(msp, (0, -8), (0, 0), (60, 0), layer="DIMENSIONS")
    dim(msp, (-8, 0), (0, 0), (0, 20), angle=90, layer="DIMENSIONS")
    dim(msp, (-8, -60), (0, -60), (0, -20), angle=90, layer="DIMENSIONS")
    diameter(msp, (20, -40), 5.5, text="%%c11 \\X4 DEEP", layer="DIMENSIONS")
    diameter(msp, (42, -40), 6, angle=30, text="%%c12 X 90%%d CSK", layer="DIMENSIONS")
    msp.add_angular_dim_2l(base=(42, 26), line1=((36, 20), (39, 17)), line2=((48, 20), (45, 17)),
                           dxfattribs={"layer": "DIMENSIONS"}).render()
    return doc


def exploded_dimensions():
    """A 120 x 80 x 10 plate with four 10 mm holes, third-angle, whose dimensions have been
    exploded into plain lines, solid arrowheads and text on layer DIM, as happens when a drawing
    goes through another program. Extension lines start 1.5 from the part. No border. Volume:
    96000 less four holes."""
    doc, msp = setup(layers=[("PART", "CONTINUOUS", 7), ("HIDDEN", "HIDDEN", 1), ("CL", "CENTER", 3),
                             ("DIM", "CONTINUOUS", 2)])
    box_lines(msp, 0, 0, 120, 10, "PART")
    for x in (10, 20, 100, 110):
        line(msp, (x, 0), (x, 10), "HIDDEN")
    box_lines(msp, 0, 30, 120, 110, "PART")
    for x in (15, 105):
        for y in (45, 95):
            msp.add_circle((x, y), 5, dxfattribs={"layer": "PART"})

    def exploded(p1, p2, offset, vertical=False):
        """A dimension as lines, two arrowheads and its text."""
        if not vertical:
            y = p1[1] - offset
            line(msp, (p1[0], p1[1] - 1.5), (p1[0], y - 2), "DIM")
            line(msp, (p2[0], p2[1] - 1.5), (p2[0], y - 2), "DIM")
            line(msp, (p1[0], y), (p2[0], y), "DIM")
            for x, s in ((p1[0], 1), (p2[0], -1)):
                msp.add_solid([(x, y), (x + 3 * s, y + 0.8), (x + 3 * s, y - 0.8)], dxfattribs={"layer": "DIM"})
            msp.add_text(f"{abs(p2[0] - p1[0]):g}", height=3.5, dxfattribs={"layer": "DIM"}).set_placement(((p1[0] + p2[0]) / 2 - 3, y + 1))
        else:
            x = p1[0] - offset
            line(msp, (p1[0] - 1.5, p1[1]), (x - 2, p1[1]), "DIM")
            line(msp, (p2[0] - 1.5, p2[1]), (x - 2, p2[1]), "DIM")
            line(msp, (x, p1[1]), (x, p2[1]), "DIM")
            for y, s in ((p1[1], 1), (p2[1], -1)):
                msp.add_solid([(x, y), (x + 0.8, y + 3 * s), (x - 0.8, y + 3 * s)], dxfattribs={"layer": "DIM"})
            msp.add_text(f"{abs(p2[1] - p1[1]):g}", height=3.5, rotation=90, dxfattribs={"layer": "DIM"}).set_placement((x - 1, (p1[1] + p2[1]) / 2 - 3))

    exploded((0, 0), (120, 0), 10)
    exploded((0, 0), (0, 10), 10, vertical=True)
    exploded((0, 30), (0, 110), 10, vertical=True)
    msp.add_text("THIRD ANGLE PROJECTION", height=3.5, dxfattribs={"layer": "DIM"}).set_placement((60, -30))
    return doc


def cover_plate():
    """A cover plate with round corners, third-angle from the layout: 100 x 70 x 5, corners R10,
    six 5 mm holes and a 50 x 30 pocket 2 deep with R5 corners in the middle of the top face. The
    outline and the pocket are separate lines and arcs. Volume: the rounded plate, less the
    holes and the rounded pocket."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("HIDDEN", "HIDDEN", 1), ("CENTER", "CENTER", 3)])
    box_lines(msp, 0, 0, 100, 5, "OBJECT")
    for x in (12.5, 17.5, 47.5, 52.5, 82.5, 87.5):
        line(msp, (x, 0), (x, 5), "HIDDEN")
    for x in (25, 75):
        line(msp, (x, 3), (x, 5), "HIDDEN")
    line(msp, (25, 3), (75, 3), "HIDDEN")
    ty = 20
    rounded_lines(msp, 0, ty, 100, ty + 70, 10, "OBJECT")
    for x in (15, 50, 85):
        for y in (12, 58):
            msp.add_circle((x, ty + y), 2.5, dxfattribs={"layer": "OBJECT"})
    rounded_lines(msp, 25, ty + 20, 75, ty + 50, 5, "OBJECT")
    rx = 120
    box_lines(msp, rx, 0, rx + 70, 5, "OBJECT")
    for y in (9.5, 14.5, 55.5, 60.5):
        line(msp, (rx + y, 0), (rx + y, 5), "HIDDEN")
    for y in (20, 50):
        line(msp, (rx + y, 3), (rx + y, 5), "HIDDEN")
    line(msp, (rx + 20, 3), (rx + 50, 3), "HIDDEN")
    dim(msp, (0, -10), (0, 0), (100, 0), layer="0")
    dim(msp, (-10, 0), (0, 0), (0, 5), angle=90, layer="0")
    dim(msp, (-10, ty), (10, ty), (10, ty + 70), angle=90, layer="0")
    dim(msp, (25, ty + 80), (25, ty + 50), (75, ty + 50), layer="0")
    msp.add_radius_dim(center=(90, ty + 60), radius=10, angle=45, dxfattribs={"layer": "0"}).render()
    diameter(msp, (85, ty + 58), 2.5, text="6X %%c5", layer="0")
    return doc


def blocks_and_curves():
    """Geometry inside blocks, as some programs save every view: a 90 x 60 x 8 plate, third-angle
    as its note says. The top view's outline is a block inserted at its corner; the three 6 mm
    holes are one block (a circle and its centre lines) inserted three times, once turned 90
    degrees and once mirrored; the front view is a block inserted mirrored, so its lines come in
    right to left. There is an elliptical hole 20 x 10 (an ELLIPSE, cut as a true ellipse),
    and the top view's corner fillet arc is saved facing down (extrusion 0, 0, -1), as AutoCAD
    leaves an arc it has mirrored. Volume: the plate less the corner, the holes and the ellipse."""
    doc, msp = setup(layers=[("PART", "CONTINUOUS", 7), ("HID", "HIDDEN", 1), ("CL", "CENTER", 3)])
    # The top view's outline, its lower-left corner at the block's base. Its top-right corner
    # is rounded R6; the arc is saved facing down, so its centre's x is written negated and its
    # angles mirrored (90..180 for an arc that really runs 0..90).
    top = doc.blocks.new("TOP_OUTLINE")
    top.add_line((0, 0), (90, 0)); top.add_line((90, 0), (90, 54)); top.add_line((84, 60), (0, 60)); top.add_line((0, 60), (0, 0))
    top.add_arc((-84, 54), 6, 90, 180, dxfattribs={"extrusion": (0, 0, -1)})
    msp.add_blockref("TOP_OUTLINE", (0, 30), dxfattribs={"layer": "PART"})
    hole = doc.blocks.new("HOLE6")
    hole.add_circle((0, 0), 3)
    hole.add_line((-5, 0), (5, 0), dxfattribs={"layer": "CL"})
    hole.add_line((0, -5), (0, 5), dxfattribs={"layer": "CL"})
    msp.add_blockref("HOLE6", (15, 45), dxfattribs={"layer": "PART"})
    msp.add_blockref("HOLE6", (15, 75), dxfattribs={"layer": "PART", "rotation": 90})
    msp.add_blockref("HOLE6", (75, 45), dxfattribs={"layer": "PART", "xscale": -1})
    msp.add_ellipse((55, 70), major_axis=(10, 0), ratio=0.5, dxfattribs={"layer": "PART"})
    # The front view, drawn in its block from x = 0 to -90 and inserted mirrored, so it lands at
    # 0 to 90. Hidden lines for the holes and the ellipse.
    front = doc.blocks.new("FRONT")
    front.add_lwpolyline([(0, 0), (-90, 0), (-90, 8), (0, 8)], close=True)
    for x in (12, 18, 72, 78, 45, 65):
        front.add_line((-x, 0), (-x, 8), dxfattribs={"layer": "HID"})
    msp.add_blockref("FRONT", (0, 0), dxfattribs={"layer": "PART", "xscale": -1})
    msp.add_text("THIRD ANGLE PROJECTION", height=3, dxfattribs={"layer": "PART"}).set_placement((0, -20))
    return doc


def gasket_plate():
    """A plate drawn as one view, as plates and gaskets often are, its thickness in a note: 120 x 80
    with R8 corners, four 10 mm holes 15 in from the sides, a 40 x 20 window in the middle, and
    "6 MM PLATE" under it. Volume: the rounded plate less the holes and the window, 6 thick."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTER", "CENTER", 3)])
    rounded_lines(msp, 0, 0, 120, 80, 8, "OBJECT")
    for x in (15, 105):
        for y in (15, 65):
            msp.add_circle((x, y), 5, dxfattribs={"layer": "OBJECT"})
            line(msp, (x - 8, y), (x + 8, y), "CENTER")
            line(msp, (x, y - 8), (x, y + 8), "CENTER")
    box_lines(msp, 40, 30, 80, 50, "OBJECT")
    dim(msp, (0, -12), (0, 8), (120, 8), layer="0")
    dim(msp, (-12, 0), (8, 0), (8, 80), angle=90, layer="0")
    dim(msp, (0, 92), (0, 72), (15, 65), layer="0")
    dim(msp, (40, 58), (40, 50), (80, 50), layer="0")
    diameter(msp, (105, 65), 5, text="4X %%c10", layer="0")
    msp.add_radius_dim(center=(112, 8), radius=8, angle=-45, dxfattribs={"layer": "0"}).render()
    msp.add_text("6 MM PLATE", height=3.5, dxfattribs={"layer": "0", "insert": (35, -25)})
    return doc


def field_sketch():
    """A quick sketch of a bracket plate with no thickness on it, the thickness given in the
    import form: 100 x 50, two 8 mm holes 12 in from the ends, the outline as one polyline. With
    10 mm given: 100 * 50 * 10 less the holes."""
    doc, msp = setup()
    msp.add_lwpolyline([(0, 0), (100, 0), (100, 50), (0, 50)], close=True)
    for x in (12, 88):
        msp.add_circle((x, 25), 4)
    dim(msp, (0, -10), (0, 0), (100, 0), layer="0")
    dim(msp, (-10, 0), (0, 0), (0, 50), angle=90, layer="0")
    return doc


def sketch_views():
    """A sketch whose views do not line up, as a hand drawing traced into CAD comes out: a block
    80 wide, 50 deep, 30 tall with a 12 mm hole through it from the top, the top view drawn up and
    to the right of the front instead of above it. The plugin cannot tell which view is which,
    so the views are named in the import form ("1 top, 2 front": the top view, highest on the
    sheet, is view 1). Volume: 80 * 50 * 30 less the hole."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("HIDDEN", "HIDDEN", 1)])
    box_lines(msp, 0, 0, 80, 30, "OBJECT")
    for x in (34, 46):
        line(msp, (x, 0), (x, 30), "HIDDEN")
    tx, ty = 130, 70
    box_lines(msp, tx, ty, tx + 80, ty + 50, "OBJECT")
    msp.add_circle((tx + 40, ty + 25), 6, dxfattribs={"layer": "OBJECT"})
    dim(msp, (0, -10), (0, 0), (80, 0), layer="0")
    dim(msp, (-10, 0), (0, 0), (0, 30), angle=90, layer="0")
    dim(msp, (tx + 90, ty), (tx + 80, ty), (tx + 80, ty + 50), angle=90, layer="0")
    return doc


def inch_no_units():
    """An AutoCAD R12 drawing in inches that does not say so (R12 files have no units): a plate
    4 x 2.5 x 0.25 in with two 0.5 in holes, front and top, third-angle. Read as millimetres it
    is 25.4 times too small; told inches, it is 101.6 x 63.5 x 6.35 mm."""
    doc, msp = setup(version="R12", units=1, metric=0)
    msp.add_polyline2d([(0, 0), (4, 0), (4, 0.25), (0, 0.25)], close=True)
    for x in (0.75, 1.25, 2.75, 3.25):
        msp.add_line((x, 0), (x, 0.25), dxfattribs={"linetype": "DASHED"})
    msp.add_polyline2d([(0, 1), (4, 1), (4, 3.5), (0, 3.5)], close=True)
    for x in (1, 3):
        msp.add_circle((x, 2.25), 0.25)
    return doc


def boss_plate():
    """A plate with a round boss on it, third-angle, said in a note: 100 x 60 x 8, a 30 mm boss
    standing 20 above it in the middle, and a 12 mm hole through both. The front and right views
    show the boss as a block on the plate; only the top view shows it round. Volume: the plate,
    plus the boss, less the hole through 28."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("HIDDEN", "HIDDEN", 1), ("CENTER", "CENTER", 3)])
    msp.add_lwpolyline([(0, 0), (100, 0), (100, 8), (65, 8), (65, 28), (35, 28), (35, 8), (0, 8)], close=True, dxfattribs={"layer": "OBJECT"})
    for x in (44, 56):
        line(msp, (x, 0), (x, 28), "HIDDEN")
    line(msp, (50, -4), (50, 32), "CENTER")
    ty = 45
    box_lines(msp, 0, ty, 100, ty + 60, "OBJECT")
    msp.add_circle((50, ty + 30), 15, dxfattribs={"layer": "OBJECT"})
    msp.add_circle((50, ty + 30), 6, dxfattribs={"layer": "OBJECT"})
    rx = 120
    msp.add_lwpolyline([(rx, 0), (rx + 60, 0), (rx + 60, 8), (rx + 45, 8), (rx + 45, 28), (rx + 15, 28), (rx + 15, 8), (rx, 8)], close=True, dxfattribs={"layer": "OBJECT"})
    for y in (24, 36):
        line(msp, (rx + y, 0), (rx + y, 28), "HIDDEN")
    dim(msp, (0, -10), (0, 0), (100, 0), layer="0")
    dim(msp, (-10, 0), (0, 0), (0, 8), angle=90, layer="0")
    dim(msp, (-20, 0), (0, 0), (35, 28), angle=90, layer="0")
    dim(msp, (rx + 70, 0), (rx + 60, 0), (rx + 60, 8), angle=90, layer="0")
    dim(msp, (-10, ty), (0, ty), (0, ty + 60), angle=90, layer="0")
    diameter(msp, (50, ty + 30), 15, angle=30, layer="0")
    diameter(msp, (50, ty + 30), 6, angle=210, layer="0")
    msp.add_text("THIRD ANGLE PROJECTION", height=3.5, dxfattribs={"layer": "0", "insert": (120, 100)})
    return doc


def two_bosses():
    """A bar with two round bosses, drawn in two views (front and top, third-angle, said in a
    note): 120 x 50 x 10, bosses 20 across and 15 tall at 30 and 90 along it. With no side view,
    the views alone make each boss a rib across the bar; cut around, they come out round.
    Volume: the bar plus the two bosses."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    msp.add_lwpolyline([(0, 0), (120, 0), (120, 10), (100, 10), (100, 25), (80, 25), (80, 10), (40, 10), (40, 25), (20, 25), (20, 10), (0, 10)], close=True, dxfattribs={"layer": "OBJECT"})
    ty = 45
    box_lines(msp, 0, ty, 120, ty + 50, "OBJECT")
    for x in (30, 90):
        msp.add_circle((x, ty + 25), 10, dxfattribs={"layer": "OBJECT"})
    dim(msp, (0, -10), (0, 0), (120, 0), layer="0")
    dim(msp, (-10, 0), (0, 0), (0, 10), angle=90, layer="0")
    dim(msp, (-20, 0), (0, 0), (20, 25), angle=90, layer="0")
    dim(msp, (-10, ty), (0, ty), (0, ty + 50), angle=90, layer="0")
    msp.add_text("THIRD ANGLE PROJECTION", height=3.5, dxfattribs={"layer": "0", "insert": (0, 110)})
    return doc


def slotted_plate():
    """A waterjet plate as a Creo-style sheet draws it, hidden lines off: 80 x 120 x 6, front view
    and its edge view to the right (third-angle, as the note says), two slots 48 long and 8 wide
    with round ends, a window 30 x 20, and two 6.4 mm holes. The edge view is a plain 6 x 120
    rectangle: with no hidden lines drawn, nothing there shows the slots and window go through,
    as nothing would show the holes do. Volume: 80 x 120 x 6 less the slots, window and holes."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    box_lines(msp, 0, 0, 80, 120, "OBJECT")
    for y in (20, 100):
        line(msp, (20, y - 4), (60, y - 4), "OBJECT")
        line(msp, (20, y + 4), (60, y + 4), "OBJECT")
        msp.add_arc((20, y), 4, 90, 270, dxfattribs={"layer": "OBJECT"})
        msp.add_arc((60, y), 4, 270, 90, dxfattribs={"layer": "OBJECT"})
    box_lines(msp, 25, 50, 55, 70, "OBJECT")
    for y in (40, 80):
        msp.add_circle((70, y), 3.2, dxfattribs={"layer": "OBJECT"})
    box_lines(msp, 110, 0, 116, 120, "OBJECT")
    dim(msp, (0, -12), (0, 0), (80, 0))
    dim(msp, (-12, 0), (0, 0), (0, 120), angle=90)
    dim(msp, (0, 130), (110, 120), (116, 120))
    msp.add_text("THIRD ANGLE PROJECTION", dxfattribs={"height": 3.5, "insert": (0, -30)})
    return doc


def noted_sheet():
    """A sheet-metal plate drawn in one view, its material noted as a bare "3 MM" beside the
    part number (as whitequark's sheets note "2 мм"): 100 x 60 with two 8 mm holes, made 3 thick.
    Volume: 100 x 60 x 3 less the holes."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    box_lines(msp, 0, 0, 100, 60, "OBJECT")
    for x in (20, 80):
        msp.add_circle((x, 30), 4, dxfattribs={"layer": "OBJECT"})
    dim(msp, (0, -12), (0, 0), (100, 0))
    dim(msp, (-12, 0), (0, 0), (0, 60), angle=90)
    msp.add_text("BRACKET-07", dxfattribs={"height": 3.5, "insert": (0, 80)})
    msp.add_text("3 MM", dxfattribs={"height": 3.5, "insert": (60, 80)})
    return doc


def ligature_note_plate():
    """A plate drawn in one view whose hole note holds the ligature "ﬁ" (one character, as
    text copied from a PDF has it, whose capital is two letters): "2x Ø6 THRU, EDGES ﬁNISHED 0.5 X 45°"
    on a leader to a hole, and "THK 4". 70 x 40 with two 6 mm holes. Volume:
    (70 x 40 - 2 pi 3^2) x 4."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    box_lines(msp, 0, 0, 70, 40, "OBJECT")
    for x in (15, 55):
        msp.add_circle((x, 20), 3, dxfattribs={"layer": "OBJECT"})
    msp.add_mtext("2x %%c6 THRU, EDGES \ufb01NISHED 0.5 X 45%%d", dxfattribs={"char_height": 2.5, "insert": (60, 36)})
    msp.add_leader([(57.0, 22.0), (58, 35), (60, 35)])
    dim(msp, (0, -12), (0, 0), (70, 0))
    dim(msp, (-12, 0), (0, 0), (0, 40), angle=90)
    msp.add_text("THK 4", dxfattribs={"height": 3.5, "insert": (0, 60)})
    return doc


def material_note_plate():
    """A laser-cut plate drawn in one view whose thickness is only in its material note,
    "MATERIAL: 3MM ALUMINIUM SHEET": 90 x 50 with two 6 mm holes, made 3 thick. Volume:
    (90 x 50 - 2 pi 3^2) x 3."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    box_lines(msp, 0, 0, 90, 50, "OBJECT")
    for x in (20, 70):
        msp.add_circle((x, 25), 3, dxfattribs={"layer": "OBJECT"})
    dim(msp, (0, -12), (0, 0), (90, 0))
    dim(msp, (-12, 0), (0, 0), (0, 50), angle=90)
    msp.add_text("PART: COVER-02", dxfattribs={"height": 3.5, "insert": (0, 76)})
    msp.add_text("MATERIAL: 3MM ALUMINIUM SHEET", dxfattribs={"height": 3.5, "insert": (0, 70)})
    return doc


def inch_drill_block():
    """An inch drawing of a block 1" thick in one view, 3 x 2, with two holes drawn at their
    .201 drill size and the American note "2X .201 DRILL x .75 DP" on a leader to one: no
    diameter sign, so the size is the number before DRILL. The holes are .75 deep, not through.
    Volume, in mm: (3 x 2 x 1 - 2 pi .1005^2 x .75) x 25.4^3."""
    doc, msp = setup(units=1, metric=0, layers=[("OBJECT", "CONTINUOUS", 7)])
    box_lines(msp, 0, 0, 3, 2, "OBJECT")
    for x in (0.75, 2.25):
        msp.add_circle((x, 1), 0.1005, dxfattribs={"layer": "OBJECT"})
    msp.add_mtext("2X .201 DRILL x .75 DP", dxfattribs={"char_height": 0.1, "insert": (2.5, 1.8)})
    msp.add_leader([(2.32, 1.07), (2.45, 1.75), (2.5, 1.75)])
    dim(msp, (0, -0.4), (0, 0), (3, 0))
    dim(msp, (-0.4, 0), (0, 0), (0, 2), angle=90)
    msp.add_text("THK 1", dxfattribs={"height": 0.12, "insert": (0, 2.6)})
    return doc


def inch_thin_plate():
    """An inch plate drawn in one view, 3 x 2 with two .25 holes, its thickness noted the way
    inch drawings write a fraction of an inch, "THK .25" (no whole part): a quarter inch, not
    25. Volume, in mm: (3 x 2 - 2 pi .125^2) x .25 x 25.4^3."""
    doc, msp = setup(units=1, metric=0, layers=[("OBJECT", "CONTINUOUS", 7)])
    box_lines(msp, 0, 0, 3, 2, "OBJECT")
    for x in (0.75, 2.25):
        msp.add_circle((x, 1), 0.125, dxfattribs={"layer": "OBJECT"})
    dim(msp, (0, -0.4), (0, 0), (3, 0))
    dim(msp, (-0.4, 0), (0, 0), (0, 2), angle=90)
    msp.add_text("THK .25", dxfattribs={"height": 0.12, "insert": (0, 2.6)})
    return doc


def bolt_circle_flange():
    """An inch flange drawn in one view, 4 across with a 1 bore and one .257 hole drawn, its note
    "4X Ø.257 THRU EQUALLY SPACED ON Ø2.500 B.C." (a bolt circle, as American drawings say a
    pitch circle) and "THK .5". No pitch circle is drawn: the hole lies the note's 2.5 across
    from the bore's centre, round which it is patterned four times. Volume, in mm:
    pi (2^2 - .5^2 - 4 x .1285^2) x .5 x 25.4^3."""
    doc, msp = setup(units=1, metric=0, layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1)])
    c = (3, 3)
    msp.add_circle(c, 2, dxfattribs={"layer": "OBJECT"})
    msp.add_circle(c, 0.5, dxfattribs={"layer": "OBJECT"})
    msp.add_circle((4.25, 3), 0.1285, dxfattribs={"layer": "OBJECT"})
    line(msp, (0.8, 3), (5.2, 3), layer="CENTRE")
    line(msp, (3, 0.8), (3, 5.2), layer="CENTRE")
    msp.add_mtext("4X %%c.257 THRU EQUALLY SPACED ON %%c2.500 B.C.", dxfattribs={"char_height": 0.1, "insert": (4.6, 4.3)})
    msp.add_leader([(4.34, 3.09), (4.5, 4.25), (4.6, 4.25)])
    diameter(msp, c, 2, angle=135)
    diameter(msp, c, 0.5, angle=225)
    msp.add_text("THK .5", dxfattribs={"height": 0.12, "insert": (0, 5.6)})
    return doc


def neoprene_gasket():
    """A gasket drawn in one view, an 80 ring with a 50 bore and four 6 mm bolt holes on a 66
    circle, its thickness only in its note "CUT FROM 3MM NEOPRENE SHEET": made 3 thick. Volume:
    pi (40^2 - 25^2 - 4 x 3^2) x 3."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    c = (50, 50)
    msp.add_circle(c, 40, dxfattribs={"layer": "OBJECT"})
    msp.add_circle(c, 25, dxfattribs={"layer": "OBJECT"})
    for a in (45, 135, 225, 315):
        msp.add_circle((50 + 33 * math.cos(math.radians(a)), 50 + 33 * math.sin(math.radians(a))), 3, dxfattribs={"layer": "OBJECT"})
    diameter(msp, c, 40, angle=10)
    diameter(msp, c, 25, angle=200)
    msp.add_text("CUT FROM 3MM NEOPRENE SHEET", dxfattribs={"height": 3.5, "insert": (0, 100)})
    return doc


def misread_thickness():
    """A plate 80 x 50, 10 thick, front and top views (third-angle), its thickness printed "14"
    (mistyped) beside 80 and 50 that agree, and a 10 mm hole. Printed without a scale note, its
    scale is read from the dimensions most agree on, and the "14" is left as text: the plate is
    the 10 it is drawn. Volume: 80 x 50 x 10 less the hole."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("HIDDEN", "HIDDEN", 1)])
    box_lines(msp, 0, 0, 80, 50, "OBJECT")
    msp.add_circle((40, 25), 5, dxfattribs={"layer": "OBJECT"})
    box_lines(msp, 0, 70, 80, 80, "OBJECT")
    line(msp, (35, 70), (35, 80), "HIDDEN")
    line(msp, (45, 70), (45, 80), "HIDDEN")
    dim(msp, (0, -12), (0, 0), (80, 0))
    dim(msp, (-12, 0), (0, 0), (0, 50), angle=90)
    dim(msp, (92, 0), (80, 70), (80, 80), angle=90, text="14")
    dim(msp, (0, -24), (0, 0), (40, 25))
    msp.add_text("THIRD ANGLE PROJECTION", dxfattribs={"height": 3.5, "insert": (0, -40)})
    return doc


def projection_symbol(msp, x, y, third=True, layer="0", k=1.0):
    """The ISO 5456-2 projection symbol at (x, y), 10 mm high (times k, for a drawing printed at
    1:k, so it prints 10 mm): the end view (two circles) on the side of the cone's narrow end for
    third-angle, of its wide end for first-angle."""
    s = 1 if third else -1
    msp.add_circle((x, y), 5 * k, dxfattribs={"layer": layer})
    msp.add_circle((x, y), 2.5 * k, dxfattribs={"layer": layer})
    near, far = x + s * 10 * k, x + s * 22 * k
    line(msp, (near, y - 2.5 * k), (near, y + 2.5 * k), layer)
    line(msp, (far, y - 5 * k), (far, y + 5 * k), layer)
    line(msp, (near, y - 2.5 * k), (far, y - 5 * k), layer)
    line(msp, (near, y + 2.5 * k), (far, y + 5 * k), layer)
    line(msp, (x - s * 7 * k, y), (far + s * 2 * k, y), "CENTER")


def symbol_plate():
    """A plate 100 x 60 x 6 with two 10 mm holes, in front and top views stacked, third-angle,
    which only its projection symbol says: no note, and two views lined up down the sheet cannot
    say it. Third-angle, the lower view is the front (100 x 6) and the upper one the top; taken as
    first-angle (the default), the plate would stand on its edge."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTER", "CENTER", 3)])
    box_lines(msp, 0, 0, 100, 6, "OBJECT")
    ty = 25
    box_lines(msp, 0, ty, 100, ty + 60, "OBJECT")
    for x in (25, 75):
        msp.add_circle((x, ty + 30), 5, dxfattribs={"layer": "OBJECT"})
    dim(msp, (0, -10), (0, 0), (100, 0), layer="0")
    dim(msp, (-10, 0), (0, 0), (0, 6), angle=90, layer="0")
    dim(msp, (-10, ty), (0, ty), (0, ty + 60), angle=90, layer="0")
    projection_symbol(msp, 140, -20, third=True)
    return doc


def filleted_polygon(msp, pts, radii, layer="0"):
    """A polygon (corners anticlockwise) with each corner rounded to its radius, as separate lines
    and arcs. Returns its area."""
    n = len(pts)
    tangents = []  # (point leaving the previous edge, point joining the next edge) per corner
    for i in range(n):
        p, c, q = pts[i - 1], pts[i], pts[(i + 1) % n]
        u = (p[0] - c[0], p[1] - c[1])
        v = (q[0] - c[0], q[1] - c[1])
        lu, lv = math.hypot(*u), math.hypot(*v)
        u, v = (u[0] / lu, u[1] / lu), (v[0] / lv, v[1] / lv)
        half = math.acos(max(-1.0, min(1.0, u[0] * v[0] + u[1] * v[1]))) / 2
        t = radii[i] / math.tan(half)
        a = (c[0] + u[0] * t, c[1] + u[1] * t)
        b = (c[0] + v[0] * t, c[1] + v[1] * t)
        bis = (u[0] + v[0], u[1] + v[1])
        lb = math.hypot(*bis)
        d = radii[i] / math.sin(half)
        centre = (c[0] + bis[0] / lb * d, c[1] + bis[1] / lb * d)
        start = math.degrees(math.atan2(a[1] - centre[1], a[0] - centre[0]))
        end = math.degrees(math.atan2(b[1] - centre[1], b[0] - centre[0]))
        msp.add_arc(centre, radii[i], start, end, dxfattribs={"layer": layer})
        tangents.append((a, b, 2 * half, radii[i]))
    area = 0.0
    for i in range(n):
        b = tangents[i][1]
        a = tangents[(i + 1) % n][0]
        line(msp, b, a, layer)
    # The polygon's area, less what each round corner cuts off.
    for i in range(n):
        p, q = pts[i], pts[(i + 1) % n]
        area += p[0] * q[1] - q[0] * p[1]
    area /= 2
    for _, _, angle, r in tangents:
        turn = math.pi - angle
        area -= r * r * (1 / math.tan(angle / 2) - turn / 2)
    return area


def corner_plate():
    """A plate in one view, as dimensioning exercises are drawn: 110 x 240 with its bottom left
    corner cut off at 45 degrees (70 along each side), the cut's ends rounded R20 and R15 and the
    other corners R15, four 15 mm holes and a 30 mm bore, each with its centre marks; hole
    positions dimensioned from the holes' centres, so extension lines cross the outline. 10 thick.
    Volume: the plate less the holes, 10 thick."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTER", "CENTER", 3)])
    area = filleted_polygon(msp, [(0, 70), (70, 0), (110, 0), (110, 240), (0, 240)], [20, 15, 15, 15, 15], "OBJECT")
    holes = [((20, 225), 7.5), ((20, 135), 7.5), ((95, 225), 7.5), ((95, 75), 7.5), ((55, 150), 15)]
    for (x, y), r in holes:
        msp.add_circle((x, y), r, dxfattribs={"layer": "OBJECT"})
        line(msp, (x - r - 3.5, y), (x + r + 3.5, y), "CENTER")
        line(msp, (x, y - r - 3.5), (x, y + r + 3.5), "CENTER")
        area -= math.pi * r * r
    # Extension lines run 4 mm past their dimension lines, as exercise sheets draw them (they
    # stay visible at a third of the size).
    past = {"dimexe": 4}
    dim(msp, (0, -14), (0, 70), (110, 0), layer="0", override=past)
    dim(msp, (20, 252), (20, 225), (95, 225), layer="0", override=past)
    dim(msp, (124, 0), (110, 0), (110, 240), angle=90, layer="0", override=past)
    dim(msp, (-14, 135), (20, 135), (20, 225), angle=90, layer="0", override=past)
    dim(msp, (117, 75), (95, 75), (55, 150), angle=90, layer="0", override=past)
    # The notes written level, clear of the plate, their leaders running in to what they size.
    diameter(msp, (95, 75), 7.5, text="4X %%c15", layer="0", location=(34, 14))
    diameter(msp, (55, 150), 15, text="%%c30", layer="0")
    level = {"dimtih": 1, "dimtoh": 1}
    # One note for the four R15 rounds (three corners and the cut's lower end).
    msp.add_radius_dim(center=(15, 225), radius=15, location=(-12, 262), text="4X R15", override=level, dxfattribs={"layer": "0"}).render()
    print(f"corner-plate volume {area * 10:.3f}")
    return doc


def arc_through(msp, centre, r, p, q, ccw, layer):
    """The arc of the circle (centre, r) from point p to point q, going anticlockwise or not."""
    a = math.degrees(math.atan2(p[1] - centre[1], p[0] - centre[0]))
    b = math.degrees(math.atan2(q[1] - centre[1], q[0] - centre[0]))
    start, end = (a, b) if ccw else (b, a)
    msp.add_arc(centre, r, start, end, dxfattribs={"layer": layer})
    return start, end


def arc_points(centre, r, start, end, n=400):
    sweep = (end - start) % 360
    return [(centre[0] + r * math.cos(math.radians(start + sweep * k / n)), centre[1] + r * math.sin(math.radians(start + sweep * k / n))) for k in range(n + 1)]


def shoelace(pts):
    return abs(sum(p[0] * q[1] - q[0] * p[1] for p, q in zip(pts, pts[1:] + pts[:1]))) / 2


def towards(o, r, c):
    """The point at distance r from o towards c."""
    d = math.dist(o, c)
    return (o[0] + r * (c[0] - o[0]) / d, o[1] + r * (c[1] - o[1]) / d)


def meet(c1, r1, c2, r2, upper=True):
    """Where two circles cross: the crossing with the greater y, or the lesser."""
    d = math.dist(c1, c2)
    a = (r1 * r1 - r2 * r2 + d * d) / (2 * d)
    h = math.sqrt(r1 * r1 - a * a)
    m = (c1[0] + a * (c2[0] - c1[0]) / d, c1[1] + a * (c2[1] - c1[1]) / d)
    ps = [(m[0] + h * (c2[1] - c1[1]) / d, m[1] - h * (c2[0] - c1[0]) / d), (m[0] - h * (c2[1] - c1[1]) / d, m[1] + h * (c2[0] - c1[0]) / d)]
    return max(ps, key=lambda p: p[1]) if upper else min(ps, key=lambda p: p[1])


def link():
    """A link, as textbook modelling exercises draw it, top view over front view (third-angle,
    with the symbol): bosses 60 and 42 across, 105 apart, 20 tall; between them a web 10 thick,
    its upper edge an R115 arc and its lower edge an R60 arc, each running smoothly into both
    bosses; a slot through the web 8 in from both edges, ending on the bosses, its corners R8. The
    bosses' circles are drawn whole, through the web and up to the slot, as the textbook draws
    them. A 30 mm bore with an 8 mm keyway (33 from the bore's bottom to its top) and a 20 mm hole.
    Volume: the bosses 20 tall and the web outside them 10 tall, less the slot, bore and hole."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("HIDDEN", "HIDDEN", 1), ("CENTER", "CENTER", 3)])
    L, R = (0.0, 0.0), (105.0, 0.0)
    rl, rr = 30.0, 21.0
    ty = 0.0  # the top view's bosses on y = 0; the front view below it
    O = meet(L, 115 - rl, R, 115 - rr, upper=False)  # the R115 arc's centre
    P = meet(L, 60 + rl, R, 60 + rr, upper=False)  # the R60 arc's centre
    # The bosses, whole.
    msp.add_circle(L, rl, dxfattribs={"layer": "OBJECT"})
    msp.add_circle(R, rr, dxfattribs={"layer": "OBJECT"})
    # The web's edges, from one boss to the other.
    top_l, top_r = towards(O, 115, L), towards(O, 115, R)
    bot_l, bot_r = towards(P, 60, L), towards(P, 60, R)
    s1, e1 = arc_through(msp, O, 115, top_r, top_l, True, "OBJECT")
    s2, e2 = arc_through(msp, P, 60, bot_r, bot_l, True, "OBJECT")
    # The web outside the bosses: its outline, round.
    web = arc_points(O, 115, s1, e1)
    a = math.degrees(math.atan2(top_l[1], top_l[0])); b = math.degrees(math.atan2(bot_l[1], bot_l[0]))
    web += arc_points(L, rl, b, a)[::-1]  # down the left boss's right side (clockwise)
    web += arc_points(P, 60, s2, e2)[::-1]
    a = math.degrees(math.atan2(bot_r[1], bot_r[0] - 105)); b = math.degrees(math.atan2(top_r[1], top_r[0] - 105))
    web += arc_points(R, rr, b, a)[::-1]  # up the right boss's left side
    web_area = shoelace(web)
    # The slot: R107 above (from O), R68 below (from P), the bosses at its ends, corners R8.
    f = 8.0
    corners = []
    for boss, rb in ((L, rl), (R, rr)):
        ft = meet(O, 107 - f, boss, rb + f, upper=True)  # a corner against the R107 edge
        fb = meet(P, 68 + f, boss, rb + f, upper=True)  # and against the R68 edge
        corners.append((ft, fb, boss, rb))
    slot = []
    (ftl, fbl, _, _), (ftr, fbr, _, _) = corners
    # Top edge from the right corner to the left one (anticlockwise about O).
    t_r, t_l = towards(O, 107, ftr), towards(O, 107, ftl)
    st, en = arc_through(msp, O, 107, t_r, t_l, True, "OBJECT")
    slot += arc_points(O, 107, st, en)
    # Left top corner: from the top edge to the boss (anticlockwise about the corner's centre).
    bl_t = towards(ftl, f, L)
    st, en = arc_through(msp, ftl, f, t_l, bl_t, True, "OBJECT")
    slot += arc_points(ftl, f, st, en)
    # Down the left boss (clockwise about it) to the bottom corner.
    bl_b = towards(fbl, f, L)
    st, en = arc_through(msp, L, rl, bl_t, bl_b, False, "OBJECT")
    slot += arc_points(L, rl, st, en)[::-1]
    b_l = towards(P, 68, fbl)
    st, en = arc_through(msp, fbl, f, bl_b, b_l, True, "OBJECT")
    slot += arc_points(fbl, f, st, en)
    b_r = towards(P, 68, fbr)
    st, en = arc_through(msp, P, 68, b_l, b_r, False, "OBJECT")
    slot += arc_points(P, 68, st, en)[::-1]
    br_b = towards(fbr, f, R)
    st, en = arc_through(msp, fbr, f, b_r, br_b, True, "OBJECT")
    slot += arc_points(fbr, f, st, en)
    br_t = towards(ftr, f, R)
    st, en = arc_through(msp, R, rr, br_b, br_t, False, "OBJECT")
    slot += arc_points(R, rr, st, en)[::-1]
    st, en = arc_through(msp, ftr, f, br_t, t_r, True, "OBJECT")
    slot += arc_points(ftr, f, st, en)
    slot_area = shoelace(slot)
    # The bore and its keyway, 8 wide, up to 33 above the bore's bottom; the hole.
    k = math.sqrt(15 * 15 - 4 * 4)
    a = math.degrees(math.atan2(k, 4))
    msp.add_arc(L, 15, 180 - a, a, dxfattribs={"layer": "OBJECT"})  # all but the keyway's gap
    msp.add_lwpolyline([(4, k), (4, 18), (-4, 18), (-4, k)], dxfattribs={"layer": "OBJECT"})
    keyway = sum(18 - math.sqrt(225 - x * x) for x in [(-4 + 8 * (i + 0.5) / 2000) for i in range(2000)]) * 8 / 2000
    msp.add_circle(R, 10, dxfattribs={"layer": "OBJECT"})
    for c, r in ((L, rl), (R, rr)):
        line(msp, (c[0] - r - 4, c[1]), (c[0] + r + 4, c[1]), "CENTER")
        line(msp, (c[0], c[1] - r - 4), (c[0], c[1] + r + 4), "CENTER")
    # The front view, below: bosses full height, the web between them 5 to 15 up.
    fy = -75.0
    msp.add_lwpolyline([(-30, fy), (30, fy), (30, fy + 5), (84, fy + 5), (84, fy), (126, fy), (126, fy + 20), (84, fy + 20), (84, fy + 15), (30, fy + 15), (30, fy + 20), (-30, fy + 20)], close=True, dxfattribs={"layer": "OBJECT"})
    for x in (-15, 15, -4, 4, 95, 115):
        line(msp, (x, fy), (x, fy + 20), "HIDDEN")
    # The slot's ends, through the web.
    for x in (min(p[0] for p in slot), max(p[0] for p in slot)):
        line(msp, (x, fy + 5), (x, fy + 15), "HIDDEN")
    line(msp, (-34, fy + 10), (130, fy + 10), "CENTER")
    for x in (0, 105):
        line(msp, (x, fy - 4), (x, fy + 24), "CENTER")
    # Dimensions, as the textbook places them.
    dim(msp, (0, -50), (0, 0), (105, 0), layer="0")
    dim(msp, (-42, 0), (0, -15), (0, 18), angle=90, layer="0")
    dim(msp, (-42, fy), (-30, fy), (-30, fy + 20), angle=90, layer="0")
    dim(msp, (60, fy + 28), (60, fy + 15), (60, fy + 5), angle=90, layer="0")
    dim(msp, (-4, 30), (-4, 18), (4, 18), layer="0")
    diameter(msp, L, rl, angle=225, layer="0")
    diameter(msp, L, 15, angle=-45, layer="0")
    diameter(msp, R, rr, angle=-30, layer="0")
    diameter(msp, R, 10, angle=40, layer="0")
    msp.add_radius_dim(center=O, radius=115, angle=80, dxfattribs={"layer": "0"}).render()
    msp.add_radius_dim(center=P, radius=60, angle=95, dxfattribs={"layer": "0"}).render()
    projection_symbol(msp, -20, fy - 30, third=True, k=1.25)
    discs = math.pi * (rl * rl + rr * rr) - math.pi * (15 * 15 + 10 * 10) - keyway
    volume = 20 * discs + 10 * (web_area - slot_area)
    print(f"link volume {volume:.3f}")
    return doc


def lug():
    """A lug, as a textbook's side view draws one: a block 60 x 15 on top of a leg 30 wide that
    runs straight down into a boss of R15 (its sides end on the boss's whole circle, which is
    drawn round), the whole 20 thick. Third-angle, three views. The boss is drawn 2 mm too low
    (its centre 38 below the block) and dimensioned 36 from it: the dimension moves the boss up,
    and the leg's sides, which end on the circle meeting no other line, must go with it, or they
    end short of it and the side view's outline opens. Volume: 20 x (60 x 15 + 30 x 36 + half of
    pi x 15^2)."""
    doc, msp = setup()
    # Front view: the lug's thickness, the block's underside an edge across it.
    box_lines(msp, 0, 2, 20, 72)
    line(msp, (0, 57), (20, 57))
    # Top view: the block covers the leg.
    box_lines(msp, 0, 92, 20, 152)
    # Right view: block, leg, boss.
    box_lines(msp, 40, 57, 100, 72)
    line(msp, (55, 57), (55, 17))
    line(msp, (85, 57), (85, 17))
    msp.add_circle((70, 17), 15)
    dim(msp, (110, 17), (70, 17), (100, 57), angle=90, text="36")
    return doc


def hatch_rect(msp, x0, y0, x1, y1, pitch=3.0, layer="HATCH"):
    """45 degree hatching over a rectangle, as lines (a CAD program exploding its hatch)."""
    c = y0 - x1 + pitch / 2
    while c < y1 - x0:
        # The line y = x + c, clipped to the rectangle.
        xa, xb = max(x0, y0 - c), min(x1, y1 - c)
        if xb - xa > 1e-9:
            msp.add_line((xa, xa + c), (xb, xb + c), dxfattribs={"layer": layer})
        c += pitch


def sectioned_block():
    """A block 60 x 40 x 30 with a blind bore of 20 mm, 18 deep, from the top, as a textbook
    draws it: third-angle, its front view a full section through the bore (the cut faces
    hatched, as a CAD program's hatch exploded into lines on layer HATCH, the bore's walls and
    bottom drawn as visible lines), the top view showing the bore's circle, the right view
    plain, with no hidden lines: the bore's depth shows only in the section.
    Volume: 60 x 40 x 30 - pi x 10^2 x 18."""
    doc, msp = setup()
    doc.layers.add("HATCH")
    # Front view, cut through the bore.
    box_lines(msp, 0, 0, 60, 30)
    line(msp, (20, 30), (20, 12))
    line(msp, (40, 30), (40, 12))
    line(msp, (20, 12), (40, 12))
    hatch_rect(msp, 0, 0, 20, 30)
    hatch_rect(msp, 40, 0, 60, 30)
    hatch_rect(msp, 20, 0, 40, 12)
    # Top view: the bore's circle.
    box_lines(msp, 0, 40, 60, 80)
    msp.add_circle((30, 60), 10)
    # Right view.
    box_lines(msp, 80, 0, 120, 30)
    return doc


def hatched_block():
    """The sectioned block (60 x 40 x 30, a blind bore of 20 mm, 18 deep, from the top) with its
    cut faces hatched as CAD programs save them: HATCH entities (ANSI31, 45 degree lines 3.175
    apart), not lines, on a layer called SECTION. One hatch's boundary is a polyline, the
    other's is made of line edges, the two ways a HATCH can give it. Third-angle, the front view
    a full section through the bore, no hidden lines: the bore's depth shows only in the section.
    Volume: 60 x 40 x 30 - pi x 10^2 x 18."""
    doc, msp = setup()
    doc.layers.add("SECTION")
    box_lines(msp, 0, 0, 60, 30)
    line(msp, (20, 30), (20, 12))
    line(msp, (40, 30), (40, 12))
    line(msp, (20, 12), (40, 12))
    # The cut face left of the bore: a boundary of line edges.
    left = msp.add_hatch(dxfattribs={"layer": "SECTION"})
    left.set_pattern_fill("ANSI31", scale=1.0)
    edges = left.paths.add_edge_path()
    for a, b in [((0, 0), (20, 0)), ((20, 0), (20, 30)), ((20, 30), (0, 30)), ((0, 30), (0, 0))]:
        edges.add_line(a, b)
    # The rest, under and right of the bore: a polyline boundary.
    rest = msp.add_hatch(dxfattribs={"layer": "SECTION"})
    rest.set_pattern_fill("ANSI31", scale=1.0)
    rest.paths.add_polyline_path([(20, 0), (60, 0), (60, 30), (40, 30), (40, 12), (20, 12)], is_closed=True)
    # Top view: the bore's circle. Right view: plain.
    box_lines(msp, 0, 40, 60, 80)
    msp.add_circle((30, 60), 10)
    box_lines(msp, 80, 0, 120, 30)
    return doc


def section_apart():
    """A block 60 x 40 x 30 with a blind bore of 20 mm, 18 deep, from the top, drawn as its top
    view and a section A-A placed apart (down and to the right, lined up with nothing), as
    drawings often place a section: the top view's cutting plane runs across it through the
    bore, a centre line with A at either end; the section shows the cut faces hatched (ANSI31
    HATCH entities), the bore's walls and bottom as visible lines, "SECTION A-A" under it. There
    is no front view and no hidden line: the bore's depth shows only in the section.
    Volume: 60 x 40 x 30 - pi x 10^2 x 18."""
    doc, msp = setup(layers=[("CENTER", "CENTER", 1), ("TEXT", "CONTINUOUS", 7)])
    doc.layers.add("SECTION")
    # Top view, the bore's circle, and the cutting plane across it at the bore's centre.
    box_lines(msp, 0, 0, 60, 40)
    msp.add_circle((30, 20), 10)
    line(msp, (-8, 20), (68, 20), layer="CENTER", linetype="CENTER")
    msp.add_text("A", dxfattribs={"layer": "TEXT", "height": 4, "insert": (-12, 22)})
    msp.add_text("A", dxfattribs={"layer": "TEXT", "height": 4, "insert": (70, 22)})
    # Section A-A, apart: as a front view would show it, cut through the bore.
    ox, oy = 110, -75
    box_lines(msp, ox, oy, ox + 60, oy + 30)
    line(msp, (ox + 20, oy + 30), (ox + 20, oy + 12))
    line(msp, (ox + 40, oy + 30), (ox + 40, oy + 12))
    line(msp, (ox + 20, oy + 12), (ox + 40, oy + 12))
    for boundary in ([(0, 0), (20, 0), (20, 30), (0, 30)], [(20, 0), (60, 0), (60, 30), (40, 30), (40, 12), (20, 12)]):
        h = msp.add_hatch(dxfattribs={"layer": "SECTION"})
        h.set_pattern_fill("ANSI31", scale=1.0)
        h.paths.add_polyline_path([(ox + x, oy + y) for x, y in boundary], is_closed=True)
    msp.add_mtext("\\A1;SECTION A-A", dxfattribs={"layer": "TEXT", "char_height": 4, "insert": (ox + 15, oy - 8)})
    return doc


def angled_plate():
    """A plate 60 x 40, 10 thick, one corner cut off at 45 degrees: its top view's outline runs
    (0,0) (60,0) (60,20) (40,40) (0,40). The slanted edge's length (28.28) is dimensioned by a
    linear dimension turned to 135 degrees, along the edge (a rotated DIMENSION, as CAD programs
    make one from the edge's two corners); the width, depth and the right side's 20 are ordinary.
    Third-angle, top, front and right views. Volume: (60 x 40 - 20 x 20 / 2) x 10 = 22000."""
    doc, msp = setup(layers=[("DIM", "CONTINUOUS", 2)])
    pts = [(0, 0), (60, 0), (60, 20), (40, 40), (0, 40)]
    msp.add_lwpolyline(pts, close=True)
    dim(msp, (30, -10), (0, 0), (60, 0))
    dim(msp, (-10, 20), (0, 0), (0, 40), angle=90)
    dim(msp, (70, 10), (60, 0), (60, 20), angle=90)
    dim(msp, (58, 38), (60, 20), (40, 40), angle=135)
    # Front view below (third-angle), right view to the right.
    box_lines(msp, 0, -40, 60, -30)
    line(msp, (40, -40), (40, -30))
    box_lines(msp, 80, -40, 120, -30)
    line(msp, (100, -40), (100, -30))
    return doc


def notched_boss():
    """A plate 60 x 40 x 15 with a slot 20 wide and 10 deep cut into its front edge (its floor 5
    above the underside, its end round), and in the slot's end a boss of 20 mm standing from the
    slot's floor to 10 above the plate: its back half fills the round end, its front half stands
    in the slot. Third-angle, three views. In the top view the slot's sides run into the boss's
    circle, so the plate's outline closes off against it; the boss is made round above the
    plate all the same (a unit test checks the cut). Volume: 60 x 40 x 15 - the slot (20 x 25 +
    pi x 10^2 / 2) x 10 + the boss (pi x 10^2 x 20); the slot itself is not cut yet (it is not a
    loop inside the top view), so there is no case for its volume."""
    doc, msp = setup()
    # Front view: the plate, the boss on it; the slot's floor and the boss's sides in the slot.
    box_lines(msp, 0, 0, 60, 15)
    line(msp, (20, 5), (40, 5))
    for x in (20, 40):
        line(msp, (x, 5), (x, 25))
    line(msp, (20, 25), (40, 25))
    # Top view: the plate with its slot, the slot's sides running into the boss's circle, the
    # front edge seen across the slot's floor.
    y0 = 35
    for a, b in [((0, 0), (20, 0)), ((20, 0), (40, 0)), ((20, 0), (20, 25)), ((40, 25), (40, 0)), ((40, 0), (60, 0)), ((60, 0), (60, 40)), ((60, 40), (0, 40)), ((0, 40), (0, 0))]:
        line(msp, (a[0], a[1] + y0), (b[0], b[1] + y0))
    msp.add_circle((30, 25 + y0), 10)
    # Right view: the plate and the boss on it; the slot, hidden.
    box_lines(msp, 80, 0, 120, 15)
    line(msp, (95, 15), (95, 25))
    line(msp, (115, 15), (115, 25))
    line(msp, (95, 25), (115, 25))
    line(msp, (80, 5), (95, 5), linetype="HIDDEN")
    line(msp, (95, 5), (95, 15), linetype="HIDDEN")
    return doc


def open_slot_block():
    """A block 80 x 50 x 30 with a slot open to its left end, 16 wide and 25 long, 10 deep from
    the top (x 0..25, y 17..33), and a step at its back right corner, 20 x 15, 8 deep (x 60..80,
    y 35..50). Third-angle, three views. In the top view neither is a closed loop: the slot's
    lines run in from the left side and back out to it, the step's from the right side to the
    back; the floors' edges seen from above are the part's own. The front view shows both only as
    hidden lines; the right view shows the slot hidden and the step's edges seen across its face.
    Volume: 80 x 50 x 30 - 25 x 16 x 10 - 20 x 15 x 8."""
    doc, msp = setup()
    # Front view: the block; the slot and the step hidden behind its front face.
    box_lines(msp, 0, 0, 80, 30)
    line(msp, (25, 20), (25, 30), linetype="HIDDEN")
    line(msp, (0, 20), (25, 20), linetype="HIDDEN")
    line(msp, (60, 22), (60, 30), linetype="HIDDEN")
    line(msp, (60, 22), (80, 22), linetype="HIDDEN")
    # Top view (y 40..90 on the sheet: the front edge nearest the front view).
    y0 = 40
    box_lines(msp, 0, y0, 80, y0 + 50)
    line(msp, (0, y0 + 17), (25, y0 + 17))
    line(msp, (25, y0 + 17), (25, y0 + 33))
    line(msp, (25, y0 + 33), (0, y0 + 33))
    line(msp, (80, y0 + 35), (60, y0 + 35))
    line(msp, (60, y0 + 35), (60, y0 + 50))
    # Right view (x 100..150: y from the front at its left).
    x0 = 100
    box_lines(msp, x0, 0, x0 + 50, 30)
    line(msp, (x0 + 35, 22), (x0 + 50, 22))
    line(msp, (x0 + 35, 22), (x0 + 35, 30))
    line(msp, (x0 + 17, 20), (x0 + 17, 30), linetype="HIDDEN")
    line(msp, (x0 + 33, 20), (x0 + 33, 30), linetype="HIDDEN")
    line(msp, (x0 + 17, 20), (x0 + 33, 20), linetype="HIDDEN")
    return doc


def framed_sheet():
    """A block 4 x 2.5 x 2.5 in, third-angle, four 0.25 in holes down through it from the top,
    on an ANSI C sheet as Creo exports one: the sheet's edge drawn as four lines, and a frame
    0.2 in inside it with the title block's lines, both on layer 0 with the part's visible
    lines; the part's hidden and centre lines on a layer named for axes. An isometric view
    beside it drawn as splines. The edge is the border; the frame, holding every view, is one
    too. Volume: 4 x 2.5 x 2.5 less four 0.25 in holes 2.5 deep, in mm^3."""
    doc, msp = setup(units=1, metric=0, layers=[("02___PRT_ALL_AXES", "CONTINUOUS", 7)])
    axes = "02___PRT_ALL_AXES"
    w, d, h = 4.0, 2.5, 2.5
    holes = [(0.75, 0.6), (3.25, 0.6), (0.75, 1.9), (3.25, 1.9)]
    # Front view (X across, Z up) at (3, 2); top view above it (third-angle), right view right.
    fx, fz = 3.0, 2.0
    box_lines(msp, fx, fz, fx + w, fz + h)
    for x, _ in holes[:2]:
        for u in (x - 0.125, x + 0.125):
            line(msp, (fx + u, fz), (fx + u, fz + h), layer=axes, linetype="HIDDEN")
        line(msp, (fx + x, fz - 0.15), (fx + x, fz + h + 0.15), layer=axes, linetype="CENTER")
    tx, ty = fx, fz + h + 1.5
    box_lines(msp, tx, ty, tx + w, ty + d)
    for x, y in holes:
        msp.add_circle((tx + x, ty + y), 0.125, dxfattribs={"layer": axes})
    rx, rz = fx + w + 1.5, fz
    box_lines(msp, rx, rz, rx + d, rz + h)
    for _, y in holes[::2]:
        for u in (y - 0.125, y + 0.125):
            line(msp, (rx + u, rz), (rx + u, rz + h), layer=axes, linetype="HIDDEN")
    # The isometric, as splines (each edge through five points).
    c30, s30 = math.cos(math.radians(30)), math.sin(math.radians(30))
    def iso(x, y, z):
        return (15.0 + (x - y) * c30, 9.0 + (x + y) * s30 + z)
    corners = [(x, y, z) for x in (0, w) for y in (0, d) for z in (0, h)]
    for a in corners:
        for b in corners:
            if a < b and sum(1 for i in range(3) if a[i] != b[i]) == 1:
                pts = [iso(*[a[i] + (b[i] - a[i]) * t / 4 for i in range(3)]) for t in range(5)]
                msp.add_spline(pts, dxfattribs={"layer": axes})
    for x, y in holes:
        pts = [iso(x + 0.125 * math.cos(t), y + 0.125 * math.sin(t), h) for t in [k * math.pi / 8 for k in range(17)]]
        msp.add_spline(pts, dxfattribs={"layer": axes})
    # Dimensions.
    dim(msp, (fx, fz - 0.6), (fx, fz), (fx + w, fz), layer="0")
    dim(msp, (fx - 0.6, fz), (fx, fz), (fx, fz + h), angle=90, layer="0")
    dim(msp, (rx, rz - 0.6), (rx, rz), (rx + d, rz), layer="0")
    dim(msp, (tx, ty + d + 0.5), (tx, ty + d), (tx + holes[0][0], ty + holes[0][1]), layer="0")
    # The sheet's edge, and the frame inside it with a title block.
    box_lines(msp, 0, 0, 22, 17)
    box_lines(msp, 0.2, 0.2, 21.8, 16.8)
    line(msp, (15.0, 0.2), (15.0, 2.2)); line(msp, (15.0, 2.2), (21.8, 2.2)); line(msp, (15.0, 1.2), (21.8, 1.2))
    msp.add_text("FRAMED BLOCK", height=0.25).set_placement((15.2, 1.6))
    msp.add_text("THIRD ANGLE PROJECTION   UNITS: INCH", height=0.12).set_placement((15.2, 0.6))
    return doc


def long_outline_plate():
    """A 6 mm plate exported with its outline as 12000 short lines (as a laser-cutting file or a
    mesh export gives a curve): a 120 mm disc with a 20 mm hole in its middle, drawn in one view
    with "6 MM PLATE" under it. The lines are read as the circle they follow, so the volume is a
    true disc's: pi (60^2 - 10^2) 6."""
    doc, msp = setup()
    n, r = 12000, 60.0
    pts = [(r * math.cos(2 * math.pi * k / n), r * math.sin(2 * math.pi * k / n)) for k in range(n)]
    for k in range(n):
        line(msp, pts[k], pts[(k + 1) % n])
    msp.add_circle((0, 0), 10)
    dim(msp, (-60, -75), (-60, 0), (60, 0))
    diameter(msp, (0, 0), 10, angle=45)
    msp.add_text("6 MM PLATE", height=4).set_placement((-20, -95))
    return doc


def drafted_hook():
    """A hook bent from 0.5 mm strip, as a hobbyist drafts one in a free CAD program: drawn at
    about ten times size on an A4 sheet marked "SCALE: N/A", in two views side by side (the bend
    and the strip's 1.3 width). Hand-drafted slips: the top edge stops 0.04 short of the bend's
    arc; the side view is drawn 0.3 taller than the front; each dimension stores 0 as its
    value; and one (the 15 drawn tail) is typed 1.2, which no scale agrees with. Read at the
    scale most dimensions agree on (10:1), the hook is as drawn at a tenth size. Volume: the
    band (25 x 5 and 15 x 5 legs, a half annulus R10.5 / R5.5) times 0.01 for area, times 1.3."""
    doc, msp = setup()
    # The band: bottom leg, the bend round to the top leg, back along it (lines and arcs).
    line(msp, (20, 50), (45, 50)); line(msp, (45, 55), (20, 55)); line(msp, (20, 55), (20, 50))
    msp.add_arc((45, 60.5), 10.5, -90, 90)
    msp.add_arc((45, 60.5), 5.5, -90, 90)
    line(msp, (44.96, 71), (30, 71)); line(msp, (30, 71), (30, 66)); line(msp, (30, 66), (45, 66))
    # The side view: the strip's 1.3 width (13 drawn), 0.3 taller than the front.
    box_lines(msp, 80, 50, 93, 71.3)
    line(msp, (80, 55), (93, 55)); line(msp, (80, 66), (93, 66))
    # Dimensions, typed at full size; all store 0.
    dim(msp, (20, 42), (20, 50), (55.5, 50), text="3.55", layer="0", store=False)
    dim(msp, (12, 50), (20, 50), (20, 55), angle=90, text="0.5", layer="0", store=False)
    dim(msp, (64, 50), (55.5, 50), (55.5, 71), angle=90, text="2.1", layer="0", store=False)
    dim(msp, (30, 78), (30, 71), (45, 71), text="1.2", layer="0", store=False)
    dim(msp, (80, 42), (80, 50), (93, 50), text="1.3", layer="0", store=False)
    # The sheet, its title block and notes.
    box_lines(msp, 0, 0, 297, 210)
    line(msp, (200, 0), (200, 30)); line(msp, (200, 30), (297, 30))
    msp.add_text("HOOK, 0.5 STRIP", height=3.5).set_placement((205, 18))
    msp.add_text("SCALE: N/A   DIMENSIONS IN MM", height=2.5).set_placement((205, 8))
    return doc


def hatched_bush():
    """A bush, 20 diameter and 30 long with an 8 bore, as an older CAD drawing has it: its front
    view a section, the hatching drawn as plain lines on the part's layer (not a HATCH), and its
    end view beside it, one centre line drawn through both views. The dimensions show their
    measurement ("<>") but store 0 as it. Volume: pi (10^2 - 4^2) 30."""
    doc, msp = setup(layers=[("CENTRE", "CENTER", 1)])
    # The section: the outline, the bore's edges, and the two walls hatched.
    box_lines(msp, 20, 40, 50, 60)
    line(msp, (20, 46), (50, 46)); line(msp, (20, 54), (50, 54))
    hatch_rect(msp, 20, 40, 50, 46, pitch=1.5, layer="0")
    hatch_rect(msp, 20, 54, 50, 60, pitch=1.5, layer="0")
    # The end view: the outside and the bore.
    msp.add_circle((80, 50), 10)
    msp.add_circle((80, 50), 4)
    # One centre line through both views, and the end view's upright one.
    line(msp, (15, 50), (95, 50), layer="CENTRE")
    line(msp, (80, 37), (80, 63), layer="CENTRE")
    dim(msp, (20, 32), (20, 40), (50, 40), layer="0", store=False)
    dim(msp, (12, 40), (20, 40), (20, 60), angle=90, layer="0", store=False)
    dim(msp, (60, 40), (50, 46), (50, 54), angle=90, layer="0", store=False)
    return doc


def drill_template():
    """A drilling template, as one is printed to tape on a board and drill through: a 200 x 200
    plate outline with four 5 mm holes, and a target mark (a circle with a cross through it,
    8 across) at each corner outside it, the marks lining up with each other as views would.
    They are marks, not views. "3 MM PLATE" under it. Volume: 200 x 200 x 3 less the holes."""
    doc, msp = setup()
    box_lines(msp, 20, 20, 220, 220)
    for x, y in [(60, 60), (180, 60), (60, 180), (180, 180)]:
        msp.add_circle((x, y), 2.5)
    for x, y in [(8, 8), (232, 8), (8, 232), (232, 232)]:
        msp.add_circle((x, y), 2.0)
        line(msp, (x - 4, y), (x + 4, y))
        line(msp, (x, y - 4), (x, y + 4))
    msp.add_text("3 MM PLATE", height=5).set_placement((90, 10))
    return doc


def rounded_dims_plate():
    """A 5 mm plate 80 x 100, its corners at odd places (-39.74, -61.72), dimensioned from points
    rounded to 0.1 (-39.7, -61.7), as some programs export a dimension's points: each lands
    0.04 off the corner it measures. "5 MM PLATE" under it. Volume: 80 x 100 x 5."""
    doc, msp = setup()
    box_lines(msp, -39.74, -61.72, 40.26, 38.28)
    msp.add_circle((0.26, -11.72), 6)
    dim(msp, (-39.7, -72.0), (-39.7, -61.7), (40.3, -61.7), text="80", layer="0")
    dim(msp, (50.0, -61.7), (40.3, -61.7), (40.3, 38.3), angle=90, text="100", layer="0")
    msp.add_text("5 MM PLATE", height=4).set_placement((-20, -90))
    return doc


def noted_holes_block():
    """A block 60 x 40 x 20, third-angle, drawn simply: its top view shows four 5 mm holes and a
    6 mm one, its front view no hidden lines for them. The notes say what the views do not:
    "4x Ø5 ↧8" (blind, 8 deep: cut through without the note) and "M6 TAP THRU" on a leader to
    the 6 mm hole. Volume: the block less four 5 mm holes 8 deep and the 6 mm hole through."""
    doc, msp = setup()
    box_lines(msp, 0, 0, 60, 20)                      # front
    box_lines(msp, 0, 40, 60, 80)                     # top, above it
    for x, y in [(10, 50), (50, 50), (10, 70), (50, 70)]:
        msp.add_circle((x, y), 2.5)
    msp.add_circle((30, 60), 3)
    msp.add_mtext("4x %%c5 \\U+21A78", dxfattribs={"char_height": 2.5, "insert": (65, 75)})
    msp.add_mtext("M6 TAP THRU", dxfattribs={"char_height": 2.5, "insert": (40, 92)})
    msp.add_leader([(31.5, 62.6), (38, 91), (40, 91)])
    dim(msp, (0, -8), (0, 0), (60, 0), layer="0")
    dim(msp, (-8, 0), (0, 0), (0, 20), angle=90, layer="0")
    dim(msp, (-8, 40), (0, 40), (0, 80), angle=90, layer="0")
    msp.add_text("THIRD ANGLE PROJECTION", height=2.5).set_placement((0, -20))
    return doc


def counterbored_block():
    """A block 60 x 40 x 20, third-angle, drawn simply: its top view shows two counterbored holes
    as pairs of circles (6.6 and 11), its front view no hidden lines for them. The note on a
    leader says what the views do not: "2x Ø6.6 THRU ⌴Ø11 ↧6.8", the hole through and the
    counterbore 6.8 deep. Volume: the block less, for each, an 11 mm counterbore 6.8 deep and
    the 6.6 mm hole through the rest."""
    doc, msp = setup()
    box_lines(msp, 0, 0, 60, 20)                      # front
    box_lines(msp, 0, 40, 60, 80)                     # top, above it
    for x in (15, 45):
        msp.add_circle((x, 60), 3.3)
        msp.add_circle((x, 60), 5.5)
    msp.add_mtext("2x %%c6.6 THRU\\P\\U+2334%%c11 \\U+21A76.8", dxfattribs={"char_height": 2.5, "insert": (50, 95)})
    msp.add_leader([(48.9, 63.9), (48, 93), (50, 93)])
    dim(msp, (0, -8), (0, 0), (60, 0), layer="0")
    dim(msp, (-8, 0), (0, 0), (0, 20), angle=90, layer="0")
    dim(msp, (-8, 40), (0, 40), (0, 80), angle=90, layer="0")
    msp.add_text("THIRD ANGLE PROJECTION", height=2.5).set_placement((0, -20))
    return doc


def countersunk_noted_block():
    """A block 60 x 40 x 20, third-angle, drawn simply: its top view shows two countersunk holes
    as pairs of circles (6.6 and 12), its front view nothing of them. The note on a leader says
    "2x Ø6.6 THRU ⌵Ø12 X 90°". Volume: the block less, for each, the 6.6 mm hole through and a
    90° cone from 12 at the top face down to the hole (2.7 deep)."""
    doc, msp = setup()
    box_lines(msp, 0, 0, 60, 20)                      # front
    box_lines(msp, 0, 40, 60, 80)                     # top, above it
    for x in (15, 45):
        msp.add_circle((x, 60), 3.3)
        msp.add_circle((x, 60), 6)
    msp.add_mtext("2x %%c6.6 THRU\\P\\U+2335%%c12 X 90%%d", dxfattribs={"char_height": 2.5, "insert": (50, 95)})
    msp.add_leader([(49.2, 64.2), (48, 93), (50, 93)])
    dim(msp, (0, -8), (0, 0), (60, 0), layer="0")
    dim(msp, (-8, 0), (0, 0), (0, 20), angle=90, layer="0")
    dim(msp, (-8, 40), (0, 40), (0, 80), angle=90, layer="0")
    msp.add_text("THIRD ANGLE PROJECTION", height=2.5).set_placement((0, -20))
    return doc


def multileader_block():
    """The counterbored block with its note as AutoCAD now writes notes: a MULTILEADER, its text
    "2x Ø6.6 THRU ⌴Ø11 ↧6.8" and its leader line in one entity. Volume: as the counterbored
    block's."""
    from ezdxf.math import Vec2
    from ezdxf.render import mleader
    doc, msp = setup()
    box_lines(msp, 0, 0, 60, 20)                      # front
    box_lines(msp, 0, 40, 60, 80)                     # top, above it
    for x in (15, 45):
        msp.add_circle((x, 60), 3.3)
        msp.add_circle((x, 60), 5.5)
    ml = msp.add_multileader_mtext("Standard")
    ml.set_content("2x %%c6.6 THRU\\P\\U+2334%%c11 \\U+21A76.8", char_height=2.5)
    ml.add_leader_line(mleader.ConnectionSide.left, [Vec2(48.9, 63.9)])
    ml.build(insert=Vec2(52, 95))
    dim(msp, (0, -8), (0, 0), (60, 0), layer="0")
    dim(msp, (-8, 0), (0, 0), (0, 20), angle=90, layer="0")
    dim(msp, (-8, 40), (0, 40), (0, 80), angle=90, layer="0")
    msp.add_text("THIRD ANGLE PROJECTION", height=2.5).set_placement((0, -20))
    return doc


def note_only_block():
    """A block 60 x 40 x 20, third-angle, its top view showing four holes and nothing more: two
    6.6 mm holes with the note "2x Ø6.6 THRU ⌴Ø11 ↧6.8" and two 5.5 mm ones with "2x Ø5.5 THRU
    ⌵Ø10 X 90°", no circle drawn for the counterbores or the countersinks, the front view nothing
    of them. Volume: the block less the four holes through, two 11 mm counterbores 6.8 deep and
    two 90° cones from 10 at the top face to the hole (2.25 deep)."""
    doc, msp = setup()
    box_lines(msp, 0, 0, 60, 20)                      # front
    box_lines(msp, 0, 40, 60, 80)                     # top, above it
    for x, y in [(12, 50), (48, 50)]:
        msp.add_circle((x, y), 3.3)
    for x, y in [(12, 70), (48, 70)]:
        msp.add_circle((x, y), 2.75)
    msp.add_mtext("2x %%c6.6 THRU\\P\\U+2334%%c11 \\U+21A76.8", dxfattribs={"char_height": 2.5, "insert": (64, 47)})
    msp.add_leader([(50.0, 48.0), (62, 45), (64, 45)])
    msp.add_mtext("2x %%c5.5 THRU\\P\\U+2335%%c10 X 90%%d", dxfattribs={"char_height": 2.5, "insert": (64, 77)})
    msp.add_leader([(49.6, 71.6), (62, 75), (64, 75)])
    dim(msp, (0, -8), (0, 0), (60, 0), layer="0")
    dim(msp, (-8, 0), (0, 0), (0, 20), angle=90, layer="0")
    dim(msp, (-8, 40), (0, 40), (0, 80), angle=90, layer="0")
    msp.add_text("THIRD ANGLE PROJECTION", height=2.5).set_placement((0, -20))
    return doc


def note_rows_block():
    """A block 60 x 40 x 20, third-angle, its top view showing four 6.6 mm holes in two rows and
    nothing more. Two notes of that size say different things, each on a leader to the right
    hole of its row: "2x Ø6.6 THRU ⌴Ø11 ↧6.8" for the front row, "2x Ø6.6 THRU ⌵Ø12 X 90°" for
    the back. The left hole of each row is its note's by the row. Volume: the block less the
    four holes through, two 11 mm counterbores 6.8 deep and two 90° cones from 12 (2.7 deep)."""
    doc, msp = setup()
    box_lines(msp, 0, 0, 60, 20)                      # front
    box_lines(msp, 0, 40, 60, 80)                     # top, above it
    for x, y in [(12, 50), (48, 50), (12, 70), (48, 70)]:
        msp.add_circle((x, y), 3.3)
    msp.add_mtext("2x %%c6.6 THRU\\P\\U+2334%%c11 \\U+21A76.8", dxfattribs={"char_height": 2.5, "insert": (64, 47)})
    msp.add_leader([(50.0, 48.0), (62, 45), (64, 45)])
    msp.add_mtext("2x %%c6.6 THRU\\P\\U+2335%%c12 X 90%%d", dxfattribs={"char_height": 2.5, "insert": (64, 77)})
    msp.add_leader([(50.0, 72.0), (62, 75), (64, 75)])
    dim(msp, (0, -8), (0, 0), (60, 0), layer="0")
    dim(msp, (-8, 0), (0, 0), (0, 20), angle=90, layer="0")
    dim(msp, (-8, 40), (0, 40), (0, 80), angle=90, layer="0")
    msp.add_text("THIRD ANGLE PROJECTION", height=2.5).set_placement((0, -20))
    return doc


def fraction_block():
    """A block in inches dimensioned in fractions, as many American shop drawings are: 2 x 1-1/2
    x 3/4, third-angle, front and top views, the dimensions' texts typed "2", "1-1/2" and "3/4".
    One 3/8 hole, drawn as a circle in the top view and nowhere else, its note on a leader
    "Ø3/8 ↧1/2": half an inch deep. Volume: the block less the hole, in cubic inches."""
    doc, msp = setup(units=1, metric=0)
    box_lines(msp, 0, 0, 2, 0.75)                     # front
    box_lines(msp, 0, 1.5, 2, 3.0)                    # top, above it
    msp.add_circle((1, 2.25), 0.1875)
    msp.add_mtext("%%c3/8 \\U+21A71/2", dxfattribs={"char_height": 0.12, "insert": (2.3, 3.4)})
    msp.add_leader([(1.1, 2.35), (2.2, 3.3), (2.3, 3.3)])
    dim(msp, (0, -0.4), (0, 0), (2, 0), text="2", layer="0")
    dim(msp, (-0.4, 1.5), (0, 1.5), (0, 3.0), angle=90, text="1-1/2", layer="0")
    dim(msp, (-0.4, 0), (0, 0), (0, 0.75), angle=90, text="3/4", layer="0")
    msp.add_text("THIRD ANGLE PROJECTION", height=0.12).set_placement((0, -0.8))
    return doc


def bushed_block():
    """An assembly drawing, as a textbook's is: a steel block 50 x 30 x 20 with a brass bushing
    pressed into it, in front and top views, the parts named with their materials beside them
    ("BLOCK - STEEL", "BUSHING - BRASS"). Read as one part, the solid is the block with the
    bushing's outside (16) cut through it; the report says the drawing is of several parts.
    Volume: 50 x 30 x 20 less a 16 mm hole 20 long."""
    doc, msp = setup()
    box_lines(msp, 0, 0, 50, 20)                      # front
    for x in (19, 31):
        line(msp, (x, 0), (x, 20), linetype="HIDDEN")
    for x in (17, 33):
        line(msp, (x, 0), (x, 20), linetype="HIDDEN")
    box_lines(msp, 0, 40, 50, 70)                     # top
    msp.add_circle((25, 55), 6)
    msp.add_circle((25, 55), 8)
    msp.add_text("BLOCK - STEEL", height=3).set_placement((60, 60))
    msp.add_text("BUSHING - BRASS", height=3).set_placement((60, 54))
    msp.add_text("THIRD ANGLE PROJECTION", height=2.5).set_placement((0, -12))
    dim(msp, (0, -6), (0, 0), (50, 0), layer="0")
    return doc


def stepped_shaft():
    """A shaft turned in three steps, as a lathe drawing has it: its side view the stepped
    outline (30 across for 20, 40 across for 30, 20 across for 25) with the steps' edges drawn
    across it, and its end view three circles, one centre line through both views. The middle
    step is the largest, so both ends' steps are round bosses, the smaller one inside the
    other's circle. Volume: pi (15^2 20 + 20^2 30 + 10^2 25)."""
    doc, msp = setup(layers=[("CENTRE", "CENTER", 1)])
    outline = [(10, 35), (30, 35), (30, 30), (60, 30), (60, 40), (85, 40),
               (85, 60), (60, 60), (60, 70), (30, 70), (30, 65), (10, 65)]
    for a, b in zip(outline, outline[1:] + outline[:1]):
        line(msp, a, b)
    line(msp, (30, 35), (30, 65)); line(msp, (60, 40), (60, 60))
    for r in (20, 15, 10):
        msp.add_circle((130, 50), r)
    line(msp, (5, 50), (150, 50), layer="CENTRE")
    line(msp, (130, 27), (130, 73), layer="CENTRE")
    return doc


def turned_pin():
    """A pin turned 20 across and 50 long, as a lathe drawing has it: one end chamfered 2 x 45,
    the other rounded R2, each drawn in the side view with a line across where the chamfer or
    round starts; the end view two circles, the pin's 20 and its ends' 16 (where the chamfer
    and the round meet the end faces). The 16 is no hole: nothing in the side view runs along
    the pin at its width. Volume: pi 10^2 50 less the chamfer's and the round's rings."""
    doc, msp = setup(layers=[("CENTRE", "CENTER", 1)])
    line(msp, (22, 40), (68, 40)); line(msp, (68, 40), (70, 42)); line(msp, (70, 42), (70, 58))
    line(msp, (70, 58), (68, 60)); line(msp, (68, 60), (22, 60)); line(msp, (20, 58), (20, 42))
    msp.add_arc((22, 42), 2, 180, 270); msp.add_arc((22, 58), 2, 90, 180)
    line(msp, (68, 40), (68, 60)); line(msp, (22, 40), (22, 60))
    msp.add_circle((110, 50), 10); msp.add_circle((110, 50), 8)
    line(msp, (15, 50), (125, 50), layer="CENTRE")
    line(msp, (110, 37), (110, 63), layer="CENTRE")
    return doc


def turned_shaft():
    """A shaft turned in three steps drawn in one view alone, as a lathe drawing often is: its
    side view, a centre line through it, the steps' lengths and their diameters ("Ø") measured
    across the centre line. The small end is chamfered 1 x 45, a line drawn across where the
    chamfer starts. Volume: pi (15^2 20 + 20^2 30 + 10^2 25) less the chamfer's ring."""
    doc, msp = setup(layers=[("CENTRE", "CENTER", 1)])
    outline = [(10, 35), (30, 35), (30, 30), (60, 30), (60, 40), (84, 40), (85, 41),
               (85, 59), (84, 60), (60, 60), (60, 70), (30, 70), (30, 65), (10, 65)]
    for a, b in zip(outline, outline[1:] + outline[:1]):
        line(msp, a, b)
    line(msp, (30, 35), (30, 65)); line(msp, (60, 40), (60, 60)); line(msp, (84, 40), (84, 60))
    line(msp, (5, 50), (90, 50), layer="CENTRE")
    dim(msp, (10, 20), (10, 35), (30, 30), layer="0")
    dim(msp, (30, 20), (30, 30), (60, 30), layer="0")
    dim(msp, (10, 14), (10, 35), (85, 41), layer="0")
    dim(msp, (4, 35), (10, 35), (10, 65), angle=90, text="%%c<>", layer="0")
    dim(msp, (45, 30), (45, 30), (45, 70), angle=90, text="%%c<>", layer="0")
    dim(msp, (95, 40), (84, 40), (84, 60), angle=90, text="%%c<>", layer="0")
    return doc


def end_chamfer_shaft():
    """A shaft turned in two steps drawn in one view alone, 30 across for 40 and 20 across for
    30, its ends drawn sharp with the note "1 X 45° BOTH ENDS": each end's outer edge is
    chamfered 1. Volume: pi (15^2 40 + 10^2 30) less each chamfer's ring, the triangle 1 x 1
    turned at its centroid's radius: 2 pi (r - 1/3) / 2 for r = 15 and 10."""
    doc, msp = setup(layers=[("CENTRE", "CENTER", 1)])
    outline = [(10, 35), (50, 35), (50, 40), (80, 40), (80, 60), (50, 60), (50, 65), (10, 65)]
    for a, b in zip(outline, outline[1:] + outline[:1]):
        line(msp, a, b)
    line(msp, (50, 40), (50, 60))
    line(msp, (5, 50), (85, 50), layer="CENTRE")
    dim(msp, (10, 20), (10, 35), (50, 35), layer="0")
    dim(msp, (10, 14), (10, 35), (80, 40), layer="0")
    dim(msp, (4, 35), (10, 35), (10, 65), angle=90, text="%%c<>", layer="0")
    dim(msp, (90, 40), (80, 40), (80, 60), angle=90, text="%%c<>", layer="0")
    msp.add_text("1 X 45%%d BOTH ENDS", dxfattribs={"height": 2.5, "insert": (10, 80)})
    return doc


def end_round_pin():
    """A pin turned 20 across and 50 long drawn in one view, its ends drawn sharp with the note
    "R2 BOTH ENDS": each end's outer edge is rounded R2. Volume: pi 10^2 50 less each round's
    ring, its cross-section (1 - pi/4) 2^2 turned at its centroid's radius, 10 less
    2 (10 - 3 pi) / (3 (4 - pi)) from the corner."""
    doc, msp = setup(layers=[("CENTRE", "CENTER", 1)])
    box_lines(msp, 10, 40, 60, 60)
    line(msp, (5, 50), (65, 50), layer="CENTRE")
    dim(msp, (10, 30), (10, 40), (60, 40), layer="0")
    dim(msp, (70, 40), (60, 40), (60, 60), angle=90, text="%%c<>", layer="0")
    msp.add_text("R2 BOTH ENDS", dxfattribs={"height": 2.5, "insert": (10, 70)})
    return doc


def short_note_gear(texts=("Z=24", "M=1.5")):
    """A spur gear whose note is written short, as many gear drawings have it: "Z=24" and
    "M=1.5" (24 teeth, module 1.5) beside its face, drawn as its tip circle (39 across) with its
    pitch circle (36) as a centre line and an 8 bore, and its side view 10 wide. Made with its
    24 teeth, the same as with "MODULE 1.5 / 24 TEETH"."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1), ("HIDDEN", "HIDDEN", 2)])
    c = (40, 40)
    msp.add_circle(c, 19.5, dxfattribs={"layer": "OBJECT"})
    msp.add_circle(c, 18, dxfattribs={"layer": "CENTRE"})
    msp.add_circle(c, 4, dxfattribs={"layer": "OBJECT"})
    line(msp, (16, 40), (64, 40), layer="CENTRE")
    line(msp, (40, 16), (40, 64), layer="CENTRE")
    box_lines(msp, 90, 20.5, 100, 59.5, "OBJECT")
    line(msp, (90, 36), (100, 36), layer="HIDDEN")
    line(msp, (90, 44), (100, 44), layer="HIDDEN")
    line(msp, (85, 40), (105, 40), layer="CENTRE")
    dim(msp, (90, 12), (90, 20.5), (100, 20.5), layer="0")
    diameter(msp, c, 4, angle=225)
    for k, t in enumerate(texts):
        msp.add_text(t, dxfattribs={"height": 3.0, "insert": (0, 90 - 5 * k)})
    msp.add_text("THIRD ANGLE PROJECTION", dxfattribs={"height": 2.5, "insert": (0, 0)})
    return doc


def turned_bush():
    """A bush turned in two steps, drawn in one view alone with its blind bore in hidden lines:
    30 across for 40, 20 across for 30, the bore 8 across and 30 deep from the wide end, its
    diameter and depth dimensioned on the hidden lines. Volume: pi (15^2 40 + 10^2 30) less
    the bore, pi 4^2 30."""
    doc, msp = setup(layers=[("CENTRE", "CENTER", 1), ("HIDDEN", "HIDDEN", 2)])
    outline = [(10, 35), (50, 35), (50, 40), (80, 40), (80, 60), (50, 60), (50, 65), (10, 65)]
    for a, b in zip(outline, outline[1:] + outline[:1]):
        line(msp, a, b)
    line(msp, (50, 40), (50, 60))
    for a, b in [((10, 46), (40, 46)), ((10, 54), (40, 54)), ((40, 46), (40, 54))]:
        line(msp, a, b, layer="HIDDEN")
    line(msp, (5, 50), (85, 50), layer="CENTRE")
    dim(msp, (10, 25), (10, 35), (50, 35), layer="0")
    dim(msp, (10, 20), (10, 35), (80, 40), layer="0")
    dim(msp, (10, 75), (10, 54), (40, 54), layer="0")
    dim(msp, (4, 35), (10, 35), (10, 65), angle=90, text="%%c<>", layer="0")
    dim(msp, (25, 46), (25, 46), (25, 54), angle=90, text="%%c<>", layer="0")
    dim(msp, (90, 40), (80, 40), (80, 60), angle=90, text="%%c<>", layer="0")
    return doc


def cross_pin():
    """A pin 20 across and 60 long drawn in one view alone, with a 4 mm cross hole 50 from its
    left end (dimensioned to its centre), seen side-on as a circle on the centre line: the pin
    is turned and the hole cut through it side to side, its place and size following the
    dimensions. Volume: pi 10^2 60 less the two cylinders' common part,
    8 * integral from 0 to 2 of sqrt(4 - x^2) sqrt(100 - x^2) dx."""
    doc, msp = setup(layers=[("CENTRE", "CENTER", 1)])
    outline = [(10, 40), (70, 40), (70, 60), (10, 60)]
    for a, b in zip(outline, outline[1:] + outline[:1]):
        line(msp, a, b)
    msp.add_circle((60, 50), 2)
    line(msp, (5, 50), (75, 50), layer="CENTRE")
    line(msp, (60, 45), (60, 55), layer="CENTRE")
    dim(msp, (10, 30), (10, 40), (70, 40), layer="0")
    dim(msp, (10, 34), (10, 40), (60, 50), layer="0")
    dim(msp, (4, 40), (10, 40), (10, 60), angle=90, text="%%c<>", layer="0")
    diameter(msp, (60, 50), 2, angle=45)
    return doc


def turned_section_bush():
    """A bush 30 across and 40 long with a 10 bore, drawn in one view alone as a full section:
    its walls hatched in plain lines on the part's layer, the bore's edges drawn, the centre
    line through it, its diameters measured across it. Turned, the bore left out. Volume:
    pi (15^2 - 5^2) 40."""
    doc, msp = setup(layers=[("CENTRE", "CENTER", 1)])
    box_lines(msp, 20, 35, 60, 65)
    line(msp, (20, 45), (60, 45)); line(msp, (20, 55), (60, 55))
    hatch_rect(msp, 20, 35, 60, 45, pitch=1.5, layer="0")
    hatch_rect(msp, 20, 55, 60, 65, pitch=1.5, layer="0")
    line(msp, (15, 50), (65, 50), layer="CENTRE")
    dim(msp, (20, 25), (20, 35), (60, 35), layer="0")
    dim(msp, (12, 35), (20, 35), (20, 65), angle=90, text="%%c<>", layer="0")
    dim(msp, (70, 45), (60, 45), (60, 55), angle=90, text="%%c<>", layer="0")
    return doc


def disc_face():
    """A washer's face drawn alone, 60 across with a 20 hole, centre lines through it and its
    diameters ("Ø") measured across the level one, but no thickness: symmetrical about a
    centre line with a diameter across it, as a turned part's side view is, but with no
    straight sides along it, so it is not turned (that would make a ball). The report asks for
    a thickness."""
    doc, msp = setup(layers=[("CENTRE", "CENTER", 1)])
    msp.add_circle((50, 50), 30)
    msp.add_circle((50, 50), 10)
    line(msp, (15, 50), (85, 50), layer="CENTRE")
    line(msp, (50, 15), (50, 85), layer="CENTRE")
    dim(msp, (10, 10), (20, 50), (80, 50), text="%%c<>", layer="0")
    dim(msp, (90, 40), (50, 40), (50, 60), angle=90, text="%%c<>", layer="0")
    return doc


def threaded_shaft():
    """A shaft drawn in one view alone, as a lathe drawing has it: 30 across for 25, then 20
    across for 35, its small end chamfered 1 x 45 and threaded, the note "M20" on a leader to
    that step's edge. Turned, the thread marked on the 20 step as a cosmetic thread. Volume:
    pi (15^2 25 + 10^2 35) less the chamfer's ring."""
    doc, msp = setup(layers=[("CENTRE", "CENTER", 1)])
    outline = [(10, 35), (35, 35), (35, 40), (69, 40), (70, 41), (70, 59), (69, 60), (35, 60),
               (35, 65), (10, 65)]
    for a, b in zip(outline, outline[1:] + outline[:1]):
        line(msp, a, b)
    line(msp, (35, 40), (35, 60)); line(msp, (69, 40), (69, 60))
    line(msp, (5, 50), (75, 50), layer="CENTRE")
    dim(msp, (10, 25), (10, 35), (35, 35), layer="0")
    dim(msp, (10, 19), (10, 35), (70, 41), layer="0")
    dim(msp, (4, 35), (10, 35), (10, 65), angle=90, text="%%c<>", layer="0")
    msp.add_mtext("M20", dxfattribs={"char_height": 2.5, "insert": (62, 76)})
    msp.add_leader([(55, 60), (60, 73), (62, 73)])
    return doc


def pocket_note_block():
    """A block 60 x 40 x 20, third-angle, drawn simply: its top view shows a pocket 30 x 16 with
    R4 corners, its front view no hidden lines for it. The note "6 DEEP" on a leader into the
    pocket says how deep it goes (without it the pocket is left uncut). Volume: the block less
    the pocket, (30 x 16 - (4 - pi) 4^2) x 6."""
    doc, msp = setup()
    box_lines(msp, 0, 0, 60, 20)                      # front
    box_lines(msp, 0, 40, 60, 80)                     # top, above it
    rounded_lines(msp, 15, 52, 45, 68, 4)
    msp.add_mtext("6 DEEP", dxfattribs={"char_height": 2.5, "insert": (66, 92)})
    msp.add_leader([(38, 63), (62, 91), (65, 91)])
    dim(msp, (0, -8), (0, 0), (60, 0), layer="0")
    dim(msp, (-8, 0), (0, 0), (0, 20), angle=90, layer="0")
    dim(msp, (-8, 40), (0, 40), (0, 80), angle=90, layer="0")
    msp.add_text("THIRD ANGLE PROJECTION", height=2.5).set_placement((0, -20))
    return doc


def plain_layers_bush():
    """The turned bush (two steps, its blind bore in hidden lines) as a simple CAD program
    exports it: its centre line on a layer named "CENTER" and its bore on one named "HIDDEN",
    both layers left with the continuous linetype. The layers' names say what the lines are, so
    it is turned and bored as the bush with proper linetypes is. Volume: pi (15^2 40 +
    10^2 30) less the bore, pi 4^2 30."""
    doc = turned_bush()
    for name in ("CENTRE", "HIDDEN"):
        if name in doc.layers:
            doc.layers.remove(name)
    doc.layers.add("CENTER", linetype="CONTINUOUS", color=1)
    doc.layers.add("HIDDEN", linetype="CONTINUOUS", color=2)
    for e in doc.modelspace():
        if e.dxf.layer == "CENTRE":
            e.dxf.layer = "CENTER"
    return doc


def flat_bracket():
    """A sheet metal bracket drawn as its flat pattern, as a laser cutting drawing has it: a
    100 x 60 blank with two 8 mm holes, its bend lines drawn as centre lines across it 20 from
    each end, and on them the notes "UP 90° R2" and "DOWN 90° R2"; "THK 2" gives the sheet. It is
    made as sheet metal and folded along both bends (a Z bracket); its flat pattern is the
    drawing's blank."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1)])
    box_lines(msp, 0, 0, 100, 60, "OBJECT")
    for x in (40, 60):
        msp.add_circle((x, 30), 4, dxfattribs={"layer": "OBJECT"})
    line(msp, (20, 0), (20, 60), layer="CENTRE")
    line(msp, (80, 0), (80, 60), layer="CENTRE")
    msp.add_text("UP 90%%d R2", dxfattribs={"height": 2.5, "insert": (21, 62), "rotation": 0})
    msp.add_text("DOWN 90%%d R2", dxfattribs={"height": 2.5, "insert": (81, 62), "rotation": 0})
    dim(msp, (0, -12), (0, 0), (100, 0))
    dim(msp, (0, -6), (0, 0), (20, 0))
    dim(msp, (80, -6), (80, 0), (100, 0))
    dim(msp, (-12, 0), (0, 0), (0, 60), angle=90)
    msp.add_text("THK 2", dxfattribs={"height": 3.5, "insert": (0, 80)})
    return doc


def radius_sign_bracket():
    """A sheet metal bracket drawn as its flat pattern with its bend radii written with a sign,
    as some CAD programs export them: a 100 x 60 blank, 3 thick, two 8 mm holes, bend lines
    across it 20 from each end noted "BEND UP 90° R=4" and "BEND DOWN 90° IR=4". Both are
    folded with the 4 inside radius they give, not the sheet's default."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1)])
    box_lines(msp, 0, 0, 100, 60, "OBJECT")
    for x in (40, 60):
        msp.add_circle((x, 30), 4, dxfattribs={"layer": "OBJECT"})
    line(msp, (20, 0), (20, 60), layer="CENTRE")
    line(msp, (80, 0), (80, 60), layer="CENTRE")
    msp.add_text("BEND UP 90%%d R=4", dxfattribs={"height": 2.5, "insert": (21, 62)})
    msp.add_text("BEND DOWN 90%%d IR=4", dxfattribs={"height": 2.5, "insert": (81, 62)})
    dim(msp, (0, -12), (0, 0), (100, 0))
    dim(msp, (-12, 0), (0, 0), (0, 60), angle=90)
    msp.add_text("THK 3", dxfattribs={"height": 3.5, "insert": (0, 80)})
    return doc


def corner_note_bracket(note=True):
    """A sheet metal bracket drawn as its flat pattern, 100 x 60 x 2 with two 8 mm holes and one
    bend line 25 from an end noted "UP 90° R2", its corners drawn sharp with "ALL CORNERS R5".
    All four corners of the blank are rounded, the flange's too (rounded while the sheet is
    unfolded, then folded back up): its volume is the sharp part's less four corners'
    (1 - pi/4) 5^2 x 2."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1)])
    box_lines(msp, 0, 0, 100, 60, "OBJECT")
    for x in (50, 75):
        msp.add_circle((x, 30), 4, dxfattribs={"layer": "OBJECT"})
    line(msp, (25, 0), (25, 60), layer="CENTRE")
    msp.add_text("UP 90%%d R2", dxfattribs={"height": 2.5, "insert": (26, 62)})
    dim(msp, (0, -12), (0, 0), (100, 0))
    dim(msp, (0, -6), (0, 0), (25, 0))
    dim(msp, (-12, 0), (0, 0), (0, 60), angle=90)
    msp.add_text("THK 2", dxfattribs={"height": 3.5, "insert": (0, 80)})
    if note:
        msp.add_text("ALL CORNERS R5", dxfattribs={"height": 3.5, "insert": (0, 74)})
    return doc


def countersunk_bracket():
    """A sheet metal bracket drawn as its flat pattern, 100 x 60 x 3 with two 6.6 mm holes for
    countersunk screws and the note "2x Ø6.6 THRU ⌵Ø10 X 90°" on a leader to one, one bend line
    25 from an end noted "UP 90° R3". Both holes are countersunk (made while the sheet is
    unfolded, then folded back up): the volume is the plain part's less two cones from 10 down
    to 6.6, 1.7 deep."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1)])
    box_lines(msp, 0, 0, 100, 60, "OBJECT")
    for x in (50, 75):
        msp.add_circle((x, 30), 3.3, dxfattribs={"layer": "OBJECT"})
    line(msp, (25, 0), (25, 60), layer="CENTRE")
    msp.add_text("UP 90%%d R3", dxfattribs={"height": 2.5, "insert": (26, 62)})
    msp.add_mtext("2x %%c6.6 THRU \\U+2335%%c10 X 90%%d", dxfattribs={"char_height": 2.5, "insert": (80, 50)})
    msp.add_leader([(77.3, 32.3), (78, 49), (80, 49)])
    dim(msp, (0, -12), (0, 0), (100, 0))
    dim(msp, (0, -6), (0, 0), (25, 0))
    dim(msp, (-12, 0), (0, 0), (0, 60), angle=90)
    msp.add_text("THK 3", dxfattribs={"height": 3.5, "insert": (0, 80)})
    return doc


def tapped_bracket():
    """A sheet metal bracket drawn as its flat pattern, 100 x 60 x 3, one bend line 25 from an end
    noted "UP 90° R3", with four holes drawn at their 5 mm tap drill, two on the panel and two on
    the flange (10 from its end), and "4x M6 TAP THRU" on a leader to one. All four are marked as
    M6 threads (marked while the sheet is unfolded, then folded back up: the flange's holes move as
    it folds), the holes cut at their drawn size."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1)])
    box_lines(msp, 0, 0, 100, 60, "OBJECT")
    for x in (50, 75):
        msp.add_circle((x, 30), 2.5, dxfattribs={"layer": "OBJECT"})
    for y in (15, 45):
        msp.add_circle((10, y), 2.5, dxfattribs={"layer": "OBJECT"})
    line(msp, (25, 0), (25, 60), layer="CENTRE")
    msp.add_text("UP 90%%d R3", dxfattribs={"height": 2.5, "insert": (26, 62)})
    msp.add_mtext("4x M6 TAP THRU", dxfattribs={"char_height": 2.5, "insert": (80, 50)})
    msp.add_leader([(76.8, 31.8), (78, 49), (80, 49)])
    dim(msp, (0, -12), (0, 0), (100, 0))
    dim(msp, (0, -6), (0, 0), (25, 0))
    dim(msp, (-12, 0), (0, 0), (0, 60), angle=90)
    msp.add_text("THK 3", dxfattribs={"height": 3.5, "insert": (0, 80)})
    return doc


def pcd_bracket():
    """A sheet metal mounting plate drawn as its flat pattern, 120 x 100 x 2: a 40 bore, one 6
    mm hole drawn on its pitch circle with "6x Ø6 THRU EQ SP ON 60 PCD", and a bend line 20 from
    one end noted "UP 90° R2". All six holes are cut round the bore's centre (each copy's circle
    on the sheet's sketch), then the flange folded: the volume is the part with one hole less five
    more, pi 3^2 x 2 each."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1)])
    box_lines(msp, 0, 0, 120, 100, "OBJECT")
    msp.add_circle((50, 50), 20, dxfattribs={"layer": "OBJECT"})
    msp.add_circle((80, 50), 3, dxfattribs={"layer": "OBJECT"})
    msp.add_circle((50, 50), 30, dxfattribs={"layer": "CENTRE"})
    line(msp, (100, 0), (100, 100), layer="CENTRE")
    msp.add_text("UP 90%%d R2", dxfattribs={"height": 2.5, "insert": (101, 102)})
    msp.add_mtext("6x %%c6 THRU EQ SP ON 60 PCD", dxfattribs={"char_height": 2.5, "insert": (86, 74)})
    msp.add_leader([(82.0, 52.0), (85, 73), (86, 73)])
    dim(msp, (0, -12), (0, 0), (120, 0))
    dim(msp, (0, -6), (0, 0), (100, 0))
    dim(msp, (-12, 0), (0, 0), (0, 100), angle=90)
    msp.add_text("THK 2", dxfattribs={"height": 3.5, "insert": (0, 115)})
    return doc


def flat_channel():
    """A sheet metal channel drawn as its flat pattern: a 120 x 80 blank with four 5 mm holes,
    two bend lines as centre lines 20 in from each long side, no note on either, and in the
    notes "ALL BENDS UP 90° R1.5" and "THK 1.5". Each bend takes the note for all bends: it is
    folded into a U channel, its flat pattern the drawing's blank."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1)])
    box_lines(msp, 0, 0, 120, 80, "OBJECT")
    for x in (20, 100):
        for y in (30, 50):
            msp.add_circle((x, y), 2.5, dxfattribs={"layer": "OBJECT"})
    line(msp, (0, 20), (120, 20), layer="CENTRE")
    line(msp, (0, 60), (120, 60), layer="CENTRE")
    dim(msp, (0, -12), (0, 0), (120, 0))
    dim(msp, (-12, 0), (0, 0), (0, 80), angle=90)
    dim(msp, (-6, 0), (0, 0), (0, 20), angle=90)
    dim(msp, (-6, 60), (0, 60), (0, 80), angle=90)
    msp.add_text("ALL BENDS UP 90%%d R1.5", dxfattribs={"height": 3.0, "insert": (0, 100)})
    msp.add_text("THK 1.5", dxfattribs={"height": 3.0, "insert": (0, 94)})
    return doc


def pcd_flange():
    """A round flange drawn in one view, as flange drawings save drawing every bolt hole: 100
    across with a 30 bore, its pitch circle drawn as a centre line 70 across, and only one of its
    bolt holes drawn, the note "6x Ø8 EQ SP ON 70 PCD" on a leader to it; "THK 10". The bolt
    hole is cut and patterned six times round the pitch circle's centre. Volume:
    pi (50^2 - 15^2 - 6 x 4^2) x 10."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1)])
    c = (60, 60)
    msp.add_circle(c, 50, dxfattribs={"layer": "OBJECT"})
    msp.add_circle(c, 15, dxfattribs={"layer": "OBJECT"})
    msp.add_circle(c, 35, dxfattribs={"layer": "CENTRE"})
    msp.add_circle((95, 60), 4, dxfattribs={"layer": "OBJECT"})
    line(msp, (5, 60), (115, 60), layer="CENTRE")
    line(msp, (60, 5), (60, 115), layer="CENTRE")
    msp.add_mtext("6x %%c8 EQ SP ON 70 PCD", dxfattribs={"char_height": 2.5, "insert": (112, 92)})
    msp.add_leader([(97, 63), (110, 91), (112, 91)])
    diameter(msp, c, 50, angle=135)
    diameter(msp, c, 15, angle=225)
    msp.add_text("THK 10", dxfattribs={"height": 3.5, "insert": (0, 125)})
    return doc


def pcd_tapped_flange():
    """The round flange with tapped bolt holes: one drawn at its 6.8 tap drill, the note "6x M8
    EQ SP ON 70 PCD" on a leader to it. The hole is patterned six times round the pitch circle
    and each of the six is marked as an M8 cosmetic thread. Volume:
    pi (50^2 - 15^2 - 6 x 3.4^2) x 10."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1)])
    c = (60, 60)
    msp.add_circle(c, 50, dxfattribs={"layer": "OBJECT"})
    msp.add_circle(c, 15, dxfattribs={"layer": "OBJECT"})
    msp.add_circle(c, 35, dxfattribs={"layer": "CENTRE"})
    msp.add_circle((95, 60), 3.4, dxfattribs={"layer": "OBJECT"})
    line(msp, (5, 60), (115, 60), layer="CENTRE")
    line(msp, (60, 5), (60, 115), layer="CENTRE")
    msp.add_mtext("6x M8 EQ SP ON 70 PCD", dxfattribs={"char_height": 2.5, "insert": (112, 92)})
    msp.add_leader([(96.5, 62.5), (110, 91), (112, 91)])
    diameter(msp, c, 50, angle=135)
    diameter(msp, c, 15, angle=225)
    msp.add_text("THK 10", dxfattribs={"height": 3.5, "insert": (0, 125)})
    return doc


def pcd_counterbored_flange():
    """The round flange with counterbored bolt holes, one drawn as its two circles (6.6 and 11),
    the note "6x Ø6.6 THRU ⌴Ø11 ↧6.8 EQ SP ON 70 PCD" on a leader to it. The hole and its
    counterbore are both patterned six times round the pitch circle. Volume:
    pi (50^2 - 15^2) x 10 less six holes, each pi 3.3^2 x 10 and its counterbore
    pi (5.5^2 - 3.3^2) x 6.8."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1)])
    c = (60, 60)
    msp.add_circle(c, 50, dxfattribs={"layer": "OBJECT"})
    msp.add_circle(c, 15, dxfattribs={"layer": "OBJECT"})
    msp.add_circle(c, 35, dxfattribs={"layer": "CENTRE"})
    msp.add_circle((95, 60), 3.3, dxfattribs={"layer": "OBJECT"})
    msp.add_circle((95, 60), 5.5, dxfattribs={"layer": "OBJECT"})
    line(msp, (5, 60), (115, 60), layer="CENTRE")
    line(msp, (60, 5), (60, 115), layer="CENTRE")
    msp.add_mtext("6x %%c6.6 THRU \\U+2334%%c11 \\U+21A76.8 EQ SP ON 70 PCD", dxfattribs={"char_height": 2.5, "insert": (112, 92)})
    msp.add_leader([(96.5, 62.5), (110, 91), (112, 91)])
    diameter(msp, c, 50, angle=135)
    diameter(msp, c, 15, angle=225)
    msp.add_text("THK 10", dxfattribs={"height": 3.5, "insert": (0, 125)})
    return doc


def pcd_countersunk_flange():
    """The round flange with countersunk bolt holes, one drawn as its two circles (6.6 and 12),
    the note "6x Ø6.6 THRU ⌵Ø12 X 90° EQ SP ON 70 PCD" on a leader to it. The hole and its
    countersink are both patterned six times round the pitch circle. Volume:
    pi (50^2 - 15^2) x 10 less six holes, each pi 3.3^2 x 10 and its cone from 12 down to 6.6
    (2.7 deep) less the hole's part of it."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1)])
    c = (60, 60)
    msp.add_circle(c, 50, dxfattribs={"layer": "OBJECT"})
    msp.add_circle(c, 15, dxfattribs={"layer": "OBJECT"})
    msp.add_circle(c, 35, dxfattribs={"layer": "CENTRE"})
    msp.add_circle((95, 60), 3.3, dxfattribs={"layer": "OBJECT"})
    msp.add_circle((95, 60), 6, dxfattribs={"layer": "OBJECT"})
    line(msp, (5, 60), (115, 60), layer="CENTRE")
    line(msp, (60, 5), (60, 115), layer="CENTRE")
    msp.add_mtext("6x %%c6.6 THRU \\U+2335%%c12 X 90%%d EQ SP ON 70 PCD", dxfattribs={"char_height": 2.5, "insert": (112, 92)})
    msp.add_leader([(96.5, 62.5), (110, 91), (112, 91)])
    diameter(msp, c, 50, angle=135)
    diameter(msp, c, 15, angle=225)
    msp.add_text("THK 10", dxfattribs={"height": 3.5, "insert": (0, 125)})
    return doc


def off_count_plate():
    """A plate drawn in one view the British way: 80 x 50 with four 6 mm holes, one diameter
    dimension on a hole reading "4 OFF Ø6" (the count in words before the size) and "THK 5".
    The dimension is the holes' 6, not 4. Volume: (80 x 50 - 4 pi 3^2) x 5."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    box_lines(msp, 0, 0, 80, 50, "OBJECT")
    for x in (10, 70):
        for y in (10, 40):
            msp.add_circle((x, y), 3, dxfattribs={"layer": "OBJECT"})
    diameter(msp, (70, 40), 3, angle=45, text="4 OFF %%c6")
    dim(msp, (0, -12), (0, 0), (80, 0))
    dim(msp, (-12, 0), (0, 0), (0, 50), angle=90)
    msp.add_text("THK 5", dxfattribs={"height": 3.5, "insert": (0, 70)})
    return doc


def etched_plate():
    """A laser-cut plate as its cutting file has it: 100 x 60 with two 8 mm holes and "THK 3",
    its part number's box (40 x 12) and a bend mark circle (4 across) on a layer named ETCH,
    marked on the part, not cut through it. Volume: (100 x 60 - 2 pi 4^2) x 3."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("ETCH", "CONTINUOUS", 3)])
    box_lines(msp, 0, 0, 100, 60, "OBJECT")
    for x in (15, 85):
        msp.add_circle((x, 30), 4, dxfattribs={"layer": "OBJECT"})
    box_lines(msp, 30, 40, 70, 52, "ETCH")
    msp.add_circle((50, 15), 2, dxfattribs={"layer": "ETCH"})
    dim(msp, (0, -12), (0, 0), (100, 0))
    dim(msp, (-12, 0), (0, 0), (0, 60), angle=90)
    msp.add_text("THK 3", dxfattribs={"height": 3.5, "insert": (0, 80)})
    return doc


def gauge_bracket():
    """A sheet metal bracket drawn as its flat pattern, its sheet given as a gauge, as American
    drawings often do: a 100 x 60 blank with two 8 mm holes, one bend line across it 25 from an
    end noted "UP 90° R2", and "MATERIAL: 16 GA ALUMINUM" (16 gauge aluminium, Brown & Sharpe:
    0.0508 in, 1.29032 mm). Folded along the bend; its volume is the blank's area less the
    holes' times the thickness."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1)])
    box_lines(msp, 0, 0, 100, 60, "OBJECT")
    for x in (50, 75):
        msp.add_circle((x, 30), 4, dxfattribs={"layer": "OBJECT"})
    line(msp, (25, 0), (25, 60), layer="CENTRE")
    msp.add_text("UP 90%%d R2", dxfattribs={"height": 2.5, "insert": (26, 62)})
    dim(msp, (0, -12), (0, 0), (100, 0))
    dim(msp, (0, -6), (0, 0), (25, 0))
    dim(msp, (-12, 0), (0, 0), (0, 60), angle=90)
    msp.add_text("MATERIAL: 16 GA ALUMINUM", dxfattribs={"height": 3.5, "insert": (0, 80)})
    return doc


def thread_class_plate():
    """A plate 20 thick drawn in one view, 60 x 40, with one hole drawn at its 5 mm tap drill
    and the note "M6x1.0-6H ↧12" on a leader to it: the thread with its tolerance class (6H),
    12 deep. The hole is cut 12 deep, not through, and marked M6x1.0. Volume:
    60 x 40 x 20 less pi 2.5^2 x 12."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    box_lines(msp, 0, 0, 60, 40, "OBJECT")
    msp.add_circle((30, 20), 2.5, dxfattribs={"layer": "OBJECT"})
    msp.add_mtext("M6x1.0-6H \\U+21A712", dxfattribs={"char_height": 2.5, "insert": (48, 34)})
    msp.add_leader([(31.5, 21.5), (46, 33), (48, 33)])
    dim(msp, (0, -12), (0, 0), (60, 0))
    dim(msp, (-12, 0), (0, 0), (0, 40), angle=90)
    msp.add_text("THK 20", dxfattribs={"height": 3.5, "insert": (0, 60)})
    return doc


def cbore_words_plate():
    """A plate 15 thick drawn in one view, 70 x 40, with two counterbored holes drawn as their
    circles (6.6 and 11) and the note "2x Ø6.6 THRU, Ø11 C'BORE 6.8 DEEP", the counterbore's
    size written before its word, on a leader to one. Each 11 circle is cut 6.8 deep, the 6.6
    through. Volume: 70 x 40 x 15 less two holes, pi 3.3^2 x 15, and two counterbores,
    pi (5.5^2 - 3.3^2) x 6.8."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    box_lines(msp, 0, 0, 70, 40, "OBJECT")
    for x in (17, 53):
        msp.add_circle((x, 20), 3.3, dxfattribs={"layer": "OBJECT"})
        msp.add_circle((x, 20), 5.5, dxfattribs={"layer": "OBJECT"})
    msp.add_mtext("2x %%c6.6 THRU, %%c11 C'BORE 6.8 DEEP", dxfattribs={"char_height": 2.5, "insert": (62, 36)})
    msp.add_leader([(55.0, 22.0), (60, 35), (62, 35)])
    dim(msp, (0, -12), (0, 0), (70, 0))
    dim(msp, (-12, 0), (0, 0), (0, 40), angle=90)
    msp.add_text("THK 15", dxfattribs={"height": 3.5, "insert": (0, 60)})
    return doc


def dash_count_plate():
    """A plate drawn in one view the Japanese way: 80 x 50 with two 10 mm holes, one diameter
    dimension reading "2-Ø10" (the count joined to the size by a dash) and "THK 5". The holes are
    10, not 2. Volume: (80 x 50 - 2 pi 5^2) x 5."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    box_lines(msp, 0, 0, 80, 50, "OBJECT")
    for x in (20, 60):
        msp.add_circle((x, 25), 5, dxfattribs={"layer": "OBJECT"})
    diameter(msp, (60, 25), 5, angle=45, text="2-%%c10")
    dim(msp, (0, -12), (0, 0), (80, 0))
    dim(msp, (-12, 0), (0, 0), (0, 50), angle=90)
    msp.add_text("THK 5", dxfattribs={"height": 3.5, "insert": (0, 70)})
    return doc


def exploded_leader_block():
    """A block 20 thick drawn in one view, 60 x 40, with a hole drawn at its 5 mm tap drill and
    the note "M6 x 12 DEEP" whose leader is drawn as plain lines (a slanted line and a landing,
    as programs export an exploded leader), with no LEADER entity. The note is the hole's: it is
    cut 12 deep, not through, and marked M6. Volume: 60 x 40 x 20 less pi 2.5^2 x 12."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("DIM", "CONTINUOUS", 3)])
    box_lines(msp, 0, 0, 60, 40, "OBJECT")
    msp.add_circle((30, 20), 2.5, dxfattribs={"layer": "OBJECT"})
    msp.add_text("M6 x 12 DEEP", dxfattribs={"height": 2.5, "insert": (48, 34)})
    line(msp, (31.5, 21.5), (45, 33), layer="DIM")
    line(msp, (45, 33), (48, 33), layer="DIM")
    dim(msp, (0, -12), (0, 0), (60, 0))
    dim(msp, (-12, 0), (0, 0), (0, 40), angle=90)
    msp.add_text("THK 20", dxfattribs={"height": 3.5, "insert": (0, 60)})
    return doc


def phi_note_block():
    """A block 20 thick drawn in one view the way Chinese drawings write a hole note: 60 x 40
    with four 6 mm holes and "4-φ6 ↧8" on a leader to one (the count joined by a dash, the Greek
    phi for the diameter sign). The holes are 8 deep, not through. Volume:
    60 x 40 x 20 less 4 pi 3^2 x 8."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    box_lines(msp, 0, 0, 60, 40, "OBJECT")
    for x in (12, 48):
        for y in (10, 30):
            msp.add_circle((x, y), 3, dxfattribs={"layer": "OBJECT"})
    msp.add_mtext("4-\\U+03C66 \\U+21A78", dxfattribs={"char_height": 2.5, "insert": (52, 38)})
    msp.add_leader([(50.0, 32.0), (51, 37), (52, 37)])
    dim(msp, (0, -12), (0, 0), (60, 0))
    dim(msp, (-12, 0), (0, 0), (0, 40), angle=90)
    msp.add_text("THK 20", dxfattribs={"height": 3.5, "insert": (0, 60)})
    return doc


def corner_note_plate():
    """A plate drawn in one view with sharp corners, as laser cutting drawings often are: an
    L-shaped outline 100 x 70 (a 40 x 30 notch off one corner) with two 8 mm holes, "THK 5" and
    "ALL CORNERS R5". Every corner of the outline is filleted R5 through the thickness (the
    notch's inside corner too). Volume: (100 x 70 - 40 x 30 - 2 pi 4^2) x 5, less (1 - pi/4)
    5^2 x 5 at each of the five outside corners, plus that at the inside one."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    pts = [(0, 0), (100, 0), (100, 40), (60, 40), (60, 70), (0, 70)]
    for a, b in zip(pts, pts[1:] + pts[:1]):
        line(msp, a, b, layer="OBJECT")
    for x in (20, 80):
        msp.add_circle((x, 20), 4, dxfattribs={"layer": "OBJECT"})
    dim(msp, (0, -12), (0, 0), (100, 0))
    dim(msp, (-12, 0), (0, 0), (0, 70), angle=90)
    msp.add_text("THK 5", dxfattribs={"height": 3.5, "insert": (0, 90)})
    msp.add_text("ALL CORNERS R5", dxfattribs={"height": 3.5, "insert": (0, 84)})
    return doc


def inside_corner_plate():
    """The L-shaped plate of corner_note_plate (100 x 70 with a 40 x 30 notch, two 8 mm holes,
    "THK 5") noted "ALL INSIDE CORNERS R5": only the notch's inside corner is filleted, the five
    outside corners left sharp. Volume: (100 x 70 - 40 x 30 - 2 pi 4^2) x 5 plus (1 - pi/4) 5^2
    x 5 at the inside corner."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    pts = [(0, 0), (100, 0), (100, 40), (60, 40), (60, 70), (0, 70)]
    for a, b in zip(pts, pts[1:] + pts[:1]):
        line(msp, a, b, layer="OBJECT")
    for x in (20, 80):
        msp.add_circle((x, 20), 4, dxfattribs={"layer": "OBJECT"})
    dim(msp, (0, -12), (0, 0), (100, 0))
    dim(msp, (-12, 0), (0, 0), (0, 70), angle=90)
    msp.add_text("THK 5", dxfattribs={"height": 3.5, "insert": (0, 90)})
    msp.add_text("ALL INSIDE CORNERS R5", dxfattribs={"height": 3.5, "insert": (0, 84)})
    return doc


def typ_corner_plate():
    """A plate drawn in one view, 80 x 50 with two 6 mm holes and "THK 3": one corner drawn
    rounded R4 with its radius dimension "R4 TYP", the other three drawn sharp. "TYP" (typical)
    says every corner is the same: all four are filleted R4. Volume: (80 x 50 - 2 pi 3^2) x 3
    less (1 - pi/4) 4^2 x 3 at each corner."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    line(msp, (0, 0), (80, 0), layer="OBJECT")
    line(msp, (80, 0), (80, 46), layer="OBJECT")
    msp.add_arc((76, 46), 4, 0, 90, dxfattribs={"layer": "OBJECT"})
    line(msp, (76, 50), (0, 50), layer="OBJECT")
    line(msp, (0, 50), (0, 0), layer="OBJECT")
    for x in (20, 60):
        msp.add_circle((x, 25), 3, dxfattribs={"layer": "OBJECT"})
    msp.add_radius_dim(center=(76, 46), radius=4, angle=45, override={"dimtxt": 2.5}, text="<> TYP", dxfattribs={"layer": "0"}).render()
    dim(msp, (0, -12), (0, 0), (80, 0))
    dim(msp, (-12, 0), (0, 0), (0, 50), angle=90)
    msp.add_text("THK 3", dxfattribs={"height": 3.5, "insert": (0, 70)})
    return doc


def chamfer_corner_plate():
    """A plate drawn in one view, 90 x 60 with two 6 mm holes and "THK 4", its corners drawn
    sharp with the note "ALL CORNERS 5 X 45°": every corner is chamfered 5 along each edge.
    Volume: (90 x 60 - 2 pi 3^2) x 4 less 5 x 5 / 2 x 4 at each of the four corners."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7)])
    pts = [(0, 0), (90, 0), (90, 60), (0, 60)]
    for a, b in zip(pts, pts[1:] + pts[:1]):
        line(msp, a, b, layer="OBJECT")
    for x in (25, 65):
        msp.add_circle((x, 30), 3, dxfattribs={"layer": "OBJECT"})
    dim(msp, (0, -12), (0, 0), (90, 0))
    dim(msp, (-12, 0), (0, 0), (0, 60), angle=90)
    msp.add_text("THK 4", dxfattribs={"height": 3.5, "insert": (0, 80)})
    msp.add_text("ALL CORNERS 5 X 45%%d", dxfattribs={"height": 3.5, "insert": (0, 74)})
    return doc


def spur_gear():
    """A spur gear drawn the conventional way, third-angle: its face (front view) as its tip
    circle (44 across) with its pitch circle (40) as a centre line and a 10 bore, its side
    (right view) as a 44 x 12 block with the bore in hidden lines, and the note "MODULE 2 /
    20 TEETH / PRESSURE ANGLE 20°". The tip circle is drawn as 20 standard involute teeth, so the
    part is made with its teeth. Volume: the teeth's outline (as gear.rs draws it) less the bore,
    x 12."""
    doc, msp = setup(layers=[("OBJECT", "CONTINUOUS", 7), ("CENTRE", "CENTER", 1), ("HIDDEN", "HIDDEN", 2)])
    c = (40, 40)
    msp.add_circle(c, 22, dxfattribs={"layer": "OBJECT"})
    msp.add_circle(c, 20, dxfattribs={"layer": "CENTRE"})
    msp.add_circle(c, 5, dxfattribs={"layer": "OBJECT"})
    line(msp, (14, 40), (66, 40), layer="CENTRE")
    line(msp, (40, 14), (40, 66), layer="CENTRE")
    box_lines(msp, 90, 18, 102, 62, "OBJECT")
    line(msp, (90, 35), (102, 35), layer="HIDDEN")
    line(msp, (90, 45), (102, 45), layer="HIDDEN")
    line(msp, (85, 40), (107, 40), layer="CENTRE")
    dim(msp, (90, 10), (90, 18), (102, 18), layer="0")
    diameter(msp, c, 5, angle=225)
    msp.add_text("MODULE 2", dxfattribs={"height": 3.0, "insert": (0, 90)})
    msp.add_text("20 TEETH", dxfattribs={"height": 3.0, "insert": (0, 85)})
    msp.add_text("PRESSURE ANGLE 20%%d", dxfattribs={"height": 3.0, "insert": (0, 80)})
    msp.add_text("THIRD ANGLE PROJECTION", dxfattribs={"height": 2.5, "insert": (0, 0)})
    return doc


DRAWINGS = {
    "counterbored-block": counterbored_block,
    "fraction-block": fraction_block,
    "note-only-block": note_only_block,
    "note-rows-block": note_rows_block,
    "multileader-block": multileader_block,
    "countersunk-noted-block": countersunk_noted_block,
    "mounting-bracket": mounting_bracket,
    "flange-plate-inch": flange_plate_inch,
    "spacer-r12": spacer_r12,
    "countersunk-block": countersunk_block,
    "exploded-dimensions": exploded_dimensions,
    "cover-plate": cover_plate,
    "blocks-and-curves": blocks_and_curves,
    "gasket-plate": gasket_plate,
    "field-sketch": field_sketch,
    "sketch-views": sketch_views,
    "inch-no-units": inch_no_units,
    "boss-plate": boss_plate,
    "two-bosses": two_bosses,
    "symbol-plate": symbol_plate,
    "corner-plate": corner_plate,
    "link": link,
    "lug": lug,
    "sectioned-block": sectioned_block,
    "hatched-block": hatched_block,
    "section-apart": section_apart,
    "angled-plate": angled_plate,
    "notched-boss": notched_boss,
    "open-slot-block": open_slot_block,
    "framed-sheet": framed_sheet,
    "long-outline-plate": long_outline_plate,
    "drafted-hook": drafted_hook,
    "hatched-bush": hatched_bush,
    "drill-template": drill_template,
    "rounded-dims-plate": rounded_dims_plate,
    "noted-holes-block": noted_holes_block,
    "bushed-block": bushed_block,
    "slotted-plate": slotted_plate,
    "noted-sheet": noted_sheet,
    "stepped-shaft": stepped_shaft,
    "turned-pin": turned_pin,
    "turned-shaft": turned_shaft,
    "cross-pin": cross_pin,
    "turned-section-bush": turned_section_bush,
    "disc-face": disc_face,
    "threaded-shaft": threaded_shaft,
    "pocket-note-block": pocket_note_block,
    "plain-layers-bush": plain_layers_bush,
    "flat-bracket": flat_bracket,
    "radius-sign-bracket": radius_sign_bracket,
    "corner-note-bracket": corner_note_bracket,
    "countersunk-bracket": countersunk_bracket,
    "tapped-bracket": tapped_bracket,
    "pcd-bracket": pcd_bracket,
    "flat-channel": flat_channel,
    "pcd-flange": pcd_flange,
    "pcd-tapped-flange": pcd_tapped_flange,
    "pcd-counterbored-flange": pcd_counterbored_flange,
    "pcd-countersunk-flange": pcd_countersunk_flange,
    "off-count-plate": off_count_plate,
    "etched-plate": etched_plate,
    "gauge-bracket": gauge_bracket,
    "thread-class-plate": thread_class_plate,
    "cbore-words-plate": cbore_words_plate,
    "dash-count-plate": dash_count_plate,
    "exploded-leader-block": exploded_leader_block,
    "phi-note-block": phi_note_block,
    "corner-note-plate": corner_note_plate,
    "inside-corner-plate": inside_corner_plate,
    "typ-corner-plate": typ_corner_plate,
    "chamfer-corner-plate": chamfer_corner_plate,
    "spur-gear": spur_gear,
    "end-chamfer-shaft": end_chamfer_shaft,
    "end-round-pin": end_round_pin,
    "short-note-gear": short_note_gear,
    "turned-bush": turned_bush,
    "ligature-note-plate": ligature_note_plate,
    "material-note-plate": material_note_plate,
    "inch-drill-block": inch_drill_block,
    "inch-thin-plate": inch_thin_plate,
    "bolt-circle-flange": bolt_circle_flange,
    "neoprene-gasket": neoprene_gasket,
    "misread-thickness": misread_thickness,
}


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    for name, make in DRAWINGS.items():
        doc = make()
        doc.saveas(OUT / f"{name}.dxf")
        # Binary copies, as some programs save by default: one R2018 (two-byte group codes), one
        # R12 (one-byte codes).
        if name in ("cover-plate", "spacer-r12"):
            doc.saveas(OUT / f"{name}-binary.dxf", fmt="bin")
        print(f"wrote tests/drawings/real/{name}.dxf")


if __name__ == "__main__":
    main()
