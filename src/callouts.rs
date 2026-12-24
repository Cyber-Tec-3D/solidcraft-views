//! Hole callouts: the notes that say what a hole is ("6x Ø4 ↧6", "Ø3.4 THRU",
//! "6x Ø4.0 DEPTH 6.7", "10-24 UNC TAP THRU", "M3"), read from a drawing's texts, with the
//! leader's tip where a LEADER points from the note to its hole.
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
    let mut s = out.replace("%%c", "Ø").replace("%%C", "Ø").replace('⌀', "Ø").replace("%%d", "°").replace("%%D", "°");
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    s
}

/// The number at the start of `s` (after spaces), and how many bytes it took.
fn number_at(s: &str) -> Option<(f64, usize)> {
    let t = s.trim_start();
    let skip = s.len() - t.len();
    let n: String = t.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
    let len = n.len();
    let v: f64 = n.trim_end_matches(['.', ',']).replace(',', ".").parse().ok()?;
    Some((v, skip + len))
}

/// What a note says about a hole, if it is a hole's note: a diameter or a thread, and with it a
/// depth, THRU, a thread or a count.
pub fn parse(text: &str) -> Option<Callout> {
    let s = plain(text);
    let upper = s.to_uppercase();
    // A callout is a short note: a table of holes, or a paragraph of notes, is not.
    if s.chars().count() > 90 || upper.contains("TABLE") {
        return None;
    }
    let mut c = Callout { text: s.clone(), count: None, diameter: None, depth: None, through: false, thread: None, at: [0.0, 0.0], tip: None };

    // A count: "6x", "6 X", "(4x)", "4 HOLES".
    let words: Vec<&str> = upper.split([' ', '(', ')']).filter(|w| !w.is_empty()).collect();
    for (k, w) in words.iter().enumerate() {
        let digits: String = w.chars().take_while(|ch| ch.is_ascii_digit()).collect();
        if digits.is_empty() || digits.len() > 3 {
            continue;
        }
        let rest = &w[digits.len()..];
        let n: usize = digits.parse().unwrap_or(0);
        if (rest == "X" || rest == "×") || (rest.is_empty() && words.get(k + 1).is_some_and(|x| *x == "X" || *x == "×" || x.starts_with("HOLE"))) {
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
                // "4 DIA" / "4mm dia": the number before it.
                let before = upper[..i].trim_end().trim_end_matches("MM").trim_end();
                let n: String = before.chars().rev().take_while(|ch| ch.is_ascii_digit() || *ch == '.').collect::<Vec<_>>().into_iter().rev().collect();
                n.parse().ok()
            });
        }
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
        } else if upper.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '&').any(|w| w == "TAP" || w == "TAPPED" || w == "D&T") {
            c.thread = Some("tapped".into());
        }
    }
    // A clearance hole for a screw ("Ø8.5 (M8 clearance)") is not threaded.
    if upper.contains("CLEARANCE") || upper.contains("CLR") {
        c.thread = None;
    }
    let says_something = c.depth.is_some() || c.through || c.thread.is_some() || c.count.is_some();
    (c.diameter.is_some() && says_something || c.thread.is_some()).then_some(c)
}

/// The hole callouts on a drawing, each with its leader's tip where a LEADER starts by it.
pub fn find(drawing: &Drawing) -> Vec<Callout> {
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
            .map(|l| l[0]);
        out.push(c);
    }
    out
}

/// The note for a hole of `diameter` centred at `centre` (drawing units): the one whose leader
/// points into it, else the one note giving that diameter (where two notes give it, neither, as
/// which is meant cannot be told).
pub fn for_hole(callouts: &[Callout], centre: Point, diameter: f64) -> Option<&Callout> {
    let r = diameter / 2.0;
    let by_tip = callouts.iter().filter(|c| c.tip.is_some_and(|t| (t[0] - centre[0]).hypot(t[1] - centre[1]) <= r * 1.5 + 1e-6)).min_by(|a, b| {
        let d = |c: &Callout| c.tip.map_or(f64::MAX, |t| (t[0] - centre[0]).hypot(t[1] - centre[1]));
        d(a).total_cmp(&d(b))
    });
    if by_tip.is_some() {
        return by_tip;
    }
    let same = |c: &&Callout| c.diameter.is_some_and(|d| (d - diameter).abs() <= (0.005 * diameter).max(0.01));
    let mut matching = callouts.iter().filter(same);
    let first = matching.next()?;
    // Two notes of that size saying different things: which is meant cannot be told.
    matching.all(|c| c.depth == first.depth && c.through == first.through).then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let c = parse("drill\\~blind\\~4mm\\~dia").unwrap_or(Callout { text: String::new(), count: None, diameter: None, depth: None, through: false, thread: None, at: [0.0; 2], tip: None });
        assert_eq!(c.diameter, None, "a diameter with nothing else said is not a callout");
        let c = parse("2x holes, DIA 10.5 (M10 clearance)").unwrap();
        assert_eq!((c.count, c.diameter, c.thread.clone()), (Some(2), Some(10.5), None));
        let c = parse("Ø8 12 DEEP").unwrap();
        assert_eq!(c.depth, Some(12.0));
        assert!(!parse("%%C5 OR %%C1/4\"\\PTHRU ONE SIDE\\PDRAIN HOLE").is_some_and(|c| c.through));
        assert!(parse("L-BRACKET 100 x 72 x 60").is_none());
        assert!(parse("R2 (4x)").is_none());
    }
}
