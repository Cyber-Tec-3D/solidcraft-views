//! Reads a vector PDF drawing into the same `Drawing` a DXF gives, so the views, holes, pockets
//! and design are found the same way.
//!
//! One page's content is run (the one picked, else the one with the most drawing on it): each stroked path becomes lines, arcs and circles (PDF draws
//! circles and arcs as Bézier curves; those that follow a circle become arcs and circles again),
//! its dash pattern says hidden or centre line, and the optional-content layer it is in (as CAD
//! programs export layers) becomes its layer. Text comes out as text, decoded through each font's
//! ToUnicode map. Filled shapes (arrowheads, hatching) are counted, not drawn.
//!
//! Sizes: PDF measures in points (1/72 inch). A "SCALE 1:2" note on the drawing gives the scale;
//! without one it is read as drawn full size, and the report says so.

mod lettering;
mod objects;

use crate::map::HashMap;

use crate::dxf::{Drawing, Entity, Layer, Point, ReadError, Shape, Style, Units};
use objects::{Dict, File, Lexer, Obj};

/// Millimetres in a point.
pub(crate) const MM_PER_PT: f64 = 25.4 / 72.0;
/// Millimetres in an inch.
const INCH: f64 = 25.4;

/// Where the scale came from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScaleSource {
    /// Given when the drawing was opened.
    Given,
    /// The dimensions' numbers against the lengths they sit by.
    Dimensions,
    /// A "SCALE 1:2" note.
    Note,
    /// Nothing: read as full size.
    Assumed,
}

/// What the reader says about the drawing, for the report.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    /// The scale the drawing is drawn at (2 for 1:2), and where that came from.
    pub scale: f64,
    /// Its dimensions are in inches (they agree on a usual scale only as inches, or are far
    /// smaller than millimetres would be): their numbers are turned into millimetres.
    pub inches: bool,
    pub source: ScaleSource,
    /// A scale note the dimensions do not agree with.
    pub note_disagrees: Option<f64>,
    pub pages: usize,
    /// The page read (from 1), and how it was chosen.
    pub page: usize,
    pub page_source: PageSource,
}

/// How the page read was chosen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PageSource {
    /// The file has one page.
    Only,
    /// Picked in the import form.
    Given,
    /// The one with the most drawing on it.
    Most,
}

pub fn is_pdf(bytes: &[u8]) -> bool {
    bytes.len() > 5 && bytes[..bytes.len().min(1024)].windows(5).any(|w| w == b"%PDF-")
}

/// Reads page `pick` (from 1), or, when none is given, the page with the most drawing on it
/// (stroked lines and curves): a cover sheet or a page of notes before the views is passed over.
pub fn read(bytes: &[u8], pick: Option<usize>) -> Result<(Drawing, Read), ReadError> {
    let file = File::read(bytes);
    let pages = file.pages();
    if pages.is_empty() {
        return Err(ReadError::Malformed("it has no pages".into()));
    }
    if file.objects.values().any(|o| o.dict().and_then(|d| d.get("Filter")).is_some_and(|f| f.name() == Some("Standard"))) {
        return Err(ReadError::Malformed("it is encrypted; save it without a password and try again".into()));
    }
    let (index, chosen) = match pick {
        Some(n) if n >= 1 && n <= pages.len() => (n - 1, PageSource::Given),
        Some(n) => {
            let have = if pages.len() == 1 { "1 page".to_string() } else { format!("{} pages", pages.len()) };
            return Err(ReadError::Malformed(format!("there is no page {n}: it has {have}")));
        }
        None if pages.len() == 1 => (0, PageSource::Only),
        None => {
            let drawn = |page: &Dict| {
                let resources = file.key(page, "Resources").and_then(Obj::dict).cloned().unwrap_or_default();
                let mut run = Run { file: &file, out: Vec::new(), fills: 0, arrows: Vec::new(), fonts: HashMap::default() };
                run.content(&contents(&file, page), &resources, Gfx { ctm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], dash: Vec::new(), width: 1.0 }, 0);
                run.out.iter().filter(|e| !matches!(e.shape, Shape::Text { .. })).count()
            };
            let counts: Vec<usize> = pages.iter().map(drawn).collect();
            // The first of the pages with the most.
            let most = counts.iter().copied().max().unwrap_or(0);
            (counts.iter().position(|&c| c == most).unwrap_or(0), PageSource::Most)
        }
    };
    let page = &pages[index];
    let media = file
        .key(page, "CropBox")
        .or_else(|| file.key(page, "MediaBox"))
        .and_then(Obj::array)
        .map(|a| a.iter().map(|v| file.get(v).num().unwrap_or(0.0)).collect::<Vec<_>>())
        .filter(|a| a.len() == 4)
        .unwrap_or(vec![0.0, 0.0, 612.0, 792.0]);
    let (w, h) = (media[2] - media[0], media[3] - media[1]);
    // Turn the page upright as a viewer shows it.
    let rotate = (file.key(page, "Rotate").and_then(Obj::num).unwrap_or(0.0) as i64).rem_euclid(360);
    let base = match rotate {
        90 => [0.0, -1.0, 1.0, 0.0, -media[1], w + media[0]],
        180 => [-1.0, 0.0, 0.0, -1.0, w + media[0], h + media[1]],
        270 => [0.0, 1.0, -1.0, 0.0, h + media[1], -media[0]],
        _ => [1.0, 0.0, 0.0, 1.0, -media[0], -media[1]],
    };
    let resources = file.key(page, "Resources").and_then(Obj::dict).cloned().unwrap_or_default();
    let content = contents(&file, page);

    let mut run = Run { file: &file, out: Vec::new(), fills: 0, arrows: Vec::new(), fonts: HashMap::default() };
    let state = Gfx { ctm: base, dash: Vec::new(), width: 1.0 };
    run.content(&content, &resources, state, 0);
    // Hatching drawn as lines (as most programs print it): set aside from the outlines, and read
    // as hatching where a view is a section.
    let mut out = run.out;
    // Numbers drawn as strokes (a stroke font, no text in the file): read as a scan's are.
    lettering::read(&mut out);
    // Curves printed as runs of short lines (as LibreCAD prints circles): the arcs and circles
    // they follow, as a DXF's are.
    crate::dxf::arcs_from_short_lines(&mut out);
    rough_circles(&mut out);
    crate::scan::set_aside_hatching(&mut out, 0.05, 2.5 / MM_PER_PT);
    let (entities, scale, source, disagree, inches) = assemble(out, &run.arrows, run.fills, 0.0, None, None);
    let mut layers: HashMap<String, Layer> = HashMap::default();
    for e in &entities {
        layers.entry(e.layer.clone()).or_insert(Layer { linetype: "CONTINUOUS".into(), shown: true });
    }
    Ok((Drawing { units: Units::Millimetres, precision: 0.0, layers, entities, printed: Some(1.0 / scale) }, Read { scale, inches, source, note_disagrees: disagree, pages: pages.len(), page: index + 1, page_source: chosen }))
}

/// A path that is an arrowhead: one closed triangle (three corners), longer than it is wide,
/// under 10 mm long on the paper. Its box.
fn arrowhead(path: &[Vec<Seg>]) -> Option<[Point; 2]> {
    let [sub] = path else { return None };
    let mut corners: Vec<Point> = Vec::new();
    for s in sub {
        let Seg::Line(a, b) = *s else { return None };
        for p in [a, b] {
            if !corners.iter().any(|q| dist(*q, p) < 1e-6) {
                corners.push(p);
            }
        }
    }
    if corners.len() != 3 {
        return None;
    }
    let b = corners.iter().fold([corners[0], corners[0]], |b, p| [[b[0][0].min(p[0]), b[0][1].min(p[1])], [b[1][0].max(p[0]), b[1][1].max(p[1])]]);
    // Its length: the longest side; its width: twice the triangle's area over that.
    let sides = [dist(corners[0], corners[1]), dist(corners[1], corners[2]), dist(corners[2], corners[0])];
    let long = sides.iter().copied().fold(0.0, f64::max);
    let area = ((corners[1][0] - corners[0][0]) * (corners[2][1] - corners[0][1]) - (corners[2][0] - corners[0][0]) * (corners[1][1] - corners[0][1])).abs() / 2.0;
    let wide = 2.0 * area / long.max(1e-9);
    (long < 10.0 / MM_PER_PT && long > 1.5 * wide && wide > 0.0).then_some(b)
}

/// Curves printed as runs of short lines whose points are rounded to a coarse grid (as LibreCAD
/// prints them, in steps of 0.02 mm): a staircase that no three points of lies on one circle, so
/// they are not found as arcs. A run of short lines (each point joining two of them) whose
/// points all lie within 0.05 mm (on the paper) of the circle that fits them best, turning one
/// way about its centre, is that circle (16 lines or more, closed, going round once) or that arc
/// (6 lines or more, turning 20° or more). The lines an arc's ends met are moved to its ends.
fn rough_circles(out: &mut Vec<Entity>) {
    use std::f64::consts::PI;
    let near = 0.05 / MM_PER_PT;
    let short = 2.0 / MM_PER_PT;
    let key = |p: Point| ((p[0] * 1000.0).round() as i64, (p[1] * 1000.0).round() as i64);
    let is_short = |e: &Entity| matches!(e.shape, Shape::Line { a, b } if dist(a, b) < short && dist(a, b) > 0.0);
    let lines: Vec<usize> = (0..out.len()).filter(|&i| is_short(&out[i])).collect();
    let mut at: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    for &i in &lines {
        if let Shape::Line { a, b } = out[i].shape {
            at.entry(key(a)).or_default().push(i);
            at.entry(key(b)).or_default().push(i);
        }
    }
    let ends = |i: usize| match out[i].shape {
        Shape::Line { a, b } => (a, b),
        _ => unreachable!(),
    };
    // Every other line's ends, on a grid, for an arc to end where the lines it joins do.
    let cell = 1.0 / MM_PER_PT;
    let mut line_ends: HashMap<(i64, i64), Vec<(usize, Point)>> = HashMap::default();
    for (i, e) in out.iter().enumerate() {
        if let Shape::Line { a, b } = e.shape {
            for p in [a, b] {
                line_ends.entry(((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64)).or_default().push((i, p));
            }
        }
    }
    let mut used = vec![false; out.len()];
    // Each found: the lines it replaces, the shape, and (for an arc) its ends as they were and
    // as they are on the arc.
    let mut found: Vec<(Vec<usize>, Shape, String, Style, Vec<(Point, Point)>)> = Vec::new();
    for &start in &lines {
        if used[start] {
            continue;
        }
        used[start] = true;
        // Follow the run each way while every point joins exactly two lines.
        let (a0, b0) = ends(start);
        let mut pts = std::collections::VecDeque::from([a0, b0]);
        let mut run = vec![start];
        let mut closed = false;
        for forward in [true, false] {
            let (mut cur, mut p) = (start, if forward { b0 } else { a0 });
            loop {
                let Some(next) = at.get(&key(p)).filter(|v| v.len() == 2).map(|v| if v[0] == cur { v[1] } else { v[0] }) else { break };
                if next == start {
                    closed = true;
                    break;
                }
                if used[next] || run.len() > 100_000 || out[next].layer != out[start].layer || out[next].style != out[start].style {
                    break;
                }
                used[next] = true;
                let (a, b) = ends(next);
                p = if key(a) == key(p) { b } else { a };
                run.push(next);
                if forward {
                    pts.push_back(p);
                } else {
                    pts.push_front(p);
                }
                cur = next;
            }
            if closed {
                break;
            }
        }
        let mut pts: Vec<Point> = pts.into();
        if closed {
            pts.pop();
        }
        if run.len() < if closed { 16 } else { 6 } {
            continue;
        }
        // The circle that fits best (least squares on x² + y² + Dx + Ey + F = 0), about the
        // points' middle for accuracy.
        let n = pts.len() as f64;
        let m = [pts.iter().map(|p| p[0]).sum::<f64>() / n, pts.iter().map(|p| p[1]).sum::<f64>() / n];
        let (mut suu, mut svv, mut suv, mut suuu, mut svvv, mut suvv, mut svuu) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        for q in &pts {
            let (u, v) = (q[0] - m[0], q[1] - m[1]);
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
            continue;
        }
        let (bu, bv) = (0.5 * (suuu + suvv), 0.5 * (svvv + svuu));
        let uc = (bu * svv - bv * suv) / det;
        let vc = (suu * bv - suv * bu) / det;
        let centre = [m[0] + uc, m[1] + vc];
        let r = (uc * uc + vc * vc + (suu + svv) / n).sqrt();
        if r < 0.5 / MM_PER_PT || pts.iter().any(|&q| (dist(q, centre) - r).abs() > near) {
            continue;
        }
        // It turns one way about the centre (never back by more than a grid step's worth).
        let angle = |q: Point| (q[1] - centre[1]).atan2(q[0] - centre[0]);
        let steps = if closed { pts.len() } else { pts.len() - 1 };
        let mut turned = 0.0;
        let (mut ahead, mut back) = (0.0f64, 0.0f64);
        for k in 0..steps {
            let d = angle(pts[(k + 1) % pts.len()]) - angle(pts[k]);
            let d = (d + PI).rem_euclid(2.0 * PI) - PI;
            turned += d;
            ahead = ahead.max(d);
            back = back.min(d);
        }
        let wobble = 2.0 * near / r;
        if ahead > wobble && back < -wobble {
            continue;
        }
        let (layer, style) = (out[start].layer.clone(), out[start].style.clone());
        if closed {
            if (turned.abs() - 2.0 * PI).abs() <= 0.1 {
                found.push((run, Shape::Circle { centre, radius: r }, layer, style, Vec::new()));
            }
            continue;
        }
        if turned.abs() < 20f64.to_radians() || turned.abs() > 2.0 * PI - 0.1 {
            continue;
        }
        let (first, last) = (pts[0], pts[pts.len() - 1]);
        // Where the lines it joins end exactly (they are drawn true; only the curve is on the
        // grid), the arc runs through their ends: the circle of the fitted radius through both,
        // its centre on the fitted centre's side. Else its ends are on the fitted circle.
        let exact = |q: Point| -> Option<Point> {
            let (cx, cy) = (((q[0] / cell).floor()) as i64, ((q[1] / cell).floor()) as i64);
            (cx - 1..=cx + 1)
                .flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y)))
                .filter_map(|c| line_ends.get(&c))
                .flatten()
                .filter(|&&(i, _)| !run.contains(&i))
                .map(|&(_, p)| p)
                .filter(|&p| dist(p, q) <= near)
                .min_by(|a, b| dist(*a, q).total_cmp(&dist(*b, q)))
        };
        let (centre, r, ends_now) = match (exact(first), exact(last)) {
            (Some(p), Some(q)) if dist(p, q) > 1e-9 && dist(p, q) < 2.0 * r => {
                let mid = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
                let half = dist(p, q) / 2.0;
                let h = (r * r - half * half).max(0.0).sqrt();
                let nrm = [-(q[1] - p[1]) / (2.0 * half), (q[0] - p[0]) / (2.0 * half)];
                let c1 = [mid[0] + nrm[0] * h, mid[1] + nrm[1] * h];
                let c2 = [mid[0] - nrm[0] * h, mid[1] - nrm[1] * h];
                let c = if dist(c1, centre) <= dist(c2, centre) { c1 } else { c2 };
                (c, r, [p, q])
            }
            _ => {
                let on = |q: Point| {
                    let a = (q[1] - centre[1]).atan2(q[0] - centre[0]);
                    [centre[0] + r * a.cos(), centre[1] + r * a.sin()]
                };
                (centre, r, [on(first), on(last)])
            }
        };
        let angle = |q: Point| (q[1] - centre[1]).atan2(q[0] - centre[0]);
        let (from, to) = if turned > 0.0 { (ends_now[0], ends_now[1]) } else { (ends_now[1], ends_now[0]) };
        let shape = Shape::Arc { centre, radius: r, start: angle(from).to_degrees().rem_euclid(360.0), end: angle(to).to_degrees().rem_euclid(360.0) };
        found.push((run, shape, layer, style, vec![(first, ends_now[0]), (last, ends_now[1])]));
    }
    if found.is_empty() {
        return;
    }
    let mut gone = vec![false; out.len()];
    for (run, ..) in &found {
        for &i in run {
            gone[i] = true;
        }
    }
    // The other lines that met an arc's ends (to a grid step) end where it does.
    let moves: Vec<(Point, Point)> = found.iter().flat_map(|f| f.4.iter().copied()).collect();
    if !moves.is_empty() {
        let ck = |p: Point| ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
        let mut by_cell: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
        for (k, (from, _)) in moves.iter().enumerate() {
            by_cell.entry(ck(*from)).or_default().push(k);
        }
        for (i, e) in out.iter_mut().enumerate() {
            if gone[i] {
                continue;
            }
            if let Shape::Line { a, b } = &mut e.shape {
                for p in [a, b] {
                    let (cx, cy) = ck(*p);
                    let hit = (cx - 1..=cx + 1).flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y))).filter_map(|c| by_cell.get(&c)).flatten().find(|&&k| dist(moves[k].0, *p) <= near);
                    if let Some(&k) = hit {
                        *p = moves[k].1;
                    }
                }
            }
        }
    }
    let mut k = 0;
    out.retain(|_| {
        k += 1;
        !gone[k - 1]
    });
    for (_, shape, layer, style, _) in found {
        out.push(Entity { shape, layer, style });
    }
}

