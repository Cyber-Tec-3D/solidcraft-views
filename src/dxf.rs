//! Reads an ASCII DXF file into the few things the plugin needs: the drawing's units, its layers
//! with their linetypes, and the 2D entities of model space, each with the line style it is drawn
//! in. Blocks are not expanded yet, so dimension pictures and inserted symbols are left out.
//!
//! A DXF file is a list of pairs: a group code on one line, its value on the next. Code 0 starts
//! a new record (a section, a table entry or an entity); the codes after it are its fields.

use crate::map::HashMap;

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
    /// A whole ellipse: its centre, the vector from the centre to the end of its major axis, and
    /// its minor radius as a share of the major one.
    Ellipse { centre: Point, major: Point, ratio: f64 },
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
        /// For an angular dimension, the two lines it measures between, each by two points on
        /// it: codes 13, 14 and 15, 10 for one between two lines; for one by three points, the
        /// vertex (15) with each of codes 13 and 14.
        lines: Option<[[Point; 2]; 2]>,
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
    /// How far apart, in drawing units, things the drawing means to meet can be: 0 for exact
    /// geometry (DXF, PDF), about a pixel and a half for a scan.
    pub precision: f64,
    pub layers: HashMap<String, Layer>,
    pub entities: Vec<Entity>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ReadError {
    Empty,
    Malformed(String),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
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

/// The sentinel a binary DXF starts with.
const BINARY: &[u8] = b"AutoCAD Binary DXF\r\n\x1a\x00";

/// A binary DXF's groups as ASCII DXF text. After the sentinel, each group is its code (two
/// bytes, little-endian; one byte in files before AutoCAD R13, 255 then two bytes for codes
/// over 254) and its value, typed by the code's range: a string ends with a zero byte, numbers
/// are little-endian (doubles 8 bytes, 16, 32 and 64 bit integers), a flag 1 byte, binary data
/// a length byte then that many bytes (written as hex, as ASCII DXF has it).
fn binary_to_text(bytes: &[u8]) -> Result<String, ReadError> {
    let mut at = BINARY.len();
    if bytes.len() < at + 2 {
        return Err(ReadError::Empty);
    }
    // R13 on: the first group, code 0, is two zero bytes; before, one.
    let wide = bytes[at + 1] == 0;
    let cut = |at: usize| ReadError::Malformed(format!("the binary DXF ends in the middle of a group (byte {at})"));
    let take = |at: &mut usize, n: usize| -> Result<&[u8], ReadError> {
        let piece = bytes.get(*at..*at + n).ok_or_else(|| cut(*at))?;
        *at += n;
        Ok(piece)
    };
    let mut out = String::with_capacity(bytes.len() * 2);
    while at < bytes.len() {
        let code = if wide {
            let b = take(&mut at, 2)?;
            i16::from_le_bytes([b[0], b[1]]) as i32
        } else {
            let b = take(&mut at, 1)?[0];
            if b == 255 {
                let b = take(&mut at, 2)?;
                i16::from_le_bytes([b[0], b[1]]) as i32
            } else {
                b as i32
            }
        };
        let value = match code {
            10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => {
                let b = take(&mut at, 8)?;
                format!("{}", f64::from_le_bytes(b.try_into().unwrap()))
            }
            60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => {
                let b = take(&mut at, 2)?;
                i16::from_le_bytes([b[0], b[1]]).to_string()
            }
            90..=99 | 420..=429 | 440..=459 | 1071 => {
                let b = take(&mut at, 4)?;
                i32::from_le_bytes(b.try_into().unwrap()).to_string()
            }
            160..=169 => {
                let b = take(&mut at, 8)?;
                i64::from_le_bytes(b.try_into().unwrap()).to_string()
            }
            290..=299 => take(&mut at, 1)?[0].to_string(),
            310..=319 | 1004 => {
                let n = take(&mut at, 1)?[0] as usize;
                take(&mut at, n)?.iter().map(|b| format!("{b:02X}")).collect()
            }
            _ => {
                let end = bytes[at..].iter().position(|&b| b == 0).ok_or_else(|| cut(at))?;
                let text = String::from_utf8_lossy(&bytes[at..at + end]).replace(['\r', '\n'], " ");
                at += end + 1;
                text
            }
        };
        out.push_str(&code.to_string());
        out.push('\n');
        out.push_str(&value);
        out.push('\n');
        if code == 0 && value == "EOF" {
            break;
        }
    }
    Ok(out)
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
    let mut out: HashMap<String, Vec<Record<'a>>> = HashMap::default();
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
    // A binary DXF holds the same groups as an ASCII one: written out as text, it is read the
    // same way.
    let ascii;
    let bytes = if bytes.starts_with(BINARY) {
        ascii = binary_to_text(bytes)?;
        ascii.as_bytes()
    } else {
        bytes
    };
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

    let mut layers = HashMap::default();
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

    // Blocks by name: their base point and their entities, for INSERT to place.
    let mut blocks: HashMap<String, (Point, &[Record])> = HashMap::default();
    if let Some(records) = sections.get("BLOCKS") {
        let mut i = 0;
        while i < records.len() {
            if records[i].kind == "BLOCK" {
                let name = records[i].text(2).unwrap_or("").to_string();
                let base = records[i].point(10).unwrap_or([0.0, 0.0]);
                let start = i + 1;
                let mut end = start;
                while end < records.len() && records[end].kind != "ENDBLK" {
                    end += 1;
                }
                blocks.insert(name, (base, &records[start..end]));
                i = end;
            }
            i += 1;
        }
    }

    let mut entities = Vec::new();
    if let Some(records) = sections.get("ENTITIES") {
        let place = Place { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], layer: None, linetype: None };
        let mut reader = Reader { layers: &layers, blocks: &blocks, out: &mut entities, budget: 1_000_000 };
        reader.read(records, &place, 0, true);
    }

    Ok(Drawing { units, precision: 0.0, layers, entities })
}

