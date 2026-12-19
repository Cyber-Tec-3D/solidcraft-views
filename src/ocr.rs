//! Reads the numbers printed on a scanned drawing: classic template matching, no machine
//! learning, so the same scan always reads the same.
//!
//! 1. The ink's connected pieces the size of a character (1.2 to 9 mm on the paper), and dots.
//! 2. Pieces of a like size close together, in a row, are one word; the row's direction is the
//!    text's (dimension text runs along its dimension line, at any angle).
//! 3. Each piece, turned upright in its word's frame, is scaled to its ink box and compared with
//!    pictures of the characters dimensions are written with, from several fonts
//!    (`glyphs.rs`): by shape (correlation), the box's width over its height, and its height and
//!    foot beside the word's digits (a point, a degree sign).
//! 4. A word that reads well and has a digit is a number; a single piece is tried level and
//!    upright, as dimension text is read from below or from the right.

use crate::glyphs::{GH, GLYPHS, GW};
use crate::map::HashMap;

/// A word read off the scan, in pixels (image y down).
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    /// The middle of its ink.
    pub centre: [f64; 2],
    /// The direction it reads in, degrees anticlockwise from left to right on the page.
    pub angle: f64,
    /// Its digits' height.
    pub height: f64,
    /// Its pieces' ink boxes (x0, y0, x1, y1), for its strokes to be set aside.
    pub boxes: Vec<[f64; 4]>,
    /// How well it matched: 0 perfectly, 1 not at all.
    pub score: f64,
    /// Read well enough to be used. A number not read for certain is kept only to be reported.
    pub sure: bool,
    /// Read only once the lines were set aside (it touches one): its own pixels, which are taken
    /// out of the lines before they are traced.
    pub freed: Vec<(u32, u32)>,
}

struct Piece {
    pixels: Vec<(u32, u32)>,
    box_: [u32; 4],
}

impl Piece {
    fn size(&self) -> f64 {
        ((self.box_[2] - self.box_[0] + 1).max(self.box_[3] - self.box_[1] + 1)) as f64
    }
    fn centre(&self) -> [f64; 2] {
        [(self.box_[0] + self.box_[2]) as f64 / 2.0, (self.box_[1] + self.box_[3]) as f64 / 2.0]
    }
}