/// From a page's entities, in points on the paper, to the drawing's, in millimetres at full size:
/// dimension graphics marked and dimensions rebuilt, the scale found (or `given`), sizes scaled,
/// dashes joined and centre lines found. Last: whether the dimensions are in inches (their
/// numbers are then turned into millimetres, and the scale is millimetres to the paper's). `fuzz` is how far apart, in points, things that meet
/// may be drawn: 0 for a PDF's exact geometry, about a pixel and a half for a scan's.
pub(crate) fn assemble(mut out: Vec<Entity>, arrows: &[[Point; 2]], fills: usize, fuzz: f64, given: Option<f64>, dash_layer: Option<&str>) -> (Vec<Entity>, f64, ScaleSource, Option<f64>, bool) {
    let marked = mark_dimensions(&mut out, arrows, fuzz, dash_layer);
    let found = dimensions(&out, &marked);

    // The scale: as given; else what the dimensions say (each number over the length it sits
    // by, on the paper), when they agree; else a scale note; else full size.
    // (With any the reader built itself: a scan's, from its numbers.)
    let own: Vec<Entity> = out.iter().filter(|e| matches!(e.shape, Shape::Dimension { .. })).cloned().collect();
    let noted = scale_note(&out, &[found.clone(), own.clone()].concat());
    let measured = scale_from(&[found.clone(), own].concat(), fuzz > 0.0);
    let (scale, source) = match (given, measured, noted) {
        (Some(g), _, _) => (g, ScaleSource::Given),
        (None, Some((m, _)), _) => (m, ScaleSource::Dimensions),
        (None, None, Some(n)) => (n, ScaleSource::Note),
        (None, None, None) => (1.0, ScaleSource::Assumed),
    };
    // A scan's own dimensions that disagree with a scale known (by more than its lines can be
    // off, or a figure drawn a little out of scale): a number paired with the wrong line, or
    // misread. Left as text, they cannot pull the sketch out of shape.
    if fuzz > 0.0 && source != ScaleSource::Assumed {
        let mut kept = Vec::with_capacity(out.len());
        for e in out {
            match ratio(&e) {
                Some(r) if (r / scale - 1.0).abs() > 0.08 => {
                    if let Shape::Dimension { text: Some(text), at: Some(at), .. } = &e.shape {
                        let span = text.chars().count() as f64 * 6.0;
                        kept.push(Entity { shape: Shape::Text { at: [at[0] - span / 2.0, at[1]], text: text.clone() }, layer: e.layer.clone(), style: e.style });
                    }
                }
                _ => kept.push(e),
            }
        }
        out = kept;
    }
    // With nothing to give the scale (read as full size), a dimension more than 8% off the
    // length it is drawn at would pull the sketch out of shape (a number in inches typed into a
    // millimetre drawing collapses it): left as text.
    let found: Vec<Entity> = if source == ScaleSource::Assumed {
        found
            .into_iter()
            .map(|e| match (ratio(&e).or_else(|| radial_ratio(&e)), &e.shape) {
                (Some(r), Shape::Dimension { text: Some(text), at: Some(at), .. }) if (r - 1.0).abs() > 0.08 => {
                    let span = text.chars().count() as f64 * 6.0;
                    Entity { shape: Shape::Text { at: [at[0] - span / 2.0, at[1]], text: text.clone() }, layer: e.layer.clone(), style: e.style }
                }
                _ => e,
            })
            .collect()
    } else {
        found
    };
    // With the scale from a note (in millimetres), the dimensions are in inches if more of
    // them agree with it so: 14.22 drawn 252.8 mm long at "SCALE 0.700".
    let fits = |n: f64, k: f64| found.iter().filter_map(ratio).filter(|r| (r * k / n - 1.0).abs() < 0.02).count();
    let noted_inches = given.is_none() && source == ScaleSource::Note && fits(scale, INCH) > fits(scale, 1.0);
    let inches = given.is_none() && (measured.is_some_and(|(_, i)| i) || noted_inches);
    // A dimension more than 8% off the noted scale: a number paired with the wrong line, or
    // misread, or for another view (a detail at its own scale). Left as text, it cannot pull
    // the sketch out of shape.
    let found: Vec<Entity> = if source == ScaleSource::Note {
        let k = if noted_inches { INCH } else { 1.0 };
        found
            .into_iter()
            .map(|e| match (ratio(&e), &e.shape) {
                (Some(r), Shape::Dimension { text: Some(text), at: Some(at), .. }) if (r * k / scale - 1.0).abs() > 0.08 => {
                    let span = text.chars().count() as f64 * 6.0;
                    Entity { shape: Shape::Text { at: [at[0] - span / 2.0, at[1]], text: text.clone() }, layer: e.layer.clone(), style: e.style }
                }
                _ => e,
            })
            .collect()
    } else if source == ScaleSource::Dimensions && given.is_none() {
        // So too with the scale from the dimensions most agree on: lengths more than 8% off it
        // (a number misread, or put on the wrong line). (Not diameters: a callout's leader is not
        // drawn the diameter long.)
        let m = measured.map_or(scale, |(m, _)| m);
        found
            .into_iter()
            .map(|e| match (ratio(&e), &e.shape) {
                (Some(r), Shape::Dimension { text: Some(text), at: Some(at), .. }) if (r / m - 1.0).abs() > 0.08 => {
                    let span = text.chars().count() as f64 * 6.0;
                    Entity { shape: Shape::Text { at: [at[0] - span / 2.0, at[1]], text: text.clone() }, layer: e.layer.clone(), style: e.style }
                }
                _ => e,
            })
            .collect()
    } else {
        found
    };
    // Dimensions in inches: the drawing is read in millimetres all the same (its sheet, and the
    // sizes the views are told apart by, are in millimetres), its dimensions' numbers turned
    // into millimetres, so the part is its true size. (A note's scale is millimetres already.)
    let scale = if inches && !noted_inches { scale * 25.4 } else { scale };
    let disagree = match (measured.map(|(m, _)| if inches { m * 25.4 } else { m }), noted) {
        (Some(m), Some(n)) if given.is_none() && (m / n - 1.0).abs() > 0.02 => Some(n),
        _ => None,
    };
    out.extend(found);
    if inches {
        for e in &mut out {
            if let Shape::Dimension { text: Some(text), value, kind, .. } = &mut e.shape {
                if !matches!(kind, crate::dxf::DimensionKind::Angular) {
                    *text = inches_to_mm(text);
                    *value = value.map(|v| v * 25.4);
                }
            }
        }
    }
    let k = MM_PER_PT * scale;
    let mut entities: Vec<Entity> = out.into_iter().map(|e| Entity { shape: scaled(e.shape, k), layer: e.layer, style: e.style }).collect();
    for _ in 0..fills {
        entities.push(Entity { shape: Shape::Other("FILL".into()), layer: "0".into(), style: Style::Solid });
    }
    let fuzz_mm = fuzz * k;
    let (mut entities, joined) = join_dashes(entities, fuzz_mm, dash_layer);
    // A dashed line's last dash rarely ends where the line does: reach to the edge it meets, up
    // to a dash and gap (5 mm on the paper) further.
    reach_edges(&mut entities, joined, 5.0 * scale);
    mark_centre_lines(&mut entities, fuzz_mm);
    (entities, scale, source, disagree, inches)
}

/// A page's content streams, decoded and joined.
fn contents(file: &File, page: &Dict) -> Vec<u8> {
    let parts: Vec<&Obj> = match page.get("Contents").map(|c| file.get(c)) {
        Some(Obj::Array(a)) => a.iter().map(|o| file.get(o)).collect(),
        Some(o) => vec![o],
        None => Vec::new(),
    };
    let mut out = Vec::new();
    for part in parts {
        if let Obj::Stream(d, raw) = part {
            if let Some(data) = objects::decode(d, raw, file) {
                out.extend_from_slice(&data);
                out.push(b'\n');
            }
        }
    }
    out
}

/// "SCALE 1:2", "Scale: 1/2", "SCALE 2:1", "SCALE 0.700" (drawn at 0.7) in the drawing's text:
/// how many times larger the part is than drawn, each note's.
fn scale_notes(entities: &[Entity]) -> Vec<f64> {
    let texts: Vec<(Point, &str)> = entities
        .iter()
        .filter_map(|e| match &e.shape {
            Shape::Text { at, text } => Some((*at, text.as_str())),
            _ => None,
        })
        .collect();
    texts
        .iter()
        .filter_map(|&(p, text)| {
            let t = text.to_ascii_uppercase();
            let at = t.find("SCALE")?;
            // A detail's own scale ("DETAIL A" with "SCALE 1.500" under it) is not the views'.
            let detail = |w: &str| w.to_ascii_uppercase().contains("DETAIL");
            if detail(&t[..at]) || texts.iter().any(|(q, w)| detail(w) && q[1] > p[1] && q[1] - p[1] < 20.0 && (q[0] - p[0]).abs() < 60.0) {
                return None;
            }
            let mut rest = t[at + 5..].to_string();
            // Lettering read word by word: "SCALE", then its number just after it on the line
            // (or a title block's cell: its value beside its small label, a little lower).
            if !rest.chars().any(|c| c.is_ascii_digit()) {
                let next = texts
                    .iter()
                    .filter(|(q, w)| (q[1] - p[1]).abs() < 8.0 && q[0] > p[0] && q[0] - p[0] < 80.0 && w.starts_with(|c: char| c.is_ascii_digit()))
                    .min_by(|a, b| ((a.0[1] - p[1]).abs() * 10.0 + a.0[0] - p[0]).total_cmp(&((b.0[1] - p[1]).abs() * 10.0 + b.0[0] - p[0])))?;
                rest = format!(" {}", next.1);
            }
            let rest = rest.as_str();
            let digits: String = rest.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit() || matches!(c, '.' | ':' | '/' | ' ')).collect();
            let mut parts = digits.split([':', '/']).map(|p| p.trim().parse::<f64>().ok());
            match (parts.next().flatten(), parts.next()) {
                (Some(a), Some(Some(b))) if a > 0.0 && b > 0.0 => Some(b / a),
                // One number, a decimal: the scale the views are drawn at.
                (Some(a), None) if a > 0.0 && digits.trim().contains('.') => Some(1.0 / a),
                _ => None,
            }
        })
        .collect()
}

/// The scale the notes give: the one note's, or the one all agree on; where they disagree (the
/// views' "SCALE 0.700" and a pictorial's "SCALE 0.600"), the one most dimensions agree with,
/// in millimetres or inches; none if no dimension tells them apart.
fn scale_note(entities: &[Entity], dims: &[Entity]) -> Option<f64> {
    let notes = scale_notes(entities);
    let first = *notes.first()?;
    if notes.iter().all(|n| (n / first - 1.0).abs() < 0.01) {
        return Some(first);
    }
    let agree = |n: f64| dims.iter().filter_map(ratio).filter(|r| (r / n - 1.0).abs() < 0.02 || (r * INCH / n - 1.0).abs() < 0.02).count();
    let best = notes.iter().copied().max_by_key(|&n| agree(n))?;
    let rival = notes.iter().copied().filter(|n| (n / best - 1.0).abs() >= 0.01).map(agree).max().unwrap_or(0);
    (agree(best) > rival).then_some(best)
}

/// Whether a text reads as a dimension's: its number first, after any count ("2X") and symbol
/// (Ø, R, M), as "100", "Ø8 THRU", "2X Ø8", "R5", ".375" do and "1ST ANGLE PROJECTION" does
/// not (its 1 runs into letters).
pub(crate) fn dimension_text(text: &str) -> bool {
    let t = text.trim().to_uppercase();
    let mut rest: &str = &t;
    // A count: digits, then X or ×.
    let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let after = rest[digits..].trim_start();
        if after.starts_with('X') || after.starts_with('×') {
            rest = after[after.chars().next().unwrap().len_utf8()..].trim_start();
        }
    }
    let rest = rest.trim_start_matches(['Ø', '⌀', 'R', 'M', '%', 'C', ' ']);
    let number: String = rest.chars().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | ',')).collect();
    let next = rest[number.len()..].chars().next();
    number.chars().any(|c| c.is_ascii_digit()) && next.is_none_or(|c| !c.is_ascii_alphabetic() || c == 'X')
}

/// The scale the dimensions give: each linear dimension's number over the length between its
/// feet on the paper (mm), when they agree within 1% (rounded to a usual scale when one is that
/// close). None with fewer than two dimensions read (lengths; else diameters and radii too).
/// A linear dimension's number over the length it measures on the paper (mm), if it is over 1 mm.
fn ratio(e: &Entity) -> Option<f64> {
    match &e.shape {
        Shape::Dimension { kind: crate::dxf::DimensionKind::Linear, text, from: Some(a), to: Some(b), angle, .. } => {
            let value = crate::design::dimension_value(None, text.as_deref())?;
            let paper = if *angle == 90.0 { (b[1] - a[1]).abs() } else { (b[0] - a[0]).abs() } * MM_PER_PT;
            (paper > 1.0).then_some(value / paper)
        }
        _ => None,
    }
}

