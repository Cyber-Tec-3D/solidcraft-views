//! Hole callouts: the notes that say what a hole is ("6x Ø4 ↧6", "Ø3.4 THRU",
//! "6x Ø4.0 DEPTH 6.7", "10-24 UNC TAP THRU", "M3", "Ø6.6 THRU ⌴Ø11 ↧6.8"), read from a drawing's
//! texts, with the leader's tip where a LEADER points from the note to its hole. A counterbore's
//! or countersink's part of a note is read apart from the hole's: its depth is not the hole's.
//!
//! A hole's depth comes from the other views first (its sides drawn as hidden lines); a note's
//! depth is used where they show none, so a blind hole the views do not show is not cut through.

use crate::dxf::{Drawing, Point, Shape};

#[derive(Clone, Debug, PartialEq)]
pub struct Callout {
    /// The note as written, on one line.
    pub text: String,
    /// How many holes it is for ("6x"), if it says.
    pub count: Option<usize>,
    /// The hole's diameter, in drawing units.
    pub diameter: Option<f64>,
    /// How deep, in drawing units ("↧6", "DEPTH 6.7", "6 DEEP").
    pub depth: Option<f64>,
    /// "THRU": right through.
    pub through: bool,
    /// A thread ("M3", "M3x0.5", "10-24 UNC"), or "tapped" for a tap with no size given.
    pub thread: Option<String>,
    /// A counterbore or spotface ("⌴Ø11 ↧6.8", "CBORE Ø11 DEPTH 6.8", "SPOTFACE Ø20"): its
    /// diameter and depth, drawing units.
    pub counterbore: Option<(f64, Option<f64>)>,
    /// A countersink ("⌵Ø12 X 90°", "CSK Ø12"): its diameter and angle (degrees).
    pub countersink: Option<(f64, Option<f64>)>,
    /// Where the note is.
    pub at: Point,
    /// Where its leader points, if a LEADER starts by the note.
    pub tip: Option<Point>,
}

/// The note's text on one line, MTEXT formatting taken out, the symbols spelled one way:
/// "Ø" for a diameter (%%c, ⌀, DIA), "↧" for depth.
pub fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('P') | Some('X') | Some('~') => out.push(' '),
                Some('\\') => out.push('\\'),
                Some('U') if chars.peek() == Some(&'+') => {
                    chars.next();
                    let hex: String = (0..4).filter_map(|_| chars.next()).collect();
                    if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        out.push(ch);
                    }
                }
                Some(_) => {
                    // A formatting code up to its ";" (\fArial|b0;, \H0.95x;, \C7;).
                    let rest: String = chars.clone().collect();
                    if let Some(end) = rest.find(';').filter(|&e| !rest[..e].contains(' ') || rest[..e].starts_with('f')) {
                        for _ in 0..=end {
                            chars.next();
                        }
                    }
                }
                None => {}
            },
            '{' | '}' => {}
            _ => out.push(c),
        }
    }
    // (The diameter sign as fonts and drawings write it: AutoCAD's %%c, the diameter sign ⌀, the
    // empty-set sign ∅ many fonts draw it with, a small ø, and the Greek phi Chinese drawings use,
    // where a number follows.)
    let mut s = out.replace("%%c", "Ø").replace("%%C", "Ø").replace(['⌀', '∅', 'ø'], "Ø").replace("%%d", "°").replace("%%D", "°");
    for phi in ['φ', 'Φ', 'ϕ'] {
        let mut t = String::new();
        let mut it = s.chars().peekable();
        while let Some(c) = it.next() {
            if c == phi && it.peek().is_some_and(|n| n.is_ascii_digit() || *n == '.' || *n == ' ') {
                t.push('Ø');
            } else {
                t.push(c);
            }
        }
        s = t;
    }
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    s
}

/// Where a counterbore's (or spotface's) part of a note starts, and where a countersink's does:
/// at "⌴", "CBORE", "C'BORE", "COUNTERBORE", "SPOTFACE", "S'FACE" or "SF" (a word); at "⌵", "CSK",
/// "C'SINK", "CSINK" or "COUNTERSINK".
fn parts(upper: &str) -> (Option<usize>, Option<usize>) {
    let word = |i: usize, len: usize| {
        let before = upper[..i].chars().next_back().is_none_or(|c| !c.is_ascii_alphabetic());
        let after = upper[i + len..].chars().next().is_none_or(|c| !c.is_ascii_alphabetic());
        before && after
    };
    let find = |keys: &[&str], words: &[&str]| {
        let mut best: Option<usize> = keys.iter().filter_map(|k| upper.find(k)).min();
        for w in words {
            let mut from = 0;
            while let Some(i) = upper[from..].find(w).map(|i| i + from) {
                if word(i, w.len()) {
                    best = Some(best.map_or(i, |b| b.min(i)));
                    break;
                }
                from = i + w.len();
            }
        }
        best
    };
    let cbore = find(&["⌴", "COUNTERBORE", "C'BORE", "C-BORE", "C/BORE", "CBORE", "SPOTFACE", "S'FACE", "S/FACE", "SPOT FACE"], &["SF", "CB", "C/B"]);
    let csink = find(&["⌵", "COUNTERSINK", "COUNTERSUNK", "C'SINK", "CSINK", "C-SINK", "C/SINK", "C'SUNK", "C/SUNK", "CSUNK"], &["CSK"]);
    (cbore, csink)
}

