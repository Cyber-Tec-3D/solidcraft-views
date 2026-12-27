//! Plain 2D geometry for reading drawings: entities as short straight segments, boxes, and the
//! distance between segments. Curves are split into segments finely enough to tell whether two
//! entities touch; nothing here is used to build the part.

use crate::dxf::{Point, Shape};

pub type Segment = [Point; 2];

/// An axis-aligned box: [min, max].
pub type Extent = [Point; 2];

/// The straight segments an entity is drawn with, or none for text, dimensions and the rest.
pub fn segments(shape: &Shape) -> Vec<Segment> {
    match shape {
        Shape::Line { a, b } => vec![[*a, *b]],
        Shape::Circle { centre, radius } => arc(*centre, *radius, 0.0, 360.0),
        Shape::Ellipse { centre, major, ratio } => {
            let minor = [-major[1] * ratio, major[0] * ratio];
            let at = |k: usize| {
                let t = std::f64::consts::TAU * k as f64 / 64.0;
                [centre[0] + major[0] * t.cos() + minor[0] * t.sin(), centre[1] + major[1] * t.cos() + minor[1] * t.sin()]
            };
            (0..64).map(|k| [at(k), at(k + 1)]).collect()
        }
        Shape::Arc { centre, radius, start, end } => {
            let mut sweep = end - start;
            if sweep <= 0.0 {
                sweep += 360.0;
            }
            arc(*centre, *radius, *start, sweep)
        }
        Shape::Polyline { vertices, closed } => {
            let n = vertices.len();
            let count = if *closed { n } else { n.saturating_sub(1) };
            let mut out = Vec::new();
            for i in 0..count {
                let (p0, bulge) = vertices[i];
                let p1 = vertices[(i + 1) % n].0;
                if bulge.abs() < 1e-9 {
                    out.push([p0, p1]);
                } else {
                    out.extend(bulge_arc(p0, p1, bulge));
                }
            }
            out
        }
        Shape::Dimension { .. } | Shape::Text { .. } | Shape::Leader { .. } | Shape::Other(_) => Vec::new(),
    }
}

/// Segments along an arc from `start` degrees, `sweep` degrees counter-clockwise; about one
/// segment per 11.25 degrees, with a segment end at each quarter point it passes (its leftmost,
/// rightmost, top and bottom points), so its extent is the arc's own.
fn arc(centre: Point, radius: f64, start: f64, sweep: f64) -> Vec<Segment> {
    let steps = ((sweep / 11.25).ceil() as usize).clamp(1, 32);
    let mut angles: Vec<f64> = (0..=steps).map(|i| start + sweep * i as f64 / steps as f64).collect();
    let mut q = (start / 90.0).floor() * 90.0 + 90.0;
    while q < start + sweep - 1e-6 {
        angles.push(q);
        q += 90.0;
    }
    angles.sort_by(f64::total_cmp);
    angles.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let at = |a: f64| {
        let a = a.to_radians();
        [centre[0] + radius * a.cos(), centre[1] + radius * a.sin()]
    };
    angles.windows(2).map(|w| [at(w[0]), at(w[1])]).collect()
}

/// The centre of the arc a polyline segment with a bulge draws from `p0` to `p1`, or none when
/// the two points are one.
pub fn bulge_centre(p0: Point, p1: Point, bulge: f64) -> Option<Point> {
    let v = [p1[0] - p0[0], p1[1] - p0[1]];
    let chord = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if chord < 1e-12 {
        return None;
    }
    let left = [-v[1] / chord, v[0] / chord];
    let offset = chord * (1.0 - bulge * bulge) / (4.0 * bulge);
    let mid = [(p0[0] + p1[0]) / 2.0, (p0[1] + p1[1]) / 2.0];
    Some([mid[0] + left[0] * offset, mid[1] + left[1] * offset])
}

/// The arc a polyline segment with a bulge draws from `p0` to `p1`. The bulge is the tangent of a
/// quarter of the arc's angle; positive arcs turn counter-clockwise.
fn bulge_arc(p0: Point, p1: Point, bulge: f64) -> Vec<Segment> {
    let Some(centre) = bulge_centre(p0, p1, bulge) else { return Vec::new() };
    let radius = ((p0[0] - centre[0]).powi(2) + (p0[1] - centre[1]).powi(2)).sqrt();
    let start = (p0[1] - centre[1]).atan2(p0[0] - centre[0]).to_degrees();
    let sweep = (4.0 * bulge.atan()).to_degrees();
    let steps = ((sweep.abs() / 11.25).ceil() as usize).clamp(1, 32);
    let at = |i: usize| {
        if i == steps {
            return p1; // land exactly on the next vertex
        }
        let a = (start + sweep * i as f64 / steps as f64).to_radians();
        [centre[0] + radius * a.cos(), centre[1] + radius * a.sin()]
    };
    (0..steps).map(|i| [at(i), at(i + 1)]).collect()
}