/// A dimension's text in inches with its size in millimetres: "4X Ø.375 THRU" is
/// "4X Ø9.525 THRU". The rest of it (a count, symbols, words) is kept.
fn inches_to_mm(text: &str) -> String {
    let Some(v) = crate::design::dimension_value(None, Some(text)) else { return text.to_string() };
    // The number the size is read from: the first run of digits and points that reads as it.
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].1.is_ascii_digit() || chars[i].1 == '.' {
            let start = chars[i].0;
            let mut j = i;
            while j < chars.len() && (chars[j].1.is_ascii_digit() || chars[j].1 == '.') {
                j += 1;
            }
            let end = if j < chars.len() { chars[j].0 } else { text.len() };
            if text[start..end].parse::<f64>().is_ok_and(|n| (n - v).abs() < 1e-9) {
                let mm = format!("{:.4}", v * 25.4);
                let mm = mm.trim_end_matches('0').trim_end_matches('.');
                return format!("{}{}{}", &text[..start], mm, &text[end..]);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    text.to_string()
}

/// A diameter's or radius's number over the length it spans on the paper (mm), if over 1 mm.
fn radial_ratio(e: &Entity) -> Option<f64> {
    match &e.shape {
        Shape::Dimension { kind: crate::dxf::DimensionKind::Diameter | crate::dxf::DimensionKind::Radius, text, from: Some(a), to: Some(b), .. } => {
            let value = crate::design::dimension_value(None, text.as_deref())?;
            let paper = dist(*a, *b) * MM_PER_PT;
            (paper > 1.0).then_some(value / paper)
        }
        _ => None,
    }
}

/// `loose`: a scan's, whose lines are found to a pixel or two and whose figures are not always
/// drawn true to scale: at least three dimensions agreeing within 6%, a third of them all and
/// more than any other group, the others left out (a number misread or paired with the wrong
/// line, or a size drawn out of scale); within 3% of a usual scale is that scale.
fn scale_from(dims: &[Entity], loose: bool) -> Option<(f64, bool)> {
    let mut ratios: Vec<f64> = dims.iter().filter_map(ratio).collect();
    // With fewer than two lengths, a PDF's diameters and radii say it (holes dimensioned, the
    // rest not).
    if !loose && ratios.len() < 2 {
        ratios.extend(dims.iter().filter_map(radial_ratio));
    }
    if ratios.len() < if loose { 3 } else { 2 } {
        return None;
    }
    ratios.sort_by(f64::total_cmp);
    let mut median = ratios[ratios.len() / 2];
    if loose {
        // The ratio most others agree with, and the middle of those that do.
        let agree = |m: f64| ratios.iter().filter(|r| (*r / m - 1.0).abs() <= 0.06).count();
        let best = ratios.iter().copied().max_by_key(|&m| agree(m))?;
        let near: Vec<f64> = ratios.iter().copied().filter(|r| (r / best - 1.0).abs() <= 0.06).collect();
        // At least three, a third of them all, and more than any other group agreeing.
        let rival = ratios.iter().copied().filter(|r| (r / best - 1.0).abs() > 0.12).map(agree).max().unwrap_or(0);
        if near.len() < 3 || 3 * near.len() < ratios.len() || rival >= near.len() {
            return None;
        }
        median = near[near.len() / 2];
    } else if ratios.iter().any(|r| (r / median - 1.0).abs() > 0.01) {
        // Not all agree (a toleranced size drawn at its middle, a number misread): the ratio
        // most agree with to 1%, if at least three and two thirds of them all do, and no other
        // group as many.
        let agree = |m: f64| ratios.iter().filter(|r| (*r / m - 1.0).abs() <= 0.01).count();
        let best = ratios.iter().copied().max_by_key(|&m| agree(m))?;
        let near: Vec<f64> = ratios.iter().copied().filter(|r| (r / best - 1.0).abs() <= 0.01).collect();
        let rival = ratios.iter().copied().filter(|r| (r / best - 1.0).abs() > 0.02).map(agree).max().unwrap_or(0);
        if near.len() < 3 || 3 * near.len() < 2 * ratios.len() || rival >= near.len() {
            return None;
        }
        median = near[near.len() / 2];
    }
    const USUAL: [f64; 15] = [1.0, 2.0, 2.5, 4.0, 5.0, 10.0, 20.0, 25.0, 50.0, 100.0, 0.5, 0.4, 0.25, 0.2, 0.1];
    let close = if loose { 0.03 } else { 0.01 };
    if let Some(u) = USUAL.iter().copied().find(|u| (median / u - 1.0).abs() < close) {
        return Some((u, false));
    }
    // Numbers in inches on a drawing at a usual scale: 7.625 over 96.8 mm of paper is 1:2 in
    // inches. (Only for a PDF's exact lines: a scan's sizes are rounded in millimetres.)
    if !loose {
        if let Some(u) = USUAL.iter().copied().find(|u| (median * 25.4 / u - 1.0).abs() < close) {
            return Some((u / 25.4, true));
        }
        // Numbers more than ten times smaller than the paper's millimetres are inches (a sheet
        // printed to fit the page: .53 over 9.8 mm is 1:1.37 in inches; a part drawn more than
        // ten times its size in millimetres is rare).
        if median < 0.1 {
            return Some((median, true));
        }
    }
    Some((median, false))
}

/// A shape in page points, in millimetres at full size (`k` mm to the point), snapped to the
/// nearest micrometre. PDF writers round coordinates to a small fraction of a point; snapping
/// makes sizes the drawing meant exact (60.000035 is 60), so faces meant to meet do meet, which
/// the solid modeller needs. A micrometre is far finer than any drawing is dimensioned.
fn scaled(shape: Shape, k: f64) -> Shape {
    let snap = |v: f64| (v * 1000.0).round() / 1000.0;
    let p = |q: Point| [snap(q[0] * k), snap(q[1] * k)];
    let r = |v: f64| snap(v * k);
    match shape {
        Shape::Dimension { kind, value, text, at, from, to, angle, lines } => {
            Shape::Dimension { kind, value, text, at: at.map(p), from: from.map(p), to: to.map(p), angle, lines: lines.map(|l| l.map(|pair| pair.map(p))) }
        }
        Shape::Line { a, b } => Shape::Line { a: p(a), b: p(b) },
        Shape::Circle { centre, radius } => Shape::Circle { centre: p(centre), radius: r(radius) },
        Shape::Arc { centre, radius, start, end } => Shape::Arc { centre: p(centre), radius: r(radius), start, end },
        Shape::Polyline { vertices, closed } => Shape::Polyline { vertices: vertices.into_iter().map(|(q, b)| (p(q), b)).collect(), closed },
        Shape::Text { at, text } => Shape::Text { at: p(at), text },
        other => other,
    }
}

/// The graphics state that matters here.
#[derive(Clone)]
struct Gfx {
    /// The current transformation matrix [a b c d e f].
    ctm: [f64; 6],
    /// The dash array, in user space units.
    dash: Vec<f64>,
    width: f64,
}

fn mul(m: [f64; 6], n: [f64; 6]) -> [f64; 6] {
    // m then n: the point is transformed by m first.
    [
        m[0] * n[0] + m[1] * n[2],
        m[0] * n[1] + m[1] * n[3],
        m[2] * n[0] + m[3] * n[2],
        m[2] * n[1] + m[3] * n[3],
        m[4] * n[0] + m[5] * n[2] + n[4],
        m[4] * n[1] + m[5] * n[3] + n[5],
    ]
}

fn apply(m: [f64; 6], p: Point) -> Point {
    [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]]
}


/// A path segment, in page coordinates.
#[derive(Clone, Copy)]
enum Seg {
    Line(Point, Point),
    Curve(Point, Point, Point, Point),
}

/// A font's decoding: bytes per code, codes to text, and widths (in thousandths of the size).
#[derive(Default, Clone)]
struct Font {
    two_byte: bool,
    unicode: HashMap<u32, String>,
    widths: HashMap<u32, f64>,
    default_width: f64,
}

struct Run<'a> {
    file: &'a File,
    out: Vec<Entity>,
    fills: usize,
    /// Small filled shapes' boxes: arrowheads, which mark dimension lines.
    arrows: Vec<[Point; 2]>,
    fonts: HashMap<String, Font>,
}

