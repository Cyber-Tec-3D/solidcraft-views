//! A drawing photographed at an angle, flattened: the page is a four-sided shape in the photo,
//! not a rectangle, its lines that should be parallel not so and its sizes varying across it.
//! The paper is found against what it lies on, its four edges fitted as straight lines, and
//! their corners mapped back to a rectangle (a homography); the page is then read as a scan.
//!
//! 1. On a copy at most 800 pixels across, the paper is all that is not reached from the photo's
//!    edge through what is darker than it (Otsu's split of the greys): what it lies on. It must
//!    be inside the photo on every side: a scan, whose paper runs off the edges, is left as it is.
//! 2. Its corners: the area's furthest points each way along the diagonals. Its edges: the
//!    area's boundary pixels between each two corners (away from the corners), fitted as a line
//!    each; the corners are where the lines meet, in the full photo.
//! 3. The page's shape: from the corners and a camera with square pixels looking through the
//!    photo's middle (Zhang and He's whiteboard method), the page's width over its height; a
//!    standard page's (A4, Letter and so on) when within 4% of one. With too little perspective
//!    to say, the mean lengths of its sides.
//! 4. The page, as wide in pixels as its longer edge in the photo, sampled from the photo.

use crate::photo::{apply, bilinear, homography};

type Point = [f64; 2];

/// What was done: the page's corners in the photo (top left, top right, bottom right, bottom
/// left) and its width over its height.
#[derive(Debug, Clone, PartialEq)]
pub struct Flattened {
    pub corners: [Point; 4],
    pub aspect: f64,
    /// The standard page it is the shape of, if one.
    pub page: Option<&'static str>,
}

/// Width over height of the standard pages, upright.
const PAGES: [(&str, f64); 3] = [("ISO A-series (A4, A3)", std::f64::consts::FRAC_1_SQRT_2), ("Letter", 8.5 / 11.0), ("Tabloid", 11.0 / 17.0)];