/// `s` in capitals, each character changed only where its capital is one character as many
/// bytes long ("ß", "ﬁ", "ŉ" are left as they are), so places in it are places in `s` and
/// slicing one by the other cannot split a character.
pub fn upper_aligned(s: &str) -> String {
    s.chars()
        .map(|c| {
            let mut up = c.to_uppercase();
            match (up.next(), up.next()) {
                (Some(u), None) if u.len_utf8() == c.len_utf8() => u,
                _ => c,
            }
        })
        .collect()
}

/// The number at the start of `s` (after spaces), and how many bytes it took.
fn number_at(s: &str) -> Option<(f64, usize)> {
    crate::geom::number_at(s)
}

/// The last number at the end of `t`: "4", "6.5", ".201", a fraction "1/4" or "1 1/4".
fn last_number(t: &str) -> Option<f64> {
    let ws: Vec<&str> = t.split_whitespace().collect();
    let w = *ws.last()?;
    let one = |w: &str| -> Option<f64> {
        if let Some((a, b)) = w.split_once('/') {
            let (a, b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
            return (b > 0.0 && a.fract() == 0.0 && b.fract() == 0.0).then(|| a / b);
        }
        w.parse::<f64>().ok()
    };
    let v = one(w)?;
    // "1 1/4": a whole number before the fraction.
    match ws.len().checked_sub(2).map(|k| ws[k]) {
        Some(whole) if w.contains('/') && whole.chars().all(|c| c.is_ascii_digit()) => whole.parse::<f64>().ok().map(|n| n + v),
        _ => Some(v),
    }
}

/// A unified screw thread written as its size and pitch alone, "1/4-20" or "#10-32": with its
/// series (UNC or UNF), for the standard sizes only.
fn unified_series(word: &str) -> Option<String> {
    const UNC: [&str; 17] = ["#2-56", "#4-40", "#5-40", "#6-32", "#8-32", "#10-24", "#12-24", "1/4-20", "5/16-18", "3/8-16", "7/16-14", "1/2-13", "9/16-12", "5/8-11", "3/4-10", "7/8-9", "1-8"];
    const UNF: [&str; 16] = ["#2-64", "#4-48", "#6-40", "#8-36", "#10-32", "#12-28", "1/4-28", "5/16-24", "3/8-24", "7/16-20", "1/2-20", "9/16-18", "5/8-18", "3/4-16", "7/8-14", "1-12"];
    let w = word.trim_end_matches(|c: char| c == ',' || c == '.').replace('"', "");
    // (A class after the pitch, "1/4-20-2B", is not part of it.)
    let w: String = w.splitn(3, '-').take(2).collect::<Vec<_>>().join("-");
    let numbered = if w.starts_with('#') { w.clone() } else { format!("#{w}") };
    if let Some(u) = UNC.iter().find(|u| **u == w || **u == numbered) {
        return Some(format!("{u} UNC"));
    }
    UNF.iter().find(|u| **u == w || **u == numbered).map(|u| format!("{u} UNF"))
}

/// A note's thread as SolidCraft's Thread writes its size: "M6", "M6x1", "#10-24 UNC",
/// "1/4-20 UNC". None for a tap of no size given ("tapped"): the app then picks the size the hole
/// is drilled for.
pub fn designation(thread: &str) -> Option<String> {
    let t = thread.trim().to_uppercase().replace('×', "X");
    if t == "TAPPED" || t.is_empty() {
        return None;
    }
    // A numbered screw size ("10-24 UNC") is written with its "#".
    let first = t.split('-').next().unwrap_or("");
    if t.contains('-') && !first.starts_with('#') && !first.contains('/') && !first.contains('.') && first.parse::<u32>().is_ok_and(|n| n <= 12) {
        return Some(format!("#{t}"));
    }
    Some(t)
}

/// What a note says about a hole, if it is a hole's note: a diameter or a thread, and with it a
/// depth, THRU, a thread or a count.
pub fn parse(text: &str) -> Option<Callout> {
    let c = read(text)?;
    let says_something = c.depth.is_some() || c.through || c.thread.is_some() || c.count.is_some() || c.counterbore.is_some() || c.countersink.is_some();
    (c.diameter.is_some() && says_something || c.thread.is_some()).then_some(c)
}

/// A pocket's or step's depth note on a leader ("6 DEEP", "DEPTH 4", "↧3", "POCKET 5 DP"): the
/// depth, for a note that gives no hole size, thread, count or THRU.
pub fn depth_only(text: &str) -> Option<f64> {
    let c = read(text)?;
    if c.diameter.is_some() || c.thread.is_some() || c.through || c.count.is_some() || c.counterbore.is_some() || c.countersink.is_some() {
        return None;
    }
    c.depth.filter(|&d| d > 0.0)
}

/// Depth notes on leaders: the depth, the leader's tip and the note.
pub fn depth_notes(drawing: &Drawing) -> Vec<(f64, Point, String)> {
    let leaders: Vec<&Vec<Point>> = drawing.entities.iter().filter_map(|e| match &e.shape {
        Shape::Leader { points } if points.len() >= 2 => Some(points),
        _ => None,
    }).collect();
    let mut out = Vec::new();
    for e in &drawing.entities {
        let Shape::Text { at, text } = &e.shape else { continue };
        let Some(depth) = depth_only(text) else { continue };
        let size = plain(text).chars().count() as f64;
        let near = |p: Point| (p[0] - at[0]).abs() < size * 4.0 && (p[1] - at[1]).abs() < 8.0;
        let tip = leaders
            .iter()
            .filter(|l| near(*l.last().unwrap()))
            .min_by(|a, b| {
                let d = |p: Point| (p[0] - at[0]).hypot(p[1] - at[1]);
                d(*a.last().unwrap()).total_cmp(&d(*b.last().unwrap()))
            })
            .map(|l| l[0]);
        if let Some(tip) = tip {
            out.push((depth, tip, plain(text)));
        }
    }
    out
}

/// What a note says, whatever it is a note of (None for one too long to be a callout).
fn read(text: &str) -> Option<Callout> {
    let s = plain(text);
    // (Byte for byte as long as `s`, so a place found in one is the same place in the other.)
    let upper = upper_aligned(&s);
    // A callout is a short note: a table of holes, or a paragraph of notes, is not.
    if s.chars().count() > 90 || upper.contains("TABLE") {
        return None;
    }
    let mut c = Callout { text: s.clone(), count: None, diameter: None, depth: None, through: false, thread: None, counterbore: None, countersink: None, at: [0.0, 0.0], tip: None };
    // A counterbore's or countersink's part, read apart; the rest is the hole's.
    let (cb, cs) = parts(&upper);
    let hole_end = [cb, cs].into_iter().flatten().min().unwrap_or(upper.len());
    let part_end = |start: usize| [cb, cs].into_iter().flatten().filter(|&i| i > start).min().unwrap_or(upper.len());
    let diameter_in = |t: &str| t.find('Ø').and_then(|i| number_at(&t[i + 'Ø'.len_utf8()..])).map(|(v, _)| v);
    let before_number = |t: &str, i: usize| -> Option<f64> {
        let before = t[..i].trim_end().trim_end_matches("MM").trim_end();
        let n: String = before.chars().rev().take_while(|ch| ch.is_ascii_digit() || *ch == '.').collect::<Vec<_>>().into_iter().rev().collect();
        n.parse().ok()
    };
    let depth_in = |t: &str| {
        t.find('↧').and_then(|i| number_at(&t[i + '↧'.len_utf8()..])).map(|(v, _)| v).or_else(|| ["DEPTH", "DP", "DEEP"].iter().find_map(|k| {
            let i = t.find(k)?;
            if *k == "DEEP" {
                before_number(t, i)
            } else {
                // "DP 6.8", or "6.8 DP".
                number_at(&t[i + k.len()..]).map(|(v, _)| v).or_else(|| before_number(t, i))
            }
        }))
    };
    // A counterbore's or countersink's size written before its word ("Ø11 C'BORE"): the last
    // diameter of the hole's part, when it is not the hole's own (its first).
    let size_before = |i: usize| -> Option<f64> {
        let hole = &upper[..i];
        let marks: Vec<usize> = hole.match_indices('Ø').map(|(j, _)| j).collect();
        let &last = marks.last().filter(|_| marks.len() >= 2)?;
        let after = &hole[last + 'Ø'.len_utf8()..];
        let (v, used) = number_at(after)?;
        // Nothing but the number between it and the word.
        after[used..].trim().is_empty().then_some(v)
    };
    // A counterbore's depth after its size, "Ø11 X 6.8".
    let by_x = |t: &str| -> Option<f64> {
        let j = t.find('Ø')?;
        let (_, len) = number_at(&t[j + 'Ø'.len_utf8()..])?;
        let rest = t[j + 'Ø'.len_utf8() + len..].trim_start();
        let rest = rest.strip_prefix('X').or_else(|| rest.strip_prefix('×'))?;
        let (v, used) = number_at(rest)?;
        (!rest[used..].trim_start().starts_with('°')).then_some(v)
    };
    if let Some(i) = cb {
        let t = &upper[i..part_end(i)];
        c.counterbore = diameter_in(t).or_else(|| size_before(i)).map(|d| (d, depth_in(t).or_else(|| by_x(t)).or_else(|| {
            // "Ø11 CBORE X 6.8": the depth after the word.
            let rest = t.trim_start_matches(|ch: char| !ch.is_whitespace()).trim_start();
            let rest = rest.strip_prefix('X').or_else(|| rest.strip_prefix('×'))?;
            number_at(rest).map(|(v, _)| v)
        })));
    }
    if let Some(i) = cs {
        let t = &upper[i..part_end(i)];
        let angle = t.find('°').and_then(|j| {
            let n: String = t[..j].trim_end().chars().rev().take_while(|ch| ch.is_ascii_digit() || *ch == '.').collect::<Vec<_>>().into_iter().rev().collect();
            n.parse().ok()
        });
        c.countersink = diameter_in(t).or_else(|| size_before(i)).map(|d| (d, angle));
    }
    let s = s[..hole_end.min(s.len())].to_string();
    let upper = upper[..hole_end.min(upper.len())].to_string();

    // A count: "6x", "6 X", "(4x)", "4 HOLES", "4 OFF", "4 PLCS".
    let words: Vec<&str> = upper.split([' ', '(', ')']).filter(|w| !w.is_empty()).collect();
    for (k, w) in words.iter().enumerate() {
        let digits: String = w.chars().take_while(|ch| ch.is_ascii_digit()).collect();
        if digits.is_empty() || digits.len() > 3 {
            continue;
        }
        let rest = &w[digits.len()..];
        let n: usize = digits.parse().unwrap_or(0);
        // ("2-Ø10", "4-M6": a count joined by a dash, as Japanese and Chinese drawings write it.)
        let dashed = rest.strip_prefix('-').is_some_and(|r| r.starts_with('Ø') || r.starts_with('⌀') || (r.starts_with('M') && r[1..].starts_with(|ch: char| ch.is_ascii_digit())));
        if dashed || (rest == "X" || rest == "×") || (rest.is_empty() && words.get(k + 1).is_some_and(|x| *x == "X" || *x == "×" || x.starts_with("HOLE") || ["OFF", "PLCS", "PLCS.", "PLC", "PLACES", "PL", "PL."].contains(x))) {
            c.count = Some(n).filter(|&n| n > 0);
            break;
        }
    }
    // A diameter: "Ø4", "Ø 3.4", "DIA 10.5", "4 DIA". (Fractions of an inch are not read.)
    if let Some(i) = s.find('Ø') {
        c.diameter = number_at(&s[i + 'Ø'.len_utf8()..]).map(|(v, _)| v);
    }
    if c.diameter.is_none() {
        if let Some(i) = upper.find("DIA") {
            let after = &upper[i + 3..];
            let after = after.trim_start_matches(['.', 'M', 'E', 'T', 'R']);
            c.diameter = number_at(after).map(|(v, _)| v).or_else(|| {
                // "4 DIA" / "4mm dia" / "1/4 DIA": the number before it.
                last_number(upper[..i].trim_end().trim_end_matches("MM").trim_end())
            });
        }
    }
    // An inch drawing's drill size with no sign: ".201 DRILL", "DRILL .201", ".397 THRU". (Not a
    // count, "4 THRU" being no size, so only a number with a decimal point or a fraction.)
    if c.diameter.is_none() && c.thread.is_none() {
        let ws: Vec<&str> = upper.split(|ch: char| ch.is_whitespace() || ch == ',').filter(|w| !w.is_empty()).collect();
        let sized = |w: &str| (w.contains('.') || w.contains('/')).then(|| number_at(w).filter(|(_, used)| *used == w.len()).map(|(v, _)| v)).flatten().filter(|v| *v > 0.0);
        c.diameter = ws.windows(2).find_map(|p| {
            let word = p[1].trim_end_matches('.');
            (["DRILL", "THRU", "THROUGH", "DR", "REAM"].contains(&word)).then(|| sized(p[0])).flatten()
        }).or_else(|| ws.windows(2).find_map(|p| (p[0] == "DRILL" || p[0] == "REAM").then(|| sized(p[1])).flatten()));
    }
    // A depth: "↧6", "DEPTH 6.7", "DP 6", "6 DEEP".
    if let Some(i) = s.find('↧') {
        c.depth = number_at(&s[i + '↧'.len_utf8()..]).map(|(v, _)| v);
    }
    for key in ["DEPTH", "DP "] {
        if c.depth.is_none() {
            if let Some(i) = upper.find(key) {
                c.depth = number_at(&upper[i + key.len()..]).map(|(v, _)| v);
            }
        }
    }
    // "10 DP" (the number before it, "DP" a word of its own, as "6 DEEP" has it). A tapped
    // hole's note can give the thread's depth and the drill's ("M6 TAP 10 DP, DRILL Ø5 15 DP"):
    // the hole is the drill's, the deeper.
    if c.depth.is_none() {
        let words: Vec<&str> = upper.split(|ch: char| ch.is_whitespace() || ch == ',').filter(|w| !w.is_empty()).collect();
        c.depth = words.windows(2).filter_map(|p| (p[1] == "DP" || p[1] == "DP.").then(|| p[0].parse::<f64>().ok()).flatten().filter(|v| *v > 0.0)).reduce(f64::max);
    }
    if c.depth.is_none() {
        if let Some(i) = upper.find("DEEP") {
            let before = upper[..i].trim_end().trim_end_matches("MM").trim_end();
            let n: String = before.chars().rev().take_while(|ch| ch.is_ascii_digit() || *ch == '.').collect::<Vec<_>>().into_iter().rev().collect();
            c.depth = n.parse().ok();
        }
    }
    // Right through: "THRU", "THROUGH", "THRO'" (but not "THRU ONE SIDE", through one wall of a
    // tube, which a part made from views cannot say).
    c.through = ["THRU", "THROUGH", "THRO'"].iter().any(|k| upper.contains(k)) && !upper.contains("ONE SIDE");
    // A thread: "M3", "M3x0.5", "M10" (a word of its own), "10-24 UNC", or a tap.
    for w in s.split([' ', ',', '(', ')']) {
        // (A count before a dash, "4-M6", and a tolerance class after one, "M6x1.0-6H", are not
        // part of the size.)
        let w = match w.split_once('-') {
            Some((n, rest)) if !n.is_empty() && n.chars().all(|ch| ch.is_ascii_digit()) => rest,
            _ => w,
        };
        let w = w.split('-').next().unwrap_or(w);
        let w2 = w.to_uppercase();
        if let Some(rest) = w2.strip_prefix('M') {
            if rest.chars().next().is_some_and(|ch| ch.is_ascii_digit()) && rest.chars().all(|ch| ch.is_ascii_digit() || ch == '.' || ch == 'X') {
                c.thread = Some(w.to_string());
                break;
            }
        }
    }
    if c.thread.is_none() {
        // "10-24 UNC", "1/4-20 UNC-2B": a size with a dash, then UNC, UNF or UNEF.
        let ws: Vec<&str> = s.split(' ').collect();
        let unified = ws.iter().position(|w| ["UNC", "UNF", "UNEF"].iter().any(|u| w.to_uppercase().trim_end_matches(|ch: char| ch == '-' || ch.is_ascii_alphanumeric() && ch != 'C' && ch != 'F').starts_with(u)));
        if let Some(k) = unified.filter(|&k| k > 0 && ws[k - 1].contains('-') && ws[k - 1].chars().next().is_some_and(|ch| ch.is_ascii_digit() || ch == '#')) {
            c.thread = Some(format!("{} {}", ws[k - 1], ws[k]));
        } else if let Some(t) = ws.iter().find_map(|w| unified_series(w)) {
            // "1/4-20 TAP", "#10-32 THRU": a standard size and pitch, its series known from them.
            c.thread = Some(t);
        } else if upper.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '&').any(|w| w == "TAP" || w == "TAPPED" || w == "D&T") {
            c.thread = Some("tapped".into());
        }
    }
    // A clearance hole for a screw ("Ø8.5 (M8 clearance)") is not threaded.
    if upper.contains("CLEARANCE") || upper.contains("CLR") {
        c.thread = None;
    }
    Some(c)
}

