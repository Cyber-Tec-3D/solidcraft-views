//! Lettering drawn as strokes. Some programs print every character as lines and arcs, with no
//! text in the PDF at all (a CAD program's stroke font): the numbers are read off the strokes as
//! a scan's are, and become text; the strokes they were drawn with are taken out of the drawing.
//!
//! 1. Strokes that could be lettering: solid, in a run of strokes joined end to end under 10 mm
//!    on the paper (a curve printed as many short lines is one run, a circle as big as it is),
//!    and not part of the drawing's other lines (a character's strokes meet only each other,
//!    or touch a line at a point or two where printed over it).
//! 2. Characters (strokes within 0.6 mm of each other) are grouped into lines of lettering
//!    (characters within six tenths of their size of each other), each line drawn into a small
//!    picture of its own with its characters about 4 mm tall at 10 pixels a millimetre, and the
//!    picture read by `ocr::numbers`, as a scan's numbers are.
//!    The words the scan reader knows ("THIRD ANGLE PROJECTION", "6 THK") are read too, whole,
//!    and the words of one level line joined into one text.
//! 3. A number read for certain becomes text where it was; the strokes inside it are dropped. A
//!    point in front of it (".53") and a degree sign after it ("15°"), which the reader does not
//!    take there, are found by their place and size and read with it.

use crate::dxf::{Entity, Point, Shape, Style};
use crate::map::HashMap;

use super::MM_PER_PT;

/// Pixels a millimetre the strokes are drawn at, to be read.
const PX_PER_MM: f64 = 10.0;

/// A word read off the strokes, in points on the paper.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Read {
    pub text: String,
    pub centre: Point,
    /// Its characters' height, points.
    pub height: f64,
    /// The direction it reads in, degrees anticlockwise from left to right.
    pub angle: f64,
}

