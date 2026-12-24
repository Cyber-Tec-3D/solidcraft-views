//! Sections: a view cut away to show the inside, the cut faces hatched (as textbooks draw a
//! front view). A half section is cut on one side of its centre line; a full section right
//! across (see `full_section`).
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
    /// Inside edges made hidden lines (each mirrored, in a half section).
    pub edges: usize,
    /// A full section: cut right across, its inside edges made hidden where they are.
    pub full: bool,
}

/// Finds the half sections among `layout`'s views and makes their inside edges hidden lines on
/// both sides of the centre line, in `drawing`; scraps of hatching traced as edges go to a hatch
/// layer. A hatched view with no such centre line is a full section, its inside edges made hidden
/// where they are. Views must be found again after.
pub fn half_sections(drawing: &mut Drawing, layout: &Layout) -> Vec<HalfSection> {
    let mut out = Vec::new();
    let mut added: Vec<Entity> = Vec::new();
    for view in &layout.views {
        let ext = view.extent;
        let size = geom::width(ext).max(geom::height(ext));
        let tol = (2.0 * drawing.precision).max(size * 2e-3);
        // Hatching: slanted straight lines on annotation layers, inside the view; and on a
        // scan, slanted dashed lines (hatching traced heavy, cut short where it meets the
        // outline, can be joined as dashes).
        let hatch: Vec<(Point, Point)> = drawing
            .entities
            .iter()
            .filter(|e| (e.style == Style::Solid && annotation(&e.layer)) || (drawing.precision > 0.0 && matches!(e.style, Style::Hidden | Style::Centre)))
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
        // The hatching: the lines running together; slanted strays (a leader, a radius's
        // dimension, a scrap of lettering) left out.
        let hatch = parallel(&hatch);
        if hatch.len() < 4 {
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
        let Some((upright, _, side)) = centre else {
            let edges = full_section(drawing, view, &hatch, tol);
            if edges > 0 {
                out.push(HalfSection { extent: ext, upright: false, edges, full: true });
            }
            continue;
        };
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
            out.push(HalfSection { extent: ext, upright, edges, full: false });
        }
    }
    drawing.entities.extend(added);
    out
}

