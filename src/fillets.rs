//! Rounded and chamfered corners as features: the part is built with its corners sharp, then
//! each rounded corner a view draws is filleted and each chamfered one chamfered, as a designer
//! would model it. The fillet's radius is a
//! parameter of its own, and a corner traced a little off round (from a scan) cannot leave a
//! sliver or a step where the round should be.
//!
//! A rounded corner is an arc of a view's outline between two straight lines, each running into
//! it smoothly (square to its radius where they meet). `sharpen` makes a copy of the drawing
//! with those arcs as construction and their lines run on to meet at the corner; the design is
//! built from it. `edges` then finds, on the solid that design makes, the edges at each corner
//! running along the view's line of sight, and `add` puts a fillet on them.

use serde_json::{json, Value};

use crate::dxf::{DimensionKind, Drawing, Point, Shape, Style};
use crate::features::Cut;
use crate::views::{Layout, Role};

/// A rounded or chamfered corner of a view, to be filleted or chamfered.
pub struct Fillet {
    pub role: Role,
    /// A chamfer (its size the distance from the corner along each edge), not a round.
    pub chamfer: bool,
    /// The sharp corner, on the part along the two axes the view shows (drawing units from its
    /// lowest corner).
    pub corner: [f64; 2],
    /// Drawing units.
    pub radius: f64,
    /// The radius dimension that gave it (a round too small to trace, drawn as a sharp corner
    /// with its R's leader on it), if one did: entity index.
    pub dim: Option<usize>,
    /// Given by a note for all the corners ("ALL CORNERS R5"), the corner drawn sharp.
    pub noted: bool,
}

