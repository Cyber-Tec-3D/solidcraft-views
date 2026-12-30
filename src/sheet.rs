//! Sheet metal from a flat pattern: a plate's one view (its thickness known) with bend lines
//! across it, each with a note saying which way and how far it bends ("UP 90° R2",
//! "BEND DOWN 45°"). The plate is made as SolidCraft sheet metal and folded along each noted
//! bend line, so its flat pattern is the drawing's.

use crate::dxf::{Drawing, Shape, Style};
use crate::dxf::Point;
use crate::views::View;

/// A bend line of a flat pattern and what its note says.
#[derive(Clone, Debug, PartialEq)]
pub struct Bend {
    /// The bend line's entity.
    pub entity: usize,
    /// Its ends (drawing units).
    pub a: Point,
    pub b: Point,
    /// Folded up (towards the viewer) or down.
    pub up: bool,
    /// The bend angle, degrees (90 for a right angle).
    pub angle: f64,
    /// The inside radius the note gives, drawing units.
    pub radius: Option<f64>,
    pub note: String,
}

/// What a bend note says: up or down, the angle (90 when it gives none) and the inside radius,
/// if any. "UP 90° R2", "BEND DOWN 45", "DN 90 IR 1.5", "90° UP". None for a note naming no way.
pub fn note(text: &str) -> Option<(bool, f64, Option<f64>)> {
    let t = crate::callouts::plain(text).to_uppercase().replace("DEG", "°");
    if t.chars().count() > 60 {
        return None;
    }
    // ("R=2", "IR:1.5": the sign splits the word from its number.)
    let words: Vec<&str> = t.split(|c: char| c.is_whitespace() || c == ',' || c == '=' || c == ':').filter(|w| !w.is_empty()).collect();
    let up = words.iter().any(|w| *w == "UP");
    let down = words.iter().any(|w| *w == "DOWN" || *w == "DN");
    if up == down {
        return None;
    }
    let number = |s: &str| -> Option<f64> {
        let n: String = s.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        n.parse().ok()
    };
    // The angle: a number marked "°", else a bare number next to UP or DOWN.
    let mut angle = words.iter().find(|w| w.ends_with('°') || w.contains('°')).and_then(|w| number(w.trim_start_matches(|c: char| !c.is_ascii_digit())));
    if angle.is_none() {
        let k = words.iter().position(|w| *w == "UP" || *w == "DOWN" || *w == "DN")?;
        angle = [k + 1, k.wrapping_sub(1)].iter().filter_map(|&i| words.get(i)).find_map(|w| number(w));
    }
    let angle = angle.unwrap_or(90.0);
    if !(angle > 0.0 && angle < 180.0) {
        return None;
    }
    // The radius: "R2", "R 2", "R=2", "IR2", "IR 2", "IR=2", "RAD 2", "RADIUS 2", "INSIDE RADIUS 2".
    let mut radius = None;
    for (i, w) in words.iter().enumerate() {
        for key in ["IR", "RADIUS", "RAD", "R"] {
            if let Some(rest) = w.strip_prefix(key) {
                let v = if rest.is_empty() { words.get(i + 1).and_then(|n| number(n)) } else { number(rest) };
                if v.is_some() && radius.is_none() {
                    radius = v;
                }
            }
        }
    }
    Some((up, angle, radius.filter(|&r| r > 0.0)))
}

/// The flat pattern's bend lines and their notes: straight lines of the view drawn as centre,
/// phantom or hidden lines (or on a layer named for bends), running edge to edge across the
/// plate (each end on its outline). Each takes the nearest bend note, by its text or its
/// leader's tip. Also how many bend lines no note was found for.
pub fn find(drawing: &Drawing, view: &View) -> (Vec<Bend>, usize) {
    let [lo, hi] = view.extent;
    let size = (hi[0] - lo[0]).max(hi[1] - lo[1]);
    let tol = (size * 2e-3).max(2.0 * drawing.precision) + 1e-6;
    // The plate's outline: its solid segments.
    let outline: Vec<[Point; 2]> = view
        .entities
        .iter()
        .filter(|&&i| drawing.entities[i].style == Style::Solid)
        .flat_map(|&i| crate::geom::segments(&drawing.entities[i].shape))
        .flat_map(|s| s.windows(2).map(|w| [w[0], w[1]]).collect::<Vec<_>>())
        .collect();
    let near_outline = |p: Point| outline.iter().any(|s| point_to_segment(p, s[0], s[1]) <= tol);
    let mut lines: Vec<(usize, Point, Point)> = Vec::new();
    for &i in &view.entities {
        let e = &drawing.entities[i];
        let Shape::Line { a, b } = e.shape else { continue };
        let bend_layer = e.layer.to_uppercase().contains("BEND");
        if e.style == Style::Solid && !bend_layer {
            continue;
        }
        if (a[0] - b[0]).hypot(a[1] - b[1]) < 0.1 * size || !near_outline(a) || !near_outline(b) {
            continue;
        }
        lines.push((i, a, b));
    }
    // Bend notes anywhere on the sheet, by their text's place and any leader's tip.
    let leaders: Vec<&Vec<Point>> = drawing.entities.iter().filter_map(|e| match &e.shape {
        Shape::Leader { points } if points.len() >= 2 => Some(points),
        _ => None,
    }).collect();
    let mut notes: Vec<(Vec<Point>, (bool, f64, Option<f64>), String)> = Vec::new();
    for e in &drawing.entities {
        let Shape::Text { at, text } = &e.shape else { continue };
        let Some(n) = note(text) else { continue };
        let mut places = vec![*at];
        let chars = crate::callouts::plain(text).chars().count() as f64;
        for l in &leaders {
            let end = *l.last().unwrap();
            if (end[0] - at[0]).abs() < chars * 4.0 && (end[1] - at[1]).abs() < 8.0 {
                places.push(l[0]);
            }
        }
        notes.push((places, n, crate::callouts::plain(text)));
    }
    // A note for all the bends ("ALL BENDS UP 90° R1", "BENDS UP 90° UNLESS NOTED"): for each
    // bend line no note of its own is found for. (Not one by a bend line: that one is its own.)
    let general: Option<&(Vec<Point>, (bool, f64, Option<f64>), String)> = notes.iter().find(|(_, _, text)| {
        let t = text.to_uppercase();
        t.contains("ALL BENDS") || t.contains("ALL BEND") || t.contains("UNLESS") || t.contains("U.N.O") || t.contains("UNO ")
    });
    let notes: Vec<&(Vec<Point>, (bool, f64, Option<f64>), String)> = notes.iter().filter(|n| general.is_none_or(|g| !std::ptr::eq(*n, g))).collect();
    let reach = (0.15 * size).max(15.0);
    let mut bends = Vec::new();
    let mut unnoted = 0;
    for &(i, a, b) in &lines {
        // The note nearest this line that is nearer to it than to any other bend line.
        let dist = |places: &Vec<Point>, (a, b): (Point, Point)| places.iter().map(|&p| point_to_segment(p, a, b)).fold(f64::MAX, f64::min);
        let best = notes
            .iter()
            .filter(|(places, _, _)| dist(places, (a, b)) <= reach)
            .filter(|(places, _, _)| lines.iter().all(|&(j, c, d)| j == i || dist(places, (c, d)) >= dist(places, (a, b))))
            .min_by(|x, y| dist(&x.0, (a, b)).total_cmp(&dist(&y.0, (a, b))));
        match best.copied().or(general) {
            Some((_, (up, angle, radius), text)) => bends.push(Bend { entity: i, a, b, up: *up, angle: *angle, radius: *radius, note: text.clone() }),
            None => unnoted += 1,
        }
    }
    (bends, unnoted)
}

