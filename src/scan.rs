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
//! one given; the drawing's scale is given when it is opened (no numbers are read from a scan
//! yet).

use std::collections::HashMap;

use crate::dxf::{Drawing, Entity, Layer, Point, ReadError, Shape, Style, Units};
use crate::pdf;

/// What the reader says about the scan, for the report.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    pub width: usize,
    pub height: usize,
    /// Dots per inch, and whether the file said so.
    pub dpi: f64,
    pub dpi_from_file: bool,
    /// How far the scan was turned, in degrees, before it was straightened.
    pub tilt: f64,
    pub scale: f64,
    pub halved: bool,
}

pub fn is_image(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
}

/// `scale` is the drawing's scale (2 for 1:2); `dpi`, the resolution when the file does not say.
pub fn read(bytes: &[u8], scale: f64, dpi: Option<f64>) -> Result<(Drawing, Read), ReadError> {
    let (mut w, mut h, mut grey, file_dpi) = decode(bytes)?;
    let mut dpi_value = file_dpi.or(dpi).unwrap_or(300.0);
    let dpi_from_file = file_dpi.is_some();
    // Halve images over 8 million pixels: lines stay several pixels wide at any usual resolution.
    let mut halved = false;
    while w * h > 8_000_000 {
        (w, h, grey) = halve(w, h, &grey);
        dpi_value /= 2.0;
        halved = true;
    }
    let ink = threshold(&grey);
    drop(grey);
    let mut skel = ink;
    thin(&mut skel, w, h);
    let chains = trace(&skel, w, h);
    drop(skel);

    // Pixels to points on the paper; image y runs down, the drawing's up.
    let pt_per_px = 72.0 / dpi_value;
    let mut out: Vec<Entity> = Vec::new();
    for chain in chains {
        if chain.points.len() < 3 {
            continue;
        }
        let pts: Vec<Point> = chain.points.iter().map(|&(x, y)| [x as f64 * pt_per_px, (h - 1 - y) as f64 * pt_per_px]).collect();
        out.extend(fit(&pts, chain.closed, pt_per_px));
    }
    let tilt = straighten(&mut out);
    square_up(&mut out, 1.5 * pt_per_px);
    join_straight(&mut out, 1.5 * pt_per_px);
    // Closed loops far smaller than lettering are letters (an O, a 0, the holes of an 8).
    let letter = 1.0 / pdf::MM_PER_PT;
    for e in out.iter_mut() {
        if matches!(e.shape, Shape::Circle { radius, .. } if radius < letter) {
            e.layer = "SCAN TEXT".into();
        }
    }

    let fuzz = 1.5 * pt_per_px;
    let (entities, scale, _, _) = pdf::assemble(out, &[], 0, fuzz, Some(scale));
    let mut layers: HashMap<String, Layer> = HashMap::new();
    for e in &entities {
        layers.entry(e.layer.clone()).or_insert(Layer { linetype: "CONTINUOUS".into(), shown: true });
    }
    Ok((Drawing { units: Units::Millimetres, layers, entities }, Read { width: w, height: h, dpi: dpi_value, dpi_from_file, tilt, scale, halved }))
}