fn dist(a: Point, b: Point) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// The drawing with its views' rounded corners sharp, and the corners. Arcs of loops that are
/// cut (a slot's or a pocket's) are left as they are: the cut takes its shape from them.
pub fn sharpen(drawing: &Drawing, layout: &Layout, cuts: &[Cut], scale: f64) -> (Drawing, Layout, Vec<Fillet>) {
    let mut sharp = drawing.clone();
    let mut layout = layout.clone();
    split_polylines(&mut sharp, &mut layout, cuts);
    let (drawing, layout) = (&sharp.clone(), layout);
    let mut out = Vec::new();
    let size = layout.part_size();
    let biggest = size.iter().flatten().fold(0.0f64, |a, b| a.max(*b));
    let tol = (biggest * 1e-3 + 1e-6).max(2.0 * drawing.precision);
    let in_cuts: Vec<usize> = cuts.iter().flat_map(|c| c.entities.iter().chain(c.inner.iter().flatten()).copied()).collect();
    for view in &layout.views {
        if crate::features::axes(view.role).is_none() {
            continue;
        }
        let lines: Vec<usize> = view
            .entities
            .iter()
            .copied()
            .filter(|&i| drawing.entities[i].style == Style::Solid && matches!(drawing.entities[i].shape, Shape::Line { .. }))
            .collect();
        for &i in &view.entities {
            let e = &drawing.entities[i];
            let Shape::Arc { centre, radius, start, end } = e.shape else { continue };
            if e.style != Style::Solid || in_cuts.contains(&i) || radius <= tol {
                continue;
            }
            let sweep = (end - start).rem_euclid(360.0);
            if !(1.0..179.0).contains(&sweep) {
                continue;
            }
            let at = |deg: f64| [centre[0] + radius * deg.to_radians().cos(), centre[1] + radius * deg.to_radians().sin()];
            let ends = [at(start), at(end)];
            // The line running into each end: one only, meeting it there, square to the radius.
            let meet = |p: Point| -> Option<(usize, bool, Point)> {
                let mut found = lines.iter().filter_map(|&l| {
                    let Shape::Line { a, b } = sharp.entities[l].shape else { return None };
                    let (here, other, at_a) = if dist(a, p) <= tol { (a, b, true) } else if dist(b, p) <= tol { (b, a, false) } else { return None };
                    let len = dist(here, other);
                    let r = [p[0] - centre[0], p[1] - centre[1]];
                    let u = [(other[0] - here[0]) / len, (other[1] - here[1]) / len];
                    ((u[0] * r[0] + u[1] * r[1]).abs() <= 0.03 * radius && len > tol).then_some((l, at_a, other))
                });
                let first = found.next()?;
                found.next().is_none().then_some(first)
            };
            let (Some((l0, a0, far0)), Some((l1, a1, far1))) = (meet(ends[0]), meet(ends[1])) else { continue };
            if l0 == l1 {
                continue;
            }
            // The corner: the two lines run on until they meet.
            let (d0, d1) = ([ends[0][0] - far0[0], ends[0][1] - far0[1]], [ends[1][0] - far1[0], ends[1][1] - far1[1]]);
            let cross = d0[0] * d1[1] - d0[1] * d1[0];
            if cross.abs() < 1e-9 {
                continue;
            }
            let w = [far1[0] - far0[0], far1[1] - far0[1]];
            let t = (w[0] * d1[1] - w[1] * d1[0]) / cross;
            let corner = [far0[0] + d0[0] * t, far0[1] + d0[1] * t];
            // Past each tangent point, not back along the line, and not far off (a nearly
            // straight run).
            if t < 1.0 - 1e-6 || dist(corner, ends[0]) > 3.0 * radius || dist(corner, ends[1]) > 3.0 * radius {
                continue;
            }
            for (l, at_a) in [(l0, a0), (l1, a1)] {
                if let Shape::Line { a, b } = &mut sharp.entities[l].shape {
                    if at_a {
                        *a = corner;
                    } else {
                        *b = corner;
                    }
                }
            }
            sharp.entities[i].style = Style::Hidden;
            let [lo, hi] = view.extent;
            let on_part = match view.role {
                Role::Bottom => [corner[0] - lo[0], hi[1] - corner[1]],
                Role::Left => [hi[0] - corner[0], corner[1] - lo[1]],
                _ => [corner[0] - lo[0], corner[1] - lo[1]],
            };
            out.push(Fillet { role: view.role, chamfer: false, corner: on_part, radius, dim: None, noted: false });
        }
        // Chamfers: a straight line between two others that meet it at its ends alone, square to
        // each other, cutting their corner off at 45 degrees (as far along each), and short
        // against them.
        let ends_at = |sharp: &Drawing, p: Point, not: usize| -> Vec<(usize, bool, Point)> {
            lines
                .iter()
                .copied()
                .filter(|&l| l != not)
                .filter_map(|l| {
                    let Shape::Line { a, b } = sharp.entities[l].shape else { return None };
                    if dist(a, p) <= tol {
                        Some((l, true, b))
                    } else if dist(b, p) <= tol {
                        Some((l, false, a))
                    } else {
                        None
                    }
                })
                .collect()
        };
        for &c in &lines {
            if in_cuts.contains(&c) || sharp.entities[c].style != Style::Solid {
                continue;
            }
            let Shape::Line { a: ca, b: cb } = sharp.entities[c].shape else { continue };
            let len = dist(ca, cb);
            if len <= 2.0 * tol {
                continue;
            }
            let (m0, m1) = (ends_at(&sharp, ca, c), ends_at(&sharp, cb, c));
            // The two edges the chamfer joins, one at each end, square to each other. A line
            // at an end besides its edge must run along the other edge's way: the chamfer's edge
            // with the face beside it, seen side-on (a turned part's chamfered end drawn as a
            // line across it where the chamfer starts).
            let along = |m: &[(usize, bool, Point)], skip: usize, end: Point, d: Point| {
                m.iter().filter(|e| e.0 != skip).all(|&(_, _, far)| {
                    let v = [far[0] - end[0], far[1] - end[1]];
                    (v[0] * d[1] - v[1] * d[0]).abs() <= 0.02 * v[0].hypot(v[1]) * d[0].hypot(d[1])
                })
            };
            let pick = m0.iter().flat_map(|e0| m1.iter().map(move |e1| (*e0, *e1))).find(|&((l0, _, far0), (l1, _, far1))| {
                let (d0, d1) = ([ca[0] - far0[0], ca[1] - far0[1]], [cb[0] - far1[0], cb[1] - far1[1]]);
                let (n0, n1) = (d0[0].hypot(d0[1]), d1[0].hypot(d1[1]));
                l0 != l1
                    && n0 >= 2.0 * len
                    && n1 >= 2.0 * len
                    && (d0[0] * d1[0] + d0[1] * d1[1]).abs() <= 0.02 * n0 * n1
                    && along(&m0, l0, ca, d1)
                    && along(&m1, l1, cb, d0)
            });
            let Some(((l0, a0, far0), (l1, a1, far1))) = pick else { continue };
            let (d0, d1) = ([ca[0] - far0[0], ca[1] - far0[1]], [cb[0] - far1[0], cb[1] - far1[1]]);
            let cross = d0[0] * d1[1] - d0[1] * d1[0];
            let w = [far1[0] - far0[0], far1[1] - far0[1]];
            let t = (w[0] * d1[1] - w[1] * d1[0]) / cross;
            let corner = [far0[0] + d0[0] * t, far0[1] + d0[1] * t];
            // As far along each edge (45 degrees), the corner beyond both ends.
            let (s0, s1) = (dist(corner, ca), dist(corner, cb));
            if t < 1.0 - 1e-6 || (s0 - s1).abs() > 0.02 * s0.max(s1) + tol || s0 > 3.0 * len {
                continue;
            }
            for (l, at_a) in [(l0, a0), (l1, a1)] {
                if let Shape::Line { a, b } = &mut sharp.entities[l].shape {
                    if at_a {
                        *a = corner;
                    } else {
                        *b = corner;
                    }
                }
            }
            sharp.entities[c].style = Style::Hidden;
            let [lo, hi] = view.extent;
            let on_part = match view.role {
                Role::Bottom => [corner[0] - lo[0], hi[1] - corner[1]],
                Role::Left => [hi[0] - corner[0], corner[1] - lo[1]],
                _ => [corner[0] - lo[0], corner[1] - lo[1]],
            };
            out.push(Fillet { role: view.role, chamfer: true, corner: on_part, radius: (s0 + s1) / 2.0, dim: None, noted: false });
        }
        // Rounds too small to trace: a sharp corner of the outline that a radius dimension's
        // leader points at (a dimension whose centre and tip are both that corner).
        let slack = tol.max(3.0 * drawing.precision);
        for (i, e) in drawing.entities.iter().enumerate() {
            let Shape::Dimension { kind: DimensionKind::Radius, value, text, from: Some(from), to: Some(to), .. } = &e.shape else { continue };
            if dist(*from, *to) > 1e-9 {
                continue;
            }
            let Some(r) = crate::design::dimension_value(*value, text.as_deref()).filter(|r| *r > 0.0) else { continue };
            let [lo, hi] = view.extent;
            if from[0] < lo[0] - slack || from[0] > hi[0] + slack || from[1] < lo[1] - slack || from[1] > hi[1] + slack {
                continue;
            }
            // The corner: where two of the view's lines meet, nearest the leader's tip.
            let ends: Vec<Point> = lines.iter().filter_map(|&l| match sharp.entities[l].shape { Shape::Line { a, b } => Some([a, b]), _ => None }).flatten().collect();
            let corner = ends
                .iter()
                .copied()
                .filter(|&p| dist(p, *from) <= slack && ends.iter().filter(|&&q| dist(p, q) <= tol).count() >= 2)
                .min_by(|a, b| dist(*a, *from).total_cmp(&dist(*b, *from)));
            let Some(corner) = corner else { continue };
            let on_part = match view.role {
                Role::Bottom => [corner[0] - lo[0], hi[1] - corner[1]],
                Role::Left => [hi[0] - corner[0], corner[1] - lo[1]],
                _ => [corner[0] - lo[0], corner[1] - lo[1]],
            };
            if out.iter().any(|f: &Fillet| f.role == view.role && dist(f.corner, on_part) <= tol) {
                continue;
            }
            out.push(Fillet { role: view.role, chamfer: false, corner: on_part, radius: r / scale, dim: Some(i), noted: false });
        }
        // A plate's corners drawn sharp with a note for them all ("ALL CORNERS R5", "ALL
        // CORNERS 5 X 45°"): each corner of its outline where two of its lines meet, filleted
        // (or chamfered) that size.
        if let (true, Some((chamfer, r))) = (layout.flat(), corner_note(drawing)) {
            let [lo, hi] = view.extent;
            let ends: Vec<Point> = lines.iter().filter(|l| !in_cuts.contains(l)).filter_map(|&l| match sharp.entities[l].shape { Shape::Line { a, b } => Some([a, b]), _ => None }).flatten().collect();
            // "ALL INSIDE CORNERS R3", "OUTSIDE CORNERS R5": only the corners of that kind. An
            // inside corner's edges, carried on past it, run through the plate's material; a
            // point just off the corner between its edges is outside the plate there.
            let which = corner_kind(drawing);
            let segs: Vec<[Point; 2]> = lines.iter().filter(|l| !in_cuts.contains(l)).filter_map(|&l| match sharp.entities[l].shape { Shape::Line { a, b } => Some([a, b]), _ => None }).collect();
            // (The outline's every piece, arcs as their chords, for the test.)
            let outline: Vec<[Point; 2]> = view.entities.iter().filter(|e| !in_cuts.contains(e) && sharp.entities[**e].style == Style::Solid).flat_map(|&e| crate::geom::segments(&sharp.entities[e].shape)).collect();
            let inside_part = |x: Point| outline.iter().filter(|[a, b]| (a[1] > x[1]) != (b[1] > x[1]) && x[0] < a[0] + (x[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0])).count() % 2 == 1;
            for &p in &ends {
                if ends.iter().filter(|&&q| dist(p, q) <= tol).count() != 2 {
                    continue;
                }
                if which != 0 {
                    let far: Vec<Point> = segs.iter().filter_map(|[a, b]| if dist(*a, p) <= tol { Some(*b) } else if dist(*b, p) <= tol { Some(*a) } else { None }).collect();
                    if far.len() != 2 {
                        continue;
                    }
                    let unit = |q: Point| {
                        let l = dist(q, p).max(1e-12);
                        [(q[0] - p[0]) / l, (q[1] - p[1]) / l]
                    };
                    let (u, v) = (unit(far[0]), unit(far[1]));
                    let step = (r * 0.1).max(tol);
                    let probe = [p[0] + (u[0] + v[0]) * step, p[1] + (u[1] + v[1]) * step];
                    // (Outside corners have material between their edges.)
                    let outside_corner = inside_part(probe);
                    if (which == 1 && outside_corner) || (which == 2 && !outside_corner) {
                        continue;
                    }
                }
                let on_part = match view.role {
                    Role::Bottom => [p[0] - lo[0], hi[1] - p[1]],
                    Role::Left => [hi[0] - p[0], p[1] - lo[1]],
                    _ => [p[0] - lo[0], p[1] - lo[1]],
                };
                if out.iter().any(|f: &Fillet| f.role == view.role && dist(f.corner, on_part) <= tol) {
                    continue;
                }
                out.push(Fillet { role: view.role, chamfer, corner: on_part, radius: r, dim: None, noted: true });
            }
        }
        // A turned part's ends drawn sharp with a note to chamfer them ("1 X 45° BOTH ENDS"): the
        // corners of each end face, where it meets the outside, chamfered that size round.
        if let (Some([p, q]), Some((chamfer, c))) = (layout.turned, end_note(drawing)) {
            let len = dist(p, q);
            if len > tol {
                let u = [(q[0] - p[0]) / len, (q[1] - p[1]) / len];
                let along = |x: Point| (x[0] - p[0]) * u[0] + (x[1] - p[1]) * u[1];
                let segs: Vec<[Point; 2]> = lines.iter().filter(|l| !in_cuts.contains(l)).filter_map(|&l| match sharp.entities[l].shape { Shape::Line { a, b } => Some([a, b]), _ => None }).collect();
                let ends: Vec<Point> = segs.iter().flatten().copied().collect();
                let (s0, s1) = ends.iter().fold((f64::MAX, f64::MIN), |(lo, hi), &x| (lo.min(along(x)), hi.max(along(x))));
                for seg in &segs {
                    // An end face: a line square to the axis at either end of the part.
                    let (a, b) = (along(seg[0]), along(seg[1]));
                    if (a - b).abs() > tol || ((a - s0).abs() > tol && (a - s1).abs() > tol) {
                        continue;
                    }
                    for &x in seg {
                        if ends.iter().filter(|&&e| dist(e, x) <= tol).count() != 2 {
                            continue;
                        }
                        // Its outer corner: the line meeting it there runs along the axis, off the end.
                        let meets = segs.iter().filter(|o| *o != seg).find_map(|o| if dist(o[0], x) <= tol { Some(o[1]) } else if dist(o[1], x) <= tol { Some(o[0]) } else { None });
                        let Some(far) = meets else { continue };
                        let d = [far[0] - x[0], far[1] - x[1]];
                        let n = d[0].hypot(d[1]);
                        if n <= c || (d[0] * u[0] + d[1] * u[1]).abs() < 0.98 * n {
                            continue;
                        }
                        let [lo, hi] = view.extent;
                        let on_part = match view.role {
                            Role::Bottom => [x[0] - lo[0], hi[1] - x[1]],
                            Role::Left => [hi[0] - x[0], x[1] - lo[1]],
                            _ => [x[0] - lo[0], x[1] - lo[1]],
                        };
                        if out.iter().any(|f: &Fillet| f.role == view.role && dist(f.corner, on_part) <= tol) {
                            continue;
                        }
                        out.push(Fillet { role: view.role, chamfer, corner: on_part, radius: c, dim: None, noted: true });
                    }
                }
            }
        }
    }
    (sharp, layout, out)
}