/// The hole callouts on a drawing, each with its leader's tip where a LEADER starts by it.
pub fn find(drawing: &Drawing) -> Vec<Callout> {
    let lines: Vec<(Point, Point)> = drawing
        .entities
        .iter()
        .filter_map(|e| match e.shape {
            Shape::Line { a, b } if (a[0] - b[0]).hypot(a[1] - b[1]) > 1e-9 => Some((a, b)),
            _ => None,
        })
        .collect();
    let circles: Vec<(Point, f64)> = drawing
        .entities
        .iter()
        .filter_map(|e| match e.shape {
            Shape::Circle { centre, radius } => Some((centre, radius)),
            _ => None,
        })
        .collect();
    let leaders: Vec<&Vec<Point>> = drawing
        .entities
        .iter()
        .filter_map(|e| match &e.shape {
            Shape::Leader { points } => Some(points),
            _ => None,
        })
        .collect();
    let mut out = Vec::new();
    for e in &drawing.entities {
        let Shape::Text { at, text } = &e.shape else { continue };
        let Some(mut c) = parse(text) else { continue };
        c.at = *at;
        // A leader whose far end is by the note: within a few of the note's letters.
        let size = c.text.chars().count() as f64;
        let near = |p: Point| (p[0] - at[0]).abs() < size * 4.0 && (p[1] - at[1]).abs() < 8.0;
        c.tip = leaders
            .iter()
            .filter(|l| near(*l.last().unwrap()))
            .min_by(|a, b| {
                let d = |p: Point| (p[0] - at[0]).hypot(p[1] - at[1]);
                d(*a.last().unwrap()).total_cmp(&d(*b.last().unwrap()))
            })
            .map(|l| l[0])
            // Else a leader drawn as plain lines (exploded, as many programs export one): a
            // line, or two or three joined end to end, from by the note out to its tip. Only
            // for a note giving no diameter, which nothing else can place (one that gives a
            // diameter goes to the holes of that size).
            .or_else(|| c.diameter.is_none().then(|| plain_leader(&lines, &circles, near)).flatten());
        out.push(c);
    }
    out
}

