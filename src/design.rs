//! Writes the views as a SolidCraft design: each view a sketch on the plane it shows, then the
//! front extruded through the part's depth and each other view extruded through the part and
//! intersected with it. What is left is the solid all the views agree on.
//!
//! The design is SolidCraft's saved-file JSON (`solidcraft/75`, SolidCraft 0.52.0). SolidCraft
//! opens older formats in newer releases, so this keeps working as the format moves on.
//!
//! Where things go: the part's lowest corner is at the origin, X across the front, Y away from
//! the viewer (front face at Y = 0) and Z up. SolidCraft's planes, as it draws on them:
//! XY (Top) sketch x = X, y = Y, extrudes towards +Z; XZ (Front) sketch x = X, y = -Z, extrudes
//! towards +Y; YZ (Right) sketch x = Y, y = Z, extrudes towards +X.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::dxf::{Drawing, Point, Shape, Style};
use crate::features::{Cut, Kind};
use crate::geom::{self, Extent};
use crate::views::{Layout, Role, View};

pub const FORMAT: &str = "solidcraft/75";

/// What `build` made, for the report.
pub struct Built {
    pub design: Value,
    /// The views made into sketches, in order.
    pub sketched: Vec<Role>,
    /// Whether the sketches were extruded into a solid.
    pub solid: bool,
    /// How many of the cuts were made.
    pub cuts: usize,
}

/// The design for a drawing's views, with `cuts` cut from the solid. `solid` false gives the
/// sketches only. `scale` turns drawing units into millimetres.
pub fn build(name: &str, drawing: &Drawing, layout: &Layout, scale: f64, solid: bool, cuts: &[Cut]) -> Built {
    let [x, y, z] = layout.part_size();
    let mut features = Vec::new();
    let mut next_id = 1u32;
    let mut sketched = Vec::new();
    let mut extrudes = 0u32;

    // The front first: its extrude makes the body the others are intersected with.
    let order = [Role::Front, Role::Top, Role::Bottom, Role::Right, Role::Left];
    for role in order {
        let Some(view) = layout.view(role) else { continue };
        let (plane, through) = match role {
            Role::Front => ("XZ", y),
            Role::Top | Role::Bottom => ("XY", z),
            Role::Right | Role::Left => ("YZ", x),
            Role::Other => continue,
        };
        let sketch_id = next_id;
        next_id += 1;
        features.push(json!({
            "id": sketch_id,
            "name": format!("{} view", capitalised(role.name())),
            "plane": {"name": plane, "type": "origin"},
            "sketch": sketch(drawing, &view.entities, view, role, scale, false),
            "suppressed": false,
            "type": "sketch",
        }));
        sketched.push(role);

        // Each extrude needs the size it runs through, which another view gives.
        let Some(through) = through.filter(|t| solid && *t > 0.0) else { continue };
        extrudes += 1;
        let first = extrudes == 1;
        let mut extrude = json!({
            "extent": {"convention": "total_distance", "direction": "positive", "distance": number(through * scale)},
            "id": next_id,
            "name": if first { format!("{} view extrude", capitalised(role.name())) } else { format!("{} view intersect", capitalised(role.name())) },
            "operation": if first { "new_body" } else { "intersect" },
            "param_names": [format!("d{extrudes}")],
            "profiles": {"type": "all"},
            "sketch": sketch_id,
            "suppressed": false,
            "type": "extrude",
        });
        if first {
            extrude["body_names"] = json!([body_name(name)]);
        }
        next_id += 1;
        features.push(extrude);
    }

    let solid = extrudes >= 2;
    let mut made = 0;
    if solid {
        let mut counts: HashMap<&str, u32> = HashMap::new();
        for cut in cuts {
            let Some(view) = layout.view(cut.role) else { continue };
            let plane = match cut.role {
                Role::Front => "XZ",
                Role::Top | Role::Bottom => "XY",
                Role::Right | Role::Left => "YZ",
                Role::Other => continue,
            };
            let what = match cut.kind {
                Kind::Hole { .. } => "Hole",
                Kind::Pocket { .. } => "Pocket",
                Kind::Cutout { .. } => "Cutout",
            };
            let n = counts.entry(what).or_insert(0);
            *n += 1;
            let label = format!("{what} {n}");
            let sketch_id = next_id;
            features.push(json!({
                "id": sketch_id,
                "name": format!("{label} sketch"),
                "plane": {"name": plane, "type": "origin"},
                "sketch": sketch(drawing, &cut.entities, view, cut.role, scale, true),
                "suppressed": false,
                "type": "sketch",
            }));
            extrudes += 1;
            let mut extent = json!({"convention": "total_distance", "direction": "positive", "distance": number((cut.depth[1] - cut.depth[0]) * scale)});
            let mut params = vec![format!("d{extrudes}")];
            // A cut that starts inside the part starts this far along the plane's normal; the
            // offset is a parameter of its own.
            if cut.depth[0] * scale > 1e-6 {
                extent["start_offset"] = json!(number(cut.depth[0] * scale));
                extrudes += 1;
                params.push(format!("d{extrudes}"));
            }
            features.push(json!({
                "extent": extent,
                "id": sketch_id + 1,
                "name": label,
                "operation": "cut",
                "param_names": params,
                "profiles": {"type": "all"},
                "sketch": sketch_id,
                "suppressed": false,
                "type": "extrude",
            }));
            next_id += 2;
            made += 1;
        }
    }
    let design = json!({
        "features": features,
        "format": FORMAT,
        "name": name,
        "next_component_color_index": 0,
        "next_id": next_id,
        "params": [],
        "reserved_body_names": if extrudes > 0 { json!([body_name(name)]) } else { json!([]) },
        "units": "mm",
    });
    Built { design, sketched, solid, cuts: made }
}