/// A note giving every corner's radius or chamfer: "ALL CORNERS R5", "CORNERS R3", "ALL SHARP
/// CORNERS R2", "CORNER RAD 5", "RADIUS ALL CORNERS 5"; "ALL CORNERS 5 X 45°", "CHAMFER ALL
/// CORNERS 3", "ALL CORNERS C2". Whether a chamfer, and its size (drawing units).
pub fn corner_note(drawing: &Drawing) -> Option<(bool, f64)> {
    drawing.entities.iter().find_map(|e| match &e.shape {
        Shape::Text { text, .. } => corner_radius(text).map(|r| (false, r)).or_else(|| corner_chamfer(text).map(|c| (true, c))),
        // A radius dimension on one corner marked "TYP" (typical): every corner like it.
        Shape::Dimension { kind: DimensionKind::Radius, value, text: Some(t), .. } if typical(t) => crate::design::dimension_value(*value, Some(t)).filter(|r| *r > 0.0).map(|r| (false, r)),
        _ => None,
    })
}

/// Which corners a note for all corners is for: 0 all, 1 the inside ones ("ALL INSIDE CORNERS
/// R3", "INTERNAL CORNERS"), 2 the outside ones ("OUTSIDE CORNERS R5", "EXTERNAL").
pub fn corner_kind(drawing: &Drawing) -> u8 {
    drawing
        .entities
        .iter()
        .find_map(|e| match &e.shape {
            Shape::Text { text, .. } if corner_radius(text).is_some() || corner_chamfer(text).is_some() => {
                let t = crate::callouts::plain(text).to_uppercase();
                let has = |ks: &[&str]| t.split(|c: char| !c.is_ascii_alphabetic()).any(|w| ks.contains(&w));
                Some(if has(&["INSIDE", "INTERNAL", "INNER"]) { 1 } else if has(&["OUTSIDE", "EXTERNAL", "OUTER"]) { 2 } else { 0 })
            }
            _ => None,
        })
        .unwrap_or(0)
}