pub fn extent_of(segments: &[Segment]) -> Option<Extent> {
    let mut points = segments.iter().flat_map(|s| s.iter());
    let first = *points.next()?;
    Some(points.fold([first, first], |e, p| grow(e, *p)))
}

pub fn grow(e: Extent, p: Point) -> Extent {
    [[e[0][0].min(p[0]), e[0][1].min(p[1])], [e[1][0].max(p[0]), e[1][1].max(p[1])]]
}

pub fn union(a: Extent, b: Extent) -> Extent {
    grow(grow(a, b[0]), b[1])
}

pub fn width(e: Extent) -> f64 {
    e[1][0] - e[0][0]
}

pub fn height(e: Extent) -> f64 {
    e[1][1] - e[0][1]
}

/// Whether `inner` lies inside `outer`, allowing `tol` either way.
pub fn contains(outer: Extent, inner: Extent, tol: f64) -> bool {
    inner[0][0] >= outer[0][0] - tol
        && inner[0][1] >= outer[0][1] - tol
        && inner[1][0] <= outer[1][0] + tol
        && inner[1][1] <= outer[1][1] + tol
}

pub fn contains_point(e: Extent, p: Point) -> bool {
    p[0] > e[0][0] && p[0] < e[1][0] && p[1] > e[0][1] && p[1] < e[1][1]
}

/// The shortest distance between two segments.
pub fn distance(s: Segment, t: Segment) -> f64 {
    if crosses(s, t) {
        return 0.0;
    }
    point_to_segment(s[0], t)
        .min(point_to_segment(s[1], t))
        .min(point_to_segment(t[0], s))
        .min(point_to_segment(t[1], s))
}

fn point_to_segment(p: Point, s: Segment) -> f64 {
    let d = [s[1][0] - s[0][0], s[1][1] - s[0][1]];
    let len2 = d[0] * d[0] + d[1] * d[1];
    let t = if len2 == 0.0 { 0.0 } else { (((p[0] - s[0][0]) * d[0] + (p[1] - s[0][1]) * d[1]) / len2).clamp(0.0, 1.0) };
    let q = [s[0][0] + t * d[0], s[0][1] + t * d[1]];
    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt()
}

fn crosses(s: Segment, t: Segment) -> bool {
    let side = |a: Point, b: Point, c: Point| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let d1 = side(t[0], t[1], s[0]);
    let d2 = side(t[0], t[1], s[1]);
    let d3 = side(s[0], s[1], t[0]);
    let d4 = side(s[0], s[1], t[1]);
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}


