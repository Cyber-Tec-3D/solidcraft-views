//! What the plugin found in a drawing, as data for the reply and as a few lines for the user.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::dxf::{Drawing, Point, Shape, Style};

pub struct Report {
    pub units: String,
    /// Entities by kind: line, circle, arc, polyline, dimension, text, other.
    pub counts: BTreeMap<&'static str, usize>,
    /// Lines, circles, arcs and polylines by how they are drawn.
    pub styles: BTreeMap<String, usize>,
    /// Each dimension's kind and value in drawing units, in file order.
    pub dimensions: Vec<(String, Option<f64>, Option<String>)>,
    /// Entity names the plugin does not read yet, with how many of each.
    pub skipped: BTreeMap<String, usize>,
    /// The smallest box around every line, circle, arc and polyline: [min, max].
    pub extents: Option<[Point; 2]>,
}

pub fn report(drawing: &Drawing) -> Report {
    let mut counts = BTreeMap::new();
    let mut styles = BTreeMap::new();
    let mut dimensions = Vec::new();
    let mut skipped = BTreeMap::new();
    let mut extents: Option<[Point; 2]> = None;
    let mut grow = |p: Point| {
        let e = extents.get_or_insert([p, p]);
        e[0] = [e[0][0].min(p[0]), e[0][1].min(p[1])];
        e[1] = [e[1][0].max(p[0]), e[1][1].max(p[1])];
    };

    for entity in &drawing.entities {
        let kind = match &entity.shape {
            Shape::Line { a, b } => {
                grow(*a);
                grow(*b);
                "line"
            }
            Shape::Circle { centre, radius } | Shape::Arc { centre, radius, .. } => {
                // The whole circle's box: an arc's own box is never larger.
                grow([centre[0] - radius, centre[1] - radius]);
                grow([centre[0] + radius, centre[1] + radius]);
                if matches!(entity.shape, Shape::Circle { .. }) { "circle" } else { "arc" }
            }
            Shape::Polyline { vertices, .. } => {
                for (p, _) in vertices {
                    grow(*p);
                }
                "polyline"
            }
            Shape::Dimension { kind, value, text } => {
                dimensions.push((kind.name().to_string(), *value, text.clone()));
                "dimension"
            }
            Shape::Text { .. } => "text",
            Shape::Other(name) => {
                *skipped.entry(name.clone()).or_insert(0) += 1;
                "other"
            }
        };
        *counts.entry(kind).or_insert(0) += 1;
        if matches!(kind, "line" | "circle" | "arc" | "polyline") {
            *styles.entry(entity.style.name().to_string()).or_insert(0) += 1;
        }
    }

    Report { units: drawing.units.name(), counts, styles, dimensions, skipped, extents }
}

impl Report {
    pub fn hidden(&self) -> usize {
        self.styles.get(Style::Hidden.name()).copied().unwrap_or(0)
    }

    /// A few lines for the user: what is in the drawing, and what was left out.
    pub fn summary(&self, file: &str) -> String {
        let count = |k: &str| self.counts.get(k).copied().unwrap_or(0);
        let mut lines = vec![format!(
            "{file}: {} lines, {} circles, {} arcs, {} polylines, {} dimensions, {} texts.",
            count("line"), count("circle"), count("arc"), count("polyline"), count("dimension"), count("text")
        )];
        lines.push(format!(
            "Units: {}. Hidden (dashed) lines: {}. Centre lines: {}.",
            self.units,
            self.hidden(),
            self.styles.get(Style::Centre.name()).copied().unwrap_or(0)
        ));
        if let Some([min, max]) = self.extents {
            lines.push(format!("Everything drawn fits in {} x {} drawing units.", round(max[0] - min[0]), round(max[1] - min[1])));
        }
        if !self.skipped.is_empty() {
            let names: Vec<String> = self.skipped.iter().map(|(n, c)| format!("{c} {n}")).collect();
            lines.push(format!("Not read yet: {}.", names.join(", ")));
        }
        lines.join("\n")
    }

    pub fn to_json(&self, file: &str) -> Value {
        json!({
            "file": file,
            "summary": self.summary(file),
            "units": self.units,
            "counts": self.counts,
            "styles": self.styles,
            "dimensions": self.dimensions.iter().map(|(kind, value, text)| json!({
                "kind": kind,
                "value": value.map(round),
                "text": text,
            })).collect::<Vec<_>>(),
            "skipped": self.skipped,
            "extents": self.extents.map(|[min, max]| json!({
                "min": [round(min[0]), round(min[1])],
                "max": [round(max[0]), round(max[1])],
            })),
        })
    }
}

/// Rounds to 0.001, which is finer than any drawing is dimensioned, so test results and the
/// summary do not carry floating-point noise.
fn round(v: f64) -> f64 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dxf;

    fn drawing(name: &str) -> Drawing {
        let path = format!("{}/tests/drawings/{name}", env!("CARGO_MANIFEST_DIR"));
        dxf::read(&std::fs::read(path).unwrap()).unwrap()
    }

    fn values(r: &Report) -> Vec<f64> {
        r.dimensions.iter().map(|(_, v, _)| round(v.unwrap())).collect()
    }

    #[test]
    fn plate_with_holes() {
        let r = report(&drawing("plate-with-holes.dxf"));
        assert_eq!(r.units, "millimetres");
        assert_eq!(r.counts["circle"], 4);
        assert_eq!(r.counts["dimension"], 5);
        assert_eq!(r.hidden(), 4);
        assert_eq!(r.styles["centre"], 10);
        assert_eq!(values(&r), vec![100.0, 6.0, 60.0, 10.0, 8.0]);
        assert_eq!(r.dimensions[4].0, "diameter");
    }

    #[test]
    fn l_bracket() {
        let r = report(&drawing("l-bracket.dxf"));
        assert_eq!(r.hidden(), 1);
        assert_eq!(values(&r), vec![60.0, 50.0, 5.0, 5.0, 30.0]);
        assert!(r.skipped.is_empty());
    }

    #[test]
    fn block_with_pocket_finds_hidden_lines_by_layer_and_by_their_own_linetype() {
        let r = report(&drawing("block-with-pocket.dxf"));
        assert_eq!(r.hidden(), 6);
        assert_eq!(values(&r), vec![80.0, 30.0, 50.0, 40.0, 20.0, 10.0]);
    }

    #[test]
    fn the_summary_names_what_was_left_out() {
        let d = dxf::read(b"0\nSECTION\n2\nENTITIES\n0\nSPLINE\n8\n0\n0\nSPLINE\n8\n0\n0\nENDSEC\n0\nEOF\n").unwrap();
        let s = report(&d).summary("x.dxf");
        assert!(s.contains("Not read yet: 2 SPLINE."), "{s}");
    }
}