/// Whether a dimension's text marks it typical: "R5 TYP", "R5 TYP.", "R5 (TYP)", "R5 TYPICAL".
fn typical(text: &str) -> bool {
    crate::callouts::plain(text).to_uppercase().split(|c: char| !c.is_ascii_alphabetic()).any(|w| w == "TYP" || w == "TYPICAL")
}

/// What a note for all corners gives as their radius (see `corner_note`).
fn corner_radius(text: &str) -> Option<f64> {
    let t = crate::callouts::plain(text).to_uppercase();
    if !t.contains("CORNER") || t.chars().count() > 60 || t.contains("CHAMF") || t.contains("45") {
        return None;
    }
    let words: Vec<&str> = t.split(|c: char| c.is_whitespace() || c == ',' || c == ':').filter(|w| !w.is_empty()).collect();
    let number = |w: &str| w.trim_end_matches("MM").parse::<f64>().ok();
    words
        .iter()
        .enumerate()
        .find_map(|(i, w)| {
            if let Some(rest) = w.strip_prefix('R').filter(|r| !r.is_empty()) {
                return number(rest);
            }
            (["R", "RAD", "RADIUS", "RADII"].contains(w)).then(|| words.get(i + 1).and_then(|n| number(n))).flatten()
        })
        .or_else(|| (t.contains("RAD")).then(|| words.iter().rev().find_map(|w| number(w))).flatten())
        .filter(|&r| r > 0.0)
}

/// What a note for all corners gives as their chamfer, the distance along each edge: "5 X 45°",
/// "5X45", "CHAMFER … 3", "C2" (see `corner_note`).
fn corner_chamfer(text: &str) -> Option<f64> {
    chamfer_size(text, "CORNER")
}

/// A note chamfering or rounding a turned part's ends, drawn sharp: "1 X 45° BOTH ENDS",
/// "CHAMFER BOTH ENDS 0.5", "C1 BOTH ENDS", "1X45 CHAMFER ENDS"; "R1 BOTH ENDS", "RADIUS 2 BOTH
/// ENDS". Whether a chamfer, and its size (drawing units).
pub fn end_note(drawing: &Drawing) -> Option<(bool, f64)> {
    drawing.entities.iter().find_map(|e| match &e.shape {
        Shape::Text { text, .. } => end_chamfer(text).map(|c| (true, c)).or_else(|| end_round(text).map(|r| (false, r))),
        _ => None,
    })
}

fn ends(text: &str) -> bool {
    crate::callouts::plain(text).to_uppercase().split(|c: char| !c.is_ascii_alphabetic()).any(|w| w == "END" || w == "ENDS")
}

fn end_chamfer(text: &str) -> Option<f64> {
    ends(text).then(|| chamfer_size(text, "END")).flatten()
}

/// "R1 BOTH ENDS", "RAD 1 BOTH ENDS", "RADIUS 2 ENDS": the round's radius.
fn end_round(text: &str) -> Option<f64> {
    let t = crate::callouts::plain(text).to_uppercase();
    if !ends(text) || t.chars().count() > 60 || t.contains("CHAMF") || t.contains("45") {
        return None;
    }
    let words: Vec<&str> = t.split(|c: char| c.is_whitespace() || c == ',' || c == ':').filter(|w| !w.is_empty()).collect();
    let number = |w: &str| w.trim_end_matches("MM").parse::<f64>().ok().filter(|v| *v > 0.0);
    words.iter().enumerate().find_map(|(i, w)| {
        if let Some(rest) = w.strip_prefix('R').filter(|r| r.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '.')) {
            return number(rest);
        }
        ["R", "RAD", "RADIUS"].contains(w).then(|| words.get(i + 1).and_then(|n| number(n))).flatten()
    })
}

/// The size of a chamfer a short note gives that mentions `word`: "5 X 45°", "5X45", "C2", or
/// "CHAMFER … 3".
fn chamfer_size(text: &str, word: &str) -> Option<f64> {
    let t = crate::callouts::plain(text).to_uppercase().replace('×', "X").replace("DEG", "°");
    if !t.contains(word) || t.chars().count() > 60 {
        return None;
    }
    let number = |w: &str| -> Option<f64> {
        let n: String = w.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        n.parse().ok()
    };
    // "5 X 45°" or "5X45": the number before the X with 45 after it.
    let squeezed: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    if let Some(i) = squeezed.find("X45") {
        let before: String = squeezed[..i].chars().rev().take_while(|c| c.is_ascii_digit() || *c == '.').collect::<String>().chars().rev().collect();
        if let Some(v) = before.parse::<f64>().ok().filter(|&v| v > 0.0) {
            return Some(v);
        }
    }
    let words: Vec<&str> = t.split(|c: char| c.is_whitespace() || c == ',' || c == ':').filter(|w| !w.is_empty()).collect();
    // "C2": a chamfer's size marked C.
    if let Some(v) = words.iter().find_map(|w| w.strip_prefix('C').filter(|r| r.chars().next().is_some_and(|c| c.is_ascii_digit())).and_then(number)) {
        return Some(v);
    }
    // "CHAMFER ALL CORNERS 3": the note's number.
    t.contains("CHAMF").then(|| words.iter().find_map(|w| number(w))).flatten().filter(|&v| v > 0.0)
}

