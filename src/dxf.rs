//! Reads an ASCII DXF file into the few things the plugin needs: the drawing's units, its layers
//! with their linetypes, and the 2D entities of model space, each with the line style it is drawn
//! in. Blocks are not expanded yet, so dimension pictures and inserted symbols are left out.
//!
//! A DXF file is a list of pairs: a group code on one line, its value on the next. Code 0 starts
//! a new record (a section, a table entry or an entity); the codes after it are its fields.

use std::collections::HashMap;

/// A point in the drawing's plane, in drawing units.
pub type Point = [f64; 2];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Units {
    /// The file says nothing, or says "unitless".
    Unknown,
    Inches,
    Feet,
    Millimetres,
    Centimetres,
    Metres,
    /// Any other `$INSUNITS` code (miles, microns, yards and the rest).
    Other(i64),
}

impl Units {
    fn from_insunits(code: i64) -> Units {
        match code {
            0 => Units::Unknown,
            1 => Units::Inches,
            2 => Units::Feet,
            4 => Units::Millimetres,
            5 => Units::Centimetres,
            6 => Units::Metres,
            other => Units::Other(other),
        }
    }

    /// How many millimetres one drawing unit is, when known.
    pub fn to_mm(self) -> Option<f64> {
        match self {
            Units::Inches => Some(25.4),
            Units::Feet => Some(304.8),
            Units::Millimetres => Some(1.0),
            Units::Centimetres => Some(10.0),
            Units::Metres => Some(1000.0),
            Units::Unknown | Units::Other(_) => None,
        }
    }

    pub fn name(self) -> String {
        match self {
            Units::Unknown => "not stated".into(),
            Units::Inches => "inches".into(),
            Units::Feet => "feet".into(),
            Units::Millimetres => "millimetres".into(),
            Units::Centimetres => "centimetres".into(),
            Units::Metres => "metres".into(),
            Units::Other(code) => format!("unit code {code}"),
        }
    }
}

/// How a line is drawn, which on an engineering drawing says what it means.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Style {
    /// Continuous: a visible edge, or a dimension, text or border.
    Solid,
    /// Dashed: an edge hidden behind the part.
    Hidden,
    /// Long and short dashes: a centre line or axis.
    Centre,
    /// Long and two short dashes: an outline of an adjacent or moved part.
    Phantom,
    /// Any other linetype, by name.
    Other(String),
}

