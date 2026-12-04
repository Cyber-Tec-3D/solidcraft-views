//! Half sections: a view cut away on one side of its centre line to show the inside, the cut
//! faces hatched (as textbooks draw a front view).
//!
//! In the cut half, the edges of holes and bores inside the part are drawn as visible lines
//! where the other half (and an uncut view) would draw them hidden, or leave them out. A half
//! section is symmetric about its centre line, so each such inside edge is made a hidden line,
//! and mirrored across the centre line: the view then reads as an uncut view with its hidden
//! lines, which the rest of the importer knows.
//!
//! Hatching is found as a run of thin parallel lines at a slant (not level or upright), on an
//! annotation layer (a scan's and a PDF's thin lines, a DXF's hatch layer), inside the view.
//! The line it all lies to one side of is the centre line. An inside edge is a visible line in
//! the hatched half whose mirror image the other half does not draw; the outline's lines have
//! their mirror images in the other half.

use crate::dxf::{Drawing, Entity, Point, Shape, Style};
use crate::geom::{self, Extent};
use crate::views::Layout;

/// A half section read.
#[derive(Debug, Clone)]
pub struct HalfSection {
    /// The view's extent (drawing units), to name it in the report once views are found again.
    pub extent: Extent,
    /// The centre line is upright (the halves left and right of it), else level.
    pub upright: bool,
    /// Inside edges made hidden lines, each mirrored.
    pub edges: usize,
}