/// The page flattened out of a photo of it taken at an angle: its width, height and greys, and
/// what was done. None when the photo is not of a page lying inside it (a scan), or the page is
/// already square on to the camera.
pub fn flatten(grey: &[u8], w: usize, h: usize) -> Option<(usize, usize, Vec<u8>, Flattened)> {
    // 1. The paper, on a small copy.
    let step = (w.max(h) as f64 / 800.0).ceil().max(1.0) as usize;
    let (sw, sh) = (w / step, h / step);
    if sw < 40 || sh < 40 {
        return None;
    }
    let small: Vec<u8> = (0..sw * sh)
        .map(|i| {
            let (x, y) = (i % sw * step, i / sw * step);
            let mut sum = 0u32;
            for dy in 0..step {
                for dx in 0..step {
                    sum += grey[(y + dy) * w + x + dx] as u32;
                }
            }
            (sum / (step * step) as u32) as u8
        })
        .collect();
    let level = otsu(&small);
    let bright: Vec<bool> = small.iter().map(|&g| g > level).collect();
    // Inside the photo: no paper on the photo's edge (beyond a few stray pixels).
    let border: Vec<usize> = (0..sw).flat_map(|x| [x, (sh - 1) * sw + x]).chain((0..sh).flat_map(|y| [y * sw, y * sw + sw - 1])).collect();
    if border.iter().filter(|&&i| bright[i]).count() > (sw + sh) / 50 {
        return None;
    }
    // What the paper lies on: reached from the photo's edge without crossing the paper. The
    // rest is the paper, the drawing's lines on it and all.
    let mut outside = vec![false; sw * sh];
    let mut stack: Vec<usize> = border.into_iter().filter(|&i| !bright[i]).collect();
    while let Some(i) = stack.pop() {
        if outside[i] || bright[i] {
            continue;
        }
        outside[i] = true;
        let (x, y) = (i % sw, i / sw);
        if x > 0 {
            stack.push(i - 1);
        }
        if x + 1 < sw {
            stack.push(i + 1);
        }
        if y > 0 {
            stack.push(i - sw);
        }
        if y + 1 < sh {
            stack.push(i + sw);
        }
    }
    if outside.iter().filter(|o| !**o).count() < sw * sh / 5 {
        return None;
    }
    let paper = |x: usize, y: usize| !outside[y * sw + x];

    // 2. Its corners, roughly: furthest along each diagonal.
    let mut far = [(f64::MIN, [0.0; 2]); 4];
    for y in 0..sh {
        for x in 0..sw {
            if !paper(x, y) {
                continue;
            }
            let (xf, yf) = (x as f64, y as f64);
            for (k, v) in [-xf - yf, xf - yf, xf + yf, -xf + yf].into_iter().enumerate() {
                if v > far[k].0 {
                    far[k] = (v, [xf, yf]);
                }
            }
        }
    }
    let rough: [Point; 4] = [far[0].1, far[1].1, far[2].1, far[3].1];
    // The boundary: paper pixels beside the outside.
    let mut boundary: Vec<Point> = Vec::new();
    for y in 0..sh {
        for x in 0..sw {
            if paper(x, y) && (x == 0 || y == 0 || x + 1 == sw || y + 1 == sh || !paper(x - 1, y) || !paper(x + 1, y) || !paper(x, y - 1) || !paper(x, y + 1)) {
                boundary.push([x as f64, y as f64]);
            }
        }
    }
    // Each edge a line fitted to the boundary between its corners, away from them.
    let mut lines = Vec::new();
    for k in 0..4 {
        let (a, b) = (rough[k], rough[(k + 1) % 4]);
        let len = dist(a, b);
        if len < 10.0 {
            return None;
        }
        let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let pts: Vec<Point> = boundary
            .iter()
            .copied()
            .filter(|p| {
                let along = (p[0] - a[0]) * u[0] + (p[1] - a[1]) * u[1];
                let off = ((p[0] - a[0]) * u[1] - (p[1] - a[1]) * u[0]).abs();
                along > 0.1 * len && along < 0.9 * len && off < 0.03 * len + 2.0
            })
            .collect();
        lines.push(fit_line(&pts)?);
    }
    let scale = step as f64;
    let mut corners = [[0.0; 2]; 4];
    for k in 0..4 {
        let p = meet(lines[(k + 3) % 4], lines[k])?;
        // Pixel centres: a small pixel's middle is `step` full ones across.
        corners[k] = [(p[0] + 0.5) * scale, (p[1] + 0.5) * scale];
    }
    let side = |k: usize| dist(corners[k], corners[(k + 1) % 4]);
    let (top, right, bottom, left) = (side(0), side(1), side(2), side(3));
    // Square on already: opposite sides the same length and the corners square.
    let square = (top / bottom - 1.0).abs() < 0.005 && (left / right - 1.0).abs() < 0.005 && {
        let v = |a: Point, b: Point| [b[0] - a[0], b[1] - a[1]];
        let (t, l) = (v(corners[0], corners[1]), v(corners[0], corners[3]));
        ((t[0] * l[0] + t[1] * l[1]) / (top * left)).abs() < 0.005
    };
    if square {
        return None;
    }

    // 3. Its shape.
    let measured = aspect(&corners, [w as f64 / 2.0, h as f64 / 2.0]).unwrap_or((top + bottom) / (left + right));
    let upright = measured < 1.0;
    let (mut ratio, mut page) = (measured, None);
    for (name, a) in PAGES {
        let a = if upright { a } else { 1.0 / a };
        if (measured / a - 1.0).abs() < 0.04 {
            ratio = a;
            page = Some(name);
            break;
        }
    }

    // 4. The page, sampled.
    let ow = top.max(bottom).max(ratio * left.max(right)).round() as usize;
    let mut ow = ow.max(1);
    let mut oh = (ow as f64 / ratio).round().max(1.0) as usize;
    // At most 24 million pixels (the reader halves it again from 8 million).
    while ow * oh > 24_000_000 {
        ow /= 2;
        oh /= 2;
    }
    let rect = [[0.0, 0.0], [ow as f64, 0.0], [ow as f64, oh as f64], [0.0, oh as f64]];
    let hm = homography(&rect, &corners)?;
    let mut out = vec![255u8; ow * oh];
    for y in 0..oh {
        for x in 0..ow {
            let p = apply(&hm, [x as f64 + 0.5, y as f64 + 0.5]);
            let g = bilinear(grey, w, h, p[0], p[1]);
            if g.is_finite() {
                out[y * ow + x] = g.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Some((ow, oh, out, Flattened { corners, aspect: ratio, page }))
}

fn dist(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Otsu's split of 8-bit greys.
fn otsu(grey: &[u8]) -> u8 {
    let mut hist = [0f64; 256];
    for &g in grey {
        hist[g as usize] += 1.0;
    }
    let total = grey.len() as f64;
    let sum: f64 = hist.iter().enumerate().map(|(i, &c)| i as f64 * c).sum();
    let (mut w0, mut s0, mut best, mut at) = (0.0, 0.0, -1.0, 128u8);
    for (t, &c) in hist.iter().enumerate() {
        w0 += c;
        s0 += t as f64 * c;
        let w1 = total - w0;
        if w0 == 0.0 || w1 == 0.0 {
            continue;
        }
        let (m0, m1) = (s0 / w0, (sum - s0) / w1);
        let between = w0 * w1 * (m0 - m1) * (m0 - m1);
        if between > best {
            best = between;
            at = t as u8;
        }
    }
    at
}

/// A line fitted to points (total least squares): a point on it and its direction.
fn fit_line(pts: &[Point]) -> Option<(Point, Point)> {
    if pts.len() < 5 {
        return None;
    }
    let n = pts.len() as f64;
    let c = [pts.iter().map(|p| p[0]).sum::<f64>() / n, pts.iter().map(|p| p[1]).sum::<f64>() / n];
    let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
    for p in pts {
        let (dx, dy) = (p[0] - c[0], p[1] - c[1]);
        sxx += dx * dx;
        sxy += dx * dy;
        syy += dy * dy;
    }
    let angle = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    Some((c, [angle.cos(), angle.sin()]))
}

/// Where two lines meet.
fn meet(a: (Point, Point), b: (Point, Point)) -> Option<Point> {
    let ((p, u), (q, v)) = (a, b);
    let den = u[0] * v[1] - u[1] * v[0];
    if den.abs() < 1e-9 {
        return None;
    }
    let t = ((q[0] - p[0]) * v[1] - (q[1] - p[1]) * v[0]) / den;
    Some([p[0] + u[0] * t, p[1] + u[1] * t])
}

/// A rectangle's width over its height from its corners in a photo (top left, top right,
/// bottom right, bottom left), the camera's principal point `c` and pixels square (Zhang and
/// He, "Whiteboard scanning and image enhancement", 2007). None when there is too little
/// perspective to say the focal length.
fn aspect(corners: &[Point; 4], c: Point) -> Option<f64> {
    // Their m1..m4: top left, top right, bottom left, bottom right; homogeneous, about c.
    let m = |p: Point| [p[0] - c[0], p[1] - c[1], 1.0];
    let (m1, m2, m3, m4) = (m(corners[0]), m(corners[1]), m(corners[3]), m(corners[2]));
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let k2 = dot(cross(m1, m4), m3) / dot(cross(m2, m4), m3);
    let k3 = dot(cross(m1, m4), m2) / dot(cross(m3, m4), m2);
    let n2 = [k2 * m2[0] - m1[0], k2 * m2[1] - m1[1], k2 * m2[2] - m1[2]];
    let n3 = [k3 * m3[0] - m1[0], k3 * m3[1] - m1[1], k3 * m3[2] - m1[2]];
    if (n2[2] * n3[2]).abs() < 1e-6 {
        return None;
    }
    let f2 = -(n2[0] * n3[0] + n2[1] * n3[1]) / (n2[2] * n3[2]);
    let diag = (2.0 * c[0]).hypot(2.0 * c[1]);
    if !(f2 > 0.0) || f2.sqrt() < 0.3 * diag || f2.sqrt() > 5.0 * diag {
        return None;
    }
    let q = |n: [f64; 3]| (n[0] * n[0] + n[1] * n[1]) / f2 + n[2] * n[2];
    Some((q(n2) / q(n3)).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page (white, a black frame inside its margin) photographed in perspective onto a grey
    /// desk: the camera's view of the plane through a known homography.
    fn photo(page: (usize, usize), corners: [Point; 4], size: (usize, usize)) -> Vec<u8> {
        let (pw, ph) = page;
        let rect = [[0.0, 0.0], [pw as f64, 0.0], [pw as f64, ph as f64], [0.0, ph as f64]];
        let to_page = homography(&corners, &rect).unwrap();
        let (w, h) = size;
        let mut out = vec![80u8; w * h];
        for y in 0..h {
            for x in 0..w {
                let p = apply(&to_page, [x as f64 + 0.5, y as f64 + 0.5]);
                if p[0] >= 0.0 && p[1] >= 0.0 && p[0] < pw as f64 && p[1] < ph as f64 {
                    let m = 0.08 * pw as f64;
                    let on_frame = |v: f64, lo: f64, hi: f64| (v - lo).abs() < 3.0 || (v - hi).abs() < 3.0;
                    let inside = |v: f64, lo: f64, hi: f64| v > lo - 3.0 && v < hi + 3.0;
                    let frame = (on_frame(p[0], m, pw as f64 - m) && inside(p[1], m, ph as f64 - m)) || (on_frame(p[1], m, ph as f64 - m) && inside(p[0], m, pw as f64 - m));
                    out[y * w + x] = if frame { 10 } else { 245 };
                }
            }
        }
        out
    }

    /// Where a camera sees a page's corners (top left, top right, bottom right, bottom left): the
    /// page centred on the line of sight 2.2 focal lengths away, tipped `tip` degrees about its
    /// level middle line and turned `turn` about its upright one.
    fn camera_view(page: (f64, f64), tip: f64, turn: f64, f: f64, c: Point) -> [Point; 4] {
        let (a, b) = (tip.to_radians(), turn.to_radians());
        let (pw, ph) = page;
        [[-pw / 2.0, -ph / 2.0], [pw / 2.0, -ph / 2.0], [pw / 2.0, ph / 2.0], [-pw / 2.0, ph / 2.0]].map(|[x, y]| {
            // Turned about the upright axis, then tipped about the level one.
            let (x1, z1) = (x * b.cos(), -x * b.sin());
            let (y2, z2) = (y * a.cos() - z1 * a.sin(), y * a.sin() + z1 * a.cos());
            let z = z2 + 1.3 * f;
            [c[0] + f * x1 / z, c[1] + f * y2 / z]
        })
    }

    #[test]
    fn a_page_photographed_at_an_angle_is_flattened_to_its_shape() {
        // An A4 page, landscape, photographed from in front and to the left: a camera with a
        // 1500 pixel focal length looking through the photo's middle, the page tipped 25
        // degrees back and turned 15 degrees, its far side shorter.
        let corners = camera_view((1414.0, 1000.0), 25.0, 15.0, 1500.0, [900.0, 600.0]);
        let grey = photo((1414, 1000), corners, (1800, 1200));
        let (ow, oh, out, done) = flatten(&grey, 1800, 1200).unwrap();
        assert_eq!(done.page, Some("ISO A-series (A4, A3)"));
        assert!((ow as f64 / oh as f64 - std::f64::consts::SQRT_2).abs() < 0.01, "{ow} x {oh}");
        for (got, want) in done.corners.iter().zip(&corners) {
            assert!(dist(*got, *want) < 4.0, "{got:?} {want:?}");
        }
        // The frame comes out square: its left side upright at the margin, top to bottom.
        let col = (0.08 * ow as f64).round() as usize;
        let dark = |x: usize, y: usize| (x.saturating_sub(4)..x + 5).any(|xx| out[y * ow + xx] < 128);
        assert!((oh / 5..oh * 4 / 5).step_by(10).all(|y| dark(col, y)));
    }

    #[test]
    fn a_scan_is_left_alone() {
        // The paper runs off every side.
        let grey = vec![250u8; 600 * 400];
        assert!(flatten(&grey, 600, 400).is_none());
        // A page square on, the desk round it: nothing to flatten.
        let corners = [[100.0, 100.0], [1514.0, 100.0], [1514.0, 1100.0], [100.0, 1100.0]];
        let grey = photo((1414, 1000), corners, (1700, 1200));
        assert!(flatten(&grey, 1700, 1200).is_none());
    }
}