/// Reads the numbers drawn as strokes among `out` (in points on the paper): each becomes text
/// where it was, and its strokes are taken out. Nothing is done when the page has numbers as text
/// already (its lettering is text). Returns the words read.
pub(crate) fn read(out: &mut Vec<Entity>) -> Vec<Read> {
    let has_text = out.iter().any(|e| matches!(&e.shape, Shape::Text { text, .. } if super::dimension_text(text)));
    if has_text {
        return Vec::new();
    }
    let candidates = candidates(out);
    if candidates.is_empty() {
        return Vec::new();
    }
    let groups = groups(out, &candidates);
    let mut words: Vec<(Read, [f64; 4])> = Vec::new();
    for group in groups {
        words.extend(read_group(out, &group));
    }
    if words.is_empty() {
        return Vec::new();
    }
    // Words of one line, level and a word's space apart ("THIRD" "ANGLE" "PROJECTION" read as
    // groups of their own), are one text, as the note reads.
    words.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
    let mut merged: Vec<(Read, [f64; 4])> = Vec::new();
    for (w, b) in words {
        let join = merged.iter_mut().rev().find(|(m, mb)| {
            let h = m.height.max(w.height);
            // (Two numbers side by side are two dimensions' numbers, not a line of words.)
            let words = m.text.chars().any(|c| c.is_ascii_alphabetic()) || w.text.chars().any(|c| c.is_ascii_alphabetic());
            words && m.angle.abs() < 5.0 && w.angle.abs() < 5.0 && (m.centre[1] - w.centre[1]).abs() < 0.4 * h && (0.0..1.5 * h).contains(&(b[0] - mb[2])) && (m.height / w.height).max(w.height / m.height) < 1.5
        });
        match join {
            Some((m, mb)) => {
                m.text = format!("{} {}", m.text, w.text);
                *mb = [mb[0].min(b[0]), mb[1].min(b[1]), mb[2].max(b[2]), mb[3].max(b[3])];
                m.centre = [(mb[0] + mb[2]) / 2.0, (mb[1] + mb[3]) / 2.0];
            }
            None => merged.push((w, b)),
        }
    }
    let mut words = merged;
    // A point before a number (".53", as inch drawings write a fraction): the reader takes a
    // point only between digits, so it is found here, a dot at the foot of the line just before
    // the first digit, and the number is read with it.
    // (The characters' boxes: strokes joined, a ring printed as many short lines one box.)
    let stroke_boxes: Vec<[f64; 4]> = candidates.iter().map(|&k| bounds(&out[k].shape)).collect();
    let dots: Vec<[f64; 4]> = join(&stroke_boxes, |_| 0.05 / MM_PER_PT)
        .iter()
        .map(|c| c.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, &i| {
            let s = stroke_boxes[i];
            [b[0].min(s[0]), b[1].min(s[1]), b[2].max(s[2]), b[3].max(s[3])]
        }))
        .collect();
    let mut pointed: Vec<(usize, [f64; 4])> = Vec::new();
    for (n, (w, b)) in words.iter_mut().enumerate() {
        if w.text.contains('.') || !w.text.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let (u, v) = {
            let a = w.angle.to_radians();
            ([a.cos(), a.sin()], [-a.sin(), a.cos()])
        };
        let along = |p: Point| (p[0] - w.centre[0]) * u[0] + (p[1] - w.centre[1]) * u[1];
        let across = |p: Point| (p[0] - w.centre[0]) * v[0] + (p[1] - w.centre[1]) * v[1];
        let corners = [[b[0], b[1]], [b[2], b[1]], [b[0], b[3]], [b[2], b[3]]];
        let start = corners.iter().map(|&p| along(p)).fold(f64::INFINITY, f64::min);
        let h = w.height;
        let dot = dots.iter().find(|d| {
            let size = (d[2] - d[0]).max(d[3] - d[1]);
            let c = [(d[0] + d[2]) / 2.0, (d[1] + d[3]) / 2.0];
            size < 0.3 * h && (start - 0.8 * h..start).contains(&along(c)) && (across(c) + 0.5 * h).abs() < 0.25 * h
        });
        if let Some(d) = dot {
            w.text = format!("0.{}", w.text);
            *b = [b[0].min(d[0]), b[1].min(d[1]), b[2].max(d[2]), b[3].max(d[3])];
            pointed.push((n, *d));
        }
    }
    // A whole number just before that point, on the same line, is the number's own ("5" and
    // ".75" read apart are 5.75): joined.
    let mut gone = vec![false; words.len()];
    for &(n, d) in &pointed {
        let (h, level, angle) = (words[n].0.height, words[n].0.centre[1], words[n].0.angle);
        if angle.abs() >= 5.0 {
            continue;
        }
        let before = (0..words.len()).find(|&m| {
            let (w, b) = &words[m];
            m != n
                && !gone[m]
                && w.angle.abs() < 5.0
                && !w.text.contains('.')
                && w.text.chars().all(|c| c.is_ascii_digit())
                && (w.centre[1] - level).abs() < 0.4 * h
                && (-0.1 * h..0.6 * h).contains(&(d[0] - b[2]))
        });
        if let Some(m) = before {
            let whole = words[m].0.text.clone();
            let bm = words[m].1;
            let (w, b) = &mut words[n];
            w.text = format!("{whole}{}", &w.text[1..]);
            *b = [b[0].min(bm[0]), b[1].min(bm[1]), b[2].max(bm[2]), b[3].max(bm[3])];
            w.centre = [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
            gone[m] = true;
        }
    }
    let mut k = 0;
    words.retain(|_| {
        k += 1;
        !gone[k - 1]
    });
    // A degree sign after a number ("15°"): a small ring at the top of the line just after it.
    // Without it, an angle would be read as a length.
    for (w, b) in &mut words {
        if w.text.ends_with('°') {
            continue;
        }
        let (u, v) = {
            let a = w.angle.to_radians();
            ([a.cos(), a.sin()], [-a.sin(), a.cos()])
        };
        let along = |p: Point| (p[0] - w.centre[0]) * u[0] + (p[1] - w.centre[1]) * u[1];
        let across = |p: Point| (p[0] - w.centre[0]) * v[0] + (p[1] - w.centre[1]) * v[1];
        let corners = [[b[0], b[1]], [b[2], b[1]], [b[0], b[3]], [b[2], b[3]]];
        let end = corners.iter().map(|&p| along(p)).fold(f64::NEG_INFINITY, f64::max);
        let h = w.height;
        let ring = dots.iter().find(|d| {
            let size = (d[2] - d[0]).max(d[3] - d[1]);
            let c = [(d[0] + d[2]) / 2.0, (d[1] + d[3]) / 2.0];
            let round = (d[2] - d[0]) / (d[3] - d[1]).max(1e-9);
            (0.15 * h..0.4 * h).contains(&size) && (0.75..1.34).contains(&round) && (end - 0.3 * h..end + 0.8 * h).contains(&along(c)) && (across(c) - 0.35 * h).abs() < 0.25 * h
        });
        if let Some(d) = ring {
            w.text.push('°');
            *b = [b[0].min(d[0]), b[1].min(d[1]), b[2].max(d[2]), b[3].max(d[3])];
        }
    }
    // The strokes inside a word read are its own: dropped.
    let inside = |b: [f64; 4], w: &[f64; 4]| b[0] >= w[0] && b[1] >= w[1] && b[2] <= w[2] && b[3] <= w[3];
    let mut drop = vec![false; out.len()];
    for &k in &candidates {
        let b = bounds(&out[k].shape);
        if words.iter().any(|(_, w)| inside(b, w)) {
            drop[k] = true;
        }
    }
    let mut k = 0;
    out.retain(|_| {
        k += 1;
        !drop[k - 1]
    });
    for (w, _) in &words {
        // As text from the PDF is placed: from its left end, its span guessed from its length.
        let span = w.text.chars().count() as f64 * 0.6 * 10.0;
        out.push(Entity { shape: Shape::Text { at: [w.centre[0] - span / 2.0, w.centre[1]], text: w.text.clone() }, layer: "0".into(), style: Style::Solid });
    }
    words.into_iter().map(|(w, _)| w).collect()
}