impl Style {
    /// Reads a linetype name. Names differ between CAD programs, so this goes by the words in it.
    pub fn from_linetype(name: &str) -> Style {
        let n = name.to_ascii_uppercase();
        if n.is_empty() || n == "CONTINUOUS" || n == "SOLID" {
            Style::Solid
        } else if n.contains("PHANTOM") || n.contains("DIVIDE") {
            Style::Phantom
        } else if n.contains("CENTER") || n.contains("CENTRE") || n.contains("DASHDOT")
            || n.contains("CHAIN") || n.contains("ACAD_ISO04") || n.contains("ACAD_ISO08")
        {
            Style::Centre
        } else if n.contains("HIDDEN") || n.contains("DASH") || n.contains("ACAD_ISO02") {
            Style::Hidden
        } else {
            Style::Other(name.to_string())
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Style::Solid => "solid",
            Style::Hidden => "hidden",
            Style::Centre => "centre",
            Style::Phantom => "phantom",
            Style::Other(name) => name,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub linetype: String,
    /// Off or frozen layers are not shown, so their entities are not part of the drawing.
    pub shown: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DimensionKind {
    /// Horizontal, vertical or rotated.
    Linear,
    Aligned,
    Angular,
    Diameter,
    Radius,
    Ordinate,
    Other,
}

impl DimensionKind {
    pub fn name(self) -> &'static str {
        match self {
            DimensionKind::Linear => "linear",
            DimensionKind::Aligned => "aligned",
            DimensionKind::Angular => "angular",
            DimensionKind::Diameter => "diameter",
            DimensionKind::Radius => "radius",
            DimensionKind::Ordinate => "ordinate",
            DimensionKind::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Line { a: Point, b: Point },
    Circle { centre: Point, radius: f64 },
    /// Angles in degrees, counter-clockwise from `start` to `end`.
    Arc { centre: Point, radius: f64, start: f64, end: f64 },
    /// Each vertex with its bulge: the tangent of a quarter of the arc's angle to the next
    /// vertex, 0 for a straight segment.
    Polyline { vertices: Vec<(Point, f64)>, closed: bool },
    Dimension {
        kind: DimensionKind,
        /// The measured value in drawing units: as the file stores it, or worked out from its
        /// definition points when the file leaves it out.
        value: Option<f64>,
        /// The text shown instead of the value, when the drafter typed one. `<>` stands for the
        /// value.
        text: Option<String>,
        /// A point on the dimension line (code 10), which sits beside the part, not on it.
        at: Option<Point>,
        /// What it measures between: for a linear or aligned dimension, the two points on the
        /// part (codes 13 and 14); for a diameter, the two ends of the diameter (codes 15 and 10);
        /// for a radius, the centre and a point on the curve (codes 10 and 15).
        from: Option<Point>,
        to: Option<Point>,
        /// A linear dimension's direction in degrees: 0 measures across, 90 up (code 50).
        angle: f64,
    },
    Text { at: Point, text: String },
    /// Any entity the plugin does not read yet, by its DXF name.
    Other(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    pub shape: Shape,
    pub layer: String,
    pub style: Style,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    pub units: Units,
    pub layers: HashMap<String, Layer>,
    pub entities: Vec<Entity>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ReadError {
    Binary,
    Empty,
    Malformed(String),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Binary => {
                write!(f, "this is a binary DXF; save it as an ASCII (text) DXF and try again")
            }
            ReadError::Empty => write!(f, "the file is empty"),
            ReadError::Malformed(why) => write!(f, "this does not read as a DXF file: {why}"),
        }
    }
}

/// One group: its code and its value, trimmed.
struct Group<'a> {
    code: i32,
    value: &'a str,
}

fn groups(text: &str) -> Result<Vec<Group<'_>>, ReadError> {
    let mut lines = text.lines();
    let mut out = Vec::new();
    let mut line_no = 0usize;
    while let Some(code) = lines.next() {
        line_no += 1;
        let code = code.trim();
        if code.is_empty() && lines.clone().next().is_none() {
            break; // a blank last line
        }
        let Some(value) = lines.next() else {
            return Err(ReadError::Malformed(format!("line {line_no} has a group code but no value")));
        };
        line_no += 1;
        let code: i32 = code.parse().map_err(|_| {
            ReadError::Malformed(format!("line {} should be a group code, not `{code}`", line_no - 1))
        })?;
        out.push(Group { code, value: value.trim_end_matches('\r').trim() });
    }
    Ok(out)
}

/// One record: the value of its code 0 and the groups after it.
struct Record<'a> {
    kind: &'a str,
    fields: Vec<Group<'a>>,
}

impl Record<'_> {
    fn text(&self, code: i32) -> Option<&str> {
        self.fields.iter().find(|g| g.code == code).map(|g| g.value)
    }

    fn number(&self, code: i32) -> Option<f64> {
        self.text(code).and_then(|v| v.parse().ok()).filter(|n: &f64| n.is_finite())
    }

    fn integer(&self, code: i32) -> Option<i64> {
        self.text(code).and_then(|v| v.parse().ok())
    }

    fn point(&self, x: i32) -> Option<Point> {
        Some([self.number(x)?, self.number(x + 10)?])
    }
}