/// Finds the half sections among `layout`'s views and makes their inside edges hidden lines on
/// both sides of the centre line, in `drawing`; scraps of hatching traced as edges go to a hatch
/// layer. Views must be found again after.
pub fn half_sections(drawing: &mut Drawing, layout: &Layout) -> Vec<HalfSection> {
    let mut out = Vec::new();
    let mut added: Vec<Entity> = Vec::new();
    for view in &layout.views {
        let ext = view.extent;
        let size = geom::width(ext).max(geom::height(ext));
        let tol = (2.0 * drawing.precision).max(size * 2e-3);
        // Hatching: slanted straight lines on annotation layers, inside the view.
        let hatch: Vec<(Point, Point)> = drawing
            .entities
            .iter()
            .filter(|e| e.style == Style::Solid && annotation(&e.layer))
            .filter_map(|e| match e.shape {
                Shape::Line { a, b } => Some((a, b)),
                _ => None,
            })
            .filter(|&(a, b)| {
                let slant = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees().rem_euclid(90.0);
                let inside = |p: Point| p[0] >= ext[0][0] - tol && p[0] <= ext[1][0] + tol && p[1] >= ext[0][1] - tol && p[1] <= ext[1][1] + tol;
                (20.0..=70.0).contains(&slant) && inside(a) && inside(b) && dist(a, b) < size
            })
            .collect();
        if hatch.len() < 4 || !parallel(&hatch) {
            continue;
        }
        let hx = [hatch.iter().map(|h| h.0[0].min(h.1[0])).fold(f64::MAX, f64::min), hatch.iter().map(|h| h.0[0].max(h.1[0])).fold(f64::MIN, f64::max)];
        let hy = [hatch.iter().map(|h| h.0[1].min(h.1[1])).fold(f64::MAX, f64::min), hatch.iter().map(|h| h.0[1].max(h.1[1])).fold(f64::MIN, f64::max)];
        // The centre line: across the view, with all the hatching on one side of it. A centre
        // line, or its dashes left loose (a scan's, where it crosses the outline), on an
        // annotation layer: thin straight pieces in line, level or upright.
        let mut axes: Vec<(bool, f64, f64, f64, f64)> = Vec::new(); // (upright, at, from, to, inked length)
        for e in &drawing.entities {
            let Shape::Line { a, b } = e.shape else { continue };
            let centre = e.style == Style::Centre;
            if !(centre || (e.style == Style::Solid && annotation(&e.layer))) {
                continue;
            }
            let upright = if (a[0] - b[0]).abs() <= tol / 2.0 { true } else if (a[1] - b[1]).abs() <= tol / 2.0 { false } else { continue };
            let (at, s, t) = if upright { ((a[0] + b[0]) / 2.0, a[1].min(b[1]), a[1].max(b[1])) } else { ((a[1] + b[1]) / 2.0, a[0].min(b[0]), a[0].max(b[0])) };
            // On the view's middle (a half section is symmetric about its centre line), and
            // by it: a centre line runs only a little past the view.
            let (lo, hi, across_lo, across_hi) = if upright { (ext[0][0], ext[1][0], ext[0][1], ext[1][1]) } else { (ext[0][1], ext[1][1], ext[0][0], ext[1][0]) };
            let margin = 0.25 * (across_hi - across_lo);
            if (at - (lo + hi) / 2.0).abs() > 2.0 * tol || t < across_lo - margin || s > across_hi + margin {
                continue;
            }
            let len = if centre { (t - s) * 2.0 } else { t - s };
            match axes.iter_mut().find(|x| x.0 == upright && (x.1 - at).abs() <= tol / 2.0) {
                Some(x) => {
                    x.2 = x.2.min(s);
                    x.3 = x.3.max(t);
                    x.4 += len;
                }
                None => axes.push((upright, at, s, t, len)),
            }
        }
        let centre = axes.iter().find_map(|&(upright, at, from, to, inked)| {
            let (lo, hi, across_lo, across_hi, h) = if upright { (ext[0][0], ext[1][0], ext[0][1], ext[1][1], hx) } else { (ext[0][1], ext[1][1], ext[0][0], ext[1][0], hy) };
            let span = across_hi - across_lo;
            let across = from <= across_lo + 0.4 * span && to >= across_hi - 0.4 * span && inked >= 0.5 * span;
            let within = at > lo + 0.1 * (hi - lo) && at < hi - 0.1 * (hi - lo);
            let side = if h[0] >= at - tol { 1.0 } else if h[1] <= at + tol { -1.0 } else { 0.0 };
            (across && within && side != 0.0).then_some((upright, at, side))
        });
        let Some((upright, _, side)) = centre else { continue };
        // Mirrored about the view's middle (where the centre line was found to be), not its
        // dashes: a scan's view has been rounded and its loose dashes have not.
        let at = if upright { (ext[0][0] + ext[1][0]) / 2.0 } else { (ext[0][1] + ext[1][1]) / 2.0 };
        let mirror = |p: Point| if upright { [2.0 * at - p[0], p[1]] } else { [p[0], 2.0 * at - p[1]] };
        let along = |p: Point| if upright { p[0] } else { p[1] };
        // The view's visible straight edges, to look for mirror images among.
        let visible: Vec<(usize, Point, Point)> = view
            .entities
            .iter()
            .filter(|&&i| drawing.entities[i].style == Style::Solid)
            .filter_map(|&i| match drawing.entities[i].shape {
                Shape::Line { a, b } => Some((i, a, b)),
                _ => None,
            })
            .collect();
        let near_any = |p: Point| visible.iter().any(|&(_, a, b)| point_segment(p, a, b) <= tol);
        let mut edges = 0;
        for &(i, a, b) in &visible {
            // In the hatched half, clear of the centre line.
            if (along(a) - at) * side <= tol || (along(b) - at) * side <= tol {
                continue;
            }
            // Its mirror image drawn in the other half: an outline edge.
            let samples = 9;
            let covered = (0..samples)
                .filter(|&k| {
                    let t = (k as f64 + 0.5) / samples as f64;
                    near_any(mirror([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]))
                })
                .count();
            // A scrap among the hatching, without a whole mirror image, is a bit of hatching
            // traced heavy (where it runs into a corner): set aside with the hatching.
            let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            let among = mid[0] >= hx[0] - tol && mid[0] <= hx[1] + tol && mid[1] >= hy[0] - tol && mid[1] <= hy[1] + tol;
            if dist(a, b) < 0.05 * size && covered < samples && among {
                drawing.entities[i].layer = "SECTION HATCH".into();
                continue;
            }
            if covered * 2 > samples {
                continue;
            }
            // Only lines the hatching meets (a line the hatching runs up to, on one side, or
            // nearly: a scan's hatching stops short of the lines it meets).
            if !hatch.iter().any(|&(p, q)| geom::distance([p, q], [a, b]) <= 3.0 * tol) {
                continue;
            }
            let e = &mut drawing.entities[i];
            e.style = Style::Hidden;
            added.push(Entity { shape: Shape::Line { a: mirror(a), b: mirror(b) }, layer: e.layer.clone(), style: Style::Hidden });
            edges += 1;
        }
        if edges > 0 {
            out.push(HalfSection { extent: ext, upright, edges });
        }
    }
    drawing.entities.extend(added);
    out
}

