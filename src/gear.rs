//! Spur gears drawn the conventional way: the gear's face as circles (its tip circle, its pitch
//! circle as a centre line) and a note giving its teeth ("MODULE 2, 20 TEETH, PRESSURE ANGLE
//! 20°", or a circular or diametral pitch). The tip circle is drawn again as the teeth's involute
//! outline, so the part is made with its teeth.

use crate::dxf::{Drawing, Point, Shape, Style};
use crate::views::Layout;

/// A gear whose teeth were drawn in: its teeth, module (drawing units), pressure angle and the
/// note that gave them.
#[derive(Clone, Debug, PartialEq)]
pub struct Gear {
    pub teeth: usize,
    pub module: f64,
    pub pressure_angle: f64,
    pub note: String,
}

/// What a drawing's notes say of a gear: its teeth, its module (in the note's units, if given:
/// a circular pitch p gives p/π, a diametral pitch P gives 1/P) and its pressure angle (20° when
/// it gives none). None without both a tooth count and a word naming a gear's pitch or module.
pub fn note(drawing: &Drawing) -> Option<(usize, Option<f64>, f64, String)> {
    let mut text = String::new();
    for e in &drawing.entities {
        if let Shape::Text { text: t, .. } = &e.shape {
            text.push_str(&crate::callouts::plain(t).to_uppercase());
            text.push(' ');
        }
    }
    let words: Vec<String> = text.split(|c: char| c.is_whitespace() || c == ':' || c == ',' || c == '=').filter(|w| !w.is_empty()).map(str::to_string).collect();
    let number = |w: &str| -> Option<f64> {
        let n: String = w.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        n.parse().ok()
    };
    // The number just after a key (or just before it, as in "20 TEETH").
    let after = |key: &str, back: bool| -> Option<f64> {
        let k = words.iter().position(|w| w == key)?;
        let forward = words.get(k + 1).and_then(|w| number(w));
        if back { forward.or_else(|| k.checked_sub(1).and_then(|i| number(&words[i]))) } else { forward }
    };
    // "20 TEETH", "TEETH 20", "Z=20", "20T", "20 T".
    let t_count = || words.iter().enumerate().find_map(|(k, w)| match w.strip_suffix('T') {
        Some(n) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => n.parse::<f64>().ok(),
        Some("") => k.checked_sub(1).and_then(|i| words[i].parse::<f64>().ok()),
        _ => None,
    });
    let teeth = after("TEETH", true).or_else(|| after("Z", false)).or_else(t_count).filter(|&z| z >= 6.0 && z <= 400.0 && z.fract() == 0.0)? as usize;
    let module = if text.contains("CIRCULAR PITCH") {
        after("PITCH", false).map(|p| p / std::f64::consts::PI)
    } else if text.contains("DIAMETRAL PITCH") || words.iter().any(|w| w == "DP") {
        after("PITCH", false).or_else(|| after("DP", false)).filter(|&p| p > 0.0).map(|p| 1.0 / p)
    } else {
        // ("M=2", "M 2": a word of its own, the count found beside it.)
        after("MODULE", false).or_else(|| after("MOD", false)).or_else(|| after("M", false))
    };
    let named = module.is_some() || text.contains("INVOLUTE") || text.contains("GEAR");
    if !named {
        return None;
    }
    let angle = words
        .iter()
        .position(|w| w == "ANGLE")
        .filter(|&k| k > 0 && words[k - 1] == "PRESSURE")
        .and_then(|k| words.get(k + 1).and_then(|w| number(w)))
        .or_else(|| after("PA", false).or_else(|| after("P.A.", false)))
        .filter(|&a| (10.0..=35.0).contains(&a))
        .unwrap_or(20.0);
    // The note as said: the texts that speak of the gear.
    let keys = ["TEETH", "MODULE", "MOD", "PITCH", "PRESSURE", "INVOLUTE", "GEAR", "DP", "Z=", "Z ", "M=", "T "];
    let said: Vec<String> = drawing
        .entities
        .iter()
        .filter_map(|e| match &e.shape {
            Shape::Text { text, .. } => Some(crate::callouts::plain(text)),
            _ => None,
        })
        .filter(|t| keys.iter().any(|k| t.to_uppercase().contains(k)))
        .collect();
    let short: String = said.join(" / ").chars().take(100).collect();
    Some((teeth, module, angle, short))
}