/// The distance from `p` to the segment `a`–`b`.
fn point_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bend_notes_radius_is_read_however_written() {
        assert_eq!(note("UP 90° R2"), Some((true, 90.0, Some(2.0))));
        assert_eq!(note("BEND UP 90° R=2"), Some((true, 90.0, Some(2.0))));
        assert_eq!(note("DOWN 90° IR=1.5"), Some((false, 90.0, Some(1.5))));
        assert_eq!(note("UP 90° INSIDE RADIUS 2"), Some((true, 90.0, Some(2.0))));
        assert_eq!(note("DN 45° RAD:3"), Some((false, 45.0, Some(3.0))));
        assert_eq!(note("BEND DN 90°"), Some((false, 90.0, None)));
    }

    #[test]
    fn a_flat_patterns_bend_lines_take_their_notes() {
        let path = format!("{}/tests/drawings/real/flat-bracket.dxf", env!("CARGO_MANIFEST_DIR"));
        let d = crate::dxf::read(&std::fs::read(path).unwrap()).unwrap();
        let mut l = crate::views::find(&d, None);
        l.set_thickness(&d, None);
        assert_eq!(l.thickness.map(|t| t.0), Some(2.0));
        let mut bends: Vec<(f64, bool, f64, Option<f64>)> = l.bends.iter().map(|b| (b.a[0], b.up, b.angle, b.radius)).collect();
        bends.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(bends, vec![(20.0, true, 90.0, Some(2.0)), (80.0, false, 90.0, Some(2.0))]);
        assert_eq!(l.unnoted_bends, 0);
        // Radii written with a sign: "R=4", "IR=4".
        let path = format!("{}/tests/drawings/real/radius-sign-bracket.dxf", env!("CARGO_MANIFEST_DIR"));
        let d = crate::dxf::read(&std::fs::read(path).unwrap()).unwrap();
        let mut l = crate::views::find(&d, None);
        l.set_thickness(&d, None);
        let radii: Vec<Option<f64>> = l.bends.iter().map(|b| b.radius).collect();
        assert_eq!(radii, vec![Some(4.0), Some(4.0)]);
    }

    #[test]
    fn a_note_for_all_bends_folds_those_with_no_note() {
        let path = format!("{}/tests/drawings/real/flat-channel.dxf", env!("CARGO_MANIFEST_DIR"));
        let d = crate::dxf::read(&std::fs::read(path).unwrap()).unwrap();
        let mut l = crate::views::find(&d, None);
        l.set_thickness(&d, None);
        assert_eq!(l.bends.len(), 2);
        assert!(l.bends.iter().all(|b| b.up && b.angle == 90.0 && b.radius == Some(1.5)));
        assert_eq!(l.unnoted_bends, 0);
    }

    #[test]
    fn bend_notes_say_which_way_how_far_and_how_round() {
        assert_eq!(note("UP 90° R2"), Some((true, 90.0, Some(2.0))));
        assert_eq!(note("BEND DOWN 45"), Some((false, 45.0, None)));
        assert_eq!(note("DN 90 IR 1.5"), Some((false, 90.0, Some(1.5))));
        assert_eq!(note("90° UP"), Some((true, 90.0, None)));
        assert_eq!(note("BEND UP"), Some((true, 90.0, None)));
        assert_eq!(note("UP 120DEG"), Some((true, 120.0, None)));
        // Not bend notes.
        assert_eq!(note("UP AND DOWN"), None);
        assert_eq!(note("4x Ø6 THRU"), None);
        assert_eq!(note("BEND"), None);
    }
}