fn annotation(layer: &str) -> bool {
    let n = layer.to_ascii_uppercase();
    n.contains("ANNO") || n.contains("HATCH") || n.contains("DIM")
}

/// Most of the lines run the same way (within 4 degrees of their middle direction).
fn parallel(lines: &[(Point, Point)]) -> bool {
    let mut a: Vec<f64> = lines.iter().map(|(p, q)| (q[1] - p[1]).atan2(q[0] - p[0]).to_degrees().rem_euclid(180.0)).collect();
    a.sort_by(f64::total_cmp);
    let mid = a[a.len() / 2];
    a.iter().filter(|&&x| (x - mid).abs() <= 4.0 || (x - mid).abs() >= 176.0).count() * 4 >= a.len() * 3
}

fn dist(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn point_segment(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    dist(p, [a[0] + dx * t, a[1] + dy * t])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dxf::{Layer, Units};
    use crate::map::HashMap;

    fn line(a: Point, b: Point, layer: &str, style: Style) -> Entity {
        Entity { shape: Shape::Line { a, b }, layer: layer.into(), style }
    }

    #[test]
    fn a_half_sections_bore_becomes_hidden_lines_on_both_sides() {
        // A block 100 x 40 with a 30 mm bore up its middle, cut on the right of its centre line:
        // the bore's right wall drawn visible, the right half's cut faces hatched.
        let mut es = vec![
            line([-50.0, 0.0], [50.0, 0.0], "0", Style::Solid),
            line([50.0, 0.0], [50.0, 40.0], "0", Style::Solid),
            line([50.0, 40.0], [-50.0, 40.0], "0", Style::Solid),
            line([-50.0, 40.0], [-50.0, 0.0], "0", Style::Solid),
            line([15.0, 0.0], [15.0, 40.0], "0", Style::Solid),
            line([0.0, -5.0], [0.0, 45.0], "0", Style::Centre),
        ];
        // Hatching clipped to the cut face, from the bore's wall.
        for k in 0..8 {
            let y = 2.0 + 4.0 * k as f64;
            let d = (40.0 - y).min(35.0);
            es.push(line([15.0, y], [15.0 + d, y + d], "SCAN THIN ANNOTATION", Style::Solid));
        }
        let mut layers = HashMap::default();
        layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
        let mut d = Drawing { units: Units::Millimetres, precision: 0.1, layers, entities: es };
        let layout = crate::views::find(&d, None);
        let found = half_sections(&mut d, &layout);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].edges, 1);
        let hidden: Vec<f64> = d.entities.iter().filter(|e| e.style == Style::Hidden).map(|e| match e.shape { Shape::Line { a, .. } => a[0], _ => f64::NAN }).collect();
        assert_eq!(hidden.len(), 2);
        assert!(hidden.iter().any(|&x| (x - 15.0).abs() < 1e-9) && hidden.iter().any(|&x| (x + 15.0).abs() < 1e-9), "{hidden:?}");
        // The outline is left as it is.
        assert_eq!(d.entities.iter().filter(|e| e.style == Style::Solid && e.layer == "0").count(), 4);
    }
}