/// Where the entities being read go: an affine map onto the drawing (from the inserts they are
/// in), and what an entity on layer 0 or drawn "by block" takes from its insert.
struct Place {
    /// x' = m[0][0] x + m[0][1] y + m[0][2]; y' = m[1][0] x + m[1][1] y + m[1][2].
    m: [[f64; 3]; 2],
    layer: Option<String>,
    linetype: Option<String>,
}

impl Place {
    fn at(&self, p: Point) -> Point {
        let m = &self.m;
        [m[0][0] * p[0] + m[0][1] * p[1] + m[0][2], m[1][0] * p[0] + m[1][1] * p[1] + m[1][2]]
    }

    /// A direction (no move).
    fn turn(&self, v: Point) -> Point {
        let m = &self.m;
        [m[0][0] * v[0] + m[0][1] * v[1], m[1][0] * v[0] + m[1][1] * v[1]]
    }

    fn mirrors(&self) -> bool {
        self.m[0][0] * self.m[1][1] - self.m[0][1] * self.m[1][0] < 0.0
    }

    /// How much lengths grow (the mean of the two axes' scales).
    fn scale(&self) -> f64 {
        (self.m[0][0] * self.m[1][1] - self.m[0][1] * self.m[1][0]).abs().sqrt()
    }

    fn then(&self, inner: [[f64; 3]; 2]) -> [[f64; 3]; 2] {
        let a = &self.m;
        let b = &inner;
        [
            [a[0][0] * b[0][0] + a[0][1] * b[1][0], a[0][0] * b[0][1] + a[0][1] * b[1][1], a[0][0] * b[0][2] + a[0][1] * b[1][2] + a[0][2]],
            [a[1][0] * b[0][0] + a[1][1] * b[1][0], a[1][0] * b[0][1] + a[1][1] * b[1][1], a[1][0] * b[0][2] + a[1][1] * b[1][2] + a[1][2]],
        ]
    }
}