/// A shape's box: x0, y0, x1, y1.
fn bounds(shape: &Shape) -> [f64; 4] {
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for s in crate::geom::segments(shape) {
        for p in s {
            b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
        }
    }
    b
}

/// A shape's ends (none for a circle or a closed polyline).
pub(crate) fn ends(shape: &Shape) -> Vec<Point> {
    match shape {
        Shape::Line { a, b } => vec![*a, *b],
        Shape::Polyline { vertices, closed: false } if !vertices.is_empty() => vec![vertices[0].0, vertices[vertices.len() - 1].0],
        Shape::Arc { .. } => {
            let segs = crate::geom::segments(shape);
            match (segs.first(), segs.last()) {
                (Some(f), Some(l)) => vec![f[0], l[1]],
                _ => Vec::new(),
            }
        }
        _ => Vec::new(),
    }
}

/// The entities that could be strokes of a character: solid, in a run of strokes joined end to
/// end that is under 10 mm (a curve printed as many short lines is one run, a circle's as long as the
/// circle), and not meeting any line that cannot be.
fn candidates(out: &[Entity]) -> Vec<usize> {
    let most = 10.0 / MM_PER_PT;
    let drawn = |e: &Entity| e.style == Style::Solid && matches!(e.shape, Shape::Line { .. } | Shape::Arc { .. } | Shape::Circle { .. } | Shape::Polyline { .. });
    // Runs: strokes whose ends meet (within 0.02 mm), on a grid of ends.
    let same = 0.02 / MM_PER_PT;
    let key = |p: Point| ((p[0] / same).round() as i64, (p[1] / same).round() as i64);
    let mut at_end: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    let mut parent: Vec<usize> = (0..out.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for (k, e) in out.iter().enumerate() {
        if !drawn(e) {
            continue;
        }
        for p in ends(&e.shape) {
            let (x, y) = key(p);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    if let Some(v) = at_end.get(&(x + dx, y + dy)) {
                        for &j in v {
                            let (a, b) = (root(&mut parent, k), root(&mut parent, j));
                            if a != b {
                                parent[a] = b;
                            }
                        }
                    }
                }
            }
            at_end.entry((x, y)).or_default().push(k);
        }
    }
    let mut run_box: HashMap<usize, [f64; 4]> = HashMap::default();
    for (k, e) in out.iter().enumerate() {
        if !drawn(e) {
            continue;
        }
        let r = root(&mut parent, k);
        let b = bounds(&e.shape);
        let rb = run_box.entry(r).or_insert([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY]);
        *rb = [rb[0].min(b[0]), rb[1].min(b[1]), rb[2].max(b[2]), rb[3].max(b[3])];
    }
    let short: Vec<bool> = (0..out.len())
        .map(|k| {
            drawn(&out[k]) && {
                let b = run_box[&root(&mut parent, k)];
                b[0].is_finite() && (b[2] - b[0]).max(b[3] - b[1]) < most
            }
        })
        .collect();
    // The other lines, on a grid, for a run that meets one to be left alone.
    let touch = 0.05 / MM_PER_PT;
    let cell = 1.0 / MM_PER_PT;
    let key = |p: Point| ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<[Point; 2]>> = HashMap::default();
    for (k, e) in out.iter().enumerate() {
        if short[k] || matches!(e.shape, Shape::Text { .. } | Shape::Other(_) | Shape::Dimension { .. }) {
            continue;
        }
        for s in crate::geom::segments(&e.shape) {
            // Each segment in every cell its box covers (long lines are split into a cell's
            // length first, so this stays near the length of the lines).
            let len = ((s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1]) / cell).ceil().max(1.0) as usize;
            for i in 0..len {
                let t0 = i as f64 / len as f64;
                let t1 = (i + 1) as f64 / len as f64;
                let a = [s[0][0] + (s[1][0] - s[0][0]) * t0, s[0][1] + (s[1][1] - s[0][1]) * t0];
                let b = [s[0][0] + (s[1][0] - s[0][0]) * t1, s[0][1] + (s[1][1] - s[0][1]) * t1];
                let (ka, kb) = (key(a), key(b));
                for x in ka.0.min(kb.0)..=ka.0.max(kb.0) {
                    for y in ka.1.min(kb.1)..=ka.1.max(kb.1) {
                        grid.entry((x, y)).or_default().push([a, b]);
                    }
                }
            }
        }
    }
    let meets = |p: Point| {
        let (cx, cy) = key(p);
        (cx - 1..=cx + 1).any(|x| (cy - 1..=cy + 1).any(|y| grid.get(&(x, y)).is_some_and(|v| v.iter().any(|s| crate::geom::distance(*s, [p, p]) < touch))))
    };
    // A run whose ends meet other lines is part of them (a small step of a view, its lines
    // ending on the outline), all of it: most of a run of one or two strokes, or a third of a
    // longer one's. (A character can touch a line where it is printed over it: a few ends.)
    let mut runs_meeting: HashMap<usize, (usize, usize)> = HashMap::default();
    for k in 0..out.len() {
        if !short[k] {
            continue;
        }
        let r = root(&mut parent, k);
        let e = ends(&out[k].shape);
        let m = e.iter().filter(|&&p| meets(p)).count();
        let c = runs_meeting.entry(r).or_insert((0, 0));
        *c = (c.0 + m, c.1 + e.len());
    }
    let part_of_lines = |(m, n): (usize, usize)| if n <= 4 { m > 0 } else { 3 * m > n };
    let runs_meeting: HashMap<usize, bool> = runs_meeting.into_iter().map(|(r, c)| (r, part_of_lines(c))).collect();
    (0..out.len()).filter(|&k| short[k] && !runs_meeting[&root(&mut parent, k)]).collect()
}