impl Run<'_> {
    fn content(&mut self, data: &[u8], resources: &Dict, mut gs: Gfx, depth: usize) {
        if depth > 8 {
            return;
        }
        let mut stack: Vec<Gfx> = Vec::new();
        let mut operands: Vec<Obj> = Vec::new();
        let mut path: Vec<Vec<Seg>> = Vec::new();
        let mut current: Point = [0.0, 0.0];
        let mut start: Point = [0.0, 0.0];
        // Text state: matrix, line matrix, font, size, spacing, scaling, leading, rise.
        let mut tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let mut tlm = tm;
        let mut font = String::new();
        let mut size = 12.0;
        let (mut tc, mut tw, mut tz, mut tl, mut rise) = (0.0, 0.0, 1.0, 0.0, 0.0);
        // Marked content: the optional-content layer each level is in.
        let mut layers: Vec<Option<String>> = Vec::new();
        let layer_now = |layers: &Vec<Option<String>>| layers.iter().rev().flatten().next().cloned().unwrap_or_else(|| "0".to_string());

        let mut lx = Lexer::new(data);
        loop {
            lx.skip_white();
            if lx.pos >= data.len() {
                break;
            }
            if let Some(obj) = lx.object() {
                operands.push(obj);
                continue;
            }
            let op = lx.word();
            if op.is_empty() {
                lx.pos += 1;
                operands.clear();
                continue;
            }
            let n = |k: usize| operands.get(k).and_then(Obj::num).unwrap_or(0.0);
            let ctm = gs.ctm;
            match op {
                b"q" => stack.push(gs.clone()),
                b"Q" => {
                    if let Some(g) = stack.pop() {
                        gs = g;
                    }
                }
                b"cm" => gs.ctm = mul([n(0), n(1), n(2), n(3), n(4), n(5)], gs.ctm),
                b"w" => gs.width = n(0),
                b"d" => gs.dash = operands.first().and_then(Obj::array).map(|a| a.iter().filter_map(Obj::num).collect()).unwrap_or_default(),
                b"m" => {
                    current = apply(ctm, [n(0), n(1)]);
                    start = current;
                    path.push(Vec::new());
                }
                b"l" => {
                    let p = apply(ctm, [n(0), n(1)]);
                    if path.is_empty() {
                        path.push(Vec::new());
                    }
                    path.last_mut().unwrap().push(Seg::Line(current, p));
                    current = p;
                }
                b"c" | b"v" | b"y" => {
                    let (c1, c2, p) = match op {
                        b"c" => (apply(ctm, [n(0), n(1)]), apply(ctm, [n(2), n(3)]), apply(ctm, [n(4), n(5)])),
                        b"v" => (current, apply(ctm, [n(0), n(1)]), apply(ctm, [n(2), n(3)])),
                        _ => {
                            let p = apply(ctm, [n(2), n(3)]);
                            (apply(ctm, [n(0), n(1)]), p, p)
                        }
                    };
                    if path.is_empty() {
                        path.push(Vec::new());
                    }
                    path.last_mut().unwrap().push(Seg::Curve(current, c1, c2, p));
                    current = p;
                }
                b"h" => {
                    if current != start {
                        if let Some(sub) = path.last_mut() {
                            sub.push(Seg::Line(current, start));
                        }
                    }
                    current = start;
                }
                b"re" => {
                    let (x, y, w, h) = (n(0), n(1), n(2), n(3));
                    let c = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]].map(|p| apply(ctm, p));
                    path.push((0..4).map(|i| Seg::Line(c[i], c[(i + 1) % 4])).collect());
                    current = c[0];
                    start = c[0];
                }
                b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*" => {
                    if matches!(op, b"s" | b"b" | b"b*") && current != start {
                        if let Some(sub) = path.last_mut() {
                            sub.push(Seg::Line(current, start));
                        }
                    }
                    // Filled and outlined: an arrowhead (as LibreCAD prints its arrows) is an
                    // arrowhead, not three lines.
                    if matches!(op, b"B" | b"B*" | b"b" | b"b*") {
                        if let Some(b) = arrowhead(&path) {
                            self.fills += 1;
                            self.arrows.push(b);
                            path.clear();
                            continue;
                        }
                    }
                    let style = dash_style(&gs.dash);
                    let layer = layer_now(&layers);
                    for sub in path.drain(..) {
                        self.stroke(&sub, style.clone(), &layer);
                    }
                }
                b"f" | b"F" | b"f*" => {
                    if !path.is_empty() {
                        self.fills += 1;
                        let pts: Vec<Point> = path.iter().flatten().flat_map(|s| match *s {
                            Seg::Line(a, b) => vec![a, b],
                            Seg::Curve(a, _, _, d) => vec![a, d],
                        }).collect();
                        if let Some(first) = pts.first() {
                            let b = pts.iter().fold([*first, *first], |b, p| [[b[0][0].min(p[0]), b[0][1].min(p[1])], [b[1][0].max(p[0]), b[1][1].max(p[1])]]);
                            // An arrowhead is small: under 6 mm across on the paper (a triangle
                            // under 10 mm, a sheet drawn large).
                            if (b[1][0] - b[0][0]).max(b[1][1] - b[0][1]) < 6.0 / MM_PER_PT {
                                self.arrows.push(b);
                            } else if let Some(b) = arrowhead(&path) {
                                self.arrows.push(b);
                            }
                        }
                    }
                    path.clear();
                }
                b"n" => path.clear(),
                b"BT" => {
                    tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                    tlm = tm;
                }
                b"Tf" => {
                    font = operands.first().and_then(Obj::name).unwrap_or("").to_string();
                    size = n(1);
                }
                b"Tc" => tc = n(0),
                b"Tw" => tw = n(0),
                b"Tz" => tz = n(0) / 100.0,
                b"TL" => tl = n(0),
                b"Ts" => rise = n(0),
                b"Td" | b"TD" => {
                    if op == b"TD" {
                        tl = -n(1);
                    }
                    tlm = mul([1.0, 0.0, 0.0, 1.0, n(0), n(1)], tlm);
                    tm = tlm;
                }
                b"Tm" => {
                    tlm = [n(0), n(1), n(2), n(3), n(4), n(5)];
                    tm = tlm;
                }
                b"T*" => {
                    tlm = mul([1.0, 0.0, 0.0, 1.0, 0.0, -tl], tlm);
                    tm = tlm;
                }
                b"Tj" | b"'" | b"\"" | b"TJ" => {
                    if op == b"'" || op == b"\"" {
                        if op == b"\"" {
                            tw = n(0);
                            tc = n(1);
                        }
                        tlm = mul([1.0, 0.0, 0.0, 1.0, 0.0, -tl], tlm);
                        tm = tlm;
                    }
                    let f = self.font(resources, &font);
                    let at = apply(mul(mul([1.0, 0.0, 0.0, 1.0, 0.0, rise], tm), ctm), [0.0, 0.0]);
                    let mut text = String::new();
                    let mut advance = 0.0;
                    let pieces: Vec<Obj> = match op {
                        b"TJ" => operands.first().and_then(Obj::array).map(|a| a.to_vec()).unwrap_or_default(),
                        _ => operands.last().cloned().into_iter().collect(),
                    };
                    for piece in pieces {
                        match piece {
                            Obj::Str(bytes) => {
                                for code in codes(&bytes, f.two_byte) {
                                    match f.unicode.get(&code) {
                                        Some(s) => text.push_str(s),
                                        None => text.push(latin(code)),
                                    }
                                    let w = f.widths.get(&code).copied().unwrap_or(f.default_width) / 1000.0;
                                    advance += (w * size + tc + if code == 32 && !f.two_byte { tw } else { 0.0 }) * tz;
                                }
                            }
                            Obj::Num(k) => {
                                // A big gap between pieces is a space.
                                if k < -200.0 && !text.ends_with(' ') {
                                    text.push(' ');
                                }
                                advance -= k / 1000.0 * size * tz;
                            }
                            _ => {}
                        }
                    }
                    tm = mul([1.0, 0.0, 0.0, 1.0, advance, 0.0], tm);
                    let text = text.trim().to_string();
                    if !text.is_empty() {
                        self.out.push(Entity { shape: Shape::Text { at, text }, layer: layer_now(&layers), style: Style::Solid });
                    }
                }
                b"Do" => {
                    let name = operands.first().and_then(Obj::name).unwrap_or("");
                    let form = self
                        .file
                        .key(resources, "XObject")
                        .and_then(Obj::dict)
                        .and_then(|x| x.get(name))
                        .map(|o| self.file.get(o).clone());
                    if let Some(Obj::Stream(d, raw)) = form {
                        if d.get("Subtype").and_then(Obj::name) == Some("Form") {
                            let m = d.get("Matrix").and_then(Obj::array).map(|a| a.iter().map(|v| self.file.get(v).num().unwrap_or(0.0)).collect::<Vec<_>>());
                            let m = m.filter(|m| m.len() == 6).map(|m| [m[0], m[1], m[2], m[3], m[4], m[5]]).unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                            let inner = self.file.key(&d, "Resources").and_then(Obj::dict).cloned().unwrap_or_else(|| resources.clone());
                            if let Some(data) = objects::decode(&d, &raw, self.file) {
                                let mut g = gs.clone();
                                g.ctm = mul(m, gs.ctm);
                                self.content(&data, &inner, g, depth + 1);
                            }
                        }
                    }
                }
                b"BDC" | b"BMC" => {
                    // /OC /name BDC: content in an optional-content group, a CAD layer.
                    let layer = if op == b"BDC" && operands.first().and_then(Obj::name) == Some("OC") {
                        operands.get(1).and_then(|p| match p {
                            Obj::Name(n) => self
                                .file
                                .key(resources, "Properties")
                                .and_then(Obj::dict)
                                .and_then(|props| props.get(n.as_str()))
                                .and_then(|o| self.file.get(o).dict())
                                .and_then(|g| self.file.key(g, "Name"))
                                .and_then(|n| match n {
                                    Obj::Str(s) => Some(text_string(s)),
                                    _ => None,
                                }),
                            Obj::Dict(g) => self.file.key(g, "Name").and_then(|n| match n {
                                Obj::Str(s) => Some(text_string(s)),
                                _ => None,
                            }),
                            _ => None,
                        })
                    } else {
                        None
                    };
                    layers.push(layer);
                }
                b"EMC" => {
                    layers.pop();
                }
                b"BI" => {
                    // An inline image: skip to "EI".
                    if let Some(at) = objects::find(data, b"EI", lx.pos) {
                        lx.pos = at + 2;
                    }
                }
                _ => {}
            }
            operands.clear();
        }
    }

    /// One stroked subpath: its straight segments as lines, and its curves as arcs and circles
    /// where they follow a circle (else as polylines along them).
    fn stroke(&mut self, segs: &[Seg], style: Style, layer: &str) {
        let mut push = |shape: Shape| self.out.push(Entity { shape, layer: layer.to_string(), style: style.clone() });
        let mut k = 0;
        while k < segs.len() {
            match segs[k] {
                Seg::Line(a, b) => {
                    if a != b {
                        push(Shape::Line { a, b });
                    }
                    k += 1;
                }
                Seg::Curve(..) => {
                    // A run of curves on one circle becomes one arc, or a circle all the way round.
                    let Some(first) = circular(segs[k]) else {
                        let Seg::Curve(p0, c1, c2, p3) = segs[k] else { unreachable!() };
                        let pts: Vec<(Point, f64)> = (0..=16).map(|i| (bezier(p0, c1, c2, p3, i as f64 / 16.0), 0.0)).collect();
                        push(Shape::Polyline { vertices: pts, closed: false });
                        k += 1;
                        continue;
                    };
                    let (centre, radius, mut sweep) = (first.0, first.1, first.2);
                    let Seg::Curve(start_pt, ..) = segs[k] else { unreachable!() };
                    let mut j = k + 1;
                    while j < segs.len() {
                        match circular(segs[j]) {
                            Some((c, r, s)) if dist(c, centre) < 1e-3 * radius.max(1.0) && (r - radius).abs() < 1e-3 * radius.max(1.0) && s.signum() == sweep.signum() => {
                                sweep += s;
                                j += 1;
                            }
                            _ => break,
                        }
                    }
                    // All the way round: the sweep adds up to 360 degrees, or the run ends where
                    // it began (a PDF's rounded coordinates can leave the sweep a little short).
                    let Seg::Curve(.., end_pt) = segs[j - 1] else { unreachable!() };
                    let closed = sweep.abs() > 180.0 && dist(end_pt, start_pt) < 1e-3 * radius.max(1.0);
                    if sweep.abs() >= 360.0 - 1e-3 || closed {
                        push(Shape::Circle { centre, radius });
                    } else {
                        let a0 = (start_pt[1] - centre[1]).atan2(start_pt[0] - centre[0]).to_degrees();
                        let (start, end) = if sweep > 0.0 { (a0, a0 + sweep) } else { (a0 + sweep, a0) };
                        push(Shape::Arc { centre, radius, start: start.rem_euclid(360.0), end: end.rem_euclid(360.0) });
                    }
                    k = j;
                }
            }
        }
    }

    /// A font resource's decoding, read once.
    fn font(&mut self, resources: &Dict, name: &str) -> Font {
        let key = format!("{:p}/{name}", resources as *const Dict);
        if let Some(f) = self.fonts.get(&key) {
            return f.clone();
        }
        let file = self.file;
        let mut font = Font { default_width: 500.0, ..Default::default() };
        if let Some(d) = file.key(resources, "Font").and_then(Obj::dict).and_then(|fs| fs.get(name)).and_then(|o| file.get(o).dict()) {
            font.two_byte = file.key(d, "Subtype").and_then(Obj::name) == Some("Type0");
            if let Some(Obj::Stream(sd, raw)) = file.key(d, "ToUnicode") {
                if let Some(cmap) = objects::decode(sd, raw, file) {
                    font.unicode = to_unicode(&cmap);
                }
            }
            if let (Some(first), Some(widths)) = (file.key(d, "FirstChar").and_then(Obj::num), file.key(d, "Widths").and_then(Obj::array)) {
                for (i, w) in widths.iter().enumerate() {
                    if let Some(w) = file.get(w).num() {
                        font.widths.insert(first as u32 + i as u32, w);
                    }
                }
            }
            if font.two_byte {
                if let Some(desc) = file.key(d, "DescendantFonts").and_then(Obj::array).and_then(|a| a.first()).and_then(|o| file.get(o).dict()) {
                    font.default_width = file.key(desc, "DW").and_then(Obj::num).unwrap_or(1000.0);
                    if let Some(w) = file.key(desc, "W").and_then(Obj::array) {
                        let mut i = 0;
                        while i + 1 < w.len() {
                            let c = file.get(&w[i]).num().unwrap_or(0.0) as u32;
                            match file.get(&w[i + 1]) {
                                Obj::Array(ws) => {
                                    for (k, v) in ws.iter().enumerate() {
                                        font.widths.insert(c + k as u32, file.get(v).num().unwrap_or(font.default_width));
                                    }
                                    i += 2;
                                }
                                Obj::Num(last) if i + 2 < w.len() => {
                                    let v = file.get(&w[i + 2]).num().unwrap_or(font.default_width);
                                    for code in c..=(*last as u32).min(c + 65535) {
                                        font.widths.insert(code, v);
                                    }
                                    i += 3;
                                }
                                _ => break,
                            }
                        }
                    }
                }
            }
        }
        self.fonts.insert(key, font.clone());
        font
    }
}

/// A dash array's meaning on a drawing: none is a visible edge; even dashes hidden; long and
/// short alternating a centre line; long and two shorts a phantom line.
fn dash_style(dash: &[f64]) -> Style {
    let on: Vec<f64> = dash.iter().copied().step_by(2).filter(|v| *v > 0.0).collect();
    if dash.iter().all(|v| *v <= 0.0) || on.is_empty() {
        return Style::Solid;
    }
    let (lo, hi) = on.iter().fold((f64::INFINITY, 0.0f64), |(a, b), v| (a.min(*v), b.max(*v)));
    if hi <= lo * 1.5 {
        Style::Hidden
    } else if on.len() >= 3 {
        Style::Phantom
    } else {
        Style::Centre
    }
}

/// A Bézier that follows a circle: its centre, radius and the angle it turns through
/// (counter-clockwise positive). Checked at its quarter, middle and three-quarter points.
fn circular(seg: Seg) -> Option<(Point, f64, f64)> {
    let Seg::Curve(p0, c1, c2, p3) = seg else { return None };
    let mid = bezier(p0, c1, c2, p3, 0.5);
    let centre = circumcentre(p0, mid, p3)?;
    let r = dist(centre, p0);
    if r < 1e-9 {
        return None;
    }
    let tol = r * 2e-3 + 1e-4;
    for t in [0.25, 0.75] {
        if (dist(centre, bezier(p0, c1, c2, p3, t)) - r).abs() > tol {
            return None;
        }
    }
    let ang = |p: Point| (p[1] - centre[1]).atan2(p[0] - centre[0]);
    let mut sweep = (ang(p3) - ang(p0)).to_degrees();
    // The way it turns: a counter-clockwise arc bulges to the right of its chord.
    let cross = (mid[0] - p0[0]) * (p3[1] - p0[1]) - (mid[1] - p0[1]) * (p3[0] - p0[0]);
    let ccw = cross > 0.0;
    if ccw && sweep <= 0.0 {
        sweep += 360.0;
    }
    if !ccw && sweep >= 0.0 {
        sweep -= 360.0;
    }
    // One Bézier never turns more than about 180 degrees on a drawing.
    if sweep.abs() > 200.0 {
        return None;
    }
    Some((centre, r, sweep))
}

fn bezier(p0: Point, c1: Point, c2: Point, p3: Point, t: f64) -> Point {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    [a * p0[0] + b * c1[0] + c * c2[0] + d * p3[0], a * p0[1] + b * c1[1] + c * c2[1] + d * p3[1]]
}

fn circumcentre(a: Point, b: Point, c: Point) -> Option<Point> {
    let d = 2.0 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
    if d.abs() < 1e-12 {
        return None;
    }
    let (a2, b2, c2) = (a[0] * a[0] + a[1] * a[1], b[0] * b[0] + b[1] * b[1], c[0] * c[0] + c[1] * c[1]);
    Some([(a2 * (b[1] - c[1]) + b2 * (c[1] - a[1]) + c2 * (a[1] - b[1])) / d, (a2 * (c[0] - b[0]) + b2 * (a[0] - c[0]) + c2 * (b[0] - a[0])) / d])
}

fn dist(a: Point, b: Point) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// A string's character codes: one byte each, or two for a composite font.
fn codes(bytes: &[u8], two: bool) -> Vec<u32> {
    if two {
        bytes.chunks(2).map(|c| if c.len() == 2 { (c[0] as u32) << 8 | c[1] as u32 } else { c[0] as u32 }).collect()
    } else {
        bytes.iter().map(|&b| b as u32).collect()
    }
}

/// A code with no ToUnicode entry: Latin-1, with the WinAnsi symbols drawings use.
fn latin(code: u32) -> char {
    match code {
        0x80 => '€',
        0x96 => '–',
        0xB0 => '°',
        0xB1 => '±',
        0xD8 => 'Ø',
        0xF8 => 'ø',
        c => char::from_u32(c).filter(|c| !c.is_control()).unwrap_or(' '),
    }
}

/// A PDF text string: UTF-16 with a byte order mark, else PDFDocEncoding (Latin-1 near enough).
fn text_string(s: &[u8]) -> String {
    if s.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = s[2..].chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        s.iter().map(|&b| b as char).collect()
    }
}