/// Splits the groups into sections, each a list of records, by section name.
fn sections<'a>(groups: &'a [Group<'a>]) -> HashMap<String, Vec<Record<'a>>> {
    let mut out: HashMap<String, Vec<Record<'a>>> = HashMap::new();
    let mut current: Option<String> = None;
    let mut i = 0;
    while i < groups.len() {
        let g = &groups[i];
        if g.code == 0 && g.value == "SECTION" {
            current = groups.get(i + 1).filter(|n| n.code == 2).map(|n| n.value.to_ascii_uppercase());
            i += 2;
            continue;
        }
        if g.code == 0 && g.value == "ENDSEC" {
            current = None;
            i += 1;
            continue;
        }
        if g.code == 0 && g.value == "EOF" {
            break;
        }
        if let Some(name) = &current {
            if g.code == 0 {
                out.entry(name.clone()).or_default().push(Record { kind: g.value, fields: Vec::new() });
            } else if name == "HEADER" {
                // The header has no code-0 records: each variable is a code 9 then its value.
                if g.code == 9 {
                    out.entry(name.clone()).or_default().push(Record { kind: g.value, fields: Vec::new() });
                } else if let Some(last) = out.get_mut(name).and_then(|r| r.last_mut()) {
                    last.fields.push(Group { code: g.code, value: g.value });
                }
            } else if let Some(last) = out.get_mut(name).and_then(|r| r.last_mut()) {
                last.fields.push(Group { code: g.code, value: g.value });
            }
        }
        i += 1;
    }
    out
}

pub fn read(bytes: &[u8]) -> Result<Drawing, ReadError> {
    if bytes.starts_with(b"AutoCAD Binary DXF") {
        return Err(ReadError::Binary);
    }
    // Files from AutoCAD 2007 on are UTF-8; older ones use a code page. Text outside ASCII may
    // come out wrong in those, but the geometry does not depend on it.
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Err(ReadError::Empty);
    }
    let groups = groups(text)?;
    if !groups.iter().any(|g| g.code == 0 && g.value == "SECTION") {
        return Err(ReadError::Malformed("it has no sections".into()));
    }
    let sections = sections(&groups);

    let mut units = Units::Unknown;
    if let Some(header) = sections.get("HEADER") {
        if let Some(code) = header.iter().find(|r| r.kind == "$INSUNITS").and_then(|r| r.integer(70)) {
            units = Units::from_insunits(code);
        }
        // A unitless drawing set up as metric is in millimetres in practice.
        let metric = header.iter().find(|r| r.kind == "$MEASUREMENT").and_then(|r| r.integer(70)) == Some(1);
        if units == Units::Unknown && metric {
            units = Units::Millimetres;
        }
    }

    let mut layers = HashMap::new();
    if let Some(tables) = sections.get("TABLES") {
        for record in tables.iter().filter(|r| r.kind == "LAYER") {
            let Some(name) = record.text(2) else { continue };
            let off = record.integer(62).is_some_and(|c| c < 0);
            let frozen = record.integer(70).is_some_and(|f| f & 1 != 0);
            layers.insert(
                name.to_string(),
                Layer { linetype: record.text(6).unwrap_or("CONTINUOUS").to_string(), shown: !off && !frozen },
            );
        }
    }

    let mut entities = Vec::new();
    if let Some(records) = sections.get("ENTITIES") {
        let mut i = 0;
        while i < records.len() {
            let record = &records[i];
            i += 1;
            // Paper-space entities (code 67 = 1) belong to a layout, not the drawing itself.
            if record.integer(67) == Some(1) {
                continue;
            }
            let layer = record.text(8).unwrap_or("0").to_string();
            if layers.get(&layer).is_some_and(|l: &Layer| !l.shown) {
                if record.kind == "POLYLINE" {
                    skip_vertices(records, &mut i);
                }
                continue;
            }
            let shape = match record.kind {
                "LINE" => match (record.point(10), record.point(11)) {
                    (Some(a), Some(b)) => Shape::Line { a, b },
                    _ => Shape::Other("LINE without its end points".into()),
                },
                "CIRCLE" => match (record.point(10), record.number(40)) {
                    (Some(centre), Some(radius)) => Shape::Circle { centre, radius },
                    _ => Shape::Other("CIRCLE without its centre or radius".into()),
                },
                "ARC" => match (record.point(10), record.number(40), record.number(50), record.number(51)) {
                    (Some(centre), Some(radius), Some(start), Some(end)) => {
                        Shape::Arc { centre, radius, start, end }
                    }
                    _ => Shape::Other("ARC without its centre, radius or angles".into()),
                },
                "LWPOLYLINE" => lwpolyline(record),
                "POLYLINE" => polyline(record, records, &mut i),
                "DIMENSION" => dimension(record),
                "TEXT" | "MTEXT" => Shape::Text {
                    at: record.point(10).unwrap_or([0.0, 0.0]),
                    text: record.text(1).unwrap_or("").to_string(),
                },
                // These belong to a POLYLINE; one on its own is stray.
                "VERTEX" | "SEQEND" => continue,
                other => Shape::Other(other.to_string()),
            };
            let style = style_of(record, &layer, &layers);
            entities.push(Entity { shape, layer, style });
        }
    }

    Ok(Drawing { units, layers, entities })
}

/// The entity's own linetype, or its layer's when it is drawn "by layer".
fn style_of(record: &Record, layer: &str, layers: &HashMap<String, Layer>) -> Style {
    let own = record.text(6).filter(|t| !t.eq_ignore_ascii_case("BYLAYER") && !t.eq_ignore_ascii_case("BYBLOCK"));
    match own {
        Some(linetype) => Style::from_linetype(linetype),
        None => Style::from_linetype(layers.get(layer).map(|l| l.linetype.as_str()).unwrap_or("CONTINUOUS")),
    }
}