struct Reader<'a, 'b> {
    layers: &'a HashMap<String, Layer>,
    blocks: &'a HashMap<String, (Point, &'b [Record<'b>])>,
    out: &'a mut Vec<Entity>,
    /// Entities left to read: a block inserted in a big array, or inside itself, stops here.
    budget: usize,
}

impl Reader<'_, '_> {
    fn read(&mut self, records: &[Record], place: &Place, depth: usize, model: bool) {
        let mut i = 0;
        while i < records.len() {
            let record = &records[i];
            i += 1;
            if self.budget == 0 {
                return;
            }
            self.budget -= 1;
            // Paper-space entities (code 67 = 1) belong to a layout, not the drawing itself.
            if model && record.integer(67) == Some(1) {
                if record.kind == "POLYLINE" {
                    skip_vertices(records, &mut i);
                }
                continue;
            }
            // Layer 0 inside a block takes the insert's layer, as CAD programs draw it.
            let own = record.text(8).unwrap_or("0");
            let layer = match (&place.layer, own) {
                (Some(l), "0") => l.clone(),
                _ => own.to_string(),
            };
            if self.layers.get(&layer).is_some_and(|l| !l.shown) {
                if record.kind == "POLYLINE" {
                    skip_vertices(records, &mut i);
                }
                continue;
            }
            // Entities drawn in their own plane facing down (extrusion 0, 0, -1, as AutoCAD
            // leaves them after a mirror) have their x the other way round.
            let flipped = record.number(230).is_some_and(|z| z < 0.0) && matches!(record.kind, "CIRCLE" | "ARC" | "LWPOLYLINE" | "POLYLINE" | "INSERT" | "ELLIPSE");
            let local = if flipped {
                Place { m: place.then([[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]), layer: place.layer.clone(), linetype: place.linetype.clone() }
            } else {
                Place { m: place.m, layer: place.layer.clone(), linetype: place.linetype.clone() }
            };
            if record.kind == "INSERT" {
                self.insert(record, &local, &layer, depth);
                continue;
            }
            // A HATCH: its pattern's lines inside its boundary, as a CAD program explodes it, on a
            // layer named for hatching (a section's cut faces are told by them).
            if record.kind == "HATCH" {
                let layer = if layer.to_ascii_uppercase().contains("HATCH") { layer } else { format!("{layer} HATCH") };
                let lines = hatch(record);
                if lines.is_empty() {
                    self.out.push(Entity { shape: Shape::Other("HATCH (a solid fill, or with no boundary read)".into()), layer: layer.clone(), style: Style::Solid });
                }
                for (a, b) in lines {
                    self.out.push(Entity { shape: moved(Shape::Line { a, b }, &local), layer: layer.clone(), style: Style::Solid });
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
                    (Some(centre), Some(radius), Some(start), Some(end)) => Shape::Arc { centre, radius, start, end },
                    _ => Shape::Other("ARC without its centre, radius or angles".into()),
                },
                "LWPOLYLINE" => lwpolyline(record),
                "POLYLINE" => polyline(record, records, &mut i),
                "SPLINE" => spline(record),
                "ELLIPSE" => ellipse(record),
                "DIMENSION" => dimension(record),
                "TEXT" | "MTEXT" => Shape::Text { at: record.point(10).unwrap_or([0.0, 0.0]), text: record.text(1).unwrap_or("").to_string() },
                // These belong to a POLYLINE; one on its own is stray.
                "VERTEX" | "SEQEND" => continue,
                other => Shape::Other(other.to_string()),
            };
            let shape = moved(shape, &local);
            // A linetype "by block" is the insert's.
            let by_block = record.text(6).is_some_and(|t| t.eq_ignore_ascii_case("BYBLOCK"));
            let style = match (&place.linetype, by_block) {
                (Some(lt), true) => Style::from_linetype(lt),
                _ => style_of(record, &layer, self.layers),
            };
            self.out.push(Entity { shape, layer, style });
        }
    }

    /// An INSERT: its block's entities, placed where it says (scale, then turn, then move), and
    /// in rows and columns when it is an array.
    fn insert(&mut self, record: &Record, place: &Place, layer: &str, depth: usize) {
        let name = record.text(2).unwrap_or("");
        let Some(&(base, block)) = self.blocks.get(name) else {
            self.out.push(Entity { shape: Shape::Other("INSERT of a missing block".into()), layer: layer.to_string(), style: Style::Solid });
            return;
        };
        if depth >= 8 {
            self.out.push(Entity { shape: Shape::Other("INSERT nested too deep".into()), layer: layer.to_string(), style: Style::Solid });
            return;
        }
        let at = record.point(10).unwrap_or([0.0, 0.0]);
        let (sx, sy) = (record.number(41).unwrap_or(1.0), record.number(42).unwrap_or(1.0));
        let turn = record.number(50).unwrap_or(0.0).to_radians();
        let (cols, rows) = (record.integer(70).unwrap_or(1).clamp(1, 100), record.integer(71).unwrap_or(1).clamp(1, 100));
        let (dx, dy) = (record.number(44).unwrap_or(0.0), record.number(45).unwrap_or(0.0));
        let linetype = record.text(6).filter(|t| !t.eq_ignore_ascii_case("BYLAYER")).map(str::to_string).or_else(|| self.layers.get(layer).map(|l| l.linetype.clone()));
        let (c, s) = (turn.cos(), turn.sin());
        for row in 0..rows {
            for col in 0..cols {
                // The array's step is along the insert's own turned axes.
                let off = [col as f64 * dx, row as f64 * dy];
                let ox = at[0] + c * off[0] - s * off[1];
                let oy = at[1] + s * off[0] + c * off[1];
                let inner = [
                    [c * sx, -s * sy, ox - (c * sx * base[0] - s * sy * base[1])],
                    [s * sx, c * sy, oy - (s * sx * base[0] + c * sy * base[1])],
                ];
                let child = Place { m: place.then(inner), layer: Some(layer.to_string()), linetype: linetype.clone() };
                self.read(block, &child, depth + 1, false);
            }
        }
    }
}

/// A shape read in a block's or a flipped entity's own coordinates, put where `place` says.
fn moved(shape: Shape, place: &Place) -> Shape {
    if place.m == [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        return shape;
    }
    let angle = |deg: f64| {
        let v = place.turn([deg.to_radians().cos(), deg.to_radians().sin()]);
        v[1].atan2(v[0]).to_degrees()
    };
    match shape {
        Shape::Line { a, b } => Shape::Line { a: place.at(a), b: place.at(b) },
        Shape::Circle { centre, radius } => Shape::Circle { centre: place.at(centre), radius: radius * place.scale() },
        Shape::Ellipse { centre, major, ratio } => Shape::Ellipse { centre: place.at(centre), major: place.turn(major), ratio },
        Shape::Arc { centre, radius, start, end } => {
            // A mirror turns the arc the other way: it now runs from the old end to the old start.
            let (s, e) = if place.mirrors() { (angle(end), angle(start)) } else { (angle(start), angle(end)) };
            Shape::Arc { centre: place.at(centre), radius: radius * place.scale(), start: s, end: e }
        }
        Shape::Polyline { vertices, closed } => Shape::Polyline {
            vertices: vertices.into_iter().map(|(p, b)| (place.at(p), if place.mirrors() { -b } else { b })).collect(),
            closed,
        },
        Shape::Dimension { kind, value, text, at, from, to, angle: a, lines } => Shape::Dimension {
            lines: lines.map(|l| l.map(|pair| pair.map(|p| place.at(p)))),
            kind,
            // Angles do not grow with the insert's scale.
            value: if kind == DimensionKind::Angular { value } else { value.map(|v| v * place.scale()) },
            text,
            at: at.map(|p| place.at(p)),
            from: from.map(|p| place.at(p)),
            to: to.map(|p| place.at(p)),
            angle: angle(a),
        },
        Shape::Text { at, text } => Shape::Text { at: place.at(at), text },
        other => other,
    }
}

/// A SPLINE as a polyline through points along it: its fit points when it has them, else points
/// worked out from its control points and knots.
fn spline(record: &Record) -> Shape {
    let closed = record.integer(70).is_some_and(|f| f & 1 != 0);
    let pairs = |xc: i32| -> Vec<Point> {
        let xs: Vec<f64> = record.fields.iter().filter(|g| g.code == xc).filter_map(|g| g.value.parse().ok()).collect();
        let ys: Vec<f64> = record.fields.iter().filter(|g| g.code == xc + 10).filter_map(|g| g.value.parse().ok()).collect();
        xs.into_iter().zip(ys).map(|(x, y)| [x, y]).collect()
    };
    let control = pairs(10);
    let knots: Vec<f64> = record.fields.iter().filter(|g| g.code == 40).filter_map(|g| g.value.parse().ok()).collect();
    let weights: Vec<f64> = record.fields.iter().filter(|g| g.code == 41).filter_map(|g| g.value.parse().ok()).collect();
    let degree = record.integer(71).unwrap_or(3).max(1) as usize;
    let points = if control.len() > degree && knots.len() == control.len() + degree + 1 {
        sample_bspline(&control, &knots, &weights, degree)
    } else {
        pairs(11)
    };
    if points.len() < 2 {
        return Shape::Other("SPLINE without points".into());
    }
    Shape::Polyline { vertices: points.into_iter().map(|p| (p, 0.0)).collect(), closed }
}

/// Points along a (rational) B-spline, 16 to each knot span, by de Boor's algorithm.
fn sample_bspline(control: &[Point], knots: &[f64], weights: &[f64], degree: usize) -> Vec<Point> {
    let w = |i: usize| weights.get(i).copied().unwrap_or(1.0);
    let (lo, hi) = (knots[degree], knots[control.len()]);
    let mut out = Vec::new();
    let spans = (degree..control.len()).filter(|&k| knots[k + 1] > knots[k]).count().max(1);
    let steps = spans * 16;
    for step in 0..=steps {
        let t = lo + (hi - lo) * step as f64 / steps as f64;
        let mut k = degree;
        while k + 1 < control.len() && t >= knots[k + 1] {
            k += 1;
        }
        let mut d: Vec<[f64; 3]> = (0..=degree).map(|j| {
            let p = control[k - degree + j];
            let wj = w(k - degree + j);
            [p[0] * wj, p[1] * wj, wj]
        }).collect();
        for r in 1..=degree {
            for j in (r..=degree).rev() {
                let i = k - degree + j;
                let den = knots[i + degree - r + 1] - knots[i];
                let a = if den.abs() < 1e-12 { 0.0 } else { (t - knots[i]) / den };
                for c in 0..3 {
                    d[j][c] = (1.0 - a) * d[j - 1][c] + a * d[j][c];
                }
            }
        }
        let p = d[degree];
        if p[2].abs() > 1e-12 {
            out.push([p[0] / p[2], p[1] / p[2]]);
        }
    }
    out
}

/// An ELLIPSE: a whole one as it is; an elliptical arc as a polyline, 64 segments to the turn.
fn ellipse(record: &Record) -> Shape {
    let (Some(c), Some(major), Some(ratio)) = (record.point(10), record.point(11), record.number(40)) else {
        return Shape::Other("ELLIPSE without its centre or axes".into());
    };
    let minor = [-major[1] * ratio, major[0] * ratio];
    let start = record.number(41).unwrap_or(0.0);
    let mut end = record.number(42).unwrap_or(std::f64::consts::TAU);
    if end <= start {
        end += std::f64::consts::TAU;
    }
    let full = (end - start - std::f64::consts::TAU).abs() < 1e-9;
    if full && ratio > 0.0 && ratio <= 1.0 {
        return Shape::Ellipse { centre: c, major, ratio };
    }
    let steps = (((end - start) / std::f64::consts::TAU * 64.0).ceil() as usize).max(2);
    let count = if full { steps } else { steps + 1 };
    let vertices = (0..count)
        .map(|k| {
            let t = start + (end - start) * k as f64 / steps as f64;
            ([c[0] + major[0] * t.cos() + minor[0] * t.sin(), c[1] + major[1] * t.cos() + minor[1] * t.sin()], 0.0)
        })
        .collect();
    Shape::Polyline { vertices, closed: full }
}

/// The entity's own linetype, or its layer's when it is drawn "by layer".
fn style_of(record: &Record, layer: &str, layers: &HashMap<String, Layer>) -> Style {
    let own = record.text(6).filter(|t| !t.eq_ignore_ascii_case("BYLAYER") && !t.eq_ignore_ascii_case("BYBLOCK"));
    match own {
        Some(linetype) => Style::from_linetype(linetype),
        None => Style::from_linetype(layers.get(layer).map(|l| l.linetype.as_str()).unwrap_or("CONTINUOUS")),
    }
}

/// A HATCH's pattern lines, clipped to its boundary: each pattern line (its angle, a point on
/// it and the offset to the next, already scaled and turned in the file) repeated across the
/// boundary's box, and kept where it is inside the boundary's loops (even-odd, as islands are
/// holes). Dashes are drawn whole. Arcs and ellipses in the boundary are taken as short straight
/// pieces. Empty for a solid fill. At most 4000 lines: a finer pattern is drawn sparser.
fn hatch(record: &Record) -> Vec<(Point, Point)> {
    let f = &record.fields;
    let num = |i: usize| f.get(i).and_then(|g| g.value.trim().parse::<f64>().ok()).unwrap_or(0.0);
    let int = |i: usize| f.get(i).and_then(|g| g.value.trim().parse::<i64>().ok()).unwrap_or(0);
    // Walk the fields in order: codes repeat for each loop, edge and pattern line.
    let mut loops: Vec<Vec<Point>> = Vec::new();
    let mut patterns: Vec<(f64, Point, Point)> = Vec::new();
    let mut solid = false;
    let mut i = 0;
    // The value of code `code` at or after `i`, before the next field of code `stop`.
    let find = |from: usize, code: i32| (from..f.len()).find(|&k| f[k].code == code);
    while i < f.len() {
        match f[i].code {
            70 if loops.is_empty() && patterns.is_empty() => solid = int(i) == 1,
            92 => {
                let flags = int(i);
                if flags & 2 != 0 {
                    // A polyline: 72 has bulges, 73 closed, 93 count, then 10/20 (42).
                    let Some(n93) = find(i, 93) else { break };
                    let count = int(n93).clamp(0, 100_000) as usize;
                    let mut pts: Vec<(Point, f64)> = Vec::new();
                    let mut k = n93 + 1;
                    while pts.len() < count && k < f.len() {
                        if f[k].code == 10 {
                            let p = [num(k), if f.get(k + 1).is_some_and(|g| g.code == 20) { num(k + 1) } else { 0.0 }];
                            let bulge = if f.get(k + 2).is_some_and(|g| g.code == 42) { num(k + 2) } else { 0.0 };
                            pts.push((p, bulge));
                        }
                        k += 1;
                    }
                    let mut ring = Vec::new();
                    for j in 0..pts.len() {
                        let (p, b) = pts[j];
                        let q = pts[(j + 1) % pts.len()].0;
                        ring.push(p);
                        if b.abs() > 1e-9 {
                            ring.extend(bulge_points(p, q, b));
                        }
                    }
                    loops.push(ring);
                    i = k;
                    continue;
                }
                // Edges: 93 count, each 72 type then its fields.
                let Some(n93) = find(i, 93) else { break };
                let count = int(n93).clamp(0, 100_000) as usize;
                let mut ring: Vec<Point> = Vec::new();
                let mut k = n93 + 1;
                let mut done = 0;
                while done < count && k < f.len() {
                    if f[k].code != 72 {
                        k += 1;
                        continue;
                    }
                    let kind = int(k);
                    let at = |code: i32| (k + 1..f.len().min(k + 16)).find(|&j| f[j].code == code).map(num);
                    match kind {
                        1 => {
                            if let (Some(x0), Some(y0), Some(x1), Some(y1)) = (at(10), at(20), at(11), at(21)) {
                                ring.push([x0, y0]);
                                ring.push([x1, y1]);
                            }
                        }
                        2 => {
                            if let (Some(cx), Some(cy), Some(r), Some(a0), Some(a1)) = (at(10), at(20), at(40), at(50), at(51)) {
                                let ccw = at(73).is_none_or(|v| v != 0.0);
                                // A clockwise edge gives its angles measured clockwise.
                                let (a0, mut a1) = if ccw { (a0.to_radians(), a1.to_radians()) } else { (-a0.to_radians(), -a1.to_radians()) };
                                if ccw { while a1 < a0 { a1 += std::f64::consts::TAU; } } else { while a1 > a0 { a1 -= std::f64::consts::TAU; } }
                                let steps = (((a1 - a0).abs() / 0.1).ceil() as usize).clamp(1, 200);
                                for s in 0..=steps {
                                    let t = a0 + (a1 - a0) * s as f64 / steps as f64;
                                    ring.push([cx + r * t.cos(), cy + r * t.sin()]);
                                }
                            }
                        }
                        3 => {
                            if let (Some(cx), Some(cy), Some(mx), Some(my), Some(ratio), Some(a0), Some(a1)) = (at(10), at(20), at(11), at(21), at(40), at(50), at(51)) {
                                let ccw = at(73).is_none_or(|v| v != 0.0);
                                let (a0, mut a1) = (a0.to_radians(), a1.to_radians());
                                if ccw { while a1 < a0 { a1 += std::f64::consts::TAU; } } else { while a1 > a0 { a1 -= std::f64::consts::TAU; } }
                                let steps = (((a1 - a0).abs() / 0.1).ceil() as usize).clamp(1, 200);
                                let minor = [-my * ratio, mx * ratio];
                                for s in 0..=steps {
                                    let t = a0 + (a1 - a0) * s as f64 / steps as f64;
                                    ring.push([cx + mx * t.cos() + minor[0] * t.sin(), cy + my * t.cos() + minor[1] * t.sin()]);
                                }
                            }
                        }
                        _ => {
                            // A spline edge: its control points, roughly.
                            let mut j = k + 1;
                            while j < f.len() && f[j].code != 72 && f[j].code != 97 && f[j].code != 92 {
                                if f[j].code == 10 && f.get(j + 1).is_some_and(|g| g.code == 20) {
                                    ring.push([num(j), num(j + 1)]);
                                }
                                j += 1;
                            }
                        }
                    }
                    done += 1;
                    k += 1;
                }
                ring.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
                loops.push(ring);
                i = k;
                continue;
            }
            53 => {
                // A pattern line: 53 angle, 43/44 base, 45/46 offset.
                let ang = num(i);
                let get = |code: i32| (i + 1..f.len().min(i + 6)).find(|&j| f[j].code == code).map(num).unwrap_or(0.0);
                patterns.push((ang, [get(43), get(44)], [get(45), get(46)]));
            }
            _ => {}
        }
        i += 1;
    }
    loops.retain(|l| l.len() >= 3);
    if solid || loops.is_empty() || patterns.is_empty() {
        return Vec::new();
    }
    let pts = loops.iter().flatten();
    let (lo, hi) = pts.fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]));
    let diag = (hi[0] - lo[0]).hypot(hi[1] - lo[1]);
    let mut out = Vec::new();
    for (ang, base, offset) in patterns {
        let u = [ang.to_radians().cos(), ang.to_radians().sin()];
        let n = [-u[1], u[0]];
        // The spacing between lines, across them.
        let gap = (offset[0] * n[0] + offset[1] * n[1]).abs();
        if gap < 1e-9 {
            continue;
        }
        let across = |p: Point| (p[0] - base[0]) * n[0] + (p[1] - base[1]) * n[1];
        let corners = [lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]];
        let (amin, amax) = corners.iter().map(|&c| across(c)).fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
        let mut step = gap;
        while (amax - amin) / step > 4000.0 {
            step *= 2.0;
        }
        let mut k = (amin / step).ceil();
        while k * step <= amax {
            let o = [base[0] + n[0] * k * step, base[1] + n[1] * k * step];
            // Where the line o + t u crosses the loops.
            let mut ts: Vec<f64> = Vec::new();
            for ring in &loops {
                for j in 0..ring.len() {
                    let (p, q) = (ring[j], ring[(j + 1) % ring.len()]);
                    let d = [q[0] - p[0], q[1] - p[1]];
                    let den = u[0] * d[1] - u[1] * d[0];
                    if den.abs() < 1e-12 {
                        continue;
                    }
                    let w = [p[0] - o[0], p[1] - o[1]];
                    let s = (w[0] * u[1] - w[1] * u[0]) / den;
                    // Half-open, so a line through a vertex crosses once.
                    if (0.0..1.0).contains(&s) {
                        ts.push((w[0] * d[1] - w[1] * d[0]) / den);
                    }
                }
            }
            ts.sort_by(f64::total_cmp);
            for pair in ts.chunks(2) {
                if let [t0, t1] = pair {
                    if t1 - t0 > 1e-6 * diag {
                        out.push(([o[0] + u[0] * t0, o[1] + u[1] * t0], [o[0] + u[0] * t1, o[1] + u[1] * t1]));
                    }
                }
            }
            k += 1.0;
        }
    }
    out
}