/// A ToUnicode CMap's bfchar and bfrange entries.
fn to_unicode(cmap: &[u8]) -> HashMap<u32, String> {
    let mut out = HashMap::default();
    let mut lx = Lexer::new(cmap);
    let hex_num = |s: &[u8]| s.iter().fold(0u32, |a, &b| a << 8 | b as u32);
    let utf16 = |s: &[u8]| {
        let units: Vec<u16> = s.chunks(2).map(|c| if c.len() == 2 { u16::from_be_bytes([c[0], c[1]]) } else { c[0] as u16 }).collect();
        String::from_utf16_lossy(&units)
    };
    let mut mode = "";
    loop {
        lx.skip_white();
        if lx.pos >= cmap.len() {
            break;
        }
        if mode.is_empty() {
            match lx.object() {
                Some(_) => continue,
                None => {
                    let w = lx.word();
                    if w.is_empty() {
                        lx.pos += 1;
                    }
                    mode = match w {
                        b"beginbfchar" => "char",
                        b"beginbfrange" => "range",
                        _ => "",
                    };
                }
            }
            continue;
        }
        match mode {
            "char" => match (lx.object(), lx.object()) {
                (Some(Obj::Str(src)), Some(Obj::Str(dst))) => {
                    out.insert(hex_num(&src), utf16(&dst));
                }
                _ => {
                    lx.word();
                    mode = "";
                }
            },
            _ => match (lx.object(), lx.object(), lx.object()) {
                (Some(Obj::Str(lo)), Some(Obj::Str(hi)), Some(dst)) => {
                    let (lo, hi) = (hex_num(&lo), hex_num(&hi));
                    match dst {
                        Obj::Str(d) => {
                            let base = utf16(&d);
                            let first = base.chars().last().map(|c| c as u32).unwrap_or(0);
                            let prefix: String = base.chars().take(base.chars().count().saturating_sub(1)).collect();
                            for (i, code) in (lo..=hi.min(lo + 65535)).enumerate() {
                                if let Some(c) = char::from_u32(first + i as u32) {
                                    out.insert(code, format!("{prefix}{c}"));
                                }
                            }
                        }
                        Obj::Array(items) => {
                            for (i, item) in items.iter().enumerate() {
                                if let Obj::Str(d) = item {
                                    out.insert(lo + i as u32, utf16(d));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                _ => {
                    lx.word();
                    mode = "";
                }
            },
        }
    }
    out
}

/// The layer dimension graphics are put on: its name marks it as annotation, so the views leave
/// it out.
pub const DIMENSION_LAYER: &str = "PDF DIMENSIONS";

/// A PDF has no dimension entities: a dimension is lines, arrowheads and text. A line or arc
/// with an arrowhead at an end is a dimension or leader line; a line crossing square at a
/// dimension line's end is its extension line. Both go on the dimension layer.
/// What `mark_dimensions` found, in page coordinates.
#[derive(Default)]
struct Marked {
    /// Dimension lines: marked at both ends.
    dims: Vec<(Point, Point)>,
    /// Leaders: the marked end (the tip) and the other.
    leaders: Vec<(Point, Point)>,
    /// Extension lines' ends.
    extensions: Vec<(Point, Point)>,
    /// Angle dimension lines: arcs marked at both ends, by their centre and ends.
    angles: Vec<(Point, Point, Point)>,
}

/// `thin`: with two weights (a scan's), the layer of the thin lines: only they can be dimension,
/// leader or extension lines (ISO 128), so an outline's edge is never taken for one.
fn mark_dimensions(entities: &mut [Entity], arrows: &[[Point; 2]], fuzz: f64, thin: Option<&str>) -> Marked {
    let tol = 0.5f64.max(fuzz); // points
    let heavy = |e: &Entity| thin.is_some_and(|t| e.layer != t);
    // Tick marks (as architectural dimensions use, up to 5 mm long): a short line crossing the end of another
    // line at an angle, its middle on that end. A short chamfer edge meets lines at its ends,
    // not its middle, so it is not one.
    let marks: Vec<[Point; 2]> = arrows.to_vec();
    let lines: Vec<(usize, Point, Point)> = entities
        .iter()
        .enumerate()
        .filter(|(_, e)| e.style == Style::Solid)
        .filter_map(|(i, e)| match e.shape {
            Shape::Line { a, b } => Some((i, a, b)),
            _ => None,
        })
        .collect();
    let mut ticks = Vec::new();
    let mut tick_mids: Vec<Point> = Vec::new();
    for &(i, a, b) in &lines {
        let len = dist(a, b);
        // A tick is a millimetre to 5 mm long, with its ends free: a corner a scan rounded into
        // a tiny diagonal has its ends on the edges it joins.
        if len > 5.0 / MM_PER_PT || len < 1.0 / MM_PER_PT {
            continue;
        }
        let free = |p: Point| !lines.iter().any(|&(j, c, d)| j != i && (dist(c, p) < tol || dist(d, p) < tol));
        if !free(a) || !free(b) {
            continue;
        }
        let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        let d = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let crossed = lines.iter().any(|&(j, p, q)| {
            if j == i {
                return false;
            }
            let ql = dist(p, q);
            if ql < len {
                return false;
            }
            let u = [(q[0] - p[0]) / ql, (q[1] - p[1]) / ql];
            (d[0] * u[1] - d[1] * u[0]).abs() > 0.3 && (dist(p, mid) < tol || dist(q, mid) < tol)
        });
        if crossed {
            ticks.push(i);
            tick_mids.push(mid);
        }
    }
    for &i in &ticks {
        entities[i].layer = DIMENSION_LAYER.to_string();
    }
    // Hollow arrowheads: three short lines closing a small triangle.
    let small = 3.0 / MM_PER_PT;
    let short_lines: Vec<(usize, Point, Point)> = lines.iter().copied().filter(|&(_, a, b)| dist(a, b) < small).collect();
    let mut marks = marks;
    // (Their ends through a grid: which short line meets a point is asked of every one.)
    let short_ends: Vec<Point> = short_lines.iter().flat_map(|&(_, a, b)| [a, b]).collect();
    let near_short = crate::scan::Points::new(&short_ends, 0.05);
    for &(i, a, b) in &short_lines {
        let joined = |p: Point, not: &[usize]| {
            let mut found: Vec<usize> = near_short.within(p, 0.05).into_iter().map(|e| e / 2).collect();
            found.dedup();
            found.into_iter().map(|n| short_lines[n]).find(|&(j, c, d)| !not.contains(&j) && (dist(c, p) < 0.05 || dist(d, p) < 0.05))
        };
        let Some((j, c, d)) = joined(b, &[i]) else { continue };
        let third = if dist(c, b) < 0.05 { d } else { c };
        let Some((k, e, f)) = joined(third, &[i, j]) else { continue };
        let last = if dist(e, third) < 0.05 { f } else { e };
        if dist(last, a) < 0.05 && i < j && i < k {
            let pts = [a, b, third];
            let lo = [pts.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min), pts.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min)];
            let hi = [pts.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max), pts.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max)];
            marks.push([lo, hi]);
            for idx in [i, j, k] {
                entities[idx].layer = DIMENSION_LAYER.to_string();
            }
        }
    }
    // A line ends at a mark when its end is a tick's middle or inside an arrowhead, exactly: an
    // extension line runs a little past its dimension line's tick, and is not one.
    let exact = 0.1f64.max(fuzz);
    let at_arrow = |p: Point| {
        tick_mids.iter().any(|m| dist(*m, p) < exact)
            || marks.iter().any(|b| p[0] >= b[0][0] - exact && p[0] <= b[1][0] + exact && p[1] >= b[0][1] - exact && p[1] <= b[1][1] + exact)
    };
    let ends = |shape: &Shape| -> Option<(Point, Point)> {
        match *shape {
            Shape::Line { a, b } => Some((a, b)),
            Shape::Arc { centre, radius, start, end } => {
                let at = |d: f64| [centre[0] + radius * d.to_radians().cos(), centre[1] + radius * d.to_radians().sin()];
                Some((at(start), at(end)))
            }
            _ => None,
        }
    };
    // A dimension line can stop at its arrowheads' bases: it reaches to their tips, the far side
    // of each arrowhead's box along the line.
    let reach = |end: Point, from: Point| -> Point {
        let len = dist(end, from).max(1e-9);
        let u = [(end[0] - from[0]) / len, (end[1] - from[1]) / len];
        let Some(b) = marks.iter().find(|b| end[0] >= b[0][0] - exact && end[0] <= b[1][0] + exact && end[1] >= b[0][1] - exact && end[1] <= b[1][1] + exact) else {
            return end;
        };
        let corners = [b[0], [b[1][0], b[0][1]], b[1], [b[0][0], b[1][1]]];
        let far = corners.iter().map(|c| (c[0] - end[0]) * u[0] + (c[1] - end[1]) * u[1]).fold(0.0, f64::max);
        [end[0] + u[0] * far, end[1] + u[1] * far]
    };
    let mut dims: Vec<(Point, Point)> = Vec::new();
    let mut leaders: Vec<(Point, Point)> = Vec::new();
    let mut extensions: Vec<(Point, Point)> = Vec::new();
    let mut angles: Vec<(Point, Point, Point)> = Vec::new();
    for e in entities.iter_mut() {
        // Ticks and arrowheads' own sides are marks, not lines ending at them.
        if e.style != Style::Solid || e.layer == DIMENSION_LAYER || heavy(e) {
            continue;
        }
        if let Some((a, b)) = ends(&e.shape) {
            let (at_a, at_b) = (at_arrow(a), at_arrow(b));
            if at_a || at_b {
                e.layer = DIMENSION_LAYER.to_string();
                // A dimension line has marks at both ends; a leader at one. On a scan, a line
                // under 6 mm marked at both ends is most often a character's stroke between two
                // others taken for arrowheads (its own dimensions are found from their numbers).
                if at_a && at_b && matches!(e.shape, Shape::Line { .. }) && (fuzz == 0.0 || dist(a, b) >= 6.0 / MM_PER_PT) {
                    dims.push((reach(a, b), reach(b, a)));
                } else if matches!(e.shape, Shape::Line { .. }) && !(at_a && at_b) {
                    leaders.push(if at_a { (a, b) } else { (b, a) });
                } else if let (Shape::Arc { centre, .. }, true) = (&e.shape, at_a && at_b) {
                    angles.push((*centre, a, b));
                }
            }
        }
    }
    // A small dimension with its arrowheads outside (no room between): one line running through
    // both arrowheads, its ends free beyond them, the arrowheads pointing in at each other. It
    // measures between their tips, the sides of their boxes that face each other.
    let used_marks: Vec<Point> = dims.iter().flat_map(|&(a, b)| [a, b]).chain(leaders.iter().map(|&(a, _)| a)).collect();
    for e in entities.iter_mut() {
        let Shape::Line { a, b } = e.shape else { continue };
        if e.style != Style::Solid || e.layer == DIMENSION_LAYER || heavy(e) {
            continue;
        }
        let len = dist(a, b);
        if len < 1e-9 {
            continue;
        }
        let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let inside = |p: Point, m: &[Point; 2]| p[0] >= m[0][0] - tol && p[0] <= m[1][0] + tol && p[1] >= m[0][1] - tol && p[1] <= m[1][1] + tol;
        if marks.iter().any(|m| inside(a, m) || inside(b, m)) {
            continue;
        }
        // The arrowheads it runs through: their middles on the line, well inside its span.
        let on: Vec<(f64, &[Point; 2])> = marks
            .iter()
            .filter_map(|m| {
                let c = [(m[0][0] + m[1][0]) / 2.0, (m[0][1] + m[1][1]) / 2.0];
                let t = (c[0] - a[0]) * u[0] + (c[1] - a[1]) * u[1];
                let off = ((c[0] - a[0]) * u[1] - (c[1] - a[1]) * u[0]).abs();
                (off < tol && t > tol && t < len - tol && !used_marks.iter().any(|p| inside(*p, m))).then_some((t, m))
            })
            .collect();
        let [(t1, m1), (t2, m2)] = on[..] else { continue };
        let (lo, hi) = if t1 < t2 { (m1, m2) } else { (m2, m1) };
        // The facing sides: the far side of the nearer box along the line, the near side of the
        // farther one.
        let side = |m: &[Point; 2], far: bool| {
            let corners = [m[0], [m[1][0], m[0][1]], m[1], [m[0][0], m[1][1]]];
            let ts = corners.iter().map(|c| (c[0] - a[0]) * u[0] + (c[1] - a[1]) * u[1]);
            if far { ts.fold(f64::MIN, f64::max) } else { ts.fold(f64::MAX, f64::min) }
        };
        let (s, f) = (side(lo, true), side(hi, false));
        if f - s <= tol {
            continue;
        }
        e.layer = DIMENSION_LAYER.to_string();
        dims.push(([a[0] + u[0] * s, a[1] + u[1] * s], [a[0] + u[0] * f, a[1] + u[1] * f]));
    }
    // A dimension line broken for its number (as Creo prints them): two lines on one line, each
    // from an arrowhead inwards, their free ends facing across a gap under half the whole, are
    // one dimension line.
    let mut paired = vec![false; leaders.len()];
    for i in 0..leaders.len() {
        if paired[i] {
            continue;
        }
        let (a1, b1) = leaders[i];
        let len1 = dist(a1, b1);
        if len1 < 1e-9 {
            continue;
        }
        let u = [(b1[0] - a1[0]) / len1, (b1[1] - a1[1]) / len1];
        let along = |p: Point| (p[0] - a1[0]) * u[0] + (p[1] - a1[1]) * u[1];
        let off = |p: Point| ((p[0] - a1[0]) * u[1] - (p[1] - a1[1]) * u[0]).abs();
        let best = (0..leaders.len())
            .filter(|&j| j != i && !paired[j])
            .filter(|&j| {
                let (a2, b2) = leaders[j];
                let len2 = dist(a2, b2);
                len2 > 1e-9
                    && ((b2[0] - a2[0]) * u[0] + (b2[1] - a2[1]) * u[1]) / len2 < -0.999
                    && off(a2) < tol
                    && off(b2) < tol
                    && along(b2) >= len1 - tol
                    && along(a2) > along(b2)
                    && along(b2) - len1 < 0.5 * along(a2)
            })
            .min_by(|&j, &k| along(leaders[j].1).total_cmp(&along(leaders[k].1)));
        if let Some(j) = best {
            paired[i] = true;
            paired[j] = true;
            let (a2, b2) = leaders[j];
            dims.push((reach(a1, b1), reach(a2, b2)));
        }
    }
    let mut k = 0;
    leaders.retain(|_| {
        k += 1;
        !paired[k - 1]
    });
    // Extension lines: square to a dimension line, through (or just past) one of its ends. One
    // end is free: a line meeting the part's other lines at both ends is the part's edge, a
    // dimension's arrowhead landing on it (as a dimension from an edge to a hole is drawn).
    // (Each stroke once: a line printed twice, as LibreCAD prints some, does not meet itself.)
    let mut seen: crate::map::HashMap<[i64; 4], ()> = crate::map::HashMap::default();
    let key = |p: Point| ((p[0] / tol).round() as i64, (p[1] / tol).round() as i64);
    let solid_ends: Vec<Point> = entities
        .iter()
        .filter(|e| e.style == Style::Solid && e.layer != DIMENSION_LAYER)
        .filter_map(|e| match e.shape {
            Shape::Line { a, b } => {
                let (ka, kb) = (key(a), key(b));
                let (p, q) = if ka <= kb { (ka, kb) } else { (kb, ka) };
                seen.insert([p.0, p.1, q.0, q.1], ()).is_none().then(|| vec![a, b])
            }
            // An edge can meet a curve: an arc's ends (a rounded end of an arm) count too.
            Shape::Arc { .. } => Some(lettering::ends(&e.shape)),
            _ => None,
        })
        .flatten()
        .collect();
    let near_end = crate::scan::Points::new(&solid_ends, tol);
    let met = |p: Point| near_end.within(p, tol).len() >= 2;
    let part_lines: Vec<[Point; 2]> = entities
        .iter()
        .filter(|e| e.style == Style::Solid && e.layer != DIMENSION_LAYER)
        .filter_map(|e| match e.shape {
            Shape::Line { a, b } if dist(a, b) >= 2.0 / MM_PER_PT => Some([a, b]),
            _ => None,
        })
        .collect();
    for e in entities.iter_mut() {
        let Shape::Line { a, b } = e.shape else { continue };
        if e.style != Style::Solid || e.layer == DIMENSION_LAYER || heavy(e) {
            continue;
        }
        if met(a) && met(b) {
            continue;
        }
        let d = [b[0] - a[0], b[1] - a[1]];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if len < 1e-9 {
            continue;
        }
        let crosses = dims.iter().any(|&(p, q)| {
            let u = [q[0] - p[0], q[1] - p[1]];
            let ul = (u[0] * u[0] + u[1] * u[1]).sqrt();
            if ul < 1e-9 || (d[0] * u[0] + d[1] * u[1]).abs() > 0.02 * len * ul {
                return false;
            }
            // The dimension line's end lies on this line, between its ends (give or take).
            [p, q].iter().any(|&end| {
                let off = ((end[0] - a[0]) * d[1] - (end[1] - a[1]) * d[0]).abs() / len;
                let t = ((end[0] - a[0]) * d[0] + (end[1] - a[1]) * d[1]) / (len * len);
                off < tol && t > -0.05 && t < 1.05
            })
        });
        if crosses {
            extensions.push((a, b));
            // One stroke that is the part's edge up to a corner and the extension line past it
            // (as Creo prints an extension line in line with an edge): from its end on the part
            // to the furthest corner along it (where another of the part's lines, 2 mm or more
            // long, ends), it stays the part's edge.
            let (on, free) = if met(a) { (a, b) } else if met(b) { (b, a) } else { (a, a) };
            let span = dist(on, free);
            let corner = if span > 0.0 {
                part_lines
                    .iter()
                    .flat_map(|l| [l[0], l[1]])
                    .filter_map(|p| {
                        let t = ((p[0] - on[0]) * (free[0] - on[0]) + (p[1] - on[1]) * (free[1] - on[1])) / (span * span);
                        let off = ((p[0] - on[0]) * (free[1] - on[1]) - (p[1] - on[1]) * (free[0] - on[0])).abs() / span;
                        (off < tol && t > 0.02 && t < 0.98).then_some(t)
                    })
                    .fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.max(t))))
            } else {
                None
            };
            match corner {
                Some(t) => e.shape = Shape::Line { a: on, b: [on[0] + (free[0] - on[0]) * t, on[1] + (free[1] - on[1]) * t] },
                None => e.layer = DIMENSION_LAYER.to_string(),
            }
        }
    }
    Marked { dims, leaders, extensions, angles }
}

