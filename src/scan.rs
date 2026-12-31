//! Reads a scanned (or flat-photographed) drawing, a PNG or JPEG, into the same `Drawing` a
//! DXF or PDF gives.
//!
//! 1. Decode to grey, halving very large images.
//! 2. Ink from paper by Otsu's threshold.
//! 3. Thin the ink to lines one pixel wide (Zhang and Suen).
//! 4. Trace the thinned lines into chains between their ends and junctions.
//! 5. Fit each chain: a closed one that follows a circle is a circle; an open one that follows a
//!    circle and turns is an arc; anything else straight lines (Douglas and Peucker).
//! 6. Straighten: the scan's tilt is the long lines' typical angle off level or upright; every
//!    point is turned back by it. Lines within a degree of level or upright are made so, and
//!    lines meeting at a corner share it exactly.
//! 7. Then on as for a PDF: dashes joined into hidden and centre lines, dimension graphics set
//!    aside, sizes in millimetres.
//!
//! The pixel size comes from the resolution written in the file (PNG pHYs, JPEG JFIF), else the
//! one given. The printed numbers are read (`ocr`) and become the dimensions they sit by, as a
//! PDF's text does: they size the part, and say the drawing's scale when it is not given.

use crate::map::HashMap;

use crate::dxf::{Drawing, Entity, Layer, Point, ReadError, Shape, Style, Units};
use crate::pdf;

/// The layer thin lines go on while they are read, and the one thin solid lines end on: its name
/// marks it as annotation.
const THIN: &str = "SCAN THIN";
const THIN_ANNOTATION: &str = "SCAN THIN ANNOTATION";
/// Section hatching, set aside from the outlines (read as hatching where a view is a section).
const HATCH_LAYER: &str = "SCAN HATCH";

/// What the reader says about the scan, for the report.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    pub width: usize,
    pub height: usize,
    /// Dots per inch, and whether the file said so.
    pub dpi: f64,
    pub dpi_from_file: bool,
    /// A resolution the file gave that is only a screen's default (72 or 96 dpi, as images saved
    /// for the web say whatever their size), not taken.
    pub screen_dpi: Option<f64>,
    /// The standard page the image fills, when its resolution was worked out from that.
    pub page: Option<&'static str>,
    /// Solid shaded areas set aside.
    pub fills: usize,
    /// How far the scan was turned, in degrees, before it was straightened.
    pub tilt: f64,
    pub scale: f64,
    /// Where the scale came from: given, or worked out from the numbers printed on it.
    pub scale_source: pdf::ScaleSource,
    /// How many numbers were read off it.
    pub numbers: usize,
    pub halved: bool,
    /// The step sizes were rounded to, in mm (0 for none).
    pub rounded: f64,
    /// A photo of the page taken at an angle, flattened first.
    pub flattened: Option<crate::page::Flattened>,
    /// Lines of hatching set aside from the outlines.
    pub hatching: usize,
    /// Numbers not read for certain, so not used: what each looks like, and where it is on the
    /// sheet (mm from its top left corner).
    pub unsure: Vec<(String, [f64; 2])>,
    /// Numbers read for certain but matched to no dimension (no line found for them, or a note
    /// the reader does not take): they set no size.
    pub unmatched: Vec<String>,
}

pub fn is_image(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
}

/// `scale` is the drawing's scale (2 for 1:2), when given: else the numbers printed on it say it
/// (each over the length it sits by), or it is full size; `dpi`, the resolution when the file
/// does not say.
pub fn read(bytes: &[u8], scale: Option<f64>, dpi: Option<f64>) -> Result<(Drawing, Read), ReadError> {
    let (mut w, mut h, mut grey, file_dpi) = decode(bytes)?;
    // A photo of the page taken at an angle: flattened to the page first. Its resolution is the
    // page's, as for a file that does not say one.
    let flattened = crate::page::flatten(&grey, w, h).map(|(fw, fh, fg, done)| {
        (w, h, grey) = (fw, fh, fg);
        done
    });
    let file_dpi = file_dpi.filter(|_| flattened.is_none());
    // 72 and 96 dpi are screens' defaults, which images saved for the web say whatever their
    // size: a page at 72 dpi would be 260 x 367 mm for an A4 scan of 736 x 1041 pixels. Such a
    // resolution is not taken; the page says it, as for a file that gives none.
    let screen_dpi = file_dpi.filter(|d| (d - 72.0).abs() < 0.5 || (d - 96.0).abs() < 0.5);
    let file_dpi = file_dpi.filter(|_| screen_dpi.is_none());
    let mut dpi_value = file_dpi.or(dpi).unwrap_or(300.0);
    let dpi_from_file = file_dpi.is_some();
    let dpi_known = file_dpi.is_some() || dpi.is_some();
    // Halve images over 8 million pixels: lines stay several pixels wide at any usual resolution.
    let mut halved = false;
    while w * h > 8_000_000 {
        (w, h, grey) = halve(w, h, &grey);
        dpi_value /= 2.0;
        halved = true;
    }
    let mut ink = threshold(&grey);
    let (black, white) = levels(&grey, &ink);
    faint_lines(&mut ink, &mut grey, w, h, black, white);
    // Solid shading (a shaded picture, a filled area) is ink far deeper than any line: set it
    // aside before thinning, which would turn it into a tangle of lines.
    let fills = remove_fills(&mut ink, &mut grey, w, h, 1.5 / 25.4 * dpi_value, white);
    // The ink as it is, for the printed numbers to be read once the resolution is known.
    let ink_for_text = ink.clone();
    let (mut chains, mut widths, mut weights, mut thick_px) = strokes(&ink, &grey, w, h, black, white);
    drop(ink);
    let mut out: Vec<Entity> = Vec::new();
    // With no resolution in the file or given, the page's shape and its lines' weight say it: a
    // whole page of a standard size, whichever size gives its outlines ISO 128's usual weight.
    let mut page = None;
    if !dpi_known {
        if let Some((d, name)) = page_dpi(w, h, thick_px) {
            dpi_value = d;
            page = Some(name);
        }
    }
    // Pixels to points on the paper; image y runs down, the drawing's up.
    let pt_per_px = 72.0 / dpi_value;
    // Long straight lines are set aside before the numbers are read: a number a line runs
    // through or touches (text centred on its dimension line, a leader drawn into it) is read
    // without the line.
    let (cut, gap) = straight_lines(&chains, &widths, &ink_for_text, w, h, 6.0 / 25.4 * dpi_value);
    let (words, unsure): (Vec<crate::ocr::Word>, Vec<crate::ocr::Word>) = crate::ocr::numbers(&ink_for_text, &cut, gap, w, h, dpi_value / 25.4).into_iter().partition(|wd| wd.sure);
    // Numbers not read for certain are reported, never used. A lone mark that reads a little like
    // a digit is often a scrap of a leader or an arrowhead by a number: only one the size of the
    // drawing's numbers, clear of the numbers read, is taken for a number at all.
    let unsure: Vec<(String, [f64; 2])> = {
        let mut heights: Vec<f64> = words.iter().map(|wd| wd.height).collect();
        heights.sort_by(f64::total_cmp);
        let usual = heights.get(heights.len() / 2).copied();
        let px_per_mm = dpi_value / 25.4;
        unsure
            .into_iter()
            .filter(|u| usual.is_none_or(|h| (0.8 * h..=1.25 * h).contains(&u.height)))
            .filter(|u| !words.iter().any(|wd| dist(wd.centre, u.centre) < 1.5 * (wd.height + u.height)))
            .map(|u| (u.text, [u.centre[0] / px_per_mm, u.centre[1] / px_per_mm]))
            .collect()
    };
    // A number touching a line (a radius's R3 written against the outline at the corner) would be
    // traced with it, its strokes part of the outline: taken out, the lines are traced again.
    if words.iter().any(|wd| !wd.freed.is_empty()) {
        let mut ink = ink_for_text.clone();
        for wd in &words {
            for &(x, y) in &wd.freed {
                let i = y as usize * w + x as usize;
                if !cut[i] {
                    ink[i] = false;
                }
            }
        }
        (chains, widths, weights, thick_px) = strokes(&ink, &grey, w, h, black, white);
    }
    drop(cut);
    let numbers = words.len();
    // The notes the reader takes ("THIRD ANGLE PROJECTION", "6 THK"), read as whole words.
    let notes = crate::ocr::notes(&ink_for_text, w, h, dpi_value / 25.4);
    drop(ink_for_text);
    let mut entity_width: Vec<f64> = Vec::new();
    // Each entity's stroke is longer than an arrowhead (3 mm): a curve fitted as short pieces,
    // which are not arrowheads however short each is.
    let mut from_long: Vec<bool> = Vec::new();
    // In a drawing of one weight, a short stroke far wider at its widest than the lines (a
    // filled arrowhead) is an arrowhead.
    let mut arrow: Vec<bool> = Vec::new();
    for (chain, &(width, _)) in chains.iter().zip(&widths) {
        let pts: Vec<Point> = chain.points.iter().map(|&(x, y)| [x as f64 * pt_per_px, (h - 1 - y) as f64 * pt_per_px]).collect();
        let long = pts.windows(2).map(|p| dist(p[0], p[1])).sum::<f64>() >= 3.0 / pdf::MM_PER_PT;
        let is_arrow = weights.is_none() && !long && {
            let mut d = stroke_widths(&chain.points, &grey, w, h, black, white);
            d.sort_by(f64::total_cmp);
            d.get(d.len() * 85 / 100).is_some_and(|&peak| peak >= 1.8 * thick_px)
        };
        for e in fit(&pts, chain.closed, pt_per_px, 2.5 * thick_px * pt_per_px) {
            out.push(e);
            entity_width.push(width);
            from_long.push(long);
            arrow.push(is_arrow);
        }
    }
    let centring = (grey, w, h, black, white);
    if let Some(split) = weights {
        for (e, &wd) in out.iter_mut().zip(&entity_width) {
            if wd < split {
                e.layer = THIN.into();
            }
        }
        outline_bridges(&mut out, 1.5 * pt_per_px, 4.0 / pdf::MM_PER_PT);
    }
    // The printed numbers: their strokes set aside as annotation, and each a text where it is
    // printed, for the dimension it belongs to to be found and read (as a PDF's are).
    let mut numbers_pt = numbers_as_text(&mut out, &words, h, pt_per_px, weights.is_some());
    // The notes too, each a text where it is written (as a PDF's), its strokes set aside.
    for (text, at, _, height) in numbers_as_text(&mut out, &notes, h, pt_per_px, false) {
        let span = 0.6 * height * text.chars().count() as f64;
        out.push(Entity { shape: Shape::Text { at: [at[0] - span / 2.0, at[1]], text }, layer: THIN_ANNOTATION.into(), style: Style::Solid });
    }
    if weights.is_some() {
        arrowheads_with_leaders(&mut out, &from_long, 3.0 / pdf::MM_PER_PT, 6.0 * pt_per_px);
    } else {
        dimensions_from_arrowheads(&mut out, &arrow, 6.0 * pt_per_px);
    }
    let tilt = straighten(&mut out);
    // The numbers turned with the lines.
    if tilt != 0.0 {
        let (c, sn) = ((-tilt).to_radians().cos(), (-tilt).to_radians().sin());
        for n in numbers_pt.iter_mut() {
            n.1 = [c * n.1[0] - sn * n.1[1], sn * n.1[0] + c * n.1[1]];
            // A word the reader took as level or upright was so on the page as it lies, turned
            // with it; it is level or upright on the page straightened.
            n.2 -= tilt;
            let square = (n.2 / 90.0).round() * 90.0;
            if (n.2 - square).abs() < 3.0 {
                n.2 = square;
            }
        }
    }
    let hatching = set_aside_hatching(&mut out, 1.5 * pt_per_px, 2.5 / pdf::MM_PER_PT);
    square_corners(&mut out, 4.0 * pt_per_px, false);
    square_up(&mut out, 1.5 * pt_per_px);
    join_straight(&mut out, 1.5 * pt_per_px);
    dashes_from_ink(&mut out, &centring.0, w, h, black, white, pt_per_px);
    if weights.is_none() {
        centre_lines_across(&mut out, 6.0 * pt_per_px);
    }
    centre_lines(&mut out, &centring.0, centring.1, centring.2, centring.3, centring.4, pt_per_px, 1.5 * pt_per_px);
    drop(centring);
    merge_arcs(&mut out, 2.0 * pt_per_px);
    complete_circles(&mut out, 1.5 * pt_per_px);
    circles_from_polygons(&mut out, 1.5 * pt_per_px, pt_per_px);
    fillets_from_bends(&mut out, 4.0 / pdf::MM_PER_PT, 1.5 * pt_per_px);
    if weights.is_none() {
        leaders_to_circles(&mut out, 6.0 * pt_per_px, "0", THIN);
    } else {
        leaders_to_circles(&mut out, 6.0 * pt_per_px, THIN, THIN_ANNOTATION);
    }
    if weights.is_some() {
        leader_stubs_on_circles(&mut out, 3.0 / pdf::MM_PER_PT, 4.0 * pt_per_px);
    }
    drop_scraps_on_circles(&mut out, 1.5 * pt_per_px);
    ends_onto_circles(&mut out, 4.0 * pt_per_px, 1.5 * pt_per_px);
    if weights.is_some() {
        bridge_gaps(&mut out, 4.0 * pt_per_px, 1.5 * pt_per_px);
    }
    level_dashes(&mut out, 3.0 / pdf::MM_PER_PT, pt_per_px);
    split_at_tees(&mut out, 1.5 * pt_per_px);
    drop_hanging_stubs(&mut out, 1.5 * pt_per_px);
    close_slots_on_circles(&mut out, 1.5 * pt_per_px);
    sharpen_tiny_rounds(&mut out, 2.5 / pdf::MM_PER_PT, 1.5 * pt_per_px);
    // Closed loops far smaller than lettering are letters (an O, a 0, the holes of an 8).
    let letter = 1.0 / pdf::MM_PER_PT;
    for e in out.iter_mut() {
        if matches!(e.shape, Shape::Circle { radius, .. } if radius < letter) {
            e.layer = "SCAN TEXT ANNOTATION".into();
        }
    }

    // The straight dimensions, from their numbers; the other numbers (diameters, radii, angles)
    // as text, for their leaders to be found by.
    let (dims, mut used) = dimensions_from_numbers(&out, &numbers_pt, weights.is_some(), 1.5 * pt_per_px);
    let (radial, radial_used) = radial_from_numbers(&out, &numbers_pt, &used, 3.5 / pdf::MM_PER_PT);
    // A diameter's arrowhead and the stub of leader at its tip, too short to be found
    // as a leader (a note written along it, a millimetre or two from the circle), traced as a few
    // short strokes: those wholly within 3 mm of the tip, on the way to the number, are
    // annotation.
    for (d, &k) in radial.iter().zip(&radial_used) {
        // (A diameter's only: a radius's tip is on the outline, whose short pieces stay.)
        let Shape::Dimension { kind: crate::dxf::DimensionKind::Diameter, at: Some(tip), .. } = d.shape else { continue };
        let (_, centre, _, height) = &numbers_pt[k];
        let (head, reach) = (3.0 / pdf::MM_PER_PT, 0.6 * height + 1.5 * pt_per_px);
        let near = |p: Point| {
            let (dx, dy) = (centre[0] - tip[0], centre[1] - tip[1]);
            let l2 = (dx * dx + dy * dy).max(1e-12);
            let t = (((p[0] - tip[0]) * dx + (p[1] - tip[1]) * dy) / l2).clamp(0.0, 1.0);
            dist(p, tip) < head && dist(p, [tip[0] + t * dx, tip[1] + t * dy]) <= reach
        };
        for e in out.iter_mut() {
            if matches!(e.shape, Shape::Line { .. } | Shape::Arc { .. }) && geom_ends(&e.shape).iter().all(|&p| near(p)) {
                e.layer = THIN_ANNOTATION.into();
            }
        }
    }
    used.extend(radial_used);
    let (angles, angles_used) = angles_from_numbers(&out, &numbers_pt, &used, 1.5 * pt_per_px);
    used.extend(angles_used);
    out.extend(dims);
    out.extend(radial);
    out.extend(angles);
    arrowheads_off_rounds(&mut out, 3.5 / pdf::MM_PER_PT, 1.5 * pt_per_px);
    let mut unmatched = Vec::new();
    for (k, (text, centre, _, _)) in numbers_pt.iter().enumerate() {
        if !used.contains(&k) {
            unmatched.push(text.clone());
            let span = text.chars().count() as f64 * 6.0;
            out.push(Entity { shape: Shape::Text { at: [centre[0] - span / 2.0, centre[1]], text: text.clone() }, layer: THIN_ANNOTATION.into(), style: Style::Solid });
        }
    }
    let fuzz = 1.5 * pt_per_px;
    loose_scraps(&mut out, 3.0 / pdf::MM_PER_PT, 2.0 * fuzz);
    // With two weights, hidden lines are thin (ISO 128): only thin pieces can be dashes, so a
    // thick letter stroke is never one.
    let (mut entities, scale, scale_source, _, _) = pdf::assemble(out, &[], 0, fuzz, scale, weights.map(|_| THIN));
    // In one weight, lettering is thick too: after dashes are joined (a dash is a short open
    // stroke as well).
    if weights.is_none() {
        lettering(&mut entities, 5.0 * scale, fuzz * pdf::MM_PER_PT * scale);
        leader_tips(&mut entities, 3.0 * scale, fuzz * pdf::MM_PER_PT * scale);
    }
    // Thin dashes joined into hidden and centre lines are part of the views; thin solid lines are
    // dimensions, leaders and text.
    for e in entities.iter_mut().filter(|e| e.layer == THIN) {
        e.layer = if e.style == Style::Solid { THIN_ANNOTATION.into() } else { "0".into() };
    }
    hidden_to_edges(&mut entities, 1.5 * scale, fuzz * pdf::MM_PER_PT * scale);
    angles_to_edges(&mut entities, fuzz * pdf::MM_PER_PT * scale);
    drop_spurs(&mut entities, 1.0 * scale, fuzz * pdf::MM_PER_PT * scale);
    let mut layers: HashMap<String, Layer> = HashMap::default();
    for e in &entities {
        layers.entry(e.layer.clone()).or_insert(Layer { linetype: "CONTINUOUS".into(), shown: true });
    }
    let precision = fuzz * pdf::MM_PER_PT * scale;
    Ok((Drawing { units: Units::Millimetres, precision, layers, entities, printed: None }, Read { width: w, height: h, dpi: dpi_value, dpi_from_file, screen_dpi, page, fills, tilt, scale, scale_source, numbers, halved, rounded: 0.0, flattened, hatching, unsure, unmatched }))
}

/// The step to round a scan's sizes to: the one asked for, but at least twice the scan's precision
/// (rounded up to a half millimetre), or rounding would go the wrong way as often as not; that, at
/// most 1 mm, as drawings are dimensioned in whole millimetres or finer. (A coarse scan of a
/// drawing at 1:2 would round to 2 mm, on which a 30 mm bore's sides, 15 from its centre, cannot
/// fall.) 0 asks for none.
pub fn step(asked: f64, precision: f64) -> f64 {
    if asked <= 0.0 {
        return 0.0;
    }
    asked.max(((2.0 * precision / 0.5).ceil() * 0.5).min(1.0))
}

fn outline_corner(drawing: &Drawing, view: &crate::views::View) -> Point {
    // A hidden line's end can stop a little past the outline (where its last dash is fitted).
    view.entities
        .iter()
        .filter(|&&i| drawing.entities[i].style == Style::Solid)
        .flat_map(|&i| crate::geom::segments(&drawing.entities[i].shape))
        .flatten()
        .fold(None, |m: Option<Point>, p| Some(m.map_or(p, |m| [m[0].min(p[0]), m[1].min(p[1])])))
        .unwrap_or(view.extent[0])
}

/// A long edge leaning one step off square, where another view has a face at one of its two
/// ends' places and none at the other, is made square at that place. A scan's edge traced a
/// pixel or two off at one end rounds to a lean of one step (40 at one end, 41 at the other over
/// 24 mm); the part, built from both views, would keep a sliver face between the two, too narrow
/// for a fillet at the corner beside it. Each end moved takes the edges meeting it along.
fn square_leaning(drawing: &mut Drawing, layout: &crate::views::Layout, step: f64) {
    use crate::features::{axes, world};
    // Each view's faces seen edge-on: the places, along each axis it shows, of its edges square
    // to that axis and at least two steps long; sorted, per world axis.
    let mut faces: Vec<(usize, crate::features::Axis, Vec<f64>)> = Vec::new();
    for (v, view) in layout.views.iter().enumerate() {
        let Some((shown, _)) = axes(view.role) else { continue };
        for k in 0..2 {
            let mut at: Vec<f64> = view
                .entities
                .iter()
                .filter(|&&i| drawing.entities[i].layer == "0")
                .filter_map(|&i| match drawing.entities[i].shape {
                    Shape::Line { a, b } if (a[k] - b[k]).abs() < 1e-6 && (a[1 - k] - b[1 - k]).abs() >= 2.0 * step => Some(world(view, a)[k]),
                    _ => None,
                })
                .collect();
            at.sort_by(f64::total_cmp);
            faces.push((v, shown[k], at));
        }
    }
    // The ends a scan's dimensions measure to, found on the lines before they were rounded: a
    // dimension ending at a leaning edge's end says that end is where the drafter put it.
    let mut measured: Vec<Point> = drawing
        .entities
        .iter()
        .filter_map(|e| match e.shape {
            Shape::Dimension { kind: crate::dxf::DimensionKind::Linear | crate::dxf::DimensionKind::Aligned, from: Some(f), to: Some(t), .. } => Some([f, t]),
            _ => None,
        })
        .flatten()
        .collect();
    measured.sort_by(|p, q| p[0].total_cmp(&q[0]));
    let dimensioned = |p: Point| {
        let i = measured.partition_point(|q| q[0] < p[0] - step / 2.0);
        measured[i..].iter().take_while(|q| q[0] <= p[0] + step / 2.0).any(|q| dist(*q, p) <= step / 2.0)
    };
    let near = |at: &[f64], x: f64| {
        let i = at.partition_point(|&y| y < x - step / 3.0);
        at.get(i).is_some_and(|&y| (y - x).abs() <= step / 3.0)
    };
    for (v, view) in layout.views.iter().enumerate() {
        let Some((shown, _)) = axes(view.role) else { continue };
        for &i in &view.entities {
            let (a, b) = match drawing.entities[i].shape {
                Shape::Line { a, b } if drawing.entities[i].layer == "0" => (a, b),
                _ => continue,
            };
            for k in 0..2 {
                let off = (a[k] - b[k]).abs();
                if off < 1e-6 || off > step + 1e-6 || (a[1 - k] - b[1 - k]).abs() < 8.0 * step {
                    continue;
                }
                let (wa, wb) = (world(view, a)[k], world(view, b)[k]);
                let (mut at_a, mut at_b) = (dimensioned(a), dimensioned(b));
                for (_, _, at) in faces.iter().filter(|(w, axis, _)| *w != v && *axis == shown[k]) {
                    at_a |= near(at, wa);
                    at_b |= near(at, wb);
                }
                // The end to move, and where to.
                let (from, to) = match (at_a, at_b) {
                    (true, false) => (b, { let mut q = b; q[k] = a[k]; q }),
                    (false, true) => (a, { let mut q = a; q[k] = b[k]; q }),
                    _ => continue,
                };
                for &j in &view.entities {
                    let e = &mut drawing.entities[j];
                    if e.layer != "0" {
                        continue;
                    }
                    if let Shape::Line { a, b } = e.shape {
                        let m = |p: Point| if dist(p, from) < 1e-6 { to } else { p };
                        e.shape = Shape::Line { a: m(a), b: m(b) };
                    }
                }
                break;
            }
        }
    }
}

/// Rounds each view's sizes to `step` mm, measured from the lowest corner of the view's outline: points to the
/// nearest step, circles' diameters and arcs' radii to the nearest step. A scan reads sizes to
/// about a pixel; drawings are dimensioned in round numbers, so 4.92 is 5.
pub fn round_views(drawing: &mut Drawing, layout: &crate::views::Layout, step: f64) {
    if step <= 0.0 {
        return;
    }
    let snap = |v: f64, o: f64| o + ((v - o) / step).round() * step;
    // Ends lying on a circle (an edge run smoothly into a boss, put there by `ends_onto_circles`):
    // which circle, to put them back on it once both are rounded.
    let circles: Vec<usize> = drawing.entities.iter().enumerate().filter(|(_, e)| e.layer == "0" && matches!(e.shape, Shape::Circle { .. })).map(|(i, _)| i).collect();
    let on_circle = |p: Point, entities: &[Entity]| {
        circles.iter().copied().find(|&c| matches!(entities[c].shape, Shape::Circle { centre, radius } if (dist(p, centre) - radius).abs() < 0.01))
    };
    let mut landed: Vec<(usize, Option<usize>, Option<usize>)> = Vec::new();
    for (i, e) in drawing.entities.iter().enumerate() {
        if e.layer != "0" || !matches!(e.shape, Shape::Line { .. } | Shape::Arc { .. }) {
            continue;
        }
        let g = geom_ends(&e.shape);
        if g.len() == 2 {
            let (a, b) = (on_circle(g[0], &drawing.entities), on_circle(g[1], &drawing.entities));
            if a.is_some() || b.is_some() {
                landed.push((i, a, b));
            }
        }
    }
    let joints = joints(&drawing.entities, drawing.precision.max(1e-6), step / 2.0);
    for view in &layout.views {
        // From the outline's lowest corner, not the view's: a hidden line's end stopping a
        // little past the outline would move every step with it.
        let o = outline_corner(drawing, view);
        let p = |q: Point| [snap(q[0], o[0]), snap(q[1], o[1])];
        let r = |v: f64| (((2.0 * v) / step).round() * step / 2.0).max(step / 2.0);
        for &i in &view.entities {
            let e = &mut drawing.entities[i];
            e.shape = match std::mem::replace(&mut e.shape, Shape::Other(String::new())) {
                Shape::Line { a, b } => Shape::Line { a: p(a), b: p(b) },
                Shape::Circle { centre, radius } => Shape::Circle { centre: p(centre), radius: r(radius) },
                // Arcs are fillets and rounded ends, dimensioned by radius: R8, not a diameter.
                Shape::Arc { centre, radius, start, end } => Shape::Arc { centre: p(centre), radius: (radius / step).round().max(1.0) * step, start, end },
                other => other,
            };
        }
    }
    square_leaning(drawing, layout, step);
    // An arc's ends and the edge ends beside them meet exactly: each arc end takes the direction
    // of the nearest edge end (within one and a half steps: the centre, the radius and the edge
    // each rounded half a step their own way part them by up to 1.2), and that edge end moves onto
    // the arc. Without this, a fillet and its edges miss by a hair and the outline does not close.
    let arcs: Vec<usize> = drawing.entities.iter().enumerate().filter(|(_, e)| matches!(e.shape, Shape::Arc { .. }) && e.layer == "0").map(|(i, _)| i).collect();
    for i in arcs {
        let Shape::Arc { centre, radius, start, end } = drawing.entities[i].shape else { continue };
        let mut angles = [start, end];
        for angle in angles.iter_mut() {
            let p = [centre[0] + radius * angle.to_radians().cos(), centre[1] + radius * angle.to_radians().sin()];
            let mut best: Option<(usize, bool, f64)> = None;
            for (j, e) in drawing.entities.iter().enumerate() {
                if let (Shape::Line { a, b }, "0") = (&e.shape, e.layer.as_str()) {
                    for (is_a, q) in [(true, *a), (false, *b)] {
                        let d = dist(p, q);
                        if d <= 1.5 * step && best.is_none_or(|x| d < x.2) {
                            best = Some((j, is_a, d));
                        }
                    }
                }
            }
            if let Some((j, is_a, _)) = best {
                let Shape::Line { a, b } = drawing.entities[j].shape else { continue };
                let q = if is_a { a } else { b };
                *angle = (q[1] - centre[1]).atan2(q[0] - centre[0]).to_degrees().rem_euclid(360.0);
                let on = [centre[0] + radius * angle.to_radians().cos(), centre[1] + radius * angle.to_radians().sin()];
                // Every edge end at that corner moves with it (a boss's side and a web's edge
                // meeting where a fillet starts), or they would part.
                for e in drawing.entities.iter_mut().filter(|e| e.layer == "0") {
                    if let Shape::Line { a, b } = e.shape {
                        e.shape = Shape::Line { a: if a == q { on } else { a }, b: if b == q { on } else { b } };
                    }
                }
            }
        }
        drawing.entities[i].shape = Shape::Arc { centre, radius, start: angles[0], end: angles[1] };
    }
    // Ends that lay on a circle go back onto it: a line's straight out from the centre, an arc's
    // kept through its other end and its middle.
    for (i, a, b) in landed {
        let onto = |p: Point, c: Option<usize>| match c.map(|c| &drawing.entities[c].shape) {
            Some(&Shape::Circle { centre, radius }) if dist(p, centre) > 1e-9 => {
                let d = dist(p, centre);
                [centre[0] + radius * (p[0] - centre[0]) / d, centre[1] + radius * (p[1] - centre[1]) / d]
            }
            _ => p,
        };
        drawing.entities[i].shape = match drawing.entities[i].shape {
            Shape::Line { a: p, b: q } => Shape::Line { a: onto(p, a), b: onto(q, b) },
            Shape::Arc { centre, radius, start, end } => {
                let at = |t: f64| [centre[0] + radius * t.to_radians().cos(), centre[1] + radius * t.to_radians().sin()];
                let mid = at(start + (end - start).rem_euclid(360.0) / 2.0);
                arc_through_three(onto(at(start), a), mid, onto(at(end), b)).unwrap_or(Shape::Arc { centre, radius, start, end })
            }
            ref other => other.clone(),
        };
    }
    rejoin(&mut drawing.entities, &joints);
    // A scrap shorter than half a step rounds to nothing, and would be a third end at a corner.
    drawing.entities.retain(|e| !matches!(e.shape, Shape::Line { a, b } if a == b));
    // A corner diagonal small enough to slip through before rounds to a step at 45 degrees: at
    // under one and a half steps it is a rounded corner, not a chamfer (a scan cannot tell a
    // chamfer that small from one).
    square_corners(&mut drawing.entities, step * 1.5, true);
}

/// The part's joints before rounding: sets of (entity, which end) meeting within `tol`, a line
/// shorter than `short` (rounding takes it to nothing) joining its two ends' sets into one.
fn joints(entities: &[Entity], tol: f64, short: f64) -> Vec<Vec<(usize, usize)>> {
    let mut slots: Vec<(usize, usize, Point)> = Vec::new();
    for (i, e) in entities.iter().enumerate() {
        if e.layer != "0" || !matches!(e.shape, Shape::Line { .. } | Shape::Arc { .. }) {
            continue;
        }
        for (k, p) in geom_ends(&e.shape).into_iter().enumerate().take(2) {
            slots.push((i, k, p));
        }
    }
    // Sorted along x, each end meets those within `tol` after it.
    let mut order: Vec<usize> = (0..slots.len()).collect();
    order.sort_by(|&a, &b| slots[a].2[0].total_cmp(&slots[b].2[0]));
    let mut parent: Vec<usize> = (0..slots.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for (n, &a) in order.iter().enumerate() {
        for &b in &order[n + 1..] {
            if slots[b].2[0] - slots[a].2[0] > tol {
                break;
            }
            if dist(slots[a].2, slots[b].2) < tol {
                let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
                parent[ra] = rb;
            }
        }
    }
    // A short line's two ends: one joint.
    for n in 0..slots.len() {
        if slots[n].1 == 0 && matches!(entities[slots[n].0].shape, Shape::Line { a, b } if dist(a, b) < short) {
            if let Some(m) = (0..slots.len()).find(|&m| slots[m].0 == slots[n].0 && slots[m].1 == 1) {
                let (ra, rb) = (root(&mut parent, n), root(&mut parent, m));
                parent[ra] = rb;
            }
        }
    }
    let mut sets: HashMap<usize, Vec<(usize, usize)>> = HashMap::default();
    for n in 0..slots.len() {
        let r = root(&mut parent, n);
        sets.entry(r).or_default().push((slots[n].0, slots[n].1));
    }
    let mut out: Vec<Vec<(usize, usize)>> = sets.into_values().filter(|s| s.iter().filter(|(i, _)| matches!(entities[*i].shape, Shape::Arc { .. })).count() >= 1 && s.len() >= 2).collect();
    out.sort();
    out
}

/// After rounding, each joint with an arc in it meets at one point again: the end of its biggest
/// arc (its radius rounded to a step, as dimensioned), lines' ends moved there and other arcs
/// bent through it (kept through their other end and middle). Rounded each its own way, a
/// fillet and the arc beside it miss by up to a step, and the outline would not close.
fn rejoin(entities: &mut [Entity], joints: &[Vec<(usize, usize)>]) {
    let end_of = |s: &Shape, k: usize| geom_ends(s).get(k).copied();
    for set in joints {
        let anchor = set.iter().filter_map(|&(i, k)| match entities[i].shape {
            Shape::Arc { radius, .. } => Some((radius, i, k)),
            _ => None,
        }).max_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, ai, ak)) = anchor else { continue };
        let Some(target) = end_of(&entities[ai].shape, ak) else { continue };
        for &(i, k) in set {
            if i == ai {
                continue;
            }
            entities[i].shape = match entities[i].shape {
                Shape::Line { a, b } => if k == 0 { Shape::Line { a: target, b } } else { Shape::Line { a, b: target } },
                Shape::Arc { centre, radius, start, end } => {
                    let at = |t: f64| [centre[0] + radius * t.to_radians().cos(), centre[1] + radius * t.to_radians().sin()];
                    let (p0, p1) = (at(start), at(end));
                    let mid = at(start + (end - start).rem_euclid(360.0) / 2.0);
                    let (q0, q1) = if k == 0 { (target, p1) } else { (p0, target) };
                    if dist(q0, p0) + dist(q1, p1) < 1e-9 {
                        continue;
                    }
                    arc_through_three(q0, mid, q1).unwrap_or(Shape::Arc { centre, radius, start, end })
                }
                ref other => other.clone(),
            };
        }
    }
}

/// Grey pixels (0 black to 255 white), with the resolution the file gives, if any.
pub(crate) fn decode(bytes: &[u8]) -> Result<(usize, usize, Vec<u8>, Option<f64>), ReadError> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        let mut d = jpeg_decoder::Decoder::new(bytes);
        let px = d.decode().map_err(|e| ReadError::Malformed(format!("the JPEG does not decode: {e}")))?;
        let info = d.info().ok_or_else(|| ReadError::Malformed("the JPEG has no image".into()))?;
        let (w, h) = (info.width as usize, info.height as usize);
        let grey = match info.pixel_format {
            jpeg_decoder::PixelFormat::L8 => px,
            jpeg_decoder::PixelFormat::L16 => px.chunks(2).map(|c| c[0]).collect(),
            jpeg_decoder::PixelFormat::RGB24 => px.chunks(3).map(|c| luma(c[0], c[1], c[2])).collect(),
            jpeg_decoder::PixelFormat::CMYK32 => px.chunks(4).map(|c| 255 - c[3].max(((c[0] as u16 + c[1] as u16 + c[2] as u16) / 3) as u8)).collect(),
        };
        return Ok((w, h, grey, jfif_dpi(bytes)));
    }
    let mut decoder = png::Decoder::new(bytes);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| ReadError::Malformed(format!("the PNG does not decode: {e}")))?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut buf).map_err(|e| ReadError::Malformed(format!("the PNG does not decode: {e}")))?;
    let (w, h) = (frame.width as usize, frame.height as usize);
    let data = &buf[..frame.buffer_size()];
    let grey: Vec<u8> = match frame.color_type {
        png::ColorType::Grayscale => data.to_vec(),
        // Transparent pixels are paper.
        png::ColorType::GrayscaleAlpha => data.chunks(2).map(|c| 255 - ((255 - c[0] as u16) * c[1] as u16 / 255) as u8).collect(),
        png::ColorType::Rgb => data.chunks(3).map(|c| luma(c[0], c[1], c[2])).collect(),
        png::ColorType::Rgba => data.chunks(4).map(|c| 255 - ((255 - luma(c[0], c[1], c[2]) as u16) * c[3] as u16 / 255) as u8).collect(),
        png::ColorType::Indexed => return Err(ReadError::Malformed("the PNG's palette did not expand".into())),
    };
    let dpi = reader.info().pixel_dims.filter(|d| d.unit == png::Unit::Meter && d.xppu > 0).map(|d| d.xppu as f64 * 0.0254);
    Ok((w, h, grey, dpi))
}

fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000) as u8
}

/// A JPEG's resolution from its JFIF header, when it gives one in dots per inch or centimetre.
fn jfif_dpi(bytes: &[u8]) -> Option<f64> {
    let at = bytes.windows(5).take(64).position(|w| w == b"JFIF\0")?;
    let units = *bytes.get(at + 7)?;
    let x = u16::from_be_bytes([*bytes.get(at + 8)?, *bytes.get(at + 9)?]) as f64;
    match units {
        1 if x > 1.0 => Some(x),
        2 if x > 1.0 => Some(x * 2.54),
        _ => None,
    }
}

/// Half the size, each pixel the darkest of the four it covers, so thin lines survive.
fn halve(w: usize, h: usize, grey: &[u8]) -> (usize, usize, Vec<u8>) {
    let (nw, nh) = (w / 2, h / 2);
    let mut out = vec![255u8; nw * nh];
    for y in 0..nh {
        for x in 0..nw {
            let i = 2 * y * w + 2 * x;
            out[y * nw + x] = grey[i].min(grey[i + 1]).min(grey[i + w]).min(grey[i + w + 1]);
        }
    }
    (nw, nh, out)
}

/// Ink (true) from paper by Otsu's threshold: the grey level that best splits the histogram in two.
fn threshold(grey: &[u8]) -> Vec<bool> {
    let mut hist = [0u64; 256];
    for &g in grey {
        hist[g as usize] += 1;
    }
    let total = grey.len() as f64;
    let sum: f64 = hist.iter().enumerate().map(|(i, &c)| i as f64 * c as f64).sum();
    let (mut sum_b, mut w_b, mut best, mut level) = (0.0, 0.0, 0.0, 128usize);
    for (t, &c) in hist.iter().enumerate() {
        w_b += c as f64;
        if w_b == 0.0 {
            continue;
        }
        let w_f = total - w_b;
        if w_f == 0.0 {
            break;
        }
        sum_b += t as f64 * c as f64;
        let (m_b, m_f) = (sum_b / w_b, (sum - sum_b) / w_f);
        let between = w_b * w_f * (m_b - m_f).powi(2);
        if between > best {
            best = between;
            level = t;
        }
    }
    grey.iter().map(|&g| (g as usize) <= level).collect()
}

/// Thin lines printed lighter than the threshold: a hairline that falls between two rows (or
/// columns) of pixels is two light greys, neither dark enough to be ink alone, though together
/// they hold as much ink as a dark pixel (a dimension line on a drawing saved at a low
/// resolution). The darker of each such pair is made ink (and as dark as ink), where the paper is clear on both sides
/// of it and the pair runs on along the line, so a line is found where a speck is not.
fn faint_lines(ink: &mut [bool], grey: &mut [u8], w: usize, h: usize, black: f64, white: f64) {
    let range = white - black;
    if range <= 0.0 || w < 4 || h < 4 {
        return;
    }
    let dark = |i: usize| (white - grey[i] as f64).max(0.0);
    let clear = |i: usize| !ink[i] && dark(i) < 0.25 * range;
    // For a pair across axis (0: one above the other, the line running across; 1: side by side,
    // the line running up), whether the pixel at i is the darker of a faint pair.
    let pair = |i: usize, step: usize| -> bool {
        if ink[i] || dark(i) < 0.25 * range {
            return false;
        }
        [(i + step, i.wrapping_sub(step)), (i.wrapping_sub(step), i + step)].iter().any(|&(q, beyond)| {
            let far = if q > i { q + step } else { q.wrapping_sub(step) };
            q < ink.len() && beyond < ink.len() && far < ink.len() && !ink[q] && dark(q) <= dark(i) && dark(i) + dark(q) >= 0.5 * range && clear(beyond) && clear(far)
        })
    };
    // Straight runs of such pairs, at least `run` pixels long with gaps of a pixel at most:
    // a level or upright hairline.
    let run = 12;
    let mut add = Vec::new();
    for (step, outer, inner, at) in [(w, h, w, Box::new(|o: usize, k: usize| o * w + k) as Box<dyn Fn(usize, usize) -> usize>), (1, w, h, Box::new(|o: usize, k: usize| k * w + o))] {
        for o in 2..outer - 2 {
            let mut start: Option<usize> = None;
            let mut last = 0;
            let mut found: Vec<usize> = Vec::new();
            for k in 2..=inner - 2 {
                let hit = k < inner - 2 && pair(at(o, k), step);
                if hit {
                    if start.is_none() || k > last + 2 {
                        if let Some(s0) = start {
                            if last + 1 - s0 >= run {
                                add.extend(found.iter().copied());
                            }
                        }
                        start = Some(k);
                        found.clear();
                    }
                    last = k;
                    found.push(at(o, k));
                } else if k == inner - 2 || start.is_some_and(|_| k > last + 2) {
                    if let Some(s0) = start.take() {
                        if last + 1 - s0 >= run {
                            add.extend(found.iter().copied());
                        }
                    }
                    found.clear();
                }
            }
        }
    }
    // Ink as dark as the rest, for what is measured on the grey image after (dashes, widths).
    for i in add {
        ink[i] = true;
        grey[i] = black.round().clamp(0.0, 255.0) as u8;
    }
}

/// The ink's and the paper's grey levels: the middle of each side of the threshold.
fn levels(grey: &[u8], ink: &[bool]) -> (f64, f64) {
    let mut hist = [[0u64; 256]; 2];
    for (&g, &i) in grey.iter().zip(ink) {
        hist[i as usize][g as usize] += 1;
    }
    let median = |h: &[u64; 256]| {
        let total: u64 = h.iter().sum();
        let mut acc = 0;
        h.iter().position(|&c| {
            acc += c;
            acc * 2 >= total
        }).unwrap_or(0) as f64
    };
    (median(&hist[1]), median(&hist[0]))
}

/// A traced stroke's width at points along it, in pixels: how much ink there is across it,
/// summed along the normal (each sample's darkness between the paper's and the ink's levels),
/// out to where it meets paper on each side. Every other point, away from the ends.
fn stroke_widths(points: &[(usize, usize)], grey: &[u8], w: usize, h: usize, black: f64, white: f64) -> Vec<f64> {
    if points.len() < 7 || white - black < 20.0 {
        return Vec::new();
    }
    let dark = |x: f64, y: f64| -> f64 {
        if x < 0.0 || y < 0.0 || x >= (w - 1) as f64 || y >= (h - 1) as f64 {
            return 0.0;
        }
        let (xi, yi) = (x as usize, y as usize);
        let (fx, fy) = (x - xi as f64, y - yi as f64);
        let g = |a: usize, b: usize| grey[b * w + a] as f64;
        let v = (g(xi, yi) * (1.0 - fx) + g(xi + 1, yi) * fx) * (1.0 - fy) + (g(xi, yi + 1) * (1.0 - fx) + g(xi + 1, yi + 1) * fx) * fy;
        ((white - v) / (white - black)).clamp(0.0, 1.0)
    };
    let mut out = Vec::new();
    for i in (3..points.len() - 3).step_by(2) {
        let (a, b) = (points[i - 3], points[i + 3]);
        let (tx, ty) = (b.0 as f64 - a.0 as f64, b.1 as f64 - a.1 as f64);
        let len = tx.hypot(ty);
        if len < 1e-9 {
            continue;
        }
        let (nx, ny) = (-ty / len, tx / len);
        let (cx, cy) = (points[i].0 as f64, points[i].1 as f64);
        let mut sum = dark(cx, cy) * 0.25;
        for side in [-1.0, 1.0] {
            let mut t = 0.25;
            while t <= 6.0 {
                let v = dark(cx + side * t * nx, cy + side * t * ny);
                if v < 0.05 {
                    break;
                }
                sum += v * 0.25;
                t += 0.25;
            }
        }
        out.push(sum);
    }
    out
}

/// Each straight thick line moved to the middle of its ink: thinning leaves a stroke's skeleton up to a
/// pixel or two off the middle of a thick line (it peels one side first), which moves an edge by
/// a quarter of a millimetre at 200 dpi, enough to make a corner's fillet R7 for R8 when the
/// fillet is fitted tangent to its edges. Across the line's middle three fifths (away from
/// corners and junctions, where other strokes join its ink), the centre of the darkness along its
/// normal, out to where it meets paper on each side (as in `stroke_widths`); the line moves to a
/// straight fit of those offsets along it, each end at most a pixel and a half. Lines `px` points per pixel, at least 20
/// pixels long; image `h` pixels high; ends within `tol` meet.
fn centre_lines(entities: &mut [Entity], grey: &[u8], w: usize, h: usize, black: f64, white: f64, px: f64, tol: f64) {
    if white - black < 20.0 {
        return;
    }
    let dark = |x: f64, y: f64| -> f64 {
        if x < 0.0 || y < 0.0 || x >= (w - 1) as f64 || y >= (h - 1) as f64 {
            return 0.0;
        }
        let (xi, yi) = (x as usize, y as usize);
        let (fx, fy) = (x - xi as f64, y - yi as f64);
        let g = |a: usize, b: usize| grey[b * w + a] as f64;
        let v = (g(xi, yi) * (1.0 - fx) + g(xi + 1, yi) * fx) * (1.0 - fy) + (g(xi, yi + 1) * (1.0 - fx) + g(xi + 1, yi + 1) * fx) * fy;
        ((white - v) / (white - black)).clamp(0.0, 1.0)
    };
    // Points to pixels (image y down) and back.
    let to_px = |p: Point| [p[0] / px, (h - 1) as f64 - p[1] / px];
    // What meets each line's ends (of its own weight: an extension line may start at an
    // outline's corner): a line that meets one other line at an end keeps meeting it (the end
    // moves to where the two lines cross); one meeting an arc, or more than one line, at an end is
    // not moved.
    let ends: Vec<(usize, usize, Point)> = entities
        .iter()
        .enumerate()
        .flat_map(|(i, e)| geom_ends(&e.shape).into_iter().enumerate().map(move |(k, p)| (i, k, p)))
        .collect();
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    let cell = |p: Point| ((p[0] / tol).floor() as i64, (p[1] / tol).floor() as i64);
    for (n, &(_, _, p)) in ends.iter().enumerate() {
        grid.entry(cell(p)).or_default().push(n);
    }
    let partners = |i: usize, p: Point| -> Vec<usize> {
        let (cx, cy) = cell(p);
        let mut out = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &n in grid.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    if ends[n].0 != i && entities[ends[n].0].layer == entities[i].layer && dist(ends[n].2, p) <= tol {
                        out.push(n);
                    }
                }
            }
        }
        out
    };
    let is_line = |i: usize| matches!(entities[i].shape, Shape::Line { .. });
    let mut moved: Vec<(usize, Point, Point)> = Vec::new();
    let mut joints: Vec<(usize, usize, usize, usize)> = Vec::new(); // (line, its end, other line, its end)
    for (i, e) in entities.iter().enumerate() {
        // Outlines only: thin dashes moved one by one would no longer line up to be joined.
        let Shape::Line { a, b } = e.shape else { continue };
        if e.layer != "0" {
            continue;
        }
        let (pa_, pb_) = (partners(i, a), partners(i, b));
        if pa_.len() > 1 || pb_.len() > 1 || pa_.iter().chain(&pb_).any(|&n| !is_line(ends[n].0)) {
            continue;
        }
        let (pa, pb) = (to_px(a), to_px(b));
        let len = dist(pa, pb);
        if len < 20.0 {
            continue;
        }
        let (tx, ty) = ((pb[0] - pa[0]) / len, (pb[1] - pa[1]) / len);
        let (nx, ny) = (-ty, tx);
        let mut offs: Vec<(f64, f64)> = Vec::new(); // (along the line, offset)
        let mut s = 0.2 * len;
        while s <= 0.8 * len {
            let (cx, cy) = (pa[0] + tx * s, pa[1] + ty * s);
            let (mut sum, mut moment) = (dark(cx, cy), 0.0);
            for side in [-1.0, 1.0] {
                let mut t = 0.25;
                while t <= 6.0 {
                    let v = dark(cx + side * t * nx, cy + side * t * ny);
                    if v < 0.05 {
                        break;
                    }
                    sum += v;
                    moment += v * side * t;
                    t += 0.25;
                }
            }
            if sum > 0.5 {
                offs.push((s, moment / sum));
            }
            s += 2.0;
        }
        if offs.len() < 5 {
            continue;
        }
        // The offset along the line, a straight fit (so a line joined from pieces a pixel apart
        // comes out level), after setting aside offsets far from the middle one (a crossing).
        let mut sorted: Vec<f64> = offs.iter().map(|o| o.1).collect();
        sorted.sort_by(f64::total_cmp);
        let mid = sorted[sorted.len() / 2];
        let kept: Vec<(f64, f64)> = offs.into_iter().filter(|o| (o.1 - mid).abs() <= 1.0).collect();
        let n = kept.len() as f64;
        if n < 5.0 {
            continue;
        }
        let (ms, mo) = (kept.iter().map(|o| o.0).sum::<f64>() / n, kept.iter().map(|o| o.1).sum::<f64>() / n);
        let var = kept.iter().map(|o| (o.0 - ms).powi(2)).sum::<f64>();
        let slope = if var > 0.0 { kept.iter().map(|o| (o.0 - ms) * (o.1 - mo)).sum::<f64>() / var } else { 0.0 };
        let (off_a, off_b) = ((mo - slope * ms).clamp(-1.5, 1.5), (mo + slope * (len - ms)).clamp(-1.5, 1.5));
        // Back to points: image y runs down.
        let shift = |off: f64| [off * nx * px, -off * ny * px];
        let (sa, sb) = (shift(off_a), shift(off_b));
        moved.push((i, [a[0] + sa[0], a[1] + sa[1]], [b[0] + sb[0], b[1] + sb[1]]));
        for (k, p) in [(0usize, &pa_), (1, &pb_)] {
            if let Some(&n) = p.first() {
                joints.push((i, k, ends[n].0, ends[n].1));
            }
        }
    }
    for (i, a, b) in moved {
        entities[i].shape = Shape::Line { a, b };
    }
    // Each joint: both ends where the two lines cross, or for lines in line, half way between.
    for (i, k, j, m) in joints {
        let (Shape::Line { a: a1, b: b1 }, Shape::Line { a: a2, b: b2 }) = (entities[i].shape.clone(), entities[j].shape.clone()) else { continue };
        let (d1, d2) = ([b1[0] - a1[0], b1[1] - a1[1]], [b2[0] - a2[0], b2[1] - a2[1]]);
        let den = d1[0] * d2[1] - d1[1] * d2[0];
        let (l1, l2) = (d1[0].hypot(d1[1]), d2[0].hypot(d2[1]));
        let (e1, e2) = (if k == 0 { a1 } else { b1 }, if m == 0 { a2 } else { b2 });
        let at = if den.abs() > (20f64.to_radians()).sin() * l1 * l2 {
            let t = ((a2[0] - a1[0]) * d2[1] - (a2[1] - a1[1]) * d2[0]) / den;
            [a1[0] + d1[0] * t, a1[1] + d1[1] * t]
        } else {
            [(e1[0] + e2[0]) / 2.0, (e1[1] + e2[1]) / 2.0]
        };
        if dist(at, e1) > 3.0 * tol || dist(at, e2) > 3.0 * tol {
            continue;
        }
        let set = |shape: &mut Shape, end: usize| {
            if let Shape::Line { a, b } = shape {
                if end == 0 { *a = at } else { *b = at }
            }
        };
        set(&mut entities[i].shape, k);
        set(&mut entities[j].shape, m);
    }
}

/// Clears solid areas from the ink: wherever ink lies deeper than `deep` pixels from the paper
/// (wider than any drawn line), that area, out to its edges, is shading, not lines. Its pixels go
/// to paper, in `grey` too, so lines beside it are measured without it. Returns how many such
/// areas there were.
fn remove_fills(ink: &mut [bool], grey: &mut [u8], w: usize, h: usize, deep: f64, white: f64) -> usize {
    let depth = distance(ink, w, h);
    let limit = (3.0 * deep) as u16;
    let core: Vec<bool> = depth.iter().map(|&d| d > limit).collect();
    if !core.iter().any(|&c| c) {
        return 0;
    }
    // Out from the core to the area's edge: every ink pixel within the core's own depth of it.
    let not_core: Vec<bool> = core.iter().map(|c| !c).collect();
    let to_core = distance(&not_core, w, h);
    let mut areas = 0;
    let mut seen = vec![false; w * h];
    for start in 0..w * h {
        if !core[start] || seen[start] {
            continue;
        }
        areas += 1;
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            for (dx, dy) in [(1isize, 0isize), (-1, 0), (0, 1), (0, -1)] {
                let (xx, yy) = (x as isize + dx, y as isize + dy);
                if xx < 0 || yy < 0 || xx >= w as isize || yy >= h as isize {
                    continue;
                }
                let j = yy as usize * w + xx as usize;
                if core[j] && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
    }
    let reach = limit.saturating_add(6);
    for i in 0..w * h {
        if ink[i] && to_core[i] <= reach {
            ink[i] = false;
            grey[i] = white as u8;
        }
    }
    areas
}

/// Each ink pixel's distance to the paper, in thirds of a pixel (the 3-4 chamfer distance).
fn distance(ink: &[bool], w: usize, h: usize) -> Vec<u16> {
    let big = u16::MAX / 2;
    let mut d: Vec<u16> = ink.iter().map(|&b| if b { big } else { 0 }).collect();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if d[i] == 0 {
                continue;
            }
            let mut v = d[i];
            if x > 0 { v = v.min(d[i - 1] + 3) }
            if y > 0 {
                v = v.min(d[i - w] + 3);
                if x > 0 { v = v.min(d[i - w - 1] + 4) }
                if x + 1 < w { v = v.min(d[i - w + 1] + 4) }
            }
            d[i] = v;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            if d[i] == 0 {
                continue;
            }
            let mut v = d[i];
            if x + 1 < w { v = v.min(d[i + 1] + 3) }
            if y + 1 < h {
                v = v.min(d[i + w] + 3);
                if x + 1 < w { v = v.min(d[i + w + 1] + 4) }
                if x > 0 { v = v.min(d[i + w - 1] + 4) }
            }
            d[i] = v;
        }
    }
    d
}

/// A chain cut where its stroke changes between thin and thick (`split` between them), each
/// side holding for at least 6 samples (12 pixels).
fn split_by_weight(c: Chain, grey: &[u8], w: usize, h: usize, black: f64, white: f64, split: f64) -> Vec<Chain> {
    let samples = stroke_widths(&c.points, grey, w, h, black, white);
    if samples.len() < 12 {
        return vec![c];
    }
    // Runs of samples on one side of the split; a short run is noise and joins its neighbour.
    let mut runs: Vec<(bool, usize, usize)> = Vec::new(); // (thick, first sample, past the last)
    for (k, &wd) in samples.iter().enumerate() {
        let thick = wd >= split;
        match runs.last_mut() {
            Some(r) if r.0 == thick => r.2 = k + 1,
            _ => runs.push((thick, k, k + 1)),
        }
    }
    let mut merged: Vec<(bool, usize, usize)> = Vec::new();
    for r in runs {
        match merged.last_mut() {
            Some(m) if r.2 - r.1 < 6 || m.0 == r.0 => m.2 = r.2,
            _ if r.2 - r.1 < 6 => merged.push((r.0, r.1, r.2)),
            _ => merged.push(r),
        }
    }
    // Merge again: a short first run takes its neighbour's side.
    let mut runs: Vec<(bool, usize, usize)> = Vec::new();
    for r in merged {
        match runs.last_mut() {
            Some(m) if m.0 == r.0 || m.2 - m.1 < 6 => {
                m.0 = if m.2 - m.1 < 6 { r.0 } else { m.0 };
                m.2 = r.2;
            }
            _ => runs.push(r),
        }
    }
    if runs.len() < 2 {
        return vec![c];
    }
    // Sample k is at point 3 + 2k; cut half way between runs, the cut point in both pieces.
    let mut cuts: Vec<usize> = runs.windows(2).map(|p| 3 + p[0].2 + p[1].1).collect();
    cuts.dedup();
    let mut out = Vec::new();
    let mut from = 0;
    for cut in cuts.into_iter().chain(std::iter::once(c.points.len() - 1)) {
        if cut > from {
            out.push(Chain { points: c.points[from..=cut].to_vec(), closed: false });
        }
        from = cut;
    }
    out
}

/// A short thick line pointing at a circle's centre from its edge, its other end free: the tip of
/// a diameter's leader, whose arrowhead thickened it. It goes with the leader (thin).
fn leader_stubs_on_circles(entities: &mut [Entity], short: f64, tol: f64) {
    let circles: Vec<(Point, f64)> = entities.iter().filter(|e| e.layer == "0").filter_map(|e| match e.shape {
        Shape::Circle { centre, radius } => Some((centre, radius)),
        _ => None,
    }).collect();
    let thick_ends: Vec<Point> = entities.iter().filter(|e| e.layer == "0").filter_map(|e| match e.shape {
        Shape::Line { a, b } => Some([a, b]),
        _ => None,
    }).flatten().collect();
    for e in entities.iter_mut().filter(|e| e.layer == "0") {
        let Shape::Line { a, b } = e.shape else { continue };
        let len = dist(a, b);
        if len >= short || len < 1e-9 {
            continue;
        }
        let free = |p: Point| thick_ends.iter().filter(|q| dist(**q, p) < tol).count() <= 1;
        let stub = circles.iter().any(|&(c, r)| {
            [(a, b), (b, a)].iter().any(|&(on, off)| {
                let radial = {
                    let (u, v) = ([off[0] - on[0], off[1] - on[1]], [on[0] - c[0], on[1] - c[1]]);
                    let lv = v[0].hypot(v[1]);
                    lv > 1e-9 && ((u[0] * v[1] - u[1] * v[0]) / (len * lv)).abs() < 30f64.to_radians().sin()
                };
                (dist(on, c) - r).abs() < tol && dist(off, c) > r && radial && free(off)
            })
        });
        if stub {
            e.layer = THIN.into();
        }
    }
}

/// Short thick lines bent between the ends of a level and an upright edge are a fillet traced in
/// pieces (where a leader's arrowhead touches it, or extension lines running on from the edges
/// meet it near its ends): they become the arc tangent to both edges through the pieces' points,
/// and the edges reach its ends. Thick scraps shorter than `short` / 4 that touch nothing go, and
/// then thick scraps shorter than `short` / 2 left hanging by one end by such a fillet, or shorter than `short`
/// from a point along a fillet just made to nothing (the stub of an arrowhead on the fillet). `short`: the longest a piece may be; `tol`: how near ends meet.
fn fillets_from_bends(entities: &mut Vec<Entity>, short: f64, tol: f64) {
    let thick = |e: &Entity| e.layer == "0" && e.style == Style::Solid;
    let line = |e: &Entity| match e.shape {
        Shape::Line { a, b } => Some((a, b)),
        _ => None,
    };
    // Long level or upright edges: (index, the end, the other end).
    let mut edge_ends: Vec<(usize, Point, Point)> = Vec::new();
    for (i, e) in entities.iter().enumerate().filter(|(_, e)| thick(e)) {
        let Some((a, b)) = line(e) else { continue };
        let len = dist(a, b);
        if len >= short && ((a[0] - b[0]).abs() < 0.02 * len || (a[1] - b[1]).abs() < 0.02 * len) {
            edge_ends.push((i, a, b));
            edge_ends.push((i, b, a));
        }
    }
    let shorts: Vec<usize> = (0..entities.len()).filter(|&i| thick(&entities[i]) && line(&entities[i]).is_some_and(|(a, b)| dist(a, b) < short)).collect();
    let mut drop = vec![false; entities.len()];
    let mut moves: Vec<(usize, Point, Point)> = Vec::new();
    let mut arcs: Vec<Entity> = Vec::new();
    for &(e1, p1, far1) in &edge_ends {
        for &(e2, p2, far2) in &edge_ends {
            if e1 >= e2 || drop[e1] || drop[e2] {
                continue;
            }
            // Square to each other.
            let (u1, u2) = ([far1[0] - p1[0], far1[1] - p1[1]], [far2[0] - p2[0], far2[1] - p2[1]]);
            if (u1[0] * u2[0] + u1[1] * u2[1]).abs() > 0.05 * dist(p1, far1) * dist(p2, far2) {
                continue;
            }
            // A path of short lines p1 → ... → p2 (breadth first, up to 12 lines).
            let find = |from: Point| shorts.iter().copied().filter(|&s| !drop[s]).filter_map(|s| {
                let (a, b) = line(&entities[s])?;
                if dist(a, from) < tol { Some((s, b)) } else if dist(b, from) < tol { Some((s, a)) } else { None }
            }).collect::<Vec<_>>();
            if dist(p1, p2) > 4.0 * short {
                continue;
            }
            let mut paths: Vec<(Vec<usize>, Vec<Point>)> = find(p1).into_iter().map(|(s, m)| (vec![s], vec![p1, m])).collect();
            let mut path: Option<(Vec<usize>, Vec<Point>)> = None;
            for _ in 0..12 {
                if let Some(done) = paths.iter().find(|(_, pts)| dist(*pts.last().unwrap(), p2) < tol) {
                    path = Some(done.clone());
                    break;
                }
                let mut next = Vec::new();
                for (used, pts) in &paths {
                    for (s, m) in find(*pts.last().unwrap()) {
                        if !used.contains(&s) && next.len() < 64 {
                            let mut u = used.clone();
                            u.push(s);
                            let mut q = pts.clone();
                            q.push(m);
                            next.push((u, q));
                        }
                    }
                }
                if next.is_empty() {
                    break;
                }
                paths = next;
            }
            let Some((pieces, bend)) = path else { continue };
            if pieces.len() < 2 {
                continue;
            }
            // The corner where the edges' lines meet, and the fillet through the bend.
            let (l1, l2) = (dist(p1, far1), dist(p2, far2));
            let (d1, d2) = ([u1[0] / l1, u1[1] / l1], [u2[0] / l2, u2[1] / l2]);
            // p1 + t d1 = p2 + s d2.
            let den = d1[0] * d2[1] - d1[1] * d2[0];
            if den.abs() < 1e-9 {
                continue;
            }
            let t = ((p2[0] - p1[0]) * d2[1] - (p2[1] - p1[1]) * d2[0]) / den;
            let corner = [p1[0] + t * d1[0], p1[1] + t * d1[1]];
            // The radius each point of the bend says: the circle tangent to both edges' lines
            // (centre corner + r (d1 + d2)) through it; their middle value, and every point on
            // that circle.
            let sum = [d1[0] + d2[0], d1[1] + d2[1]];
            let mut radii: Vec<f64> = bend
                .iter()
                .filter_map(|p| {
                    let q = [p[0] - corner[0], p[1] - corner[1]];
                    let qs = q[0] * sum[0] + q[1] * sum[1];
                    // A point on an edge's line (a tangent point) gives zero, or a hair under.
                    let disc = qs * qs - (q[0] * q[0] + q[1] * q[1]);
                    (qs > 0.0).then(|| qs + disc.max(0.0).sqrt())
                })
                .collect();
            if radii.len() < bend.len() {
                continue;
            }
            radii.sort_by(f64::total_cmp);
            // Tangent to both edges' lines: centre corner + r (d1 + d2). The radius: the middle
            // of those the points say. When the points do not all lie on that circle (the corner
            // moves with any error in where the edges were traced, and a radius worked out from
            // it through the bend's middle 2.4 times as much), the circle through the bend's
            // inner points fitted freely, when there are three or more (the end points are where
            // something else meets the fillet, which pulls them in).
            let r_corner = radii[radii.len() / 2];
            let free = if bend.len() >= 5 { fit_circle(&bend[1..bend.len() - 1]).map(|f| f.1) } else { None };
            let on = |r: f64| {
                let c = [corner[0] + sum[0] * r, corner[1] + sum[1] * r];
                (r >= tol && r <= dist(corner, far1) && r <= dist(corner, far2) && bend.iter().all(|&p| (dist(p, c) - r).abs() <= 2.0 * tol)).then_some((r, c))
            };
            let Some((r, c)) = on(r_corner).or_else(|| free.and_then(on)) else { continue };
            let t1 = [corner[0] + d1[0] * r, corner[1] + d1[1] * r];
            let t2 = [corner[0] + d2[0] * r, corner[1] + d2[1] * r];
            let ang = |p: Point| (p[1] - c[1]).atan2(p[0] - c[0]).to_degrees().rem_euclid(360.0);
            let (a1, a2) = (ang(t1), ang(t2));
            // The quarter turn between them, counter-clockwise.
            let (start, end) = if (a2 - a1).rem_euclid(360.0) <= 180.0 { (a1, a2) } else { (a2, a1) };
            for &s in &pieces {
                drop[s] = true;
            }
            moves.push((e1, p1, t1));
            moves.push((e2, p2, t2));
            arcs.push(Entity { shape: Shape::Arc { centre: c, radius: r, start, end }, layer: "0".into(), style: Style::Solid });
        }
    }
    for (i, from, to) in moves {
        if let Shape::Line { a, b } = &mut entities[i].shape {
            if dist(*a, from) < 1e-9 { *a = to } else if dist(*b, from) < 1e-9 { *b = to }
        }
    }
    // Scraps: short thick lines touching nothing at either end. Not a dash (in a drawing of one
    // weight, its hidden lines' dashes are thick): one with another short line in line with it a
    // gap of up to three times its length away.
    let ends: Vec<Point> = entities.iter().enumerate().filter(|(i, e)| !drop[*i] && thick(e)).flat_map(|(_, e)| geom_ends(&e.shape)).collect();
    let dash = |i: usize, a: Point, b: Point| {
        let l = dist(a, b).max(1e-9);
        let dir = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
        let off = |t: Point| ((t[0] - a[0]) * dir[1] - (t[1] - a[1]) * dir[0]).abs();
        shorts.iter().any(|&k| {
            k != i && line(&entities[k]).is_some_and(|(p, q)| off(p) < tol && off(q) < tol && [p, q].iter().any(|t| dist(*t, a).min(dist(*t, b)) <= 3.0 * l))
        })
    };
    for i in 0..entities.len() {
        if drop[i] || !thick(&entities[i]) {
            continue;
        }
        if let Some((a, b)) = line(&entities[i]) {
            let alone = |p: Point| ends.iter().filter(|q| dist(**q, p) < tol).count() <= 1;
            if dist(a, b) < short / 4.0 && alone(a) && alone(b) && !dash(i, a, b) {
                drop[i] = true;
            }
        }
    }
    // Then scraps hanging by one end, until none are left (a stub of two pieces).
    for _ in 0..3 {
        let ends: Vec<Point> = entities.iter().enumerate().filter(|(i, e)| !drop[*i] && thick(e)).flat_map(|(_, e)| geom_ends(&e.shape)).chain(arcs.iter().flat_map(|e| geom_ends(&e.shape))).collect();
        let mut changed = false;
        for i in 0..entities.len() {
            if drop[i] || !thick(&entities[i]) {
                continue;
            }
            if let Some((a, b)) = line(&entities[i]) {
                let alone = |p: Point| ends.iter().filter(|q| dist(**q, p) < tol).count() <= 1;
                // On a fillet just made, along it (not at its end): an arrowhead's stub.
                let on_fillet = |p: Point| {
                    arcs.iter().any(|e| match e.shape {
                        Shape::Arc { centre, radius, .. } => (dist(p, centre) - radius).abs() < 2.0 * tol && geom_ends(&e.shape).iter().all(|q| dist(*q, p) >= tol),
                        _ => false,
                    })
                };
                let len = dist(a, b);
                // Near a fillet just made: a dash elsewhere also hangs by one end.
                let by_fillet = arcs.iter().any(|e| match e.shape {
                    Shape::Arc { centre, radius, .. } => [a, b].iter().any(|&p| (dist(p, centre) - radius).abs() < short),
                    _ => false,
                });
                let hanging = len < short / 2.0 && (alone(a) || alone(b)) && by_fillet;
                let stub = len < short && ((on_fillet(a) && alone(b)) || (on_fillet(b) && alone(a)));
                if hanging || stub {
                    drop[i] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut k = 0;
    entities.retain(|_| {
        k += 1;
        !drop[k - 1]
    });
    entities.extend(arcs);
}

/// The ends of a line or an arc.
fn geom_ends(shape: &Shape) -> Vec<Point> {
    match *shape {
        Shape::Line { a, b } => vec![a, b],
        Shape::Arc { centre, radius, start, end } => {
            let at = |d: f64| [centre[0] + radius * d.to_radians().cos(), centre[1] + radius * d.to_radians().sin()];
            vec![at(start), at(end)]
        }
        _ => Vec::new(),
    }
}

/// A closed ring of eight or more short lines whose corners all lie on a circle is that circle:
/// a hole whose outline was traced in pieces (where centre lines and leaders cross it) and
/// fitted piece by piece as lines. `tol`: how near ends must be to meet; `px`: a pixel.
fn circles_from_polygons(entities: &mut Vec<Entity>, tol: f64, px: f64) {
    let lines: Vec<usize> = (0..entities.len()).filter(|&i| matches!(entities[i].shape, Shape::Line { .. })).collect();
    let ends = |i: usize| match entities[i].shape {
        Shape::Line { a, b } => [a, b],
        _ => [[f64::NAN; 2]; 2],
    };
    // Each line end's partners: the other lines with an end within `tol`.
    let mut grid: HashMap<(i64, i64), Vec<(usize, usize)>> = HashMap::default();
    let cell = |p: Point| ((p[0] / tol).floor() as i64, (p[1] / tol).floor() as i64);
    for &i in &lines {
        for (k, p) in ends(i).iter().enumerate() {
            grid.entry(cell(*p)).or_default().push((i, k));
        }
    }
    let partners = |i: usize, k: usize| -> Vec<(usize, usize)> {
        let p = ends(i)[k];
        let (cx, cy) = cell(p);
        let mut out = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &(j, m) in grid.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    if j != i && dist(ends(j)[m], p) <= tol {
                        out.push((j, m));
                    }
                }
            }
        }
        out
    };
    let mut used = vec![false; entities.len()];
    let mut replace: Vec<(Vec<usize>, Point, f64)> = Vec::new();
    for &start in &lines {
        if used[start] {
            continue;
        }
        // Walk on from the start's second end while each end meets exactly one other line of
        // its weight (a centre line's dash may end on a corner of a hole's ring).
        let mut ring = vec![start];
        let (mut cur, mut end) = (start, 1usize);
        let closed = loop {
            let next: Vec<(usize, usize)> = partners(cur, end).into_iter().filter(|&(j, _)| entities[j].layer == entities[start].layer).collect();
            if next.len() != 1 {
                break false;
            }
            let (j, m) = next[0];
            if j == start {
                break m == 0;
            }
            if ring.contains(&j) || ring.len() > 200 {
                break false;
            }
            ring.push(j);
            cur = j;
            end = 1 - m;
        };
        if !closed || ring.len() < 8 {
            continue;
        }
        let pts: Vec<Point> = ring.iter().flat_map(|&i| ends(i)).collect();
        let longest = ring.iter().map(|&i| dist(ends(i)[0], ends(i)[1])).fold(0.0, f64::max);
        if let Some((c, r, rms)) = fit_circle(&pts) {
            // Corners on the circle, and no side long enough to be a straight edge of its own (a
            // small ring of eight, rounded to a coarse scan's pixels, can have a side 1.2 times
            // its radius).
            if r > 4.0 * px && rms < (1.5 * px).max(0.03 * r) && longest < 1.2 * r {
                for &i in &ring {
                    used[i] = true;
                }
                replace.push((ring, c, r));
            }
        }
    }
    if replace.is_empty() {
        return;
    }
    let circles: Vec<Entity> = replace
        .iter()
        .map(|(ring, c, r)| Entity { shape: Shape::Circle { centre: *c, radius: *r }, layer: entities[ring[0]].layer.clone(), style: Style::Solid })
        .collect();
    let mut k = 0;
    entities.retain(|_| {
        k += 1;
        !used[k - 1]
    });
    entities.extend(circles);
}

/// Short thin lines within 12 degrees of level or upright are made so, about their middles:
/// the dashes of hidden and centre lines. A dash is only a few pixels long, so a pixel's jitter
/// at its ends tilts it by several degrees, and dashes at different tilts are not joined into one
/// line. Lines shorter than a pixel (scraps left at a dash's end) go.
fn level_dashes(entities: &mut Vec<Entity>, longest: f64, px: f64) {
    entities.retain(|e| !(e.layer == THIN && matches!(e.shape, Shape::Line { a, b } if dist(a, b) < px)));
    for e in entities.iter_mut().filter(|e| e.layer == THIN) {
        let Shape::Line { a, b } = &mut e.shape else { continue };
        let len = dist(*a, *b);
        if len > longest {
            continue;
        }
        let angle = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees().rem_euclid(180.0);
        let off = |target: f64| (angle - target).abs().min((angle - target - 180.0).abs());
        if off(0.0) <= 12.0 {
            let y = (a[1] + b[1]) / 2.0;
            a[1] = y;
            b[1] = y;
        } else if off(90.0) <= 12.0 {
            let x = (a[0] + b[0]) / 2.0;
            a[0] = x;
            b[0] = x;
        }
    }
}

/// Standard paper sizes, long side and short side, mm.
const PAGES: [(&str, f64, f64); 9] = [
    ("A4", 297.0, 210.0),
    ("A3", 420.0, 297.0),
    ("A2", 594.0, 420.0),
    ("A1", 841.0, 594.0),
    ("A0", 1189.0, 841.0),
    ("Letter", 279.4, 215.9),
    ("Tabloid", 431.8, 279.4),
    ("ANSI C", 558.8, 431.8),
    ("ANSI D", 863.6, 558.8),
];

/// The resolution of an image that is a whole standard page: its shape picks the family (A4 to
/// A0 all have the same shape, as do Letter and ANSI C, and Tabloid and ANSI D), and of those,
/// the size that makes its outlines (`thick_px` wide) nearest ISO 128's 0.5 mm, the outline
/// weight of the usual line group, with a little against each size bigger than A3 (scans are
/// mostly A4 and A3). None when the image is not a page's shape (to 1%).
fn page_dpi(w: usize, h: usize, thick_px: f64) -> Option<(f64, &'static str)> {
    let (long, short) = (w.max(h) as f64, w.min(h) as f64);
    let aspect = long / short;
    PAGES
        .iter()
        .enumerate()
        .filter(|(_, (_, l, s))| (aspect / (l / s) - 1.0).abs() < 0.01)
        .map(|(k, &(name, l, _))| {
            let dpi = long / (l / 25.4);
            let thick_mm = thick_px / dpi * 25.4;
            // A4, A3, Letter and Tabloid are the usual sizes; each step bigger counts against.
            let bigger = match k {
                0..=1 | 5..=6 => 0.0,
                2 | 7 => 1.0,
                3 | 8 => 2.0,
                _ => 3.0,
            };
            ((thick_mm / 0.5).ln().abs() + 0.1 * bigger, dpi, name)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, dpi, name)| (dpi, name))
}

/// The width between a drawing's thin and thick lines, when it has both: Otsu's split of the
/// stroke widths of its longer lines (weighted by length), used when the thick lines are at
/// least 1.4 times as wide as the thin.
fn two_weights(widths: &[(f64, usize)]) -> Option<f64> {
    let mut long: Vec<(f64, f64)> = widths.iter().filter(|w| w.1 >= 20).map(|&(w, n)| (w, n as f64)).collect();
    if long.len() < 4 {
        return None;
    }
    // Strokes far wider than the outlines are not lines (the edges of shading, clumps of hatching
    // or lettering): left out, so they do not pull the split up past the outlines. The outlines
    // are the heaviest peak of the widths, or the next peak above it, half as wide again to two
    // and a half times as wide (thin lines outweigh outlines on a busy sheet).
    let mut hist: crate::map::HashMap<i64, f64> = crate::map::HashMap::default();
    for &(w, n) in &long {
        *hist.entry((w * 4.0).round() as i64).or_insert(0.0) += n;
    }
    let mut bins: Vec<(i64, f64)> = hist.into_iter().collect();
    bins.sort_unstable_by_key(|b| b.0);
    let smooth = |k: usize| (k.saturating_sub(1)..(k + 2).min(bins.len())).filter(|&j| (bins[j].0 - bins[k].0).abs() <= 1).map(|j| bins[j].1).sum::<f64>();
    let peaks: Vec<(f64, f64)> = (0..bins.len()).map(|k| (bins[k].0 as f64 / 4.0, smooth(k))).collect();
    let (top, top_weight) = peaks.iter().cloned().fold((0.0, 0.0), |a, p| if p.1 > a.1 { p } else { a });
    let above = peaks.iter().filter(|p| p.0 >= top * 1.4 && p.0 <= top * 2.5).cloned().fold((0.0, 0.0), |a, p| if p.1 > a.1 { p } else { a });
    // The heaviest peak is the outlines itself when thin lines lie below it, at 1/2.5 to 1/1.4 of
    // its width: then a peak above it is the heavy edges of a shaded picture, not outlines.
    let below = peaks.iter().filter(|p| p.0 >= top / 2.5 && p.0 <= top / 1.4).map(|p| p.1).fold(0.0, f64::max);
    let outline = if above.1 >= 0.1 * top_weight && below < 0.25 * top_weight { above.0 } else { top };
    if outline > 0.0 {
        long.retain(|w| w.0 <= outline * 1.6);
        if long.len() < 4 {
            return None;
        }
        // Thin lines are about half the outlines' width (ISO 128): split among the strokes from
        // well under that up to the outlines first, so a crowd of hairlines (lettering, hatching
        // a fraction of a pixel wide in a coarse scan) does not draw the split down below the
        // dimension lines. Failing that, among them all.
        let near: Vec<(f64, f64)> = long.iter().copied().filter(|w| w.0 >= outline / 2.5).collect();
        if let Some(split) = otsu_split(&near) {
            return Some(split);
        }
    }
    otsu_split(&long)
}

/// The width splitting `widths` (width, length) into thin and thick, when the thick are at least
/// 1.4 times the thin and the thin are at least 8% of the length.
fn otsu_split(long: &[(f64, f64)]) -> Option<f64> {
    if long.len() < 4 {
        return None;
    }
    let mut candidates: Vec<f64> = long.iter().map(|w| w.0).collect();
    candidates.sort_by(f64::total_cmp);
    candidates.dedup();
    let total: f64 = long.iter().map(|w| w.1).sum();
    let mut best: Option<(f64, f64, f64, f64)> = None; // (between-class score, split, thin mean, thick mean)
    for k in 1..candidates.len() {
        let split = (candidates[k - 1] + candidates[k]) / 2.0;
        let (lo, hi): (Vec<&(f64, f64)>, Vec<&(f64, f64)>) = long.iter().partition(|w| w.0 < split);
        let (wl, wh) = (lo.iter().map(|w| w.1).sum::<f64>(), hi.iter().map(|w| w.1).sum::<f64>());
        if wl == 0.0 || wh == 0.0 {
            continue;
        }
        let (ml, mh) = (lo.iter().map(|w| w.0 * w.1).sum::<f64>() / wl, hi.iter().map(|w| w.0 * w.1).sum::<f64>() / wh);
        let score = wl * wh / (total * total) * (mh - ml).powi(2);
        if best.is_none_or(|b| score > b.0) {
            best = Some((score, split, ml, mh));
        }
    }
    let (_, split, thin, thick) = best?;
    // And the thin lines a real share of the drawing (dimensions, centre lines, hidden lines):
    // in a drawing of one weight, its lettering alone is a few in a hundred.
    let thin_share = long.iter().filter(|w| w.0 < split).map(|w| w.1).sum::<f64>() / total;
    (thick >= thin * 1.4 && thin_share >= 0.08).then_some(split)
}

/// Zhang and Suen's thinning: peels ink from its edges until each stroke is one pixel wide.
///
/// Each of its two sub-passes only looks again at pixels whose neighbourhood changed since that
/// sub-pass last looked at them, which gives exactly the same result as looking at every ink pixel
/// each time, without rescanning a solid area (shading, a filled shape) once per layer peeled.
fn thin(img: &mut [bool], w: usize, h: usize) {
    for i in 0..w * h {
        let (x, y) = (i % w, i / w);
        if img[i] && (x == 0 || y == 0 || x == w - 1 || y == h - 1) {
            img[i] = false;
        }
    }
    let ink: Vec<usize> = (0..w * h).filter(|&i| img[i]).collect();
    // To look at, for each sub-pass, and a flag saying a pixel is already in that list.
    let mut todo: [Vec<usize>; 2] = [ink.clone(), ink];
    let mut queued: [Vec<bool>; 2] = [img.to_vec(), img.to_vec()];
    let mut pass = 0usize;
    let mut quiet = 0; // sub-passes in a row that removed nothing
    while quiet < 2 {
        let list = std::mem::take(&mut todo[pass]);
        let mut remove = Vec::new();
        for &i in &list {
            queued[pass][i] = false;
            if !img[i] {
                continue;
            }
            // P2..P9, clockwise from north.
            let p = [img[i - w], img[i - w + 1], img[i + 1], img[i + w + 1], img[i + w], img[i + w - 1], img[i - 1], img[i - w - 1]];
            let b = p.iter().filter(|&&v| v).count();
            if !(2..=6).contains(&b) {
                continue;
            }
            let a = (0..8).filter(|&k| !p[k] && p[(k + 1) % 8]).count();
            if a != 1 {
                continue;
            }
            let ok = if pass == 0 { !(p[0] && p[2] && p[4]) && !(p[2] && p[4] && p[6]) } else { !(p[0] && p[2] && p[6]) && !(p[0] && p[4] && p[6]) };
            if ok {
                remove.push(i);
            }
        }
        for &i in &remove {
            img[i] = false;
        }
        // Their neighbours have changed: both sub-passes look at them again.
        for &i in &remove {
            for n in [i - w - 1, i - w, i - w + 1, i - 1, i + 1, i + w - 1, i + w, i + w + 1] {
                if img[n] {
                    for s in 0..2 {
                        if !queued[s][n] {
                            queued[s][n] = true;
                            todo[s].push(n);
                        }
                    }
                }
            }
        }
        quiet = if remove.is_empty() { quiet + 1 } else { 0 };
        pass = 1 - pass;
    }
}

/// The plain form of `thin`, looking at every ink pixel each sub-pass: the reference its tests
/// compare against.
#[cfg(test)]
fn thin_reference(img: &mut [bool], w: usize, h: usize) {
    let mut ink: Vec<usize> = (0..w * h).filter(|&i| img[i] && i % w > 0 && i % w < w - 1 && i / w > 0 && i / w < h - 1).collect();
    for i in 0..w * h {
        let (x, y) = (i % w, i / w);
        if img[i] && (x == 0 || y == 0 || x == w - 1 || y == h - 1) {
            img[i] = false;
        }
    }
    loop {
        let mut changed = false;
        for pass in 0..2 {
            let mut remove = Vec::new();
            for &i in &ink {
                if !img[i] {
                    continue;
                }
                let p = [img[i - w], img[i - w + 1], img[i + 1], img[i + w + 1], img[i + w], img[i + w - 1], img[i - 1], img[i - w - 1]];
                let b = p.iter().filter(|&&v| v).count();
                if !(2..=6).contains(&b) {
                    continue;
                }
                let a = (0..8).filter(|&k| !p[k] && p[(k + 1) % 8]).count();
                if a != 1 {
                    continue;
                }
                let ok = if pass == 0 { !(p[0] && p[2] && p[4]) && !(p[2] && p[4] && p[6]) } else { !(p[0] && p[2] && p[6]) && !(p[0] && p[4] && p[6]) };
                if ok {
                    remove.push(i);
                }
            }
            for &i in &remove {
                img[i] = false;
            }
            changed |= !remove.is_empty();
        }
        ink.retain(|&i| img[i]);
        if !changed {
            break;
        }
    }
}

struct Chain {
    points: Vec<(usize, usize)>,
    closed: bool,
}

/// The thinned image's lines as chains of pixels between ends and junctions, and its closed
/// loops (a circle) as chains of their own. Neighbours are taken 4-connected where they can be,
/// so a staircase of pixels is one line, not a run of junctions.
fn trace(img: &[bool], w: usize, h: usize) -> Vec<Chain> {
    let at = |x: isize, y: isize| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && img[y as usize * w + x as usize];
    let neighbours = |i: usize| -> Vec<usize> {
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        let mut out = Vec::with_capacity(4);
        for (dx, dy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
            if at(x + dx, y + dy) {
                out.push((y + dy) as usize * w + (x + dx) as usize);
            }
        }
        // A diagonal only when no straight neighbour already links the two.
        for (dx, dy) in [(1, -1), (1, 1), (-1, 1), (-1, -1)] {
            if at(x + dx, y + dy) && !at(x + dx, y) && !at(x, y + dy) {
                out.push((y + dy) as usize * w + (x + dx) as usize);
            }
        }
        out
    };
    let pixels: Vec<usize> = (0..w * h).filter(|&i| img[i]).collect();
    let mut degree: HashMap<usize, usize> = HashMap::with_capacity_and_hasher(pixels.len(), Default::default());
    for &i in &pixels {
        degree.insert(i, neighbours(i).len());
    }
    let is_node = |i: usize| degree.get(&i).is_some_and(|&d| d != 2);
    let mut used: HashMap<(usize, usize), bool> = HashMap::default();
    let key = |a: usize, b: usize| (a.min(b), a.max(b));
    let mut chains = Vec::new();
    let px = |i: usize| (i % w, i / w);
    // From every end or junction, along each way out not yet walked.
    for &start in pixels.iter().filter(|&&i| is_node(i)) {
        for first in neighbours(start) {
            if used.contains_key(&key(start, first)) {
                continue;
            }
            let mut chain = vec![px(start)];
            let (mut prev, mut cur) = (start, first);
            used.insert(key(prev, cur), true);
            loop {
                chain.push(px(cur));
                if is_node(cur) {
                    break;
                }
                let Some(next) = neighbours(cur).into_iter().find(|&n| n != prev && !used.contains_key(&key(cur, n))) else { break };
                used.insert(key(cur, next), true);
                prev = cur;
                cur = next;
            }
            chains.push(Chain { points: chain, closed: false });
        }
    }
    // What is left are loops with no ends: circles and other closed curves.
    for &start in &pixels {
        if is_node(start) {
            continue;
        }
        let Some(first) = neighbours(start).into_iter().find(|&n| !used.contains_key(&key(start, n))) else { continue };
        let mut chain = vec![px(start)];
        let (mut prev, mut cur) = (start, first);
        used.insert(key(prev, cur), true);
        while cur != start {
            chain.push(px(cur));
            let Some(next) = neighbours(cur).into_iter().find(|&n| n != prev && !used.contains_key(&key(cur, n))) else { break };
            used.insert(key(cur, next), true);
            prev = cur;
            cur = next;
        }
        chains.push(Chain { points: chain, closed: cur == start });
    }
    chains
}

/// The circle that best fits the points (Kåsa's least squares), with the points' RMS distance
/// from it.
pub(crate) fn fit_circle(pts: &[Point]) -> Option<(Point, f64, f64)> {
    let n = pts.len() as f64;
    let (mx, my) = (pts.iter().map(|p| p[0]).sum::<f64>() / n, pts.iter().map(|p| p[1]).sum::<f64>() / n);
    let (mut suu, mut svv, mut suv, mut suuu, mut svvv, mut suvv, mut svuu) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for p in pts {
        let (u, v) = (p[0] - mx, p[1] - my);
        suu += u * u;
        svv += v * v;
        suv += u * v;
        suuu += u * u * u;
        svvv += v * v * v;
        suvv += u * v * v;
        svuu += v * u * u;
    }
    let det = suu * svv - suv * suv;
    if det.abs() < 1e-12 {
        return None;
    }
    let (bu, bv) = (0.5 * (suuu + suvv), 0.5 * (svvv + svuu));
    let uc = (bu * svv - bv * suv) / det;
    let vc = (suu * bv - suv * bu) / det;
    let c = [uc + mx, vc + my];
    let r = (uc * uc + vc * vc + (suu + svv) / n).sqrt();
    let rms = (pts.iter().map(|p| ((p[0] - c[0]).hypot(p[1] - c[1]) - r).powi(2)).sum::<f64>() / n).sqrt();
    Some((c, r, rms))
}

/// One chain as shapes: a circle, an arc, or straight lines.
/// `min_fillet`: the smallest fillet radius looked for inside a line (in the points' units).
pub(crate) fn fit(pts: &[Point], closed: bool, px: f64, min_fillet: f64) -> Vec<Entity> {
    // A line ending where it starts (traced round to a junction, as an outline is where a
    // leader's arrowhead touches it) is a loop; so is a closed line. Where one starts in a round
    // (turning there, over ten traced points either side, by between 3 and 40 degrees: a corner
    // turns more, a straight edge less), the round is cut in two where it starts and ends, and
    // neither half has edges both sides to be found from. It is traced from the middle of its
    // longest straight stretch too, and that kept if it finds more rounds with no more straight
    // pieces.
    let looped = !closed && pts.len() > 8 && dist(pts[0], pts[pts.len() - 1]) <= 1.5 * px;
    let starts_in_round = (closed || looped) && pts.len() > 40 && {
        let n = pts.len() - usize::from(looped);
        let (a, b, c) = (pts[n - 11], pts[0], pts[10]);
        let (u, w) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
        let bend = (u[0] * w[1] - u[1] * w[0]).atan2(u[0] * w[0] + u[1] * w[1]).abs().to_degrees();
        (3.0..40.0).contains(&bend)
    };
    let here = fit_from(pts, closed, px, min_fillet);
    if !starts_in_round {
        return here;
    }
    let body = if looped || dist(pts[0], pts[pts.len() - 1]) < 1e-9 { &pts[..pts.len() - 1] } else { pts };
    let idx = douglas_peucker_indices(body, 1.0 * px);
    let Some(w) = idx.windows(2).max_by(|a, b| dist(body[a[0]], body[a[1]]).total_cmp(&dist(body[b[0]], body[b[1]]))) else { return here };
    if w[1] <= w[0] + 2 || dist(body[w[0]], body[w[1]]) <= 20.0 * px {
        return here;
    }
    let mid = (w[0] + w[1]) / 2;
    let rotated: Vec<Point> = body[mid..].iter().chain(body[..mid].iter()).copied().collect();
    let there = fit_from(&rotated, true, px, min_fillet);
    let count = |v: &[Entity]| (v.iter().filter(|e| matches!(e.shape, Shape::Arc { .. })).count(), v.iter().filter(|e| matches!(e.shape, Shape::Line { .. })).count());
    let ((arcs_here, lines_here), (arcs_there, lines_there)) = (count(&here), count(&there));
    if arcs_there > arcs_here && lines_there <= lines_here { there } else { here }
}

/// One chain as shapes, traced from its first point: see `fit`.
fn fit_from(pts: &[Point], closed: bool, px: f64, min_fillet: f64) -> Vec<Entity> {
    let entity = |shape| Entity { shape, layer: "0".into(), style: Style::Solid };
    let simple = douglas_peucker(pts, 1.0 * px);
    let curved = simple.len() > 3;
    if curved || closed {
        if let Some((c, r, rms)) = fit_circle(pts) {
            // An arc: from the first point to the last, the way the middle goes.
            let ang = |p: Point| (p[1] - c[1]).atan2(p[0] - c[0]).to_degrees();
            let (a0, am, a1) = (ang(pts[0]), ang(pts[pts.len() / 2]), ang(pts[pts.len() - 1]));
            let ccw = (am - a0).rem_euclid(360.0) < (a1 - a0).rem_euclid(360.0);
            let (start, end) = if ccw { (a0, a1) } else { (a1, a0) };
            let sweep = if closed { 360.0 } else { (end - start).rem_euclid(360.0) };
            // Within about a pixel (thinning bends a line a little where others cross it), or
            // 2% of the radius for big circles: in proportion to how far round an arc goes (a
            // long straight edge and its round corner, traced as one, fit a flat arc that well).
            if r > 2.0 * px && rms < (0.9 * px).max(r * 0.02 * (sweep / 180.0).min(1.0)) {
                if closed {
                    return vec![entity(Shape::Circle { centre: c, radius: r })];
                }
                if sweep > 15.0 && sweep < 345.0 {
                    return vec![entity(Shape::Arc { centre: c, radius: r, start: start.rem_euclid(360.0), end: end.rem_euclid(360.0) })];
                }
            }
        }
    }
    // Straight segments, with fillets found between them.
    let idx = douglas_peucker_indices(pts, 1.0 * px);
    let mut vertices: Vec<Point> = idx.iter().map(|&i| pts[i]).collect();
    if closed && vertices.first() != vertices.last() {
        vertices.push(vertices[0]);
    }
    let mut idx = idx;
    if closed {
        idx.push(idx[0]);
    }
    let mut fillets = find_fillets(pts, &idx, &vertices, px, min_fillet);
    fillets.extend(find_curves(pts, &idx, &vertices, px, min_fillet, &fillets));
    let mut out: Vec<Entity> = Vec::new();
    let mut k = 0;
    let mut start = vertices[0];
    while k + 1 < vertices.len() {
        if let Some(f) = fillets.iter().find(|f| f.first == k) {
            // The edge before ends at the first tangent point; the arc; the edge after starts at
            // the second.
            if let Some(last) = out.last_mut() {
                if let Shape::Line { a, .. } = last.shape {
                    last.shape = Shape::Line { a, b: f.t1 };
                } else if dist(start, f.t1) > 1e-9 {
                    // One arc of an S after the other: each ends on its own circle, a fraction
                    // of a pixel apart, and a scrap of line joins them.
                    out.push(entity(Shape::Line { a: start, b: f.t1 }));
                }
            }
            out.push(entity(Shape::Arc { centre: f.centre, radius: f.radius, start: f.start, end: f.end }));
            start = f.t2;
            k = f.last + 1;
            continue;
        }
        let end = vertices[k + 1];
        if dist(start, end) > 0.5 * px {
            out.push(entity(Shape::Line { a: start, b: end }));
        }
        start = end;
        k += 1;
    }
    out
}

/// Curves inside a simplified line that are not a fillet between two long edges (those are found
/// from the edges, and a run at a traced line's end may be one): a run of two or more short
/// segments turning the same way, then turning the other way along two more short segments at
/// either end: each arc of an S (a reverse curve, as a textbook's R12 into R3 is). The circle fitted to the run's pixels
/// is taken when they lie within about two thirds of a pixel of it, it is at least `min_r` and no
/// bigger than a short segment's reach allows, and it turns between 30 and 200 degrees, no step
/// of it bending over 50 degrees (a corner, not a round). The arc runs between the points of the
/// circle nearest the run's ends, which the lines either side then reach (two arcs of an S are
/// joined by a scrap of line, a fraction of a pixel long). Runs overlapping a fillet already found (`taken`) are left to it.
fn find_curves(pts: &[Point], idx: &[usize], v: &[Point], px: f64, min_r: f64, taken: &[Fillet]) -> Vec<Fillet> {
    let segs = v.len().saturating_sub(1);
    let short = 20.0 * px;
    let len = |k: usize| dist(v[k], v[k + 1]);
    // The way the line turns at vertex k (between segments k - 1 and k).
    let turn = |k: usize| {
        let (a, b) = ([v[k][0] - v[k - 1][0], v[k][1] - v[k - 1][1]], [v[k + 1][0] - v[k][0], v[k + 1][1] - v[k][1]]);
        let c = a[0] * b[1] - a[1] * b[0];
        // A sharp bend (over 50 degrees) is a corner, not a step along a round.
        let bend = c.atan2(a[0] * b[0] + a[1] * b[1]).abs();
        if c.abs() < 1e-9 * (len(k - 1) * len(k)).max(1e-12) || bend > 50f64.to_radians() { 0.0 } else { c.signum() }
    };
    let free = |k: usize| taken.iter().all(|f| k < f.first || k > f.last);
    let mut out = Vec::new();
    let mut k = 0;
    while k + 1 < segs {
        if !free(k) || len(k) > short {
            k += 1;
            continue;
        }
        // Grow the run while the segments stay short and the line keeps turning the same way.
        let mut m = k;
        let way = turn(k + 1);
        while m + 1 < segs && free(m + 1) && len(m + 1) <= short && way != 0.0 && turn(m + 1) == way {
            m += 1;
        }
        // A round between two long edges is a fillet, found later from the edges themselves (as
        // the arc tangent to both); only rounds with a short or curved neighbour are taken here.
        // Turning the other way into a short segment at either end: an S.
        // (Two short segments turning that way, not a stub's kink.)
        // (The bend between the two, the S's middle, may be none; or the arc before is the S's
        // other half, just found.)
        let before = (k >= 2 && len(k - 1) <= short && len(k - 2) <= short && turn(k) != way && turn(k - 1) == -way)
            || out.last().is_some_and(|f: &Fillet| f.last + 1 == k);
        let after = m + 2 < segs && len(m + 1) <= short && len(m + 2) <= short && turn(m + 1) != way && turn(m + 2) == -way;
        if m == k || !(before || after) {
            k += 1;
            continue;
        }
        let (a, b) = (idx[k], idx[m + 1]);
        let run: &[Point] = if a < b { &pts[a..=b] } else { &[] };
        let found = (run.len() >= 5).then(|| fit_circle(run)).flatten().and_then(|(c, r, rms)| {
            if r < min_r || r > 4.0 * short || rms > 0.7 * px {
                return None;
            }
            let on = |p: Point| {
                let d = dist(p, c).max(1e-12);
                [c[0] + (p[0] - c[0]) * r / d, c[1] + (p[1] - c[1]) * r / d]
            };
            let ang = |p: Point| (p[1] - c[1]).atan2(p[0] - c[0]).to_degrees();
            let (t1, t2) = (on(v[k]), on(v[m + 1]));
            let (a0, am, a1) = (ang(t1), ang(run[run.len() / 2]), ang(t2));
            let ccw = (am - a0).rem_euclid(360.0) < (a1 - a0).rem_euclid(360.0);
            let (start, end) = if ccw { (a0, a1) } else { (a1, a0) };
            let sweep = (end - start).rem_euclid(360.0);
            (30.0..=200.0).contains(&sweep).then_some(Fillet { first: k, last: m, centre: c, radius: r, start: start.rem_euclid(360.0), end: end.rem_euclid(360.0), t1, t2 })
        });
        match found {
            Some(f) => {
                out.push(f);
                k = m + 1;
            }
            None => k += 1,
        }
    }
    out
}

/// A fillet found inside a line: segments `first..=last` (of the simplified line) are the arc,
/// from tangent point `t1` to `t2`.
struct Fillet {
    first: usize,
    last: usize,
    centre: Point,
    radius: f64,
    start: f64,
    end: f64,
    t1: Point,
    t2: Point,
}

/// Fillets inside a simplified line: a short stretch (one or more segments) between two longer
/// straight edges. Each edge's own pixels give its line; the fillet is the arc tangent to both,
/// its centre on their bisector, and only its radius is fitted, to every pixel of the stretch.
/// It is taken when it fits those pixels better than the straight chamfer between the same two
/// edges would, and its radius is at least `min_r`.
fn find_fillets(pts: &[Point], idx: &[usize], v: &[Point], px: f64, min_r: f64) -> Vec<Fillet> {
    let segs = v.len().saturating_sub(1);
    let len = |k: usize| dist(v[k], v[k + 1]);
    let range = |k: usize| -> &[Point] {
        let (a, b) = (idx[k], idx[k + 1]);
        if a <= b { &pts[a..=b] } else { &pts[a..] }
    };
    let mut found: Vec<Fillet> = Vec::new();
    let mut k = 1;
    while k + 1 < segs {
        // The stretch: segments k..=m, each short against the edges either side.
        let mut m = k;
        let mut best: Option<Fillet> = None;
        // (Up to a dozen pieces: a big round, kept within a pixel, is traced as that many.)
        while m + 1 < segs && m < k + 12 {
            let stretch = dist(v[k], v[m + 1]);
            // Each edge at least as long as the stretch, enough pixels to fit its line.
            if len(k - 1) >= stretch.max(6.0 * px) && len(m + 1) >= stretch.max(6.0 * px) && stretch > 2.0 * px {
                if let Some(f) = tangent_fillet(&range(k - 1), &range(m + 1), pts, idx[k], idx[m + 1], px, min_r) {
                    best = Some(Fillet { first: k, last: m, ..f });
                    break;
                }
            }
            m += 1;
        }
        if let Some(f) = best {
            k = f.last + 2;
            found.push(f);
        } else {
            k += 1;
        }
    }
    found
}

/// The least-squares line through points: a point on it and its unit direction.
fn fit_line(p: &[Point]) -> Option<(Point, Point)> {
    let n = p.len() as f64;
    if p.len() < 2 {
        return None;
    }
    let (mx, my) = (p.iter().map(|q| q[0]).sum::<f64>() / n, p.iter().map(|q| q[1]).sum::<f64>() / n);
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for q in p {
        let (dx, dy) = (q[0] - mx, q[1] - my);
        sxx += dx * dx;
        syy += dy * dy;
        sxy += dx * dy;
    }
    let angle = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    Some(([mx, my], [angle.cos(), angle.sin()]))
}

/// The fillet tangent to the lines through `edge1` and `edge2` best fitting `pts[from..=to]`.
fn tangent_fillet(edge1: &[Point], edge2: &[Point], pts: &[Point], from: usize, to: usize, px: f64, min_r: f64) -> Option<Fillet> {
    let stretch: &[Point] = if from <= to { &pts[from..=to] } else { &pts[from..] };
    if stretch.len() < 4 {
        return None;
    }
    // Each edge's line from its own pixels, away from the stretch (its last fifth may already bend).
    let trim = |e: &[Point], at_end: bool| -> Vec<Point> {
        let cut = e.len() / 5;
        if at_end { e[..e.len() - cut].to_vec() } else { e[cut..].to_vec() }
    };
    let (p1, d1) = fit_line(&trim(edge1, true))?;
    let (p2, d2) = fit_line(&trim(edge2, false))?;
    // Where they cross, and the ways from there back along each edge.
    let cross = d1[0] * d2[1] - d1[1] * d2[0];
    if cross.abs() < 0.17 {
        return None; // within 10 degrees of parallel: no corner to round
    }
    let t = ((p2[0] - p1[0]) * d2[1] - (p2[1] - p1[1]) * d2[0]) / cross;
    let c = [p1[0] + d1[0] * t, p1[1] + d1[1] * t];
    let toward = |far: Point, d: Point| {
        let s = (far[0] - c[0]) * d[0] + (far[1] - c[1]) * d[1];
        if s >= 0.0 { d } else { [-d[0], -d[1]] }
    };
    let u1 = toward(edge1[0], d1);
    let u2 = toward(edge2[edge2.len() - 1], d2);
    let phi = (u1[0] * u2[0] + u1[1] * u2[1]).clamp(-1.0, 1.0).acos();
    if !(0.35..=2.8).contains(&phi) {
        return None;
    }
    let bis = { let b = [u1[0] + u2[0], u1[1] + u2[1]]; let l = b[0].hypot(b[1]); [b[0] / l, b[1] / l] };
    let centre = |r: f64| { let d = r / (phi / 2.0).sin(); [c[0] + bis[0] * d, c[1] + bis[1] * d] };
    let cost = |r: f64| stretch.iter().map(|p| (dist(*p, centre(r)) - r).powi(2)).sum::<f64>();
    // The radius, by golden-section search up to the stretch's own reach.
    let reach = stretch.iter().map(|p| dist(*p, c)).fold(0.0, f64::max) * 3.0;
    let (mut lo, mut hi) = (min_r * 0.5, reach.max(min_r));
    let g = 0.618_033_988_75;
    for _ in 0..60 {
        let (a, b) = (hi - g * (hi - lo), lo + g * (hi - lo));
        if cost(a) < cost(b) { hi = b } else { lo = a }
    }
    let r = (lo + hi) / 2.0;
    let rms = (cost(r) / stretch.len() as f64).sqrt();
    // The chamfer: the straight line across from the stretch's first pixel to its last.
    let (a, b) = (stretch[0], stretch[stretch.len() - 1]);
    let chord = dist(a, b).max(1e-12);
    let flat = (stretch.iter().map(|p| (((p[0] - a[0]) * (b[1] - a[1]) - (p[1] - a[1]) * (b[0] - a[0])) / chord).powi(2)).sum::<f64>() / stretch.len() as f64).sqrt();
    if r < min_r || rms > 1.0 * px || rms > 0.6 * flat {
        return None;
    }
    let tangent = r / (phi / 2.0).tan();
    let (t1, t2) = ([c[0] + u1[0] * tangent, c[1] + u1[1] * tangent], [c[0] + u2[0] * tangent, c[1] + u2[1] * tangent]);
    // The tangent points must lie on the edges' sides of the corner, within the edges.
    let ctr = centre(r);
    let ang = |p: Point| (p[1] - ctr[1]).atan2(p[0] - ctr[0]).to_degrees().rem_euclid(360.0);
    // The way round that passes through the stretch's middle: counter-clockwise from start to end.
    let mid = ang(stretch[stretch.len() / 2]);
    let (a1, a2) = (ang(t1), ang(t2));
    let through = |s: f64, e: f64| (mid - s).rem_euclid(360.0) <= (e - s).rem_euclid(360.0);
    let (start, end) = if through(a1, a2) { (a1, a2) } else { (a2, a1) };
    Some(Fillet { first: 0, last: 0, centre: ctr, radius: r, start, end, t1, t2 })
}

/// The pixels of the scan's long straight lines (at least `long` pixels), each carried on along
/// its own direction while there is ink (through the number it crosses, to where it really
/// ends), as wide as its stroke and a pixel more; and how wide the widest is, pixels.
fn straight_lines(chains: &[Chain], widths: &[(f64, usize)], ink: &[bool], w: usize, h: usize, long: f64) -> (Vec<bool>, usize) {
    let mut cut = vec![false; w * h];
    let mut widest: f64 = 0.0;
    let inked = |p: Point| {
        let (x, y) = (p[0].round(), p[1].round());
        x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h && ink[y as usize * w + x as usize]
    };
    for (c, &(width, _)) in chains.iter().zip(widths) {
        if c.points.len() < long as usize / 2 {
            continue;
        }
        let pts: Vec<Point> = c.points.iter().map(|&(x, y)| [x as f64, y as f64]).collect();
        let idx = douglas_peucker_indices(&pts, 1.0);
        for pair in idx.windows(2) {
            let (mut a, mut b) = (pts[pair[0]], pts[pair[1]]);
            let len = dist(a, b);
            if len < long {
                continue;
            }
            let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
            let n = [-u[1], u[0]];
            let on = |p: Point| inked(p) || inked([p[0] + n[0], p[1] + n[1]]) || inked([p[0] - n[0], p[1] - n[1]]);
            for (end, dir) in [(&mut b, 1.0), (&mut a, -1.0)] {
                let mut t = 1.0;
                while t <= long && on([end[0] + dir * t * u[0], end[1] + dir * t * u[1]]) {
                    t += 1.0;
                }
                *end = [end[0] + dir * (t - 1.0) * u[0], end[1] + dir * (t - 1.0) * u[1]];
            }
            let r = width / 2.0 + 1.0;
            widest = widest.max(2.0 * r);
            let (x0, x1) = ((a[0].min(b[0]) - r).floor().max(0.0) as usize, ((a[0].max(b[0]) + r).ceil() as usize).min(w - 1));
            let (y0, y1) = ((a[1].min(b[1]) - r).floor().max(0.0) as usize, ((a[1].max(b[1]) + r).ceil() as usize).min(h - 1));
            let l2 = dist(a, b).powi(2).max(1e-9);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let i = y * w + x;
                    if !ink[i] || cut[i] {
                        continue;
                    }
                    let p = [x as f64, y as f64];
                    let t = (((p[0] - a[0]) * (b[0] - a[0]) + (p[1] - a[1]) * (b[1] - a[1])) / l2).clamp(0.0, 1.0);
                    if dist(p, [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]) <= r {
                        cut[i] = true;
                    }
                }
            }
        }
    }
    (cut, widest.ceil() as usize + 1)
}

/// The ink's strokes: its thinned lines traced as chains, each chain's stroke width and pixel
/// count, the width between the drawing's two weights (if it has two), and the outlines' stroke
/// width in pixels.
fn strokes(ink: &[bool], grey: &[u8], w: usize, h: usize, black: f64, white: f64) -> (Vec<Chain>, Vec<(f64, usize)>, Option<f64>, f64) {
    let depth = distance(ink, w, h);
    let mut skel = ink.to_vec();
    thin(&mut skel, w, h);
    let chains = trace(&skel, w, h);
    drop(skel);

    // Each chain's stroke width: twice the distance from its middle to the paper, at its thinner
    // parts (30th percentile): an arrowhead on the end of a leader does not make the leader thick;
    // an outline is the same width all along.
    let mut chains: Vec<Chain> = chains.into_iter().filter(|c| c.points.len() >= 3).collect();
    // The width is measured across the stroke in the grey image, to a fraction of a pixel: at a
    // low resolution a thick line is two pixels and a thin one is one, which the ink alone cannot
    // tell apart (both are one pixel from the paper).
    let width_of = |c: &Chain| {
        let mut d: Vec<f64> = stroke_widths(&c.points, &grey, w, h, black, white);
        if d.is_empty() {
            let mut d: Vec<u16> = c.points.iter().map(|&(x, y)| depth[y * w + x]).collect();
            d.sort_unstable();
            return 2.0 * d[d.len() * 3 / 10] as f64 / 3.0;
        }
        d.sort_by(f64::total_cmp);
        d[d.len() * 3 / 10]
    };
    let mut widths: Vec<(f64, usize)> = chains.iter().map(|c| (width_of(c), c.points.len())).collect();
    // ISO 128: visible outlines thick, everything else (dimensions, text, hidden and centre lines)
    // thin. When the drawing has two weights, thin lines are marked to set aside after their
    // dashes are joined.
    // Strokes along the image's edge are cut in half there (a border running off the page):
    // left out when looking for the weights.
    let on_edge = |c: &Chain| c.points.iter().filter(|&&(x, y)| x < 3 || y < 3 || x + 3 >= w || y + 3 >= h).count() * 2 > c.points.len();
    let inside: Vec<(f64, usize)> = chains.iter().zip(&widths).filter(|(c, _)| !on_edge(c)).map(|(_, &wd)| wd).collect();
    let weights = two_weights(&inside);
    // A thick outline that runs on into a thin line without a break (an extension line leaving
    // a fillet along its tangent) is traced as one chain: split it where the width changes, so
    // the outline's part is not taken as thin with the rest.
    if let Some(split) = weights {
        let mut split_chains = Vec::with_capacity(chains.len());
        for c in chains {
            split_chains.extend(split_by_weight(c, &grey, w, h, black, white, split));
        }
        chains = split_chains;
        widths = chains.iter().map(|c| (width_of(c), c.points.len())).collect();
    }
    // A thin line touching an outline splits it there when it is traced (a radius dimension's
    // leader on a fillet). Where exactly two thick lines end at a pixel, they are one line again,
    // so a fillet is fitted whole.
    if let Some(split) = weights {
        rejoin_thick(&mut chains, &mut widths, split);
    }
    drop(depth);
    // The outlines' stroke width, in pixels: a fillet is well over twice it.
    let thick_px = {
        let mut t: Vec<f64> = widths.iter().filter(|w| weights.is_none_or(|s| w.0 >= s) && w.1 >= 20).map(|w| w.0).collect();
        t.sort_by(f64::total_cmp);
        t.get(t.len() / 2).copied().unwrap_or(3.0).max(2.0)
    };
    (chains, widths, weights, thick_px)
}

/// Scraps: an outline-weight stroke under `short` long touching nothing at either end (within
/// `tol`, nor along another line), as an arrowhead left behind when its leader was set aside, is
/// annotation.
fn loose_scraps(entities: &mut [Entity], short: f64, tol: f64) {
    let cell = |p: Point| ((p[0] / short).floor() as i64, (p[1] / short).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    for (i, e) in entities.iter().enumerate() {
        for seg in crate::geom::segments(&e.shape) {
            let (a, b) = (cell(seg[0]), cell(seg[1]));
            for x in a.0.min(b.0)..=a.0.max(b.0) {
                for y in a.1.min(b.1)..=a.1.max(b.1) {
                    grid.entry((x, y)).or_default().push(i);
                }
            }
        }
    }
    let mut scraps = Vec::new();
    for (i, e) in entities.iter().enumerate() {
        let Shape::Line { a, b } = e.shape else { continue };
        if e.layer != "0" || dist(a, b) >= short {
            continue;
        }
        let touched = |p: Point| {
            let (cx, cy) = cell(p);
            (cx - 1..=cx + 1).flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y))).filter_map(|k| grid.get(&k)).flatten().any(|&j| {
                j != i && matches!(entities[j].layer.as_str(), "0" | THIN) && crate::geom::segments(&entities[j].shape).iter().any(|s| crate::geom::distance(*s, [p, p]) < tol)
            })
        };
        if !touched(a) && !touched(b) {
            scraps.push(i);
        }
    }
    for i in scraps {
        entities[i].layer = THIN_ANNOTATION.into();
    }
}

/// Rounds too small to trace (an R3 at 1:2 is 1.5 mm on the paper), traced as a step of two or
/// three short strokes between two edges of the outline: the edges are run on to meet at the
/// corner and the strokes go, so a radius dimension on the corner fillets it cleanly (a step of
/// a millimetre or two left in the part leaves no room for the round). A single slanted stroke
/// is a chamfer and stays. `small`: how far the strokes may reach from the corner; ends within
/// `tol` meet.
fn sharpen_tiny_rounds(entities: &mut Vec<Entity>, small: f64, tol: f64) {
    let cell = |p: Point| ((p[0] / small).floor() as i64, (p[1] / small).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<(usize, usize)>> = HashMap::default();
    for (i, e) in entities.iter().enumerate() {
        if let (&Shape::Line { a, b }, true) = (&e.shape, e.layer == "0" && e.style == Style::Solid) {
            grid.entry(cell(a)).or_default().push((i, 0));
            grid.entry(cell(b)).or_default().push((i, 1));
        }
    }
    let ends = |e: &Entity| match e.shape {
        Shape::Line { a, b } => [a, b],
        _ => [[f64::NAN; 2]; 2],
    };
    let at = |entities: &[Entity], p: Point, not: usize| -> Vec<(usize, usize)> {
        let (cx, cy) = cell(p);
        let mut out = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &(j, k) in grid.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    if j != not && dist(ends(&entities[j])[k], p) <= tol {
                        out.push((j, k));
                    }
                }
            }
        }
        out
    };
    let mut gone = vec![false; entities.len()];
    let mut moves: Vec<(usize, usize, Point)> = Vec::new();
    for i in 0..entities.len() {
        let [a, b] = ends(&entities[i]);
        if gone[i] || !(entities[i].layer == "0" && entities[i].style == Style::Solid) || dist(a, b) < 2.0 * small {
            continue;
        }
        for (k, start) in [(0usize, a), (1usize, b)] {
            // Walk short strokes from this end, each meeting only the next, to a long edge.
            let mut chain: Vec<usize> = Vec::new();
            let (mut cur, mut p) = (i, start);
            let found = loop {
                let next = at(entities, p, cur);
                // (The edge it reaches can be in two pieces there, split where the stroke met it:
                // long pieces in line, both run on to the corner.)
                let long = |&(j, _): &(usize, usize)| {
                    let [ja, jb] = ends(&entities[j]);
                    dist(ja, jb) >= 2.0 * small
                };
                if next.len() == 2 && next.iter().all(long) && !chain.is_empty() {
                    let [p0, p1] = ends(&entities[next[0].0]);
                    let [q0, q1] = ends(&entities[next[1].0]);
                    let c = ((p1[0] - p0[0]) * (q1[1] - q0[1]) - (p1[1] - p0[1]) * (q1[0] - q0[0])).abs() / (dist(p0, p1) * dist(q0, q1));
                    if c < 0.05 && !next.iter().any(|&(j, _)| gone[j] || j == i) {
                        break Some(next);
                    }
                }
                if next.len() != 1 {
                    break None;
                }
                let (j, m) = next[0];
                let [ja, jb] = ends(&entities[j]);
                if gone[j] || chain.contains(&j) || j == i {
                    break None;
                }
                if dist(ja, jb) >= 2.0 * small {
                    break Some(vec![(j, m)]);
                }
                if chain.len() == 3 {
                    break None;
                }
                chain.push(j);
                cur = j;
                p = if m == 0 { jb } else { ja };
            };
            let Some(edge) = found else { continue };
            let (j, m) = edge[0];
            if chain.len() < 2 || (edge.len() == 1 && j < i) {
                continue;
            }
            // The two edges run on to meet, near the strokes, at a corner of 60 degrees or more.
            let [c, d] = ends(&entities[j]);
            let (p0, p1) = if k == 0 { (b, a) } else { (a, b) };
            let (q0, q1) = if m == 0 { (d, c) } else { (c, d) };
            let (u, v) = ([p1[0] - p0[0], p1[1] - p0[1]], [q1[0] - q0[0], q1[1] - q0[1]]);
            let cross = u[0] * v[1] - u[1] * v[0];
            let sin = cross.abs() / (dist(p0, p1) * dist(q0, q1));
            if sin < 0.85 {
                continue;
            }
            let t = ((q0[0] - p0[0]) * v[1] - (q0[1] - p0[1]) * v[0]) / cross;
            let x = [p0[0] + t * u[0], p0[1] + t * u[1]];
            let near = chain.iter().flat_map(|&c| ends(&entities[c])).all(|q| dist(q, x) < small) && dist(x, p1) < small && dist(x, q1) < small;
            if !near {
                continue;
            }
            for &c in &chain {
                gone[c] = true;
            }
            moves.push((i, k, x));
            for &(j, m) in &edge {
                moves.push((j, m, x));
            }
        }
    }
    for (i, k, x) in moves {
        if let Shape::Line { a, b } = &mut entities[i].shape {
            if k == 0 { *a = x } else { *b = x }
        }
    }
    let mut n = 0;
    entities.retain(|_| {
        n += 1;
        !gone[n - 1]
    });
}

/// Angles printed on a scan ("90°"): the arc by the number (it sweeps past the number, which sits
/// on it or beside it, inside or out), and the lines from its centre through its ends (the part's
/// edges, or their extension lines), as a PDF's angle is rebuilt. `tol`: a scan's pixel fuzz.
fn angles_from_numbers(entities: &[Entity], words: &[(String, Point, f64, f64)], taken: &[usize], tol: f64) -> (Vec<Entity>, Vec<usize>) {
    let lines: Vec<([Point; 2], bool)> = entities
        .iter()
        .filter_map(|e| match e.shape {
            Shape::Line { a, b } if dist(a, b) > 2.0 / pdf::MM_PER_PT => Some(([a, b], e.layer == "0")),
            _ => None,
        })
        .collect();
    let mut out = Vec::new();
    let mut used = Vec::new();
    let mut arc_used: Vec<usize> = Vec::new();
    for (k, (text, centre, _, height)) in words.iter().enumerate() {
        if taken.contains(&k) || !text.ends_with('°') {
            continue;
        }
        // The arc it is printed by: within one and a half heights of it, across its sweep.
        let best = entities
            .iter()
            .enumerate()
            .filter(|(i, e)| e.layer != "0" && !arc_used.contains(i) && matches!(e.shape, Shape::Arc { .. }))
            .filter_map(|(i, e)| {
                let Shape::Arc { centre: c, radius, start, end } = e.shape else { return None };
                let off = (dist(*centre, c) - radius).abs();
                let at = (centre[1] - c[1]).atan2(centre[0] - c[0]).to_degrees();
                let sweep = (end - start).rem_euclid(360.0);
                let into = (at - start).rem_euclid(360.0);
                let slack = (height / radius.max(1e-9)).to_degrees();
                (off < 1.5 * height && radius > *height && (into <= sweep + slack || into >= 360.0 - slack)).then_some((off, i, c, radius, start, end))
            })
            .min_by(|x, y| x.0.total_cmp(&y.0));
        let Some((_, i, c, r, start, end)) = best else { continue };
        let point = |t: f64| [c[0] + r * t.to_radians().cos(), c[1] + r * t.to_radians().sin()];
        let (a, b) = (point(start), point(end));
        // The line through the centre nearest each end's direction (the arc stops at its
        // arrowheads, short of the lines): the part's edge first, else an extension line; within
        // 25 degrees.
        let along = |e: Point| -> Option<[Point; 2]> {
            let want = (e[1] - c[1]).atan2(e[0] - c[0]);
            let turn = |l: &[Point; 2]| {
                let far = if dist(l[0], c) > dist(l[1], c) { l[0] } else { l[1] };
                let d = ((far[1] - c[1]).atan2(far[0] - c[0]) - want).rem_euclid(std::f64::consts::TAU);
                d.min(std::f64::consts::TAU - d)
            };
            let through = |l: &[Point; 2]| {
                let len = dist(l[0], l[1]);
                ((c[0] - l[0][0]) * (l[1][1] - l[0][1]) - (c[1] - l[0][1]) * (l[1][0] - l[0][0])).abs() / len < 2.0 * tol + 0.03 * r
            };
            lines.iter().filter(|(l, _)| through(l) && turn(l) < 25f64.to_radians()).min_by(|x, y| y.1.cmp(&x.1).then(turn(&x.0).total_cmp(&turn(&y.0)))).map(|x| x.0)
        };
        let (Some(la), Some(lb)) = (along(a), along(b)) else { continue };
        let mid = point(start + (end - start).rem_euclid(360.0) / 2.0);
        arc_used.push(i);
        used.push(k);
        out.push(Entity {
            shape: Shape::Dimension { kind: crate::dxf::DimensionKind::Angular, value: None, text: Some(text.clone()), at: Some(mid), from: None, to: None, angle: 0.0, lines: Some([la, lb]) },
            layer: pdf::DIMENSION_LAYER.into(),
            style: Style::Solid,
        });
    }
    (out, used)
}

/// A spur on the outline: a chain of solid strokes of the part, under `max` long in all, from a
/// free end to a straight edge it hangs off (two strokes at least three times `max` long running
/// on in line through where it meets them): a note's lettering touching an edge, traced as a
/// stroke hanging off it. The part's outline has no free ends, so it goes. Ends within `tol` are
/// one.
fn drop_spurs(entities: &mut Vec<Entity>, max: f64, tol: f64) {
    let cell = tol.max(1e-6);
    let key = |p: Point| ((p[0] / cell).round() as i64, (p[1] / cell).round() as i64);
    let strokes: Vec<(usize, Point, Point)> = entities
        .iter()
        .enumerate()
        .filter(|(_, e)| e.layer == "0" && e.style == Style::Solid)
        .filter_map(|(i, e)| match e.shape {
            Shape::Line { a, b } => Some((i, a, b)),
            _ => None,
        })
        .collect();
    // The strokes at each end, by its cell and the cells beside it (ends within `tol`).
    let mut at: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    for (s, &(_, a, b)) in strokes.iter().enumerate() {
        for p in [a, b] {
            at.entry(key(p)).or_default().push(s);
        }
    }
    let meeting = |p: Point| -> Vec<usize> {
        let (x, y) = key(p);
        let mut v: Vec<usize> = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &s in at.get(&(x + dx, y + dy)).into_iter().flatten() {
                    let (_, a, b) = strokes[s];
                    if (dist(a, p) <= tol || dist(b, p) <= tol) && !v.contains(&s) {
                        v.push(s);
                    }
                }
            }
        }
        v
    };
    let mut gone: Vec<usize> = Vec::new();
    for (s0, &(_, a, b)) in strokes.iter().enumerate() {
        for (free, next) in [(a, b), (b, a)] {
            if meeting(free).len() != 1 {
                continue;
            }
            // Walk the chain from the free end while it runs on through single joins.
            let (mut chain, mut len, mut from, mut here) = (vec![s0], dist(free, next), s0, next);
            let met = loop {
                if len >= max {
                    break false;
                }
                let others: Vec<usize> = meeting(here).into_iter().filter(|&s| s != from && !chain.contains(&s)).collect();
                match others.len() {
                    0 => break false,
                    1 => {
                        let (_, p, q) = strokes[others[0]];
                        let far = if dist(p, here) <= tol { q } else { p };
                        len += dist(here, far);
                        chain.push(others[0]);
                        from = others[0];
                        here = far;
                    }
                    // Two edges, each long, running on in line through where it meets them: a
                    // straight edge the spur hangs off.
                    2 => {
                        let dir = |s: usize| {
                            let (_, p, q) = strokes[s];
                            let far = if dist(p, here) <= tol { q } else { p };
                            let l = dist(here, far);
                            (l, [(far[0] - here[0]) / l.max(1e-12), (far[1] - here[1]) / l.max(1e-12)])
                        };
                        let ((l1, u1), (l2, u2)) = (dir(others[0]), dir(others[1]));
                        break l1 >= 3.0 * max && l2 >= 3.0 * max && u1[0] * u2[0] + u1[1] * u2[1] < -(5f64.to_radians().cos());
                    }
                    _ => break false,
                }
            };
            if met && len < max {
                gone.extend(chain.iter().map(|&s| strokes[s].0));
            }
        }
    }
    if gone.is_empty() {
        return;
    }
    gone.sort_unstable();
    gone.dedup();
    let mut k = 0;
    entities.retain(|_| {
        let keep = gone.binary_search(&k).is_err();
        k += 1;
        keep
    });
}

/// A radius's arrowhead, traced as a short stroke of the part where it meets its round (the ink
/// thick there): a line of the part running out along the leader from just by the round's tip,
/// no longer than an arrowhead (`arrow`), one end within `tol` of the tip. It is the leader's,
/// not the part's. (The outline's own short pieces at the tip run along the round, not out.)
fn arrowheads_off_rounds(entities: &mut [Entity], arrow: f64, tol: f64) {
    let tips: Vec<(Point, Point)> = entities
        .iter()
        .filter_map(|e| match e.shape {
            Shape::Dimension { kind: crate::dxf::DimensionKind::Radius, from: Some(c), to: Some(t), .. } if dist(c, t) > 1e-9 => Some((c, t)),
            _ => None,
        })
        .collect();
    for e in entities.iter_mut().filter(|e| e.layer == "0") {
        let Shape::Line { a, b } = e.shape else { continue };
        let l = dist(a, b);
        if l > arrow || l < 1e-9 {
            continue;
        }
        let along = tips.iter().any(|&(c, t)| {
            let r = dist(c, t);
            let u = [(t[0] - c[0]) / r, (t[1] - c[1]) / r];
            let (near, far) = if dist(a, t) < dist(b, t) { (a, b) } else { (b, a) };
            let w = [(far[0] - near[0]) / l, (far[1] - near[1]) / l];
            dist(near, t) < tol && (w[0] * u[0] + w[1] * u[1]).abs() > 15f64.to_radians().cos()
        });
        if along {
            e.layer = THIN_ANNOTATION.into();
        }
    }
}

/// An angle's lines, where an extension line carries a part's edge on past the part, become
/// that edge: the sketch holds the edge, not the extension line beyond it. An edge counts when it
/// lies along the line, within `tol` of it and 3 degrees of its direction.
fn angles_to_edges(entities: &mut [Entity], tol: f64) {
    let edges: Vec<[Point; 2]> = entities
        .iter()
        .filter(|e| e.layer == "0")
        .filter_map(|e| match e.shape {
            Shape::Line { a, b } => Some([a, b]),
            _ => None,
        })
        .collect();
    for e in entities.iter_mut() {
        let Shape::Dimension { kind: crate::dxf::DimensionKind::Angular, lines: Some(ref mut lines), .. } = e.shape else { continue };
        for line in lines.iter_mut() {
            if edges.contains(line) {
                continue;
            }
            let len = dist(line[0], line[1]);
            if len < 1e-9 {
                continue;
            }
            let u = [(line[1][0] - line[0][0]) / len, (line[1][1] - line[0][1]) / len];
            let off = |p: Point| ((p[0] - line[0][0]) * u[1] - (p[1] - line[0][1]) * u[0]).abs();
            let best = edges
                .iter()
                .filter(|l| {
                    let m = dist(l[0], l[1]);
                    let cos = ((l[1][0] - l[0][0]) * u[0] + (l[1][1] - l[0][1]) * u[1]).abs() / m.max(1e-9);
                    m > tol && cos > 3f64.to_radians().cos() && off(l[0]) < tol && off(l[1]) < tol
                })
                .min_by(|a, b| {
                    let near = |l: &[Point; 2]| dist(l[0], line[0]).min(dist(l[1], line[0])).min(dist(l[0], line[1])).min(dist(l[1], line[1]));
                    near(a).total_cmp(&near(b))
                });
            if let Some(edge) = best {
                *line = *edge;
            }
        }
    }
}

/// A hidden line's ends run on to the solid edges they stop short of, within `reach`: its first
/// and last dashes, fitted to the scan's ink, can end a part of a dash short of the edges the
/// hidden edge runs between (a countersink's cone, short at both ends, reads as no cone). An end
/// within `tol` of an edge already is left.
fn hidden_to_edges(entities: &mut Vec<Entity>, reach: f64, tol: f64) {
    // A solid scrap shorter than half `reach` at a hidden line's end is a piece of its
    // first dash, traced on its own: it goes.
    let hidden_ends: Vec<Point> = entities.iter().filter(|e| e.layer == "0" && e.style == Style::Hidden).flat_map(|e| geom_ends(&e.shape)).collect();
    entities.retain(|e| match e.shape {
        Shape::Line { a, b } if e.layer == "0" && e.style == Style::Solid && dist(a, b) < reach / 2.0 => !hidden_ends.iter().any(|h| dist(*h, a) < tol || dist(*h, b) < tol),
        _ => true,
    });
    let solid: Vec<[Point; 2]> = entities
        .iter()
        .filter(|e| e.layer == "0" && e.style == Style::Solid)
        .filter_map(|e| match e.shape {
            Shape::Line { a, b } => Some([a, b]),
            _ => None,
        })
        .collect();
    for e in entities.iter_mut().filter(|e| e.layer == "0" && e.style == Style::Hidden) {
        let Shape::Line { a, b } = e.shape else { continue };
        let len = dist(a, b);
        if len < 1e-9 {
            continue;
        }
        let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let run = |from: Point, dir: Point| -> Option<Point> {
            if solid.iter().any(|s| crate::geom::distance(*s, [from, from]) < tol) {
                return None;
            }
            // The nearest solid edge the ray from `from` meets within `reach`.
            solid
                .iter()
                .filter_map(|s| {
                    let d = [s[1][0] - s[0][0], s[1][1] - s[0][1]];
                    let den = dir[0] * d[1] - dir[1] * d[0];
                    if den.abs() < 1e-9 {
                        return None;
                    }
                    let w = [s[0][0] - from[0], s[0][1] - from[1]];
                    let t = (w[0] * d[1] - w[1] * d[0]) / den;
                    let v = (w[0] * dir[1] - w[1] * dir[0]) / den;
                    (t > 0.0 && t <= reach && (-1e-9..=1.0 + 1e-9).contains(&v)).then_some(t)
                })
                .min_by(f64::total_cmp)
                .map(|t| [from[0] + dir[0] * t, from[1] + dir[1] * t])
        };
        let na = run(a, [-u[0], -u[1]]).unwrap_or(a);
        let nb = run(b, u).unwrap_or(b);
        e.shape = Shape::Line { a: na, b: nb };
    }
}

/// Douglas and Peucker's simplification as indices into `pts`.
fn douglas_peucker_indices(pts: &[Point], tol: f64) -> Vec<usize> {
    fn go(pts: &[Point], lo: usize, hi: usize, tol: f64, out: &mut Vec<usize>) {
        let (a, b) = (pts[lo], pts[hi]);
        let len = dist(a, b);
        let (mut far, mut at) = (0.0, lo);
        for i in lo + 1..hi {
            let p = pts[i];
            let d = if len < 1e-12 { dist(p, a) } else { ((p[0] - a[0]) * (b[1] - a[1]) - (p[1] - a[1]) * (b[0] - a[0])).abs() / len };
            if d > far {
                far = d;
                at = i;
            }
        }
        if far > tol && at > lo {
            go(pts, lo, at, tol, out);
            go(pts, at, hi, tol, out);
        } else {
            out.push(hi);
        }
    }
    if pts.len() < 2 {
        return (0..pts.len()).collect();
    }
    let mut out = vec![0];
    go(pts, 0, pts.len() - 1, tol, &mut out);
    out
}

fn dist(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Douglas and Peucker's simplification: the fewest points keeping the line within `tol`.
fn douglas_peucker(pts: &[Point], tol: f64) -> Vec<Point> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let (a, b) = (pts[0], pts[pts.len() - 1]);
    let len = dist(a, b);
    let (mut far, mut at) = (0.0, 0);
    for (i, p) in pts.iter().enumerate().take(pts.len() - 1).skip(1) {
        let d = if len < 1e-12 { dist(*p, a) } else { ((p[0] - a[0]) * (b[1] - a[1]) - (p[1] - a[1]) * (b[0] - a[0])).abs() / len };
        if d > far {
            far = d;
            at = i;
        }
    }
    if far <= tol {
        return vec![a, b];
    }
    let mut left = douglas_peucker(&pts[..=at], tol);
    let right = douglas_peucker(&pts[at..], tol);
    left.pop();
    left.extend(right);
    left
}

/// Finds the scan's tilt from its long lines (their angle off the nearest of level and upright,
/// weighted by length) and turns everything back by it. Returns the tilt in degrees.
pub(crate) fn straighten(entities: &mut [Entity]) -> f64 {
    let mut samples: Vec<(f64, f64)> = entities
        .iter()
        .filter_map(|e| match e.shape {
            Shape::Line { a, b } => {
                let len = dist(a, b);
                let ang = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees();
                let off = (ang + 45.0).rem_euclid(90.0) - 45.0;
                (off.abs() < 5.0).then_some((off, len))
            }
            _ => None,
        })
        .collect();
    let longest = samples.iter().map(|s| s.1).fold(0.0, f64::max);
    samples.retain(|s| s.1 > longest * 0.2);
    let total: f64 = samples.iter().map(|s| s.1).sum();
    if total <= 0.0 {
        return 0.0;
    }
    // The length-weighted median angle.
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut acc = 0.0;
    let tilt = samples.iter().find(|s| {
        acc += s.1;
        acc >= total / 2.0
    }).map(|s| s.0).unwrap_or(0.0);
    if tilt.abs() < 0.05 {
        return 0.0;
    }
    let (c, s) = ((-tilt).to_radians().cos(), (-tilt).to_radians().sin());
    let turn = |p: Point| [c * p[0] - s * p[1], s * p[0] + c * p[1]];
    for e in entities.iter_mut() {
        e.shape = match std::mem::replace(&mut e.shape, Shape::Other(String::new())) {
            Shape::Line { a, b } => Shape::Line { a: turn(a), b: turn(b) },
            Shape::Circle { centre, radius } => Shape::Circle { centre: turn(centre), radius },
            Shape::Arc { centre, radius, start, end } => Shape::Arc { centre: turn(centre), radius, start: start - tilt, end: end - tilt },
            Shape::Text { at, text } => Shape::Text { at: turn(at), text },
            other => other,
        };
    }
    tilt
}

/// The straight dimensions, found from their numbers (a scan's arrowheads are too rough to find
/// them by): for each number with no sign (not R, Ø or an angle), the line it is written along
/// or beside: a line along the number's direction or square to it (a number written level by
/// an upright dimension line), the number within one and a half of its height of it and between
/// its ends, or the line broken around it (two pieces in line either side, as many drawings
/// draw it). The line is followed along its pieces in line to its ends, or to the first extension
/// or centre line across it each side (a chain of dimensions is one line). Each end measures to
/// the corner or centre of the part level with its extension line, nearest that line (or level
/// with the end itself, where there is none); a number whose line measures to nothing there is
/// left as text. `thin_only`: with two weights, only thin lines
/// are dimension lines. Page points. Returns the dimensions and the numbers used.
fn dimensions_from_numbers(entities: &[Entity], words: &[(String, Point, f64, f64)], thin_only: bool, tol: f64) -> (Vec<Entity>, Vec<usize>) {
    // (Hatching is neither a dimension's line nor its extension.)
    let lines: Vec<(Point, Point, bool, bool)> = entities
        .iter()
        .filter(|e| matches!(e.style, Style::Solid | Style::Hidden | Style::Centre) && e.layer != HATCH_LAYER)
        .filter_map(|e| match e.shape {
            // (A thin line broken up by a coarse scan can be traced as dashes: a dimension line
            // as likely as a hidden edge, which the extension lines it must end on tell apart.)
            Shape::Line { a, b } if dist(a, b) > 1e-9 => Some((a, b, e.layer != "0" || e.style != Style::Solid, e.style == Style::Solid)),
            _ => None,
        })
        .collect();
    // Lines that can end a dimension line: extension lines and centre lines, of any style.
    let crossers: Vec<(Point, Point)> = entities
        .iter()
        .filter(|e| (!thin_only || e.layer != "0" || e.style != Style::Solid) && e.layer != HATCH_LAYER)
        .filter_map(|e| match e.shape {
            Shape::Line { a, b } if dist(a, b) > 1e-9 => Some((a, b)),
            _ => None,
        })
        .collect();
    let mut out = Vec::new();
    let mut used = Vec::new();
    // The page's length for one unit of the numbers (pt per mm, at the drawing's scale): from the
    // dimensions matched on the first pass, for the second's (a size with its number outside it).
    let mut per_unit: Vec<f64> = Vec::new();
    let mut unit: Option<f64> = None;
    for pass in 0..2 {
    if pass == 1 {
        per_unit.sort_by(f64::total_cmp);
        unit = per_unit.get(per_unit.len() / 2).copied();
        if unit.is_none() {
            break;
        }
    }
    for (k, (text, centre, angle, height)) in words.iter().enumerate() {
        // (A diameter can be one too, across a cylinder's side view.)
        if text.chars().any(|c| matches!(c, 'R' | '°' | 'M')) || used.contains(&k) {
            continue;
        }
        let value = crate::design::dimension_value(None, Some(text));
        let t = angle.to_radians();
        let along = [t.cos(), t.sin()];
        let half = text.chars().count() as f64 * 0.35 * height;
        let mut best: Option<(f64, [f64; 2], Point, Point)> = None;
        for dir in [along, [-along[1], along[0]]] {
            // How far the number reaches across the line, beside it: its height when the line
            // runs along it, half its length when the line runs square to it.
            let across = if dir == along { *height } else { half };
            // Pieces in line with dir, and where each lies along it (s) and off it (o).
            // (A dashed piece only for a length: a diameter's line is drawn whole, and a centre
            // line through a circle is no diameter's.)
            let diameter = text.contains('Ø');
            let pieces: Vec<(f64, f64, f64)> = lines
                .iter()
                .filter(|l| (!thin_only || l.2) && (l.3 || !diameter))
                .filter_map(|&(a, b, _, _)| {
                    let l = dist(a, b);
                    let u = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
                    // (A short line's ends, a pixel or so out, tilt it more: a whole dimension line
                    // one and a half to four heights of its number long, a 6 mm one at 200 dpi, can
                    // tilt 3° or so. Not a scrap: a short piece at any tilt is anything.)
                    if (u[0] * dir[1] - u[1] * dir[0]).abs() > if (1.5 * height..4.0 * height).contains(&l) { 0.035f64.max(2.0 * tol / l) } else { 0.035 } {
                        return None;
                    }
                    let s = |p: Point| (p[0] - centre[0]) * dir[0] + (p[1] - centre[1]) * dir[1];
                    let o = ((a[0] + b[0]) / 2.0 - centre[0]) * -dir[1] + ((a[1] + b[1]) / 2.0 - centre[1]) * dir[0];
                    let (s0, s1) = (s(a).min(s(b)), s(a).max(s(b)));
                    Some((s0, s1, o))
                })
                .collect();
            // Offsets of lines beside the number: nearest first.
            let mut offsets: Vec<f64> = pieces.iter().map(|p| p.2).filter(|o| o.abs() < 1.6 * across).collect();
            offsets.sort_by(|a, b| a.abs().total_cmp(&b.abs()));
            for o in offsets {
                // The pieces on that line, in order along it.
                let mut on: Vec<(f64, f64)> = pieces.iter().filter(|p| (p.2 - o).abs() < tol).map(|p| (p.0, p.1)).collect();
                on.sort_by(|a, b| a.0.total_cmp(&b.0));
                // Runs of pieces joined end to end, and across one break that holds the number
                // (drawn there with room around it: up to three heights each side).
                let mut runs: Vec<(f64, f64)> = Vec::new();
                for &(p0, p1) in &on {
                    if let Some(last) = runs.last_mut() {
                        let gap = p0 - last.1;
                        let holds = last.1 <= half + tol && p0 >= -half - tol && gap <= 2.0 * half + 6.0 * height;
                        // (A dimension line traced with a short piece missing, up to a height and a
                        // quarter of its number: where it runs along the part's edge, traced as
                        // the edge's piece, too tilted to be taken.)
                        if gap <= tol || holds || (dir == along && gap <= 1.25 * *height) {
                            last.1 = last.1.max(p1);
                            continue;
                        }
                    }
                    runs.push((p0, p1));
                }
                let Some(&(mut lo, mut hi)) = runs.iter().find(|r| r.0 <= 0.0 && r.1 >= 0.0) else { continue };
                let (run_lo, run_hi) = (lo, hi);
                // Where extension lines cross the run, each side of the number.
                let (mut before, mut after): (Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new());
                // The first extension line just past each end of the run (within two heights of
                // the number): a run whose last piece, by the arrowhead, was traced too tilted
                // to be taken stops short of it.
                let (mut beyond_lo, mut beyond_hi) = (f64::NEG_INFINITY, f64::INFINITY);
                // A run can go on past an extension line into the next dimension of a chain:
                // it ends at the first extension line (or centre line) across it each side.
                for &(p, q) in &crossers {
                    let l = dist(p, q);
                    let u = [(q[0] - p[0]) / l, (q[1] - p[1]) / l];
                    if (u[0] * dir[0] + u[1] * dir[1]).abs() > 0.035 {
                        continue;
                    }
                    let sp = |r: Point| (r[0] - centre[0]) * dir[0] + (r[1] - centre[1]) * dir[1];
                    let op = |r: Point| (r[0] - centre[0]) * -dir[1] + (r[1] - centre[1]) * dir[0];
                    let at = (sp(p) + sp(q)) / 2.0;
                    let (o0, o1) = (op(p).min(op(q)), op(p).max(op(q)));
                    if o0 > o + tol || o1 < o - tol {
                        continue;
                    }
                    if at < -half && at > run_lo + tol {
                        before.push(at);
                    } else if at > half && at < run_hi - tol {
                        after.push(at);
                    } else if at > half && at >= run_hi - tol && at <= run_hi + 2.0 * height {
                        beyond_hi = beyond_hi.min(at);
                    } else if at < -half && at <= run_lo + tol && at >= run_lo - 2.0 * height {
                        beyond_lo = beyond_lo.max(at);
                    }
                    if at < -half && at > lo + tol {
                        lo = at;
                    } else if at > half && at < hi - tol {
                        hi = at;
                    }
                }
                if after.is_empty() && hi.is_finite() && beyond_hi.is_finite() {
                    hi = beyond_hi;
                }
                if before.is_empty() && lo.is_finite() && beyond_lo.is_finite() {
                    lo = beyond_lo;
                }
                // A small size with its number outside it, the arrows pointing in from outside
                // (a hole's width, "2-Ø10" beside it): every extension line across the run is on
                // one side of the number, and the size is between the two nearest it.
                before.sort_by(|a, b| b.total_cmp(a));
                after.sort_by(f64::total_cmp);
                let mut outside = false;
                // (The number at the run's end, the line running from it to the arrows.) Of the
                // extension lines on that side, the two whose spacing is the number at the page's
                // scale, within a tenth: a centre line or the next edge's extension line can cross
                // too. Second pass only, when the scale is known from the rest.
                let side = if after.is_empty() && run_hi <= half + *height { &before } else if before.is_empty() && run_lo >= -half - *height { &after } else { &before };
                if let (1, true, Some(unit), Some(v)) = (pass, dir == along && side.len() >= 2 && (after.is_empty() || before.is_empty()), unit, value) {
                    let want = v * unit;
                    let mut pick: Option<(f64, f64, f64)> = None;
                    for i in 0..side.len() {
                        for j in i + 1..side.len() {
                            let (x, y) = (side[i].min(side[j]), side[i].max(side[j]));
                            let miss = ((y - x) - want).abs() / want;
                            if miss < 0.1 && pick.is_none_or(|p| miss < p.2) {
                                pick = Some((x, y, miss));
                            }
                        }
                    }
                    if let Some((x, y, _)) = pick {
                        (lo, hi, outside) = (x, y, true);
                    }
                }
                if !outside && !(lo <= 0.0 && hi >= 0.0) {
                    continue;
                }
                // Not a long line passing by (an outline's edge): a dimension line is no more
                // than a little longer than what it measures, and the number is on its span.
                let a = [centre[0] + dir[0] * lo - dir[1] * o, centre[1] + dir[1] * lo + dir[0] * o];
                let b = [centre[0] + dir[0] * hi - dir[1] * o, centre[1] + dir[1] * hi + dir[0] * o];
                if hi - lo < 2.0 * half && !outside {
                    continue;
                }
                // A number is printed along its dimension line, or level across an upright one
                // (unidirectional): a line along it is taken first, as a centre line or an
                // extension line can run through a number printed along its own line.
                let score = o.abs() / across + if dir == along { 0.0 } else { 1.0 };
                if best.as_ref().is_none_or(|bst| score < bst.0) {
                    best = Some((score, dir, a, b));
                }
                break;
            }
        }
        let Some((_, dir, a, b)) = best else { continue };
        // What a dimension can measure to: the part's corners and the centres of its circles and
        // arcs.
        // (Hatching's ends too: they end on the outline's edges.)
        let marks: Vec<Point> = entities
            .iter()
            .filter(|e| e.layer == "0" || e.layer == HATCH_LAYER)
            .flat_map(|e| match e.shape {
                Shape::Line { a, b } => vec![a, b],
                Shape::Circle { centre, .. } | Shape::Arc { centre, .. } => vec![centre],
                _ => vec![],
            })
            .collect();
        // A circle's or arc's extremes square to the page (a bore's bottom measured to), taken
        // when nothing else is there.
        let extremes: Vec<(Point, Point)> = entities
            .iter()
            .filter(|e| e.layer == "0")
            .flat_map(|e| match e.shape {
                Shape::Circle { centre, radius } => [[radius, 0.0], [-radius, 0.0], [0.0, radius], [0.0, -radius]].map(|d| ([centre[0] + d[0], centre[1] + d[1]], centre)).to_vec(),
                Shape::Arc { centre, radius, start, end } => {
                    let span = (end - start).rem_euclid(360.0);
                    [0.0f64, 90.0, 180.0, 270.0].into_iter().filter(|q| (q - start).rem_euclid(360.0) <= span).map(|q| ([centre[0] + radius * q.to_radians().cos(), centre[1] + radius * q.to_radians().sin()], centre)).collect()
                }
                _ => vec![],
            })
            .collect();
        let holes: Vec<Point> = entities
            .iter()
            .filter(|e| e.layer == "0")
            .filter_map(|e| match e.shape {
                Shape::Circle { centre, .. } => Some(centre),
                _ => None,
            })
            .collect();
        // Virtual sharps: an edge ending where a round starts, carried on past that end (up to
        // twice the round's radius) to the first edge it meets (or that edge carried on past a
        // round's end of its own); where the corner would be without the round, a dimension can
        // be drawn to.
        let sharps: Vec<Point> = {
            // (Each round's ends, with its radius and which round it is.)
            let rounds: Vec<(Point, f64, usize)> = entities
                .iter()
                .enumerate()
                .filter(|(_, e)| e.layer == "0")
                .flat_map(|(i, e)| match e.shape {
                    Shape::Arc { centre, radius, start, end } => [start, end].map(|t| ([centre[0] + radius * t.to_radians().cos(), centre[1] + radius * t.to_radians().sin()], radius, i)).to_vec(),
                    _ => vec![],
                })
                .collect();
            let edges: Vec<(Point, Point)> = entities
                .iter()
                .filter(|e| e.layer == "0")
                .filter_map(|e| match e.shape {
                    Shape::Line { a, b } => Some((a, b)),
                    _ => None,
                })
                .collect();
            let mut out = Vec::new();
            for &(a, b) in &edges {
                for (from, at) in [(a, b), (b, a)] {
                    let Some(&(_, r, round)) = rounds.iter().find(|(p, _, _)| dist(*p, at) < 2.0 * tol) else { continue };
                    let l = dist(from, at);
                    if l < 1e-9 {
                        continue;
                    }
                    let u = [(at[0] - from[0]) / l, (at[1] - from[1]) / l];
                    // (One on another edge as drawn before one on an edge carried on too.)
                    let (mut first, mut first_past): (Option<(f64, Point)>, Option<(f64, Point)>) = (None, None);
                    for &(p, q) in &edges {
                        let d = [q[0] - p[0], q[1] - p[1]];
                        let cross = u[0] * d[1] - u[1] * d[0];
                        let m = (d[0] * d[0] + d[1] * d[1]).sqrt();
                        if cross.abs() < 10f64.to_radians().sin() * m {
                            continue;
                        }
                        // at + s·u = p + t·d
                        let w = [p[0] - at[0], p[1] - at[1]];
                        let s_ = (w[0] * d[1] - w[1] * d[0]) / cross;
                        let t = (w[0] * u[1] - w[1] * u[0]) / cross;
                        // On the other edge, or on it carried on past an end of its where the same
                        // round starts (the sharp under a blend between two edges both stopping at
                        // it).
                        let beyond = |end: Point, past: f64| past * m < 2.0 * r && rounds.iter().any(|(p, _, k)| *k == round && dist(*p, end) < 2.0 * tol);
                        if !(s_ > 2.0 * tol && s_ < 2.0 * r) {
                            continue;
                        }
                        let x = [at[0] + s_ * u[0], at[1] + s_ * u[1]];
                        if (-1e-6..=1.0 + 1e-6).contains(&t) {
                            if first.is_none_or(|f| s_ < f.0) {
                                first = Some((s_, x));
                            }
                        } else if ((t > 1.0 && beyond(q, t - 1.0)) || (t < 0.0 && beyond(p, -t))) && first_past.is_none_or(|f| s_ < f.0) {
                            first_past = Some((s_, x));
                        }
                    }
                    if let Some((_, x)) = first.or(first_past) {
                        out.push(x);
                    }
                }
            }
            out
        };
        // Each end back to the part along its extension line (square to the dimension line, the
        // end on it), to the point of the part level with it nearest the extension line's far
        // end; without an extension line, the end itself.
        let reach = 3.0 / pdf::MM_PER_PT;
        let part: Vec<(Point, Point)> = lines.iter().filter(|l| !l.2).map(|l| (l.0, l.1)).collect();
        let span = dist(a, b);
        let foot = |end: Point| -> Option<Point> {
            let ext = crossers.iter().filter_map(|&(p, q)| {
                let l = dist(p, q);
                let u = [(q[0] - p[0]) / l, (q[1] - p[1]) / l];
                // (Not a scrap under a millimetre: a piece of a tick or an arrowhead at the end.)
                if (u[0] * dir[0] + u[1] * dir[1]).abs() > 0.035 || l < 1.0 / pdf::MM_PER_PT {
                    return None;
                }
                let off = ((end[0] - p[0]) * u[1] - (end[1] - p[1]) * u[0]).abs();
                let s = (end[0] - p[0]) * u[0] + (end[1] - p[1]) * u[1];
                // An extension line starts at the dimension line or runs a little past it; a
                // centre line can run on through it.
                let start = s.min(l - s);
                // (Within 0.6 mm: an arrowhead's tip can stop that short of its extension line,
                // and a fine scan's tolerance is a fraction of that.)
                let near = (2.0 * tol).max(0.6 / pdf::MM_PER_PT);
                (off < near && start > -near).then_some((p, q, start.max(0.0)))
            }).min_by(|x, y| x.2.total_cmp(&y.2));
            let (level, near, far) = match ext {
                Some((p, q, _)) => {
                    let (far, near) = if dist(p, end) > dist(q, end) { (p, q) } else { (q, p) };
                    ((p[0] + q[0]) / 2.0 * dir[0] + (p[1] + q[1]) / 2.0 * dir[1], near, far)
                }
                None => (end[0] * dir[0] + end[1] * dir[1], end, end),
            };
            // How far a point is from the extension line (from the end, without one).
            let from_ext = |m: Point| {
                let l = dist(near, far);
                if l < 1e-9 {
                    return dist(m, far);
                }
                let t = (((m[0] - near[0]) * (far[0] - near[0]) + (m[1] - near[1]) * (far[1] - near[1])) / (l * l)).clamp(0.0, 1.0);
                dist(m, [near[0] + t * (far[0] - near[0]), near[1] + t * (far[1] - near[1])])
            };
            // A corner or centre near where it ends up, or the corner of the edge it ends on.
            let on_edge = |m: &Point| {
                part.iter().any(|&(p, q)| (dist(p, *m) < 1e-9 || dist(q, *m) < 1e-9) && {
                    let l = dist(p, q).max(1e-9);
                    let off = ((far[0] - p[0]) * (q[1] - p[1]) - (far[1] - p[1]) * (q[0] - p[0])).abs() / l;
                    let s = ((far[0] - p[0]) * (q[0] - p[0]) + (far[1] - p[1]) * (q[1] - p[1])) / l;
                    off < 2.0 * tol && s > -2.0 * tol && s < l + 2.0 * tol
                })
            };
            let level_with: Vec<Point> = marks.iter().copied().filter(|m| (m[0] * dir[0] + m[1] * dir[1] - level).abs() < 2.0 * tol).collect();
            let mark = level_with
                .iter()
                .filter(|m| from_ext(**m) < reach || on_edge(m))
                .min_by(|m, n| from_ext(**m).total_cmp(&from_ext(**n)).then(dist(**m, far).total_cmp(&dist(**n, far))))
                .copied();
            // (A circle's extreme only where it is clearly nearer the extension line than any
            // corner or centre: a centre on the same line is what a dimension measures to.)
            // (One level with its circle's centre stands for the centre: a centre to centre
            // dimension's extension lines traced only as far as the circles.)
            let lv = |m: &Point| (m[0] * dir[0] + m[1] * dir[1] - level).abs() < 2.0 * tol;
            let extreme = extremes.iter().filter(|(m, _)| lv(m) && from_ext(*m) < reach).min_by(|a, b| from_ext(a.0).total_cmp(&from_ext(b.0))).map(|&(m, c)| if lv(&c) { c } else { m });
            match (mark, extreme) {
                (Some(m), Some(x)) if from_ext(x) + 2.0 * tol < from_ext(m) || x == m => Some(x),
                (None, x) => x,
                (m, _) => m,
            }
                .as_ref()
                // Else the nearest level with it, no further off than half again the dimension's length (an
                // extension line found only in pieces, as a centre line's dashes are).
                .copied()
                // (A circle's extreme too: a bore's bottom measured to from an extension line
                // traced short of it.)
                // A circle's extreme level with its centre is its centre's (a centre to centre
                // dimension whose extension lines were traced only to the circles).
                .or_else(|| {
                    level_with
                        .iter()
                        .copied()
                        .chain(extremes.iter().filter(|(m, _)| lv(m)).map(|&(m, c)| if lv(&c) { c } else { m }))
                        .filter(|m| dist(*m, end) < 1.5 * span)
                        .min_by(|m, n| dist(*m, end).total_cmp(&dist(*n, end)))
                })
                // Else, for an extension line drawn as a centre line (a hole's, in a section that
                // shows only its walls), the centre of a hole level with it in another view.
                .or_else(|| ext.and(holes.iter().filter(|c| (c[0] * dir[0] + c[1] * dir[1] - level).abs() < 2.0 * tol).min_by(|m, n| dist(**m, end).total_cmp(&dist(**n, end))).copied()))
                // Else a virtual sharp level with it, near the extension line or on past its far end
                // (drawn from above the blend over the sharp) within the dimension's length (a
                // scan's traced edges, carried on, meet within a millimetre and a half of where it
                // was drawn).
                .or_else(|| {
                    ext.and(
                        sharps
                            .iter()
                            .filter(|m| (m[0] * dir[0] + m[1] * dir[1] - level).abs() < (2.0 * tol).max(1.5 / pdf::MM_PER_PT) && (from_ext(**m) < reach || dist(**m, far) < span))
                            .min_by(|m, n| from_ext(**m).total_cmp(&from_ext(**n)))
                            .copied(),
                    )
                })
        };
        // Measuring to nothing on the part, it would not be placed: its number is left for the
        // arrowheads to pair.
        let (Some(from), Some(to)) = (foot(a), foot(b)) else { continue };
        if dist(from, to) < 1e-9 {
            continue;
        }
        let level = dir[1].abs() < 1e-3;
        let upright = dir[0].abs() < 1e-3;
        let (kind, ang) = if level {
            (crate::dxf::DimensionKind::Linear, 0.0)
        } else if upright {
            (crate::dxf::DimensionKind::Linear, 90.0)
        } else {
            (crate::dxf::DimensionKind::Aligned, dir[1].atan2(dir[0]).to_degrees())
        };
        out.push(Entity {
            shape: Shape::Dimension { kind, value: None, text: Some(text.clone()), at: Some([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]), from: Some(from), to: Some(to), angle: ang, lines: None },
            layer: pdf::DIMENSION_LAYER.into(),
            style: Style::Solid,
        });
        used.push(k);
        if let Some(v) = value.filter(|v| *v > 0.0) {
            per_unit.push(span / v);
        }
    }
    }
    (out, used)
}

/// Diameters and radii, from their numbers: a number starting with R or holding Ø, printed on or
/// beside a straight line (its leader, or a line across the circle) that runs through a circle's
/// or an arc's centre and ends on it, give or take an arrowhead (`arrow`, on the paper), is that
/// circle's diameter or that arc's radius. The line must reach out to the number. Returns the
/// dimensions and the numbers used (indices into `words`); `taken`, those already used.
fn radial_from_numbers(entities: &[Entity], words: &[(String, Point, f64, f64)], taken: &[usize], arrow: f64) -> (Vec<Entity>, Vec<usize>) {
    let circles: Vec<(Point, f64, bool)> = entities
        .iter()
        .filter(|e| e.layer == "0")
        .filter_map(|e| match e.shape {
            Shape::Circle { centre, radius } => Some((centre, radius, true)),
            Shape::Arc { centre, radius, .. } => Some((centre, radius, false)),
            _ => None,
        })
        .collect();
    let lines: Vec<(Point, Point)> = entities
        .iter()
        .filter_map(|e| match e.shape {
            Shape::Line { a, b } if dist(a, b) > arrow * 0.5 => Some((a, b)),
            _ => None,
        })
        .collect();
    let corners = outline_corners(entities, arrow * 0.25);
    let mut out = Vec::new();
    let mut used = Vec::new();
    let mut circle_used = vec![false; circles.len()];
    // (Each diameter given: its place in `out`, its circle and its tip.)
    let mut given: Vec<(usize, usize, Point)> = Vec::new();
    for (k, (text, centre, text_angle, height)) in words.iter().enumerate() {
        if taken.contains(&k) || text.contains('°') {
            continue;
        }
        let radius_text = text.trim_start().starts_with('R');
        if !radius_text && !text.contains('Ø') {
            continue;
        }
        let half = text.chars().count() as f64 * 0.35 * height;
        // (closeness, circle, tip on the circle)
        let mut best: Option<(f64, usize, Point)> = None;
        // The circle a leader from (a, b) points at: it runs through the circle's centre and ends
        // on it, out towards `toward` (the number, or the knee the number's landing turns at).
        let aims = |a: Point, b: Point, toward: Point| -> Vec<(f64, usize, Point)> {
            let len = dist(a, b);
            let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
            let mut found = Vec::new();
            for (c, &(cc, r, whole)) in circles.iter().enumerate() {
                if radius_text == whole && radius_text {
                    // An R is an arc's (a whole circle is given by its diameter).
                    continue;
                }
                // Through the centre: the line, carried on, passes it within a tenth of the radius.
                let rc = [cc[0] - a[0], cc[1] - a[1]];
                let pass = (rc[0] * u[1] - rc[1] * u[0]).abs();
                if pass > (0.1 * r).max(arrow * 0.25) {
                    continue;
                }
                // An end on the circle, the line running out from it (away from the centre), or a
                // line across it with both ends on it.
                let on = |p: Point| (dist(p, cc) - r).abs() < arrow;
                // Or, for a radius, a line from the arc's centre out to it, the number along it
                // inside the round (the radius drawn as a radius).
                let at_centre = |p: Point| dist(p, cc) < (0.15 * r).max(arrow * 0.5);
                let radius_line = radius_text && ((on(a) && at_centre(b)) || (on(b) && at_centre(a)));
                let (tip_end, other) = if radius_line {
                    if on(a) { (a, b) } else { (b, a) }
                } else if on(a) && dist(b, cc) > dist(a, cc) - 1e-9 {
                    (a, b)
                } else if on(b) && dist(a, cc) > dist(b, cc) - 1e-9 {
                    (b, a)
                } else if on(a) && on(b) {
                    (a, b)
                } else {
                    continue;
                };
                // The number is out along the line, past the circle's middle (not across the
                // circle from where the line leaves it); on a radius line, by the line inside.
                let out_dir = [other[0] - tip_end[0], other[1] - tip_end[1]];
                let to_text = [toward[0] - cc[0], toward[1] - cc[1]];
                if radius_line {
                    if dist(toward, cc) > r {
                        continue;
                    }
                } else if !(on(a) && on(b)) && out_dir[0] * to_text[0] + out_dir[1] * to_text[1] <= 0.0 {
                    continue;
                }
                let d = dist(tip_end, cc).max(1e-9);
                let tip = [cc[0] + (tip_end[0] - cc[0]) / d * r, cc[1] + (tip_end[1] - cc[1]) / d * r];
                found.push((pass / r.max(1e-9), c, tip));
            }
            found
        };
        for &(a, b) in &lines {
            let len = dist(a, b);
            let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
            // The number on or beside the line, within its length or just past its end.
            let rel = [centre[0] - a[0], centre[1] - a[1]];
            let along = rel[0] * u[0] + rel[1] * u[1];
            let off = (rel[0] * u[1] - rel[1] * u[0]).abs();
            if off > 1.5 * height || along < -(half + height) || along > len + half + height {
                continue;
            }
            // The leader, and the leader carried on through a piece in line with it beyond
            // either end (a leader traced in two where a line crosses it, or a gap in its ink).
            let mut leaders = vec![(a, b)];
            for (end, start) in [(b, a), (a, b)] {
                for &(p, q) in &lines {
                    for (near, far) in [(p, q), (q, p)] {
                        let gap = dist(near, end);
                        let m = dist(near, far);
                        let along_far = (far[0] - end[0]) * (end[0] - start[0]) / len + (far[1] - end[1]) * (end[1] - start[1]) / len;
                        let off_line = |x: Point| ((x[0] - a[0]) * u[1] - (x[1] - a[1]) * u[0]).abs();
                        if gap < arrow && gap > 1e-9 && m > arrow * 0.5 && along_far > m * 0.9 && off_line(near) < arrow * 0.15 && off_line(far) < arrow * 0.15 {
                            leaders.push((start, far));
                        }
                    }
                }
            }
            for (la, lb) in leaders {
                for (pass, c, tip) in aims(la, lb, *centre) {
                    let score = off / height + pass;
                    if best.is_none_or(|b| score < b.0) && !circle_used[c] {
                        best = Some((score, c, tip));
                    }
                }
            }
            // A note written level on a landing (a short level line under or beside it), the
            // leader turning at the landing's far end to the circle: as CAD programs draw a hole's
            // note placed clear of the views.
            if best.is_some() || (b[1] - a[1]).abs() > 0.05 * len {
                continue;
            }
            for (knee, from) in [(a, b), (b, a)] {
                // The far end: the end the number is not over.
                let k_along = (knee[0] - a[0]) * u[0] + (knee[1] - a[1]) * u[1];
                let f_along = (from[0] - a[0]) * u[0] + (from[1] - a[1]) * u[1];
                if (k_along - along).abs() < (f_along - along).abs() {
                    continue;
                }
                for &(p, q) in &lines {
                    let (near, far) = if dist(p, knee) < arrow * 0.5 { (p, q) } else if dist(q, knee) < arrow * 0.5 { (q, p) } else { continue };
                    if (near, far) == (a, b) || (near, far) == (b, a) {
                        continue;
                    }
                    for (pass, c, tip) in aims(far, near, knee) {
                        let score = off / height + pass + 0.5;
                        if best.is_none_or(|b| score < b.0) && !circle_used[c] {
                            best = Some((score, c, tip));
                        }
                    }
                }
            }
        }
        // A note written along its leader, the leader too short to be found (a millimetre or
        // two from the circle to the note): the line the note is written on runs through the
        // circle's centre, the circle a little past the note's end.
        if best.is_none() && *text_angle != 0.0 && text_angle.abs() != 90.0 {
            let t = text_angle.to_radians();
            let u = [t.cos(), t.sin()];
            for (c, &(cc, r, whole)) in circles.iter().enumerate() {
                if circle_used[c] || (radius_text && whole) || (!radius_text && !whole) {
                    continue;
                }
                let rel = [cc[0] - centre[0], cc[1] - centre[1]];
                let along = rel[0] * u[0] + rel[1] * u[1];
                let off = (rel[0] * u[1] - rel[1] * u[0]).abs();
                let gap = along.abs() - half - r;
                if off < (0.15 * r).max(0.5 * height) && (-0.5 * height..=2.0 * height).contains(&gap) {
                    let d = dist(*centre, cc).max(1e-9);
                    let tip = [cc[0] + (centre[0] - cc[0]) / d * r, cc[1] + (centre[1] - cc[1]) / d * r];
                    let score = 1.0 + off / height;
                    if best.is_none_or(|b| score < b.0) {
                        best = Some((score, c, tip));
                    }
                }
            }
        }
        let Some((_, c, tip)) = best else {
            // An R with no arc: a round too small to trace (a millimetre or two on the paper)
            // shows as a sharp corner of the outline, where its leader ends. Given as a radius
            // whose centre and tip are that corner, for the corner to be filleted.
            if radius_text {
                if let Some(corner) = leader_corner(&lines, &corners, *centre, half, *height, arrow) {
                    used.push(k);
                    out.push(Entity {
                        shape: Shape::Dimension { kind: crate::dxf::DimensionKind::Radius, value: None, text: Some(text.clone()), at: Some(corner), from: Some(corner), to: Some(corner), angle: 0.0, lines: None },
                        layer: pdf::DIMENSION_LAYER.into(),
                        style: Style::Solid,
                    });
                }
            }
            continue;
        };
        let (cc, _, _) = circles[c];
        let shape = if radius_text {
            Shape::Dimension { kind: crate::dxf::DimensionKind::Radius, value: None, text: Some(text.clone()), at: Some(tip), from: Some(cc), to: Some(tip), angle: 0.0, lines: None }
        } else {
            let opposite = [2.0 * cc[0] - tip[0], 2.0 * cc[1] - tip[1]];
            Shape::Dimension { kind: crate::dxf::DimensionKind::Diameter, value: None, text: Some(text.clone()), at: Some(tip), from: Some(tip), to: Some(opposite), angle: 0.0, lines: None }
        };
        circle_used[c] = true;
        used.push(k);
        given.push((out.len(), c, tip));
        out.push(Entity { shape, layer: pdf::DIMENSION_LAYER.into(), style: Style::Solid });
    }
    // Two diameters on circles round one centre (a boss and its bore, both leaders on one line
    // through it, the bore's crossing the boss's edge): the larger number is the larger
    // circle's. A leader traced in pieces where it crosses the outer circle can point the inner
    // circle's number at the outer one.
    for i in 0..given.len() {
        for j in i + 1..given.len() {
            let ((oi, ci, ti), (oj, cj, tj)) = (given[i], given[j]);
            let (cc_i, r_i, _) = circles[ci];
            let (cc_j, r_j, _) = circles[cj];
            if dist(cc_i, cc_j) > 0.05 * r_i.min(r_j) || (r_i - r_j).abs() < 0.05 * r_i.max(r_j) {
                continue;
            }
            let value = |o: usize| match &out[o].shape {
                Shape::Dimension { kind: crate::dxf::DimensionKind::Diameter, text: Some(t), .. } => crate::design::dimension_value(None, Some(t)),
                _ => None,
            };
            let (Some(vi), Some(vj)) = (value(oi), value(oj)) else { continue };
            if (vi - vj) * (r_i - r_j) < 0.0 {
                // Swap the circles: each number's tip moves to the other circle, along its own line.
                let moved = |tip: Point, cc: Point, r: f64| {
                    let d = dist(tip, cc).max(1e-9);
                    [cc[0] + (tip[0] - cc[0]) / d * r, cc[1] + (tip[1] - cc[1]) / d * r]
                };
                for (o, tip, cc, r) in [(oi, ti, cc_j, r_j), (oj, tj, cc_i, r_i)] {
                    let t = moved(tip, cc, r);
                    if let Shape::Dimension { at, from, to, .. } = &mut out[o].shape {
                        *at = Some(t);
                        *from = Some(t);
                        *to = Some([2.0 * cc[0] - t[0], 2.0 * cc[1] - t[1]]);
                    }
                }
                given[i].1 = cj;
                given[j].1 = ci;
            }
        }
    }
    (out, used)
}

/// The sharp corners of the outline: where the ends of two outline lines meet (within `tol`),
/// at between 30 and 150 degrees to each other.
fn outline_corners(entities: &[Entity], tol: f64) -> Vec<Point> {
    let ends: Vec<(Point, [f64; 2])> = entities
        .iter()
        .filter(|e| e.layer == "0" && e.style == Style::Solid)
        .filter_map(|e| match e.shape {
            Shape::Line { a, b } if dist(a, b) > 1e-9 => {
                let l = dist(a, b);
                let u = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
                Some([(a, u), (b, [-u[0], -u[1]])])
            }
            _ => None,
        })
        .flatten()
        .collect();
    let cell = tol.max(1e-9) * 2.0;
    let key = |p: Point| ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    for (i, (p, _)) in ends.iter().enumerate() {
        grid.entry(key(*p)).or_default().push(i);
    }
    let mut out: Vec<Point> = Vec::new();
    for (i, &(p, u)) in ends.iter().enumerate() {
        let (cx, cy) = key(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &j in grid.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    let (q, v) = ends[j];
                    let cos = u[0] * v[0] + u[1] * v[1];
                    if j > i && dist(p, q) <= tol && cos.abs() < 0.87 {
                        let m = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
                        if !out.iter().any(|o| dist(*o, m) <= tol) {
                            out.push(m);
                        }
                    }
                }
            }
        }
    }
    out
}

/// The outline corner a radius's leader points at: a straight line by the number (as for a
/// radius on an arc) with an end within `arrow` of the corner, the line carried on passing it
/// within half that. The nearest such corner to its line.
fn leader_corner(lines: &[(Point, Point)], corners: &[Point], centre: Point, half: f64, height: f64, arrow: f64) -> Option<Point> {
    let mut best: Option<(f64, Point)> = None;
    for &(a, b) in lines {
        let len = dist(a, b);
        let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let rel = [centre[0] - a[0], centre[1] - a[1]];
        let along = rel[0] * u[0] + rel[1] * u[1];
        let off = (rel[0] * u[1] - rel[1] * u[0]).abs();
        if off > 1.5 * height || along < -(half + height) || along > len + half + height {
            continue;
        }
        for &c in corners {
            // The end nearer the corner is the tip; the number is out the other way.
            let (tip, other) = if dist(a, c) < dist(b, c) { (a, b) } else { (b, a) };
            if dist(tip, c) > arrow {
                continue;
            }
            let rc = [c[0] - a[0], c[1] - a[1]];
            let pass = (rc[0] * u[1] - rc[1] * u[0]).abs();
            let towards = (centre[0] - tip[0]) * (other[0] - tip[0]) + (centre[1] - tip[1]) * (other[1] - tip[1]);
            if pass > 0.5 * arrow || towards <= 0.0 {
                continue;
            }
            let score = dist(tip, c) + pass;
            if best.is_none_or(|b| score < b.0) {
                best = Some((score, c));
            }
        }
    }
    best.map(|b| b.1)
}

/// Section hatching (and hatched panels): families of six or more parallel slanted lines (20 to
/// 70 degrees off level, within 3 degrees of each other) spaced evenly across their direction,
/// as hatching is drawn. They are moved to a hatching layer: not part of any outline (the views
/// are found without them), but read as hatching where a view is a section. Hatching drawn to
/// an outline's corner can take the corner's ink, leaving the two edges stopping short: an
/// outline line's free end within `reach` of a hatch line's end is carried on to meet another
/// such line, where the two meet within `reach` of both ends. Returns how many lines it set
/// aside. `tol`: how far apart ends that meet may be.
/// Points looked up by where they are: which lie within a distance of a point, through a grid
/// of cells `cell` across, so a question asked of every line is not answered by looking at
/// every point. Exact: the same answers as checking each point's distance.
pub(crate) struct Points<'a> {
    pts: &'a [Point],
    cell: f64,
    grid: HashMap<(i64, i64), Vec<usize>>,
}

impl<'a> Points<'a> {
    pub(crate) fn new(pts: &'a [Point], cell: f64) -> Self {
        let cell = cell.max(1e-12);
        let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
        for (i, p) in pts.iter().enumerate() {
            grid.entry(((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64)).or_default().push(i);
        }
        Points { pts, cell, grid }
    }

    /// The points within `r` of `p`, by index, in order.
    pub(crate) fn within(&self, p: Point, r: f64) -> Vec<usize> {
        let reach = (r / self.cell).ceil() as i64;
        let (cx, cy) = ((p[0] / self.cell).floor() as i64, (p[1] / self.cell).floor() as i64);
        let mut out = Vec::new();
        for dx in -reach..=reach {
            for dy in -reach..=reach {
                for &i in self.grid.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    if dist(self.pts[i], p) <= r {
                        out.push(i);
                    }
                }
            }
        }
        out.sort_unstable();
        out
    }

    pub(crate) fn any_within(&self, p: Point, r: f64) -> bool {
        !self.within(p, r).is_empty()
    }

    pub(crate) fn count_within(&self, p: Point, r: f64) -> usize {
        self.within(p, r).len()
    }
}

pub(crate) fn set_aside_hatching(entities: &mut [Entity], tol: f64, reach: f64) -> usize {
    // A hatch line is at least an arrowhead or so long (a side of a small hole drawn as a
    // polygon is not); its shorter pieces, where it meets an outline, go with it after.
    let least = 0.8 * reach;
    let slanted: Vec<(usize, f64, Point, Point)> = entities
        .iter()
        .enumerate()
        .filter(|(_, e)| e.style == Style::Solid && !e.layer.contains("TEXT"))
        .filter_map(|(i, e)| match e.shape {
            Shape::Line { a, b } if dist(a, b) > 3.0 * tol => {
                let angle = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees().rem_euclid(180.0);
                (20.0..=70.0).contains(&angle.rem_euclid(90.0)).then_some((i, angle, a, b))
            }
            _ => None,
        })
        .collect();
    // By direction: sorted, each line with those within 3 degrees.
    let mut order: Vec<usize> = (0..slanted.len()).collect();
    order.sort_by(|&x, &y| slanted[x].1.total_cmp(&slanted[y].1));
    let mut hatch = vec![false; slanted.len()];
    let mut start = 0;
    for k in 0..order.len() {
        while slanted[order[k]].1 - slanted[order[start]].1 > 3.0 {
            start += 1;
        }
        let mut end = k;
        while end + 1 < order.len() && slanted[order[end + 1]].1 - slanted[order[k]].1 <= 3.0 {
            end += 1;
        }
        let family: Vec<usize> = order[start..=end].iter().copied().filter(|&f| dist(slanted[f].2, slanted[f].3) >= least).collect();
        if family.len() < 6 || hatch[order[k]] || dist(slanted[order[k]].2, slanted[order[k]].3) < least {
            continue;
        }
        // Only the lines near this one on the page: a section's hatching is judged by itself,
        // not with lettering elsewhere drawn at the same slant (as Creo prints text, in strokes).
        // Near: within a few hatch spacings, end to end or side by side (`reach` is a few).
        let family = {
            let mids: Vec<Point> = family.iter().map(|&f| [(slanted[f].2[0] + slanted[f].3[0]) / 2.0, (slanted[f].2[1] + slanted[f].3[1]) / 2.0]).collect();
            let radius = |f: usize| dist(slanted[f].2, slanted[f].3) / 2.0;
            let longest = family.iter().map(|&f| radius(f)).fold(0.0, f64::max);
            let near = Points::new(&mids, (2.0 * reach).max(1e-9));
            let mut group: Vec<usize> = (0..family.len()).collect();
            fn top(g: &mut [usize], mut i: usize) -> usize {
                while g[i] != i {
                    g[i] = g[g[i]];
                    i = g[i];
                }
                i
            }
            for x in 0..family.len() {
                // Two lines are near when their midpoints are within their half-lengths and a
                // gap of `2 reach` of each other.
                for y in near.within(mids[x], radius(family[x]) + longest + 2.0 * reach) {
                    if y > x && dist(mids[x], mids[y]) <= radius(family[x]) + radius(family[y]) + 2.0 * reach {
                        let (a, b) = (top(&mut group, x), top(&mut group, y));
                        group[a] = b;
                    }
                }
            }
            let me = family.iter().position(|&f| f == order[k]).unwrap();
            let mine = top(&mut group, me);
            (0..family.len()).filter(|&x| top(&mut group, x) == mine).map(|x| family[x]).collect::<Vec<usize>>()
        };
        if family.len() < 6 {
            continue;
        }
        // Evenly spaced: their offsets across the direction, the gaps between them mostly
        // near the usual gap (a line broken in two has its pieces at one offset).
        let t = slanted[order[k]].1.to_radians();
        let n = [-t.sin(), t.cos()];
        let mut offs: Vec<f64> = family.iter().map(|&f| slanted[f].2[0] * n[0] + slanted[f].2[1] * n[1]).collect();
        offs.sort_by(f64::total_cmp);
        // (Pieces of one line, traced a little apart, are nearer than a hatch's spacing: gaps
        // under half the usual one are not between lines.)
        let all: Vec<f64> = offs.windows(2).map(|w| w[1] - w[0]).filter(|g| *g > 2.0 * tol).collect();
        if all.len() < 5 {
            continue;
        }
        let mut sorted = all.clone();
        sorted.sort_by(f64::total_cmp);
        let rough = sorted[sorted.len() * 3 / 4];
        let gaps: Vec<f64> = all.into_iter().filter(|g| *g > 0.5 * rough).collect();
        if gaps.len() < 5 {
            continue;
        }
        let mut sorted = gaps.clone();
        sorted.sort_by(f64::total_cmp);
        let usual = sorted[sorted.len() / 2];
        let even = gaps.iter().filter(|g| **g >= 0.6 * usual && **g <= 1.6 * usual).count();
        if even * 10 < gaps.len() * 7 {
            continue;
        }
        // Hatching fills an area: its lines side by side, each beside the next (within twice the
        // spacing, as a line may be missing) and reaching along to it (overlapping it, or within
        // half the spacing of its end). Lines that only share a
        // direction (leaders to a row of rounds, a pictorial view's edges) are not.
        let u = [t.cos(), t.sin()];
        let span = |f: usize| {
            let (_, _, a, b) = slanted[f];
            let (s0, s1) = (a[0] * u[0] + a[1] * u[1], b[0] * u[0] + b[1] * u[1]);
            (s0.min(s1), s0.max(s1), a[0] * n[0] + a[1] * n[1])
        };
        let spans: Vec<(f64, f64, f64)> = family.iter().map(|&f| span(f)).collect();
        let mut group: Vec<usize> = (0..family.len()).collect();
        fn root(g: &mut [usize], mut i: usize) -> usize {
            while g[i] != i {
                g[i] = g[g[i]];
                i = g[i];
            }
            i
        }
        let mut by_off: Vec<usize> = (0..family.len()).collect();
        by_off.sort_by(|&x, &y| spans[x].2.total_cmp(&spans[y].2));
        for x in 0..by_off.len() {
            for y in x + 1..by_off.len() {
                let (p, q) = (spans[by_off[x]], spans[by_off[y]]);
                if q.2 - p.2 > 2.2 * usual {
                    break;
                }
                let overlap = p.1.min(q.1) - p.0.max(q.0);
                if overlap > -0.5 * usual {
                    let (rx, ry) = (root(&mut group, by_off[x]), root(&mut group, by_off[y]));
                    group[rx] = ry;
                }
            }
        }
        let mut sizes: HashMap<usize, usize> = HashMap::default();
        for x in 0..family.len() {
            let r = root(&mut group, x);
            *sizes.entry(r).or_default() += 1;
        }
        for x in 0..family.len() {
            let r = root(&mut group, x);
            if sizes[&r] >= 6 {
                hatch[family[x]] = true;
            }
        }
    }
    // Short pieces in line with a hatch line, touching it end to end.
    let lines_of: Vec<(Point, Point)> = slanted.iter().zip(&hatch).filter(|(_, h)| **h).map(|((_, _, a, b), _)| (*a, *b)).collect();
    let line_of_ends: Vec<Point> = lines_of.iter().flat_map(|&(p, q)| [p, q]).collect();
    let near_lines_of = Points::new(&line_of_ends, tol.max(1e-9));
    for (k, &(_, _, a, b)) in slanted.iter().enumerate() {
        if hatch[k] || dist(a, b) >= least {
            continue;
        }
        let in_line = |p: Point, q: Point| {
            let l = dist(p, q).max(1e-9);
            let off = |x: Point| ((x[0] - p[0]) * (q[1] - p[1]) - (x[1] - p[1]) * (q[0] - p[0])).abs() / l;
            off(a) <= tol && off(b) <= tol && [p, q].iter().any(|e| dist(*e, a) <= tol || dist(*e, b) <= tol)
        };
        // (A line it touches end to end has an end within `tol` of one of its ends.)
        let mut near: Vec<usize> = near_lines_of.within(a, tol).into_iter().chain(near_lines_of.within(b, tol)).map(|e| e / 2).collect();
        near.sort_unstable();
        near.dedup();
        if near.into_iter().any(|l| in_line(lines_of[l].0, lines_of[l].1)) {
            hatch[k] = true;
        }
    }
    let hatch_ends: Vec<Point> = slanted.iter().zip(&hatch).filter(|(_, h)| **h).flat_map(|((_, _, a, b), _)| [*a, *b]).collect();
    // (Asked of every line, again and again: found through a grid, not by looking at them all.)
    let near_hatch = Points::new(&hatch_ends, 3.0 * reach);
    let mut count = 0usize;
    for ((i, ..), h) in slanted.iter().zip(&hatch) {
        if *h {
            entities[*i].layer = HATCH_LAYER.into();
            count += 1;
        }
    }
    if count == 0 {
        return 0;
    }
    let by_hatch = |p: Point| near_hatch.any_within(p, reach);
    // A hatch line's hook where it met an outline (the stroke bending into it as it was thinned):
    // a scrap of outline-layer line at a hatch line's end, three ends' tolerance long, or
    // slanted and shorter than a hatch line, is hatching too.
    for e in entities.iter_mut() {
        if let Shape::Line { a, b } = e.shape {
            let slant = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees().rem_euclid(90.0);
            let square = slant < 5.0 || slant > 85.0;
            let hook = dist(a, b) <= 3.0 * tol || (!square && dist(a, b) <= least);
            if e.layer == "0" && e.style == Style::Solid && hook && (by_hatch(a) || by_hatch(b)) {
                e.layer = HATCH_LAYER.into();
                count += 1;
            }
        }
    }
    // An outline edge the hatching met is broken where each hatch line met it (and bent a little
    // there, by its ink): pieces in line (within two ends' tolerance), end to end, by the
    // hatching, where no other outline line meets, are joined again.
    loop {
        let pieces: Vec<(usize, Point, Point)> = entities
            .iter()
            .enumerate()
            .filter(|(_, e)| e.layer == "0" && e.style == Style::Solid)
            .filter_map(|(i, e)| match e.shape {
                Shape::Line { a, b } if dist(a, b) > 1e-9 => Some((i, a, b)),
                _ => None,
            })
            .collect();
        let cell = tol.max(1e-9) * 2.0;
        let key = |p: Point| ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
        let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
        for (n, &(_, a, b)) in pieces.iter().enumerate() {
            grid.entry(key(a)).or_default().push(n);
            grid.entry(key(b)).or_default().push(n);
        }
        let at = |p: Point| -> Vec<usize> {
            let (x, y) = key(p);
            let mut v: Vec<usize> = Vec::new();
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for &n in grid.get(&(x + dx, y + dy)).into_iter().flatten() {
                        let (_, a, b) = pieces[n];
                        if (dist(a, p) <= tol || dist(b, p) <= tol) && !v.contains(&n) {
                            v.push(n);
                        }
                    }
                }
            }
            v
        };
        let mut joined = None;
        for (n, &(_, a, b)) in pieces.iter().enumerate() {
            for (end, far) in [(b, a), (a, b)] {
                if !near_hatch.any_within(end, 3.0 * reach) {
                    continue;
                }
                let meet = at(end);
                if meet.len() != 2 {
                    continue;
                }
                let m = if meet[0] == n { meet[1] } else { meet[0] };
                let (_, c, d) = pieces[m];
                let other = if dist(c, end) <= tol { d } else { c };
                // In line: the far ends' line passes the joint within tolerance.
                let l = dist(far, other).max(1e-9);
                let off = ((end[0] - far[0]) * (other[1] - far[1]) - (end[1] - far[1]) * (other[0] - far[0])).abs() / l;
                if off <= 2.0 * tol && l > dist(far, end) && l > dist(other, end) {
                    joined = Some((pieces[n].0, pieces[m].0, far, other));
                    break;
                }
            }
            if joined.is_some() {
                break;
            }
        }
        let Some((i, j, a, b)) = joined else { break };
        entities[i].shape = Shape::Line { a, b };
        entities[j].layer = HATCH_LAYER.into();
        entities[j].shape = Shape::Line { a: b, b };
    }
    // Outline corners the hatching took: free ends by a hatch line's end, carried on to meet.
    let outline: Vec<usize> = (0..entities.len()).filter(|&i| entities[i].layer == "0" && entities[i].style == Style::Solid && matches!(entities[i].shape, Shape::Line { .. })).collect();
    let ends = |i: usize| match entities[i].shape {
        Shape::Line { a, b } => [a, b],
        _ => unreachable!(),
    };
    let all_ends: Vec<Point> = outline.iter().flat_map(|&i| ends(i)).collect();
    let near_ends = Points::new(&all_ends, tol.max(1e-9));
    let free = |p: Point| near_ends.count_within(p, tol) == 1;
    let mut loose: Vec<(usize, usize)> = Vec::new(); // (entity, which end)
    for &i in &outline {
        for (k, p) in ends(i).into_iter().enumerate() {
            if free(p) && near_hatch.any_within(p, reach) {
                loose.push((i, k));
            }
        }
    }
    let mut moved: Vec<(usize, usize, Point)> = Vec::new();
    let mut taken = vec![false; loose.len()];
    for x in 0..loose.len() {
        for y in x + 1..loose.len() {
            if taken[x] || taken[y] || loose[x].0 == loose[y].0 {
                continue;
            }
            let (ex, ey) = (ends(loose[x].0), ends(loose[y].0));
            let (p, po) = (ex[loose[x].1], ex[1 - loose[x].1]);
            let (q, qo) = (ey[loose[y].1], ey[1 - loose[y].1]);
            let (u, v) = ([p[0] - po[0], p[1] - po[1]], [q[0] - qo[0], q[1] - qo[1]]);
            let den = u[0] * v[1] - u[1] * v[0];
            if den.abs() < 0.2 * (u[0].hypot(u[1]) * v[0].hypot(v[1])) {
                continue; // near parallel
            }
            let s = ((qo[0] - po[0]) * v[1] - (qo[1] - po[1]) * v[0]) / den;
            let r = ((qo[0] - po[0]) * u[1] - (qo[1] - po[1]) * u[0]) / den;
            let meet = [po[0] + u[0] * s, po[1] + u[1] * s];
            // Carried on (not cut back), and not far.
            if s >= 1.0 - 1e-9 && r >= 1.0 - 1e-9 && dist(meet, p) <= reach && dist(meet, q) <= reach {
                taken[x] = true;
                taken[y] = true;
                moved.push((loose[x].0, loose[x].1, meet));
                moved.push((loose[y].0, loose[y].1, meet));
            }
        }
    }
    for (i, k, meet) in moved {
        if let Shape::Line { a, b } = &mut entities[i].shape {
            if k == 0 {
                *a = meet;
            } else {
                *b = meet;
            }
        }
    }
    // A corner the hatching cut into steps: two outline lines joined through one or two short
    // pieces by a hatch line's end. The lines are carried on to meet, where that is within
    // `reach` of both, and the pieces set aside.
    loop {
        let outline: Vec<(usize, Point, Point)> = entities
            .iter()
            .enumerate()
            .filter(|(_, e)| e.layer == "0" && e.style == Style::Solid)
            .filter_map(|(i, e)| match e.shape {
                Shape::Line { a, b } if dist(a, b) > 1e-9 => Some((i, a, b)),
                _ => None,
            })
            .collect();
        let short = |n: usize| dist(outline[n].1, outline[n].2) < least;
        let line_ends: Vec<Point> = outline.iter().flat_map(|&(_, a, b)| [a, b]).collect();
        let near_line_ends = Points::new(&line_ends, tol.max(1e-9));
        let touching = |p: Point, not: &[usize]| -> Vec<(usize, Point)> {
            let mut lines: Vec<usize> = near_line_ends.within(p, tol).into_iter().map(|e| e / 2).collect();
            lines.sort_unstable();
            lines.dedup();
            lines
                .into_iter()
                .filter(|n| !not.contains(n))
                .filter_map(|n| {
                    let (_, a, b) = outline[n];
                    if dist(a, p) <= tol { Some((n, b)) } else if dist(b, p) <= tol { Some((n, a)) } else { None }
                })
                .collect()
        };
        let mut fix: Option<(usize, usize, usize, usize, Point, Vec<usize>)> = None;
        'search: for (n, &(_, a, b)) in outline.iter().enumerate() {
            if short(n) {
                continue;
            }
            for (k, p, far) in [(0usize, a, b), (1, b, a)] {
                // (Where hatching is: the last, short hatch line in a corner is not found as
                // one, so the corner's hatch end may be missing; one a little further shows the
                // hatching is there.)
                let hatched = near_hatch.any_within(p, 3.0 * reach);
                // Through one or two short pieces to another long line's end.
                let mut paths: Vec<(Vec<usize>, Point)> = touching(p, &[n]).into_iter().filter(|(m, _)| short(*m)).map(|(m, e)| (vec![m], e)).collect();
                let mut more = Vec::new();
                for (path, e) in &paths {
                    for (m, e2) in touching(*e, &[n, path[0]]) {
                        if short(m) {
                            more.push((vec![path[0], m], e2));
                        }
                    }
                }
                paths.extend(more);
                for (path, e) in paths {
                    for (m, other_far) in touching(e, &[n, path[0], *path.last().unwrap()]) {
                        if short(m) {
                            continue;
                        }
                        let q = e;
                        // The two already meet (the corner closed another way): the steps are
                        // left over, a hatch line's hook or not (the last, short hatch line in a
                        // corner is not found as one).
                        let (_, ma, mb) = outline[m];
                        if [a, b].iter().any(|x| [ma, mb].iter().any(|y| dist(*x, *y) <= 2.0 * tol)) {
                            fix = Some((outline[n].0, 2, outline[m].0, 2, p, path.iter().map(|&x| outline[x].0).collect()));
                            break 'search;
                        }
                        if !hatched {
                            continue;
                        }
                        let (u, v) = ([p[0] - far[0], p[1] - far[1]], [q[0] - other_far[0], q[1] - other_far[1]]);
                        let den = u[0] * v[1] - u[1] * v[0];
                        if den.abs() < 0.2 * (u[0].hypot(u[1]) * v[0].hypot(v[1])) {
                            continue;
                        }
                        let t = ((other_far[0] - far[0]) * v[1] - (other_far[1] - far[1]) * v[0]) / den;
                        let meet = [far[0] + u[0] * t, far[1] + u[1] * t];
                        if dist(meet, p) <= reach && dist(meet, q) <= reach {
                            let (_, ma, _) = outline[m];
                            let mk = if dist(ma, q) <= tol { 0 } else { 1 };
                            fix = Some((outline[n].0, k, outline[m].0, mk, meet, path.iter().map(|&x| outline[x].0).collect()));
                            break 'search;
                        }
                    }
                }
            }
        }
        let Some((i, ki, j, kj, meet, scraps)) = fix else { break };
        for (e, k) in [(i, ki), (j, kj)] {
            if let Shape::Line { a, b } = &mut entities[e].shape {
                if k == 2 {
                    continue;
                }
                if k == 0 {
                    *a = meet;
                } else {
                    *b = meet;
                }
            }
        }
        for x in scraps {
            entities[x].layer = HATCH_LAYER.into();
            count += 1;
        }
    }
    // What is left of steps beside a corner closed: short outline pieces near the hatching that
    // reach no long outline line's end, hanging only from each other or from a line's side.
    let outline: Vec<(usize, Point, Point)> = entities
        .iter()
        .enumerate()
        .filter(|(_, e)| e.layer == "0" && e.style == Style::Solid)
        .filter_map(|(i, e)| match e.shape {
            Shape::Line { a, b } if dist(a, b) > 1e-9 => Some((i, a, b)),
            _ => None,
        })
        .collect();
    let long_ends: Vec<Point> = outline.iter().filter(|(_, a, b)| dist(*a, *b) >= least).flat_map(|&(_, a, b)| [a, b]).collect();
    let near_long = Points::new(&long_ends, tol.max(1e-9));
    for &(i, a, b) in &outline {
        if dist(a, b) >= least || !near_hatch.any_within(a, 3.0 * reach) {
            continue;
        }
        if !near_long.any_within(a, tol) && !near_long.any_within(b, tol) {
            entities[i].layer = HATCH_LAYER.into();
            count += 1;
        }
    }
    count
}

/// A short thin piece of an outline: where a hatch line or a dimension's arrowhead meets an edge,
/// the edge is cut there, and the short piece beyond can measure thin (the junction's ink is
/// shared, a JPEG blurs it). A thin straight line under `short` long whose both ends meet the
/// ends of outlines (within `tol`), one of them running straight on from it, is outline. A hatch
/// line meets outlines at both ends too, but at a slant to them; an extension line running on
/// from an edge has a free end.
fn outline_bridges(entities: &mut [Entity], tol: f64, short: f64) {
    let cell = tol.max(1e-9) * 2.0;
    let key = |p: Point| ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
    // The outlines' ends, each with the direction its line runs away from it (None for an arc's).
    let mut ends: HashMap<(i64, i64), Vec<(Point, Option<[f64; 2]>)>> = HashMap::default();
    for e in entities.iter().filter(|e| e.layer == "0") {
        let pairs: Vec<(Point, Option<[f64; 2]>)> = match e.shape {
            Shape::Line { a, b } => {
                let l = dist(a, b).max(1e-9);
                let u = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
                vec![(a, Some(u)), (b, Some([-u[0], -u[1]]))]
            }
            _ => geom_ends(&e.shape).into_iter().map(|p| (p, None)).collect(),
        };
        for (p, u) in pairs {
            ends.entry(key(p)).or_default().push((p, u));
        }
    }
    let near = |p: Point| -> Vec<(Point, Option<[f64; 2]>)> {
        let (cx, cy) = key(p);
        let mut found = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(v) = ends.get(&(cx + dx, cy + dy)) {
                    found.extend(v.iter().filter(|(q, _)| dist(*q, p) <= tol).copied());
                }
            }
        }
        found
    };
    let mut bridges = Vec::new();
    for (i, e) in entities.iter().enumerate() {
        let Shape::Line { a, b } = e.shape else { continue };
        let l = dist(a, b);
        if e.layer != THIN || e.style != Style::Solid || l < 1e-9 || l > short {
            continue;
        }
        let u = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
        let (at_a, at_b) = (near(a), near(b));
        // Running straight on: the outline leaves the end the way this line arrives at it.
        let on = |found: &[(Point, Option<[f64; 2]>)], away: [f64; 2]| found.iter().any(|(_, d)| d.is_some_and(|d| d[0] * away[0] + d[1] * away[1] > 0.985));
        if !at_a.is_empty() && !at_b.is_empty() && (on(&at_a, [-u[0], -u[1]]) || on(&at_b, u)) {
            bridges.push(i);
        }
    }
    for i in bridges {
        entities[i].layer = "0".into();
    }
}

/// Each printed number read off the scan: the strokes traced from it (every point of theirs in
/// its characters' ink boxes) set aside as annotation; with two weights, only thin strokes (an
/// outline running by a number is not part of it). Returns each number in page points: its
/// text, middle, direction (degrees) and height.
fn numbers_as_text(entities: &mut [Entity], words: &[crate::ocr::Word], h: usize, pt_per_px: f64, thin_only: bool) -> Vec<(String, Point, f64, f64)> {
    let to_px = |p: Point| [p[0] / pt_per_px, h as f64 - 1.0 - p[1] / pt_per_px];
    for e in entities.iter_mut() {
        if thin_only && e.layer == "0" {
            continue;
        }
        let pts: Vec<Point> = match e.shape {
            Shape::Line { a, b } => vec![a, b, [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]],
            Shape::Arc { centre, radius, start, end } => {
                let sweep = (end - start).rem_euclid(360.0);
                (0..=4).map(|k| (start + sweep * k as f64 / 4.0).to_radians()).map(|t| [centre[0] + radius * t.cos(), centre[1] + radius * t.sin()]).collect()
            }
            Shape::Circle { centre, radius } => (0..8).map(|k| (k as f64 * 45.0f64).to_radians()).map(|t| [centre[0] + radius * t.cos(), centre[1] + radius * t.sin()]).collect(),
            _ => continue,
        };
        let inside = |word: &crate::ocr::Word| {
            pts.iter().map(|p| to_px(*p)).all(|p| word.boxes.iter().any(|b| p[0] >= b[0] - 1.5 && p[0] <= b[2] + 1.5 && p[1] >= b[1] - 1.5 && p[1] <= b[3] + 1.5))
        };
        if words.iter().any(inside) {
            e.layer = THIN_ANNOTATION.into();
        }
    }
    words.iter().map(|w| (w.text.clone(), [w.centre[0] * pt_per_px, (h as f64 - 1.0 - w.centre[1]) * pt_per_px], w.angle, w.height * pt_per_px)).collect()
}

/// Lines within a degree of level or upright are made so, and the ends of lines that meet (within
/// `tol`) are joined at one point, so outlines close and corners are square.
pub(crate) fn square_up(entities: &mut [Entity], tol: f64) {
    // Every line end, gathered into groups of ends that meet.
    let mut ends: Vec<Point> = Vec::new();
    let mut of: Vec<(usize, usize)> = Vec::new(); // (entity, 0 for a / 1 for b) per end
    for (i, e) in entities.iter().enumerate() {
        if let Shape::Line { a, b } = e.shape {
            ends.push(a);
            of.push((i, 0));
            ends.push(b);
            of.push((i, 1));
        }
    }
    let n = ends.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let cell = tol.max(1e-9);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    for (k, p) in ends.iter().enumerate() {
        grid.entry(((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64)).or_default().push(k);
    }
    for (k, p) in ends.iter().enumerate() {
        let (gx, gy) = ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &j in grid.get(&(gx + dx, gy + dy)).map(|v| v.as_slice()).unwrap_or(&[]) {
                    if j != k && dist(*p, ends[j]) <= tol {
                        let (a, b) = (root(&mut parent, k), root(&mut parent, j));
                        parent[a] = b;
                    }
                }
            }
        }
    }
    // Each group's ends meet at their mean; then a level line's ends share a y, an upright one's
    // an x (over all the lines meeting them, so a rectangle's sides line up).
    let point_of: Vec<usize> = (0..n).map(|k| root(&mut parent, k)).collect();
    let mut pos: HashMap<usize, (Point, usize)> = HashMap::default();
    for k in 0..n {
        let e = pos.entry(point_of[k]).or_insert(([0.0, 0.0], 0));
        e.0[0] += ends[k][0];
        e.0[1] += ends[k][1];
        e.1 += 1;
    }
    let mut at: HashMap<usize, Point> = pos.into_iter().map(|(r, (s, c))| (r, [s[0] / c as f64, s[1] / c as f64])).collect();
    for axis in [0usize, 1] {
        // Points joined by lines along the other axis share this coordinate.
        let ids: Vec<usize> = at.keys().copied().collect();
        let index: HashMap<usize, usize> = ids.iter().enumerate().map(|(k, &r)| (r, k)).collect();
        let mut p2: Vec<usize> = (0..ids.len()).collect();
        for k in (0..n).step_by(2) {
            let (ra, rb) = (point_of[k], point_of[k + 1]);
            let (a, b) = (at[&ra], at[&rb]);
            let ang = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees();
            let off_level = (ang + 90.0).rem_euclid(180.0) - 90.0;
            let off_upright = (ang).rem_euclid(180.0) - 90.0;
            // axis 1 (y) is shared along level lines; axis 0 (x) along upright ones.
            let along = if axis == 1 { off_level.abs() < 1.0 } else { off_upright.abs() < 1.0 };
            if along {
                let (x, y) = (root(&mut p2, index[&ra]), root(&mut p2, index[&rb]));
                p2[x] = y;
            }
        }
        let mut sums: HashMap<usize, (f64, usize)> = HashMap::default();
        for (k, &r) in ids.iter().enumerate() {
            let g = root(&mut p2, k);
            let e = sums.entry(g).or_insert((0.0, 0));
            e.0 += at[&r][axis];
            e.1 += 1;
        }
        for (k, &r) in ids.iter().enumerate() {
            let g = root(&mut p2, k);
            let (s, c) = sums[&g];
            at.get_mut(&r).unwrap()[axis] = s / c as f64;
        }
    }
    for k in 0..n {
        let (i, which) = of[k];
        let p = at[&point_of[k]];
        if let Shape::Line { a, b } = &mut entities[i].shape {
            if which == 0 {
                *a = p;
            } else {
                *b = p;
            }
        }
    }
}

/// Thinning rounds a corner into a short diagonal. A line shorter than `short` linking two lines
/// that meet at more than 45 degrees goes, and the two are extended to where they cross.
/// `geometry_only` keeps to the part's visible edges (layer 0, solid): after a scan is read, its
/// annotation is set aside, and hidden and centre lines are not corners to square.
pub(crate) fn square_corners(entities: &mut Vec<Entity>, short: f64, geometry_only: bool) {
    let tol = short * 0.5;
    loop {
        let lines: Vec<(usize, Point, Point)> = entities.iter().enumerate().filter_map(|(i, e)| match e.shape {
            Shape::Line { a, b } if !geometry_only || (e.layer == "0" && e.style == Style::Solid) => Some((i, a, b)),
            _ => None,
        }).collect();
        // Every corner this pass finds, each line in one at most; then the next pass, until none.
        let mut used = vec![false; entities.len()];
        let mut fixes: Vec<(usize, usize, Point, usize, Point, Point)> = Vec::new();
        // Line ends by grid cell, so the lines at a point are found without looking at them all.
        let cell = tol.max(1e-9);
        let key = |p: Point| ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
        let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
        for (n, &(_, a, b)) in lines.iter().enumerate() {
            grid.entry(key(a)).or_default().push(n);
            if key(b) != key(a) {
                grid.entry(key(b)).or_default().push(n);
            }
        }
        for &(k, p, q) in &lines {
            if dist(p, q) >= short || used[k] {
                continue;
            }
            // The lines at each end of this short one: the first in `lines` order, as before.
            let at = |end: Point| {
                let (gx, gy) = key(end);
                let mut best: Option<usize> = None;
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        for &n in grid.get(&(gx + dx, gy + dy)).map(|v| v.as_slice()).unwrap_or(&[]) {
                            let (j, a, b) = lines[n];
                            if j != k && (dist(a, end) < tol || dist(b, end) < tol) && best.is_none_or(|m| n < m) {
                                best = Some(n);
                            }
                        }
                    }
                }
                best.map(|n| lines[n])
            };
            let (Some((i, a1, b1)), Some((j, a2, b2))) = (at(p), at(q)) else { continue };
            if i == j || used[i] || used[j] || dist(a1, b1) < short || dist(a2, b2) < short {
                continue;
            }
            let (u, v) = ([b1[0] - a1[0], b1[1] - a1[1]], [b2[0] - a2[0], b2[1] - a2[1]]);
            let cross = u[0] * v[1] - u[1] * v[0];
            let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
            if cross.abs() < (45.0f64).to_radians().sin() * lu * lv {
                continue;
            }
            // Where the two lines cross.
            let t = ((a2[0] - a1[0]) * v[1] - (a2[1] - a1[1]) * v[0]) / cross;
            let x = [a1[0] + u[0] * t, a1[1] + u[1] * t];
            if dist(x, p) > short * 2.0 {
                continue;
            }
            used[k] = true;
            used[i] = true;
            used[j] = true;
            fixes.push((k, i, p, j, q, x));
        }
        if fixes.is_empty() {
            break;
        }
        let mut gone = Vec::with_capacity(fixes.len());
        for (k, i, p, j, q, x) in fixes {
            for (idx, end) in [(i, p), (j, q)] {
                if let Shape::Line { a, b } = &mut entities[idx].shape {
                    if dist(*a, end) < dist(*b, end) { *a = x } else { *b = x }
                }
            }
            gone.push(k);
        }
        gone.sort_unstable();
        for k in gone.into_iter().rev() {
            entities.remove(k);
        }
    }
}

/// Arcs a crossing line split a circle into (a hole's centre lines cross it four times) are one
/// circle again: arcs on one layer with centres and radii within `tol` (or a tenth of the radius), going 270
/// degrees or more round between them, become the circle through them.
pub(crate) fn merge_arcs(entities: &mut Vec<Entity>, tol: f64) {
    let arcs: Vec<(usize, Point, f64, f64)> = entities
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match e.shape {
            Shape::Arc { centre, radius, start, end } => Some((i, centre, radius, (end - start).rem_euclid(360.0))),
            _ => None,
        })
        .collect();
    let mut taken = vec![false; arcs.len()];
    let mut drop: Vec<usize> = Vec::new();
    let mut circles: Vec<Entity> = Vec::new();
    for k in 0..arcs.len() {
        if taken[k] {
            continue;
        }
        let (i, c, r, _) = arcs[k];
        // A quarter circle's fit is rough: centres and radii within a tenth of the radius; in a
        // coarse scan (a hole 30 pixels across, its centre marks cutting it in four) a fifth and
        // a quarter, if one circle then fits all their points (two circles about one centre, a
        // counterbore's, do not).
        let near = |m: usize, f: f64| {
            let (j, c2, r2, _) = arcs[m];
            entities[j].layer == entities[i].layer && dist(c, c2) < tol.max(r * f) && (r - r2).abs() < tol.max(r * f * 1.25)
        };
        // One circle through points along the arcs: truer than averaging their fits.
        let points_of = |group: &[usize]| {
            let mut pts = Vec::new();
            for &m in group {
                if let Shape::Arc { centre, radius, start, end } = entities[arcs[m].0].shape {
                    let span = (end - start).rem_euclid(360.0);
                    for k in 0..=8 {
                        let a = (start + span * k as f64 / 8.0).to_radians();
                        pts.push([centre[0] + radius * a.cos(), centre[1] + radius * a.sin()]);
                    }
                }
            }
            pts
        };
        let sweep_of = |group: &[usize]| group.iter().map(|&m| arcs[m].3).sum::<f64>();
        let strict: Vec<usize> = (k..arcs.len()).filter(|&m| !taken[m] && near(m, 0.1)).collect();
        let loose: Vec<usize> = (k..arcs.len()).filter(|&m| !taken[m] && near(m, 0.2)).collect();
        let loose_fit = (loose.len() > strict.len() && sweep_of(&loose) >= 240.0)
            .then(|| fit_circle(&points_of(&loose)))
            .flatten()
            .filter(|&(_, fr, rms)| rms < tol.max(0.06 * fr));
        let group = if loose_fit.is_some() { loose } else { strict };
        let sweep: f64 = sweep_of(&group);
        // Two thirds of the way round is a circle: a leader and its arrowhead, or lines crossing
        // it, can leave stretches too short to fit.
        if sweep >= 240.0 {
            let (centre, radius) = match loose_fit.or_else(|| fit_circle(&points_of(&group))) {
                Some((c, r, _)) => (c, r),
                None => (c, r),
            };
            for &m in &group {
                taken[m] = true;
                drop.push(arcs[m].0);
            }
            circles.push(Entity { shape: Shape::Circle { centre, radius }, layer: entities[i].layer.clone(), style: Style::Solid });
        }
    }
    drop.sort_unstable();
    for &i in drop.iter().rev() {
        entities.remove(i);
    }
    entities.extend(circles);
}

/// Joins thick chains that end at the same pixel, where exactly two thick chains end there
/// (thin ones may end there too). Their width is the longer one's.
fn rejoin_thick(chains: &mut Vec<Chain>, widths: &mut Vec<(f64, usize)>, split: f64) {
    loop {
        let mut ends: HashMap<(usize, usize), Vec<(usize, bool)>> = HashMap::default();
        for (i, c) in chains.iter().enumerate() {
            if c.closed || widths[i].0 < split {
                continue;
            }
            ends.entry(c.points[0]).or_default().push((i, true));
            ends.entry(*c.points.last().unwrap()).or_default().push((i, false));
        }
        let Some(&[(i, i_first), (j, j_first)]) = ends.values().find(|v| v.len() == 2 && v[0].0 != v[1].0).map(|v| v.as_slice()) else { break };
        let mut a = std::mem::take(&mut chains[i].points);
        let mut b = std::mem::take(&mut chains[j].points);
        if i_first {
            a.reverse();
        }
        if !j_first {
            b.reverse();
        }
        a.extend(b.into_iter().skip(1));
        // Back where it started (a circle cut into pieces by lines crossing it): a closed loop.
        let closed = a.len() > 3 && a.first() == a.last();
        if closed {
            a.pop();
        }
        let n = a.len();
        let wd = if widths[i].1 >= widths[j].1 { widths[i].0 } else { widths[j].0 };
        chains[i].points = a;
        chains[i].closed = closed;
        widths[i] = (wd, n);
        chains.remove(j);
        widths.remove(j);
    }
}

/// An arc whose circle the short lines lying on it go most of the rest of the way round (a hole
/// crossed by a leader, half of it fitted as an arc and the rest as chords) is that circle: the arc's
/// sweep and the lines' spans covering 330 degrees or more. The lines go.
pub(crate) fn complete_circles(entities: &mut Vec<Entity>, tol: f64) {
    loop {
        let mut change: Option<(usize, Point, f64, Vec<usize>)> = None;
        'arcs: for (i, e) in entities.iter().enumerate() {
            let Shape::Arc { centre, radius, start, end } = e.shape else { continue };
            if e.layer != "0" {
                continue;
            }
            let close = tol.max(radius * 0.1);
            let ang = |p: Point| (p[1] - centre[1]).atan2(p[0] - centre[0]).to_degrees().rem_euclid(360.0);
            let mut covered = (end - start).rem_euclid(360.0);
            let mut lines = Vec::new();
            for (j, l) in entities.iter().enumerate() {
                let Shape::Line { a, b } = l.shape else { continue };
                if l.layer != e.layer || dist(a, b) > 1.2 * radius {
                    continue;
                }
                if [a, b].iter().all(|p| (dist(*p, centre) - radius).abs() < close) {
                    let span = (ang(b) - ang(a)).rem_euclid(360.0);
                    covered += span.min(360.0 - span);
                    lines.push(j);
                }
            }
            if covered >= 330.0 && !lines.is_empty() {
                change = Some((i, centre, radius, lines));
                break 'arcs;
            }
        }
        let Some((i, centre, radius, lines)) = change else { break };
        entities[i].shape = Shape::Circle { centre, radius };
        for &j in lines.iter().rev() {
            entities.remove(j);
        }
    }
}

/// Short lines left lying on a circle (pieces of it between crossings that fitted as straight
/// lines) go once the circle is whole: both ends within `tol` (or a tenth of the radius) of it,
/// on the circle's layer, and shorter than its radius.
pub(crate) fn drop_scraps_on_circles(entities: &mut Vec<Entity>, tol: f64) {
    let circles: Vec<(Point, f64, String)> = entities.iter().filter_map(|e| match e.shape {
        Shape::Circle { centre, radius } => Some((centre, radius, e.layer.clone())),
        _ => None,
    }).collect();
    entities.retain(|e| {
        let Shape::Line { a, b } = e.shape else { return true };
        !circles.iter().any(|(c, r, layer)| {
            *layer == e.layer && dist(a, b) < *r && [a, b].iter().all(|p| (dist(*p, *c) - r).abs() < tol.max(r * 0.1))
        })
    });
}

/// A filled arrowhead is thick, so thinning leaves it as short thick stubs carrying on from its
/// thin leader or dimension line. A thick line shorter than `short` meeting a thin line end to end
/// (within `tol`: thinning leaves a few pixels between them) and in line with it (within 25
/// degrees: an arrowhead's skeleton bends a little) goes with the thin line. Not a piece of a
/// longer stroke (`from_long`, by entity): a corner arc fitted as short pieces, an extension line
/// running on from its end, would go thin piece by piece.
fn arrowheads_with_leaders(entities: &mut [Entity], from_long: &[bool], short: f64, tol: f64) {
    for _ in 0..3 {
        let thin: Vec<(Point, Point)> = entities.iter().filter(|e| e.layer == THIN).filter_map(|e| match e.shape {
            Shape::Line { a, b } => Some((a, b)),
            _ => None,
        }).collect();
        let thick: Vec<(Point, Point)> = entities.iter().filter(|e| e.layer == "0").filter_map(|e| match e.shape {
            Shape::Line { a, b } => Some((a, b)),
            _ => None,
        }).collect();
        let mut changed = false;
        for (k, e) in entities.iter_mut().enumerate().filter(|(_, e)| e.layer == "0") {
            let Shape::Line { a, b } = e.shape else { continue };
            if dist(a, b) >= short || from_long.get(k).copied().unwrap_or(false) {
                continue;
            }
            let carries_on = thin.iter().any(|&(p, q)| {
                [p, q].iter().any(|t| dist(*t, a) < tol || dist(*t, b) < tol) && {
                    let (u, v) = ([b[0] - a[0], b[1] - a[1]], [q[0] - p[0], q[1] - p[1]]);
                    let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
                    lu > 0.0 && lv > 0.0 && ((u[0] * v[1] - u[1] * v[0]) / (lu * lv)).abs() < 25f64.to_radians().sin()
                }
            });
            // Or a scrap with thin lines at both its ends and nothing thick: a joint inside a
            // leader's arrowhead (a piece of an outline edge between two thin lines meeting it
            // carries on into more thick edge, and stays).
            let touches = |p: Point| thin.iter().any(|&(c, d)| dist(c, p) < tol || dist(d, p) < tol);
            let thick_at = |p: Point| thick.iter().any(|&(c, d)| (c, d) != (a, b) && (dist(c, p) < tol || dist(d, p) < tol));
            if carries_on || (touches(a) && touches(b) && !thick_at(a) && !thick_at(b)) {
                e.layer = THIN.into();
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// In a drawing of one weight, its dimensions told from its outlines by their arrowheads or ticks
/// (as the PDF reader does from filled triangles): the arrowheads (`arrow`, by entity) and ticks
/// with the lines meeting them, the lines running
/// on from them (dimension lines and leaders, within 25 degrees of the arrowhead's spine, an end
/// within `tol` of it, and lines running on in line from those), and the extension lines they end
/// on (square to a dimension line whose end lies on them, with an end free: an outline's edges
/// meet others at both ends) all go thin, to be set aside as annotation.
fn dimensions_from_arrowheads(entities: &mut [Entity], arrow: &[bool], tol: f64) {
    let line_of = |e: &Entity| match e.shape {
        Shape::Line { a, b } => Some((a, b)),
        _ => None,
    };
    let angle = |a: Point, b: Point, p: Point, q: Point| {
        let (u, v) = ([b[0] - a[0], b[1] - a[1]], [q[0] - p[0], q[1] - p[1]]);
        let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
        if lu == 0.0 || lv == 0.0 {
            return 90.0;
        }
        ((u[0] * v[1] - u[1] * v[0]) / (lu * lv)).abs().min(1.0).asin().to_degrees()
    };
    let mut dims: Vec<usize> = Vec::new();
    for (i, e) in entities.iter_mut().enumerate() {
        if arrow.get(i).copied().unwrap_or(false) {
            e.layer = THIN.into();
        }
    }
    // Whatever ends it (arrowheads, ticks thinning has pruned to stubs, dots), a dimension line
    // ends square on an extension line that runs on past it a little (0.4 to 5 mm) to a free end:
    // a T where the crossing line stops short, which an outline's edges seldom make.
    // (Ends meet within a third of `tol`: an overshoot half a millimetre long, in a drawing shrunk
    // for the web, ends that near the joint it leaves.)
    let all_ends: Vec<Point> = entities.iter().filter(|e| e.layer == "0").flat_map(|e| geom_ends(&e.shape)).collect();
    let free_end = |p: Point| all_ends.iter().filter(|q| dist(**q, p) < tol / 3.0).count() <= 1;
    let square = |a: Point, b: Point| (a[0] - b[0]).abs() < 0.05 * dist(a, b) || (a[1] - b[1]).abs() < 0.05 * dist(a, b);
    let near_seg = |p: Point, a: Point, b: Point| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
        dist(p, [a[0] + dx * t, a[1] + dy * t])
    };
    // (Down to 0.4 mm: a drawing shrunk to fit a web page, a third of its size, shrinks its
    // overshoots too.)
    let (over_lo, over_hi) = (0.4 / pdf::MM_PER_PT, 5.0 / pdf::MM_PER_PT);
    let mut ticked: Vec<usize> = Vec::new(); // everything found: dimension and extension lines
    let mut found: Vec<usize> = Vec::new(); // the dimension lines
    for d in 0..entities.len() {
        if entities[d].layer != "0" {
            continue;
        }
        let Some((a, b)) = line_of(&entities[d]) else { continue };
        if !square(a, b) || dist(a, b) < 3.0 / pdf::MM_PER_PT {
            continue;
        }
        for j in [a, b] {
            // A dimension line ends at its extension line; an outline's edge split where a line
            // crosses it carries on past the joint, in line.
            let l = dist(a, b);
            let dir = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
            let carries_on = (0..entities.len()).any(|k| {
                k != d && entities[k].layer == "0" && line_of(&entities[k]).is_some_and(|(p, q)| {
                    let off = |t: Point| ((t[0] - a[0]) * dir[1] - (t[1] - a[1]) * dir[0]).abs();
                    off(p) < tol && off(q) < tol && (dist(p, j) < tol || dist(q, j) < tol) && dist(p, q) > tol
                })
            });
            if carries_on {
                continue;
            }
            // Lines square to it through the end (or ending there), one running on to a free end
            // 1 to 5 mm away.
            let crossing: Vec<usize> = (0..entities.len())
                .filter(|&k| k != d && entities[k].layer == "0")
                // (Within 15 degrees: thinning tilts a short overshoot a few degrees.)
                .filter(|&k| line_of(&entities[k]).is_some_and(|(p, q)| angle(a, b, p, q) > 75.0 && near_seg(j, p, q) < tol))
                .collect();
            // Not a dashed line (a centre line runs past an outline just so, and a hidden line's
            // dash from an edge): no dash (0.6 to 15 mm, as thinning leaves a 1 mm dash, with an
            // end free: an extension line is often in line with an outline's edge, joined at both
            // ends, and a tick leaves scraps under half a millimetre) in line with any of them a
            // short gap beyond an end.
            let dashed = crossing.iter().any(|&k| {
                let (p, q) = line_of(&entities[k]).unwrap();
                let l = dist(p, q).max(1e-9);
                let dir = [(q[0] - p[0]) / l, (q[1] - p[1]) / l];
                let off = |t: Point| ((t[0] - p[0]) * dir[1] - (t[1] - p[1]) * dir[0]).abs();
                let along = |t: Point| (t[0] - p[0]) * dir[0] + (t[1] - p[1]) * dir[1];
                // (The crossing lines are left out: an extension line is in two where the
                // dimension line meets it.)
                (0..entities.len()).any(|m| {
                    !crossing.contains(&m) && entities[m].layer == "0" && line_of(&entities[m]).is_some_and(|(u, v)| {
                        if off(u) > tol || off(v) > tol || !(0.6 / pdf::MM_PER_PT..=15.0 / pdf::MM_PER_PT).contains(&dist(u, v)) || !(free_end(u) || free_end(v)) {
                            return false;
                        }
                        let (su, sv) = (along(u), along(v));
                        let gap = (su.min(sv) - l).max(-su.max(sv));
                        (0.3 / pdf::MM_PER_PT..=4.0 / pdf::MM_PER_PT).contains(&gap)
                    })
                })
            });
            let overshoot = !dashed && crossing.iter().any(|&k| {
                let (p, q) = line_of(&entities[k]).unwrap();
                [p, q].iter().any(|&t| free_end(t) && (over_lo..=over_hi).contains(&dist(t, j)))
            });
            if overshoot {
                found.push(d);
                ticked.extend(crossing);
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    ticked.extend(found.iter().copied());
    ticked.sort_unstable();
    ticked.dedup();
    for &i in &ticked {
        entities[i].layer = THIN.into();
    }
    // Dimension lines running on from an arrowhead or from those found, then from those, in line.
    // (Not from extension lines: one in line with an outline's edge would run on into it.)
    let mut from: Vec<usize> = (0..entities.len()).filter(|&i| arrow.get(i).copied().unwrap_or(false)).chain(found.iter().copied()).collect();
    dims.extend(found.iter().copied());
    for _ in 0..3 {
        let mut next = Vec::new();
        for i in 0..entities.len() {
            if entities[i].layer != "0" {
                continue;
            }
            let Some((a, b)) = line_of(&entities[i]) else { continue };
            let runs_on = from.iter().any(|&k| {
                let Some((p, q)) = line_of(&entities[k]) else { return false };
                [p, q].iter().any(|t| dist(*t, a) < tol || dist(*t, b) < tol) && angle(a, b, p, q) < 25.0
            });
            if runs_on {
                next.push(i);
            }
        }
        if next.is_empty() {
            break;
        }
        for &i in &next {
            entities[i].layer = THIN.into();
        }
        dims.extend(next.iter().copied());
        from = next;
    }
    // Extension lines: square to a dimension line ending on them, with an end free.
    let solid_ends: Vec<Point> = entities.iter().filter(|e| e.layer == "0").flat_map(|e| geom_ends(&e.shape)).collect();
    let near = |p: Point, a: Point, b: Point| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
        dist(p, [a[0] + dx * t, a[1] + dy * t])
    };
    let mut extension = Vec::new();
    for i in 0..entities.len() {
        if entities[i].layer != "0" {
            continue;
        }
        let Some((a, b)) = line_of(&entities[i]) else { continue };
        let free = |p: Point| solid_ends.iter().filter(|q| dist(**q, p) < tol / 3.0).count() <= 1;
        if !(free(a) || free(b)) {
            continue;
        }
        let meets = dims.iter().any(|&k| {
            let Some((p, q)) = line_of(&entities[k]) else { return false };
            angle(a, b, p, q) > 85.0 && (near(p, a, b) < tol || near(q, a, b) < tol)
        });
        if meets {
            extension.push(i);
        }
    }
    for i in extension {
        entities[i].layer = THIN.into();
    }
}

/// In a drawing of one weight, centre lines drawn across a view in a dash or two (a hole's, side
/// on): a level or upright line with both ends free (within `tol`: an outline's edges meet others
/// at their ends), crossing a line square to it and running 1 to 5 mm past it, is a centre line.
/// (In two weights it is thin, and set aside.) After lines broken where they cross are joined.
fn centre_lines_across(entities: &mut [Entity], tol: f64) {
    let line_of = |e: &Entity| match e.shape {
        Shape::Line { a, b } => Some((a, b)),
        _ => None,
    };
    let angle = |a: Point, b: Point, p: Point, q: Point| {
        let (u, v) = ([b[0] - a[0], b[1] - a[1]], [q[0] - p[0], q[1] - p[1]]);
        let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
        if lu == 0.0 || lv == 0.0 {
            return 90.0;
        }
        ((u[0] * v[1] - u[1] * v[0]) / (lu * lv)).abs().min(1.0).asin().to_degrees()
    };
    let square = |a: Point, b: Point| (a[0] - b[0]).abs() < 0.05 * dist(a, b) || (a[1] - b[1]).abs() < 0.05 * dist(a, b);
    let all_ends: Vec<Point> = entities.iter().filter(|e| e.layer == "0").flat_map(|e| geom_ends(&e.shape)).collect();
    let free_end = |p: Point| all_ends.iter().filter(|q| dist(**q, p) < tol).count() <= 1;
    let mut centre = Vec::new();
    for i in 0..entities.len() {
        if entities[i].layer != "0" || entities[i].style != Style::Solid {
            continue;
        }
        let Some((a, b)) = line_of(&entities[i]) else { continue };
        let l = dist(a, b);
        if !square(a, b) || l < 2.0 / pdf::MM_PER_PT || !free_end(a) || !free_end(b) {
            continue;
        }
        let dir = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
        // Where it crosses others square to it, along it from a.
        let mut at: Vec<f64> = Vec::new();
        for k in 0..entities.len() {
            if k == i || entities[k].layer != "0" {
                continue;
            }
            let Some((p, q)) = line_of(&entities[k]) else { continue };
            if angle(a, b, p, q) < 80.0 {
                continue;
            }
            let side = |t: Point| (t[0] - a[0]) * dir[1] - (t[1] - a[1]) * dir[0];
            let (sp, sq) = (side(p), side(q));
            if sp * sq >= 0.0 {
                continue;
            }
            let x = [p[0] + (q[0] - p[0]) * sp / (sp - sq), p[1] + (q[1] - p[1]) * sp / (sp - sq)];
            let t = (x[0] - a[0]) * dir[0] + (x[1] - a[1]) * dir[1];
            if t > 0.0 && t < l {
                at.push(t);
            }
        }
        if at.is_empty() {
            continue;
        }
        let (first, last) = (at.iter().cloned().fold(f64::MAX, f64::min), at.iter().cloned().fold(f64::MIN, f64::max));
        let over = (1.0 / pdf::MM_PER_PT)..=(5.0 / pdf::MM_PER_PT);
        if over.contains(&first) || over.contains(&(l - last)) {
            centre.push(i);
        }
    }
    for i in centre {
        entities[i].style = Style::Centre;
    }
}

/// In a drawing of one weight, leaders to circles and arcs (a hole's note, "2X Ø8 THRU", a
/// fillet's radius): a slanted line at least 3 mm long whose tip lies on a circle or along an arc,
/// pointing at its centre (an outline's edges never
/// end on a hole; its centre marks are level and upright), goes thin, to be set aside as annotation,
/// and so do the pieces in line with it beyond (lettering crossing a leader breaks it). The
/// arrowhead on its tip merges with the circle, so it is not found as one. Ends within `tol` meet.
/// In a drawing of two weights, the thin lines (`layer`) are looked at, and the leaders go to
/// `to`, the thin annotation: a thin leader broken by a coarse scan's noise is not dashes.
fn leaders_to_circles(entities: &mut [Entity], tol: f64, layer: &str, to: &str) {
    // Circles, and arcs (a fillet's radius leader); a tip on an arc must be along it.
    let circles: Vec<(Point, f64, Option<(f64, f64)>)> = entities.iter().filter(|e| e.layer == "0").filter_map(|e| match e.shape {
        Shape::Circle { centre, radius } => Some((centre, radius, None)),
        Shape::Arc { centre, radius, start, end } => Some((centre, radius, Some((start, end)))),
        _ => None,
    }).collect();
    if circles.is_empty() {
        return;
    }
    let slanted = |a: Point, b: Point| (10.0..=80.0).contains(&(b[1] - a[1]).atan2(b[0] - a[0]).to_degrees().rem_euclid(90.0));
    let mut leaders: Vec<(usize, Point, Point)> = Vec::new();
    for (i, e) in entities.iter().enumerate() {
        let Shape::Line { a, b } = e.shape else { continue };
        // (A thin leader can look dashed already, its ink broken by the scan's noise.)
        if e.layer != layer || (e.style != Style::Solid && layer != THIN) || dist(a, b) < 3.0 / pdf::MM_PER_PT || !slanted(a, b) {
            continue;
        }
        let l = dist(a, b);
        let dir = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
        let points_at = |tip: Point, (c, r, span): (Point, f64, Option<(f64, f64)>)| {
            let off = ((c[0] - a[0]) * dir[1] - (c[1] - a[1]) * dir[0]).abs();
            let along = span.is_none_or(|(start, end)| {
                let t = (tip[1] - c[1]).atan2(tip[0] - c[0]).to_degrees().rem_euclid(360.0);
                (t - start).rem_euclid(360.0) <= (end - start).rem_euclid(360.0) + 10.0
            });
            (dist(tip, c) - r).abs() < 2.0 * tol && off < 0.25 * r + tol && along
        };
        if [a, b].iter().any(|&tip| circles.iter().any(|&c| points_at(tip, c))) {
            leaders.push((i, a, b));
        }
    }
    // Pieces in line with a leader, ending within 5 mm of it.
    let mut k = 0;
    while k < leaders.len() {
        let (_, a, b) = leaders[k];
        let l = dist(a, b);
        let dir = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
        let off = |t: Point| ((t[0] - a[0]) * dir[1] - (t[1] - a[1]) * dir[0]).abs();
        for (i, e) in entities.iter().enumerate() {
            // A line, or a shallow arc (a stretch bent where something crossed it), with both
            // ends on the leader's line.
            let (p, q) = match e.shape {
                Shape::Line { a, b } => (a, b),
                Shape::Arc { .. } => {
                    let g = geom_ends(&e.shape);
                    (g[0], g[1])
                }
                _ => continue,
            };
            if e.layer != layer || leaders.iter().any(|x| x.0 == i) || off(p) > tol || off(q) > tol {
                continue;
            }
            let gap = [p, q].iter().flat_map(|t| [dist(*t, a), dist(*t, b)]).fold(f64::MAX, f64::min);
            if gap < 5.0 / pdf::MM_PER_PT {
                leaders.push((i, p, q));
            }
        }
        // The landing a note is written on: a level line from the leader's end, its other end
        // free (a note placed clear of the views, its leader turning down to the hole), and the
        // note's letters touching it.
        for (i, e) in entities.iter().enumerate() {
            let Shape::Line { a: p, b: q } = e.shape else { continue };
            if e.layer != layer || leaders.iter().any(|x| x.0 == i) || (p[1] - q[1]).abs() > 0.05 * dist(p, q) || dist(p, q) > 40.0 / pdf::MM_PER_PT {
                continue;
            }
            for (near, far) in [(p, q), (q, p)] {
                // (Free but for the note's own letters, a few millimetres at most, written on it.)
                let free = !entities.iter().enumerate().any(|(j, o)| {
                    let ends = geom_ends(&o.shape);
                    j != i && ends.len() == 2 && dist(ends[0], ends[1]) > 4.0 / pdf::MM_PER_PT && ends.iter().any(|t| dist(*t, far) < tol)
                });
                if (dist(near, a) < tol || dist(near, b) < tol) && free {
                    leaders.push((i, p, q));
                    break;
                }
            }
        }
        k += 1;
    }
    for (i, _, _) in leaders {
        entities[i].layer = to.into();
        entities[i].style = Style::Solid;
    }
}

/// Dashes the ink ran together: at a web page's 90 dpi, with JPEG's smear, a hidden line's gaps
/// are a pixel or two of grey, the ink is unbroken and the line traces whole. Along each straight
/// solid line (over 4 mm long), the grey image shows them: where the line is lighter than halfway
/// to the paper for a pixel or more. Two gaps or more between dashes make it a hidden line, or a
/// centre line when some are dots a third the length of the rest or less. (A thick line needs
/// three gaps: an outline's ink is never broken so evenly.)
fn dashes_from_ink(entities: &mut [Entity], grey: &[u8], w: usize, h: usize, black: f64, white: f64, pt_per_px: f64) {
    let mid = (black + white) / 2.0;
    let at = |x: f64, y: f64| -> f64 {
        // The darkest pixel at this point and its neighbours across the line's width.
        let (xi, yi) = (x.round() as i64, y.round() as i64);
        if xi < 0 || yi < 0 || xi as usize >= w || yi as usize >= h {
            return white;
        }
        grey[yi as usize * w + xi as usize] as f64
    };
    for e in entities.iter_mut() {
        let Shape::Line { a, b } = e.shape else { continue };
        if e.style != Style::Solid {
            continue;
        }
        let len_pt = dist(a, b);
        if len_pt < 4.0 / pdf::MM_PER_PT {
            continue;
        }
        let to_px = |p: Point| [p[0] / pt_per_px, h as f64 - 1.0 - p[1] / pt_per_px];
        let (pa, pb) = (to_px(a), to_px(b));
        let n = (dist(pa, pb) * 2.0).ceil() as usize;
        if n < 8 {
            continue;
        }
        // Along the line, half a pixel at a time: lighter than halfway or not, taking the darkest
        // of the line's middle and a pixel to each side (the fit can be half a pixel off).
        let normal = {
            let d = [pb[0] - pa[0], pb[1] - pa[1]];
            let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
            [-d[1] / l, d[0] / l]
        };
        let light: Vec<bool> = (0..=n)
            .map(|k| {
                let t = k as f64 / n as f64;
                let (x, y) = (pa[0] + t * (pb[0] - pa[0]), pa[1] + t * (pb[1] - pa[1]));
                let v = [-1.0, 0.0, 1.0].iter().map(|o| at(x + o * normal[0], y + o * normal[1])).fold(white, f64::min);
                v > mid
            })
            .collect();
        // Runs of dark (dashes) and light (gaps), ignoring the line's two ends.
        let mut runs: Vec<(bool, usize)> = Vec::new();
        for &l in &light {
            match runs.last_mut() {
                Some((v, c)) if *v == l => *c += 1,
                _ => runs.push((l, 1)),
            }
        }
        while runs.first().is_some_and(|r| r.0) {
            runs.remove(0);
        }
        while runs.last().is_some_and(|r| r.0) {
            runs.pop();
        }
        // A gap is a pixel or more (two samples); shorter lightness is noise.
        let gaps = runs.iter().filter(|r| r.0 && r.1 >= 2).count();
        let thick = e.layer != THIN;
        if gaps < if thick { 3 } else { 2 } {
            continue;
        }
        // Dashes between real gaps (merging a dash split by noise), the ends' dashes left out.
        let mut dashes: Vec<usize> = Vec::new();
        let mut cur = 0usize;
        for r in &runs {
            if r.0 && r.1 >= 2 {
                dashes.push(cur);
                cur = 0;
            } else {
                cur += r.1;
            }
        }
        dashes.push(cur);
        // The first and last dashes are often cut short: the pattern is in those between.
        let inner: Vec<usize> = if dashes.len() >= 3 { dashes[1..dashes.len() - 1].to_vec() } else { dashes.clone() };
        let (lo, hi) = inner.iter().fold((usize::MAX, 0usize), |(l, h), d| (l.min(*d), h.max(*d)));
        // Gaps short beside the dashes (a dash at least twice a gap): not a line of dots, nor
        // two lines in a row.
        let longest_gap = runs.iter().filter(|r| r.0).map(|r| r.1).max().unwrap_or(0);
        if lo == 0 || longest_gap * 2 > dashes.iter().copied().max().unwrap_or(0) {
            continue;
        }
        // A centre line's dots are short beside its dashes (a third of them or less); a hidden
        // line's dashes are alike, but two run together where another line crosses the gap.
        if inner.len() < 2 || lo as f64 > hi as f64 * 0.35 {
            e.style = Style::Hidden;
        } else if !thick {
            e.style = Style::Centre;
        }
    }
}

/// Where a corner of the part ends partway along another edge (a T: a boss's side meeting a
/// web's edge that runs on into a fillet's hook), that edge is split there, so the outline's
/// pieces meet end to end as views and loops are found. Lines of the part only; ends within `tol`
/// of the line and more than `tol` from its ends. Lines are bucketed on a grid, so it costs little
/// on a busy sheet.
pub(crate) fn split_at_tees(entities: &mut Vec<Entity>, tol: f64) {
    let part = |e: &Entity| e.layer == "0" && matches!(e.style, Style::Solid | Style::Hidden);
    let cell = 40.0 * tol;
    let key = |p: Point| ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    for (i, e) in entities.iter().enumerate() {
        let Shape::Line { a, b } = e.shape else { continue };
        if !part(e) {
            continue;
        }
        let (lo, hi) = (key([a[0].min(b[0]) - tol, a[1].min(b[1]) - tol]), key([a[0].max(b[0]) + tol, a[1].max(b[1]) + tol]));
        if (hi.0 - lo.0 + 1) * (hi.1 - lo.1 + 1) > 400 {
            continue;
        }
        for x in lo.0..=hi.0 {
            for y in lo.1..=hi.1 {
                grid.entry((x, y)).or_default().push(i);
            }
        }
    }
    let ends: Vec<Point> = entities.iter().filter(|e| part(e)).flat_map(|e| geom_ends(&e.shape)).collect();
    // Where each line is cut: how far along it (0 to 1), and the end it is cut at (exactly there,
    // so the pieces meet that end and not a point beside it).
    let mut cuts: HashMap<usize, Vec<(f64, Point)>> = HashMap::default();
    for &p in &ends {
        let Some(near) = grid.get(&key(p)) else { continue };
        for &i in near {
            let Shape::Line { a, b } = entities[i].shape else { continue };
            let l = dist(a, b);
            if l < 3.0 * tol || dist(p, a) < tol || dist(p, b) < tol {
                continue;
            }
            let t = ((p[0] - a[0]) * (b[0] - a[0]) + (p[1] - a[1]) * (b[1] - a[1])) / (l * l);
            let off = ((p[0] - a[0]) * (b[1] - a[1]) - (p[1] - a[1]) * (b[0] - a[0])).abs() / l;
            if off < tol && t * l > tol && (1.0 - t) * l > tol {
                cuts.entry(i).or_default().push((t, p));
            }
        }
    }
    let mut order: Vec<usize> = cuts.keys().copied().collect();
    order.sort_unstable();
    for i in order {
        let Shape::Line { a, b } = entities[i].shape else { continue };
        let mut ts = cuts[&i].clone();
        ts.sort_by(|x, y| x.0.total_cmp(&y.0));
        ts.dedup_by(|x, y| (x.0 - y.0).abs() * dist(a, b) < tol);
        let mut from = a;
        let (layer, style) = (entities[i].layer.clone(), entities[i].style.clone());
        for &(_, p) in &ts {
            entities.push(Entity { shape: Shape::Line { a: from, b: p }, layer: layer.clone(), style: style.clone() });
            from = p;
        }
        entities[i].shape = Shape::Line { a: from, b };
    }
}

/// A scrap of the part's line under two `tol`s long, loose at one end and hanging off a joint
/// where two other lines already meet (an arrow's stem left on the edge it points at), is
/// dropped: it would make that joint three-way, and the loop through it would not be found. So
/// are a tiny triangle's two shorter sides.
pub(crate) fn drop_hanging_stubs(entities: &mut Vec<Entity>, tol: f64) {
    let solid = |e: &Entity| e.layer == "0" && e.style == Style::Solid;
    let ends: Vec<(usize, Point)> = entities.iter().enumerate().filter(|(_, e)| solid(e)).flat_map(|(i, e)| geom_ends(&e.shape).into_iter().map(move |p| (i, p))).collect();
    let count = |p: Point, not: usize| ends.iter().filter(|&&(j, q)| j != not && dist(p, q) < tol).count();
    let stubs: Vec<usize> = entities.iter().enumerate().filter(|(_, e)| solid(e)).filter_map(|(i, e)| match e.shape {
        Shape::Line { a, b } if dist(a, b) < 2.0 * tol => {
            let (na, nb) = (count(a, i), count(b, i));
            ((na == 0 && nb >= 2) || (nb == 0 && na >= 2)).then_some(i)
        }
        _ => None,
    }).collect();
    // A corner traced as a tiny triangle (three scraps, each under three `tol`s, end to end): a
    // fork in the edge either way, so only its longest side, the direct way, stays.
    let short: Vec<(usize, Point, Point)> = entities.iter().enumerate().filter(|(_, e)| solid(e)).filter_map(|(i, e)| match e.shape {
        Shape::Line { a, b } if dist(a, b) < 3.0 * tol => Some((i, a, b)),
        _ => None,
    }).collect();
    let mut stubs = stubs;
    let meets = |x: (usize, Point, Point), y: (usize, Point, Point)| [x.1, x.2].iter().any(|p| dist(*p, y.1) < tol || dist(*p, y.2) < tol);
    for (n, &x) in short.iter().enumerate() {
        for (m, &y) in short.iter().enumerate().skip(n + 1) {
            if !meets(x, y) {
                continue;
            }
            for &z in &short[m + 1..] {
                // Three pieces, each meeting the other two, at three different corners.
                let corners = [x.1, x.2, y.1, y.2, z.1, z.2];
                let mut distinct: Vec<Point> = Vec::new();
                for c in corners {
                    if !distinct.iter().any(|d| dist(*d, c) < tol) {
                        distinct.push(c);
                    }
                }
                if meets(x, z) && meets(y, z) && distinct.len() == 3 {
                    let mut tri = [x, y, z];
                    tri.sort_by(|a, b| dist(a.1, a.2).total_cmp(&dist(b.1, b.2)));
                    stubs.push(tri[0].0);
                    stubs.push(tri[1].0);
                }
            }
        }
    }
    let mut k = 0;
    entities.retain(|_| {
        let keep = !stubs.contains(&k);
        k += 1;
        keep
    });
}

/// A slot whose ends are bosses' own circles (drawn as one line with them, so traced as the
/// circles) has edges that end on the circles and nothing closing it. An arc of the circle is added
/// between two edges that land side by side on it and run to the same other circle, where they
/// land side by side too: the slot's end, as a CAD drawing would have it, the circle kept whole.
/// Which pairs: going round a circle from its back (the widest stretch with nothing landing), the
/// edges alternate the part's outline and a slot's sides: the second with the third, the fourth
/// with the fifth, and so on. `tol`: how near ends meet.
pub(crate) fn close_slots_on_circles(entities: &mut Vec<Entity>, tol: f64) {
    let circles: Vec<(Point, f64)> = entities.iter().filter(|e| e.layer == "0" && e.style == Style::Solid).filter_map(|e| match e.shape {
        Shape::Circle { centre, radius } => Some((centre, radius)),
        _ => None,
    }).collect();
    if circles.len() < 2 {
        return;
    }
    let pieces: Vec<(usize, Point, Point)> = entities.iter().enumerate().filter(|(_, e)| e.layer == "0" && e.style == Style::Solid).filter_map(|(i, e)| {
        let g = geom_ends(&e.shape);
        (g.len() == 2 && matches!(e.shape, Shape::Line { .. } | Shape::Arc { .. })).then(|| (i, g[0], g[1]))
    }).collect();
    let on = |p: Point| circles.iter().position(|&(c, r)| (dist(p, c) - r).abs() < 1e-6 * r.max(1.0));
    let meeting = |p: Point, not: usize| -> Vec<usize> { (0..pieces.len()).filter(|&k| k != not && (dist(pieces[k].1, p) < tol || dist(pieces[k].2, p) < tol)).collect() };
    // From an end on a circle, along its chain (each joint two pieces) to where it lands again.
    let walk = |start: usize, from: Point| -> Option<(usize, Point)> {
        let (mut k, mut p) = (start, from);
        for _ in 0..pieces.len() {
            let q = if dist(pieces[k].1, p) < dist(pieces[k].2, p) { pieces[k].2 } else { pieces[k].1 };
            if let Some(c) = on(q) {
                return Some((c, q));
            }
            // Not counting a scrap hanging off the joint (an arrow's stem left on the edge).
            let next: Vec<usize> = meeting(q, k)
                .into_iter()
                .filter(|&m| {
                    let (_, a, b) = pieces[m];
                    let far = if dist(a, q) < dist(b, q) { b } else { a };
                    !(dist(a, b) < 2.0 * tol && meeting(far, m).is_empty() && on(far).is_none())
                })
                .collect();
            if next.len() != 1 {
                            return None;
            }
            (k, p) = (next[0], q);
        }
        None
    };
    // Landings on each circle: (angle, the point, the circle and point at the chain's other end).
    let mut landings: Vec<Vec<(f64, Point, usize, Point)>> = vec![Vec::new(); circles.len()];
    for (k, &(_, a, b)) in pieces.iter().enumerate() {
        for p in [a, b] {
            let Some(c) = on(p) else { continue };
            if !meeting(p, k).is_empty() {
                continue;
            }
            if let Some((c2, q)) = walk(k, p) {
                if c2 != c {
                    let (centre, _) = circles[c];
                    landings[c].push(((p[1] - centre[1]).atan2(p[0] - centre[0]).to_degrees().rem_euclid(360.0), p, c2, q));
                }
            }
        }
    }
    // In order from each circle's back.
    let ordered = |c: usize| -> Vec<(f64, Point, usize, Point)> {
        let mut l = landings[c].clone();
        l.sort_by(|a, b| a.0.total_cmp(&b.0));
        if l.len() < 2 {
            return l;
        }
        let gap = |k: usize| (l[(k + 1) % l.len()].0 - l[k].0).rem_euclid(360.0);
        let back = (0..l.len()).max_by(|&a, &b| gap(a).total_cmp(&gap(b))).unwrap();
        let n = l.len();
        l.rotate_left((back + 1) % n);
        l
    };
    let mut added = Vec::new();
    for c in 0..circles.len() {
        let l = ordered(c);
        if l.len() < 4 || l.len() % 2 == 1 {
            continue;
        }
        for k in (1..l.len() - 1).step_by(2) {
            let (x, y) = (&l[k], &l[k + 1]);
            if x.2 != y.2 || x.2 < c {
                continue; // each pair once, from the lower-numbered circle
            }
            // Side by side on the other circle too.
            let other = ordered(x.2);
            let at = |q: Point| other.iter().position(|o| dist(o.1, q) < 1e-9);
            let (Some(i), Some(j)) = (at(x.3), at(y.3)) else { continue };
            if i.abs_diff(j) != 1 || i.min(j) % 2 == 0 {
                continue;
            }
            for (circle, p, q) in [(c, x.1, y.1), (x.2, x.3, y.3)] {
                let (centre, radius) = circles[circle];
                let ang = |p: Point| (p[1] - centre[1]).atan2(p[0] - centre[0]).to_degrees().rem_euclid(360.0);
                let (a, b) = (ang(p), ang(q));
                // The shorter way round: the side facing the slot, not the circle's back.
                let (start, end) = if (b - a).rem_euclid(360.0) <= 180.0 { (a, b) } else { (b, a) };
                added.push(Entity { shape: Shape::Arc { centre, radius, start, end }, layer: "0".into(), style: Style::Solid });
            }
        }
    }
    entities.extend(added);
}

/// Where an edge runs smoothly into a circle (a link's web into its boss), the two lines are one
/// stroke for a long way, and that stretch traces as the circle: the edge stops where the strokes
/// part, a few pixels off the circle, short of where it truly meets it. A loose end of the part's
/// line or arc within `reach` of a circle, coming in along it (within 60 degrees: a line ending
/// square on a hole a hair short is carried on to it below), moves onto the circle: a line's end
/// straight to it, an arc kept through its other end and its middle. Further off (up to three
/// times `reach`), an end carried straight on that meets a circle moves to where it meets it (a
/// slot's corner merged into a boss leaves its edge heading into it at any angle). Leaders and
/// dimension lines are set aside before this, so only the part's lines are moved. `tol`: how near
/// ends meet.
pub(crate) fn ends_onto_circles(entities: &mut [Entity], reach: f64, tol: f64) {
    let circles: Vec<(Point, f64)> = entities.iter().filter(|e| e.layer == "0").filter_map(|e| match e.shape {
        Shape::Circle { centre, radius } => Some((centre, radius)),
        _ => None,
    }).collect();
    if circles.is_empty() {
        return;
    }
    // Loose among the part's lines: a leader's thin end by it joins nothing.
    let ends: Vec<Point> = entities.iter().filter(|e| e.layer == "0").flat_map(|e| geom_ends(&e.shape)).collect();
    let loose = |p: Point| ends.iter().filter(|q| dist(**q, p) < tol).count() <= 1;
    let unit = |v: Point| {
        let l = (v[0] * v[0] + v[1] * v[1]).sqrt();
        [v[0] / l, v[1] / l]
    };
    // Where an end lands on a circle it lies by, coming in along it; or, further off, where it
    // would meet one carried straight on (a slot's corner merged with a boss for longer).
    let landing = |p: Point, dir: Point, out: Point| -> Option<Point> {
        let near = circles.iter().filter(|(c, r)| (dist(p, *c) - r).abs() < reach && dist(p, *c) > 1e-9).find_map(|&(c, r)| {
            let radial = unit([p[0] - c[0], p[1] - c[1]]);
            let along = (dir[0] * radial[0] + dir[1] * radial[1]).abs();
            (along < 0.87).then(|| [c[0] + r * radial[0], c[1] + r * radial[1]])
        });
        near.or_else(|| {
            // `out`: the way the end points, away from the rest of its line.
            circles.iter().filter_map(|&(c, r)| {
                let f = [p[0] - c[0], p[1] - c[1]];
                let b = f[0] * out[0] + f[1] * out[1];
                let disc = b * b - (f[0] * f[0] + f[1] * f[1] - r * r);
                if disc < 0.0 {
                    return None;
                }
                let t = -b - disc.sqrt();
                let t = if t > 1e-9 { t } else { -b + disc.sqrt() };
                let hit = [p[0] + t * out[0], p[1] + t * out[1]];
                (t > 1e-9 && t < 3.0 * reach).then_some((t, hit))
            }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, hit)| hit)
        })
    };
    for i in 0..entities.len() {
        if entities[i].layer != "0" || entities[i].style != Style::Solid {
            continue;
        }
        match entities[i].shape {
            Shape::Line { a, b } => {
                let dir = unit([b[0] - a[0], b[1] - a[1]]);
                let (mut na, mut nb) = (a, b);
                if loose(a) {
                    if let Some(q) = landing(a, dir, [-dir[0], -dir[1]]) {
                        na = q;
                    }
                }
                if loose(b) {
                    if let Some(q) = landing(b, dir, dir) {
                        nb = q;
                    }
                }
                if dist(na, nb) > tol {
                    entities[i].shape = Shape::Line { a: na, b: nb };
                }
            }
            Shape::Arc { centre, radius, start, end } => {
                let at = |t: f64| [centre[0] + radius * t.to_radians().cos(), centre[1] + radius * t.to_radians().sin()];
                let sweep = (end - start).rem_euclid(360.0);
                let (p0, pm, p1) = (at(start), at(start + sweep / 2.0), at(end));
                // An arc's direction at an end: along its tangent there (anticlockwise, so out of
                // its end and back out of its start).
                let tangent = |p: Point| unit([-(p[1] - centre[1]), p[0] - centre[0]]);
                let (mut q0, mut q1) = (p0, p1);
                if loose(p0) {
                    let t = tangent(p0);
                    if let Some(q) = landing(p0, t, [-t[0], -t[1]]) {
                        q0 = q;
                    }
                }
                if loose(p1) {
                    if let Some(q) = landing(p1, tangent(p1), tangent(p1)) {
                        q1 = q;
                    }
                }
                if (q0 != p0 || q1 != p1) && dist(q0, q1) > tol {
                    if let Some(arc) = arc_through_three(q0, pm, q1) {
                        entities[i].shape = arc;
                    }
                }
            }
            _ => {}
        }
    }
}

/// The arc from `a` through `m` to `b`.
fn arc_through_three(a: Point, m: Point, b: Point) -> Option<Shape> {
    let d = 2.0 * (a[0] * (m[1] - b[1]) + m[0] * (b[1] - a[1]) + b[0] * (a[1] - m[1]));
    if d.abs() < 1e-12 {
        return None;
    }
    let sq = |p: Point| p[0] * p[0] + p[1] * p[1];
    let c = [
        (sq(a) * (m[1] - b[1]) + sq(m) * (b[1] - a[1]) + sq(b) * (a[1] - m[1])) / d,
        (sq(a) * (b[0] - m[0]) + sq(m) * (a[0] - b[0]) + sq(b) * (m[0] - a[0])) / d,
    ];
    let ang = |p: Point| (p[1] - c[1]).atan2(p[0] - c[0]).to_degrees();
    let (ta, tm, tb) = (ang(a), ang(m), ang(b));
    let ccw = (tm - ta).rem_euclid(360.0) < (tb - ta).rem_euclid(360.0);
    let (start, end) = if ccw { (ta, tb) } else { (tb, ta) };
    Some(Shape::Arc { centre: c, radius: dist(a, c), start, end })
}

/// In a drawing of one weight, what is left of a leader once its note and the rest of it are set
/// aside: a slanted stroke shorter than `short` (a drawing shrunk for a web page puts its notes
/// close to their holes) that meets no other line of the part at either end (within `tol`) and
/// meets annotation at one. An outline's slanted edge meets its neighbours at both ends.
fn leader_tips(entities: &mut [Entity], short: f64, tol: f64) {
    let slanted = |a: Point, b: Point| (10.0..=80.0).contains(&(b[1] - a[1]).atan2(b[0] - a[0]).to_degrees().rem_euclid(90.0));
    let tips: Vec<usize> = (0..entities.len())
        .filter(|&i| entities[i].layer == "0" && entities[i].style == Style::Solid)
        .filter(|&i| matches!(entities[i].shape, Shape::Line { a, b } if dist(a, b) < short && slanted(a, b)))
        .collect();
    if tips.is_empty() {
        return;
    }
    let ends: Vec<(bool, Point)> = entities.iter().flat_map(|e| {
        let part = e.layer == "0";
        geom_ends(&e.shape).into_iter().map(move |p| (part, p))
    }).collect();
    let part_at = |p: Point| ends.iter().filter(|(part, q)| *part && dist(*q, p) < tol).count() > 1;
    let note_at = |p: Point| ends.iter().any(|(part, q)| !*part && dist(*q, p) < tol);
    for i in tips {
        let Shape::Line { a, b } = entities[i].shape else { continue };
        if !part_at(a) && !part_at(b) && (note_at(a) || note_at(b)) {
            entities[i].layer = THIN.into();
        }
    }
}

/// In a drawing of one weight, lettering (thick, as the lines are): a cluster of strokes that
/// meet (within `tol`), all within `small` (5 mm on the paper), is a letter or a word, set aside as text, when it has a
/// stroke end free (a pocket or slot that small is a closed loop) or lies inside no bigger cluster
/// but the border (a closed digit, a 0 or an 8, beside a dimension, not inside a view).
fn lettering(entities: &mut [Entity], small: f64, tol: f64) {
    let idx: Vec<usize> = (0..entities.len()).filter(|&i| entities[i].layer == "0" && entities[i].style == Style::Solid).collect();
    if idx.is_empty() {
        return;
    }
    let segs: Vec<Vec<crate::geom::Segment>> = idx.iter().map(|&i| crate::geom::segments(&entities[i].shape)).collect();
    let ext: Vec<Option<crate::geom::Extent>> = segs.iter().map(|s| crate::geom::extent_of(s)).collect();
    // Clusters: entities whose segments come within tol (on a grid of tol-sized cells).
    let mut parent: Vec<usize> = (0..idx.len()).collect();
    fn root(p: &mut Vec<usize>, mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let cell = 4.0 * tol;
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    for (k, e) in ext.iter().enumerate() {
        let Some(e) = e else { continue };
        for gx in ((e[0][0] - tol) / cell).floor() as i64..=((e[1][0] + tol) / cell).floor() as i64 {
            for gy in ((e[0][1] - tol) / cell).floor() as i64..=((e[1][1] + tol) / cell).floor() as i64 {
                grid.entry((gx, gy)).or_default().push(k);
            }
        }
    }
    for members in grid.values() {
        for (n, &k) in members.iter().enumerate() {
            for &m in &members[n + 1..] {
                if root(&mut parent, k) == root(&mut parent, m) {
                    continue;
                }
                let near = segs[k].iter().any(|s| segs[m].iter().any(|t| crate::geom::distance(*s, *t) < tol));
                if near {
                    let (rk, rm) = (root(&mut parent, k), root(&mut parent, m));
                    parent[rk] = rm;
                }
            }
        }
    }
    let mut clusters: HashMap<usize, Vec<usize>> = HashMap::default();
    for k in 0..idx.len() {
        let r = root(&mut parent, k);
        clusters.entry(r).or_default().push(k);
    }
    let boxes: Vec<(Vec<usize>, crate::geom::Extent)> = clusters
        .into_values()
        .filter_map(|ks| ks.iter().filter_map(|&k| ext[k]).reduce(crate::geom::union).map(|e| (ks, e)))
        .collect();
    let ends: Vec<Point> = idx.iter().flat_map(|&i| geom_ends(&entities[i].shape)).collect();
    let free = |p: Point| ends.iter().filter(|q| dist(**q, p) < tol).count() <= 1;
    // The border (the largest cluster) holds everything: inside it is not inside a view.
    let largest = boxes.iter().map(|(_, o)| crate::geom::width(*o).max(crate::geom::height(*o))).fold(0.0, f64::max);
    let mut text: Vec<usize> = Vec::new();
    for (ks, e) in &boxes {
        if crate::geom::width(*e).max(crate::geom::height(*e)) > small {
            continue;
        }
        // A single circle is a hole, however small.
        if ks.len() == 1 && matches!(entities[idx[ks[0]]].shape, Shape::Circle { .. }) {
            continue;
        }
        let open = ks.iter().any(|&k| geom_ends(&entities[idx[k]].shape).into_iter().any(|p| free(p)));
        let inside = boxes.iter().any(|(_, o)| {
            let size = crate::geom::width(*o).max(crate::geom::height(*o));
            size > small && size < 0.5 * largest && crate::geom::contains(*o, *e, 0.0)
        });
        if open || !inside {
            text.extend(ks.iter().map(|&k| idx[k]));
        }
    }
    for i in text {
        entities[i].layer = "SCAN TEXT ANNOTATION".into();
    }
}

/// Small gaps in outlines: where a leader's arrowhead or a dimension's line lands on an outline,
/// the stroke there is set aside with it, leaving the outline broken by a few pixels, and the view
/// falls in two. Two thick ends each meeting nothing else (within `tol`), no more than `gap` apart,
/// are joined by a short thick line; up to twice that when the lines head for each other, one
/// straight at the gap (within 20 degrees) and the other near enough (45: an arrowhead landing
/// square on an edge takes more of it, and leaves that side ragged). A stub shorter than two `tol`s (the
/// arrow's stem left behind) does not count as meeting an end. (Thick to thick only: thin lines'
/// gaps are dashes.)
fn bridge_gaps(entities: &mut Vec<Entity>, gap: f64, tol: f64) {
    let stub = |e: &Entity| matches!(e.shape, Shape::Line { a, b } if dist(a, b) < 2.0 * tol);
    let ends: Vec<(usize, Point)> = entities
        .iter()
        .enumerate()
        .filter(|(_, e)| e.layer == "0" && e.style == Style::Solid)
        .flat_map(|(i, e)| geom_ends(&e.shape).into_iter().map(move |p| (i, p)))
        .collect();
    let free: Vec<(usize, Point)> = ends
        .iter()
        .copied()
        .filter(|&(i, _)| !stub(&entities[i]))
        .filter(|&(i, p)| !ends.iter().any(|&(j, q)| j != i && !stub(&entities[j]) && dist(p, q) < tol))
        .collect();
    // The way each free end points, out of its line.
    let out = |i: usize, p: Point| -> Option<Point> {
        let g = geom_ends(&entities[i].shape);
        let (a, b) = match entities[i].shape {
            Shape::Line { a, b } => (a, b),
            Shape::Arc { centre, .. } => {
                let t = [-(p[1] - centre[1]), p[0] - centre[0]];
                let l = (t[0] * t[0] + t[1] * t[1]).sqrt();
                let t = [t[0] / l, t[1] / l];
                // Anticlockwise tangent leaves the end; it enters at the start.
                return Some(if g.first().is_some_and(|q| dist(*q, p) < 1e-9) { [-t[0], -t[1]] } else { t });
            }
            _ => return None,
        };
        let (from, to) = if dist(b, p) < dist(a, p) { (a, b) } else { (b, a) };
        let l = dist(from, to);
        (l > 1e-9).then(|| [(to[0] - from[0]) / l, (to[1] - from[1]) / l])
    };
    let facing = |k: (usize, Point), m: (usize, Point)| {
        let d = dist(k.1, m.1);
        let v = [(m.1[0] - k.1[0]) / d, (m.1[1] - k.1[1]) / d];
        match (out(k.0, k.1), out(m.0, m.1)) {
            (Some(a), Some(b)) => {
                let (x, y) = (a[0] * v[0] + a[1] * v[1], -(b[0] * v[0] + b[1] * v[1]));
                x.max(y) > 0.94 && x.min(y) > 0.7
            }
            _ => false,
        }
    };
    let mut used = vec![false; free.len()];
    let mut bridges = Vec::new();
    for k in 0..free.len() {
        if used[k] {
            continue;
        }
        let (i, p) = free[k];
        let best = (0..free.len())
            .filter(|&m| m != k && !used[m] && free[m].0 != i)
            .map(|m| (m, dist(p, free[m].1)))
            .filter(|&(m, d)| d <= gap || (d <= 2.0 * gap && facing(free[k], free[m])))
            // Not two ends a short piece already joins.
            .filter(|&(m, _)| !entities.iter().any(|e| e.layer == "0" && stub(e) && { let g = geom_ends(&e.shape); g.iter().any(|q| dist(*q, p) < tol) && g.iter().any(|q| dist(*q, free[m].1) < tol) }))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((m, _)) = best {
            used[k] = true;
            used[m] = true;
            bridges.push(Entity { shape: Shape::Line { a: p, b: free[m].1 }, layer: "0".into(), style: Style::Solid });
        }
    }
    entities.extend(bridges);
}

/// Rejoins straight lines that thinning broke where others cross or meet them: two lines whose
/// ends are within `gap` of each other, each in line with the other (within a couple of pixels),
/// and running on in the same direction, become one. Thinning can shift the two halves of a line
/// where it crosses others, so their ends need not meet. A dimension's tick, crossed by its
/// dimension line, is one tick again; a line crossed by another is one line.
pub(crate) fn join_straight(entities: &mut Vec<Entity>, tol: f64) {
    let gap = tol * 3.5;
    loop {
        let lines: Vec<(usize, Point, Point)> = entities
            .iter()
            .enumerate()
            .filter_map(|(i, e)| match e.shape {
                Shape::Line { a, b } if (e.layer == "0" || e.layer == THIN) && dist(a, b) > 1e-9 => Some((i, a, b)),
                _ => None,
            })
            .collect();
        let layer_of = |i: usize| entities[i].layer.clone();
        let cell = gap.max(1e-9);
        let mut grid: HashMap<(i64, i64), Vec<(usize, Point, Point)>> = HashMap::default();
        for &(i, a, b) in &lines {
            for (end, far) in [(a, b), (b, a)] {
                grid.entry(((end[0] / cell).floor() as i64, (end[1] / cell).floor() as i64)).or_default().push((i, end, far));
            }
        }
        let off = |p: Point, a: Point, b: Point| {
            let l = dist(a, b).max(1e-12);
            ((p[0] - a[0]) * (b[1] - a[1]) - (p[1] - a[1]) * (b[0] - a[0])).abs() / l
        };
        // Lines by the cells they pass through, to see what crosses a gap.
        let mut through: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
        for &(i, a, b) in &lines {
            let (x0, x1) = ((a[0].min(b[0]) / cell).floor() as i64, (a[0].max(b[0]) / cell).floor() as i64);
            let (y0, y1) = ((a[1].min(b[1]) / cell).floor() as i64, (a[1].max(b[1]) / cell).floor() as i64);
            if (x1 - x0 + 1) * (y1 - y0 + 1) > 400 {
                continue;
            }
            for x in x0..=x1 {
                for y in y0..=y1 {
                    through.entry((x, y)).or_default().push(i);
                }
            }
        }
        // Two short thin pieces with a clear gap between them, nothing crossing there: dashes of a
        // hidden line, kept apart for the dashes to be read as one (a line crossed by another is
        // broken where it crosses, and the crossing line runs through the gap).
        let short = 6.0 / pdf::MM_PER_PT;
        let dashes = |i: usize, j: usize, p: Point, q: Point| {
            let len = |k: usize| match entities[k].shape {
                Shape::Line { a, b } => dist(a, b),
                _ => f64::INFINITY,
            };
            if layer_of(i) != THIN || len(i) > short || len(j) > short || dist(p, q) < tol {
                return false;
            }
            let m = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
            let key = ((m[0] / cell).floor() as i64, (m[1] / cell).floor() as i64);
            !through.get(&key).is_some_and(|ks| ks.iter().any(|&k| {
                k != i && k != j && matches!(entities[k].shape, Shape::Line { a, b } if crate::geom::distance([a, b], [m, m]) < dist(p, q) / 2.0 + tol)
            }))
        };
        // Every merge this pass finds, each line in one at most; then the next pass, until none.
        // (One merge and a fresh scan each time took quadratic time on busy drawings.)
        let mut used = vec![false; entities.len()];
        let mut merges: Vec<(usize, usize, Point, Point)> = Vec::new();
        for &(i, a, b) in &lines {
            if used[i] {
                continue;
            }
            'ends: for (end_i, far_i) in [(a, b), (b, a)] {
                let (gx, gy) = ((end_i[0] / cell).floor() as i64, (end_i[1] / cell).floor() as i64);
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        for &(j, end_j, far_j) in grid.get(&(gx + dx, gy + dy)).map(|v| v.as_slice()).unwrap_or(&[]) {
                            // Thick to thick and thin to thin: a thin line is not part of a thick one.
                            if j == i || used[j] || dist(end_i, end_j) > gap || layer_of(i) != layer_of(j) {
                                continue;
                            }
                            let (u, v) = ([far_i[0] - end_i[0], far_i[1] - end_i[1]], [far_j[0] - end_j[0], far_j[1] - end_j[1]]);
                            let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
                            let cos = (u[0] * v[0] + u[1] * v[1]) / (lu * lv);
                            let allowed = 3.0f64.to_radians().max((tol * 1.5 / lu.min(lv)).atan()).min(15.0f64.to_radians());
                            // Opposite ways from the joint, and each end in line with the other line.
                            if cos < -allowed.cos() && off(end_j, end_i, far_i) < tol * 1.5 && off(end_i, end_j, far_j) < tol * 1.5 && !dashes(i, j, end_i, end_j) {
                                used[i] = true;
                                used[j] = true;
                                merges.push((i, j, far_i, far_j));
                                break 'ends;
                            }
                        }
                    }
                }
            }
        }
        if merges.is_empty() {
            break;
        }
        let mut gone: Vec<usize> = Vec::with_capacity(merges.len());
        for (i, j, a, b) in merges {
            entities[i].shape = Shape::Line { a, b };
            gone.push(j);
        }
        gone.sort_unstable();
        for j in gone.into_iter().rev() {
            entities.remove(j);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_thin_piece_of_an_outline_is_outline() {
        // An outline's upright edge, cut where a hatch line meets it, its piece below the hatch
        // line measured thin; the hatch line itself; and an extension line running on from the
        // edge's top to a free end.
        let line = |a: Point, b: Point, layer: &str| Entity { shape: Shape::Line { a, b }, layer: layer.into(), style: Style::Solid };
        let mut entities = vec![
            line([0.0, 50.0], [0.0, 20.0], "0"),
            line([0.0, 20.0], [0.0, 12.0], THIN),
            line([0.0, 12.0], [0.0, 0.0], "0"),
            line([0.0, 0.0], [30.0, 0.0], "0"),
            line([0.0, 20.0], [-8.0, 12.0], THIN),
            line([-8.0, 12.0], [-8.0, 4.0], "0"),
            line([0.0, 50.0], [0.0, 58.0], THIN),
        ];
        outline_bridges(&mut entities, 1.0, 12.0);
        let layers: Vec<&str> = entities.iter().map(|e| e.layer.as_str()).collect();
        assert_eq!(layers, vec!["0", "0", "0", "0", THIN, "0", THIN]);
    }

    #[test]
    fn a_coarse_scans_dimension_lines_traced_as_dashes_still_take_their_numbers() {
        // A boss 60 across (a circle on layer 0, its centre at (50, 50)) with a 30 bore, as a
        // coarse JPEG traces a thin line in pieces: a level dimension "105" whose line and
        // extension lines were taken for a centre line (long and short dashes) and a dashed line
        // on the part's layer, from the boss's centre to a hole's centre 105 to the right; an
        // upright "15" from the bore's bottom (an extreme, no corner) to a line level with the
        // bore's centre, its extension lines traced short of the bore; and "Ø30" beside the
        // level centre line through both, which is no diameter's line.
        let ent = |shape: Shape, layer: &str, style: Style| Entity { shape, layer: layer.into(), style };
        let line = |a: Point, b: Point, layer: &str, style: Style| ent(Shape::Line { a, b }, layer, style);
        let entities = vec![
            ent(Shape::Circle { centre: [50.0, 50.0], radius: 30.0 }, "0", Style::Solid),
            ent(Shape::Circle { centre: [50.0, 50.0], radius: 15.0 }, "0", Style::Solid),
            ent(Shape::Circle { centre: [155.0, 50.0], radius: 10.0 }, "0", Style::Solid),
            line([20.0, 50.0], [80.0, 50.0], "0", Style::Solid),
            // 105, below: extension lines down from the centres, the line between them.
            line([50.0, 15.0], [50.0, 0.0], THIN, Style::Centre),
            line([155.0, 35.0], [155.0, 0.0], THIN, Style::Hidden),
            line([50.0, 4.0], [155.0, 4.0], THIN, Style::Centre),
            // 15, to the left: extension lines from short of the bore, the line between them.
            line([31.0, 35.0], [42.0, 35.0], THIN, Style::Hidden),
            line([31.0, 50.0], [42.0, 50.0], THIN, Style::Hidden),
            line([34.0, 35.0], [34.0, 50.0], THIN, Style::Centre),
            // The centre line through both bosses, long.
            line([10.0, 50.0], [180.0, 50.0], THIN, Style::Centre),
        ];
        let words = vec![
            ("105".to_string(), [102.0, 7.0], 0.0, 4.0),
            ("15".to_string(), [31.0, 42.5], 90.0, 4.0),
            ("Ø30".to_string(), [120.0, 53.0], 0.0, 4.0),
        ];
        let (dims, used) = dimensions_from_numbers(&entities, &words, true, 0.5);
        assert_eq!(used, vec![0, 1], "{dims:?}");
        let ends: Vec<(String, Point, Point)> = dims
            .iter()
            .map(|d| match &d.shape {
                Shape::Dimension { text, from: Some(f), to: Some(t), .. } => (text.clone().unwrap(), *f, *t),
                other => panic!("{other:?}"),
            })
            .collect();
        // 105 from centre to centre (not the circles' bottoms); 15 from the bore's bottom.
        assert_eq!(ends[0].0, "105");
        assert!([ends[0].1, ends[0].2].contains(&[50.0, 50.0]) && [ends[0].1, ends[0].2].contains(&[155.0, 50.0]), "{ends:?}");
        assert_eq!(ends[1].0, "15");
        assert!([ends[1].1, ends[1].2].contains(&[50.0, 35.0]), "{ends:?}");
    }

    #[test]
    fn a_dimension_is_found_from_its_number() {
        // A plate 100 x 50 (points) on layer 0; above it a thin dimension line broken around its
        // number "100", with extension lines up from the top corners; beside it an upright one,
        // whole, its number "50" written level beside it; and "Ø8", which is not a straight
        // dimension's number and is left for its leader.
        let line = |a: Point, b: Point, layer: &str| Entity { shape: Shape::Line { a, b }, layer: layer.into(), style: Style::Solid };
        let mut entities = vec![
            line([0.0, 0.0], [100.0, 0.0], "0"),
            line([100.0, 0.0], [100.0, 50.0], "0"),
            line([100.0, 50.0], [0.0, 50.0], "0"),
            line([0.0, 50.0], [0.0, 0.0], "0"),
            // 100: extension lines from just above the corners to past the dimension line.
            line([0.0, 52.0], [0.0, 64.0], THIN),
            line([100.0, 52.0], [100.0, 64.0], THIN),
            line([0.0, 60.0], [44.0, 60.0], THIN),
            line([56.0, 60.0], [100.0, 60.0], THIN),
            // 50: to the right, extension lines from the right corners.
            line([102.0, 0.0], [114.0, 0.0], THIN),
            line([102.0, 50.0], [114.0, 50.0], THIN),
            line([110.0, 0.0], [110.0, 50.0], THIN),
        ];
        let words = vec![("100".to_string(), [50.0, 60.0], 0.0, 4.0), ("50".to_string(), [114.0, 25.0], 0.0, 4.0), ("Ø8".to_string(), [50.0, 25.0], 0.0, 4.0)];
        let (dims, used) = dimensions_from_numbers(&entities, &words, true, 0.5);
        assert_eq!(used, vec![0, 1]);
        let got: Vec<(String, Point, Point, f64)> = dims
            .iter()
            .map(|d| match &d.shape {
                Shape::Dimension { text, from: Some(f), to: Some(t), angle, kind: crate::dxf::DimensionKind::Linear, .. } => (text.clone().unwrap(), *f, *t, *angle),
                other => panic!("{other:?}"),
            })
            .collect();
        // To the part's corners, not the ends of the extension lines.
        assert_eq!(got, vec![("100".to_string(), [0.0, 50.0], [100.0, 50.0], 0.0), ("50".to_string(), [100.0, 0.0], [100.0, 50.0], 90.0)]);
        // A number by no dimension line is left as it is.
        entities.truncate(4);
        let (dims, used) = dimensions_from_numbers(&entities, &words, true, 0.5);
        assert!(dims.is_empty() && used.is_empty());
    }

    #[test]
    fn thin_and_thick_are_split_past_shading_and_hairlines() {
        // Outlines 4 px, thin lines 2 px, and the edges of shading 10 px wide: split at 2 to 4.
        let many = |groups: &[(f64, usize)]| -> Vec<(f64, usize)> { groups.iter().flat_map(|&(wd, n)| (0..10).map(move |k| (wd + 0.01 * k as f64, n / 10))).collect() };
        let w = many(&[(2.0, 5000), (4.0, 1200), (10.0, 300), (12.0, 300)]);
        let s = two_weights(&w).unwrap();
        assert!(s > 2.0 && s < 4.0, "{s}");
        // A coarse scan: hairlines under a pixel, dimension lines 2, outlines 2.9, clumps 8.
        let w = many(&[(0.75, 3800), (1.25, 1100), (2.0, 3600), (2.9, 8200), (8.0, 1500)]);
        let s = two_weights(&w).unwrap();
        assert!(s > 2.0 && s < 2.9, "{s}");
        // A textbook sheet: thin lines 1.8, outlines 2.6 (close weights) and the heavy edges of a
        // shaded picture 4.5: the outlines are the 2.6, so the split falls between them and 1.8.
        let w = many(&[(1.0, 300), (1.8, 2400), (2.2, 900), (2.6, 4000), (2.9, 900), (4.5, 600), (5.2, 150)]);
        let s = two_weights(&w).unwrap();
        assert!(s > 1.8 && s < 2.6, "{s}");
        // One weight, 2.75, with a few strokes of lettering at 1.75 to 2.5 (5% of the length): no
        // split.
        let w = many(&[(1.75, 330), (2.0, 200), (2.25, 150), (2.5, 150), (2.75, 15850), (3.0, 1100)]);
        assert_eq!(two_weights(&w), None);
    }

    #[test]
    fn solid_shading_goes_and_lines_stay() {
        // A filled disc 60 pixels across and a line 3 pixels wide, 200 dpi.
        let (w, h) = (200usize, 120usize);
        let mut ink = vec![false; w * h];
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f64 - 50.0, y as f64 - 60.0);
                ink[y * w + x] = dx.hypot(dy) < 30.0 || ((120..190).contains(&x) && (59..62).contains(&y));
            }
        }
        let mut grey: Vec<u8> = ink.iter().map(|&b| if b { 20 } else { 240 }).collect();
        assert_eq!(remove_fills(&mut ink, &mut grey, w, h, 1.5 / 25.4 * 200.0, 240.0), 1);
        assert!(!ink[60 * w + 50] && !ink[60 * w + 79], "the disc is gone, to its edge");
        assert!(ink[60 * w + 150], "the line stays");
    }

    #[test]
    fn thinning_a_thick_line_leaves_one_pixel_wide() {
        let (w, h) = (30, 9);
        let mut img = vec![false; w * h];
        for y in 3..6 {
            for x in 3..27 {
                img[y * w + x] = true;
            }
        }
        thin(&mut img, w, h);
        for x in 6..24 {
            assert_eq!((0..h).filter(|&y| img[y * w + x]).count(), 1, "column {x}");
        }
        let chains = trace(&img, w, h);
        assert_eq!(chains.len(), 1);
    }

    #[test]
    fn a_ring_is_one_closed_chain_and_fits_a_circle() {
        let (w, h) = (60, 60);
        let mut img = vec![false; w * h];
        for y in 0..h {
            for x in 0..w {
                let d = ((x as f64 - 30.0).powi(2) + (y as f64 - 30.0).powi(2)).sqrt();
                img[y * w + x] = (19.0..=21.5).contains(&d);
            }
        }
        thin(&mut img, w, h);
        let chains = trace(&img, w, h);
        let closed: Vec<&Chain> = chains.iter().filter(|c| c.closed).collect();
        assert_eq!(closed.len(), 1, "{} chains", chains.len());
        let pts: Vec<Point> = closed[0].points.iter().map(|&(x, y)| [x as f64, y as f64]).collect();
        let (c, r, rms) = fit_circle(&pts).unwrap();
        assert!(dist(c, [30.0, 30.0]) < 0.5 && (r - 20.2).abs() < 0.8 && rms < 0.6, "{c:?} {r} {rms}");
    }

    #[test]
    fn lines_broken_at_a_crossing_are_one_line_each_again() {
        let l = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        // A plus sign broken at its middle into four arms (one pair shifted apart a little, as
        // thinning leaves them), and an L whose corner is not a crossing.
        let mut es = vec![l([0.0, 5.0], [4.85, 5.0]), l([5.15, 5.05], [10.0, 5.05]), l([5.0, 0.0], [5.0, 5.0]), l([5.0, 5.0], [5.0, 10.0]), l([20.0, 0.0], [30.0, 0.0]), l([20.0, 0.0], [20.0, 10.0])];
        join_straight(&mut es, 0.1);
        assert_eq!(es.len(), 4);
        let lens: Vec<f64> = es.iter().map(|e| match e.shape { Shape::Line { a, b } => dist(a, b), _ => 0.0 }).collect();
        assert_eq!(lens.iter().filter(|l| (**l - 10.0).abs() < 1e-3).count(), 4, "{lens:?}");
    }

    #[test]
    fn a_corner_rounded_into_a_diagonal_is_square_again() {
        let l = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let mut es = vec![l([0.0, 10.0], [0.0, 1.0]), l([0.0, 1.0], [1.0, 0.0]), l([1.0, 0.0], [20.0, 0.0])];
        square_corners(&mut es, 2.0, false);
        assert_eq!(es.len(), 2);
        assert!(es.iter().all(|e| matches!(e.shape, Shape::Line { a, b } if a == [0.0, 0.0] || b == [0.0, 0.0])), "{es:?}");
    }

    #[test]
    fn thick_and_thin_lines_are_told_apart() {
        // Long lines 4 pixels wide and 2 wide: the split falls between.
        let widths = [(4.0, 300), (4.2, 200), (3.8, 250), (2.0, 400), (2.1, 100), (1.9, 300), (2.0, 5)];
        let split = two_weights(&widths).unwrap();
        assert!(split > 2.1 && split < 3.8, "{split}");
        // One weight only: nothing is split off.
        assert_eq!(two_weights(&[(3.0, 300), (3.2, 200), (2.9, 250), (3.1, 400)]), None);
        // The distance transform of a 5-pixel-wide bar: 3 (one pixel) at its edge, 9 (three) in
        // its middle.
        let (w, h) = (20, 9);
        let ink: Vec<bool> = (0..w * h).map(|i| (2..7).contains(&(i / w))).collect();
        let d = distance(&ink, w, h);
        assert_eq!((d[2 * w + 10], d[4 * w + 10]), (3, 9));
    }

    #[test]
    fn arcs_of_one_circle_are_the_circle() {
        let arc = |s: f64, e: f64, dx: f64| Entity { shape: Shape::Arc { centre: [10.0 + dx, 10.0], radius: 5.0 + dx, start: s, end: e }, layer: "0".into(), style: Style::Solid };
        let mut es = vec![arc(3.0, 87.0, 0.0), arc(93.0, 177.0, 0.05), arc(183.0, 267.0, -0.05), arc(273.0, 357.0, 0.0), arc(10.0, 80.0, 30.0)];
        merge_arcs(&mut es, 0.2);
        assert_eq!(es.len(), 2);
        let Shape::Circle { centre, radius } = es[1].shape else { panic!("{es:?}") };
        assert!(dist(centre, [10.0, 10.0]) < 0.05 && (radius - 5.0).abs() < 0.05);
    }

    #[test]
    fn a_small_gap_in_an_outline_is_bridged_and_a_wide_one_is_not() {
        // An outline broken by 0.8 where a leader's arrowhead landed, and two lines 5 apart.
        let thick = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let mut es = vec![thick([0.0, 0.0], [10.0, 0.0]), thick([10.8, 0.0], [20.0, 0.0]), thick([0.0, 10.0], [5.0, 10.0]), thick([10.0, 10.0], [15.0, 10.0])];
        bridge_gaps(&mut es, 1.2, 0.3);
        assert_eq!(es.len(), 5, "{es:?}");
        let Shape::Line { a, b } = es[4].shape else { panic!() };
        assert!((dist(a, [10.0, 0.0]) < 1e-9 && dist(b, [10.8, 0.0]) < 1e-9) || (dist(b, [10.0, 0.0]) < 1e-9 && dist(a, [10.8, 0.0]) < 1e-9), "{a:?} {b:?}");
    }

    #[test]
    fn a_fillet_traced_in_pieces_between_two_edges_is_one_tangent_arc() {
        // A corner of R8 (mm) between a level edge and an upright one, traced as five short
        // pieces (extension lines met it near both ends), with an arrowhead's stub hanging off
        // its middle: one arc, R8, the edges reaching its ends, and the stub gone.
        let thick = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let (c, r) = ([8.0, 8.0], 8.0);
        let at = |deg: f64| [c[0] + r * deg.to_radians().cos(), c[1] + r * deg.to_radians().sin()];
        let mut es = vec![thick([8.0, 0.0], [100.0, 0.0]), thick([0.0, 8.0], [0.0, 60.0])];
        let angles = [270.0, 250.0, 232.0, 214.0, 197.0, 180.0];
        for w in angles.windows(2) {
            es.push(thick(at(w[0]), at(w[1])));
        }
        es.push(thick(at(223.0), [at(223.0)[0] - 1.5, at(223.0)[1] - 1.5]));
        fillets_from_bends(&mut es, 4.0, 0.2);
        let arcs: Vec<(Point, f64)> = es.iter().filter_map(|e| match e.shape {
            Shape::Arc { centre, radius, .. } => Some((centre, radius)),
            _ => None,
        }).collect();
        assert_eq!(arcs.len(), 1, "{es:?}");
        assert!((arcs[0].1 - 8.0).abs() < 0.05 && dist(arcs[0].0, c) < 0.05, "{arcs:?}");
        assert_eq!(es.len(), 3, "the edges and the arc: {es:?}");
        let ends: Vec<Point> = es.iter().filter(|e| matches!(e.shape, Shape::Line { .. })).flat_map(|e| geom_ends(&e.shape)).collect();
        assert!(ends.iter().any(|&p| dist(p, [8.0, 0.0]) < 0.05) && ends.iter().any(|&p| dist(p, [0.0, 8.0]) < 0.05), "{ends:?}");
    }

    #[test]
    fn a_boss_and_its_bore_take_their_diameters_by_size() {
        // A boss 42 across round a bore 20 across, both noted on leaders along one line through
        // their centre, as the link's drawing has them: "Ø20" up and right, "Ø42" down and left,
        // the line traced in pieces, a gap where it crosses each circle. The piece from Ø20 ends on the
        // boss, so by its leader alone it would be the boss's.
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: THIN.into(), style: Style::Solid };
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let entities = vec![
            Entity { shape: Shape::Circle { centre: [0.0, 0.0], radius: 21.0 }, layer: "0".into(), style: Style::Solid },
            Entity { shape: Shape::Circle { centre: [0.0, 0.0], radius: 10.0 }, layer: "0".into(), style: Style::Solid },
            // (One line through the centre, both leaders on it, traced in pieces at each crossing.)
            line([21.5 * s, 21.5 * s], [45.0, 45.0]),
            line([10.0 * s, 10.0 * s], [20.5 * s, 20.5 * s]),
            line([-10.0 * s, -10.0 * s], [-20.5 * s, -20.5 * s]),
            line([-21.5 * s, -21.5 * s], [-45.0, -45.0]),
        ];
        let words = vec![("Ø20".to_string(), [47.0, 49.0], 45.0, 5.0), ("Ø42".to_string(), [-47.0, -45.0], 45.0, 5.0)];
        let (dims, used) = radial_from_numbers(&entities, &words, &[], 3.5 / pdf::MM_PER_PT);
        assert_eq!(used, vec![0, 1]);
        let spans: Vec<(String, f64)> = dims
            .iter()
            .map(|d| match &d.shape {
                Shape::Dimension { text: Some(t), from: Some(f), to: Some(o), .. } => (t.clone(), dist(*f, *o)),
                other => panic!("{other:?}"),
            })
            .collect();
        assert!((spans[0].1 - 20.0).abs() < 1e-9 && (spans[1].1 - 42.0).abs() < 1e-9, "{spans:?}");
    }

    #[test]
    fn a_number_on_a_leader_into_a_circle_is_its_diameter() {
        let line = |a: Point, b: Point, layer: &str| Entity { shape: Shape::Line { a, b }, layer: layer.into(), style: Style::Solid };
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let entities = vec![
            Entity { shape: Shape::Circle { centre: [0.0, 0.0], radius: 10.0 }, layer: "0".into(), style: Style::Solid },
            // The leader, from the circle out to the number at 45 degrees.
            line([10.0 * s, 10.0 * s], [30.0, 30.0], THIN),
            // A centre line across the circle, its end by nothing.
            line([-14.0, 0.0], [14.0, 0.0], THIN),
            Entity { shape: Shape::Arc { centre: [60.0, 0.0], radius: 5.0, start: 0.0, end: 90.0 }, layer: "0".into(), style: Style::Solid },
        ];
        let words = vec![
            ("Ø20".to_string(), [32.0, 34.0], 45.0, 5.0),
            // An R by the circle's centre line: a whole circle is given by its diameter.
            ("R10".to_string(), [18.0, 3.0], 0.0, 5.0),
        ];
        let (dims, used) = radial_from_numbers(&entities, &words, &[], 3.5 / pdf::MM_PER_PT);
        assert_eq!(used, vec![0]);
        let Shape::Dimension { kind, from: Some(from), to: Some(to), .. } = &dims[0].shape else { panic!() };
        assert_eq!(*kind, crate::dxf::DimensionKind::Diameter);
        assert!((dist(*from, *to) - 20.0).abs() < 1e-9 && (from[0] - 10.0 * s).abs() < 1e-9);
    }

    #[test]
    fn an_angle_is_read_from_its_arc_and_set_on_the_edges_its_extension_lines_carry_on() {
        // A countersink's 90 degrees: its cone's hidden edges, from (-6, 0) and (6, 0) in to
        // (-3, -3) and (3, -3), carried on above the part by thin extension lines, with an arc
        // across them about their meeting point (0, -6) and the 90° by it.
        let line = |a: Point, b: Point, layer: &str, style: Style| Entity { shape: Shape::Line { a, b }, layer: layer.into(), style };
        let mut entities = vec![
            line([-6.0, 0.0], [-3.0, -3.0], "0", Style::Hidden),
            line([6.0, 0.0], [3.0, -3.0], "0", Style::Hidden),
            line([-7.0, 1.0], [-16.0, 10.0], THIN, Style::Solid),
            line([7.0, 1.0], [16.0, 10.0], THIN, Style::Solid),
            Entity { shape: Shape::Arc { centre: [0.0, -6.0], radius: 20.0, start: 47.0, end: 133.0 }, layer: THIN.into(), style: Style::Solid },
        ];
        let words = vec![("90°".to_string(), [0.0, 17.0], 0.0, 3.0)];
        let (dims, used) = angles_from_numbers(&entities, &words, &[], 0.5);
        assert_eq!(used, vec![0]);
        // The extension lines are found first (they are what the arc meets) ...
        let Shape::Dimension { lines: Some(lines), .. } = dims[0].shape else { panic!() };
        assert!(lines.iter().all(|l| l.iter().all(|p| p[1] > 0.5)), "{lines:?}");
        // ... and become the edges they carry on, which the sketch holds.
        entities.extend(dims);
        angles_to_edges(&mut entities, 0.5);
        let Shape::Dimension { lines: Some(lines), .. } = entities[5].shape else { panic!() };
        let mut got: Vec<[Point; 2]> = lines.to_vec();
        got.sort_by(|a, b| a[0][0].total_cmp(&b[0][0]));
        assert_eq!(got, vec![[[-6.0, 0.0], [-3.0, -3.0]], [[6.0, 0.0], [3.0, -3.0]]]);
    }

    #[test]
    fn a_hidden_lines_short_ends_run_on_to_the_edges_and_its_first_dash_scrap_goes() {
        // A cone's hidden edge whose dashes, fitted to the ink, stop short of both faces (y = 0
        // and y = -3), with a scrap of its first dash traced solid on its own.
        let line = |a: Point, b: Point, style: Style| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style };
        let mut entities = vec![
            line([-20.0, 0.0], [20.0, 0.0], Style::Solid),
            line([-20.0, -3.0], [20.0, -3.0], Style::Solid),
            line([-5.6, -0.4], [-3.4, -2.6], Style::Hidden),
            line([-5.6, -0.4], [-5.8, -0.2], Style::Solid),
        ];
        hidden_to_edges(&mut entities, 1.5, 0.05);
        assert_eq!(entities.len(), 3, "the scrap goes");
        let Shape::Line { a, b } = entities[2].shape else { panic!() };
        assert!(dist(a, [-6.0, 0.0]) < 1e-6 && dist(b, [-3.0, -3.0]) < 1e-6, "{a:?} {b:?}");
    }

    #[test]
    fn a_radius_drawn_from_its_centre_is_that_arcs() {
        // A blend R25 (35 pt here), its radius drawn from the centre out to the arc, the R25
        // written along it inside the round.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let entities = vec![
            Entity { shape: Shape::Arc { centre: [0.0, 0.0], radius: 35.0, start: 180.0, end: 270.0 }, layer: "0".into(), style: Style::Solid },
            Entity { shape: Shape::Line { a: [0.5, -0.5], b: [-35.0 * s, -35.0 * s] }, layer: THIN.into(), style: Style::Solid },
        ];
        let words = vec![("R25".to_string(), [-12.0 * s + 4.0 * s, -12.0 * s - 4.0 * s], 45.0, 7.0)];
        let (dims, used) = radial_from_numbers(&entities, &words, &[], 3.5 / pdf::MM_PER_PT);
        assert_eq!(used, vec![0]);
        let Shape::Dimension { at: Some(tip), .. } = dims[0].shape else { panic!() };
        assert!(dist(tip, [-35.0 * s, -35.0 * s]) < 1e-6, "{tip:?}");
    }

    #[test]
    fn a_note_on_a_landing_and_a_note_along_a_short_leader_find_their_holes() {
        let line = |a: Point, b: Point, layer: &str| Entity { shape: Shape::Line { a, b }, layer: layer.into(), style: Style::Solid };
        let circle = |c: Point| Entity { shape: Shape::Circle { centre: c, radius: 10.0 }, layer: "0".into(), style: Style::Solid };
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let entities = vec![
            circle([0.0, 0.0]),
            // The note written level on a landing, clear of the view; the leader turns down at
            // the landing's end to the hole.
            line([-10.0 * s, 10.0 * s], [-40.0, 40.0], THIN),
            line([-40.0, 40.0], [-80.0, 40.0], THIN),
            circle([200.0, 0.0]),
        ];
        let words = vec![
            ("2xØ20".to_string(), [-60.0, 44.0], 0.0, 5.0),
            // Written along a leader only a millimetre or two long (not found as a line): the
            // line it is written on runs through the hole's centre.
            ("Ø20".to_string(), [200.0 + 20.0 * s, 20.0 * s], 45.0, 5.0),
        ];
        let (dims, used) = radial_from_numbers(&entities, &words, &[], 3.5 / pdf::MM_PER_PT);
        assert_eq!(used, vec![0, 1]);
        let tips: Vec<Point> = dims.iter().map(|d| match d.shape {
            Shape::Dimension { at: Some(at), .. } => at,
            _ => panic!(),
        }).collect();
        assert!(dist(tips[0], [-10.0 * s, 10.0 * s]) < 1e-6, "{tips:?}");
        assert!(dist(tips[1], [200.0 + 10.0 * s, 10.0 * s]) < 1e-6, "{tips:?}");
    }

    #[test]
    fn an_r_on_a_leader_to_a_sharp_corner_is_that_corners_radius() {
        // An outline's corner at the origin, a leader from just off it out to an R3 at 45
        // degrees: the round is too small to trace, so the R is given at the corner.
        let line = |a: Point, b: Point, layer: &str| Entity { shape: Shape::Line { a, b }, layer: layer.into(), style: Style::Solid };
        let entities = vec![line([0.0, -40.0], [0.0, 0.0], "0"), line([0.0, 0.0], [-40.0, 0.0], "0"), line([1.0, 1.0], [20.0, 20.0], THIN)];
        let words = vec![("R3".to_string(), [22.0, 25.0], 45.0, 5.0)];
        let (dims, used) = radial_from_numbers(&entities, &words, &[], 3.5 / pdf::MM_PER_PT);
        assert_eq!(used, vec![0]);
        let Shape::Dimension { kind, from: Some(from), to: Some(to), .. } = &dims[0].shape else { panic!() };
        assert_eq!(*kind, crate::dxf::DimensionKind::Radius);
        assert!(dist(*from, [0.0, 0.0]) < 1e-9 && from == to);
    }

    #[test]
    fn a_number_read_but_matched_to_no_dimension_is_kept_to_be_reported() {
        // The textbook sheet's 12 (a hole's width in the half section) and 50 (the boss's height,
        // its dimension line run into a centre line) are read, but no dimension line is found for
        // them: they set no size, and are said so. The scanned plate's thickness, 6, a short
        // dimension between ticks, is matched.
        let read_scan = |name: &str| {
            let bytes = std::fs::read(format!("{}/tests/drawings/scan/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
            read(&bytes, None, None).unwrap().1
        };
        assert_eq!(read_scan("textbook-bracket.jpg").unmatched, vec!["12".to_string(), "50".to_string()]);
        let plate = read_scan("plate-with-holes.png");
        assert!(plate.unmatched.is_empty() && plate.numbers >= 5, "{:?}", plate.unmatched);
    }

    #[test]
    fn a_round_too_small_to_trace_is_made_a_sharp_corner() {
        // A lug's wall (x = 40, up to z = 71) and the underside it hangs from (z = 75), the
        // underside split where the step met it, joined by a step of three short strokes (an
        // R6 at 1:2 on a coarse scan): the wall and both pieces of the underside run on to the
        // corner (40, 75), the strokes go. A single slanted stroke (a chamfer) stays.
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let mut es = vec![
            line([40.0, 30.0], [40.0, 71.0]),
            line([40.0, 71.0], [41.0, 73.0]),
            line([41.0, 73.0], [42.0, 73.0]),
            line([42.0, 73.0], [42.0, 75.0]),
            line([6.0, 75.0], [42.0, 75.0]),
            line([42.0, 75.0], [59.0, 75.0]),
            // A chamfer elsewhere.
            line([100.0, 30.0], [100.0, 70.0]),
            line([100.0, 70.0], [102.0, 72.0]),
            line([102.0, 72.0], [140.0, 72.0]),
        ];
        sharpen_tiny_rounds(&mut es, 7.0, 0.5);
        let lines: Vec<(Point, Point)> = es.iter().filter_map(|e| match e.shape { Shape::Line { a, b } => Some((a, b)), _ => None }).collect();
        assert_eq!(lines.len(), 6, "{lines:?}");
        assert!(lines.contains(&([40.0, 30.0], [40.0, 75.0])));
        assert!(lines.contains(&([6.0, 75.0], [40.0, 75.0])));
        assert!(lines.contains(&([40.0, 75.0], [59.0, 75.0])));
        assert!(lines.contains(&([100.0, 70.0], [102.0, 72.0])));
    }

    #[test]
    fn hatching_is_set_aside_and_leaders_at_its_angle_are_not() {
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        // A 100 x 60 outline, hatched at 45 degrees 8 apart, and three leaders at 45 degrees
        // well apart outside it (to a row of rounds).
        let mut es = vec![line([0.0, 0.0], [100.0, 0.0]), line([100.0, 0.0], [100.0, 60.0]), line([100.0, 60.0], [0.0, 60.0]), line([0.0, 60.0], [0.0, 0.0])];
        let mut k = 8.0;
        while k < 150.0 {
            // The line x - y = 100 - k (offsets 8 apart across it), clipped to the rectangle.
            let c = 100.0 - k;
            let (x0, y0) = if c >= 0.0 { (c, 0.0) } else { (0.0, -c) };
            let (x1, y1) = if c + 60.0 <= 100.0 { (c + 60.0, 60.0) } else { (100.0, 100.0 - c) };
            es.push(line([x0, y0], [x1, y1]));
            k += 8.0 * std::f64::consts::SQRT_2;
        }
        let hatch = es.len() - 4;
        for x in [150.0, 230.0, 330.0] {
            es.push(line([x, 100.0], [x + 15.0, 115.0]));
        }
        let n = set_aside_hatching(&mut es, 0.5, 7.0);
        assert_eq!(n, hatch);
        assert!(es[..4].iter().all(|e| e.layer == "0"));
        assert!(es[4..4 + hatch].iter().all(|e| e.layer == HATCH_LAYER));
        assert!(es[4 + hatch..].iter().all(|e| e.layer == "0"));
    }

    #[test]
    fn a_hairline_between_two_rows_of_pixels_is_ink() {
        // White paper, a black ink level of 20, and a line 40 pixels long that falls between rows
        // 10 and 11: 201 above, 172 below, neither dark enough for the threshold alone. A short
        // pair (a speck) and a lone light pixel are left as paper.
        let (w, h) = (60, 30);
        let mut grey = vec![255u8; w * h];
        for x in 10..50 {
            grey[10 * w + x] = 201;
            grey[11 * w + x] = 172;
        }
        grey[20 * w + 30] = 201;
        grey[21 * w + 30] = 172;
        grey[20 * w + 31] = 201;
        grey[21 * w + 31] = 172;
        grey[25 * w + 5] = 172;
        let mut ink = vec![false; w * h];
        faint_lines(&mut ink, &mut grey, w, h, 20.0, 255.0);
        assert!((10..50).all(|x| ink[11 * w + x] && !ink[10 * w + x]));
        assert_eq!(grey[11 * w + 30], 20);
        assert!(!ink[21 * w + 30] && !ink[25 * w + 5]);
        assert_eq!(ink.iter().filter(|&&i| i).count(), 40);
    }

    #[test]
    fn an_s_bend_inside_a_line_is_two_arcs() {
        // A level edge, then a round of 20 turning up, a round of 20 turning back level (a
        // textbook's reverse curve), and a level edge again: traced pixel by pixel.
        let mut pts: Vec<Point> = (0..=80).map(|i| [i as f64 * 0.5, 0.0]).collect();
        for i in 1..=60 {
            let t = (-90.0 + 90.0 * i as f64 / 60.0f64).to_radians();
            pts.push([40.0 + 20.0 * t.cos(), 20.0 + 20.0 * t.sin()]);
        }
        for i in 1..=60 {
            let t = (180.0 - 90.0 * i as f64 / 60.0f64).to_radians();
            pts.push([80.0 + 20.0 * t.cos(), 20.0 + 20.0 * t.sin()]);
        }
        pts.extend((1..=80).map(|i| [80.0 + i as f64 * 0.5, 40.0]));
        let pts: Vec<Point> = pts.iter().map(|p| [p[0].round(), p[1].round()]).collect();
        let shapes = fit(&pts, false, 1.0, 6.0);
        let radii: Vec<f64> = shapes.iter().filter_map(|e| match e.shape { Shape::Arc { radius, .. } => Some(radius), _ => None }).collect();
        assert_eq!(radii.len(), 2, "{shapes:?}");
        assert!(radii.iter().all(|r| (r - 20.0).abs() < 2.0), "{radii:?}");
        // Still one line from end to end: each piece starts where the last ends.
        let ends: Vec<[Point; 2]> = shapes.iter().map(|e| { let g = geom_ends(&e.shape); [g[0], g[1]] }).collect();
        for w in ends.windows(2) {
            assert!(w[0].iter().any(|p| w[1].iter().any(|q| dist(*p, *q) < 1e-6)), "{ends:?}");
        }
    }

    #[test]
    fn a_fillet_inside_a_line_is_a_tangent_arc_and_a_chamfer_stays_one() {
        // An L in pixels: along the bottom, a quarter circle of radius 18 at the corner, up.
        let mut pts: Vec<Point> = (0..=100).rev().map(|x| [18.0 + x as f64, 0.0]).collect();
        for k in 1..28 {
            let a = (270.0 - 90.0 * k as f64 / 28.0).to_radians();
            pts.push([18.0 + 18.0 * a.cos(), 18.0 + 18.0 * a.sin()]);
        }
        pts.extend((0..=100).map(|y| [0.0, 18.0 + y as f64]));
        let shapes = fit(&pts, false, 1.0, 6.0);
        let arcs: Vec<&Entity> = shapes.iter().filter(|e| matches!(e.shape, Shape::Arc { .. })).collect();
        assert_eq!(arcs.len(), 1, "{shapes:?}");
        let Shape::Arc { centre, radius, .. } = arcs[0].shape else { panic!() };
        assert!(dist(centre, [18.0, 18.0]) < 0.6 && (radius - 18.0).abs() < 0.6, "{centre:?} {radius}");
        // The lines either side end where the arc begins, tangent: at (18, 0) and (0, 18).
        let ends: Vec<Point> = shapes.iter().filter_map(|e| match e.shape { Shape::Line { a, b } => Some([a, b]), _ => None }).flatten().collect();
        assert!(ends.iter().any(|p| dist(*p, [18.0, 0.0]) < 0.6) && ends.iter().any(|p| dist(*p, [0.0, 18.0]) < 0.6), "{ends:?}");
        // A 45 degree chamfer of the same size stays straight lines.
        let mut ch: Vec<Point> = (0..=100).rev().map(|x| [18.0 + x as f64, 0.0]).collect();
        ch.extend((1..18).map(|k| [18.0 - k as f64, k as f64]));
        ch.extend((0..=100).map(|y| [0.0, 18.0 + y as f64]));
        assert!(fit(&ch, false, 1.0, 6.0).iter().all(|e| matches!(e.shape, Shape::Line { .. })));
    }

    #[test]
    fn a_leaders_tip_by_its_note_goes_and_a_slanted_edge_stays() {
        let e = |shape, layer: &str| Entity { shape, layer: layer.into(), style: Style::Solid };
        let mut es = vec![
            // The tip left between a hole and its note, the note set aside as text.
            e(Shape::Line { a: [0.0, 0.0], b: [1.0, 1.0] }, "0"),
            e(Shape::Line { a: [1.0, 1.0], b: [2.0, 1.0] }, "SCAN TEXT ANNOTATION"),
            // A short chamfer between two edges of the part.
            e(Shape::Line { a: [10.0, 0.0], b: [11.0, 1.0] }, "0"),
            e(Shape::Line { a: [0.0, -10.0], b: [10.0, 0.0] }, "0"),
            e(Shape::Line { a: [11.0, 1.0], b: [11.0, 10.0] }, "0"),
        ];
        leader_tips(&mut es, 3.0, 0.2);
        assert_eq!(es[0].layer, THIN);
        assert_eq!(es[2].layer, "0");
    }

    #[test]
    fn a_loop_traced_from_the_middle_of_a_big_round_still_has_it() {
        // A 100 x 120 outline (in pixels) with an R30 corner at its top right, traced point by
        // point starting half way round the corner: the round, cut in two where the trace starts
        // and ends, is still one arc, from the trace started on the top edge instead.
        let mut pts: Vec<Point> = Vec::new();
        let (c, r) = ([70.0, 90.0], 30.0);
        for k in 0..=24 {
            let t = (45.0 - 45.0 * k as f64 / 24.0).to_radians();
            pts.push([c[0] + r * t.cos(), c[1] + r * t.sin()]);
        }
        for y in (0..90).rev() {
            pts.push([100.0, y as f64]);
        }
        for x in (0..100).rev() {
            pts.push([x as f64, 0.0]);
        }
        for y in 1..=120 {
            pts.push([0.0, y as f64]);
        }
        for x in 1..=70 {
            pts.push([x as f64, 120.0]);
        }
        for k in 1..24 {
            let t = (90.0 - 45.0 * k as f64 / 24.0).to_radians();
            pts.push([c[0] + r * t.cos(), c[1] + r * t.sin()]);
        }
        let shapes = fit(&pts, true, 1.0, 5.0);
        let arcs: Vec<(Point, f64)> = shapes.iter().filter_map(|e| match e.shape { Shape::Arc { centre, radius, .. } => Some((centre, radius)), _ => None }).collect();
        assert_eq!(arcs.len(), 1, "{shapes:?}");
        assert!(dist(arcs[0].0, c) < 1.0 && (arcs[0].1 - r).abs() < 1.0, "{arcs:?}");
    }

    #[test]
    fn a_spur_off_a_straight_edge_goes_and_a_corner_stays() {
        // A chamfer's edge with lettering touching it: two short strokes hang off where the edge
        // is traced in two, ending free. A short edge at a corner (two edges meeting square) stays.
        let mut entities = vec![
            solid(Shape::Line { a: [0.0, 3.0], b: [10.0, 3.0] }),
            solid(Shape::Line { a: [10.0, 3.0], b: [60.0, 3.0] }),
            solid(Shape::Line { a: [10.0, 3.0], b: [10.25, 2.5] }),
            solid(Shape::Line { a: [10.25, 2.5], b: [10.5, 2.5] }),
            // An edge running into a corner, short of its next edge by a free end.
            solid(Shape::Line { a: [60.0, 3.0], b: [60.0, 40.0] }),
            solid(Shape::Line { a: [60.0, 40.0], b: [60.5, 40.0] }),
        ];
        drop_spurs(&mut entities, 1.0, 0.05);
        let lines: Vec<Shape> = entities.iter().map(|e| e.shape.clone()).collect();
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert!(!lines.contains(&Shape::Line { a: [10.0, 3.0], b: [10.25, 2.5] }));
        assert!(lines.contains(&Shape::Line { a: [60.0, 40.0], b: [60.5, 40.0] }));
    }

    #[test]
    fn an_edge_leaning_a_step_is_squared_where_the_other_view_has_its_face() {
        // A stepped block: in the front view its step's face is at x = 40; in the top view, above
        // it, the same face is traced from (40, 50) to (41, 70), a step off at one end.
        let outline = |pts: &[Point]| -> Vec<Entity> { (0..pts.len()).map(|i| solid(Shape::Line { a: pts[i], b: pts[(i + 1) % pts.len()] })).collect() };
        let mut entities = outline(&[[0.0, 0.0], [60.0, 0.0], [60.0, 20.0], [40.0, 20.0], [40.0, 10.0], [0.0, 10.0]]);
        entities.extend(outline(&[[0.0, 40.0], [60.0, 40.0], [60.0, 70.0], [41.0, 70.0], [40.0, 50.0], [0.0, 50.0]]));
        let mut drawing = Drawing { units: Units::Millimetres, precision: 0.4, layers: HashMap::default(), entities, printed: None };
        let layout = crate::views::find(&drawing, None);
        round_views(&mut drawing, &layout, 1.0);
        let lines: Vec<[Point; 2]> = drawing.entities.iter().filter_map(|e| match e.shape { Shape::Line { a, b } => Some([a, b]), _ => None }).collect();
        assert!(lines.contains(&[[40.0, 70.0], [40.0, 50.0]]), "{lines:?}");
        assert!(lines.contains(&[[60.0, 70.0], [40.0, 70.0]]), "the edge meeting it goes along: {lines:?}");
    }

    #[test]
    fn a_round_corner_still_meets_its_edges_once_rounded() {
        // A plate 109.4 x 227.3 whose top right corner is R12.7: rounded to 1 mm, its centre goes
        // to 97, its radius to 13 (so it ends at x = 110) and its edge to x = 109: a step apart
        // and a hair more, and they must still meet.
        let e = |shape| Entity { shape, layer: "0".into(), style: Style::Solid };
        // (Drawn where a scan puts it, away from the origin: the steps count from its corner.)
        let (x0, y0) = (73.863, 40.517);
        let (w, h, r) = (x0 + 109.4, y0 + 227.3, 12.71);
        let c = [w - r, h - r];
        let mut drawing = Drawing {
            units: Units::Millimetres,
            precision: 0.4,
            layers: HashMap::default(),
            entities: vec![
                e(Shape::Line { a: [x0, y0], b: [w, y0] }),
                e(Shape::Line { a: [w, y0], b: [w, c[1]] }),
                // (Fitted a tenth of a degree off level, as a scan's arcs are.)
                e(Shape::Arc { centre: c, radius: r, start: 0.1, end: 90.0 }),
                e(Shape::Line { a: [c[0], h], b: [x0, h] }),
                e(Shape::Line { a: [x0, h], b: [x0, y0] }),
            ],
            printed: None,
        };
        let layout = crate::views::find(&drawing, None);
        round_views(&mut drawing, &layout, 1.0);
        let Shape::Arc { centre, radius, start, end } = drawing.entities.iter().find_map(|e| matches!(e.shape, Shape::Arc { .. }).then_some(e.shape.clone())).unwrap() else { panic!() };
        let at = |a: f64| [centre[0] + radius * a.to_radians().cos(), centre[1] + radius * a.to_radians().sin()];
        let line_ends: Vec<Point> = drawing.entities.iter().filter_map(|e| match e.shape { Shape::Line { a, b } => Some([a, b]), _ => None }).flatten().collect();
        for p in [at(start), at(end)] {
            assert!(line_ends.iter().any(|q| dist(*q, p) < 1e-9), "{p:?} meets none of {line_ends:?}");
        }
    }

    fn solid(shape: Shape) -> Entity {
        Entity { shape, layer: "0".into(), style: Style::Solid }
    }

    #[test]
    fn an_edge_stopping_short_of_the_boss_it_runs_into_lands_on_it() {
        // A boss of radius 30 and a web's edge running in along it, stopping a pixel and a half
        // off (where the two strokes parted); and a line ending square on it, a hair short.
        let mut es = vec![
            solid(Shape::Circle { centre: [0.0, 0.0], radius: 30.0 }),
            solid(Shape::Line { a: [-40.0, 31.5], b: [0.0, 31.5] }),
            solid(Shape::Line { a: [60.0, 0.0], b: [31.0, 0.0] }),
        ];
        ends_onto_circles(&mut es, 4.0, 1.0);
        let Shape::Line { b, .. } = es[1].shape else { panic!() };
        assert!((dist(b, [0.0, 0.0]) - 30.0).abs() < 1e-9, "{b:?}");
        let Shape::Line { b, .. } = es[2].shape else { panic!() };
        assert!(dist(b, [30.0, 0.0]) < 1e-9, "{b:?}");
    }

    #[test]
    fn a_corner_ending_partway_along_an_edge_splits_it() {
        let mut es = vec![
            solid(Shape::Line { a: [0.0, 0.0], b: [100.0, 0.0] }),
            solid(Shape::Line { a: [40.0, 20.0], b: [40.0, 0.3] }),
        ];
        split_at_tees(&mut es, 1.0);
        assert_eq!(es.len(), 3);
        // Cut exactly at the corner's end.
        assert!(es.iter().filter(|e| matches!(e.shape, Shape::Line { a, b } if a == [40.0, 0.3] || b == [40.0, 0.3])).count() == 3);
    }

    #[test]
    fn a_slot_ending_on_two_bosses_is_closed_by_arcs_and_the_web_is_not() {
        // Bosses at x = 0 and 100; the web's outline above and below, the slot's sides between,
        // each running from one boss to the other.
        let (l, r) = (([0.0, 0.0], 30.0), ([100.0, 0.0], 20.0));
        let on = |c: (Point, f64), deg: f64| [c.0[0] + c.1 * deg.to_radians().cos(), c.0[1] + c.1 * deg.to_radians().sin()];
        let mut es = vec![solid(Shape::Circle { centre: l.0, radius: l.1 }), solid(Shape::Circle { centre: r.0, radius: r.1 })];
        for (a, b) in [(80.0, 110.0), (40.0, 140.0), (-20.0, 200.0), (-70.0, 250.0)] {
            es.push(solid(Shape::Line { a: on(l, a), b: on(r, b) }));
        }
        close_slots_on_circles(&mut es, 0.5);
        let arcs: Vec<&Shape> = es.iter().map(|e| &e.shape).filter(|s| matches!(s, Shape::Arc { .. })).collect();
        assert_eq!(arcs.len(), 2, "{arcs:?}");
        // On the left boss, between the slot's sides (-20 to 40 degrees), facing the slot.
        assert!(arcs.iter().any(|s| matches!(s, Shape::Arc { radius, start, end, .. } if *radius == 30.0 && (*start - 340.0).abs() < 1e-6 && (*end - 40.0).abs() < 1e-6)), "{arcs:?}");
        assert!(arcs.iter().any(|s| matches!(s, Shape::Arc { radius, start, end, .. } if *radius == 20.0 && (*start - 140.0).abs() < 1e-6 && (*end - 200.0).abs() < 1e-6)), "{arcs:?}");
    }

    #[test]
    fn an_arrows_stem_and_a_tiny_triangle_leave_an_edge_one_line() {
        let mut es = vec![
            solid(Shape::Line { a: [0.0, 0.0], b: [50.0, 0.0] }),
            solid(Shape::Line { a: [50.0, 0.0], b: [100.0, 0.0] }),
            // An arrow's stem left on the edge.
            solid(Shape::Line { a: [50.0, 0.0], b: [50.0, 1.0] }),
            // A corner traced as a tiny triangle.
            solid(Shape::Line { a: [100.0, 0.0], b: [101.0, 1.0] }),
            solid(Shape::Line { a: [100.0, 0.0], b: [100.8, 0.0] }),
            solid(Shape::Line { a: [100.8, 0.0], b: [101.0, 1.0] }),
            solid(Shape::Line { a: [101.0, 1.0], b: [101.0, 50.0] }),
        ];
        drop_hanging_stubs(&mut es, 0.6);
        assert_eq!(es.len(), 4, "{es:?}");
        assert!(es.iter().any(|e| matches!(e.shape, Shape::Line { a, b } if a == [100.0, 0.0] && b == [101.0, 1.0])));
    }

    #[test]
    fn dashes_the_ink_ran_together_are_read_from_the_grey() {
        // A thin vertical line at 89 dpi, 60 pixels long: dashes of 16 pixels with gaps of a pixel
        // and a half of light grey (JPEG's smear), as a textbook's hidden line comes; beside it a
        // centre line, long dashes with a dot between; and a solid line.
        let (w, h) = (40usize, 80usize);
        let mut grey = vec![250u8; w * h];
        for y in 10..70 {
            let dash = (y - 10) % 18 >= 16;
            grey[y * w + 10] = if dash { 170 } else { 0 };
            let c = (y - 10) % 30;
            grey[y * w + 20] = if (22..24).contains(&c) || (26..28).contains(&c) { 240 } else { 0 };
            grey[y * w + 30] = 0;
        }
        let px = 72.0 / 89.0;
        let line = |x: f64| Entity { shape: Shape::Line { a: [x * px, (h as f64 - 1.0 - 10.0) * px], b: [x * px, (h as f64 - 1.0 - 69.0) * px] }, layer: THIN.into(), style: Style::Solid };
        let mut es = vec![line(10.0), line(20.0), line(30.0)];
        dashes_from_ink(&mut es, &grey, w, h, 0.0, 250.0, px);
        assert_eq!(es[0].style, Style::Hidden);
        assert_eq!(es[1].style, Style::Centre);
        assert_eq!(es[2].style, Style::Solid);
    }

    #[test]
    fn dashes_are_not_rejoined_but_a_crossed_line_is() {
        let thin = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: THIN.into(), style: Style::Solid };
        let mut es = vec![
            // Two dashes with a clear gap: they stay apart.
            thin([0.0, 0.0], [0.0, 10.0]),
            thin([0.0, 12.0], [0.0, 22.0]),
            // A line broken where another crosses it: one again.
            thin([20.0, 0.0], [20.0, 10.0]),
            thin([20.0, 12.0], [20.0, 22.0]),
            thin([15.0, 11.0], [25.0, 11.0]),
        ];
        join_straight(&mut es, 1.0);
        assert_eq!(es.len(), 4, "{es:?}");
        assert!(es.iter().any(|e| matches!(e.shape, Shape::Line { a, b } if a[0] == 20.0 && (dist(a, b) - 22.0).abs() < 1e-9)));
    }

    #[test]
    fn a_long_edge_and_its_round_corner_are_not_one_flat_arc() {
        // As a coarse web image traces a plate's side: an edge 122 pixels long running into a
        // round corner of radius 20, traced as far as a line crossing it two thirds of the way
        // round. A circle of radius 290 fits them within 2% of its radius.
        let mut pts: Vec<Point> = (0..=122).rev().map(|y| [0.0, 20.0 + y as f64]).collect();
        for k in 1..=20 {
            let a = (180.0 + 60.0 * k as f64 / 20.0).to_radians();
            pts.push([20.0 + 20.0 * a.cos(), 20.0 + 20.0 * a.sin()]);
        }
        let shapes = fit(&pts, false, 1.0, 6.0);
        assert!(!shapes.iter().any(|e| matches!(e.shape, Shape::Arc { radius, .. } if radius > 40.0)), "{shapes:?}");
        assert!(shapes.iter().any(|e| matches!(e.shape, Shape::Line { a, b } if dist(a, b) > 100.0)), "{shapes:?}");
    }

    #[test]
    fn thinning_only_what_changed_matches_thinning_everything() {
        // Every test scan, thinned both ways: pixel for pixel the same.
        let dir = format!("{}/tests/drawings/scan", env!("CARGO_MANIFEST_DIR"));
        for entry in std::fs::read_dir(dir).unwrap() {
            let bytes = std::fs::read(entry.unwrap().path()).unwrap();
            let (w, h, grey, _) = decode(&bytes).unwrap();
            let ink = threshold(&grey);
            let (mut fast, mut plain) = (ink.clone(), ink);
            thin(&mut fast, w, h);
            thin_reference(&mut plain, w, h);
            assert!(fast == plain);
        }
    }

    #[test]
    fn otsu_splits_ink_from_paper() {
        let grey: Vec<u8> = (0..1000).map(|i| if i % 10 == 0 { 30 } else { 235 }).collect();
        let ink = threshold(&grey);
        assert_eq!(ink.iter().filter(|&&b| b).count(), 100);
    }

    #[test]
    fn a_tilted_rectangle_is_straightened_and_squared() {
        let t = 1.2f64.to_radians();
        let turn = |p: Point| [p[0] * t.cos() - p[1] * t.sin(), p[0] * t.sin() + p[1] * t.cos()];
        let c = [[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0]].map(turn);
        let mut es: Vec<Entity> = (0..4)
            .map(|i| Entity { shape: Shape::Line { a: c[i], b: [c[(i + 1) % 4][0] + 0.2, c[(i + 1) % 4][1] - 0.2] }, layer: "0".into(), style: Style::Solid })
            .collect();
        let tilt = straighten(&mut es);
        // The 0.2 wobble on the ends tilts the short sides by up to 0.2 degrees on its own.
        assert!((tilt - 1.2).abs() < 0.2, "{tilt}");
        square_up(&mut es, 0.5);
        for e in &es {
            let Shape::Line { a, b } = e.shape else { panic!() };
            assert!((a[0] - b[0]).abs() < 1e-9 || (a[1] - b[1]).abs() < 1e-9, "{a:?} {b:?}");
        }
        let Shape::Line { a, b } = es[0].shape else { panic!() };
        assert!((dist(a, b) - 100.0).abs() < 0.5);
    }
}

#[cfg(test)]
mod debug {
    /// Writes the entities a scan gives as JSON, for tools/plot to draw.
    #[test]
    #[ignore]
    fn dump() {
        let name = std::env::var("SCAN").unwrap();
        let path = if name.starts_with('/') { name.clone() } else { format!("{}/tests/drawings/scan/{name}", env!("CARGO_MANIFEST_DIR")) };
        let bytes = std::fs::read(path).unwrap();
        let scale = if name.contains("block-with-pocket") || name.contains("textbook") { 2.0 } else if name.contains("corner-plate-web") { 2.9 } else if name.contains("link-web") { 1.25 } else { 1.0 };
        let dpi = std::env::var("DPI").ok().map(|v| v.parse().unwrap());
        let (d, info) = super::read(&bytes, if std::env::var("AUTO").is_ok() { None } else { Some(scale) }, dpi).unwrap();
        eprintln!("dpi {} page {:?} fills {} scale {}", info.dpi, info.page, info.fills, info.scale);
        let out: Vec<serde_json::Value> = d
            .entities
            .iter()
            .filter_map(|e| {
                let kind = match &e.shape {
                    crate::dxf::Shape::Line { a, b } => serde_json::json!({"line": [a, b]}),
                    crate::dxf::Shape::Circle { centre, radius } => serde_json::json!({"circle": [centre, radius]}),
                    crate::dxf::Shape::Arc { centre, radius, start, end } => serde_json::json!({"arc": [centre, radius, start, end]}),
                    _ => return None,
                };
                Some(serde_json::json!({"shape": kind, "layer": e.layer, "style": format!("{:?}", e.style)}))
            })
            .collect();
        std::fs::write("/tmp/scan-entities.json", serde_json::to_string(&out).unwrap()).unwrap();
    }
}