/// A full section: a view cut right across, all its cut faces hatched (no centre line with the
/// hatching all to one side). Its inside edges, the walls of the holes and hollows it cuts
/// through, are drawn as visible lines where an uncut view would draw them hidden. An inside
/// edge has hatching on one side and, on the other, a hollow: space inside the view's outline
/// with another cut face (hatching) beyond the line across it, as a bore has its other wall. An
/// outline edge has the outside of the part there; an edge of a face seen beyond the cut has
/// that face, unhatched, with nothing hatched beyond it. The outside is found by filling a grid
/// of the view from its border up to its lines. Each inside edge is made a hidden line; returns
/// how many.
fn full_section(drawing: &mut Drawing, view: &crate::views::View, hatch: &[(Point, Point)], tol: f64) -> usize {
    let ext = view.extent;
    let size = geom::width(ext).max(geom::height(ext));
    let cell = (1.5 * tol).max(size / 600.0);
    let origin = [ext[0][0] - 4.0 * cell, ext[0][1] - 4.0 * cell];
    let (w, h) = (((geom::width(ext) + 8.0 * cell) / cell).ceil() as usize + 1, ((geom::height(ext) + 8.0 * cell) / cell).ceil() as usize + 1);
    let at = |p: Point| -> Option<usize> {
        let (x, y) = (((p[0] - origin[0]) / cell).floor(), ((p[1] - origin[1]) / cell).floor());
        (x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h).then(|| y as usize * w + x as usize)
    };
    // The view's visible lines drawn on the grid, each cell they pass through.
    let mut drawn = vec![false; w * h];
    for &i in &view.entities {
        let e = &drawing.entities[i];
        if e.style != Style::Solid {
            continue;
        }
        for seg in geom::segments(&e.shape) {
            for pair in seg.windows(2) {
                let (p, q) = (pair[0], pair[1]);
                let n = (dist(p, q) / (0.5 * cell)).ceil().max(1.0) as usize;
                for k in 0..=n {
                    let t = k as f64 / n as f64;
                    if let Some(c) = at([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]) {
                        drawn[c] = true;
                    }
                }
            }
        }
    }
    // The outside: filled from the grid's border, up to the lines.
    let mut outside = vec![false; w * h];
    let mut stack: Vec<usize> = (0..w).chain((0..w).map(|x| (h - 1) * w + x)).chain((0..h).map(|y| y * w)).chain((0..h).map(|y| y * w + w - 1)).collect();
    while let Some(c) = stack.pop() {
        if outside[c] || drawn[c] {
            continue;
        }
        outside[c] = true;
        let (x, y) = (c % w, c / w);
        if x > 0 {
            stack.push(c - 1);
        }
        if x + 1 < w {
            stack.push(c + 1);
        }
        if y > 0 {
            stack.push(c - w);
        }
        if y + 1 < h {
            stack.push(c + w);
        }
    }
    // The hatching on the grid too.
    let mut hatched = vec![false; w * h];
    for &(p, q) in hatch {
        let n = (dist(p, q) / (0.5 * cell)).ceil().max(1.0) as usize;
        for k in 0..=n {
            let t = k as f64 / n as f64;
            if let Some(c) = at([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]) {
                hatched[c] = true;
            }
        }
    }
    // Across a hollow from a point on a line: stepping off the line, the space crossed is inside
    // the outline (not reached from outside), and the line on its far side has hatching beyond
    // it (another cut face: a bore between its walls). A visible face beyond the cut, unhatched
    // inside the outline, has none beyond its far side.
    let hollow_at = |p: Point, n: [f64; 2]| -> bool {
        let step = |k: usize| at([p[0] + n[0] * k as f64 * cell, p[1] + n[1] * k as f64 * cell]);
        let mut k = 1;
        // Off the line itself.
        while step(k).is_some_and(|c| drawn[c]) && k < 6 {
            k += 1;
        }
        // Across the space.
        let mut crossed = false;
        loop {
            let Some(c) = step(k) else { return false };
            if drawn[c] {
                break;
            }
            if outside[c] {
                return false;
            }
            crossed = true;
            k += 1;
        }
        if !crossed {
            return false;
        }
        // Over the far line, then hatching within a few cells.
        let mut over = 0;
        while step(k).is_some_and(|c| drawn[c]) && over < 6 {
            k += 1;
            over += 1;
        }
        // (Hatching is drawn a few millimetres apart: looked for along a strip beyond the line.)
        let reach = (8.0f64).max(0.08 * size / cell) as i64;
        let side = [-n[1], n[0]];
        (0..reach).any(|j| {
            (-3..=3).any(|i| {
                let d = (k as i64 + j) as f64 * cell;
                at([p[0] + n[0] * d + side[0] * i as f64 * cell, p[1] + n[1] * d + side[1] * i as f64 * cell]).is_some_and(|c| hatched[c] && !drawn[c])
            })
        })
    };
    let mut edges = 0;
    for &i in &view.entities {
        let e = &drawing.entities[i];
        let Shape::Line { a, b } = e.shape else { continue };
        let l = dist(a, b);
        if e.style != Style::Solid || annotation(&e.layer) || l <= 2.0 * tol {
            continue;
        }
        let u = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
        let left = [-u[1], u[0]];
        // The sides the hatching meeting it lies on.
        let (mut on_left, mut on_right) = (false, false);
        let end = (3.0 * tol).min(0.1 * l);
        for &(p, q) in hatch {
            for (near, far) in [(p, q), (q, p)] {
                // Meeting it along its length, not at an end (the hatching of a face it meets
                // at a corner).
                let along = (near[0] - a[0]) * u[0] + (near[1] - a[1]) * u[1];
                if point_segment(near, a, b) <= 3.0 * tol && point_segment(far, a, b) > 3.0 * tol && along > end && along < l - end {
                    let side = (far[0] - a[0]) * left[0] + (far[1] - a[1]) * left[1];
                    if side > 0.0 {
                        on_left = true;
                    } else {
                        on_right = true;
                    }
                }
            }
        }
        if on_left == on_right {
            continue;
        }
        let away = if on_left { [-left[0], -left[1]] } else { left };
        // Inside the outline along most of it, on the side away from the hatching.
        let hollow = [0.25, 0.5, 0.75].iter().filter(|&&t| hollow_at([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], away)).count();
        if hollow >= 2 {
            drawing.entities[i].style = Style::Hidden;
            edges += 1;
        }
    }
    edges
}