/// The number a drawing writes at the start of `s` (after spaces), and how many bytes it takes:
/// a decimal ("12.5", "12,5", ".375"), an inch fraction ("3/8", and with whole inches, "1-1/2"
/// or "1 1/2"), or limits ("25.1/24.9", two decimals a slash apart and within a tenth of each
/// other, whose middle is the size meant).
pub fn number_at(s: &str) -> Option<(f64, usize)> {
    let t = s.trim_start();
    let skip = s.len() - t.len();
    let run = |u: &str| -> usize { u.char_indices().take_while(|(_, c)| c.is_ascii_digit() || *c == '.' || *c == ',').last().map_or(0, |(i, c)| i + c.len_utf8()) };
    let value = |u: &str| -> Option<f64> { u.trim_end_matches(['.', ',']).replace(',', ".").parse().ok() };
    let whole = |u: &str| !u.is_empty() && u.bytes().all(|b| b.is_ascii_digit());
    let first_len = run(t);
    if first_len == 0 {
        return None;
    }
    let first = &t[..first_len];
    let v = value(first)?;
    let rest = &t[first_len..];
    // A fraction right after: "3/8", or limits "25.1/24.9".
    if let Some(after) = rest.strip_prefix('/') {
        let n = run(after);
        if n > 0 {
            let second = &after[..n];
            if whole(first) && whole(second) {
                let d: f64 = second.parse().ok()?;
                if d >= 2.0 && d <= 128.0 && v < d {
                    return Some((v / d, skip + first_len + 1 + n));
                }
            } else if let Some(w) = value(second) {
                if w > 0.0 && (v - w).abs() <= 0.1 * v.max(w) {
                    return Some(((v + w) / 2.0, skip + first_len + 1 + n));
                }
            }
        }
    }
    // Whole inches and a fraction: "1-1/2", "1 1/2".
    if whole(first) {
        for sep in ['-', ' '] {
            if let Some(after) = rest.strip_prefix(sep) {
                let n = run(after);
                if n > 0 && after[n..].starts_with('/') {
                    let (num, den_part) = (&after[..n], &after[n + 1..]);
                    let m = run(den_part);
                    if whole(num) && m > 0 && whole(&den_part[..m]) {
                        let (a, d): (f64, f64) = (num.parse().ok()?, den_part[..m].parse().ok()?);
                        if d >= 2.0 && d <= 128.0 && a < d {
                            return Some((v + a / d, skip + first_len + 1 + n + 1 + m));
                        }
                    }
                }
            }
        }
    }
    Some((v, skip + first_len))
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbers_as_drawings_write_them() {
        let n = |s: &str| number_at(s).map(|(v, len)| (v, len));
        assert_eq!(n("12.5 THRU"), Some((12.5, 4)));
        assert_eq!(n(" .375"), Some((0.375, 5)));
        assert_eq!(n("3/8 THRU"), Some((0.375, 3)));
        assert_eq!(n("1-1/2"), Some((1.5, 5)));
        assert_eq!(n("1 1/2 DEEP"), Some((1.5, 5)));
        assert_eq!(n("25.1/24.9"), Some((25.0, 9)));
        // A thread's size and pitch, a count, a date: not fractions or limits.
        assert_eq!(n("10-24 UNC"), Some((10.0, 2)));
        assert_eq!(n("1/4-20 UNC").map(|p| p.0), Some(0.25));
        assert_eq!(n("12/3"), Some((12.0, 2)));
        assert_eq!(n("25.0/12.0"), Some((25.0, 4)));
    }

    use super::*;

    #[test]
    fn an_arc_a_hair_over_a_half_circle_reaches_its_full_width() {
        // 17 even steps put no segment end on the leftmost point; its extent must still be 35 wide.
        let shape = crate::dxf::Shape::Arc { centre: [0.0, 0.0], radius: 17.5, start: 90.0 - 1e-7, end: 270.0 };
        let e = extent_of(&segments(&shape)).unwrap();
        assert!((e[0][0] + 17.5).abs() < 1e-9, "{e:?}");
    }

    #[test]
    fn a_semicircle_bulge_ends_on_its_vertex_and_bulges_the_right_way() {
        // Bulge 1 from (0,0) to (10,0), counter-clockwise: the arc dips below the chord.
        let segs = bulge_arc([0.0, 0.0], [10.0, 0.0], 1.0);
        assert_eq!(segs.last().unwrap()[1], [10.0, 0.0]);
        let e = extent_of(&segs).unwrap();
        assert!((e[0][1] + 5.0).abs() < 1e-9, "{e:?}");
        assert!(e[1][1].abs() < 1e-9);
    }

    #[test]
    fn crossing_touching_and_apart() {
        assert_eq!(distance([[0.0, 0.0], [2.0, 2.0]], [[0.0, 2.0], [2.0, 0.0]]), 0.0);
        assert_eq!(distance([[0.0, 0.0], [1.0, 0.0]], [[1.0, 0.0], [1.0, 1.0]]), 0.0);
        assert!((distance([[0.0, 0.0], [1.0, 0.0]], [[0.0, 3.0], [1.0, 3.0]]) - 3.0).abs() < 1e-12);
    }

    #[test]
    fn a_circle_is_closed_and_the_right_size() {
        let segs = segments(&Shape::Circle { centre: [5.0, 5.0], radius: 2.0 });
        assert!((segs.first().unwrap()[0][0] - segs.last().unwrap()[1][0]).abs() < 1e-9);
        let e = extent_of(&segs).unwrap();
        assert!((width(e) - 4.0).abs() < 1e-9 && (height(e) - 4.0).abs() < 1e-9);
    }
}