/// The ink's pieces (8-connected) no bigger than `max` pixels across.
fn pieces(ink: &[bool], w: usize, h: usize, max: usize) -> Vec<Piece> {
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if !ink[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let mut pixels = Vec::new();
        let mut b = [u32::MAX, u32::MAX, 0, 0];
        let mut big = false;
        while let Some(i) = stack.pop() {
            let (x, y) = ((i % w) as u32, (i / w) as u32);
            if !big {
                pixels.push((x, y));
            }
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            // Past the size of any character: a line. Its pixels are not kept, but it is still
            // followed to the end, so its parts are not taken for characters.
            if (b[2] - b[0]) as usize > max || (b[3] - b[1]) as usize > max {
                big = true;
                pixels = Vec::new();
            }
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                        continue;
                    }
                    let n = ny as usize * w + nx as usize;
                    if ink[n] && !seen[n] {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
        if !big {
            out.push(Piece { pixels, box_: b });
        }
    }
    out
}

/// Pieces a line was cut out of, joined again: two pieces each side of a cut line, straight
/// across it (in one of the eight directions, no wider than `gap`), are one, with the pixels
/// across the line between them (a character's stroke where the line crossed it; the line
/// itself, above and below the character, stays out). Joined pieces bigger than `big` are not
/// characters.
fn across_lines(all: Vec<Piece>, cut: &[bool], gap: usize, w: usize, h: usize, big: f64) -> Vec<Piece> {
    let mut label: HashMap<u32, usize> = HashMap::default();
    for (k, p) in all.iter().enumerate() {
        for &(x, y) in &p.pixels {
            label.insert(y * w as u32 + x, k);
        }
    }
    let mut parent: Vec<usize> = (0..all.len()).collect();
    fn root(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let mut bridges: Vec<(usize, Vec<(u32, u32)>)> = Vec::new();
    let mut boxes: Vec<[u32; 4]> = all.iter().map(|p| p.box_).collect();
    for (k, p) in all.iter().enumerate() {
        for &(x, y) in &p.pixels {
            for (dx, dy) in [(1i64, 0i64), (0, 1), (1, 1), (1, -1), (-1, 0), (0, -1), (-1, -1), (-1, 1)] {
                let mut path = Vec::new();
                let (mut cx, mut cy) = (x as i64 + dx, y as i64 + dy);
                while path.len() <= gap && cx >= 0 && cy >= 0 && (cx as usize) < w && (cy as usize) < h && cut[cy as usize * w + cx as usize] {
                    path.push((cx as u32, cy as u32));
                    cx += dx;
                    cy += dy;
                }
                if path.is_empty() || path.len() > gap || cx < 0 || cy < 0 || cx as usize >= w || cy as usize >= h {
                    continue;
                }
                if let Some(&m) = label.get(&(cy as u32 * w as u32 + cx as u32)) {
                    let (a, b) = (root(&mut parent, k), root(&mut parent, m));
                    if a == b {
                        continue;
                    }
                    // One character cut in two is no wider than a character (a digit is well
                    // under its height wide, upright or on its side): two characters either side
                    // of a line are not joined.
                    let j = [boxes[a][0].min(boxes[b][0]), boxes[a][1].min(boxes[b][1]), boxes[a][2].max(boxes[b][2]), boxes[a][3].max(boxes[b][3])];
                    let (bw, bh) = ((j[2] - j[0] + 1) as f64, (j[3] - j[1] + 1) as f64);
                    if bw.min(bh) > 0.8 * bw.max(bh) || bw.max(bh) > big {
                        continue;
                    }
                    parent[a] = b;
                    boxes[b] = j;
                    bridges.push((k, path));
                }
            }
        }
    }
    if bridges.is_empty() {
        return all;
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::default();
    for k in 0..all.len() {
        let r = root(&mut parent, k);
        groups.entry(r).or_default().push(k);
    }
    let mut extra: HashMap<usize, Vec<(u32, u32)>> = HashMap::default();
    for (k, path) in bridges {
        let r = root(&mut parent, k);
        extra.entry(r).or_default().extend(path);
    }
    let mut slots: Vec<Option<Piece>> = all.into_iter().map(Some).collect();
    let mut keys: Vec<usize> = groups.keys().copied().collect();
    keys.sort_unstable();
    let mut out = Vec::with_capacity(keys.len());
    for r in keys {
        let members = &groups[&r];
        if members.len() == 1 {
            out.extend(slots[members[0]].take());
            continue;
        }
        let mut pixels = Vec::new();
        for &m in members {
            pixels.extend(slots[m].take().map(|p| p.pixels).unwrap_or_default());
        }
        if let Some(e) = extra.get(&r) {
            pixels.extend(e.iter().copied());
        }
        pixels.sort_unstable();
        pixels.dedup();
        let mut b = [u32::MAX, u32::MAX, 0, 0];
        for &(x, y) in &pixels {
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
        if ((b[2] - b[0]) as f64) <= big && ((b[3] - b[1]) as f64) <= big {
            out.push(Piece { pixels, box_: b });
        }
    }
    out
}

/// What a piece looks like, upright in a word's frame: its ink box scaled to GW x GH cells, and
/// the box in the frame (along the text, and up from it).
struct Look {
    cells: [f32; GW * GH],
    /// Along the text: from, to. Up: foot, top.
    along: [f64; 2],
    up: [f64; 2],
}

/// `r` is the reading direction and `v` up, both unit vectors in image pixels (y down).
fn look(p: &Piece, r: [f64; 2], v: [f64; 2]) -> Look {
    let proj = |x: f64, y: f64| (x * r[0] + y * r[1], x * v[0] + y * v[1]);
    let (mut a0, mut a1, mut u0, mut u1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for &(x, y) in &p.pixels {
        // A pixel's four corners.
        for (cx, cy) in [(x as f64, y as f64), (x as f64 + 1.0, y as f64), (x as f64, y as f64 + 1.0), (x as f64 + 1.0, y as f64 + 1.0)] {
            let (a, u) = proj(cx, cy);
            a0 = a0.min(a);
            a1 = a1.max(a);
            u0 = u0.min(u);
            u1 = u1.max(u);
        }
    }
    // The piece's own pixels, to sample.
    let bw = (p.box_[2] - p.box_[0] + 1) as usize;
    let bh = (p.box_[3] - p.box_[1] + 1) as usize;
    let mut mask = vec![false; bw * bh];
    for &(x, y) in &p.pixels {
        mask[(y - p.box_[1]) as usize * bw + (x - p.box_[0]) as usize] = true;
    }
    let at = |x: f64, y: f64| -> bool {
        let (xi, yi) = (x.floor() as i64 - p.box_[0] as i64, y.floor() as i64 - p.box_[1] as i64);
        xi >= 0 && yi >= 0 && (xi as usize) < bw && (yi as usize) < bh && mask[yi as usize * bw + xi as usize]
    };
    // Each cell's share of ink, from 4 x 4 samples; rows from the top (up = u1) down.
    let mut cells = [0f32; GW * GH];
    let (sa, su) = ((a1 - a0) / GW as f64, (u1 - u0) / GH as f64);
    for row in 0..GH {
        for col in 0..GW {
            let mut n = 0;
            for j in 0..4 {
                for i in 0..4 {
                    let a = a0 + (col as f64 + (i as f64 + 0.5) / 4.0) * sa;
                    let u = u1 - (row as f64 + (j as f64 + 0.5) / 4.0) * su;
                    // Back from the frame to the image.
                    let (x, y) = (a * r[0] + u * v[0], a * r[1] + u * v[1]);
                    if at(x, y) {
                        n += 1;
                    }
                }
            }
            cells[row * GW + col] = n as f32 / 16.0;
        }
    }
    Look { cells, along: [a0, a1], up: [u0, u1] }
}

/// 1 less the correlation of two pictures: 0 alike, 1 unrelated, 2 opposite.
fn unlike(a: &[f32], b: &[u8]) -> f64 {
    let n = a.len() as f64;
    let ma = a.iter().map(|&x| x as f64).sum::<f64>() / n;
    let mb = b.iter().map(|&x| x as f64 / 255.0).sum::<f64>() / n;
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (*x as f64 - ma, *y as f64 / 255.0 - mb);
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    if aa <= 1e-12 || bb <= 1e-12 {
        return 1.0;
    }
    1.0 - ab / (aa * bb).sqrt()
}

/// The best reading of each look, given the word's digit height and foot: (character, score).
fn read_looks(looks: &[Look], digit: f64, foot: f64) -> Vec<(char, f64)> {
    looks
        .iter()
        .map(|l| {
            let h = (l.up[1] - l.up[0]).max(1e-9);
            let aspect = (l.along[1] - l.along[0]) / h;
            let height = h / digit;
            let lift = (l.up[0] - foot) / digit;
            GLYPHS
                .iter()
                .filter(|g| in_numbers(g.ch))
                .map(|g| (g.ch, glyph_score(l, g, aspect, height, lift)))
                .fold(('?', f64::MAX), |best, c| if c.1 < best.1 { c } else { best })
        })
        .collect()
}

/// The characters a number is read with (the notes' other capitals are read only in words).
fn in_numbers(ch: char) -> bool {
    ch.is_ascii_digit() || matches!(ch, 'R' | 'Ø' | 'x' | 'M' | '°' | '.')
}

/// How unlike a look is to a glyph: shape, the box's proportions, its height and foot.
fn glyph_score(l: &Look, g: &crate::glyphs::Glyph, aspect: f64, height: f64, lift: f64) -> f64 {
    // A point or degree sign is a blob whatever its shape: its size and place say it.
    let shape = if g.height < 0.35 { 0.0 } else { unlike(&l.cells, &g.cells) };
    shape + 0.6 * (aspect.max(0.05).ln() - (g.aspect as f64).max(0.05).ln()).powi(2) + 3.0 * (height - g.height as f64).powi(2) + 3.0 * (lift - g.foot as f64).powi(2)
}

/// A word's pieces read along `angle` (degrees, anticlockwise on the page): its text and score.
fn read_word(parts: &[&Piece], angle: f64) -> (String, f64, f64, Vec<usize>) {
    let t = angle.to_radians();
    let r = [t.cos(), -t.sin()];
    let v = [-t.sin(), -t.cos()];
    let looks: Vec<Look> = parts.iter().map(|p| look(p, r, v)).collect();
    // The digits' height and foot: the tallest pieces' (a point or a degree sign is smaller).
    let tallest = looks.iter().map(|l| l.up[1] - l.up[0]).fold(0.0, f64::max);
    let full: Vec<&Look> = looks.iter().filter(|l| l.up[1] - l.up[0] > 0.7 * tallest).collect();
    let digit = full.iter().map(|l| l.up[1] - l.up[0]).sum::<f64>() / full.len().max(1) as f64;
    let mut feet: Vec<f64> = full.iter().map(|l| l.up[0]).collect();
    feet.sort_by(f64::total_cmp);
    let foot = feet.get(feet.len() / 2).copied().unwrap_or(0.0);
    let mut read = read_looks(&looks, digit.max(1e-9), foot);
    // A hyphen between a count and its size ("2-Ø10": two holes of 10): a short level stroke at
    // mid-height. It stands for the count's x.
    for (k, l) in looks.iter().enumerate() {
        let (hgt, wid) = (l.up[1] - l.up[0], l.along[1] - l.along[0]);
        let mid = ((l.up[0] + l.up[1]) / 2.0 - foot) / digit;
        if hgt < 0.25 * digit && wid > 2.0 * hgt && (0.2 * digit..0.7 * digit).contains(&wid) && (0.3..0.7).contains(&mid) {
            read[k] = ('x', 0.1);
        }
    }
    // A mark is part of the number only as a point (a round dot on the foot, a stroke's width)
    // or a degree sign (a ring at the top): an arrowhead's tip or a tick by the text is not.
    let mark_ok = |k: usize| {
        let l = &looks[k];
        let (hgt, wid) = (l.up[1] - l.up[0], l.along[1] - l.along[0]);
        match read[k].0 {
            'x' if l.up[1] - l.up[0] < 0.25 * digit => true,
            '.' => (2.0f64.max(0.12 * digit)..0.3 * digit).contains(&hgt) && (0.5..=2.0).contains(&(wid / hgt)) && (-0.1 * digit..0.15 * digit).contains(&(l.up[0] - foot)),
            '°' => (2.0f64.max(0.12 * digit)..0.5 * digit).contains(&hgt) && (0.75 * digit..1.15 * digit).contains(&(l.up[1] - foot)),
            _ => true,
        }
    };
    // In reading order. A number followed by words ("240 REF", "Ø15 4 holes") is the longest
    // start that reads as a number, each character well.
    let mut order: Vec<usize> = (0..looks.len()).filter(|&k| mark_ok(k)).collect();
    order.sort_by(|&a, &b| looks[a].along[0].total_cmp(&looks[b].along[0]));
    // The gaps between pieces along the text, as if each were a digit's usual width (a 1 is
    // narrow, and the gaps beside it look wide); a word's space is well over its letters' gaps.
    let narrow = |k: usize| (0.55 * digit - (looks[k].along[1] - looks[k].along[0])).max(0.0) / 2.0;
    let gaps: Vec<f64> = order.windows(2).map(|p| looks[p[1]].along[0] - looks[p[0]].along[1] - narrow(p[0]) - narrow(p[1])).collect();
    let small = |k: usize| looks[k].up[1] - looks[k].up[0] < 0.45 * digit;
    let mut best: (String, f64, Vec<usize>) = (String::new(), f64::MAX, Vec::new());
    for n in (1..=order.len()).rev() {
        let start = &order[..n];
        if start.iter().any(|&k| read[k].1 > 0.6) {
            continue;
        }
        // Cut only at a space: wider than a third of the digits' height and than 1.8 times the
        // widest gap within.
        // (Or before marks alone, a degree sign or point that did not read as one.)
        if n < order.len() && !order[n..].iter().all(|&k| small(k)) {
            // (A space after a count's x, "2X Ø8", is within the number.)
            let inner = gaps[..n - 1].iter().enumerate().filter(|&(j, _)| read[order[j]].0 != 'x').map(|(_, &g)| g).fold(0.0, f64::max);
            if gaps[n - 1] < (digit / 3.0).max(1.8 * inner) {
                continue;
            }
        }
        let text: String = start.iter().map(|&k| read[k].0).collect();
        if plausible(&text) {
            let score = start.iter().map(|&k| read[k].1).sum::<f64>() / n as f64;
            best = (text, score, start.to_vec());
            break;
        }
    }
    (best.0, best.1, digit, best.2)
}

/// Whether a reading can be a dimension's number: a digit, a sign (R, Ø, M) only before the
/// digits, an x only after a count, one point at most and between digits; not nought (a size
/// is never 0: a lone ring read as "0" is a hole, or a letter O).
fn plausible(text: &str) -> bool {
    let c: Vec<char> = text.chars().collect();
    if !c.iter().any(|c| c.is_ascii_digit()) {
        return false;
    }
    if !c.iter().any(|c| matches!(c, '1'..='9')) {
        return false;
    }
    if c.iter().filter(|&&c| c == '.').count() > 1 || c.first() == Some(&'.') && c.len() == 1 {
        return false;
    }
    for (k, &ch) in c.iter().enumerate() {
        match ch {
            'R' | 'Ø' | 'M' => {
                // At the start, or after a count ("4xR8").
                if k > 0 && c[k - 1] != 'x' {
                    return false;
                }
            }
            'x' => {
                // After a count, before what is counted ("2xØ8"; "2x" alone says nothing).
                if k == 0 || k + 1 == c.len() || !c[..k].iter().all(|c| c.is_ascii_digit()) {
                    return false;
                }
            }
            '°' => {
                if k + 1 != c.len() {
                    return false;
                }
            }
            '.' => {
                if k == 0 || k + 1 == c.len() || !c[k - 1].is_ascii_digit() || !c[k + 1].is_ascii_digit() {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// The numbers printed on a scan. `px_per_mm`: the image's pixels per millimetre on the paper.
/// `cut`: the pixels of long straight lines (dimension and extension lines, leaders), set aside
/// first: a number the line runs through or touches is read without it, its characters joined
/// again across the line where they were cut by it. `gap`: how wide a cut line can be, pixels.
pub fn numbers(ink: &[bool], cut: &[bool], gap: usize, w: usize, h: usize, px_per_mm: f64) -> Vec<Word> {
    let big = 9.0 * px_per_mm;
    // Below about 7 pixels a character is too coarse to read.
    if big < 7.0 {
        return Vec::new();
    }
    let all = if cut.is_empty() {
        pieces(ink, w, h, big.ceil() as usize)
    } else {
        // The numbers clear of the lines first, as they are; then those the lines run into, read
        // with the lines set aside, where none was read already (a line's tick, set free, must
        // not join a number read well without it).
        let mut clear = numbers(ink, &[], 0, w, h, px_per_mm);
        for c in &mut clear {
            c.freed = Vec::new();
        }
        let clean: Vec<bool> = ink.iter().zip(cut).map(|(&i, &c)| i && !c).collect();
        let freed = across_lines(pieces(&clean, w, h, big.ceil() as usize), cut, gap, w, h, big);
        drop(clean);
        let overlaps = |a: &[f64; 4], b: &[f64; 4]| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
        // (A lone character freed so needs to read very well: a stroke cut off a drawing's lines,
        // the short end of a projection symbol's cone, reads as a 1 or a 7.)
        let more: Vec<Word> = read_pieces(freed, px_per_mm)
            .into_iter()
            .filter(|n| n.boxes.len() > 1 || n.score <= 0.15)
            .filter(|n| !clear.iter().any(|c| (c.sure || !n.sure) && c.boxes.iter().any(|a| n.boxes.iter().any(|b| overlaps(a, b)))))
            .collect();
        // A number read for certain once the lines were set aside replaces the uncertain reading
        // of the same ink.
        clear.retain(|c| c.sure || !more.iter().any(|n| n.sure && c.boxes.iter().any(|a| n.boxes.iter().any(|b| overlaps(a, b)))));
        clear.extend(more);
        return clear;
    };
    read_pieces(all, px_per_mm)
}

/// The numbers the pieces of ink make.
fn read_pieces(all: Vec<Piece>, px_per_mm: f64) -> Vec<Word> {
    let (small, big) = (1.2 * px_per_mm, 9.0 * px_per_mm);
    let tall: Vec<usize> = (0..all.len()).filter(|&i| all[i].size() >= small.max(7.0)).collect();
    // Dots: a point or degree sign, two pixels across at least (a speck of a JPEG's noise is one).
    let dots: Vec<usize> = (0..all.len()).filter(|&i| (2.0f64.max(0.2 * px_per_mm)..small.max(7.0)).contains(&all[i].size())).collect();
    // Words: pieces of a like size whose boxes come within 0.7 of their size, on a grid.
    let cell = big;
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    for (k, &i) in tall.iter().enumerate() {
        let c = all[i].centre();
        grid.entry(((c[0] / cell).floor() as i64, (c[1] / cell).floor() as i64)).or_default().push(k);
    }
    let mut parent: Vec<usize> = (0..tall.len()).collect();
    fn root(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let gap = |a: &Piece, b: &Piece| {
        let dx = (a.box_[0] as f64 - b.box_[2] as f64).max(b.box_[0] as f64 - a.box_[2] as f64).max(0.0);
        let dy = (a.box_[1] as f64 - b.box_[3] as f64).max(b.box_[1] as f64 - a.box_[3] as f64).max(0.0);
        (dx * dx + dy * dy).sqrt()
    };
    for (k, &i) in tall.iter().enumerate() {
        let c = all[i].centre();
        let (gx, gy) = ((c[0] / cell).floor() as i64, (c[1] / cell).floor() as i64);
        for nx in gx - 1..=gx + 1 {
            for ny in gy - 1..=gy + 1 {
                let Some(ms) = grid.get(&(nx, ny)) else { continue };
                for &m in ms {
                    if m <= k {
                        continue;
                    }
                    let (a, b) = (&all[i], &all[tall[m]]);
                    let (sa, sb) = (a.size(), b.size());
                    if sa.max(sb) / sa.min(sb) <= 2.0 && gap(a, b) < 0.7 * sa.max(sb) {
                        let (ra, rb) = (root(&mut parent, k), root(&mut parent, m));
                        parent[ra] = rb;
                    }
                }
            }
        }
    }
    let mut words: HashMap<usize, Vec<usize>> = HashMap::default();
    for k in 0..tall.len() {
        let r = root(&mut parent, k);
        words.entry(r).or_default().push(tall[k]);
    }
    let mut groups: Vec<Vec<usize>> = words.into_values().collect();
    groups.sort();

    let mut out = Vec::new();
    for mut group in groups {
        if group.len() > 12 {
            continue; // a line of words, a title block's text: not a dimension's number
        }
        // The direction the word runs: its pieces' centres in a row; a single piece, level or
        // upright (read from the right).
        let angles: Vec<f64> = if group.len() >= 2 {
            let cs: Vec<[f64; 2]> = group.iter().map(|&i| all[i].centre()).collect();
            let n = cs.len() as f64;
            let m = [cs.iter().map(|c| c[0]).sum::<f64>() / n, cs.iter().map(|c| c[1]).sum::<f64>() / n];
            let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
            for c in &cs {
                let (dx, dy) = (c[0] - m[0], m[1] - c[1]); // y up
                sxx += dx * dx;
                syy += dy * dy;
                sxy += dx * dy;
            }
            let mut a = (0.5 * (2.0 * sxy).atan2(sxx - syy)).to_degrees();
            // Read from below or from the right: (-90, 90].
            if a <= -90.0 + 1e-9 {
                a += 180.0;
            }
            // Within 3 degrees of level or upright, it is; within 20 (a short word's centres
            // say its direction roughly), that is tried too.
            let mut near = None;
            for snap in [-90.0, 0.0, 90.0] {
                let snapped = if snap == -90.0 { 90.0 } else { snap };
                if (a - snap).abs() < 3.0 {
                    a = snapped;
                } else if (a - snap).abs() < 20.0 && group.len() <= 3 {
                    near = Some(snapped);
                }
            }
            let mut v = vec![a, a + 180.0];
            if let Some(n) = near {
                v.extend([n, n + 180.0]);
            }
            v
        } else {
            vec![0.0, 90.0]
        };
        // Dots on the word's line, after or between its pieces: its points.
        let reach = group.iter().map(|&i| all[i].size()).fold(0.0, f64::max);
        for &d in &dots {
            let c = all[d].centre();
            if group.iter().any(|&i| gap(&all[i], &all[d]) < 0.5 * reach) && !group.contains(&d) {
                let _ = c;
                group.push(d);
            }
        }
        let parts: Vec<&Piece> = group.iter().map(|&i| &all[i]).collect();
        let mut best: Option<(String, f64, f64, f64, Vec<usize>)> = None;
        for (n, &a) in angles.iter().enumerate() {
            let (text, score, digit, order) = read_word(&parts, a);
            // The usual way round wins unless the other reads clearly better; and more of the
            // word read as the number is better.
            let score = if n % 2 == 0 { score } else { score + 0.1 } - 0.02 * order.len() as f64;
            if !text.is_empty() && best.as_ref().is_none_or(|b| score < b.1) {
                best = Some((text, score, a, digit, order));
            }
        }
        let Some((text, score, angle, digit, order)) = best else { continue };
        // A single character needs to read better (a scrap of hatching can look like a 7).
        // (Short of that, but not far: kept as not read for certain, to be reported, never used.)
        let sure = score <= if order.len() == 1 { 0.3 } else { 0.45 };
        if !sure && score > if order.len() == 1 { 0.4 } else { 0.6 } {
            continue;
        }
        // The pieces the number is read from (not the words after it).
        let boxes: Vec<[f64; 4]> = order.iter().map(|&k| parts[k]).map(|p| [p.box_[0] as f64, p.box_[1] as f64, p.box_[2] as f64 + 1.0, p.box_[3] as f64 + 1.0]).collect();
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for b in &boxes {
            x0 = x0.min(b[0]);
            y0 = y0.min(b[1]);
            x1 = x1.max(b[2]);
            y1 = y1.max(b[3]);
        }
        let freed = order.iter().flat_map(|&k| parts[k].pixels.iter().copied()).collect();
        out.push(Word { text, centre: [(x0 + x1) / 2.0, (y0 + y1) / 2.0], angle: if angle > 90.0 { angle - 180.0 } else { angle }, height: digit, boxes, score, sure, freed });
    }
    out
}

/// The words a drawing's notes are written with that the reader takes: the projection the
/// title block names, and a plate's thickness. Read only as whole words, never letter by letter.
const VOCABULARY: &[&str] = &["THIRD", "FIRST", "1ST", "3RD", "ANGLE", "PROJECTION", "THK", "THICK", "THICKNESS", "PLATE", "MM", "THRU", "DEEP", "TYP"];

/// The notes written level on the sheet, read as lines of words: each word one of
/// `VOCABULARY` or a number, read as a whole (a word read letter by letter could be anything).
/// A line with no word of the vocabulary is not a note. As `Word`s (their text the line's).
pub fn notes(ink: &[bool], w: usize, h: usize, px_per_mm: f64) -> Vec<Word> {
    let (small, big) = (1.2 * px_per_mm, 9.0 * px_per_mm);
    if big < 7.0 {
        return Vec::new();
    }
    let all = pieces(ink, w, h, big.ceil() as usize);
    let tall: Vec<usize> = (0..all.len()).filter(|&i| all[i].size() >= small.max(7.0)).collect();
    let height = |i: usize| (all[i].box_[3] - all[i].box_[1] + 1) as f64;
    // Lines: pieces of a like height side by side, overlapping up and down, within a word's
    // space and a bit of each other, on a grid.
    let cell = big;
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    for (k, &i) in tall.iter().enumerate() {
        let c = all[i].centre();
        grid.entry(((c[0] / cell).floor() as i64, (c[1] / cell).floor() as i64)).or_default().push(k);
    }
    let mut parent: Vec<usize> = (0..tall.len()).collect();
    fn root(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    for (k, &i) in tall.iter().enumerate() {
        let c = all[i].centre();
        let (gx, gy) = ((c[0] / cell).floor() as i64, (c[1] / cell).floor() as i64);
        for nx in gx - 1..=gx + 1 {
            for ny in gy - 1..=gy + 1 {
                let Some(ms) = grid.get(&(nx, ny)) else { continue };
                for &m in ms {
                    if m <= k {
                        continue;
                    }
                    let (a, b) = (&all[i], &all[tall[m]]);
                    let (ha, hb) = (height(i), height(tall[m]));
                    let overlap = (a.box_[3].min(b.box_[3]) as f64 - a.box_[1].max(b.box_[1]) as f64 + 1.0) / ha.min(hb);
                    let gap = (a.box_[0] as f64 - b.box_[2] as f64).max(b.box_[0] as f64 - a.box_[2] as f64);
                    if ha.max(hb) / ha.min(hb) <= 1.5 && overlap > 0.6 && gap < 0.8 * ha.max(hb) {
                        let (ra, rb) = (root(&mut parent, k), root(&mut parent, m));
                        parent[ra] = rb;
                    }
                }
            }
        }
    }
    let mut lines: HashMap<usize, Vec<usize>> = HashMap::default();
    for k in 0..tall.len() {
        let r = root(&mut parent, k);
        lines.entry(r).or_default().push(tall[k]);
    }
    let mut lines: Vec<Vec<usize>> = lines.into_values().filter(|l| l.len() >= 2).collect();
    lines.sort();
    let mut out = Vec::new();
    for mut line in lines {
        line.sort_by_key(|&i| all[i].box_[0]);
        let mut hs: Vec<f64> = line.iter().map(|&i| height(i)).collect();
        hs.sort_by(f64::total_cmp);
        let cap = hs[hs.len() / 2];
        // Words: split where the gap is a word's space (letters stand a tenth of their height
        // or so apart, words a third or more).
        let mut words: Vec<Vec<usize>> = vec![vec![line[0]]];
        for pair in line.windows(2) {
            let gap = all[pair[1]].box_[0] as f64 - all[pair[0]].box_[2] as f64;
            if gap > 0.3 * cap {
                words.push(Vec::new());
            }
            words.last_mut().unwrap().push(pair[1]);
        }
        let (r, v) = ([1.0, 0.0], [0.0, -1.0]);
        // A word read whole: one of the vocabulary (true) or a number (false).
        let decode = |word: &[usize]| -> Option<(String, bool)> {
            let looks: Vec<Look> = word.iter().map(|&i| look(&all[i], r, v)).collect();
            let full: Vec<&Look> = looks.iter().filter(|l| l.up[1] - l.up[0] > 0.7 * cap).collect();
            if full.is_empty() {
                return None;
            }
            let digit = full.iter().map(|l| l.up[1] - l.up[0]).sum::<f64>() / full.len() as f64;
            let mut feet: Vec<f64> = full.iter().map(|l| l.up[0]).collect();
            feet.sort_by(f64::total_cmp);
            let foot = feet[feet.len() / 2];
            // Each piece's score against each character: its best glyph's.
            let scores: Vec<HashMap<char, f64>> = looks
                .iter()
                .map(|l| {
                    let hgt = (l.up[1] - l.up[0]).max(1e-9);
                    let (aspect, rel, lift) = ((l.along[1] - l.along[0]) / hgt, hgt / digit, (l.up[0] - foot) / digit);
                    let mut best: HashMap<char, f64> = HashMap::default();
                    for g in GLYPHS.iter().filter(|g| g.ch.is_ascii_alphanumeric() && g.ch != 'x') {
                        let s = glyph_score(l, g, aspect, rel, lift);
                        let e = best.entry(g.ch).or_insert(f64::MAX);
                        *e = e.min(s);
                    }
                    best
                })
                .collect();
            let cost = |text: &str| -> Option<f64> {
                (text.chars().count() == scores.len()).then(|| text.chars().zip(&scores).map(|(c, m)| m.get(&c).copied().unwrap_or(f64::MAX)).sum::<f64>() / scores.len() as f64)
            };
            let mut ranked: Vec<(f64, &str)> = VOCABULARY.iter().filter_map(|t| cost(t).map(|c| (c, *t))).collect();
            ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
            if let Some(&(c, t)) = ranked.first() {
                if c < 0.4 && ranked.get(1).is_none_or(|n| n.0 - c > 0.05) {
                    return Some((t.to_string(), true));
                }
            }
            // A number in the note ("6 THK"): every piece a digit, read well.
            let digits: Option<String> = scores
                .iter()
                .map(|m| m.iter().filter(|(c, _)| c.is_ascii_digit()).min_by(|a, b| a.1.total_cmp(b.1)).filter(|(_, s)| **s < 0.35).map(|(c, _)| *c))
                .collect();
            digits.map(|d| (d, false))
        };
        let mut texts = Vec::new();
        let mut known = false;
        let mut k = 0;
        while k < words.len() {
            // A word split at a wide letter gap ("TH IRD") is read joined when it reads so.
            if let Some((t, true)) = words.get(k + 1).and_then(|next| decode(&[words[k].clone(), next.clone()].concat())) {
                texts.push(t);
                known = true;
                k += 2;
                continue;
            }
            if let Some((t, is_word)) = decode(&words[k]) {
                texts.push(t);
                known |= is_word;
            }
            k += 1;
        }
        if !known {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        let boxes: Vec<[f64; 4]> = line.iter().map(|&i| [all[i].box_[0] as f64, all[i].box_[1] as f64, all[i].box_[2] as f64 + 1.0, all[i].box_[3] as f64 + 1.0]).collect();
        for b in &boxes {
            x0 = x0.min(b[0]);
            y0 = y0.min(b[1]);
            x1 = x1.max(b[2]);
            y1 = y1.max(b[3]);
        }
        out.push(Word { text: texts.join(" "), centre: [(x0 + x1) / 2.0, (y0 + y1) / 2.0], angle: 0.0, height: cap, boxes, score: 0.0, sure: true, freed: Vec::new() });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glyphs::GLYPHS;

    /// A page `w` x `h` with `text` printed on it in FreeSans, its digits `size` pixels tall, the
    /// left of its first character at `at` (its digits' foot).
    fn print(ink: &mut [bool], w: usize, text: &str, at: [usize; 2], size: f64) {
        let mut x = at[0] as f64;
        for ch in text.chars() {
            if ch == ' ' {
                x += 0.5 * size;
                continue;
            }
            let g = GLYPHS.iter().find(|g| g.ch == ch && g.font == "freesans").unwrap();
            let gh = g.height as f64 * size;
            let gw = g.aspect as f64 * gh;
            let top = at[1] as f64 - g.foot as f64 * size - gh;
            for py in 0..gh.ceil() as usize {
                for px in 0..gw.ceil() as usize {
                    let (col, row) = (((px as f64 + 0.5) / gw * GW as f64) as usize, ((py as f64 + 0.5) / gh * GH as f64) as usize);
                    if col < GW && row < GH && g.cells[row * GW + col] >= 128 {
                        ink[(top as usize + py) * w + x as usize + px] = true;
                    }
                }
            }
            x += gw + 0.15 * size;
        }
    }

    #[test]
    fn notes_are_read_as_whole_words_and_numbers_are_not_read_as_letters() {
        // A title block's projection note, a plate's thickness note, a word that is no note
        // ("HOLES") and a number: the notes read whole, the number stays a number, and the line
        // with no word of the vocabulary is no note.
        let (w, h) = (900, 260);
        let mut ink = vec![false; w * h];
        print(&mut ink, w, "THIRD ANGLE PROJECTION", [20, 50], 28.0);
        print(&mut ink, w, "6 THK", [20, 120], 28.0);
        print(&mut ink, w, "HOLES", [20, 190], 28.0);
        print(&mut ink, w, "160", [500, 190], 28.0);
        let read: Vec<String> = notes(&ink, w, h, 8.0).into_iter().map(|n| n.text).collect();
        assert_eq!(read, vec!["THIRD ANGLE PROJECTION".to_string(), "6 THK".to_string()]);
        let numbers: Vec<String> = numbers(&ink, &[], 0, w, h, 8.0).into_iter().filter(|n| n.sure).map(|n| n.text).collect();
        assert!(numbers.contains(&"160".to_string()) && numbers.iter().all(|n| n.chars().all(|c| !c.is_ascii_uppercase() || matches!(c, 'R' | 'M'))), "{numbers:?}");
    }

    #[test]
    fn printed_numbers_are_read() {
        // 8 pixels to the millimetre (203 dpi), digits 3.5 mm tall: "240", "R15" and "Ø30" on a
        // line apart from each other, and a ring the size of a digit (a hole), which is no number.
        let (w, h) = (400, 120);
        let mut ink = vec![false; w * h];
        print(&mut ink, w, "240", [20, 50], 28.0);
        print(&mut ink, w, "R15", [150, 50], 28.0);
        print(&mut ink, w, "Ø30", [280, 50], 28.0);
        let c = [200.0, 95.0];
        for y in 0..h {
            for x in 0..w {
                let d = ((x as f64 - c[0]).powi(2) + (y as f64 - c[1]).powi(2)).sqrt();
                if (10.0..13.0).contains(&d) {
                    ink[y * w + x] = true;
                }
            }
        }
        let mut read: Vec<String> = numbers(&ink, &[], 0, w, h, 8.0).into_iter().filter(|word| word.sure).map(|word| word.text).collect();
        read.sort();
        assert_eq!(read, vec!["240", "R15", "Ø30"]);
    }

    #[test]
    fn a_number_a_line_runs_through_is_read_with_the_line_set_aside() {
        // "60" centred on its vertical dimension line, the line through the 6's right side and
        // touching the 0, 3 pixels wide: one piece with the line, too big for a character,
        // until the line is set aside. A tick cut free by the line set aside is no number.
        let (w, h) = (200, 160);
        let mut ink = vec![false; w * h];
        print(&mut ink, w, "60", [70, 90], 28.0);
        let mut cut = vec![false; w * h];
        for y in 0..h {
            for x in 85..88 {
                ink[y * w + x] = true;
                cut[y * w + x] = true;
            }
        }
        for k in 0..12 {
            ink[(20 + k) * w + 75 + k] = true;
            ink[(20 + k) * w + 76 + k] = true;
        }
        let read = |cut: &[bool]| -> Vec<String> { numbers(&ink, cut, 5, w, h, 8.0).into_iter().filter(|n| n.sure).map(|n| n.text).collect() };
        assert!(read(&[]).is_empty());
        assert_eq!(read(&cut), vec!["60"]);
    }

    #[test]
    fn only_what_a_dimension_can_say_is_plausible() {
        for text in ["240", "R15", "Ø30", "2xØ10", "2xØ8", "45°", "12.5", "M8"] {
            assert!(plausible(text), "{text}");
        }
        for text in ["0", "00", "R", "1R5", "1.2.3", ".5", "5.", "4°5", "x2", "2x"] {
            assert!(!plausible(text), "{text}");
        }
    }
}