/// Grey pixels (0 black to 255 white), with the resolution the file gives, if any.
fn decode(bytes: &[u8]) -> Result<(usize, usize, Vec<u8>, Option<f64>), ReadError> {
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

/// Zhang and Suen's thinning: peels ink from its edges until each stroke is one pixel wide.
fn thin(img: &mut [bool], w: usize, h: usize) {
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
    let mut degree: HashMap<usize, usize> = HashMap::with_capacity(pixels.len());
    for &i in &pixels {
        degree.insert(i, neighbours(i).len());
    }
    let is_node = |i: usize| degree.get(&i).is_some_and(|&d| d != 2);
    let mut used: HashMap<(usize, usize), bool> = HashMap::new();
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
fn fit_circle(pts: &[Point]) -> Option<(Point, f64, f64)> {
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
fn fit(pts: &[Point], closed: bool, px: f64) -> Vec<Entity> {
    let entity = |shape| Entity { shape, layer: "0".into(), style: Style::Solid };
    let simple = douglas_peucker(pts, 1.0 * px);
    let curved = simple.len() > 3;
    if curved || closed {
        if let Some((c, r, rms)) = fit_circle(pts) {
            if r > 2.0 * px && rms < 0.6 * px.max(r * 0.01) {
                if closed {
                    return vec![entity(Shape::Circle { centre: c, radius: r })];
                }
                // An arc: from the first point to the last, the way the middle goes.
                let ang = |p: Point| (p[1] - c[1]).atan2(p[0] - c[0]).to_degrees();
                let (a0, am, a1) = (ang(pts[0]), ang(pts[pts.len() / 2]), ang(pts[pts.len() - 1]));
                let ccw = (am - a0).rem_euclid(360.0) < (a1 - a0).rem_euclid(360.0);
                let (start, end) = if ccw { (a0, a1) } else { (a1, a0) };
                let sweep = (end - start).rem_euclid(360.0);
                if sweep > 15.0 && sweep < 345.0 {
                    return vec![entity(Shape::Arc { centre: c, radius: r, start: start.rem_euclid(360.0), end: end.rem_euclid(360.0) })];
                }
            }
        }
    }
    let mut out = Vec::new();
    let mut line_pts = simple;
    if closed && line_pts.first() != line_pts.last() {
        line_pts.push(line_pts[0]);
    }
    for w in line_pts.windows(2) {
        if dist(w[0], w[1]) > 0.5 * px {
            out.push(entity(Shape::Line { a: w[0], b: w[1] }));
        }
    }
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
fn straighten(entities: &mut [Entity]) -> f64 {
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
            other => other,
        };
    }
    tilt
}

/// Lines within a degree of level or upright are made so, and the ends of lines that meet (within
/// `tol`) are joined at one point, so outlines close and corners are square.
fn square_up(entities: &mut [Entity], tol: f64) {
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
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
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
    let mut pos: HashMap<usize, (Point, usize)> = HashMap::new();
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
        let mut sums: HashMap<usize, (f64, usize)> = HashMap::new();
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

/// Rejoins straight lines that thinning broke where others cross or meet them: two lines with an
/// end in common (within `tol`) and running on in the same direction become one. A dimension's
/// tick, crossed by its dimension line, is one tick again; a line crossed by another is one line.
fn join_straight(entities: &mut Vec<Entity>, tol: f64) {
    loop {
        let lines: Vec<(usize, Point, Point)> = entities
            .iter()
            .enumerate()
            .filter_map(|(i, e)| match e.shape {
                Shape::Line { a, b } if e.layer == "0" => Some((i, a, b)),
                _ => None,
            })
            .collect();
        let mut by_end: HashMap<(i64, i64), Vec<(usize, Point, Point)>> = HashMap::new();
        let cell = (tol * 2.0).max(1e-9);
        for &(i, a, b) in &lines {
            by_end.entry(((a[0] / cell).round() as i64, (a[1] / cell).round() as i64)).or_default().push((i, a, b));
            by_end.entry(((b[0] / cell).round() as i64, (b[1] / cell).round() as i64)).or_default().push((i, b, a));
        }
        // Each meeting point: pair the lines leaving it in opposite directions, best pair first.
        let mut merge: Option<(usize, usize, Point, Point)> = None;
        'outer: for group in by_end.values() {
            for (x, &(i, at_i, far_i)) in group.iter().enumerate() {
                for &(j, at_j, far_j) in &group[x + 1..] {
                    if i == j || dist(at_i, at_j) > tol {
                        continue;
                    }
                    let (u, v) = ([far_i[0] - at_i[0], far_i[1] - at_i[1]], [far_j[0] - at_j[0], far_j[1] - at_j[1]]);
                    let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
                    if lu < 1e-9 || lv < 1e-9 {
                        continue;
                    }
                    // Opposite directions, within 3 degrees.
                    let cos = (u[0] * v[0] + u[1] * v[1]) / (lu * lv);
                    if cos < -(3.0f64.to_radians().cos()) {
                        merge = Some((i, j, far_i, far_j));
                        break 'outer;
                    }
                }
            }
        }
        let Some((i, j, a, b)) = merge else { break };
        entities[i].shape = Shape::Line { a, b };
        entities.remove(j);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // A plus sign broken at its middle into four arms, and an L whose corner is not a crossing.
        let mut es = vec![l([0.0, 5.0], [5.0, 5.0]), l([5.0, 5.0], [10.0, 5.0]), l([5.0, 0.0], [5.0, 5.0]), l([5.0, 5.0], [5.0, 10.0]), l([20.0, 0.0], [30.0, 0.0]), l([20.0, 0.0], [20.0, 10.0])];
        join_straight(&mut es, 0.1);
        assert_eq!(es.len(), 4);
        let lens: Vec<f64> = es.iter().map(|e| match e.shape { Shape::Line { a, b } => dist(a, b), _ => 0.0 }).collect();
        assert_eq!(lens.iter().filter(|l| (**l - 10.0).abs() < 1e-9).count(), 4);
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
        let bytes = std::fs::read(format!("{}/tests/drawings/scan/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let scale = if name.contains("block-with-pocket") { 2.0 } else { 1.0 };
        let (d, _) = super::read(&bytes, scale, None).unwrap();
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