/// A leader drawn as plain lines: from an end by the note (`near`), through up to two more lines
/// joined end to end, the chain's far end, where it points into a circle (a hole's note's leader
/// does; an outline's edge passing by the note does not). The one most nearly at a centre.
fn plain_leader(lines: &[(Point, Point)], circles: &[(Point, f64)], near: impl Fn(Point) -> bool) -> Option<Point> {
    let joined = |p: Point, q: Point| (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-6;
    let mut best: Option<(f64, Point)> = None;
    for (i, &(a, b)) in lines.iter().enumerate() {
        for (start, mut end) in [(a, b), (b, a)] {
            if !near(start) || near(end) {
                continue;
            }
            let mut len = (end[0] - start[0]).hypot(end[1] - start[1]);
            let mut used = vec![i];
            for _ in 0..2 {
                let next = lines.iter().enumerate().find(|(j, (p, q))| !used.contains(j) && (joined(*p, end) || joined(*q, end)));
                let Some((j, &(p, q))) = next else { break };
                let far = if joined(p, end) { q } else { p };
                // (Not back towards the note: a box round it, or the note's underline.)
                if near(far) {
                    break;
                }
                len += (far[0] - end[0]).hypot(far[1] - end[1]);
                used.push(j);
                end = far;
            }
            let _ = len;
            // How far into a circle it points, as a share of the radius (within 1.5).
            let into = circles.iter().map(|&(c, r)| (end[0] - c[0]).hypot(end[1] - c[1]) / r.max(1e-9)).fold(f64::MAX, f64::min);
            if into <= 1.5 && best.is_none_or(|(b, _)| into < b) {
                best = Some((into, end));
            }
        }
    }
    best.map(|(_, tip)| tip)
}

/// What part of a note a circle is: the hole itself, or the counterbore around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Hole,
    Counterbore,
    Countersink,
}