/// Draws a gear's teeth in: a solid circle in a used view whose radius is the tip radius of a
/// gear of the note's teeth (m(z + 2)/2, the module worked out from it, so whatever the units),
/// with the note's module agreeing where it gives one, or a pitch circle of mz/2 drawn as a
/// centre line round the same centre, is replaced by the closed outline of its teeth.
pub fn teeth(drawing: &mut Drawing, layout: &mut Layout) -> Option<Gear> {
    let (z, module, angle, text) = note(drawing)?;
    let zf = z as f64;
    let mut best: Option<(usize, Point, f64)> = None;
    for view in layout.views.iter().filter(|v| v.role != crate::views::Role::Other) {
        let circles: Vec<(usize, Point, f64, Style)> = view
            .entities
            .iter()
            .filter_map(|&i| match drawing.entities[i].shape {
                Shape::Circle { centre, radius } => Some((i, centre, radius, drawing.entities[i].style.clone())),
                _ => None,
            })
            .collect();
        for &(i, c, r, ref style) in &circles {
            if *style != Style::Solid {
                continue;
            }
            let m = 2.0 * r / (zf + 2.0);
            // The note's module agrees (in mm or inches either way), or a pitch circle says so.
            let agrees = module.is_some_and(|n| [1.0, 25.4, 1.0 / 25.4].iter().any(|k| (n * k - m).abs() <= 0.03 * m));
            let pitch = circles.iter().any(|(_, c2, r2, s2)| *s2 == Style::Centre && (c2[0] - c[0]).hypot(c2[1] - c[1]) <= 0.01 * r && (r2 - m * zf / 2.0).abs() <= 0.02 * r);
            if (agrees || pitch) && best.is_none_or(|b| r > b.2) {
                best = Some((i, c, r));
            }
        }
    }
    let (i, c, r) = best?;
    let m = 2.0 * r / (zf + 2.0);
    let outline = involute_outline(c, z, m, angle);
    drawing.entities[i].shape = Shape::Polyline { vertices: outline.into_iter().map(|p| (p, 0.0)).collect(), closed: true };
    // The teeth are the view's outline, not a shape cut inside it.
    for view in layout.views.iter_mut().filter(|v| v.entities.contains(&i)) {
        view.outline.push(i);
    }
    Some(Gear { teeth: z, module: m, pressure_angle: angle, note: text })
}