fn annotation(layer: &str) -> bool {
    let n = layer.to_ascii_uppercase();
    n.contains("ANNO") || n.contains("HATCH") || n.contains("DIM")
}

/// The lines running the same way (within 5 degrees of the direction most of them share), if
/// they are most of them (three in five): a scan's hatching comes with strays.
fn parallel(lines: &[(Point, Point)]) -> Vec<(Point, Point)> {
    let angle = |(p, q): &(Point, Point)| (q[1] - p[1]).atan2(q[0] - p[0]).to_degrees().rem_euclid(180.0);
    let near = |x: f64, y: f64| (x - y).abs() <= 5.0 || (x - y).abs() >= 175.0;
    let Some(best) = lines.iter().map(angle).max_by_key(|&m| lines.iter().filter(|l| near(angle(l), m)).count()) else { return Vec::new() };
    let kept: Vec<(Point, Point)> = lines.iter().copied().filter(|l| near(angle(l), best)).collect();
    if kept.len() * 5 >= lines.len() * 3 { kept } else { Vec::new() }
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
    fn a_full_sections_bore_walls_become_hidden_and_its_outline_stays() {
        // A block 60 x 30 cut through a blind bore 20 wide and 18 deep from its top, the cut
        // faces either side of the bore and under it hatched; and to its right, a step whose
        // face beyond the cut is drawn unhatched, an edge with hatching on one side and only the
        // outside of the part across the face on the other.
        let mut es = vec![
            line([0.0, 0.0], [80.0, 0.0], "0", Style::Solid),
            line([80.0, 0.0], [80.0, 20.0], "0", Style::Solid),
            line([80.0, 20.0], [60.0, 20.0], "0", Style::Solid),
            line([60.0, 20.0], [60.0, 30.0], "0", Style::Solid),
            line([60.0, 30.0], [0.0, 30.0], "0", Style::Solid),
            line([0.0, 30.0], [0.0, 0.0], "0", Style::Solid),
            line([20.0, 30.0], [20.0, 12.0], "0", Style::Solid),
            line([40.0, 30.0], [40.0, 12.0], "0", Style::Solid),
            line([20.0, 12.0], [40.0, 12.0], "0", Style::Solid),
            line([60.0, 0.0], [60.0, 20.0], "0", Style::Solid),
        ];
        // Hatching at 45 degrees, 3 apart, over each cut face: x 0..20, 40..60 (all the way
        // up) and 20..40 below the bore.
        for (x0, y0, x1, y1) in [(0.0, 0.0, 20.0, 30.0), (40.0, 0.0, 60.0, 30.0), (20.0, 0.0, 40.0, 12.0)] {
            let mut c = y0 - x1 + 1.5;
            while c < y1 - x0 {
                let (xa, xb) = (f64::max(x0, y0 - c), f64::min(x1, y1 - c));
                if xb > xa {
                    es.push(line([xa, xa + c], [xb, xb + c], "HATCH", Style::Solid));
                }
                c += 3.0;
            }
        }
        let mut layers = HashMap::default();
        layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
        let mut d = Drawing { units: Units::Millimetres, precision: 0.0, layers, entities: es, printed: false };
        let layout = crate::views::find(&d, None);
        let found = half_sections(&mut d, &layout);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].full);
        // The bore's two walls; not its bottom (across the bore, the part's top, with the
        // outside beyond), the outline, or the step's edge.
        let mut hidden: Vec<[Point; 2]> = d.entities.iter().filter(|e| e.style == Style::Hidden).map(|e| match e.shape { Shape::Line { a, b } => [a, b], _ => unreachable!() }).collect();
        hidden.sort_by(|p, q| p[0][0].total_cmp(&q[0][0]));
        assert_eq!(hidden, vec![[[20.0, 30.0], [20.0, 12.0]], [[40.0, 30.0], [40.0, 12.0]]]);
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
        let mut d = Drawing { units: Units::Millimetres, precision: 0.1, layers, entities: es, printed: false };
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