/// The points along a bulged polyline segment from `p` to `q`, after `p` and before `q`.
fn bulge_points(p: Point, q: Point, bulge: f64) -> Vec<Point> {
    let Some(c) = crate::geom::bulge_centre(p, q, bulge) else { return Vec::new() };
    let r = (p[0] - c[0]).hypot(p[1] - c[1]);
    let a0 = (p[1] - c[1]).atan2(p[0] - c[0]);
    let sweep = 4.0 * bulge.atan();
    let steps = ((sweep.abs() / 0.1).ceil() as usize).clamp(1, 200);
    (1..steps).map(|s| {
        let t = a0 + sweep * s as f64 / steps as f64;
        [c[0] + r * t.cos(), c[1] + r * t.sin()]
    }).collect()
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
    let p = |c: i32| record.point(c);
    let lines = match record.integer(70).unwrap_or(0) & 0x0f {
        2 => match (p(13), p(14), p(15), p(10)) {
            (Some(a), Some(b), Some(c), Some(d)) => Some([[a, b], [c, d]]),
            _ => None,
        },
        5 => match (p(15), p(13), p(14)) {
            (Some(v), Some(a), Some(b)) => Some([[v, a], [v, b]]),
            _ => None,
        },
        _ => None,
    };
    // An angular dimension's value: the angle between its lines, in degrees, 0 to 180.
    let value = match (kind, lines) {
        (DimensionKind::Angular, Some([[a, b], [c, d]])) => {
            let (u, v) = ([b[0] - a[0], b[1] - a[1]], [d[0] - c[0], d[1] - c[1]]);
            let turn = (u[0] * v[1] - u[1] * v[0]).atan2(u[0] * v[0] + u[1] * v[1]).abs().to_degrees();
            Some(turn)
        }
        _ => value,
    };
    Shape::Dimension { kind, value, text, at: record.point(10), from, to, angle: record.number(50).unwrap_or(0.0), lines }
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

    fn blocks(blocks: &str, entities: &str) -> Drawing {
        let text = format!("0\nSECTION\n2\nBLOCKS\n{blocks}0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n");
        read(text.as_bytes()).unwrap()
    }

    fn close(a: Point, b: Point) -> bool {
        (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
    }

    #[test]
    fn an_insert_places_its_block_scaled_turned_and_moved() {
        // A block with its base at (1, 0): a line from the base to (3, 0), and a circle.
        let block = "0\nBLOCK\n2\nB\n10\n1\n20\n0\n0\nLINE\n8\n0\n10\n1\n20\n0\n11\n3\n21\n0\n0\nCIRCLE\n8\n0\n10\n1\n20\n0\n40\n1\n0\nENDBLK\n";
        // Inserted at (10, 10), twice the size, turned 90 degrees, on layer PART.
        let d = blocks(block, "0\nINSERT\n8\nPART\n2\nB\n10\n10\n20\n10\n41\n2\n42\n2\n50\n90\n");
        assert_eq!(d.entities.len(), 2);
        let Shape::Line { a, b } = d.entities[0].shape.clone() else { panic!() };
        assert!(close(a, [10.0, 10.0]) && close(b, [10.0, 14.0]), "{a:?} {b:?}");
        assert_eq!(d.entities[0].layer, "PART"); // layer 0 in a block takes the insert's
        let Shape::Circle { centre, radius } = d.entities[1].shape.clone() else { panic!() };
        assert!(close(centre, [10.0, 10.0]) && (radius - 2.0).abs() < 1e-9);
    }

    #[test]
    fn a_mirrored_insert_turns_its_arcs_the_other_way() {
        // A quarter arc from 0 to 90 degrees about the origin, inserted mirrored in x.
        let block = "0\nBLOCK\n2\nA\n10\n0\n20\n0\n0\nARC\n8\n0\n10\n0\n20\n0\n40\n5\n50\n0\n51\n90\n0\nENDBLK\n";
        let d = blocks(block, "0\nINSERT\n8\n0\n2\nA\n10\n0\n20\n0\n41\n-1\n42\n1\n");
        let Shape::Arc { start, end, .. } = d.entities[0].shape.clone() else { panic!() };
        // Mirrored, it runs from (0, 5) round to (-5, 0): 90 to 180 degrees.
        assert!((start - 90.0).abs() < 1e-9 && (end - 180.0).abs() < 1e-9, "{start} {end}");
    }

    #[test]
    fn an_arc_facing_down_is_read_mirrored() {
        // AutoCAD's mirror: extrusion (0, 0, -1), so x runs the other way. Centre x 10 is -10.
        let d = read(dxf("0\nARC\n8\n0\n10\n10\n20\n0\n40\n5\n50\n0\n51\n90\n210\n0\n220\n0\n230\n-1\n").as_bytes()).unwrap();
        let Shape::Arc { centre, start, end, .. } = d.entities[0].shape.clone() else { panic!() };
        assert!(close(centre, [-10.0, 0.0]));
        assert!((start - 90.0).abs() < 1e-9 && (end - 180.0).abs() < 1e-9, "{start} {end}");
    }

    #[test]
    fn a_spline_and_an_ellipse_become_polylines_through_points_on_them() {
        // A quadratic B-spline with control points (0,0), (5,10), (10,0): its middle is at (5,5).
        let s = "0\nSPLINE\n8\n0\n70\n8\n71\n2\n72\n6\n73\n3\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n\
                 10\n0\n20\n0\n10\n5\n20\n10\n10\n10\n20\n0\n";
        let d = read(dxf(s).as_bytes()).unwrap();
        let Shape::Polyline { vertices, closed } = d.entities[0].shape.clone() else { panic!() };
        assert!(!closed);
        assert!(close(vertices[0].0, [0.0, 0.0]) && close(vertices.last().unwrap().0, [10.0, 0.0]));
        assert!(vertices.iter().any(|v| close(v.0, [5.0, 5.0])), "{vertices:?}");
        // A full ellipse 20 across and 10 tall, centred on (0, 0).
        let e = "0\nELLIPSE\n8\n0\n10\n0\n20\n0\n11\n10\n21\n0\n40\n0.5\n41\n0\n42\n6.283185307179586\n";
        let d = read(dxf(e).as_bytes()).unwrap();
        assert_eq!(d.entities[0].shape, Shape::Ellipse { centre: [0.0, 0.0], major: [10.0, 0.0], ratio: 0.5 });
        // Half of one is an arc, read as a polyline from (10, 0) round to (-10, 0).
        let half = "0\nELLIPSE\n8\n0\n10\n0\n20\n0\n11\n10\n21\n0\n40\n0.5\n41\n0\n42\n3.141592653589793\n";
        let d = read(dxf(half).as_bytes()).unwrap();
        let Shape::Polyline { vertices, closed } = d.entities[0].shape.clone() else { panic!() };
        assert!(!closed && vertices.len() == 33);
        assert!(vertices.iter().any(|v| close(v.0, [0.0, 5.0])) && close(vertices.last().unwrap().0, [-10.0, 0.0]));
    }

    #[test]
    fn a_hatch_is_read_as_its_pattern_lines_inside_its_boundary() {
        // Two ANSI31 hatches (45 degrees, 3.175 apart) on layer SECTION: a 20 x 30 rectangle of
        // line edges, and a polyline round the rest of a 60 x 30 block, a 20 x 18 bore left out.
        let path = format!("{}/tests/drawings/real/hatched-block.dxf", env!("CARGO_MANIFEST_DIR"));
        let d = read(&std::fs::read(path).unwrap()).unwrap();
        let lines: Vec<(Point, Point)> = d
            .entities
            .iter()
            .filter(|e| e.layer == "SECTION HATCH")
            .filter_map(|e| match e.shape { Shape::Line { a, b } => Some((a, b)), _ => None })
            .collect();
        assert!(lines.len() > 20, "{}", lines.len());
        for (a, b) in &lines {
            // At 45 degrees, inside the block and out of the bore.
            assert!(((b[1] - a[1]) - (b[0] - a[0])).abs() < 1e-6);
            for p in [a, b] {
                assert!(p[0] > -1e-6 && p[0] < 60.0 + 1e-6 && p[1] > -1e-6 && p[1] < 30.0 + 1e-6, "{p:?}");
            }
            let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            assert!(!(mid[0] > 20.0 && mid[0] < 40.0 && mid[1] > 12.0), "{mid:?}");
        }
        // The hatched area is covered: 3.175 apart, its lines' total length is its area / 3.175.
        let total: f64 = lines.iter().map(|(a, b)| (b[0] - a[0]).hypot(b[1] - a[1])).sum();
        let area = 60.0 * 30.0 - 20.0 * 18.0;
        assert!((total * 3.175 / area - 1.0).abs() < 0.05, "{}", total * 3.175 / area);
    }

    #[test]
    fn a_binary_dxf_reads_as_its_ascii_copy() {
        // The plate, saved by ezdxf as ASCII and as binary DXF (tools/make_realistic_drawings.py).
        let dir = format!("{}/tests/drawings/real", env!("CARGO_MANIFEST_DIR"));
        let ascii = read(&std::fs::read(format!("{dir}/cover-plate.dxf")).unwrap()).unwrap();
        let binary = read(&std::fs::read(format!("{dir}/cover-plate-binary.dxf")).unwrap()).unwrap();
        assert_eq!(ascii.entities.len(), binary.entities.len());
        for (a, b) in ascii.entities.iter().zip(&binary.entities) {
            assert_eq!(format!("{:?}", a.shape), format!("{:?}", b.shape));
            assert_eq!(a.layer, b.layer);
        }
        assert_eq!(ascii.units, binary.units);
        // Cut short in the middle of a group, it says so.
        let bytes = std::fs::read(format!("{dir}/cover-plate-binary.dxf")).unwrap();
        assert!(read(&bytes[..bytes.len() - 2]).is_err());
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