/// The drawing's dimensions, rebuilt from their pieces: a dimension line with the number nearest
/// it (within 12 mm on the paper) measures between its extension lines' feet, each followed in
/// to the part's edge; a line or leader ending on a circle, with a number by it, is that circle's
/// diameter, or its radius when the number starts with R. Page coordinates; values as written.
fn dimensions(entities: &[Entity], marked: &Marked) -> Vec<Entity> {
    let texts: Vec<(Point, Point, String)> = entities
        .iter()
        .filter_map(|e| match &e.shape {
            // A text's span along its baseline, guessed from its length (a 3.5 mm font).
            Shape::Text { at, text } if dimension_text(text) => {
                let w = text.chars().count() as f64 * 0.6 * 10.0;
                Some((*at, [at[0] + w, at[1]], text.clone()))
            }
            _ => None,
        })
        .collect();
    let near = |p: Point, t: &(Point, Point, String)| crate::geom::distance([p, p], [t.0, t.1]);
    let reach = 12.0 / MM_PER_PT;
    let geometry: Vec<[Point; 2]> = entities.iter().filter(|e| e.layer != DIMENSION_LAYER).flat_map(|e| crate::geom::segments(&e.shape)).collect();
    let circles: Vec<(Point, f64)> = entities.iter().filter(|e| e.layer != DIMENSION_LAYER).filter_map(|e| match e.shape {
        Shape::Circle { centre, radius } | Shape::Arc { centre, radius, .. } => Some((centre, radius)),
        _ => None,
    }).collect();

    // The foot of the extension line through `end`, followed in to the first edge within 3 mm.
    let foot = |end: Point| -> Point {
        let Some(&(p, q)) = marked.extensions.iter().find(|(p, q)| crate::geom::distance([*p, *q], [end, end]) < 0.5) else { return end };
        let (near_end, far) = if dist(p, end) < dist(q, end) { (p, q) } else { (q, p) };
        let len = dist(near_end, far).max(1e-9);
        let dir = [(far[0] - near_end[0]) / len, (far[1] - near_end[1]) / len];
        let gap = 3.0 / MM_PER_PT;
        let mut best: Option<f64> = None;
        for s in &geometry {
            let w = [s[1][0] - s[0][0], s[1][1] - s[0][1]];
            let den = dir[0] * w[1] - dir[1] * w[0];
            if den.abs() < 1e-9 {
                // In line with the extension: an edge it points at, end on.
                for c in [s[0], s[1]] {
                    let t = (c[0] - far[0]) * dir[0] + (c[1] - far[1]) * dir[1];
                    let off = ((c[0] - far[0]) * dir[1] - (c[1] - far[1]) * dir[0]).abs();
                    if off < 0.5 && (-0.5..=gap).contains(&t) && best.is_none_or(|b| t < b) {
                        best = Some(t);
                    }
                }
                continue;
            }
            let t = ((s[0][0] - far[0]) * w[1] - (s[0][1] - far[1]) * w[0]) / den;
            let u = ((s[0][0] - far[0]) * dir[1] - (s[0][1] - far[1]) * dir[0]) / den;
            if (-1e-9..=1.0 + 1e-9).contains(&u) && (-0.5..=gap).contains(&t) && best.is_none_or(|b| t < b) {
                best = Some(t);
            }
        }
        let t = best.unwrap_or(0.0);
        [far[0] + dir[0] * t, far[1] + dir[1] * t]
    };

    // Pair each dimension line or leader with its nearest number, nearest pairs first.
    enum Piece {
        Dim(Point, Point),
        Leader(Point, Point),
    }
    let pieces: Vec<Piece> = marked.dims.iter().map(|&(a, b)| Piece::Dim(a, b)).chain(marked.leaders.iter().map(|&(t, o)| Piece::Leader(t, o))).collect();
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (k, piece) in pieces.iter().enumerate() {
        let anchor = match *piece {
            Piece::Dim(a, b) => [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0],
            Piece::Leader(_, tail) => tail,
        };
        for (t, text) in texts.iter().enumerate() {
            let d = near(anchor, text);
            if d < reach {
                pairs.push((d, k, t));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut piece_used, mut text_used) = (vec![false; pieces.len()], vec![false; texts.len()]);
    let mut out = Vec::new();
    for (_, k, t) in pairs {
        if piece_used[k] || text_used[t] {
            continue;
        }
        let text = texts[t].2.clone();
        // An angle is between two lines, not on a circle or along one: not from these.
        if text.contains('°') {
            continue;
        }
        // A line or leader on a circle: it runs through (towards) the centre, and its end is on
        // the circle, give or take an arrowhead's length (3 mm on the paper).
        let arrow_len = 3.0 / MM_PER_PT;
        let radial_on = |p: Point, other: Point| {
            circles.iter().copied().filter(|&(c, r)| {
                let len = dist(p, other).max(1e-9);
                let off = ((c[0] - p[0]) * (other[1] - p[1]) - (c[1] - p[1]) * (other[0] - p[0])).abs() / len;
                off < 0.5 && (dist(c, p) - r).abs() < arrow_len
            }).min_by(|x, y| (dist(x.0, p) - x.1).abs().total_cmp(&(dist(y.0, p) - y.1).abs()))
        };
        let radial = |end: Point, circle: (Point, f64)| {
            let (c, r) = circle;
            // The point on the circle where the line meets it.
            let d = dist(c, end).max(1e-9);
            let tip = [c[0] + (end[0] - c[0]) / d * r, c[1] + (end[1] - c[1]) / d * r];
            let opposite = [2.0 * c[0] - tip[0], 2.0 * c[1] - tip[1]];
            let radius = text.trim_start().to_ascii_uppercase().starts_with('R');
            if radius {
                Shape::Dimension { kind: crate::dxf::DimensionKind::Radius, value: None, text: Some(text.clone()), at: Some(tip), from: Some(c), to: Some(tip), angle: 0.0, lines: None }
            } else {
                Shape::Dimension { kind: crate::dxf::DimensionKind::Diameter, value: None, text: Some(text.clone()), at: Some(tip), from: Some(tip), to: Some(opposite), angle: 0.0, lines: None }
            }
        };
        let shape = match pieces[k] {
            Piece::Dim(a, b) => match (radial_on(a, b), radial_on(b, a)) {
                // Across a circle, through its centre: its diameter (or radius, by its text).
                (Some(ca), Some(cb)) if dist(ca.0, cb.0) < 0.5 => radial(a, ca),
                (Some(c), None) => radial(a, c),
                (None, Some(c)) => radial(b, c),
                _ => {
                    let (fa, fb) = (foot(a), foot(b));
                    let d = [b[0] - a[0], b[1] - a[1]];
                    let angle = d[1].atan2(d[0]).to_degrees().rem_euclid(180.0);
                    let level = angle < 0.5 || angle > 179.5;
                    let upright = (angle - 90.0).abs() < 0.5;
                    let kind = if level || upright { crate::dxf::DimensionKind::Linear } else { crate::dxf::DimensionKind::Aligned };
                    Shape::Dimension { kind, value: None, text: Some(text.clone()), at: Some([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]), from: Some(fa), to: Some(fb), angle: if upright { 90.0 } else { 0.0 }, lines: None }
                }
            },
            Piece::Leader(tip, tail) => match radial_on(tip, tail) {
                Some(circle) => radial(tip, circle),
                None => continue,
            },
        };
        piece_used[k] = true;
        text_used[t] = true;
        out.push(Entity { shape, layer: DIMENSION_LAYER.to_string(), style: Style::Solid });
    }
    // Angles: an arc marked at both ends, with a number in degrees by it, measures the angle
    // between the two lines from its centre through its ends: the part's edges (or their
    // extension lines) that run that way, each by two points on it.
    let lines: Vec<([Point; 2], bool)> = entities.iter().filter_map(|e| match e.shape {
        Shape::Line { a, b } if dist(a, b) > 1e-6 => Some(([a, b], e.layer != DIMENSION_LAYER)),
        _ => None,
    }).collect();
    // The line through the centre nearest the arc's end in direction (the arc stops at its
    // arrowheads' bases, short of the lines by an arrowhead or so): the part's own edge first
    // (drawn or hidden), else an extension line; within 25 degrees.
    let along = |c: Point, end: Point| -> [Point; 2] {
        let want = (end[1] - c[1]).atan2(end[0] - c[0]);
        let turn = |l: &[Point; 2]| {
            let far = if dist(l[0], c) > dist(l[1], c) { l[0] } else { l[1] };
            let a = (far[1] - c[1]).atan2(far[0] - c[0]);
            let d = (a - want).rem_euclid(std::f64::consts::TAU);
            d.min(std::f64::consts::TAU - d)
        };
        let through = |l: &[Point; 2]| {
            let len = dist(l[0], l[1]);
            ((c[0] - l[0][0]) * (l[1][1] - l[0][1]) - (c[1] - l[0][1]) * (l[1][0] - l[0][0])).abs() / len < 0.5
        };
        lines
            .iter()
            .filter(|(l, _)| through(l) && turn(l) < 25f64.to_radians())
            .min_by(|x, y| y.1.cmp(&x.1).then(turn(&x.0).total_cmp(&turn(&y.0))))
            .map(|x| x.0)
            .unwrap_or([c, end])
    };
    let mut used_text = text_used;
    for &(c, a, b) in &marked.angles {
        let r = dist(c, a).max(1e-9);
        let m = [(a[0] + b[0]) / 2.0 - c[0], (a[1] + b[1]) / 2.0 - c[1]];
        let ml = (m[0] * m[0] + m[1] * m[1]).sqrt().max(1e-9);
        let mid = [c[0] + m[0] / ml * r, c[1] + m[1] / ml * r];
        let Some((t, _)) = texts
            .iter()
            .enumerate()
            .filter(|(t, text)| !used_text[*t] && text.2.contains('°'))
            .map(|(t, text)| (t, near(mid, text)))
            .filter(|(_, d)| *d < reach)
            .min_by(|x, y| x.1.total_cmp(&y.1))
        else {
            continue;
        };
        used_text[t] = true;
        let shape = Shape::Dimension { kind: crate::dxf::DimensionKind::Angular, value: None, text: Some(texts[t].2.clone()), at: Some(mid), from: None, to: None, angle: 0.0, lines: Some([along(c, a), along(c, b)]) };
        out.push(Entity { shape, layer: DIMENSION_LAYER.to_string(), style: Style::Solid });
    }
    out
}

/// Joins dashed lines a PDF drew as separate short strokes (as AutoCAD exports linetypes) into
/// one line each, styled by the pattern: even dashes hidden, long and short a centre line.
/// `only`: the layer dashes must be on (a scan's thin lines, when it has two weights).
fn join_dashes(entities: Vec<Entity>, fuzz: f64, only: Option<&str>) -> (Vec<Entity>, usize) {
    // Short solid lines, grouped by the infinite line they lie on.
    let lengths: Vec<f64> = entities.iter().filter_map(|e| match e.shape {
        Shape::Line { a, b } => Some(dist(a, b)),
        _ => None,
    }).collect();
    if lengths.is_empty() {
        return (entities, 0);
    }
    let longest = lengths.iter().cloned().fold(0.0, f64::max);
    // (Up to 8% of the longest: textbooks draw hidden lines in long dashes. A part's edge meets
    // others at both its ends, and is not taken for a dash however short.)
    let short = longest * 0.08;
    // A dash is touched at one end at most (a hidden line's first dash starts on the edge it
    // comes from): an outline edge meets other edges at both its corners, and an extension line
    // is crossed in its middle by its dimension line. Those are not dashes.
    // Short pieces (other dashes) may cross a dash; only longer lines count as touching it.
    let segs: Vec<(usize, [Point; 2])> = entities
        .iter()
        .enumerate()
        .filter(|(_, e)| !matches!(e.shape, Shape::Line { a, b } if dist(a, b) <= short))
        .flat_map(|(i, e)| crate::geom::segments(&e.shape).into_iter().map(move |s| (i, s)))
        .collect();
    // Short solid lines too, but only where one meets a dash's end end to end at a slant, at a
    // chamfered corner (a channel's small lip chamfer at the end of its edge): dashes never meet so.
    let corners: Vec<[Point; 2]> = entities
        .iter()
        .filter(|e| e.style == Style::Solid && e.layer != DIMENSION_LAYER)
        .filter_map(|e| match e.shape {
            Shape::Line { a, b } if dist(a, b) <= short && dist(a, b) > 1e-9 => Some([a, b]),
            _ => None,
        })
        .collect();
    let cornered = |a: Point, b: Point, end: Point| {
        let tol = 0.01f64.max(fuzz);
        let d = [b[0] - a[0], b[1] - a[1]];
        let len = dist(a, b).max(1e-12);
        corners.iter().any(|s| {
            let (p, q) = if dist(s[0], end) < tol { (s[0], s[1]) } else if dist(s[1], end) < tol { (s[1], s[0]) } else { return false };
            if dist(p, q) < 1e-9 || (dist(s[0], a) < tol && dist(s[1], b) < tol) || (dist(s[0], b) < tol && dist(s[1], a) < tol) {
                return false;
            }
            let e = [q[0] - p[0], q[1] - p[1]];
            let sin = (d[0] * e[1] - d[1] * e[0]).abs() / (len * dist(p, q));
            // (Oblique, a chamfer: a hidden line's dashes turn its square corners.)
            sin > 0.2 && sin < 0.95
        })
    };
    let touched = |i: usize, a: Point, b: Point| {
        let tol = 0.01f64.max(fuzz);
        let lo = [a[0].min(b[0]) - tol, a[1].min(b[1]) - tol];
        let hi = [a[0].max(b[0]) + tol, a[1].max(b[1]) + tol];
        let (mut at_a, mut at_b, mut middle) = (false, false, false);
        for &(j, s) in &segs {
            if j == i || s[0][0].max(s[1][0]) < lo[0] || s[0][0].min(s[1][0]) > hi[0] || s[0][1].max(s[1][1]) < lo[1] || s[0][1].min(s[1][1]) > hi[1] {
                continue;
            }
            if crate::geom::distance(s, [a, b]) >= tol {
                continue;
            }
            let near_a = crate::geom::distance(s, [a, a]) < tol;
            let near_b = crate::geom::distance(s, [b, b]) < tol;
            at_a |= near_a;
            at_b |= near_b;
            middle |= !near_a && !near_b;
        }
        // (Touched at both ends: an edge. Crossed in its middle: an extension line, or a long
        // dash a centre line crosses; told apart below by the dashes in line with it.)
        let at_a = at_a || cornered(a, b, a);
        let at_b = at_b || cornered(a, b, b);
        (at_a && at_b, middle)
    };
    let mut groups: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    for (i, e) in entities.iter().enumerate() {
        let Shape::Line { a, b } = e.shape else { continue };
        let len = dist(a, b);
        if e.style != Style::Solid || e.layer == DIMENSION_LAYER || only.is_some_and(|l| e.layer != l) || len > short || len < 1e-9 || touched(i, a, b).0 {
            continue;
        }
        let mut angle = (b[1] - a[1]).atan2(b[0] - a[0]);
        if angle < 0.0 {
            angle += std::f64::consts::PI;
        }
        if angle >= std::f64::consts::PI - 1e-9 {
            angle -= std::f64::consts::PI;
        }
        let offset = a[0] * -angle.sin() + a[1] * angle.cos();
        groups.entry(((angle * 1e4).round() as i64, (offset * 1e2).round() as i64)).or_default().push(i);
    }
    // Pieces crossed in their middle: a dash only as one of three or more in a run, the others
    // not crossed (a long dash a centre line crosses; an extension line stands alone, or in line
    // with others its dimension lines cross too).
    let crossed: Vec<bool> = entities.iter().enumerate().map(|(i, e)| matches!(e.shape, Shape::Line { a, b } if touched(i, a, b).1)).collect();
    let mut drop = vec![false; entities.len()];
    let mut joined = Vec::new();
    for members in groups.values() {
        if members.len() < 2 {
            continue;
        }
        // Along the line: each dash's span.
        let Shape::Line { a, b } = entities[members[0]].shape else { continue };
        let len = dist(a, b).max(1e-12);
        let dir = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let along = |p: Point| p[0] * dir[0] + p[1] * dir[1];
        let mut spans: Vec<(f64, f64, usize)> = members
            .iter()
            .map(|&i| {
                let Shape::Line { a, b } = entities[i].shape else { unreachable!() };
                let (s, t) = (along(a), along(b));
                (s.min(t), s.max(t), i)
            })
            .collect();
        spans.sort_by(|x, y| x.0.total_cmp(&y.0));
        // Runs of dashes with gaps no longer than their usual dash.
        let mut run: Vec<(f64, f64, usize)> = vec![spans[0]];
        let flush = |run: &mut Vec<(f64, f64, usize)>, joined: &mut Vec<Entity>, drop: &mut Vec<bool>| {
            if run.len() >= 2 {
                let dashes: Vec<f64> = run.iter().map(|s| s.1 - s.0).collect();
                let gaps: Vec<f64> = run.windows(2).map(|w| w[1].0 - w[0].1).collect();
                // The pattern shows in the dashes between the ends; the first and last are often
                // cut short. Two dashes alone are a short hidden line.
                let inner: &[f64] = if dashes.len() >= 3 { &dashes[1..dashes.len() - 1] } else { &dashes };
                let (lo, hi) = inner.iter().fold((f64::INFINITY, 0.0f64), |(l, h), d| (l.min(*d), h.max(*d)));
                // Two long pieces alone, a gap well under a fifth of either between them, are an
                // edge and the extension line in line beyond it, past the small gap drawings leave
                // between them (in a drawing of one weight they look alike): not dashes.
                let edge_and_extension = run.len() == 2 && gaps[0] < 0.2 * dashes[0].min(dashes[1]);
                if !edge_and_extension && gaps.iter().all(|g| *g > 0.0) && { let n = run.iter().filter(|s| crossed[s.2]).count(); n == 0 || (n == 1 && run.len() >= 3) } {
                    // A centre line's dots are short beside its dashes (a third of them or less),
                    // two at least between its ends; a hidden line's dashes are alike, though two
                    // can run together where another line crosses the gap between them.
                    let style = if inner.len() < 2 || lo > hi * 0.35 { Style::Hidden } else { Style::Centre };
                    let first = &entities[run[0].2];
                    let Shape::Line { a: p, .. } = first.shape else { unreachable!() };
                    let base = along(p);
                    let at = |s: f64| [p[0] + dir[0] * (s - base), p[1] + dir[1] * (s - base)];
                    joined.push(Entity { shape: Shape::Line { a: at(run[0].0), b: at(run.last().unwrap().1) }, layer: first.layer.clone(), style });
                    for s in run.iter() {
                        drop[s.2] = true;
                    }
                }
            }
            run.clear();
        };
        for &s in &spans[1..] {
            let last = *run.last().unwrap();
            // Gaps no longer than half as much again as the run's usual dash (the middle one):
            // not its longest, so a longer line in line with it (an extension line beside a
            // view) does not bridge the space to the next view's dashes.
            let mut lens: Vec<f64> = run.iter().map(|r| r.1 - r.0).chain(std::iter::once(s.1 - s.0)).collect();
            lens.sort_by(f64::total_cmp);
            let usual = lens[(lens.len() - 1) / 2];
            // (And three times the fuzz: thinning a scan's thick dashes shortens each by about a
            // line's width, and widens each gap as much.)
            if s.0 - last.1 <= usual * 1.5 + 3.0 * fuzz && s.0 > last.1 {
                run.push(s);
            } else {
                flush(&mut run, &mut joined, &mut drop);
                run.push(s);
            }
        }
        flush(&mut run, &mut joined, &mut drop);
    }
    let count = joined.len();
    (entities.into_iter().enumerate().filter(|(i, _)| !drop[*i]).map(|(_, e)| e).chain(joined).collect(), count)
}

/// Short centre lines often print as a single solid dash. A solid line is a centre line when it
/// runs through a circle's centre and past the circle on both sides, or lies midway between two
/// parallel hidden lines (a hole's sides seen side on) and runs past both their ends.
fn mark_centre_lines(entities: &mut [Entity], fuzz: f64) {
    let tol = 1e-3f64.max(fuzz);
    let circles: Vec<(Point, f64)> = entities.iter().filter_map(|e| match e.shape {
        Shape::Circle { centre, radius } => Some((centre, radius)),
        _ => None,
    }).collect();
    let hidden: Vec<(Point, Point)> = entities.iter().filter(|e| e.style == Style::Hidden).filter_map(|e| match e.shape {
        Shape::Line { a, b } => Some((a, b)),
        _ => None,
    }).collect();
    // Only hidden lines all but parallel to a line can be its sides: by direction, in degree
    // buckets. One long enough that a degree off would put its ends `tol` apart across the line
    // is in its own bucket alone; a shorter one could be off by more and still count, so it is
    // looked at for every line. (The same answers as looking at every pair, far fewer pairs.)
    let angle = |p: Point, q: Point| (q[1] - p[1]).atan2(q[0] - p[0]).to_degrees().rem_euclid(180.0);
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); 180];
    let mut always: Vec<usize> = Vec::new();
    for (i, &(p, q)) in hidden.iter().enumerate() {
        if dist(p, q) * 1f64.to_radians().sin() >= tol {
            buckets[(angle(p, q) as usize).min(179)].push(i);
        } else {
            always.push(i);
        }
    }
    for e in entities.iter_mut() {
        let Shape::Line { a, b } = e.shape else { continue };
        if e.style != Style::Solid || e.layer == DIMENSION_LAYER {
            continue;
        }
        let len = dist(a, b);
        if len < 1e-9 {
            continue;
        }
        let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        let dir = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let through_circle = circles.iter().any(|&(c, r)| dist(c, mid) < 1e-3 * r.max(1.0) + tol && len > 2.0 * r);
        let k = (angle(a, b) as usize).min(179);
        let mut near: Vec<usize> = [(k + 179) % 180, k, (k + 1) % 180].iter().flat_map(|&j| buckets[j].iter().copied()).chain(always.iter().copied()).collect();
        near.sort_unstable();
        near.dedup();
        let candidates: Vec<(Point, Point)> = near.iter().map(|&i| hidden[i]).collect();
        let between_hidden = candidates.iter().enumerate().any(|(i, &(p1, q1))| {
            candidates.iter().skip(i + 1).any(|&(p2, q2)| {
                // Both parallel to this line, on opposite sides at the same distance, and this line
                // running past both ends of both.
                let side = |p: Point| (p[0] - a[0]) * dir[1] - (p[1] - a[1]) * dir[0];
                let along = |p: Point| (p[0] - a[0]) * dir[0] + (p[1] - a[1]) * dir[1];
                let par = |p: Point, q: Point| (side(p) - side(q)).abs() < tol;
                let (s1, s2) = (side(p1), side(p2));
                par(p1, q1) && par(p2, q2) && s1.abs() > tol && (s1 + s2).abs() < tol.max(1e-3 * s1.abs())
                    && [p1, q1, p2, q2].iter().all(|&p| along(p) > 0.0 && along(p) < len)
            })
        });
        if through_circle || between_hidden {
            e.style = Style::Centre;
        }
    }
}