/// The closed outline of a standard spur gear (addendum m, dedendum 1.25 m) centred at `c`: each
/// tooth's two involute flanks, from the base circle (or the root, where it is outside it) to
/// the tip, joined by its tip land, and the root between teeth.
pub fn involute_outline(c: Point, z: usize, m: f64, pressure_angle: f64) -> Vec<Point> {
    use std::f64::consts::PI;
    let zf = z as f64;
    let rp = m * zf / 2.0;
    let ra = rp + m;
    let rf = (rp - 1.25 * m).max(0.1 * rp);
    let rb = rp * pressure_angle.to_radians().cos();
    // The involute's polar angle at radius r (from where it leaves the base circle).
    let inv = |r: f64| {
        let r = r.max(rb);
        let t = ((r / rb).powi(2) - 1.0).max(0.0).sqrt();
        t - t.atan()
    };
    // Half the tooth's angular thickness at the pitch circle, and the flank's angle there.
    let half = PI / (2.0 * zf);
    let pitch_inv = inv(rp);
    let start = rf.max(rb);
    let steps = 8;
    let polar = |r: f64, a: f64| [c[0] + r * a.cos(), c[1] + r * a.sin()];
    let mut out = Vec::new();
    for k in 0..z {
        let axis = 2.0 * PI * k as f64 / zf;
        // The rising flank (angles below the tooth's axis), root to tip.
        let mut left: Vec<Point> = Vec::new();
        if rf < rb {
            left.push(polar(rf, axis - half - (inv(rb) - pitch_inv)));
        }
        for s in 0..=steps {
            let r = start + (ra - start) * s as f64 / steps as f64;
            left.push(polar(r, axis - half - (inv(r) - pitch_inv)));
        }
        // The falling flank, its mirror, tip to root.
        let mut right: Vec<Point> = Vec::new();
        for s in (0..=steps).rev() {
            let r = start + (ra - start) * s as f64 / steps as f64;
            right.push(polar(r, axis + half + (inv(r) - pitch_inv)));
        }
        if rf < rb {
            right.push(polar(rf, axis + half + (inv(rb) - pitch_inv)));
        }
        out.extend(left);
        out.extend(right);
        // The root between this tooth and the next, as a few points on the root circle.
        let a0 = axis + half + (inv(start) - pitch_inv);
        let a1 = axis + 2.0 * PI / zf - half - (inv(start) - pitch_inv);
        for s in 1..3 {
            out.push(polar(rf, a0 + (a1 - a0) * s as f64 / 3.0));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawing_with(texts: &[&str]) -> Drawing {
        let mut d = crate::dxf::read(b"0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n").unwrap();
        for t in texts {
            d.entities.push(crate::dxf::Entity { shape: Shape::Text { at: [0.0, 0.0], text: t.to_string() }, layer: "0".into(), style: Style::Solid });
        }
        d
    }

    #[test]
    fn gear_notes_give_teeth_module_and_pressure_angle() {
        let n = note(&drawing_with(&["MODULE 2", "20 TEETH", "PRESSURE ANGLE 20°"])).unwrap();
        assert_eq!((n.0, n.1, n.2), (20, Some(2.0), 20.0));
        let n = note(&drawing_with(&["STANDARD INVOLUTE GEAR SHAPE", "CIRCULAR PITCH: .300", "NO. OF TEETH: 15", "PRESSURE ANGLE: 20 °"])).unwrap();
        assert_eq!(n.0, 15);
        assert!((n.1.unwrap() - 0.3 / std::f64::consts::PI).abs() < 1e-9);
        let n = note(&drawing_with(&["DIAMETRAL PITCH 12", "TEETH 24", "PRESSURE ANGLE 14.5"])).unwrap();
        assert_eq!((n.0, n.2), (24, 14.5));
        assert!((n.1.unwrap() - 1.0 / 12.0).abs() < 1e-9);
        // Not a gear's note.
        assert!(note(&drawing_with(&["4x Ø6 THRU", "20 HOLES"])).is_none());
        assert!(note(&drawing_with(&["TEETH 20"])).is_none());
        // Short forms: "Z=20 M=2", "20T MOD 1.5", "DP 12 24T", "PA 14.5°".
        let n = note(&drawing_with(&["Z=20", "M=2"])).unwrap();
        assert_eq!((n.0, n.1, n.2), (20, Some(2.0), 20.0));
        let n = note(&drawing_with(&["20T MOD 1.5"])).unwrap();
        assert_eq!((n.0, n.1), (20, Some(1.5)));
        let n = note(&drawing_with(&["DP 12 24T", "PA 14.5°"])).unwrap();
        assert_eq!((n.0, n.2), (24, 14.5));
        assert!((n.1.unwrap() - 1.0 / 12.0).abs() < 1e-9);
        // A thread and a count are not a gear.
        assert!(note(&drawing_with(&["M 6", "4 HOLES"])).is_none());
        assert!(note(&drawing_with(&["2 OFF M8 x 20T BOLT"])).is_none_or(|n| n.1.is_none()));
    }

    #[test]
    fn the_teeth_reach_the_tip_and_root_and_are_evenly_spaced() {
        let pts = involute_outline([0.0, 0.0], 20, 2.0, 20.0);
        let rs: Vec<f64> = pts.iter().map(|p| p[0].hypot(p[1])).collect();
        let max = rs.iter().cloned().fold(0.0, f64::max);
        let min = rs.iter().cloned().fold(f64::MAX, f64::min);
        assert!((max - 22.0).abs() < 1e-9 && (min - 17.5).abs() < 1e-9, "{min} {max}");
        assert_eq!(pts.len() % 20, 0);
    }

    #[test]
    fn the_teeth_are_the_views_outline_not_a_shape_inside_it() {
        let path = format!("{}/tests/drawings/real/spur-gear.dxf", env!("CARGO_MANIFEST_DIR"));
        let mut d = crate::dxf::read(&std::fs::read(path).unwrap()).unwrap();
        let mut l = crate::views::find(&d, None);
        assert!(teeth(&mut d, &mut l).is_some());
        let f = crate::features::find(&d, &l);
        // Only the bore is cut; the teeth (inside the tip circle's box) are not "a shape not cut".
        assert_eq!((f.cuts.len(), f.unsure), (1, 0));
    }
}