fn body_name(_file: &str) -> String {
    "Body1".into()
}

fn capitalised(word: &str) -> String {
    let mut c = word.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// A length as the design file writes it: a plain number in millimetres, without float noise.
fn number(mm: f64) -> String {
    let r = (mm * 1e6).round() / 1e6;
    let s = format!("{r}");
    if s == "-0" { "0".into() } else { s }
}

/// Maps a point of a view on the drawing to the sketch plane it goes on.
struct Placement {
    extent: Extent,
    role: Role,
    scale: f64,
}

impl Placement {
    fn place(&self, p: Point) -> Point {
        let [lo, hi] = self.extent;
        let s = self.scale;
        let (u, v) = (p[0], p[1]);
        match self.role {
            // X across, Z up; the Front plane's sketch y is -Z.
            Role::Front => [(u - lo[0]) * s, -(v - lo[1]) * s],
            // X across, Y away from the front, which is the view's lower edge.
            Role::Top => [(u - lo[0]) * s, (v - lo[1]) * s],
            // Seen from below: the front is the view's upper edge.
            Role::Bottom => [(u - lo[0]) * s, (hi[1] - v) * s],
            // Seen from the right: Y runs left to right, front face on the left.
            Role::Right => [(u - lo[0]) * s, (v - lo[1]) * s],
            // Seen from the left: Y runs right to left, front face on the right.
            Role::Left => [(hi[0] - u) * s, (v - lo[1]) * s],
            Role::Other => [u * s, v * s],
        }
    }

    /// Whether the placement mirrors the drawing, which turns arcs the other way.
    fn mirrors(&self) -> bool {
        matches!(self.role, Role::Front | Role::Bottom | Role::Left)
    }
}

/// Entities of a view as a sketch: visible edges as curves, hidden and centre lines as
/// construction geometry, which is shown but takes no part in profiles. `all_curves` makes every
/// entity a curve, for a cut's loop.
fn sketch(drawing: &Drawing, entities: &[usize], view: &View, role: Role, scale: f64, all_curves: bool) -> Value {
    let placement = Placement { extent: view.extent, role, scale };
    let mut s = Sketch::new();
    for &i in entities {
        let entity = &drawing.entities[i];
        let construction = !all_curves && entity.style != Style::Solid;
        match &entity.shape {
            Shape::Line { a, b } => s.line(placement.place(*a), placement.place(*b), construction),
            Shape::Circle { centre, radius } => s.circle(placement.place(*centre), radius * scale, construction),
            Shape::Arc { centre, radius, start, end } => {
                let at = |deg: f64| {
                    let r = deg.to_radians();
                    [centre[0] + radius * r.cos(), centre[1] + radius * r.sin()]
                };
                let (p0, p1) = (placement.place(at(*start)), placement.place(at(*end)));
                let c = placement.place(*centre);
                if placement.mirrors() { s.arc(c, p1, p0, construction) } else { s.arc(c, p0, p1, construction) }
            }
            Shape::Polyline { vertices, closed } => {
                let n = vertices.len();
                let count = if *closed { n } else { n.saturating_sub(1) };
                for k in 0..count {
                    let (p0, bulge) = vertices[k];
                    let p1 = vertices[(k + 1) % n].0;
                    if bulge.abs() < 1e-9 {
                        s.line(placement.place(p0), placement.place(p1), construction);
                    } else if let Some(c) = geom::bulge_centre(p0, p1, bulge) {
                        // A positive bulge turns counter-clockwise from p0 to p1.
                        let (a, b) = if (bulge > 0.0) != placement.mirrors() { (p0, p1) } else { (p1, p0) };
                        s.arc(placement.place(c), placement.place(a), placement.place(b), construction);
                    }
                }
            }
            Shape::Dimension { .. } | Shape::Text { .. } | Shape::Other(_) => {}
        }
    }
    s.finish()
}

/// A sketch being written: points shared by the curves that meet at them, so profiles close.
struct Sketch {
    points: Vec<Value>,
    at: HashMap<(i64, i64), usize>,
    curves: Vec<Value>,
    constraints: Vec<Value>,
    counters: HashMap<&'static str, u32>,
}

impl Sketch {
    fn new() -> Sketch {
        let mut s = Sketch { points: Vec::new(), at: HashMap::new(), curves: Vec::new(), constraints: Vec::new(), counters: HashMap::new() };
        s.points.push(json!({"fixed": true, "id": "origin", "pos": [0.0, 0.0]}));
        s
    }

    fn next(&mut self, kind: &'static str) -> u32 {
        let n = self.counters.entry(kind).or_insert(0);
        *n += 1;
        *n
    }

    /// The point at `p`, made if there is none there yet. Points within a micrometre are one.
    fn point(&mut self, p: Point, id: String) -> usize {
        let key = ((p[0] * 1000.0).round() as i64, (p[1] * 1000.0).round() as i64);
        if let Some(&i) = self.at.get(&key) {
            return i;
        }
        let i = self.points.len();
        self.points.push(json!({"fixed": false, "id": id, "pos": [p[0], p[1]]}));
        self.at.insert(key, i);
        // A point on the origin is held there, as SolidCraft does when you draw one.
        if key == (0, 0) {
            let k = self.next("k");
            self.constraints.push(json!({"id": format!("k{k}"), "p": 0, "q": i, "type": "coincident"}));
        }
        i
    }

    fn line(&mut self, a: Point, b: Point, construction: bool) {
        if (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6 {
            return;
        }
        let n = self.next("l");
        let pa = self.point(a, format!("l{n}.start"));
        let pb = self.point(b, format!("l{n}.end"));
        self.curves.push(json!({"a": pa, "b": pb, "construction": construction, "id": format!("l{n}"), "type": "line"}));
    }

    fn circle(&mut self, c: Point, r: f64, construction: bool) {
        if r <= 1e-6 {
            return;
        }
        let n = self.next("c");
        let pc = self.point(c, format!("c{n}.center"));
        self.curves.push(json!({"c": pc, "construction": construction, "id": format!("c{n}"), "r": r, "type": "circle"}));
    }

    /// An arc counter-clockwise from `a` to `b` about `c`.
    fn arc(&mut self, c: Point, a: Point, b: Point, construction: bool) {
        let n = self.next("a");
        let pc = self.point(c, format!("a{n}.center"));
        let pa = self.point(a, format!("a{n}.start"));
        let pb = self.point(b, format!("a{n}.end"));
        if pa == pb {
            return;
        }
        self.curves.push(json!({"a": pa, "b": pb, "c": pc, "construction": construction, "id": format!("a{n}"), "type": "arc"}));
    }

    fn finish(self) -> Value {
        let counters: serde_json::Map<String, Value> =
            self.counters.into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
        json!({"constraints": self.constraints, "counters": counters, "curves": self.curves, "points": self.points})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{dxf, views};

    pub fn built(name: &str) -> Built {
        let path = format!("{}/tests/drawings/{name}", env!("CARGO_MANIFEST_DIR"));
        let d = dxf::read(&std::fs::read(path).unwrap()).unwrap();
        let l = views::find(&d, None);
        let cuts = crate::features::find(&d, &l).cuts;
        build(name.trim_end_matches(".dxf"), &d, &l, 1.0, true, &cuts)
    }

    fn extrudes(b: &Built) -> Vec<(String, String, String)> {
        b.design["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["type"] == "extrude")
            .map(|f| {
                (f["name"].as_str().unwrap().into(), f["operation"].as_str().unwrap().into(), f["extent"]["distance"].as_str().unwrap().into())
            })
            .collect()
    }

    #[test]
    fn the_l_bracket_is_three_sketches_and_an_extrude_and_two_intersects() {
        let b = built("l-bracket.dxf");
        assert!(b.solid);
        assert_eq!(b.sketched, vec![Role::Front, Role::Top, Role::Left]);
        assert_eq!(
            extrudes(&b),
            vec![
                ("Front view extrude".into(), "new_body".into(), "30".into()),
                ("Top view intersect".into(), "intersect".into(), "50".into()),
                ("Left view intersect".into(), "intersect".into(), "60".into()),
            ]
        );
        // The front's L lands with its corner on the origin, Z drawn as the plane's -y.
        let front = &b.design["features"][0]["sketch"];
        let pos: Vec<[f64; 2]> = front["points"].as_array().unwrap().iter().map(|p| [p["pos"][0].as_f64().unwrap(), p["pos"][1].as_f64().unwrap()]).collect();
        assert!(pos.contains(&[60.0, 0.0]) && pos.contains(&[0.0, -50.0]) && pos.contains(&[5.0, -5.0]), "{pos:?}");
        assert_eq!(front["curves"].as_array().unwrap().len(), 6);
        assert_eq!(front["constraints"].as_array().unwrap().len(), 1); // the corner held on the origin
    }

    #[test]
    fn hidden_and_centre_lines_are_construction() {
        let b = built("plate-with-holes.dxf");
        let front = &b.design["features"][0]["sketch"]["curves"];
        let construction = front.as_array().unwrap().iter().filter(|c| c["construction"] == true).count();
        assert_eq!(construction, 6); // 4 hidden edges of the holes and 2 centre lines
    }

    #[test]
    fn a_left_view_is_mirrored_so_its_front_face_lands_at_y_zero() {
        // The L bracket's left view has the front face on its right-hand edge (x 110 on the drawing).
        let b = built("l-bracket.dxf");
        let left = b.design["features"].as_array().unwrap().iter().find(|f| f["name"] == "Left view").unwrap();
        let hidden = left["sketch"]["curves"].as_array().unwrap().iter().find(|c| c["construction"] == true).unwrap();
        let points = left["sketch"]["points"].as_array().unwrap();
        let ys: Vec<f64> = ["a", "b"].iter().map(|k| points[hidden[*k].as_u64().unwrap() as usize]["pos"][1].as_f64().unwrap()).collect();
        assert_eq!(ys, vec![5.0, 5.0]);
    }

    #[test]
    fn numbers_are_written_plainly() {
        assert_eq!(number(30.0), "30");
        assert_eq!(number(12.5), "12.5");
        assert_eq!(number(0.1 + 0.2), "0.3");
    }
}