/// Extends each of the last `count` entities (lines joined from dashes) at either end to the
/// nearest edge its line meets within `reach`, when that end does not already touch one.
fn reach_edges(entities: &mut [Entity], count: usize, reach: f64) {
    let first = entities.len() - count;
    for k in first..entities.len() {
        let Shape::Line { a, b } = entities[k].shape else { continue };
        let len = dist(a, b);
        if len < 1e-9 {
            continue;
        }
        let dir = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        // Where the line through a and b crosses each other line: its distance along from a.
        let mut hits: Vec<f64> = Vec::new();
        for (j, e) in entities.iter().enumerate() {
            if j == k || e.layer == DIMENSION_LAYER {
                continue;
            }
            for seg in crate::geom::segments(&e.shape) {
                let (p, q) = (seg[0], seg[1]);
                let w = [q[0] - p[0], q[1] - p[1]];
                let den = dir[0] * w[1] - dir[1] * w[0];
                if den.abs() < 1e-9 {
                    continue;
                }
                let t = ((p[0] - a[0]) * w[1] - (p[1] - a[1]) * w[0]) / den;
                let u = ((p[0] - a[0]) * dir[1] - (p[1] - a[1]) * dir[0]) / den;
                if (-1e-9..=1.0 + 1e-9).contains(&u) {
                    hits.push(t);
                }
            }
        }
        let touches = |t: f64| hits.iter().any(|h| (h - t).abs() < 1e-6);
        let mut start = 0.0;
        let mut end = len;
        if !touches(0.0) {
            if let Some(t) = hits.iter().copied().filter(|t| *t < 0.0 && *t >= -reach).fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.max(t)))) {
                start = t;
            }
        }
        if !touches(len) {
            if let Some(t) = hits.iter().copied().filter(|t| *t > len && *t <= len + reach).fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.min(t)))) {
                end = t;
            }
        }
        entities[k].shape = Shape::Line { a: [a[0] + dir[0] * start, a[1] + dir[1] * start], b: [a[0] + dir[0] * end, a[1] + dir[1] * end] };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_circle_drawn_as_four_beziers_is_a_circle_again() {
        // The usual four-curve circle of radius 10 about (50, 50), as PDF writers draw it.
        let k = 10.0 * 0.5522847498;
        let c = [50.0, 50.0];
        let segs = vec![
            Seg::Curve([60.0, 50.0], [60.0, 50.0 + k], [50.0 + k, 60.0], [50.0, 60.0]),
            Seg::Curve([50.0, 60.0], [50.0 - k, 60.0], [40.0, 50.0 + k], [40.0, 50.0]),
            Seg::Curve([40.0, 50.0], [40.0, 50.0 - k], [50.0 - k, 40.0], [50.0, 40.0]),
            Seg::Curve([50.0, 40.0], [50.0 + k, 40.0], [60.0, 50.0 - k], [60.0, 50.0]),
        ];
        let file = File { objects: HashMap::default(), root: None };
        let mut run = Run { file: &file, out: Vec::new(), fills: 0, arrows: Vec::new(), fonts: HashMap::default() };
        run.stroke(&segs, Style::Solid, "0");
        assert_eq!(run.out.len(), 1);
        let Shape::Circle { centre, radius } = run.out[0].shape else { panic!("{:?}", run.out[0].shape) };
        assert!(dist(centre, c) < 1e-3 && (radius - 10.0).abs() < 1e-3);
        // Two of the curves alone are a half circle, from 0 to 180 degrees.
        run.out.clear();
        run.stroke(&segs[..2], Style::Solid, "0");
        let Shape::Arc { start, end, .. } = run.out[0].shape else { panic!() };
        assert!(start.abs() < 1e-3 && (end - 180.0).abs() < 1e-3, "{start} {end}");
    }

    #[test]
    fn dash_patterns() {
        assert_eq!(dash_style(&[]), Style::Solid);
        assert_eq!(dash_style(&[3.0, 2.0]), Style::Hidden);
        assert_eq!(dash_style(&[12.0, 3.0, 2.0, 3.0]), Style::Centre);
        assert_eq!(dash_style(&[12.0, 2.0, 2.0, 2.0, 2.0, 2.0]), Style::Phantom);
    }

    #[test]
    fn dashes_drawn_as_separate_strokes_join_into_a_hidden_line() {
        let mut entities = vec![Entity { shape: Shape::Line { a: [0.0, 0.0], b: [100.0, 0.0] }, layer: "0".into(), style: Style::Solid }];
        for k in 0..5 {
            let x = k as f64 * 5.0;
            entities.push(Entity { shape: Shape::Line { a: [x, 20.0], b: [x + 3.0, 20.0] }, layer: "0".into(), style: Style::Solid });
        }
        let (out, joined) = join_dashes(entities, 0.0, None);
        assert_eq!((out.len(), joined), (2, 1));
        assert!(out.iter().any(|e| e.style == Style::Hidden && e.shape == Shape::Line { a: [0.0, 20.0], b: [23.0, 20.0] }), "{out:?}");
    }

    #[test]
    fn an_edge_and_its_extension_line_beyond_a_small_gap_are_not_dashes() {
        // An edge 13 long, then 1 apart its extension line 9 long (in a drawing of one weight they
        // look alike): not a hidden line. Two long dashes with a hidden line's gap are.
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let entities = vec![line([0.0, 0.0], [300.0, 0.0]), line([10.0, 20.0], [10.0, 33.0]), line([10.0, 34.0], [10.0, 43.0]), line([50.0, 20.0], [50.0, 32.0]), line([50.0, 35.0], [50.0, 47.0])];
        let (out, joined) = join_dashes(entities, 0.0, None);
        assert_eq!(joined, 1);
        assert!(out.iter().any(|e| e.style == Style::Hidden && e.shape == Shape::Line { a: [50.0, 20.0], b: [50.0, 47.0] }), "{out:?}");
    }

    #[test]
    fn dimension_texts_and_others() {
        for t in ["100", "Ø8 THRU", "2X Ø8 THRU", "R5", ".375", "4X Ø.375", "M6", "6 X Ø5", "Ø11 4 DEEP", "45°"] {
            assert!(dimension_text(t), "{t}");
        }
        for t in ["1ST ANGLE PROJECTION", "SCALE 1:2", "THIRD ANGLE", "A3", "SHEET 1 OF 2"] {
            assert!(!dimension_text(t), "{t}");
        }
    }

    #[test]
    fn the_scale_note() {
        let t = |s: &str| vec![Entity { shape: Shape::Text { at: [0.0, 0.0], text: s.into() }, layer: "0".into(), style: Style::Solid }];
        assert_eq!(scale_note(&t("SCALE 1:2"), &[]), Some(2.0));
        assert_eq!(scale_note(&t("Scale: 2 : 1"), &[]), Some(0.5));
        assert_eq!(scale_note(&t("SCALE 1/5  SHEET 1 OF 1"), &[]), Some(5.0));
        assert_eq!(scale_note(&t("THIRD ANGLE PROJECTION"), &[]), None);
        // Creo's: the scale the views are drawn at, as a decimal.
        assert_eq!(scale_note(&t("SCALE 0.500"), &[]), Some(2.0));
        assert_eq!(scale_note(&t("SCALE 2.000"), &[]), Some(0.5));
        assert_eq!(scale_note(&t("SCALE 1"), &[]), None);
        // Read word by word: "SCALE" and its number after it; a title block's value a little
        // lower than its label.
        let w = |s: &str, x: f64, y: f64| Entity { shape: Shape::Text { at: [x, y], text: s.into() }, layer: "0".into(), style: Style::Solid };
        assert_eq!(scale_note(&[w("SCALE", 100.0, 50.0), w("0.700", 154.0, 50.0)], &[]), Some(1.0 / 0.7));
        assert_eq!(scale_note(&[w("SCALE", 100.0, 50.0), w("1.500", 132.0, 43.5)], &[]), Some(1.0 / 1.5));
        // Two notes, the views' and a pictorial's: the one the dimensions (in inches) agree with.
        // 14.22 in drawn 252.8 mm long is at 0.7.
        let notes = [w("SCALE 0.600", 400.0, 300.0), w("SCALE 0.700", 100.0, 50.0)];
        let mm = 14.22 * 25.4 * 0.7 / MM_PER_PT;
        let dim = Entity { shape: Shape::Dimension { kind: crate::dxf::DimensionKind::Linear, value: None, text: Some("14.22".into()), at: Some([150.0, 120.0]), from: Some([0.0, 100.0]), to: Some([mm, 100.0]), angle: 0.0, lines: None }, layer: "0".into(), style: Style::Solid };
        assert_eq!(scale_note(&notes, &[dim]), Some(1.0 / 0.7));
        assert_eq!(scale_note(&notes, &[]), None);
        // A detail's scale, under its label (or in it), is not the views'.
        assert_eq!(scale_note(&[w("DETAIL A", 100.0, 61.0), w("SCALE 1.500", 90.0, 50.0), w("SCALE 0.500", 300.0, 200.0)], &[]), Some(2.0));
        assert_eq!(scale_note(&[w("DETAIL B SCALE 2:1", 100.0, 50.0)], &[]), None);
    }

    fn linear(text: &str, paper_mm: f64) -> Entity {
        let len = paper_mm / MM_PER_PT;
        Entity {
            shape: Shape::Dimension { kind: crate::dxf::DimensionKind::Linear, value: None, text: Some(text.into()), at: None, from: Some([0.0, 0.0]), to: Some([len, 0.0]), angle: 0.0, lines: None },
            layer: DIMENSION_LAYER.into(),
            style: Style::Solid,
        }
    }

    #[test]
    fn a_dimension_line_broken_for_its_number_and_an_edge_an_arrow_lands_on() {
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        // A plate 100 x 50 (points), and a dimension from its left edge to x = 40, printed in two
        // halves with a gap at 15..25 for its number; its arrowheads at both ends.
        let mut es = vec![line([0.0, 0.0], [100.0, 0.0]), line([100.0, 0.0], [100.0, 50.0]), line([100.0, 50.0], [0.0, 50.0]), line([0.0, 50.0], [0.0, 0.0])];
        es.push(line([3.0, 25.0], [15.0, 25.0]));
        es.push(line([37.0, 25.0], [25.0, 25.0]));
        let arrows = [[[0.0, 24.0], [3.0, 26.0]], [[37.0, 24.0], [40.0, 26.0]]];
        let marked = mark_dimensions(&mut es, &arrows, 0.0, None);
        assert_eq!(marked.dims, vec![([0.0, 25.0], [40.0, 25.0])]);
        assert!(marked.leaders.is_empty());
        // The left edge, which the arrowhead lands on, stays the part's: it meets the plate's
        // other edges at both ends, as no extension line does.
        assert_eq!(es[3].layer, "0");
        assert!(marked.extensions.is_empty());
    }

    #[test]
    fn an_edge_meeting_a_rounded_end_is_no_extension_line() {
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        // An arm 100 long, 50 wide, its right end rounded (an arc), and a dimension of its width
        // drawn across it at x = 50, its arrowheads landing on the long edges.
        let mut es = vec![
            line([0.0, 0.0], [100.0, 0.0]),
            line([100.0, 50.0], [0.0, 50.0]),
            line([0.0, 50.0], [0.0, 0.0]),
            Entity { shape: Shape::Arc { centre: [100.0, 25.0], radius: 25.0, start: 270.0, end: 90.0 }, layer: "0".into(), style: Style::Solid },
            line([50.0, 3.0], [50.0, 47.0]),
        ];
        let arrows = [[[49.0, 0.0], [51.0, 3.0]], [[49.0, 47.0], [51.0, 50.0]]];
        let marked = mark_dimensions(&mut es, &arrows, 0.0, None);
        assert_eq!(marked.dims.len(), 1);
        // The long edges meet the arc at one end and the left edge at the other: the part's.
        assert_eq!(es[0].layer, "0");
        assert_eq!(es[1].layer, "0");
    }

    #[test]
    fn an_edge_in_two_pieces_ending_at_chamfers_is_no_dashed_line() {
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        // A channel's open side: its edge in two pieces with the opening between, each ending at
        // its lip's small chamfer, on a sheet with a long view (so the pieces are "short").
        let es = vec![
            line([0.0, 0.0], [800.0, 0.0]),
            line([14.0, 5.5], [14.0, 19.0]),
            line([14.0, 31.0], [14.0, 44.5]),
            line([14.0, 5.5], [13.5, 5.0]),
            line([14.0, 19.0], [13.8, 19.2]),
            line([14.0, 31.0], [13.8, 30.8]),
            line([14.0, 44.5], [13.5, 45.0]),
        ];
        let (out, _) = join_dashes(es, 0.0, None);
        let solid = out.iter().filter(|e| e.style == Style::Solid && matches!(e.shape, Shape::Line { a, b } if (a[0] - 14.0).abs() < 1e-9 && (b[0] - 14.0).abs() < 1e-9)).count();
        assert_eq!(solid, 2, "{out:?}");
    }

    #[test]
    fn a_small_dimension_with_its_arrowheads_outside() {
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        // A 5-wide plate edge dimensioned with the arrowheads outside: one line from x = 0 to 40
        // through both arrowheads, their tips at x = 15 and 20, pointing in at each other.
        let mut es = vec![line([0.0, 50.0], [40.0, 50.0])];
        let arrows = [[[9.0, 49.0], [15.0, 51.0]], [[20.0, 49.0], [26.0, 51.0]]];
        let marked = mark_dimensions(&mut es, &arrows, 0.0, None);
        assert_eq!(marked.dims, vec![([15.0, 50.0], [20.0, 50.0])]);
        assert_eq!(es[0].layer, DIMENSION_LAYER);
    }

    #[test]
    fn the_scale_from_the_dimensions() {
        // 100 drawn 50 long and 30 drawn 15 long: 1:2.
        assert_eq!(scale_from(&[linear("100", 50.0), linear("30", 15.0)], false), Some((2.0, false)));
        // Close to a usual scale is that scale.
        assert_eq!(scale_from(&[linear("100", 50.2), linear("30", 15.05)], false), Some((2.0, false)));
        // Inches at 1:2: 7.625 over 96.84 mm of paper, 2.005 over 25.46 mm.
        assert_eq!(scale_from(&[linear("7.625", 96.84), linear("2.005", 25.46)], false), Some((2.0 / 25.4, true)));
        assert_eq!(inches_to_mm("4X %%c.375 THRU"), "4X %%c9.525 THRU");
        assert_eq!(inches_to_mm("4.000"), "101.6");
        // Inches printed to fit the page, at no usual scale.
        let (s, inches) = scale_from(&[linear("5.75", 106.6), linear("1.15", 21.32)], false).unwrap();
        assert!(inches && (s * 25.4 - 1.37).abs() < 0.01, "{s}");
        // Dimensions that disagree, or only one, give none.
        assert_eq!(scale_from(&[linear("100", 50.0), linear("30", 30.0)], false), None);
        assert_eq!(scale_from(&[linear("100", 50.0)], false), None);
        // Most agree, one toleranced size and one misread number ("214" for 21.4) do not: the
        // most agree. Two of four agreeing is too few.
        let dims = [linear("15", 7.5), linear("18", 9.0), linear("20", 10.0), linear("30", 15.0), linear("25", 12.8), linear("214", 10.7)];
        assert_eq!(scale_from(&dims, false), Some((2.0, false)));
        assert_eq!(scale_from(&[linear("5.08", 6.35), linear("6.35", 6.35), linear("6.35", 6.35), linear("7.62", 6.35)], false), None);
    }

    #[test]
    fn a_scans_scale_from_most_of_its_dimensions() {
        // Read off a scan at 1:2, a pixel or two out, and two numbers paired with the wrong line:
        // the most that agree give the scale, rounded to the usual 1:2.
        let dims = [linear("100", 50.4), linear("60", 29.6), linear("40", 20.1), linear("25", 12.3), linear("10", 30.0), linear("90", 15.0)];
        assert_eq!(scale_from(&dims, true), Some((2.0, false)));
        // A figure drawn out of scale (each about 1:2.8, none usual): their middle.
        let r = scale_from(&[linear("90", 31.9), linear("110", 37.7), linear("75", 26.7)], true).unwrap().0;
        assert!((r - 2.82).abs() < 0.03, "{r}");
        // Two agreeing are not enough on a scan, nor a group no bigger than another.
        assert_eq!(scale_from(&[linear("100", 50.0), linear("30", 15.0)], true), None);
        assert_eq!(scale_from(&[linear("100", 50.0), linear("30", 15.0), linear("60", 30.0), linear("20", 20.0), linear("40", 40.0), linear("50", 50.0)], true), None);
    }

    #[test]
    fn sizes_snap_to_the_micrometre() {
        let k = MM_PER_PT;
        let Shape::Line { a, b } = scaled(Shape::Line { a: [0.0, 0.0], b: [60.000035 / k, 9.5249996 / k] }, k) else { panic!() };
        assert_eq!((a, b), ([0.0, 0.0], [60.0, 9.525]));
    }

    #[test]
    fn a_to_unicode_map() {
        let cmap = b"/CIDInit /ProcSet findresource begin 2 beginbfchar <0003> <0020> <0011> <002E> endbfchar \
                     1 beginbfrange <0013> <001C> <0030> endbfrange endcmap";
        let m = to_unicode(cmap);
        assert_eq!(m[&3], " ");
        assert_eq!(m[&0x11], ".");
        assert_eq!(m[&0x13], "0");
        assert_eq!(m[&0x1C], "9");
    }
}
#[cfg(test)]
mod debug {
    #[test]
    fn the_page_with_the_views_is_read_and_an_angle_is_rebuilt() {
        let dir = format!("{}/tests/drawings/pdf", env!("CARGO_MANIFEST_DIR"));
        // A cover sheet, then the plate: page 2 is read, unless page 1 is picked.
        let bytes = std::fs::read(format!("{dir}/two-page-plate.pdf")).unwrap();
        let (_, info) = super::read(&bytes, None).unwrap();
        assert_eq!((info.page, info.pages, info.page_source), (2, 2, super::PageSource::Most));
        let (_, info) = super::read(&bytes, Some(1)).unwrap();
        assert_eq!((info.page, info.page_source), (1, super::PageSource::Given));
        assert!(super::read(&bytes, Some(3)).is_err());
        // The countersunk block's 90 degrees, between its cone's two sides.
        let bytes = std::fs::read(format!("{dir}/countersunk-block.pdf")).unwrap();
        let (d, _) = super::read(&bytes, None).unwrap();
        let angle = d.entities.iter().find_map(|e| match &e.shape {
            crate::dxf::Shape::Dimension { kind: crate::dxf::DimensionKind::Angular, text, lines: Some(lines), .. } => Some((text.clone(), *lines)),
            _ => None,
        });
        let (text, lines) = angle.expect("an angle");
        assert_eq!(text.as_deref(), Some("90°"));
        let dir = |l: [crate::dxf::Point; 2]| (l[1][1] - l[0][1]).atan2(l[1][0] - l[0][0]).to_degrees().rem_euclid(180.0);
        let between = (dir(lines[0]) - dir(lines[1])).abs();
        assert!((between - 90.0).abs() < 0.5, "{between}");
    }