fn lwpolyline(record: &Record) -> Shape {
    let closed = record.integer(70).is_some_and(|f| f & 1 != 0);
    let mut vertices: Vec<(Point, f64)> = Vec::new();
    let mut x: Option<f64> = None;
    for g in &record.fields {
        match g.code {
            10 => x = g.value.parse().ok(),
            20 => {
                if let (Some(px), Ok(py)) = (x.take(), g.value.parse::<f64>()) {
                    vertices.push(([px, py], 0.0));
                }
            }
            42 => {
                if let (Some(last), Ok(bulge)) = (vertices.last_mut(), g.value.parse::<f64>()) {
                    last.1 = bulge;
                }
            }
            _ => {}
        }
    }
    Shape::Polyline { vertices, closed }
}

/// An old-style POLYLINE: its vertices are the VERTEX records after it, up to SEQEND.
fn polyline(record: &Record, records: &[Record], i: &mut usize) -> Shape {
    let flags = record.integer(70).unwrap_or(0);
    // 3D polylines (8) and meshes (16, 64) are not flat outlines.
    if flags & (8 | 16 | 64) != 0 {
        skip_vertices(records, i);
        return Shape::Other("POLYLINE (3D or mesh)".into());
    }
    let mut vertices = Vec::new();
    while *i < records.len() && records[*i].kind == "VERTEX" {
        let v = &records[*i];
        if let Some(p) = v.point(10) {
            vertices.push((p, v.number(42).unwrap_or(0.0)));
        }
        *i += 1;
    }
    if *i < records.len() && records[*i].kind == "SEQEND" {
        *i += 1;
    }
    Shape::Polyline { vertices, closed: flags & 1 != 0 }
}

fn skip_vertices(records: &[Record], i: &mut usize) {
    while *i < records.len() && matches!(records[*i].kind, "VERTEX" | "SEQEND") {
        let end = records[*i].kind == "SEQEND";
        *i += 1;
        if end {
            break;
        }
    }
}

fn dimension(record: &Record) -> Shape {
    // The low bits of code 70 give the kind; the higher bits are flags.
    let kind = match record.integer(70).unwrap_or(0) & 0x0f {
        0 => DimensionKind::Linear,
        1 => DimensionKind::Aligned,
        2 | 5 => DimensionKind::Angular,
        3 => DimensionKind::Diameter,
        4 => DimensionKind::Radius,
        6 => DimensionKind::Ordinate,
        _ => DimensionKind::Other,
    };
    let value = record.number(42).filter(|v| *v >= 0.0).or_else(|| measure(kind, record));
    let text = record.text(1).filter(|t| !t.is_empty()).map(str::to_string);
    let (from, to) = match kind {
        DimensionKind::Diameter => (record.point(15), record.point(10)),
        DimensionKind::Radius => (record.point(10), record.point(15)),
        _ => (record.point(13), record.point(14)),
    };
    Shape::Dimension { kind, value, text, at: record.point(10), from, to, angle: record.number(50).unwrap_or(0.0) }
}