/// The candidates in groups, one a line of lettering: first the strokes of each character
/// (within 0.6 mm of each other), then characters within six tenths of the bigger one's size
/// of each other (the characters of a number, its point), however big they are printed.
fn groups(out: &[Entity], candidates: &[usize]) -> Vec<Vec<usize>> {
    let boxes: Vec<[f64; 4]> = candidates.iter().map(|&k| bounds(&out[k].shape)).collect();
    let touch = 0.6 / MM_PER_PT;
    let chars = join(&boxes, |_| touch);
    let char_boxes: Vec<[f64; 4]> = chars
        .iter()
        .map(|c| c.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, &i| {
            let s = boxes[i];
            [b[0].min(s[0]), b[1].min(s[1]), b[2].max(s[2]), b[3].max(s[3])]
        }))
        .collect();
    let size = |b: &[f64; 4]| (b[2] - b[0]).max(b[3] - b[1]);
    let most = 8.0 / MM_PER_PT;
    let lines = join(&char_boxes, |b| (0.6 * size(b)).min(most));
    lines.into_iter().map(|l| l.into_iter().flat_map(|c| chars[c].iter().map(|&i| candidates[i])).collect()).collect()
}

/// Boxes joined into groups: two are joined when they come within the bigger of their reaches.
fn join(boxes: &[[f64; 4]], reach: impl Fn(&[f64; 4]) -> f64) -> Vec<Vec<usize>> {
    let reaches: Vec<f64> = boxes.iter().map(&reach).collect();
    let cell = reaches.iter().copied().fold(1.0, f64::max) * 2.0;
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    for (i, b) in boxes.iter().enumerate() {
        for x in (b[0] / cell).floor() as i64..=(b[2] / cell).floor() as i64 {
            for y in (b[1] / cell).floor() as i64..=(b[3] / cell).floor() as i64 {
                grid.entry((x, y)).or_default().push(i);
            }
        }
    }
    let mut parent: Vec<usize> = (0..boxes.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for (i, b) in boxes.iter().enumerate() {
        // (Far enough for any box's reach: the biggest is at most half a cell.)
        let r = cell / 2.0;
        for x in ((b[0] - r) / cell).floor() as i64..=((b[2] + r) / cell).floor() as i64 {
            for y in ((b[1] - r) / cell).floor() as i64..=((b[3] + r) / cell).floor() as i64 {
                let Some(near) = grid.get(&(x, y)) else { continue };
                for &j in near {
                    if j <= i {
                        continue;
                    }
                    let c = boxes[j];
                    let reach = reaches[i].max(reaches[j]);
                    let close = c[0] - reach <= b[2] && b[0] - reach <= c[2] && c[1] - reach <= b[3] && b[1] - reach <= c[3];
                    if close {
                        let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
                        if ri != rj {
                            parent[ri] = rj;
                        }
                    }
                }
            }
        }
    }
    let mut by_root: HashMap<usize, Vec<usize>> = HashMap::default();
    let mut order = Vec::new();
    for i in 0..boxes.len() {
        let r = root(&mut parent, i);
        let entry = by_root.entry(r).or_default();
        if entry.is_empty() {
            order.push(r);
        }
        entry.push(i);
    }
    order.into_iter().map(|r| by_root.remove(&r).unwrap_or_default()).collect()
}

/// A group's strokes drawn into a picture and read: the numbers read for certain, each with its
/// box in points.
fn read_group(out: &[Entity], group: &[usize]) -> Vec<(Read, [f64; 4])> {
    // A point before the first character (".53") is left out: the reader takes a point only
    // between digits, and would not read the number at all. It is put back once the number is
    // read.
    let boxes: Vec<[f64; 4]> = group.iter().map(|&k| bounds(&out[k].shape)).collect();
    let chars = join(&boxes, |_| 0.6 / MM_PER_PT);
    let char_box = |c: &Vec<usize>| c.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, &i| {
        let s = boxes[i];
        [b[0].min(s[0]), b[1].min(s[1]), b[2].max(s[2]), b[3].max(s[3])]
    });
    let cboxes: Vec<[f64; 4]> = chars.iter().map(char_box).collect();
    let size = |b: &[f64; 4]| (b[2] - b[0]).max(b[3] - b[1]);
    let tallest = cboxes.iter().map(size).fold(0.0, f64::max);
    let mut leading = vec![false; group.len()];
    for (c, cb) in chars.iter().zip(&cboxes) {
        if size(cb) >= 0.3 * tallest {
            continue;
        }
        let others = cboxes.iter().filter(|o| size(o) >= 0.3 * tallest);
        let (left, below) = others.fold((true, true), |(l, b), o| (l && cb[2] < o[0], b && cb[3] < o[1]));
        if left || below {
            for &i in c {
                leading[i] = true;
            }
        }
    }
    let segs: Vec<[Point; 2]> = group.iter().enumerate().filter(|(i, _)| !leading[*i]).flat_map(|(_, &k)| crate::geom::segments(&out[k].shape)).collect();
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for s in &segs {
        for p in s {
            b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
        }
    }
    // A group too small to be a character, or too big to be a line of them (a circle drawn in
    // short pieces), is not read.
    let (short_side, long_side) = ((b[3] - b[1]).min(b[2] - b[0]), (b[3] - b[1]).max(b[2] - b[0]));
    if long_side * MM_PER_PT < 1.2 || short_side * MM_PER_PT > 9.0 || long_side * MM_PER_PT > 80.0 {
        return Vec::new();
    }
    // Drawn with its characters about 4 mm tall, whatever size they are printed: a row of them
    // is as tall as the group's short side; one or two characters, as tall as fits.
    // (A group as thin as a single straight stroke, a 1 or a dash: as tall as fits.)
    // (A line of characters is over a millimetre tall; a single straight stroke is a hair across.)
    let row = long_side / short_side.max(1e-9) >= 2.5 && short_side * MM_PER_PT >= 1.0;
    let px_per_pt = if row { 4.0 * PX_PER_MM / short_side } else { (4.0 * PX_PER_MM / short_side.max(1e-9)).min(8.0 * PX_PER_MM / long_side) };
    let margin = 4.0;
    let (wf, hf) = ((b[2] - b[0]) * px_per_pt + 2.0 * margin + 1.0, (b[3] - b[1]) * px_per_pt + 2.0 * margin + 1.0);
    if !(wf * hf <= 2_000_000.0) {
        return Vec::new();
    }
    let (w, h) = (wf.ceil() as usize, hf.ceil() as usize);
    // Pixels: x from the left, y down from the top, as a scan's.
    let to_px = |p: Point| [(p[0] - b[0]) * px_per_pt + margin, (b[3] - p[1]) * px_per_pt + margin];
    let mut ink = vec![false; w * h];
    // A pen 0.3 mm wide, at that size.
    let r = 0.15 * PX_PER_MM;
    for s in &segs {
        let (p, q) = (to_px(s[0]), to_px(s[1]));
        let len = (q[0] - p[0]).hypot(q[1] - p[1]);
        let steps = (len * 2.0).ceil().max(1.0) as usize;
        for i in 0..=steps {
            let t = i as f64 / steps as f64;
            let (x, y) = (p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t);
            let (x0, x1) = ((x - r).floor().max(0.0) as usize, ((x + r).ceil() as usize).min(w - 1));
            let (y0, y1) = ((y - r).floor().max(0.0) as usize, ((y + r).ceil() as usize).min(h - 1));
            for yy in y0..=y1 {
                for xx in x0..=x1 {
                    let (dx, dy) = (xx as f64 + 0.5 - x, yy as f64 + 0.5 - y);
                    if dx * dx + dy * dy <= r * r + 0.25 {
                        ink[yy * w + xx] = true;
                    }
                }
            }
        }
    }
    let pt_per_px = 1.0 / px_per_pt;
    let mut found: Vec<crate::ocr::Word> = crate::ocr::numbers(&ink, &[], 0, w, h, PX_PER_MM).into_iter().filter(|wd| wd.sure && wd.text.chars().any(|c| c.is_ascii_digit())).collect();
    // The words the reader takes ("THIRD ANGLE PROJECTION", "6 THK"), read whole, where the
    // line has one (a line of numbers alone is read above).
    found.extend(crate::ocr::notes(&ink, w, h, PX_PER_MM).into_iter().filter(|wd| wd.text.chars().any(|c| c.is_ascii_alphabetic())));
    found
        .into_iter()
        .map(|wd| {
            let centre = [b[0] + (wd.centre[0] - margin) * pt_per_px, b[3] - (wd.centre[1] - margin) * pt_per_px];
            let mut bx = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
            for p in &wd.boxes {
                let (x0, x1) = (b[0] + (p[0] - margin) * pt_per_px, b[0] + (p[2] + 1.0 - margin) * pt_per_px);
                let (y0, y1) = (b[3] - (p[3] + 1.0 - margin) * pt_per_px, b[3] - (p[1] - margin) * pt_per_px);
                bx = [bx[0].min(x0), bx[1].min(y0), bx[2].max(x1), bx[3].max(y1)];
            }
            // (Grown by a pen's width, so its own strokes are inside.)
            let pen = 0.3 * PX_PER_MM * pt_per_px;
            let bx = [bx[0] - pen, bx[1] - pen, bx[2] + pen, bx[3] + pen];
            (Read { text: wd.text, centre, height: wd.height * pt_per_px, angle: wd.angle }, bx)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(a: Point, b: Point) -> Entity {
        Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid }
    }

    /// Digits drawn with a stroke font, as a CAD program prints them, `h` points tall from
    /// `at`: strokes for 0 to 9 on a 4 x 6 grid.
    fn stroked(text: &str, at: Point, h: f64) -> Vec<Entity> {
        let u = h / 6.0;
        let mut out = Vec::new();
        let mut x = at[0];
        for ch in text.chars() {
            let p = |gx: f64, gy: f64| [x + gx * u, at[1] + gy * u];
            let poly: Vec<Vec<(f64, f64)>> = match ch {
                '1' => vec![vec![(1.0, 5.0), (2.0, 6.0), (2.0, 0.0)]],
                '2' => vec![vec![(0.0, 5.0), (1.0, 6.0), (3.0, 6.0), (4.0, 5.0), (4.0, 4.0), (0.0, 0.0), (4.0, 0.0)]],
                '3' => vec![vec![(0.0, 6.0), (4.0, 6.0), (2.0, 3.5), (3.0, 3.5), (4.0, 2.5), (4.0, 1.0), (3.0, 0.0), (1.0, 0.0), (0.0, 1.0)]],
                '4' => vec![vec![(3.0, 0.0), (3.0, 6.0), (0.0, 2.0), (4.0, 2.0)]],
                '5' => vec![vec![(4.0, 6.0), (0.0, 6.0), (0.0, 3.5), (3.0, 3.5), (4.0, 2.5), (4.0, 1.0), (3.0, 0.0), (0.0, 0.0)]],
                '.' => vec![vec![(0.0, 0.0), (0.6, 0.0), (0.6, 0.6), (0.0, 0.6), (0.0, 0.0)]],
                '0' => vec![vec![(1.0, 0.0), (3.0, 0.0), (4.0, 1.0), (4.0, 5.0), (3.0, 6.0), (1.0, 6.0), (0.0, 5.0), (0.0, 1.0), (1.0, 0.0)]],
                _ => vec![],
            };
            for pl in poly {
                for w in pl.windows(2) {
                    out.push(line(p(w[0].0, w[0].1), p(w[1].0, w[1].1)));
                }
            }
            x += if ch == '.' { 2.0 * u } else { 5.5 * u };
        }
        out
    }

    #[test]
    fn numbers_drawn_as_strokes_become_text() {
        // A plate's outline, and "40" and "250" drawn as strokes 3.5 mm tall beside it.
        let h = 3.5 / MM_PER_PT;
        let mut out = vec![line([0.0, 0.0], [200.0, 0.0]), line([200.0, 0.0], [200.0, 100.0]), line([200.0, 100.0], [0.0, 100.0]), line([0.0, 100.0], [0.0, 0.0])];
        out.extend(stroked("40", [90.0, 110.0], h));
        out.extend(stroked("250", [220.0, 40.0], h));
        let words = read(&mut out);
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, ["40", "250"], "{words:?}");
        // The outline stays; the strokes are gone; the numbers are text.
        let lines = out.iter().filter(|e| matches!(e.shape, Shape::Line { .. })).count();
        assert_eq!(lines, 4);
        assert_eq!(out.iter().filter(|e| matches!(e.shape, Shape::Text { .. })).count(), 2);
    }

    #[test]
    fn a_whole_number_and_its_point_read_apart_are_one_number() {
        // "15.25" with its point set a little apart, so "15" and ".25" are read as two words.
        let h = 3.5 / MM_PER_PT;
        let mut out = vec![line([0.0, 0.0], [200.0, 0.0]), line([200.0, 0.0], [200.0, 100.0])];
        out.extend(stroked("15", [90.0 - 5.5 * h / 6.0, 110.0], h));
        out.extend(stroked(".25", [90.0 + 8.0 * h / 6.0, 110.0], h));
        let words = read(&mut out);
        assert_eq!(words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), ["15.25"], "{words:?}");
    }

    #[test]
    fn a_point_before_a_number_is_read() {
        // ".25", as an inch drawing writes it.
        let mut out = vec![line([0.0, 0.0], [200.0, 0.0]), line([200.0, 0.0], [200.0, 100.0])];
        out.extend(stroked(".25", [90.0, 110.0], 3.5 / MM_PER_PT));
        let words = read(&mut out);
        assert_eq!(words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), ["0.25"], "{words:?}");
        assert_eq!(out.iter().filter(|e| matches!(e.shape, Shape::Line { .. })).count(), 2);
    }

    #[test]
    fn short_lines_of_a_view_are_left_alone() {
        // A small notch (lines meeting the outline) and a page that has its numbers as text.
        let mut out = vec![line([0.0, 0.0], [100.0, 0.0]), line([100.0, 0.0], [100.0, 5.0]), line([100.0, 5.0], [95.0, 5.0]), line([95.0, 5.0], [95.0, 10.0])];
        let before = out.clone();
        assert!(read(&mut out).is_empty());
        assert_eq!(out, before);
        let mut texted = stroked("30", [0.0, 50.0], 10.0);
        texted.push(Entity { shape: Shape::Text { at: [0.0, 0.0], text: "12".into() }, layer: "0".into(), style: Style::Solid });
        let n = texted.len();
        assert!(read(&mut texted).is_empty());
        assert_eq!(texted.len(), n);
    }
}

#[cfg(test)]
mod debug {
    /// `PDF=path cargo test --release pdf::lettering::debug::words -- --ignored --nocapture`:
    /// the text the PDF's page has after its strokes are read.
    #[test]
    #[ignore]
    fn words() {
        let path = std::env::var("PDF").expect("PDF=path");
        let (d, _) = super::super::read(&std::fs::read(path).unwrap(), None).unwrap();
        for e in &d.entities {
            match &e.shape {
                crate::dxf::Shape::Text { at, text } => println!("text {text:?} at {at:?}"),
                crate::dxf::Shape::Arc { centre, radius, start, end } if std::env::var("ARCS").is_ok() => println!("arc {centre:?} r {radius} {start} {end} {}", e.layer),
                crate::dxf::Shape::Dimension { kind, value, text, from, to, .. } => println!("dimension {kind:?} {value:?} {text:?} {from:?} {to:?}"),
                _ => {}
            }
        }
    }
}