/// The note for a hole of `diameter` centred at `centre` (drawing units), and which part of it
/// the circle is: the one whose leader points into it, else the one note giving that diameter
/// (where two notes give it, neither, as which is meant cannot be told). A circle the size of a
/// note's counterbore is its counterbore, the size of its countersink its countersink. Where
/// notes of that size say different things, the one whose leader points at a hole of the size in
/// a row with this one (`holes`: the view's holes, centres and diameters).
pub fn for_hole<'a>(callouts: &'a [Callout], centre: Point, diameter: f64, holes: &[(Point, f64)]) -> Option<(&'a Callout, Part)> {
    let r = diameter / 2.0;
    let close = |a: f64, b: f64| (a - b).abs() <= (0.005 * b).max(0.01);
    let part = |c: &Callout| {
        if c.diameter.is_some_and(|d| close(diameter, d)) {
            Part::Hole
        } else if c.counterbore.is_some_and(|(d, _)| close(diameter, d)) {
            Part::Counterbore
        } else if c.countersink.is_some_and(|(d, _)| close(diameter, d)) {
            Part::Countersink
        } else {
            Part::Hole
        }
    };
    // (A leader to a counterbored hole points inside its counterbore: up to 1.5 of its radius
    // from the centre, the counterbore's where the circle is the hole.)
    let reach = |c: &Callout| c.counterbore.or(c.countersink).map_or(r, |(d, _)| (d / 2.0).max(r)) * 1.5 + 1e-6;
    let by_tip = callouts.iter().filter(|c| c.tip.is_some_and(|t| (t[0] - centre[0]).hypot(t[1] - centre[1]) <= reach(c))).min_by(|a, b| {
        let d = |c: &Callout| c.tip.map_or(f64::MAX, |t| (t[0] - centre[0]).hypot(t[1] - centre[1]));
        d(a).total_cmp(&d(b))
    });
    if let Some(c) = by_tip {
        return Some((c, part(c)));
    }
    // (A thread's note with no diameter, "4x M6 TAP", is for the holes drawn the size of the one
    // its leader points at: the tap drill drawn.)
    let led_to_this_size = |c: &Callout| {
        c.diameter.is_none() && c.thread.is_some() && c.count.is_some_and(|n| n > 1) && c.tip.is_some_and(|t| holes.iter().any(|&(h, d)| close(d, diameter) && (t[0] - h[0]).hypot(t[1] - h[1]) <= 1.5 * d / 2.0 + 1e-6))
    };
    let same = |c: &&Callout| c.diameter.is_some_and(|d| close(diameter, d)) || c.counterbore.or(c.countersink).is_some_and(|(d, _)| close(diameter, d)) || led_to_this_size(c);
    let matching: Vec<&Callout> = callouts.iter().filter(same).collect();
    let first = *matching.first()?;
    if matching.iter().all(|c| c.depth == first.depth && c.through == first.through && c.counterbore == first.counterbore && c.countersink == first.countersink) {
        return Some((first, part(first)));
    }
    // Notes of that size saying different things: the one whose leader points at a hole of this
    // size in a row with this one (level with it, or above it), where only one does, as holes
    // made alike are set out in rows ("2x" pointing at the first of a pair).
    let line = (0.02 * diameter).max(0.05);
    let in_row = |c: &&Callout| {
        c.tip.is_some_and(|t| {
            holes.iter().any(|&(h, d)| {
                close(d, diameter) && (t[0] - h[0]).hypot(t[1] - h[1]) <= reach(c) && (h[0] - centre[0]).hypot(h[1] - centre[1]) > line && ((h[0] - centre[0]).abs() < line || (h[1] - centre[1]).abs() < line)
            })
        })
    };
    let rows: Vec<&Callout> = matching.iter().copied().filter(in_row).collect();
    match rows.as_slice() {
        [only] => Some((*only, part(only))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pockets_depth_note_gives_only_a_depth() {
        assert_eq!(depth_only("6 DEEP"), Some(6.0));
        assert_eq!(depth_only("DEPTH 4.5"), Some(4.5));
        assert_eq!(depth_only("POCKET \u{21A7}3"), Some(3.0));
        // A hole's note is not a pocket's.
        assert_eq!(depth_only("Ø6 6 DEEP"), None);
        assert_eq!(depth_only("M6 TAP 10 DEEP"), None);
        assert_eq!(depth_only("4x 5 DEEP"), None);
        assert_eq!(depth_only("THRU"), None);
    }

    #[test]
    fn threads_are_written_as_solidcrafts_thread_sizes() {
        assert_eq!(designation("M6").as_deref(), Some("M6"));
        assert_eq!(designation("m3x0.5").as_deref(), Some("M3X0.5"));
        assert_eq!(designation("10-24 UNC").as_deref(), Some("#10-24 UNC"));
        assert_eq!(designation("#10-32 UNF").as_deref(), Some("#10-32 UNF"));
        assert_eq!(designation("1/4-20 UNC").as_deref(), Some("1/4-20 UNC"));
        assert_eq!(designation("tapped"), None);
    }

    #[test]
    fn hole_notes_are_read_for_their_count_size_depth_and_thread() {
        let c = parse("6x %%c4 \\U+21A76\\PM3 heat-set inserts").unwrap();
        assert_eq!((c.count, c.diameter, c.depth, c.through), (Some(6), Some(4.0), Some(6.0), false));
        assert_eq!(c.thread.as_deref(), Some("M3"));
        let c = parse("6x {\\fArial|b0;%%c3.4} THRU").unwrap();
        assert_eq!((c.count, c.diameter, c.through, c.thread.clone()), (Some(6), Some(3.4), true, None));
        let c = parse("6x %%c4.0 DEPTH 6.7 for M3x5.7 heat-set insert").unwrap();
        assert_eq!((c.diameter, c.depth), (Some(4.0), Some(6.7)));
        let c = parse("10-24 UNC - 2B TAP  THRU \\P#25 DRILL ( 0.150 )  THRU").unwrap();
        assert_eq!((c.thread.as_deref(), c.through), (Some("10-24 UNC"), true));
        let c = parse("drill\\~blind\\~4mm\\~dia").unwrap_or(Callout { text: String::new(), count: None, diameter: None, depth: None, through: false, thread: None, counterbore: None, countersink: None, at: [0.0; 2], tip: None });
        assert_eq!(c.diameter, None, "a diameter with nothing else said is not a callout");
        let c = parse("2x holes, DIA 10.5 (M10 clearance)").unwrap();
        assert_eq!((c.count, c.diameter, c.thread.clone()), (Some(2), Some(10.5), None));
        let c = parse("Ø8 12 DEEP").unwrap();
        assert_eq!(c.depth, Some(12.0));
        assert!(!parse("%%C5 OR %%C1/4\"\\PTHRU ONE SIDE\\PDRAIN HOLE").is_some_and(|c| c.through));
        assert!(parse("L-BRACKET 100 x 72 x 60").is_none());
        assert!(parse("R2 (4x)").is_none());
        // The diameter sign as other fonts and drawings write it.
        for t in ["∅6 THRU", "⌀6 THRU", "φ6 THRU", "Φ6 THRU", "ø6 THRU", "\\U+2205 6 THRU"] {
            assert_eq!(parse(t).map(|c| c.diameter), Some(Some(6.0)), "{t}");
        }
        // A count joined by a dash.
        let c = parse("2-Ø10 THRU").unwrap();
        assert_eq!((c.count, c.diameter, c.through), (Some(2), Some(10.0), true));
        let c = parse("4-M6 THRU").unwrap();
        assert_eq!((c.count, c.thread.as_deref()), (Some(4), Some("M6")));
        // Inch notes: a fraction before DIA, a drill size with no sign, a thread by size and
        // pitch alone.
        assert_eq!(parse("1/4 DIA THRU").unwrap().diameter, Some(0.25));
        let c = parse("2X .201 DRILL x .75 DP").unwrap();
        assert_eq!((c.count, c.diameter, c.depth), (Some(2), Some(0.201), Some(0.75)));
        assert_eq!(parse(".397 THRU").unwrap().diameter, Some(0.397));
        assert_eq!(parse("DRILL .257 THRU").unwrap().diameter, Some(0.257));
        assert_eq!(parse("1/4-20 TAP .50 DP").unwrap().thread.as_deref(), Some("1/4-20 UNC"));
        assert_eq!(parse("#10-32 THRU").unwrap().thread.as_deref(), Some("#10-32 UNF"));
        assert_eq!(parse("10-24 TAP THRU").unwrap().thread.as_deref(), Some("#10-24 UNC"));
        // A count is no size, and a thread's note keeps its thread.
        assert_eq!(parse("4 THRU"), None);
        assert_eq!(parse("2X 1/4-20 THRU").unwrap().diameter, None);
        // Letters whose capitals are longer or several ("ß", the ligature "ﬁ" a PDF can give,
        // "İ"): read without splitting a character.
        for t in ["  ﬁ", " .MODΐ⌴ß\\POFF", " /MODİPLATE.{ﬁ", "Ø6 THRU ﬁNISH", "GROß Ø8 THRU"] {
            let _ = parse(t);
        }
        assert_eq!(parse("Ø6 THRU ﬁNISH").unwrap().diameter, Some(6.0));
        // Counts in words, before or after: "4 OFF", "4 PLCS".
        let c = parse("4 OFF %%c6 THRU").unwrap();
        assert_eq!((c.count, c.diameter, c.through), (Some(4), Some(6.0), true));
        assert_eq!(parse("Ø6 THRU 4 OFF").unwrap().count, Some(4));
        let c = parse("DRILL Ø6 4 PLCS").unwrap();
        assert_eq!((c.count, c.diameter), (Some(4), Some(6.0)));
        assert_eq!(parse("4 OFF M6 TAPPED").unwrap().count, Some(4));
        // A thread's tolerance class, and a depth before "DP".
        let c = parse("M6x1.0-6H ↧12").unwrap();
        assert_eq!((c.thread.as_deref(), c.depth), (Some("M6x1.0"), Some(12.0)));
        assert_eq!(parse("M8-6H THRU").unwrap().thread.as_deref(), Some("M8"));
        let c = parse("M6 TAP 10 DP, DRILL Ø5 15 DP").unwrap();
        assert_eq!((c.thread.as_deref(), c.depth), (Some("M6"), Some(15.0)));
        // Counterbores and countersinks written other ways.
        let c = parse("Ø6.6 THRU, C'BORE Ø11 x 6.8 DP").unwrap();
        assert_eq!((c.diameter, c.counterbore), (Some(6.6), Some((11.0, Some(6.8)))));
        let c = parse("Ø6.6 THRU C/BORE Ø11 X 6.5 DEEP").unwrap();
        assert_eq!((c.depth, c.through, c.counterbore), (None, true, Some((11.0, Some(6.5)))));
        let c = parse("Ø6.6 DRILL THRU, Ø11 C'BORE 6.8 DEEP").unwrap();
        assert_eq!((c.diameter, c.counterbore), (Some(6.6), Some((11.0, Some(6.8)))));
        let c = parse("Ø6.6 THRU, Ø11 CBORE x 6.8").unwrap();
        assert_eq!(c.counterbore, Some((11.0, Some(6.8))));
        let c = parse("Ø5.5 THRO' C'SUNK Ø10").unwrap();
        assert_eq!((c.diameter, c.countersink), (Some(5.5), Some((10.0, None))));
        let c = parse("Ø9 THRU, SPOTFACE Ø18 x 1 DP").unwrap();
        assert_eq!(c.counterbore, Some((18.0, Some(1.0))));
        // A countersink's angle after X is no depth.
        assert_eq!(parse("Ø6.6 THRU ⌵Ø12 X 90°").unwrap().countersink, Some((12.0, Some(90.0))));
    }

    #[test]
    fn a_counterbore_or_countersink_is_read_apart_from_its_hole() {
        let c = parse("2x %%c6.6 THRU\\P\\U+2334%%c11 \\U+21A76.8").unwrap();
        assert_eq!((c.count, c.diameter, c.depth, c.through), (Some(2), Some(6.6), None, true));
        assert_eq!(c.counterbore, Some((11.0, Some(6.8))));
        let c = parse("Ø9 THRU, C'BORE Ø15 DEPTH 8.5").unwrap();
        assert_eq!((c.diameter, c.depth, c.through, c.counterbore), (Some(9.0), None, true, Some((15.0, Some(8.5)))));
        let c = parse("4X Ø6.6 ↧12 CSK Ø12 X 90°").unwrap();
        assert_eq!((c.diameter, c.depth, c.countersink), (Some(6.6), Some(12.0), Some((12.0, Some(90.0)))));
        let c = parse("Ø11 SPOTFACE Ø20").unwrap();
        assert_eq!((c.diameter, c.counterbore), (Some(11.0), Some((20.0, None))));
        // "SF" and "CB" only as words: not inside "SFC" or "CBS".
        assert_eq!(parse("Ø5 THRU CBS").unwrap().counterbore, None);
        // The circles: the hole, its counterbore.
        let mut c = parse("2x %%c6.6 THRU \\U+2334%%c11 \\U+21A76.8").unwrap();
        c.at = [50.0, 95.0];
        let notes = [c];
        assert_eq!(for_hole(&notes, [15.0, 60.0], 6.6, &[]).map(|(_, p)| p), Some(Part::Hole));
        assert_eq!(for_hole(&notes, [15.0, 60.0], 11.0, &[]).map(|(_, p)| p), Some(Part::Counterbore));
        let notes = [parse("2x Ø6.6 THRU ⌵Ø12 X 90°").unwrap()];
        assert_eq!(for_hole(&notes, [0.0, 0.0], 12.0, &[]).map(|(_, p)| p), Some(Part::Countersink));
        // "4x M6 TAP" (no diameter) on a leader to one of four holes drawn at 5: all four, not
        // a hole of another size.
        let mut tap = parse("4x M6 TAP THRU").unwrap();
        tap.tip = Some([50.0, 30.0]);
        let notes = vec![tap];
        let holes = vec![([50.0, 30.0], 5.0), ([75.0, 30.0], 5.0), ([10.0, 15.0], 5.0), ([90.0, 50.0], 8.0)];
        assert!(for_hole(&notes, [75.0, 30.0], 5.0, &holes).is_some());
        assert!(for_hole(&notes, [10.0, 15.0], 5.0, &holes).is_some());
        assert!(for_hole(&notes, [90.0, 50.0], 8.0, &holes).is_none());
        // A leader drawn as plain lines: the chain from by the note into the hole, not the
        // outline's edge that also passes by the note.
        let lines = vec![([31.5, 21.5], [45.0, 33.0]), ([45.0, 33.0], [48.0, 33.0]), ([60.0, 40.0], [60.0, 0.0])];
        let near = |p: Point| (p[0] - 48.0).abs() < 48.0 && (p[1] - 34.0).abs() < 8.0;
        assert_eq!(plain_leader(&lines, &[([30.0, 20.0], 2.5)], near), Some([31.5, 21.5]));
        assert_eq!(plain_leader(&lines, &[], near), None);
    }
}