    #[test]
    #[ignore]
    fn dump() {
        let name = std::env::var("PDF").unwrap();
        let bytes = std::fs::read(format!("{}/tests/drawings/pdf/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let (d, _) = super::read(&bytes, None).unwrap();
        let json: Vec<serde_json::Value> = d.entities.iter().filter_map(|e| {
            let kind = match &e.shape {
                crate::dxf::Shape::Line { a, b } => serde_json::json!({"line": [a, b]}),
                crate::dxf::Shape::Circle { centre, radius } => serde_json::json!({"circle": [centre, radius]}),
                crate::dxf::Shape::Arc { centre, radius, start, end } => serde_json::json!({"arc": [centre, radius, start, end]}),
                _ => return None,
            };
            Some(serde_json::json!({"shape": kind, "layer": e.layer, "style": format!("{:?}", e.style)}))
        }).collect();
        std::fs::write("/tmp/scan-entities.json", serde_json::to_string(&json).unwrap()).unwrap();
        for e in &d.entities {
            if let crate::dxf::Shape::Text { .. } = e.shape { continue }
            let r = |v: f64| (v * 100.0).round() / 100.0;
            let s = match &e.shape {
                crate::dxf::Shape::Line { a, b } => format!("line ({},{})-({},{})", r(a[0]), r(a[1]), r(b[0]), r(b[1])),
                crate::dxf::Shape::Circle { centre, radius } => format!("circle ({},{}) r{}", r(centre[0]), r(centre[1]), r(*radius)),
                other => format!("{other:?}").chars().take(400).collect(),
            };
            println!("{:>15} {:?} {s}", e.layer, e.style);
        }
    }
}