/// Works out a dimension's value from its definition points, for files that leave code 42 out.
fn measure(kind: DimensionKind, record: &Record) -> Option<f64> {
    let distance = |a: Point, b: Point| ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    match kind {
        DimensionKind::Linear => {
            let (a, b) = (record.point(13)?, record.point(14)?);
            let angle = record.number(50).unwrap_or(0.0).to_radians();
            Some(((b[0] - a[0]) * angle.cos() + (b[1] - a[1]) * angle.sin()).abs())
        }
        DimensionKind::Aligned => Some(distance(record.point(13)?, record.point(14)?)),
        // Code 10 and code 15 are opposite ends of the diameter.
        DimensionKind::Diameter => Some(distance(record.point(10)?, record.point(15)?)),
        // Code 10 is the centre and code 15 a point on the curve.
        DimensionKind::Radius => Some(distance(record.point(10)?, record.point(15)?)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dxf(body: &str) -> String {
        format!("0\nSECTION\n2\nENTITIES\n{body}0\nENDSEC\n0\nEOF\n")
    }

    #[test]
    fn a_line_and_a_circle() {
        let d = read(dxf("0\nLINE\n8\n0\n10\n1\n20\n2\n11\n3\n21\n4\n0\nCIRCLE\n8\n0\n10\n5\n20\n5\n40\n2.5\n").as_bytes()).unwrap();
        assert_eq!(d.entities.len(), 2);
        assert_eq!(d.entities[0].shape, Shape::Line { a: [1.0, 2.0], b: [3.0, 4.0] });
        assert_eq!(d.entities[1].shape, Shape::Circle { centre: [5.0, 5.0], radius: 2.5 });
        assert_eq!(d.units, Units::Unknown);
    }

    #[test]
    fn windows_line_ends_and_indented_codes_read_the_same() {
        let text = dxf("  0\nLINE\n  8\n0\n 10\n1\n 20\n2\n 11\n3\n 21\n4\n").replace('\n', "\r\n");
        let d = read(text.as_bytes()).unwrap();
        assert_eq!(d.entities[0].shape, Shape::Line { a: [1.0, 2.0], b: [3.0, 4.0] });
    }

    #[test]
    fn a_line_on_a_hidden_layer_is_hidden_and_its_own_linetype_wins() {
        let text = "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n0\nLAYER\n2\nHID\n70\n0\n62\n1\n6\nHIDDEN\n0\nENDTAB\n0\nENDSEC\n"
            .to_string()
            + &dxf("0\nLINE\n8\nHID\n10\n0\n20\n0\n11\n1\n21\n0\n0\nLINE\n8\nHID\n6\nCENTER\n10\n0\n20\n0\n11\n1\n21\n0\n");
        let d = read(text.as_bytes()).unwrap();
        assert_eq!(d.entities[0].style, Style::Hidden);
        assert_eq!(d.entities[1].style, Style::Centre);
    }

    #[test]
    fn entities_on_an_off_layer_are_left_out() {
        let text = "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n0\nLAYER\n2\nOFF\n70\n0\n62\n-7\n6\nCONTINUOUS\n0\nENDTAB\n0\nENDSEC\n"
            .to_string()
            + &dxf("0\nLINE\n8\nOFF\n10\n0\n20\n0\n11\n1\n21\n0\n");
        assert!(read(text.as_bytes()).unwrap().entities.is_empty());
    }

    #[test]
    fn a_closed_lwpolyline_keeps_its_bulges() {
        let d = read(dxf("0\nLWPOLYLINE\n8\n0\n90\n2\n70\n1\n10\n0\n20\n0\n42\n1\n10\n10\n20\n0\n").as_bytes()).unwrap();
        assert_eq!(d.entities[0].shape, Shape::Polyline { vertices: vec![([0.0, 0.0], 1.0), ([10.0, 0.0], 0.0)], closed: true });
    }

    #[test]
    fn an_old_polyline_takes_its_vertices() {
        let body = "0\nPOLYLINE\n8\n0\n66\n1\n70\n1\n0\nVERTEX\n8\n0\n10\n0\n20\n0\n0\nVERTEX\n8\n0\n10\n5\n20\n0\n0\nVERTEX\n8\n0\n10\n5\n20\n5\n0\nSEQEND\n8\n0\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n1\n21\n1\n";
        let d = read(dxf(body).as_bytes()).unwrap();
        assert_eq!(d.entities.len(), 2);
        let Shape::Polyline { vertices, closed } = &d.entities[0].shape else { panic!() };
        assert_eq!(vertices.len(), 3);
        assert!(*closed);
    }

    #[test]
    fn a_dimension_without_its_value_is_measured_from_its_points() {
        let d = read(dxf("0\nDIMENSION\n8\n0\n70\n32\n13\n0\n23\n0\n14\n30\n24\n40\n50\n90\n").as_bytes()).unwrap();
        let Shape::Dimension { kind, value, .. } = d.entities[0].shape.clone() else { panic!() };
        assert_eq!(kind, DimensionKind::Linear);
        assert!((value.unwrap() - 40.0).abs() < 1e-9);
    }

    #[test]
    fn a_binary_dxf_is_refused_with_a_way_out() {
        let err = read(b"AutoCAD Binary DXF\r\n\x1a\x00").unwrap_err();
        assert_eq!(err, ReadError::Binary);
        assert!(err.to_string().contains("ASCII"));
    }

    #[test]
    fn text_that_is_not_dxf_is_refused() {
        assert!(matches!(read(b"hello\nworld\n"), Err(ReadError::Malformed(_))));
        assert_eq!(read(b"  \n"), Err(ReadError::Empty));
    }

    #[test]
    fn linetype_names_from_different_programs() {
        assert_eq!(Style::from_linetype("Continuous"), Style::Solid);
        assert_eq!(Style::from_linetype("HIDDEN2"), Style::Hidden);
        assert_eq!(Style::from_linetype("DASHED"), Style::Hidden);
        assert_eq!(Style::from_linetype("ACAD_ISO02W100"), Style::Hidden);
        assert_eq!(Style::from_linetype("CENTER"), Style::Centre);
        assert_eq!(Style::from_linetype("Centre"), Style::Centre);
        assert_eq!(Style::from_linetype("DASHDOT"), Style::Centre);
        assert_eq!(Style::from_linetype("PHANTOM"), Style::Phantom);
        assert_eq!(Style::from_linetype("ZIGZAG"), Style::Other("ZIGZAG".into()));
    }
}