/// An outline drawn as one polyline, split into its lines and arcs, so its corners can be found:
/// the first piece takes the polyline's place, the others go on the end of the drawing and into
/// its view. Polylines a cut takes its shape from stay whole.
fn split_polylines(drawing: &mut Drawing, layout: &mut Layout, cuts: &[Cut]) {
    let in_cuts: Vec<usize> = cuts.iter().flat_map(|c| c.entities.iter().chain(c.inner.iter().flatten()).copied()).collect();
    for view in layout.views.iter_mut() {
        let mut added = Vec::new();
        for &i in &view.entities {
            let e = &drawing.entities[i];
            let Shape::Polyline { vertices, closed } = &e.shape else { continue };
            if e.style != Style::Solid || in_cuts.contains(&i) || vertices.len() < 2 {
                continue;
            }
            let n = vertices.len();
            let count = if *closed { n } else { n - 1 };
            let mut pieces = Vec::new();
            for k in 0..count {
                let (p0, bulge) = vertices[k];
                let p1 = vertices[(k + 1) % n].0;
                if dist(p0, p1) < 1e-12 {
                    continue;
                }
                match (bulge.abs() >= 1e-9).then(|| crate::geom::bulge_centre(p0, p1, bulge)).flatten() {
                    Some(centre) => {
                        let ang = |p: Point| (p[1] - centre[1]).atan2(p[0] - centre[0]).to_degrees().rem_euclid(360.0);
                        let (start, end) = if bulge > 0.0 { (ang(p0), ang(p1)) } else { (ang(p1), ang(p0)) };
                        pieces.push(Shape::Arc { centre, radius: dist(p0, centre), start, end });
                    }
                    None => pieces.push(Shape::Line { a: p0, b: p1 }),
                }
            }
            if pieces.len() < 2 {
                continue;
            }
            let layer = e.layer.clone();
            let mut rest = pieces.into_iter();
            drawing.entities[i].shape = rest.next().unwrap();
            for shape in rest {
                drawing.entities.push(crate::dxf::Entity { shape, layer: layer.clone(), style: Style::Solid });
                added.push(drawing.entities.len() - 1);
            }
        }
        view.entities.extend(added);
    }
}

/// An edge of the solid: its ends and middle, mm.
pub struct Edge {
    pub start: [f64; 3],
    pub end: [f64; 3],
    pub mid: [f64; 3],
    /// Not straight: its middle off the line between its ends (a piece of a circle).
    pub curved: bool,
    /// SolidCraft's name for it (the faces it joins), which follows it when sizes change.
    pub name: Option<String>,
}

