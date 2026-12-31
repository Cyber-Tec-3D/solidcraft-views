# Model from Views

A [SolidCraft](https://github.com/tangency-labs/solidcraft) plugin that builds an editable,
to-scale part from the views on a drawing: front, top and side.

The plan is for it to read:

- **DXF, DWG and PDF drawings** from other CAD programs;
- **scans and photos** of paper drawings;
- **crude field sketches**, drawn by hand and not to scale, with the dimensions written on;
- **photos of the object itself**, with a printed marker in the shot for scale.

It reads a drawing for its layout (which lines connect, which are hidden, which dimension
belongs to which edge) and takes the sizes from the dimensions, so a sketch drawn out of
proportion still comes out right. It builds the part with SolidCraft's own sketch, extrude and
combine commands, so the result is a normal timeline you can edit. No AI: classic image processing
and geometry only. See [the feature request](https://github.com/tangency-labs/solidcraft/issues/24322)
for the whole idea.

## Gallery

Some of the parts it makes from the drawings in this repository's tests (all made by the scripts in
[`tools/`](tools)). Left: the drawing as it was given. Right: the part as SolidCraft shows it.

| Drawing | Part |
| --- | --- |
| ![countersunk-block drawing](docs/gallery/countersunk-block-drawing.jpg)<br>A DXF in first-angle projection: three views, a counterbore and a countersink read from the hole note, and a 3 mm chamfer. | ![countersunk-block part](docs/gallery/countersunk-block-part.jpg) |
| ![broken-dims-bracket drawing](docs/gallery/broken-dims-bracket-drawing.jpg)<br>A PDF printed as Creo prints, each dimension line in two halves around its number: an L bracket with its holes and inside round, all 11 dimensions found. | ![broken-dims-bracket part](docs/gallery/broken-dims-bracket-part.jpg) |
| ![textbook-bracket drawing](docs/gallery/textbook-bracket-drawing.jpg)<br>A scanned textbook sheet (89 dpi JPEG): the views found among the pictorial, title block and notes, the boss made round. | ![textbook-bracket part](docs/gallery/textbook-bracket-part.jpg) |
| ![photo-plate drawing](docs/gallery/photo-plate-drawing.jpg)<br>A phone photo of a printed drawing, taken at an angle: straightened from its corner marks, made a plate as thick as given when opening it (6 mm). | ![photo-plate part](docs/gallery/photo-plate-part.jpg) |
| ![slotted-plate drawing](docs/gallery/slotted-plate-drawing.jpg)<br>A waterjet plate drawn with hidden lines off: the slots and the window cut through. | ![slotted-plate part](docs/gallery/slotted-plate-part.jpg) |
| ![boss-plate drawing](docs/gallery/boss-plate-drawing.jpg)<br>A DXF plate with a boss, three views and seven dimensions. | ![boss-plate part](docs/gallery/boss-plate-part.jpg) |
| ![blocks-and-curves drawing](docs/gallery/blocks-and-curves-drawing.jpg)<br>A plate drawn with blocks and curves: its rounded corner filleted and its oval cut. | ![blocks-and-curves part](docs/gallery/blocks-and-curves-part.jpg) |
| ![eared-dims drawing](docs/gallery/eared-dims-drawing.jpg)<br>A scanned sheet: a block with two pierced ears, eight dimensions read off the scan. | ![eared-dims part](docs/gallery/eared-dims-part.jpg) |
| ![turned-shaft drawing](docs/gallery/turned-shaft-drawing.jpg)<br>A lathe drawing of one view alone: a shaft in three steps, its diameters across the centre line, turned about it (its chamfered end too). | ![turned-shaft part](docs/gallery/turned-shaft-part.jpg) |
| ![cross-pin drawing](docs/gallery/cross-pin-drawing.jpg)<br>A pin drawn in one view with a cross hole seen side-on: turned, and the hole cut through it. | ![cross-pin part](docs/gallery/cross-pin-part.jpg) |
| ![flat-bracket drawing](docs/gallery/flat-bracket-drawing.jpg)<br>A laser cutting drawing's flat pattern, its bend lines noted "UP 90° R2" and "DOWN 90° R2": folded as sheet metal into a Z bracket. | ![flat-bracket part](docs/gallery/flat-bracket-part.jpg) |
| ![pcd-counterbored-flange drawing](docs/gallery/pcd-counterbored-flange-drawing.jpg)<br>A flange with one counterbored bolt hole drawn and "6x Ø6.6 THRU ⌴Ø11 ↧6.8 EQ SP ON 70 PCD": hole and counterbore patterned round the pitch circle. | ![pcd-counterbored-flange part](docs/gallery/pcd-counterbored-flange-part.jpg) |
| ![corner-note-plate drawing](docs/gallery/corner-note-plate-drawing.jpg)<br>A plate drawn with sharp corners and "ALL CORNERS R5": every corner filleted, the inside one too. | ![corner-note-plate part](docs/gallery/corner-note-plate-part.jpg) |
| ![spur-gear drawing](docs/gallery/spur-gear-drawing.jpg)<br>A spur gear drawn as its tip circle with "MODULE 2 / 20 TEETH": its involute teeth drawn in. | ![spur-gear part](docs/gallery/spur-gear-part.jpg) |
| ![end-chamfer-shaft drawing](docs/gallery/end-chamfer-shaft-drawing.jpg)<br>A stepped shaft drawn in one view with sharp ends and "1 X 45° BOTH ENDS": turned, each end chamfered. | ![end-chamfer-shaft part](docs/gallery/end-chamfer-shaft-part.jpg) |
| ![corner-note-bracket drawing](docs/gallery/corner-note-bracket-drawing.jpg)<br>A flat pattern with "UP 90° R2" and "ALL CORNERS R5": folded as sheet metal, every corner rounded, the flange's too. | ![corner-note-bracket part](docs/gallery/corner-note-bracket-part.jpg) |
| ![countersunk-bracket drawing](docs/gallery/countersunk-bracket-drawing.jpg)<br>A flat pattern with "2x Ø6.6 THRU ⌵Ø10 X 90°": folded as sheet metal, both holes countersunk. | ![countersunk-bracket part](docs/gallery/countersunk-bracket-part.jpg) |

## What it does now

It opens a DXF, DWG, vector PDF or scanned drawing as a part, driven by the drawing's dimensions. Open it with **File › Open** or drag it onto
SolidCraft (or use **Plugins › Model from Views › Drawing views** if SolidCraft's own DXF reader
takes File › Open), choose the projection if the drawing doesn't make it clear, and it opens as a
new design with:

- a sketch for each view on the plane it shows: the front on the Front plane (XZ), the top on Top
  (XY), the side on Right (YZ). Visible edges are sketch curves; hidden and centre lines are
  construction lines, shown but not part of profiles. Lines are told apart by their linetype,
  or, on a layer left continuous, by the layer's name ("CENTER", "CENTRE", "CL", "HIDDEN"), as
  simple CAD programs export them;
- the front extruded through the part's depth, and the top and side views each extruded through
  the part and intersected with it. What is left is the solid all the views agree on;
- its holes and pockets cut from their outlines in the view's sketch, named "Hole 1", "Pocket 1"
  and so on;
- round bosses made round: the front and side views show a boss as a block, so the views alone
  make it square (or, with no side view, a rib right across the part). When a circle in one view
  has visible lines at its sides in the others, and nothing else in those views stands at its
  height, the part around it is cut away down to its foot ("Round bosses 1"), running from the
  dimension of the face it stands on to the one of its top when the drawing has both. Where the
  views see it stand from different heights (one down through a notch or a section, another only
  above the part in front of it), it stands over the height they all see; where something else
  stands beside it over part of its height (a flange round its foot), it is made round above
  that. Where the view's other lines run into a boss's circle, closing part of the outline off
  against it, the cut has a sketch of its own ("Round bosses 1 sketch": a frame round the view
  with the bosses' circles in it), so it takes everything at that height but the bosses. That
  sketch has no dimensions, so a dimension that moves such a boss does not move its cut. Bosses
  drawn as whole circles in the outline (a link's two bosses with a web between them) are made
  round above and below the web the same way, so the web is its own thickness beside them;
- rounded and chamfered corners as features: an arc of a view's outline between two lines
  that run into it smoothly is built as a sharp corner (the arc kept in the sketch as construction), and the
  edges the solid then has at that corner, along the view's line of sight, are filleted
  ("Fillet 1"), as a designer would model it. Its radius is the "R" dimension's when one drives
  that radius in the view (so "R10 TYP" sizes every such fillet), else a number of its own; the
  edges are picked by their names, so the fillet stays on them when sizes change. Kept only when
  the part then comes out the same size as with the corners drawn round. Where the app can round
  only some pieces of the corner's edge (a face beside the rest leaves too little room), the
  fillet is kept on those pieces and the report says so. A slot's or pocket's
  rounded corners stay in their sketch (the cut takes its shape from them), and a scan's traced
  arcs are filleted only where they meet their lines as smoothly as a drawn one. Chamfered
  corners are made the same way ("Chamfer 1"): a short straight line cutting off the corner of
  two lines square to each other at 45 degrees (as far along each), at most half as long as
  either, is built sharp and the edges there chamfered that distance. An outline drawn as one
  polyline is split into its lines and arcs first, so its rounds and chamfers are found too
  (a polyline a hole or pocket is cut from stays whole);
- the drawing's dimensions on the sketches, as parameters (d1, d2 and on), angles included.
  The sketches are held the way a CAD user would draw them: lines drawn level or upright are
  held so, lines and arcs that meet smoothly are held tangent, arcs and circles drawn the same
  size are held equal (one "R10" or "Ø8" of several drives them all), a line ending along an
  edge stays on it (or on a boss's whole circle it runs into, tangent where it meets it square
  to the radius, so a leg follows its boss when a dimension moves it), lines on the same level are held in line (a plate's top either side of a
  boss), and each sketch is held to the origin by its edges. An edge's level that nothing ties
  to a fixed point (a base's top, its "6" not read off a scan) is held where it is drawn on the
  part, from a fixed point (not from a level a dimension moves), at its point nearest the
  part's lowest corner: every view holds the same place, so a dimension linked across views
  moves the same edge in each. A level in line with one already held is left to it, and one
  with a round's point on it is left to the round (on a scan or a PDF, whose rounds are where
  the ink was, it is held too). So sizes no number sets stay as drawn when another size changes.
  Each view after the first is intersected from 10 mm before the part to 10 mm past it (its
  depth the part's size plus 20), so its ends are never on the part's own faces: coincident
  faces would leave a fillet's edge named by whichever the kernel met first, and lost when a
  size change made the other win. A dimension also goes on the other
  views that show the same span (the whole part's size, or edges at both ends of it), as the
  expression naming it; where another view has its own dimension of that span, it becomes that
  expression. A circle's diameter drives the lines at its sides in the other views, either side
  of its centre, so a boss's or a hole's diameter changes it everywhere; a diameter dimensioned
  across the sides instead (a "Ø" width) drives the circle the same way. The extrudes that run
  through the part take their distance from it. A blind hole or pocket takes its depth from the
  dimension of that size, and one cut from a face starts at the part's size less that depth. A
  countersink's draft is half its angle dimension. So changing a dimension in **Parameters**
  changes the part everywhere it shows: make the plate 120 wide or 10 thick, the cover plate's
  corners R15, the block taller with its pocket staying at the top, or the countersink 120°,
  and the solid follows.

**A spur gear drawn the conventional way.** A gear's face drawn as its tip circle (with its pitch
circle as a centre line) and a note of its teeth ("MODULE 2, 20 TEETH, PRESSURE ANGLE 20°", or a
circular or diametral pitch, as "CIRCULAR PITCH .300, NO. OF TEETH 15", or written short, "Z=24
M=1.5", "20T MOD 1.5", "DP 12 24T PA 14.5°") has the tip circle drawn
again as the teeth's standard involute outline (addendum one module, dedendum 1.25 modules; the
module worked out from the tip circle, so the units do not matter), so the gear is made with its
teeth. The report gives the teeth, module and pressure angle.

**A note for all corners.** A plate drawn with sharp corners and a note for them all ("ALL CORNERS
R5", "CORNER RAD 3") has each corner of its outline (inside corners too, not its cut-outs')
filleted that radius through its thickness, each fillet's radius a parameter. A radius dimension
marked typical ("R4 TYP") on one corner does the same for all of them. A chamfer note ("ALL
CORNERS 5 X 45°", "CHAMFER ALL CORNERS 3", "ALL CORNERS C2") chamfers each corner instead. A note for
one kind ("ALL INSIDE CORNERS R3", "OUTSIDE CORNERS R5") does only the corners of that kind.
A turned part's ends drawn sharp with "1 X 45° BOTH ENDS" (or "C1 BOTH ENDS") have each end's
outer edge chamfered that size; with "R2 BOTH ENDS", rounded that radius.

**A flat pattern with bends.** A sheet metal part is often drawn as its flat pattern, as a laser
cutting drawing has it: the blank with its holes, a note giving the thickness ("THK 2", "2 MM"),
and its bend lines drawn across it as centre, phantom or hidden lines (or on a layer named for
bends), each with a note saying which way and how far it bends ("UP 90° R2", "BEND DOWN 45",
"DN 90 IR 1.5"). It is made as SolidCraft sheet metal (the rule "Sheet", as thick as the note
says) and folded along each noted bend line at its centre, with the radius its note gives (else
the thickness), so the flat pattern SolidCraft shows is the drawing's blank. The dimensions
placing the bend lines move them. A note for all the bends ("ALL BENDS UP 90° R1", "BENDS UP 90°
UNLESS NOTED") is taken by each bend line with no note of its own; a bend line with no note at
all is left flat, and the report says so. A note for all corners ("ALL CORNERS R5", "ALL CORNERS 5 X 45°")
rounds or chamfers every corner of the blank, a flange's too: they are made while the sheet is
unfolded, then it is folded back up. So are the countersinks and threads a hole's note gives
("Ø6.6 THRU ⌵Ø10 X 90°", "4x M6 TAP THRU").

**One view of a turned part.** Shafts, pins and bushes are often drawn as their side view
alone, with a centre line through it and their diameters ("Ø") measured across it. When the
drawing has one view, no thickness, and the view is symmetrical about a level or upright centre
line that a diameter is measured across, the view's half on one side is turned a full circle
about the centre line (a Revolve). The centre line is a line of the sketch and each point is
held mirrored about it, so a diameter changed moves both sides and the steps' lengths move
along it. A chamfer or round drawn on the outline is part of what is turned, and a bore drawn in
hidden lines along the centre line (through or blind) is left out of it. A circle on the centre
line is a hole across the part (a pin's cross hole), cut through from side to side, its diameter
and its place along the part the dimensions'. A thread note on a leader to a step ("M20") marks that
step with a cosmetic thread.

**One view and a thickness.** Plates, gaskets, brackets cut from sheet and quick field sketches
are often drawn as one view with the thickness in a note. When the drawing has one view and a
thickness, the view is taken as the plate's top face (on the Top plane, XY) and extruded that
thick, with every hole and shape inside it cut through. The thickness comes from **Thickness
(mm)** in the import form, or else from a note on the drawing: "6 MM PLATE", "THK 6", "6 THK",
"THICKNESS: 6", "T=6", "PL6", "1/4\" THK", a material note with one length in it ("10mm MS
PLATE", "MATERIAL: 3MM ALUMINIUM SHEET"), or a length alone, "2 MM", if the drawing has only the one
(a sheet's material, as whitequark's sheets note it), or a sheet's gauge, "16 GA" (from the usual
table for the material the notes name: aluminium, stainless, galvanised, else steel). It is a parameter of its own, `thickness`, which the
extrude and the through cuts follow. (A scan's words are not read, only its numbers, so give a
scan's thickness in the form.)

**Sketching over the image by hand.** When the plugin gets a scan wrong, set **Mode** to
*image to sketch over*: a PNG or JPEG drawing opens as a canvas image instead, on the XY plane,
centred on the origin, half see-through, and nothing is traced. It is sized to the part's full
size from the scan's resolution (from the file, the page it fills, or **Scan resolution**) and
its scale (**Drawing scale**, or worked out from the numbers printed on it), and turned straight
if it was scanned turned, so a length drawn over it is the part's length. The report says what
the size came from, and when nothing gives the scale the summary itself says 1:1 is assumed; check it on a length you know with Calibrate Canvas, then sketch over the
views (or trace one with Canvas to Sketch). DXF and PDF drawings are read as they are and are
not opened this way.

**Photos of parts.** Print `docs/marker-sheet-a4.pdf` at 100% (its scale bar should measure
100 mm), lay a flat part on it between the corner ticks, and photograph it from above with all
four black squares in view. Open the photo with the part's **Thickness** and it opens as a plate:
the top face's outline to scale, with its holes and windows through. The plugin finds the four
squares, works out where the camera was (its lens from the photo's EXIF, or from the sheet's
perspective), maps the photo back onto the plane of the part's top face, evens out the light,
and leaves out the walls the camera saw beside the part. Sizes are rounded to **Round sizes to**
(0.5 mm), so check them against the part. Even light without hard shadows matters: a shadow is
as dark as a part. If the printer shrank the sheet to fit, the plugin sees it (the A4 paper
measures wider than the squares say) and corrects for it; or measure its bottom squares'
centres apart and give that as **Marker spacing**. The squares are found against the paper
beside them, so a dark worktop round the sheet is fine. `tools/make_test_photos.py` renders the test photos with
true perspective.

**When it guesses wrong.** The import report numbers the views as you read the sheet (the top
row first, left to right). If the plugin gets a view wrong, or cannot tell which is which (views
of a sketch that do not line up), open the drawing again and name them in **Views**: "1 top, 2
front", "2 front, 1 plan, 3 right". Views not named are not used. **Units** overrides what a DXF
says its units are, or gives units to one that says nothing (AutoCAD R12 files cannot). PDFs and
scans are measured on the paper, so for them it is the **scale** that sets the size; for a DXF
drawn at a scale, **Drawing scale** gives it when its dimensions do not.

The part's lowest corner sits on the origin. The import report says what it did: the views it
found and their sizes, the projection and where it came from, the part's size, and what it has not
carried over yet. If the views can't make a solid, the design still opens, with the sketches.
That includes a solid far smaller than the part the views show (under half its size any way):
views of a part it cannot build yet can meet in a sliver, and that is not the part.

How it finds holes and pockets: a closed loop inside a view's outline (a circle, a closed
polyline, or lines and arcs that close up) is cut along that view's line of sight. The other
views say how deep: hidden lines at both sides of the loop, running along the line of sight, give
where the cut starts and ends, so blind holes and pockets come out the right depth. A circle that
nothing else accounts for is a hole straight through, unless other hidden lines fall within it,
which means something not understood, and it is left uncut. In a plate (thin along the line of
sight, under a tenth of its other sizes: cut from sheet) whose edge views have no hidden lines at all (hidden
lines turned off, as Creo prints by default), any loop goes straight through the same way: nothing
there could show it does. Visible lines at its sides mean
something standing up, such as a boss, and nothing is cut. A loop with another inside it is cut
whole, so a counterbore is its wide cut plus its hole. A circle whose sides show in another
view as hidden lines sloping in to a smaller circle is a countersink, cut as a cone (a tapered
extrude). A slot or step open to an edge is found too: straight lines running in from one side
of the view and back out to it (a slot), or out to a side meeting it (a step at a corner), closed
by the outline's edges there. Its depth comes from hidden lines at its one closed side, the other
being the part's edge. A box cut from two views (a corner step shows in both) is cut once. Holes
at an angle are not recognised yet; the report counts hidden lines it did not use.

Dimensions, text and other annotation are set aside: entities on layers whose names say so
(DIM, ANNO, NOTE, TEXT, HATCH, LEADER), marks etched or engraved on the part (layers named ETCH,
ENGRAVE, SCRIBE or MARKING, as laser cutting files have them), and any group of lines with no
closed outline, such as a dimension exploded into plain lines. Typed dimension texts are read as drafters write them:
"2X Ø8 THRU" is 8, "4X Ø.375" is 0.375, "Ø3.000 B.C." is 3.

How it places dimensions: each goes on the sketch of the view it is drawn on, between the points
it measures. An across or up dimension measured from the middle of an edge takes any point level
with that spot. One whose end is off to the side of a view, where an extension line from an edge
or a centre line is drawn out past the outline, goes on that view, level with that end. Where the drafter typed a value over the measurement, the typed value wins.
Angular dimensions go between the two lines they measure. A linear dimension turned to an angle
other than across or up is placed as the distance between its points when they lie along that
angle (a slanted edge's length). An across or up dimension to the far side of an arc, with no
point there (a slot's length over its round ends), measures to the arc's centre: its parameter
is the length as dimensioned, the centres held that less the radii (`dN_centres = dN - 8`).
Ordinate dimensions, and a turned dimension across its points, are not placed; the report lists
any dimension it could not place, and why. Where the dimensions together leave a sketch that cannot
be solved (one placed on the wrong points, or disagreeing with the rest), the part is built without
them, then they are put back half by half while it still builds; those that break it are left out
and reported.

How it finds the views: entities that touch are one group, so a view's outline, hidden lines and
centre lines hang together. The group around everything else is the border when it is on a
border layer, is a standard sheet size (A4 to A0, ANSI A to E, or a border drawn inside one) or
has dimensions inside it (unless a dimension measures the outline itself, as on a plate drawn in
one view), or is a rectangle around two views or more with a title block drawn in it (a drawing
opened at another scale than it was printed at, so its border is no standard size); it goes,
with the title block drawn against it. A group inside another
group's outline, such as holes in a plate's top view, joins it. Views that line up across or down
the sheet are projections of each other, and the one lined up both ways is the front; where none
is, the views lined up one way (across, or down) that hold the largest view are used.

**Projection** says how the views are laid out. On **auto** the plugin reads a note on the
drawing ("THIRD ANGLE PROJECTION"), or the projection symbol in the title block (the truncated
cone and its end view, ISO 5456-2: the end view beside the cone's narrow end is third-angle,
beside its wide end first-angle), or else where the top view sits: above the front is
third-angle, below it first-angle. With only two views and neither note nor symbol it assumes
first-angle and says so. The symbol is found from its shapes, in DXF, PDF and scans alike, and is
set aside so it is never taken for a view.

### PDF drawings

Vector PDFs from CAD programs open the same way. A PDF has no dimension entities or layers in the
CAD sense, so the plugin works them out:

- **Pages**: of a PDF with more than one page, the page picked in **PDF page** is read; left
  empty, the page with the most drawing on it (stroked lines and curves), so a cover sheet or
  a page of notes before the views is passed over. The report says which page was read.
- **Lines and curves**: the page is read with its transforms, forms and rotation. Circles
  and arcs, which PDF draws as Bézier curves, become circles and arcs again.
- **Curves printed as short lines** on a coarse grid (as LibreCAD prints them, a staircase no
  three points of which lie on one circle): a run of them that keeps within 0.05 mm of one circle
  and turns one way is that circle (closed) or arc (open, turning 20° or more); an arc between
  exactly drawn lines ends where they do.
- **Lettering drawn as strokes** (as Creo prints text: thousands of short lines) is read within
  the plugin's fuel, and a section's hatching is judged by the lines near it, not with letters
  elsewhere on the sheet drawn at the same slant.
- **Leaders and notes drawn as plain lines**: a line dangling from a view's outline and reaching
  out past it (a leader, an extension line), and the small closed loops of lettering beyond it,
  are set aside, so the view keeps its true size and its sketch only the part's lines. Line ends
  a micrometre apart (a line meeting an arc the PDF drew as a curve) are one point. Dash patterns give
  hidden and centre lines; dashes printed as separate strokes (as AutoCAD prints linetypes) are
  joined (not an edge whose ends meet other lines at corners, however short they are: a channel's
  lip chamfers), and short centre lines printed as one dash are recognised by running through a
  circle's centre or between a hole's hidden sides. CAD layers exported as optional content are
  read as layers.
- **Dimensions**: a line ending at arrowheads (filled, filled and outlined as LibreCAD prints them, or hollow; up to 10 mm long on a sheet drawn large) or tick marks is a dimension
  line (also when printed in two halves from its arrowheads in to a gap for its number, as
  Creo prints them, or for a small size, one line through both arrowheads drawn outside it,
  pointing in), and lines square to its ends are its extension lines; these are set aside from the
  views. A line meeting the part's other lines (or curves) at both ends is the part's edge, not an extension
  line, though a dimension's arrowhead lands on it; a stroke that is an edge up to a corner and an
  extension line beyond keeps its edge. Each is paired with the number nearest it and becomes a real dimension between its
  extension lines' feet; a line or leader running into a circle is its diameter, or its radius
  when its number starts with R. An arc ending at arrowheads, with a number in degrees by it,
  is an angle between the two lines through its centre nearest its ends (the part's own edges,
  drawn or hidden, else its extension lines), placed as the angle between them.
- **Scale**: each dimension's number against the length it sits by on the paper gives the scale,
  when they agree (or when at least three, two thirds of them all, agree within 1% and no
  other group as many: a toleranced size drawn at its middle, a misread number); else a "SCALE 1:2" note (or "SCALE 0.700", the scale the views are drawn at, as Creo writes it; where the
  sheet has several, the views' and a pictorial's, the one the dimensions agree with, in millimetres or
  inches; a detail's own, under its "DETAIL A" label, is not the views'; with the scale from the dimensions or a
  note, those more than 8% off it are left as text; dimensions more than 8% off it are left as text); else full size, which the report flags (its dimensions more than 8% off the lengths they are drawn at are then
  left as text, so they cannot pull the sketch out of shape). A note the
  dimensions disagree with is reported, and the dimensions are used. Dimensions that agree on a
  usual scale only as inches (4.000 over 50.8 mm of paper is 1:2 in inches) are read as inches:
  the part is made in inches, at its true size, and the report says so.
- Sizes are snapped to the micrometre, so the PDF's rounding does not leave faces that should
  meet a hair apart.

- **Lettering drawn as strokes** (a CAD program's stroke font, no text in the PDF): numbers are
  read off the strokes as a scan's are (with a point in front, ".53", a whole number and its
  decimals read apart joined, "5" ".75" as 5.75, and a degree sign after, "15°"), become text, and their strokes are taken out of the drawing. The words the scan reader
  knows are read too ("6 MM PLATE", "THIRD ANGLE PROJECTION"), a line's words joined into one note.

Not yet: encrypted PDFs, more than one page read together, and words drawn as lines read as text.

### Scans

Scanned or flat-photographed drawings, as PNG or JPEG, open too. No AI: classic image processing.

- **Photos taken at an angle**: a phone photo of a drawing lying on a desk shows the page as a
  four-sided shape. The paper is found against what it lies on (all that is not reached from the
  photo's edge through what is darker than the paper), its four edges fitted as lines, and its
  corners mapped back to a rectangle, its shape worked out from the perspective (a camera with
  square pixels looking through the photo's middle) and taken as a standard page's (A4, A3,
  Letter, Tabloid) when within 4% of one. The flattened page is then read as a scan, its
  resolution from the page. The whole sheet must be in the photo, on something darker than it;
  a scan, whose paper runs off its edges, is read as it is.

- The ink is split from the paper (Otsu's threshold), with hairlines lighter than it kept (a
  thin line falling between two rows of pixels is two light greys, neither ink alone; where such
  pairs run straight, the darker of each is ink), thinned to lines one pixel wide, traced,
  and fitted: straight lines, and circles and arcs where the ink follows one. A circle split by
  lines crossing it is one circle again, even in a coarse image where a 15 mm hole is 30 pixels
  across and its centre marks cut it in four. A long edge running into a round corner stays a
  line and an arc (not one flat arc that fits both roughly). A round corner and the arc beside it
  meet again after rounding. A tilted scan is straightened from its long lines.
- **Line weights** sort geometry from annotation, as ISO 128 drawings are drawn: visible outlines
  thick, everything else thin. A stroke's width is measured across it in the grey image, to a
  fraction of a pixel, so even at 90 dpi (where a thick line is two pixels and a thin one one)
  the two are told apart. When a scan has both weights, thin solid lines (dimensions, leaders,
  text) are set aside and thin dashes become hidden and centre lines. A line that runs on from
  thick into thin without a break (an extension line leaving an edge) is cut where it changes.
  The split between thin and thick is found near the outlines' weight, so hairlines and the
  edges of shading do not move it, even when the outlines are only half as heavy again as the
  thin lines (as a textbook page off the web comes) and a shaded picture's edges are heavier
  than either.
- **Hidden lines whose gaps the ink closed**: textbooks draw hidden lines in long dashes with
  short gaps, which at a web page's 90 dpi and with JPEG's smear are a pixel or two of grey, so
  the line traces whole. Along each line the grey image is read for its gaps: even dashes make a
  hidden line, long dashes with dots a centre line. Dashes are not rejoined across a clear gap,
  and a long dash a centre line crosses is still a dash among others.
- **Busy sheets**: solid shading (a shaded picture, a filled area) is set aside before the ink is
  thinned, and dashes are only joined across gaps like their own, so an extension line beside one
  view does not join the next view's hidden line. A fillet traced in pieces (where a leader's
  arrowhead touches it, or extension lines running on from the edges meet it) is made the arc
  tangent to both edges again, and an arrowhead's stub left on it goes. Where an arrowhead or
  a dimension line lands on an outline and leaves a gap of a few pixels, the outline is joined
  again, so the view does not fall in two (up to twice as far when the edge heads straight for
  the gap, past the arrow's stem left on it).
- **Edges running into bosses**: where an arc or line runs smoothly into a circle (a link's web
  into its bosses, a slot's round corner into a boss), the two lines are one smudge for a long
  way and that stretch traces as the circle, so the edge stops short of it. A loose end near a
  circle, or heading into one, is put on it, and kept on it when sizes are rounded. Where a
  slot's ends are the bosses' own circles (drawn whole, as textbooks do), its sides land on them
  with nothing between: the arc between them is added, so the slot is cut. A corner ending
  partway along another edge splits it, and a corner traced as a tiny triangle is one line.
  A view's size is its visible lines' box (a hidden edge is inside it, always), so a centre line's
  dash past the part read as a hidden line does not stop views lining up. With two weights, only
  thin lines are taken for dimension and extension lines.
- **Outlines placed to their ink**: thinning leaves a thick line's middle up to a pixel or two
  off; each straight outline is moved to the middle of its ink in the grey image (and levelled),
  keeping its corners, so round corners fitted tangent to their edges come out the right size.
- **Half sections**: a view cut away on one side of its centre line, its cut faces hatched (as
  textbooks draw a front view), is read as the uncut view: the edges inside the part shown in its
  cut half (a bore's wall, a hole's sides) are taken as hidden lines on both sides of the centre
  line, so the holes are cut to their depth. The hatching is found as thin parallel slanted
  lines inside the view, all to one side of its centre line (also found from its loose dashes).
- **Full sections**: a view hatched with no such centre line is cut right across. Its inside
  edges (a bore's walls, the sides of a hole through a boss) are taken as hidden lines where they
  are, so holes shown only in the section are cut to their depth. An inside edge has hatching on
  one side and, on the other, a hollow inside the view's outline with another cut face beyond it,
  as a bore has its other wall; an outline edge, or the edge of a face seen beyond the cut, has
  no cut face across from it. The hatching is the slanted lines most of which run together (a
  leader or a radius's dimension among them left out); on a scan, slanted dashed lines count
  too (hatching traced heavy can be joined as dashes). This works in PDFs, scans, and DXFs
  whose hatching is lines (exploded) or HATCH entities: a HATCH is read as its pattern's lines
  clipped to its boundary (polyline or edge loops, islands as holes; dashes drawn whole, a solid
  fill left out), on a layer named for hatching. In scans and PDFs, hatching drawn as lines on
  the outline's own layer (one line weight for all) is set aside first: families of six or more
  parallel slanted lines, evenly spaced, each beside the next and overlapping it along its
  length (so leaders to a row of rounds, at one angle, are not), at least 2 mm long, with the
  short pieces in line with them. The outline edges they broke are joined again, and corners
  they took (the ink of a hatch line run into a corner) are closed. The report counts them.
- **Sections drawn apart**: a view placed apart from the others, lined up with none, labelled
  "SECTION A-A" (or "A-A", the same letter twice), whose cutting plane is marked across another
  view by that letter at either end. The section shows the part cut along the plane, looking
  across it: the plane holds the cutting line's direction and that view's line of sight, so
  the section is used as the view (front, top or side) that shows those two axes, when that
  view is not drawn already and the section is the part's size along both. Its hatching is
  then read as for any section. With only the plan and the section on the drawing, the view
  the cutting plane crosses is taken as the plan. A hole drawn cut in a section whose hatching is too small to find
  (a flange's hole, a line or two of hatching either side of it on a coarse scan) shows its
  walls as visible lines: walls that run between faces carrying on past them both ways go
  through a wall, so they are a hole's, not a boss's sides.
- **Sizes**: the pixel size comes from the resolution in the file, or the one given when it is
  opened. When neither says (web images and screenshots), an image the shape of a whole standard
  page is taken as that page, the size (A4, A3, ...) that gives its outlines ISO 128's usual
  0.5 mm, and the report says so. Sizes come from the pixels, rounded to 0.5 mm (or 1 mm when
  the scan is coarse) as drawings are dimensioned in round numbers; a round corner and its edges,
  rounded each their own way, are made to meet again. Then the numbers printed on it set them.
- **Numbers**: the printed numbers are read without AI, by matching each character against
  pictures of the digits, R, Ø, x, M, ° and the point in a few common drawing fonts (DejaVu,
  FreeSans and a stroke font, upright and slanted; made by `tools/make_glyphs.py`), at any angle.
  Only what a dimension can say is taken ("240", "R15", "2xØ10", "45°"; never a lone "0", which
  is a hole). A straight dimension is found from its number: the thin line it is written along
  or beside (or, only when there is none, broken around it: a centre line can run through a
  stack of numbers), followed to its ends or to the extension or centre lines
  across it, and each end to the corner or centre of the part level with its extension line.
  Those measuring to the part are placed as parameters, as a PDF's are. **Scale** "auto" (the
  default) works the scale out from them: each number over the length it measures on the paper,
  the most that agree (three at least, within 6%), rounded to a usual scale within 3% (a figure
  drawn out of scale gets their middle); one that disagrees with the scale by over 8% is left
  out. With too few, the scale is 1:1 and the report flags it; give the scale when opening the
  scan. A diameter or radius is found from its number too ("Ø30", "2xØ10", "R10"): printed on
  or beside a straight leader (or a line across the circle) that runs through a circle's or an
  arc's centre and ends on it, it is that circle's diameter or that arc's radius (an R only an
  arc's), placed as a parameter like the rest. The leader may be traced as any kind of line
  (one crossing hatching can read as dashed). A round too small to trace (an R3 at 1:2 is 1.5 mm
  on the paper) shows as a sharp corner: an R whose leader ends on a sharp corner of the outline
  is that corner's radius (a round traced as a step of two or three strokes a millimetre or so
  long is made a sharp corner first, so the round has room), and the corner is filleted to it once the part is built (if the
  app cannot make that fillet, the corner stays sharp and the R is reported not placed). A diameter given as a straight dimension across a
  cylinder's side ("Ø50" across a boss in the front view) drives the circle it is the width of
  in the other view, with the sides kept either side of its centre. A hole's note written level
  on a landing clear of the views ("2X Ø8 THRU", the space after the count read through) is
  followed along the landing and the leader that turns down from its end to the hole; a note
  written along a leader too short to find is that of the hole its line runs through. A number
  a line runs through or touches (centred on its dimension line, a leader drawn into it, an R
  against the outline) is read too: the long straight lines are set aside first and the number
  read without them, a character the line cut in two joined again across it (but never two
  characters either side of it), and the lines traced again without the number's strokes. A
  number read only so, a single character, must read very well (a stroke cut off the lines reads
  as a 1). A number read but matched to no dimension line (a note the reader does not take, or a
  dimension whose lines were not found) is reported too, by its text, and sets no size; the
  count of dimensions placed is of those found on the drawing. A number that reads nearly but not
  well enough is reported, with what it looks like
  and where it is on the sheet, and sets no size: its size is as drawn. Notes are read too, as
  whole words, never letter by letter: a line with a word the reader takes (THIRD or FIRST
  ANGLE PROJECTION, a plate's "6 MM PLATE" or "6 THK") becomes a text, as a PDF's is, so a
  scan's projection is read from its title block and a one-view plate's thickness from its
  note. Other words are not read. An angle's number in degrees is matched to the arc it is
  printed by, between the lines through the arc's centre nearest its ends, as a PDF's is; an
  extension line carrying a part's edge on past the part gives way to that edge, so a
  countersink's angle drives its cone. A hidden line whose end dashes stop short of the edges it
  runs between (by up to 1.5 mm) is run on to them. A leader traced in two pieces in line (a gap
  in its ink, or a line crossing it) is read as one, and a stroke under a millimetre hanging off a
  straight edge to a free end (a note's lettering touching the edge) is dropped. A dimension
  line traced with a piece missing (up to a height and a quarter of its number) is read whole,
  and one stopping just short of its extension line (within two heights) runs on to it. A size
  with its number outside it, the arrows pointing in at its extension lines from outside (a
  hole's "2-Ø10" beside it), is read between the two extension lines on that side whose spacing
  is the number at the scale the drawing's other dimensions give. An extension line drawn as a
  hole's centre line in a section, where the hole shows only its walls, measures to that hole's
  centre in another view. A dimension drawn to a virtual sharp (where two edges would meet
  without the round between them, a thin line carrying an edge on past the round to it) measures
  to it: the sketch gets a construction point there, held in line with both edges, so the
  dimension moves the round with the corner. A big round traced as up to a dozen straight
  pieces is found as one arc, and so is one where an outline's trace happens to start and end
  (a leader's arrowhead landing on it). A radius's arrowhead traced as a stroke of the part,
  running out from the round, goes with the leader. An edge at least 8 mm long that leans one
  rounding step off square is made square where another view, or a dimension ending on it, has
  its face, when only one of its two ends has one: built from both views, the part would keep a
  sliver face between the two. Check the sizes against the drawing.

- **One line weight** (hand drawings, some CAD prints): with no thin lines to set aside, a
  dimension is told by its shape. Its line ends square on an extension line that runs a little
  past it (0.4 to 5 mm, as a drawing shrunk for a web page has them) to a free end, and doesn't
  carry on past it as an outline's edge would.
  Arrowheads mark dimension lines and leaders too. A leader is a slanted line pointing at a
  hole's or fillet's centre, a centre line runs a little past the view it crosses, and lettering
  is a small cluster of strokes. Dashes (hidden and centre lines) are kept and joined.

A chamfer smaller than one and a half
rounding steps (under about 0.75 mm) cannot be told from a corner the scan rounded, so it is
squared off. Fillets are found inside traced lines: a short curved stretch between two
straight edges is fitted as the arc tangent to both (only its radius is fitted, to every pixel of
the stretch), and kept when it fits better than a chamfer would. A reverse curve (an S, as a
textbook's R12 running into an R3) is found as its two arcs: each a run of short pieces turning
one way, then the other, fitted to its own pixels.

### DXF

It reads ASCII and binary DXF files up to 32 MB, AutoCAD R12 to current. Blocks are read where they are
inserted (scaled, turned, mirrored, in arrays, nested), so a view or title block drawn as a block
counts. A block that inserts itself (directly or through another) is placed once, and the
report lists the insert it skipped. Entities AutoCAD saves facing down after a mirror are read the right way round. Ellipses
are read as true ellipses (an elliptical arc as a polyline along it), and splines as polylines
through points along them. A binary DXF is read as the same groups as an ASCII one.

A DWG file (AutoCAD 2000 to 2018, AC1015 to AC1032) is read too, with the pure-Rust `opendwg`
crate: its layers, blocks and model-space entities are written out as a DXF's groups and read as
above, so a DWG gives the same part as the same drawing saved as DXF. DWGs from before AutoCAD
2000 (R14 and older) are not read: the report says to save them as DXF or as a newer DWG.
Details and pictorial views are not used; a front, top or side view drawn as a section is, and so is a section drawn apart (A-A) when it is labelled and its cutting plane is marked.
A sheet drawn with both its edge and a frame inside it (as Creo and SolidWorks export one) has both set aside as borders. A curve exported as a run of short lines, or as a polyline of short straight segments (a laser-cutting file, a mesh export), is read as the arc or circle it follows, so the part has true round faces and rebuilds at once; a linear dimension across a circle from side to side is placed as its diameter.
A DXF drawn at a scale (a detail at 5:1, a sketch at about ten times size) is read at full size: its dimensions' numbers against the lengths they measure give the scale, or **Drawing scale** does. When most agree but not all, the drawing is not to scale: it is read at the scale most agree on, so its shape is as drawn, and the ones that disagree by more than 8% are measured from it rather than typed, and the report says so. Line ends left a hair apart where they were meant to meet (a line stopping 0.04 mm short of an arc) are joined. When no two views line up exactly, views that line up to within 2% are used, and the report says by how much. A dimension measuring from points rounded to 0.1 or 0.01 (39.7 where the corner is at 39.74, as some programs export them) lands on the edge it means. Numbers in dimensions and notes are read as drawings write them: decimals, inch fractions ("3/8", "1-1/2") and limits ("25.1/24.9", read as their middle, 25). A MULTILEADER (AutoCAD's note with its leader in one entity) is read as its text and its leader lines. A hole's note ("6x Ø4 ↧6", "Ø3.4 THRU", "Ø4 DEPTH 6.7", "Ø8 12 DEEP", "M6 TAP THRU", and as inch drawings write them, "2X .201 DRILL x .75 DP", "1/4-20 TAP") is read, the hole found by the leader pointing into it or else by the diameter it gives: its depth is used where the other views show none (a blind hole is not cut through), and a thread (M3, 10-24 UNC, 1/4-20, a tap) is marked on its hole as a cosmetic thread (SolidCraft's Thread, which drawings and its thread list show), the hole cut at its drawn size; a thread the app cannot fit to the hole drawn is left off and the report says why. A note giving holes equally spaced on a pitch circle ("6x Ø8 EQ SP ON 70 PCD", "PCD 50", "BCD", "4X Ø.257 EQUALLY SPACED ON Ø2.500 B.C.") where only one is drawn patterns that hole round the circle's centre (the pitch circle drawn as a centre line through it, or a circle the note's PCD away), as many times as the note says, with its counterbore or countersink. A pocket's depth note on a leader into it ("6 DEEP", "DEPTH 4", "↧3") cuts the pocket that deep from the face the view looks at, where no other view shows how deep it goes. A counterbore or spotface in the note ("Ø6.6 THRU ⌴Ø11 ↧6.8", "C'BORE Ø15 DEPTH 8.5", "SPOTFACE Ø20") is read apart from its hole: the circle of its size takes its depth, the hole keeps its own (through, here); a countersink's part ("⌵Ø12 X 90°", "CSK Ø12", 90° if no angle is given) is read apart too, and where the views do not draw its cone, the circle of its size is cut as that cone from the face the view looks at down to the hole inside it. Where no circle of the counterbore's or countersink's size is drawn round the hole at all, it is cut on a circle of its own, from the face the view looks at. Where two notes give the same hole size but say different things, a hole no leader points at is the note's whose leader points at a hole of that size level with it or above it (holes made alike are set out in rows); if neither or both, it is left plain. A drawing of several parts (an assembly with a parts list, parts named with their materials such as "BUSHING - BRASS" or with different materials in brackets, "(MILD STEEL)" and "(RUBBER TUBING)", or a sheet giving how many to make of each part, "Q4 - [x2]") is read as one part, and the summary and the report say so. A target or registration mark (a circle with lines crossing at its centre, as a drilling template's corners have) is a mark, not a view, however it lines up. A circle the part's edges run straight through or cross into (a detail's
circle, "SEE DETAIL A", drawn over a view) is not part of the view either; nor, on a printed sheet, is anything inside a view's box but off the
part's material (lettering over the narrow middle of an arm). A disc the size of a disc-shaped front view, lined up above it or beside it, is taken for the same face drawn again (a part round from the front is not round from above or the side too) and is not used; name it in **Views** if it is a top or side view. Lettering inside the box around a round view but outside its circle (a sheet's title in the corner over a disc) is not part of that view.

## Roadmap

1. Read DXF drawings and report what is in them. **Done in 0.1.0.**
2. Find the views: group the entities into views, set aside the border and title block, and work
   out which view is front, top and side, in first- or third-angle. **Done in 0.2.0.**
3. First solid: sketch each view on its plane, extrude it through the part and intersect the
   extrusions. The plugin became an importer, so the drawing opens like any file. **Done in
   0.3.0.**
4. Holes and pockets: a loop in one view, with hidden lines in another showing its depth,
   becomes a hole or pocket cut to that depth. **Done in 0.4.0.**
5. Dimensions: put the drawing's dimensions on the sketches, so the part is driven by them.
   **Done in 0.5.0.**
6. Real-world DXF: realistic test drawings, and what they showed: typed dimension texts,
   annotation, counterbores and countersinks (0.6.0); blocks, splines, ellipses, mirrored
   entities, sketches held as a CAD user draws them, linked cut depths and angular dimensions
   (0.7.0). **Done.**

7. Vector PDF: lines, arcs and circles, hidden and centre lines (also as AutoCAD-style separate
   dashes), dimensions rebuilt from their lines, arrowheads and numbers, and the scale worked out
   from them. **Done in 0.8.0.**

8. Scans: PNG and JPEG drawings vectorised, straightened, sorted by line weight and read to the
   nearest half millimetre. **Done in 0.9.0.**

Next, for PDF: text drawn as lines. Then the other inputs, each feeding the same
views, features and dimensions:
- **Scans of CAD drawings**: flatten the page, threshold it, thin the lines and fit lines and
  arcs, then as for PDF; straight dimensions, diameters and radii found from their printed
  numbers. Next: angles.
- **Photos and field sketches**: forgiving snapping, and the user types each dimension's value.
- **Photos of the object**, with a printed marker for scale.

## Build

You need Rust through [rustup](https://rustup.rs) (`rust-toolchain.toml` installs the stable
toolchain and the WebAssembly target), `wasm-tools` (`cargo install wasm-tools`), and SolidCraft
0.52.0 or later, which comes with `solidcraft-cli`.

Windows:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
```

Linux and macOS (needs `zip`):

```sh
scripts/build.sh
```

Either one makes `dist/solidcraft-views/`, the package folder, and `dist/solidcraft-views.zip`,
the file you install.

## Test

```sh
cargo test
solidcraft-cli plugin check dist/solidcraft-views
solidcraft-cli plugin test dist/solidcraft-views --require-cases
```

`cargo test` runs the reader, the view finder, the feature finder and the design writer on the
drawings in `tests/drawings/`. `plugin test` opens each drawing in a real SolidCraft session and
checks the report and the solid's volume. `python tools/check_parameters.py` then changes the
imported parts' dimensions and checks the parts follow, and `python tools/sweep_parameters.py`
changes every parameter of every test drawing by 2% up and down and fails if any feature then
fails to build. The workflow runs them all on every push.

The test drawings are made by `tools/make_test_drawings.py` and
`tools/make_realistic_drawings.py` (both need `pip install ezdxf`). The realistic ones, in
`tests/drawings/real/`, copy what CAD programs actually save: rectangles as four loose lines,
fillets as separate arcs, a title block inserted as a block, an inch drawing, an AutoCAD R12 file
with no units, typed dimension texts, dimensions exploded into plain lines, and a countersink and
counterbore, and views and holes drawn as blocks inserted turned and mirrored. Their tests check
the volume against the true part, worked out from its dimensions. `tools/make_test_pdfs.py`
(needs `pip install ezdxf reportlab pikepdf`) prints six of them to PDF in `tests/drawings/pdf/`:
1:1, 1:2, with no scale note, with AutoCAD-style dashes, on a page turned 90 degrees, and as
PDF 1.5 with object streams. `tools/make_test_scans.py` (needs poppler's `pdftoppm` and
`pip install pillow`) renders four of those to scans in `tests/drawings/scan/`: PNG and JPEG,
200 and 150 dpi, one at 1:2 and one turned 1.2 degrees with speckle.
The tidy ones:

| Drawing | What it is |
|---|---|
| `plate-with-holes.dxf` | 100 x 60 x 6 plate, four 8 mm through holes. Third-angle, said in its title block. Stores its dimension values, as AutoCAD does. |
| `l-bracket.dxf` | L bracket, 60 x 50 x 30, legs 5 thick. First-angle, with a left view. |
| `block-with-blind-hole.dxf` | 60 x 40 x 20 block with a 10 mm hole 12 deep and a 20 x 20 pocket 5 deep, the pocket drawn as four separate lines. Third-angle, said in its title block. |
| `open-top-view.dxf` | 50 x 20 x 30 block whose top view is missing an edge: no solid, so the import gives the sketches. |
| `block-with-pocket.dxf` | 80 x 50 x 30 block with a 40 x 20 x 10 pocket. Third-angle, with a right view. Some hidden lines have their linetype set on the line, not the layer. |

## Install

In SolidCraft, open **Preferences › Plugins**, choose **Install plugin…** and pick
`dist/solidcraft-views.zip`. DXF drawings then open with it.

## Licence

MIT or Apache-2.0, at your choice, as the template it started from.