/// The edges of the solid `design` makes, from SolidCraft.
pub fn edges(listing: &Value) -> Vec<Edge> {
    let point = |v: &Value| -> Option<[f64; 3]> {
        let a = v.as_array()?;
        Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
    };
    listing["edges"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|e| {
                    let (start, end, mid) = (point(&e["start"])?, point(&e["end"])?, point(&e["mid"])?);
                    // Straight: its middle halfway between its ends.
                    let half = [(start[0] + end[0]) / 2.0, (start[1] + end[1]) / 2.0, (start[2] + end[2]) / 2.0];
                    let off = (0..3).map(|k| (half[k] - mid[k]).powi(2)).sum::<f64>().sqrt();
                    let len = e["length"].as_f64()?;
                    (len > 0.0).then_some(Edge { start, end, mid, curved: off > 1e-6 * len.max(1.0), name: e["name"].as_str().map(str::to_string) })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Puts a fillet on each corner's edges in `design`: the straight edges of the solid at the
/// corner running along the view's line of sight. `scale` turns drawing units into mm, `round`
/// rounds a size (a scan's to its step). Returns each corner made: whether a chamfer, and its
/// size (radius, or distance along each edge).
///
/// A radius a dimension drives in the corner's view (`radii`: the view, mm, its expression) is
/// the fillet's, so the dimension still sizes the round.
/// A fillet or chamfer feature written: its name, whether a chamfer, its size (mm) and the
/// radius dimension it came from, if one.
pub struct Made {
    pub name: String,
    pub chamfer: bool,
    pub size: f64,
    pub dim: Option<usize>,
    /// From a note for all the corners.
    pub noted: bool,
    /// On a turned part's round end edge: the edge's radius (mm), for the ring it takes off.
    pub ring: Option<f64>,
}

pub fn add(design: &mut Value, fillets: &[Fillet], edges: &[Edge], radii: &[(Role, f64, String)], scale: f64, tol: f64, round: impl Fn(f64) -> f64) -> Vec<Made> {
    let mut next = 1 + design_params(design);
    let mut next_id = design["next_id"].as_u64().unwrap_or(1);
    let mut made: Vec<Made> = Vec::new();
    let mut features = Vec::new();
    for f in fillets {
        let Some((shown, along)) = crate::features::axes(f.role) else { continue };
        let (a0, a1, d) = (shown[0].index(), shown[1].index(), along.index());
        let at = [f.corner[0] * scale, f.corner[1] * scale];
        let found: Vec<&Edge> = edges
            .iter()
            .filter(|e| {
                let runs_along = (0..3).filter(|&k| k != d).all(|k| (e.start[k] - e.end[k]).abs() <= tol);
                !e.curved && runs_along && (e.start[d] - e.end[d]).abs() > tol && (e.mid[a0] - at[0]).abs() <= tol && (e.mid[a1] - at[1]).abs() <= tol
            })
            .collect();
        // One corner line: the edges in line with the one nearest the corner (a scan's corner
        // is found to its tolerance, which can take in edges of other corners close by).
        let off = |e: &Edge| (e.mid[a0] - at[0]).hypot(e.mid[a1] - at[1]);
        let nearest = found.iter().copied().min_by(|x, y| off(x).total_cmp(&off(y)));
        let found: Vec<&Edge> = match nearest {
            Some(n) => found.into_iter().filter(|e| (e.mid[a0] - n.mid[a0]).hypot(e.mid[a1] - n.mid[a1]) <= 1e-3 * tol.max(1.0) + 1e-6).collect(),
            None => found,
        };
        // No straight edge there: a turned part's end, its corner going round the axis. The
        // round edges in the plane across the corner's line (on the view's first axis, at the
        // corner) on a circle whose top or bottom is the corner: the edge seen side-on.
        let (found, ring) = if found.is_empty() { round_edges(edges, a0, a1, at, tol) } else { (found, None) };
        // Each by its point and, so the fillet keeps to it when sizes change, its name.
        if found.is_empty() || found.iter().any(|e| e.name.is_none()) {
            continue;
        }
        let picks: Vec<[f64; 3]> = found.iter().map(|e| e.mid).collect();
        let names: Vec<&str> = found.iter().filter_map(|e| e.name.as_deref()).collect();
        // (Both ends of a turned part's side view see the same round edge: once is enough.)
        if ring.is_some() && features.iter().any(|f: &Value| f["edge_names"].as_array().is_some_and(|a| a.iter().any(|n| n.as_str().is_some_and(|n| names.contains(&n))))) {
            continue;
        }
        let radius = round(f.radius * scale);
        let n = 1 + made.iter().filter(|m| m.chamfer == f.chamfer).count();
        made.push(Made { name: format!("{} {n}", if f.chamfer { "Chamfer" } else { "Fillet" }), chamfer: f.chamfer, size: radius, dim: f.dim, noted: f.noted, ring });
        if f.chamfer {
            features.push(json!({
                "distance": crate::design::number(radius),
                "edge_names": names,
                "edges": picks,
                "id": next_id,
                "name": format!("Chamfer {n}"),
                "param_names": [format!("d{next}")],
                "suppressed": false,
                "type": "chamfer",
            }));
        } else {
            let driven = radii.iter().find(|(role, r, _)| *role == f.role && (r - f.radius * scale).abs() <= 1e-6 * r.max(1.0) + tol * 0.1).map(|(_, _, e)| e.clone());
            features.push(json!({
                "edge_names": names,
                "edges": picks,
                "id": next_id,
                "name": format!("Fillet {n}"),
                "param_names": [format!("d{next}")],
                "radius": driven.unwrap_or_else(|| crate::design::number(radius)),
                "suppressed": false,
                "turn": "auto",
                "type": "fillet",
            }));
        }
        next += 1;
        next_id += 1;
    }
    if let Some(list) = design["features"].as_array_mut() {
        list.extend(features);
    }
    design["next_id"] = json!(next_id);
    made
}

/// The curved edges lying in the plane where axis `a0` is `at[0]` on circles round an axis
/// along `a0` whose top or bottom (on axis `a1`) is `at[1]`: a turned part's end edge, which a
/// view along the third axis sees as the corner `at`. Only when every one of them is on the
/// same circle (a corner of one end, not two circles that happen to touch it).
fn round_edges(edges: &[Edge], a0: usize, a1: usize, at: [f64; 2], tol: f64) -> (Vec<&Edge>, Option<f64>) {
    let a2 = 3 - a0 - a1;
    // The circle through an edge's three points, in the plane across a0: centre (a1, a2), radius.
    let circle = |e: &Edge| -> Option<([f64; 2], f64)> {
        let p = [[e.start[a1], e.start[a2]], [e.mid[a1], e.mid[a2]], [e.end[a1], e.end[a2]]];
        let (ax, ay, bx, by, cx, cy) = (p[0][0], p[0][1], p[1][0], p[1][1], p[2][0], p[2][1]);
        // A whole circle (a revolved part's edge) starts and ends at one point, its middle
        // across from it.
        if (ax - cx).hypot(ay - cy) <= 1e-9 * (1.0 + ax.abs() + ay.abs()) {
            let r = (ax - bx).hypot(ay - by) / 2.0;
            return (r > 1e-9).then_some(([(ax + bx) / 2.0, (ay + by) / 2.0], r));
        }
        let den = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
        if den.abs() < 1e-12 {
            return None;
        }
        let sq = |x: f64, y: f64| x * x + y * y;
        let ux = (sq(ax, ay) * (by - cy) + sq(bx, by) * (cy - ay) + sq(cx, cy) * (ay - by)) / den;
        let uy = (sq(ax, ay) * (cx - bx) + sq(bx, by) * (ax - cx) + sq(cx, cy) * (bx - ax)) / den;
        Some(([ux, uy], (ax - ux).hypot(ay - uy)))
    };
    let mut circles: Vec<([f64; 2], f64)> = Vec::new();
    let found: Vec<&Edge> = edges
        .iter()
        .filter(|e| e.curved && [e.start, e.mid, e.end].iter().all(|p| (p[a0] - at[0]).abs() <= tol))
        .filter(|e| match circle(e) {
            Some((c, r)) if ((c[0] + r) - at[1]).abs() <= tol || ((c[0] - r) - at[1]).abs() <= tol => {
                circles.push((c, r));
                true
            }
            _ => false,
        })
        .collect();
    let same = circles.windows(2).all(|w| (w[0].0[0] - w[1].0[0]).hypot(w[0].0[1] - w[1].0[1]) <= tol && (w[0].1 - w[1].1).abs() <= tol);
    match circles.first() {
        Some(&(_, r)) if same => (found, Some(r)),
        _ => (Vec::new(), None),
    }
}

/// The volume a 45-degree chamfer of `size` (or a round of that radius) takes off a turned
/// part's end edge of radius `ring`: its corner's cross-section turned round the axis, at the
/// distance of the section's centroid.
pub fn ring_volume(chamfer: bool, size: f64, ring: f64) -> f64 {
    use std::f64::consts::PI;
    let (area, inset) = if chamfer { (size * size / 2.0, size / 3.0) } else { ((1.0 - PI / 4.0) * size * size, size * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI))) };
    area * 2.0 * PI * (ring - inset)
}

/// The highest dN parameter name the design uses (0 for none).
fn design_params(design: &Value) -> u64 {
    let mut most = 0;
    let mut look = |name: &str| {
        if let Some(n) = name.strip_prefix('d').and_then(|n| n.parse::<u64>().ok()) {
            most = most.max(n);
        }
    };
    for p in design["params"].as_array().into_iter().flatten() {
        if let Some(name) = p["name"].as_str() {
            look(name);
        }
    }
    for f in design["features"].as_array().into_iter().flatten() {
        for name in f["param_names"].as_array().into_iter().flatten() {
            if let Some(name) = name.as_str() {
                look(name);
            }
        }
    }
    most
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_note_for_all_corners_gives_their_radius() {
        use super::{corner_chamfer, corner_kind, corner_radius, end_chamfer, end_round, typical};
        use crate::dxf::{Shape, Style};
        let note = corner_radius;
        assert_eq!(note("ALL CORNERS R5"), Some(5.0));
        assert_eq!(note("ALL SHARP CORNERS R2.5"), Some(2.5));
        assert_eq!(note("CORNER RAD 3"), Some(3.0));
        assert_eq!(note("RADIUS ALL CORNERS 4mm"), Some(4.0));
        assert_eq!(note("BREAK ALL SHARP EDGES"), None);
        assert_eq!(note("CORNERS SQUARE"), None);
        assert!(typical("R5 TYP") && typical("<> TYP.") && typical("R5 (TYP)") && typical("R5 TYPICAL"));
        let kind = |t: &str| {
            let mut d = crate::dxf::read(b"0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n").unwrap();
            d.entities.push(crate::dxf::Entity { shape: Shape::Text { at: [0.0, 0.0], text: t.into() }, layer: "0".into(), style: Style::Solid });
            corner_kind(&d)
        };
        assert_eq!((kind("ALL CORNERS R5"), kind("ALL INSIDE CORNERS R3"), kind("INTERNAL CORNERS R2"), kind("OUTSIDE CORNERS R5"), kind("EXTERNAL CORNERS 2 X 45°")), (0, 1, 1, 2, 2));
        assert_eq!(corner_chamfer("ALL CORNERS 5 X 45°"), Some(5.0));
        assert_eq!(corner_chamfer("ALL CORNERS 2.5x45"), Some(2.5));
        assert_eq!(corner_chamfer("CHAMFER ALL CORNERS 3"), Some(3.0));
        assert_eq!(corner_chamfer("ALL CORNERS C2"), Some(2.0));
        assert_eq!(corner_chamfer("ALL CORNERS R5"), None);
        assert_eq!(note("ALL CORNERS 5 X 45°"), None);
        assert_eq!(end_chamfer("1 X 45° BOTH ENDS"), Some(1.0));
        assert_eq!(end_chamfer("CHAMFER BOTH ENDS 0.5"), Some(0.5));
        assert_eq!(end_chamfer("C1 BOTH ENDS"), Some(1.0));
        assert_eq!(end_chamfer("1X45 CHAMFER ENDS"), Some(1.0));
        assert_eq!(end_chamfer("1 X 45° CHAMFER"), None);
        assert_eq!(end_chamfer("BREAK SHARP EDGES"), None);
        assert_eq!(end_chamfer("THREAD ENDS M8"), None);
        assert_eq!(end_round("R1 BOTH ENDS"), Some(1.0));
        assert_eq!(end_round("RADIUS 2 BOTH ENDS"), Some(2.0));
        assert_eq!(end_round("RAD 0.5 ENDS"), Some(0.5));
        assert_eq!(end_round("1 X 45° BOTH ENDS"), None);
        assert_eq!(end_round("R1 TYP"), None);
        assert!(!typical("R5") && !typical("TYPE A"));
    }

    #[test]
    fn a_turned_ends_chamfer_takes_off_a_cone_frustums_ring() {
        // A 2 x 45 chamfer on a 20 pin's end: the cylinder's 2 mm less the frustum 20 to 16.
        use std::f64::consts::PI;
        let frustum = PI * 2.0 / 3.0 * (100.0 + 80.0 + 64.0);
        assert!((ring_volume(true, 2.0, 10.0) - (PI * 100.0 * 2.0 - frustum)).abs() < 1e-9);
    }

    #[test]
    fn a_turned_ends_corner_finds_the_round_edge_it_is_seen_as() {
        // The end of a pin along X at x = 50, 20 across round (10, 10) in Y and Z, in two
        // halves; a smaller circle (a bore, 8 across) in the same plane, and the pin's other end.
        let arc = |x: f64, r: f64, a: f64, name: &str| {
            let at = |t: f64| [x, 10.0 + r * t.cos(), 10.0 + r * t.sin()];
            Edge { start: at(a), mid: at(a + PI / 2.0), end: at(a + PI), curved: true, name: Some(name.into()) }
        };
        use std::f64::consts::PI;
        let edges = vec![arc(50.0, 10.0, 0.0, "a"), arc(50.0, 10.0, PI, "b"), arc(50.0, 4.0, 0.0, "bore"), arc(0.0, 10.0, 0.0, "other")];
        // The front view (X across, Z up) sees the end's top corner at (50, 20).
        let (found, ring) = round_edges(&edges, 0, 2, [50.0, 20.0], 1e-3);
        let names: Vec<&str> = found.iter().filter_map(|e| e.name.as_deref()).collect();
        assert_eq!(names, vec!["a", "b"]);
        assert!(ring.is_some_and(|r| (r - 10.0).abs() < 1e-9));
        // Nothing round there at (50, 17).
        assert!(round_edges(&edges, 0, 2, [50.0, 17.0], 1e-3).0.is_empty());
        // A revolved part's end: one whole circle, starting and ending at its top.
        let whole = vec![Edge { start: [50.0, 10.0, 20.0], mid: [50.0, 10.0, 0.0], end: [50.0, 10.0, 20.0], curved: true, name: Some("whole".into()) }];
        let (found, ring) = round_edges(&whole, 0, 2, [50.0, 20.0], 1e-3);
        assert_eq!(found.len(), 1);
        assert!(ring.is_some_and(|r| (r - 10.0).abs() < 1e-9));
    }

    use super::*;
    use crate::dxf::{Entity, Layer, Units};
    use crate::map::HashMap;

    #[test]
    fn a_rounded_corner_is_built_sharp_and_kept_to_fillet() {
        // A plate 100 x 50, seen from the top, with one corner rounded R10.
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let mut entities = vec![
            line([0.0, 0.0], [100.0, 0.0]),
            line([100.0, 0.0], [100.0, 40.0]),
            Entity { shape: Shape::Arc { centre: [90.0, 40.0], radius: 10.0, start: 0.0, end: 90.0 }, layer: "0".into(), style: Style::Solid },
            line([90.0, 50.0], [0.0, 50.0]),
            line([0.0, 50.0], [0.0, 0.0]),
        ];
        let mut layers = HashMap::default();
        layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
        let d = Drawing { units: Units::Millimetres, precision: 0.0, layers, entities: std::mem::take(&mut entities), printed: None };
        let layout = crate::views::find(&d, None);
        let (sharp, _, corners) = sharpen(&d, &layout, &[], 1.0);
        assert_eq!(corners.len(), 1);
        assert_eq!(corners[0].corner, [100.0, 50.0]);
        assert_eq!(corners[0].radius, 10.0);
        // The arc kept for reference, the lines run on to the corner.
        assert_eq!(sharp.entities[2].style, Style::Hidden);
        assert_eq!(sharp.entities[1].shape, Shape::Line { a: [100.0, 0.0], b: [100.0, 50.0] });
        assert_eq!(sharp.entities[3].shape, Shape::Line { a: [100.0, 50.0], b: [0.0, 50.0] });
    }

    #[test]
    fn a_radius_on_a_sharp_corner_fillets_it() {
        // A plate 100 x 50 drawn at 1:2 with its corners sharp, and an R3 whose leader points at
        // its top right corner: a round too small to trace. It is filleted R3 on the part.
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let corner = [50.0, 25.0];
        let entities = vec![
            line([0.0, 0.0], [50.0, 0.0]),
            line([50.0, 0.0], corner),
            line(corner, [0.0, 25.0]),
            line([0.0, 25.0], [0.0, 0.0]),
            Entity {
                shape: Shape::Dimension { kind: DimensionKind::Radius, value: None, text: Some("R3".into()), at: Some(corner), from: Some(corner), to: Some(corner), angle: 0.0, lines: None },
                layer: crate::pdf::DIMENSION_LAYER.into(),
                style: Style::Solid,
            },
        ];
        let mut layers = HashMap::default();
        layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
        let d = Drawing { units: Units::Millimetres, precision: 0.0, layers, entities, printed: None };
        let layout = crate::views::find(&d, None);
        let (_, _, corners) = sharpen(&d, &layout, &[], 2.0);
        assert_eq!(corners.len(), 1);
        assert_eq!(corners[0].corner, [50.0, 25.0]);
        assert_eq!(corners[0].radius * 2.0, 3.0);
        assert_eq!(corners[0].dim, Some(4));
    }

    #[test]
    fn a_chamfered_corner_is_built_sharp_and_kept_to_chamfer() {
        // A block's side 60 x 20 with its top right corner chamfered 3 x 45°; and a slanted edge
        // that is no chamfer (not 45 degrees to both), left alone.
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let entities = vec![
            line([0.0, 0.0], [60.0, 0.0]),
            line([60.0, 0.0], [60.0, 17.0]),
            line([60.0, 17.0], [57.0, 20.0]),
            line([57.0, 20.0], [4.0, 20.0]),
            line([4.0, 20.0], [0.0, 10.0]),
            line([0.0, 10.0], [0.0, 0.0]),
        ];
        let mut layers = HashMap::default();
        layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
        let d = Drawing { units: Units::Millimetres, precision: 0.0, layers, entities, printed: None };
        let layout = crate::views::find(&d, None);
        let (sharp, _, corners) = sharpen(&d, &layout, &[], 1.0);
        assert_eq!(corners.len(), 1);
        assert!(corners[0].chamfer);
        assert_eq!(corners[0].corner, [60.0, 20.0]);
        assert!((corners[0].radius - 3.0).abs() < 1e-9);
        assert_eq!(sharp.entities[2].style, Style::Hidden);
        assert_eq!(sharp.entities[1].shape, Shape::Line { a: [60.0, 0.0], b: [60.0, 20.0] });
        assert_eq!(sharp.entities[3].shape, Shape::Line { a: [60.0, 20.0], b: [4.0, 20.0] });
        assert_eq!(sharp.entities[4].style, Style::Solid);
    }

    #[test]
    fn an_outline_drawn_as_one_polyline_is_split_so_its_corners_are_found() {
        // A closed polyline: a 60 x 20 block with a 3 mm chamfer and an R5 round (bulge tan(22.5)).
        let b = (22.5f64).to_radians().tan();
        let vertices = vec![([0.0, 0.0], 0.0), ([60.0, 0.0], 0.0), ([60.0, 17.0], 0.0), ([57.0, 20.0], 0.0), ([5.0, 20.0], b), ([0.0, 15.0], 0.0)];
        let mut layers = HashMap::default();
        layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
        let entities = vec![Entity { shape: Shape::Polyline { vertices, closed: true }, layer: "0".into(), style: Style::Solid }];
        let d = Drawing { units: Units::Millimetres, precision: 0.0, layers, entities, printed: None };
        let layout = crate::views::find(&d, None);
        let (sharp, sharp_layout, corners) = sharpen(&d, &layout, &[], 1.0);
        assert_eq!(sharp.entities.len(), 6);
        assert_eq!(sharp_layout.views[0].entities.len(), 6);
        assert_eq!(corners.len(), 2);
        let chamfer = corners.iter().find(|c| c.chamfer).unwrap();
        assert_eq!(chamfer.corner, [60.0, 20.0]);
        let round = corners.iter().find(|c| !c.chamfer).unwrap();
        assert!((round.radius - 5.0).abs() < 1e-6);
        assert!((round.corner[0] - 0.0).abs() < 1e-6 && (round.corner[1] - 20.0).abs() < 1e-6);
    }

    #[test]
    fn a_fillet_takes_the_edges_at_its_corner_along_the_line_of_sight() {
        // The plate's corner seen in the top view: the edge from (100, 50, 0) to (100, 50, 6); the
        // top face's edges beside it are left alone. Its R10 is the dimension's.
        let edge = |s: [f64; 3], e: [f64; 3], name: &str| Edge { start: s, end: e, mid: [(s[0] + e[0]) / 2.0, (s[1] + e[1]) / 2.0, (s[2] + e[2]) / 2.0], curved: false, name: Some(name.into()) };
        let edges = vec![edge([100.0, 50.0, 0.0], [100.0, 50.0, 6.0], "a|b"), edge([100.0, 0.0, 6.0], [100.0, 50.0, 6.0], "b|top"), edge([0.0, 50.0, 0.0], [0.0, 50.0, 6.0], "c|d")];
        let mut design = json!({"features": [], "next_id": 7, "params": [{"name": "d4", "expr": "10"}]});
        let fillets = [Fillet { role: Role::Top, chamfer: false, corner: [100.0, 50.0], radius: 10.0, dim: None, noted: false }];
        let radii = add(&mut design, &fillets, &edges, &[(Role::Top, 10.0, "d4".into())], 1.0, 0.01, |r| r);
        assert_eq!(radii.iter().map(|m| (m.chamfer, m.size, m.name.as_str())).collect::<Vec<_>>(), vec![(false, 10.0, "Fillet 1")]);
        let f = &design["features"][0];
        assert_eq!(f["edges"], json!([[100.0, 50.0, 3.0]]));
        assert_eq!(f["edge_names"], json!(["a|b"]));
        assert_eq!(f["radius"], "d4");
        assert_eq!(f["param_names"], json!(["d5"]));
        assert_eq!(design["next_id"], 8);
    }
}
