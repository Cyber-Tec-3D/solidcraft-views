//! DWG files: read with the `opendwg` crate (AutoCAD 2000 to 2018 files) and written out as the
//! groups of a DXF file, which `dxf::read` then reads like any other. One reader of the drawing
//! itself, so a DWG and the same drawing saved as DXF give the same part.
//!
//! Written: the units, the layers (with their linetypes, off and frozen), every block, and the
//! model space's entities that the DXF reader reads (lines, circles, arcs, ellipses, polylines,
//! splines, text, dimensions, leaders, multileaders, inserts and hatches). Other entities are written by name
//! alone, so the import report lists them as not read, as it would for a DXF.

use std::fmt::Write as _;

use opendwg::object::{
    BlockRecord, DimKind, Entity, EntityCommon, EntityList, HatchEdge, LinetypeRef, Object, PathEdges, SplineForm,
};
use opendwg::{Drawing, Handle};

use crate::map::HashMap;

/// Whether the bytes start as a DWG file does: "AC10" and two more digits.
pub fn is_dwg(bytes: &[u8]) -> bool {
    bytes.len() >= 6 && bytes.starts_with(b"AC10") && bytes[4].is_ascii_digit() && bytes[5].is_ascii_digit()
}

/// The DWG file as the text of a DXF file, or why it cannot be read.
pub fn to_dxf(bytes: &[u8]) -> Result<String, String> {
    let version = String::from_utf8_lossy(&bytes[..6]).to_string();
    let old = matches!(version.as_str(), "AC1006" | "AC1009" | "AC1012" | "AC1014");
    if old {
        return Err(format!(
            "it is a DWG from before AutoCAD 2000 ({version}), which is not read: save it as DXF, or as a newer DWG"
        ));
    }
    let d = Drawing::from_bytes(bytes).map_err(|e| format!("it does not read as a DWG file ({version}): {e}"))?;
    Ok(Writer::new(&d).write())
}

struct Writer<'a> {
    d: &'a Drawing,
    out: String,
    layers: HashMap<Handle, String>,
    linetypes: HashMap<Handle, String>,
    blocks: HashMap<Handle, String>,
}

impl<'a> Writer<'a> {
    fn new(d: &'a Drawing) -> Self {
        let layers = d.layers().map(|(h, l)| (h, l.entry.name.clone())).collect();
        let linetypes = d.linetypes().map(|(h, l)| (h, l.entry.name.clone())).collect();
        // Anonymous blocks can share a name in the file ("*U" for each): each is told apart by
        // its handle, so an insert places its own block and not another, or itself.
        let mut blocks: HashMap<Handle, String> = HashMap::default();
        let mut seen: HashMap<String, usize> = HashMap::default();
        for (_, b) in d.block_records() {
            *seen.entry(b.entry.name.clone()).or_default() += 1;
        }
        for (h, b) in d.block_records() {
            let name = &b.entry.name;
            let unique = if seen.get(name).copied().unwrap_or(0) > 1 { format!("{name}#{:X}", h.0) } else { name.clone() };
            blocks.insert(h, unique);
        }
        Writer { d, out: String::new(), layers, linetypes, blocks }
    }

    fn g(&mut self, code: i32, value: impl std::fmt::Display) {
        let _ = writeln!(self.out, "{code}\n{value}");
    }

    fn text(&mut self, code: i32, value: &str) {
        // One line each: a newline inside would end the group.
        let v: String = value.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
        self.g(code, v);
    }

    fn point(&mut self, code: i32, p: [f64; 2]) {
        self.g(code, p[0]);
        self.g(code + 10, p[1]);
    }

    fn write(mut self) -> String {
        let d = self.d;
        self.g(0, "SECTION");
        self.g(2, "HEADER");
        self.g(9, "$INSUNITS");
        self.g(70, d.header.insunits);
        if let Some(m) = d.header.measurement {
            self.g(9, "$MEASUREMENT");
            self.g(70, m);
        }
        self.g(0, "ENDSEC");

        self.g(0, "SECTION");
        self.g(2, "TABLES");
        self.g(0, "TABLE");
        self.g(2, "LAYER");
        let layers: Vec<_> = d.layers().map(|(_, l)| (l.entry.name.clone(), l.frozen, l.off, l.linetype)).collect();
        for (name, frozen, off, lt) in layers {
            self.g(0, "LAYER");
            self.text(2, &name);
            self.g(70, if frozen { 1 } else { 0 });
            self.g(62, if off { -7 } else { 7 });
            let lt = self.linetypes.get(&lt).cloned().unwrap_or_else(|| "CONTINUOUS".into());
            self.text(6, &lt);
        }
        self.g(0, "ENDTAB");
        self.g(0, "ENDSEC");

        // Every block but the model and paper spaces, for inserts to place.
        let model = d.model_space();
        let papers = d.paper_spaces();
        self.g(0, "SECTION");
        self.g(2, "BLOCKS");
        let blocks: Vec<(Handle, &BlockRecord)> = d.block_records().filter(|(h, _)| *h != model && !papers.contains(h)).collect();
        for (h, b) in blocks {
            // A dimension's own block draws what the dimension says, which is read from it.
            if b.entry.name.starts_with("*D") || b.is_xref {
                continue;
            }
            self.g(0, "BLOCK");
            let name = self.blocks.get(&h).cloned().unwrap_or_else(|| b.entry.name.clone());
            self.text(2, &name);
            self.point(10, [b.base_point[0], b.base_point[1]]);
            for e in d.entities_in(h).collect::<Vec<_>>() {
                self.entity(e);
            }
            self.g(0, "ENDBLK");
        }
        self.g(0, "ENDSEC");

        self.g(0, "SECTION");
        self.g(2, "ENTITIES");
        for e in d.entities_in(model).collect::<Vec<_>>() {
            self.entity(e);
        }
        self.g(0, "ENDSEC");
        self.g(0, "EOF");
        self.out
    }

    /// The handles in an entity list: owned, or linked from first to last (AutoCAD 2000).
    fn list(&self, list: &EntityList) -> Vec<Handle> {
        match list {
            EntityList::Owned(v) => v.clone(),
            &EntityList::Linked { first, last } => {
                let mut out = Vec::new();
                let mut cur = first;
                while let Some(Object::Entity { common, .. }) = self.d.get(cur) {
                    if out.contains(&cur) || out.len() > 1_000_000 {
                        break;
                    }
                    out.push(cur);
                    if cur == last {
                        break;
                    }
                    cur = match common.prev_next {
                        Some((_, next)) => next,
                        None => Handle(cur.0 + 1),
                    };
                }
                out
            }
        }
    }

    /// The groups every entity starts with: its name, layer, linetype and facing.
    fn head(&mut self, name: &str, c: &EntityCommon, extrusion: Option<[f64; 3]>) {
        self.g(0, name);
        let layer = self.layers.get(&c.layer).cloned().unwrap_or_else(|| "0".into());
        self.text(8, &layer);
        match c.linetype {
            LinetypeRef::ByLayer => {}
            LinetypeRef::ByBlock => self.g(6, "BYBLOCK"),
            LinetypeRef::Continuous => self.g(6, "CONTINUOUS"),
            LinetypeRef::Handle(h) => {
                if let Some(n) = self.linetypes.get(&h).cloned() {
                    self.text(6, &n);
                }
            }
        }
        if c.entmode == 1 {
            self.g(67, 1);
        }
        if let Some(z) = extrusion.filter(|z| z[2] < 0.0) {
            self.g(210, z[0]);
            self.g(220, z[1]);
            self.g(230, z[2]);
        }
    }

    fn entity(&mut self, h: Handle) {
        let Some((c, e)) = self.d.entity(h) else { return };
        if c.invisible {
            return;
        }
        let p2 = |p: [f64; 3]| [p[0], p[1]];
        match e {
            Entity::Line(l) => {
                self.head("LINE", c, Some(l.extrusion));
                self.point(10, p2(l.start));
                self.point(11, p2(l.end));
            }
            Entity::Circle(ci) => {
                self.head("CIRCLE", c, Some(ci.extrusion));
                self.point(10, p2(ci.center));
                self.g(40, ci.radius);
            }
            Entity::Arc(a) => {
                self.head("ARC", c, Some(a.circle.extrusion));
                self.point(10, p2(a.circle.center));
                self.g(40, a.circle.radius);
                self.g(50, a.start_angle.to_degrees());
                self.g(51, a.end_angle.to_degrees());
            }
            Entity::Ellipse(el) => {
                self.head("ELLIPSE", c, Some(el.extrusion));
                self.point(10, p2(el.center));
                self.point(11, p2(el.major_axis));
                self.g(40, el.axis_ratio);
                self.g(41, el.start_angle);
                self.g(42, el.end_angle);
            }
            Entity::LwPolyline(p) => {
                self.head("LWPOLYLINE", c, Some(p.extrusion));
                self.g(90, p.points.len());
                self.g(70, if p.closed() { 1 } else { 0 });
                for (k, q) in p.points.iter().enumerate() {
                    self.point(10, *q);
                    let b = p.bulges.get(k).copied().unwrap_or(0.0);
                    if b != 0.0 {
                        self.g(42, b);
                    }
                }
            }
            Entity::Polyline2d(p) => {
                let (closed, extrusion) = (p.flags & 1 != 0, Some(p.extrusion));
                let mut pts: Vec<([f64; 2], f64)> = Vec::new();
                for v in self.list(e.polyline_vertices().expect("a polyline has vertices")) {
                    match self.d.entity(v).map(|(_, e)| e) {
                        // (Spline-fit frame points, flag 16, are not on the curve.)
                        Some(Entity::Vertex2d(v)) if v.flags & 16 == 0 => pts.push((p2(v.point), v.bulge)),
                        _ => {}
                    }
                }
                self.head("LWPOLYLINE", c, extrusion);
                self.g(90, pts.len());
                self.g(70, if closed { 1 } else { 0 });
                for (q, b) in pts {
                    self.point(10, q);
                    if b != 0.0 {
                        self.g(42, b);
                    }
                }
            }
            Entity::Spline(s) => {
                self.head("SPLINE", c, None);
                self.g(71, s.degree);
                match &s.form {
                    SplineForm::Control(k) => {
                        self.g(70, (k.closed as i32) | (k.periodic as i32) << 1 | (k.rational as i32) << 2);
                        for v in &k.knots {
                            self.g(40, v);
                        }
                        for q in &k.points {
                            self.point(10, p2(*q));
                        }
                        if let Some(w) = &k.weights {
                            for v in w {
                                self.g(41, v);
                            }
                        }
                    }
                    SplineForm::Fit(f) => {
                        self.g(70, 0);
                        for q in &f.points {
                            self.point(11, p2(*q));
                        }
                    }
                }
            }
            Entity::Text(t) => {
                self.head("TEXT", c, None);
                self.point(10, p2(t.insertion));
                self.g(40, t.height);
                self.text(1, &t.value);
            }
            Entity::MText(m) => {
                self.head("MTEXT", c, None);
                self.point(10, p2(m.insertion));
                self.g(40, m.text_height);
                self.text(1, &m.contents);
            }
            Entity::Dimension(dim) => self.dimension(c, dim),
            Entity::Leader(l) => {
                self.head("LEADER", c, None);
                for q in &l.points {
                    self.point(10, p2(*q));
                }
            }
            Entity::Insert(i) => self.insert(c, i, None),
            Entity::MInsert(m) => self.insert(c, &m.insert, Some((m.columns, m.rows, m.column_spacing, m.row_spacing))),
            // A multileader: its text and leader lines in the groups a DXF's has.
            Entity::MultiLeader(ml) => {
                self.head("MULTILEADER", c, None);
                self.g(300, "CONTEXT_DATA{");
                if let opendwg::object::MLeaderContent::Text(t) = &ml.context.content {
                    self.text(304, &t.label);
                    self.point(12, p2(t.location));
                }
                for root in &ml.context.roots {
                    self.g(302, "LEADER{");
                    self.point(10, p2(root.connection));
                    for line in &root.lines {
                        self.g(304, "LEADER_LINE{");
                        for q in &line.points {
                            self.point(10, p2(*q));
                        }
                        self.g(305, "}");
                    }
                    self.g(303, "}");
                }
                self.g(301, "}");
            }
            Entity::Hatch(hatch) => {
                self.head("HATCH", c, Some(hatch.extrusion));
                self.text(2, &hatch.pattern_name);
                self.g(70, if hatch.is_solid() { 1 } else { 0 });
                self.g(91, hatch.paths.len());
                for path in &hatch.paths {
                    match &path.edges {
                        PathEdges::Polyline(p) => {
                            self.g(92, path.flags | 2);
                            self.g(72, if p.has_bulges { 1 } else { 0 });
                            self.g(73, if p.closed { 1 } else { 0 });
                            self.g(93, p.vertices.len());
                            for v in &p.vertices {
                                self.point(10, v.point);
                                if p.has_bulges {
                                    self.g(42, v.bulge);
                                }
                            }
                        }
                        PathEdges::Edges(edges) => {
                            self.g(92, path.flags & !2);
                            self.g(93, edges.len());
                            for edge in edges {
                                match edge {
                                    HatchEdge::Line { start, end } => {
                                        self.g(72, 1);
                                        self.point(10, *start);
                                        self.point(11, *end);
                                    }
                                    HatchEdge::CircularArc { center, radius, start_angle, end_angle, ccw } => {
                                        self.g(72, 2);
                                        self.point(10, *center);
                                        self.g(40, radius);
                                        self.g(50, start_angle.to_degrees());
                                        self.g(51, end_angle.to_degrees());
                                        self.g(73, if *ccw { 1 } else { 0 });
                                    }
                                    HatchEdge::EllipticArc { center, major_end, ratio, start_angle, end_angle, ccw } => {
                                        self.g(72, 3);
                                        self.point(10, *center);
                                        self.point(11, *major_end);
                                        self.g(40, ratio);
                                        self.g(50, start_angle.to_degrees());
                                        self.g(51, end_angle.to_degrees());
                                        self.g(73, if *ccw { 1 } else { 0 });
                                    }
                                    HatchEdge::Spline(s) => {
                                        self.g(72, 4);
                                        for (q, _) in &s.control_points {
                                            self.point(10, *q);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    self.g(97, 0);
                }
                if let Some(lines) = hatch.written_pattern_lines() {
                    self.g(78, lines.len());
                    for l in lines.iter() {
                        self.g(53, l.angle.to_degrees());
                        self.g(43, l.base[0]);
                        self.g(44, l.base[1]);
                        self.g(45, l.offset[0]);
                        self.g(46, l.offset[1]);
                        self.g(79, l.dashes.len());
                        for dash in &l.dashes {
                            self.g(49, dash);
                        }
                    }
                }
            }
            // 3D polylines and meshes are not read from a DXF either.
            Entity::Polyline3d(_) | Entity::PolyfaceMesh(_) | Entity::PolygonMesh(_) => self.head("POLYLINE (3D or mesh)", c, None),
            // Attributes are lettering: set aside as annotation, as in a DXF.
            Entity::Attrib(_) => self.head("ATTRIB", c, None),
            Entity::AttDef(_) => self.head("ATTDEF", c, None),
            // Parts of a block or polyline, written with what they belong to.
            Entity::Block(_) | Entity::EndBlk | Entity::SeqEnd => {}
            Entity::Vertex2d(_) | Entity::Vertex3d(_) | Entity::VertexMesh(_) | Entity::VertexPface(_) | Entity::VertexPfaceFace(_) => {}
            // Anything else by its name alone: listed in the report as not read.
            other => {
                let name = match other {
                    Entity::Point(_) => "POINT".to_string(),
                    Entity::Solid(_) => "SOLID".into(),
                    Entity::Trace(_) => "TRACE".into(),
                    Entity::Ray(_) => "RAY".into(),
                    Entity::Xline(_) => "XLINE".into(),
                    Entity::Tolerance(_) => "TOLERANCE".into(),
                    Entity::Viewport(_) => "VIEWPORT".into(),
                    Entity::Image(_) => "IMAGE".into(),
                    Entity::Wipeout(_) => "WIPEOUT".into(),
                    _ => match self.d.get(h) {
                        Some(o) => o.type_name().to_uppercase(),
                        None => "UNKNOWN".into(),
                    },
                };
                // (Viewports and wipeouts draw nothing of the part.)
                if name == "VIEWPORT" {
                    return;
                }
                self.head(&name, c, None);
            }
        }
    }

    fn insert(&mut self, c: &EntityCommon, i: &opendwg::object::Insert, array: Option<(i16, i16, f64, f64)>) {
        let Some(name) = self.blocks.get(&i.block).cloned() else { return };
        self.head("INSERT", c, Some(i.extrusion));
        self.text(2, &name);
        self.point(10, [i.insertion[0], i.insertion[1]]);
        self.g(41, i.scale[0]);
        self.g(42, i.scale[1]);
        self.g(50, i.rotation.to_degrees());
        if let Some((cols, rows, dx, dy)) = array {
            self.g(70, cols);
            self.g(71, rows);
            self.g(44, dx);
            self.g(45, dy);
        }
        // Its attributes follow it, as in a DXF.
        for a in self.list(&i.attribs) {
            self.entity(a);
        }
    }

    fn dimension(&mut self, c: &EntityCommon, dim: &opendwg::object::Dimension) {
        let p2 = |p: [f64; 3]| [p[0], p[1]];
        self.head("DIMENSION", c, None);
        let user = dim.common.user_text.clone();
        if !user.is_empty() {
            self.text(1, &user);
        }
        self.point(11, dim.common.text_midpoint);
        let m = dim.measurement();
        match &dim.kind {
            DimKind::Linear { ext1, ext2, def_point, rotation, .. } => {
                self.g(70, 0);
                self.point(10, p2(*def_point));
                self.point(13, p2(*ext1));
                self.point(14, p2(*ext2));
                self.g(50, rotation.to_degrees());
            }
            DimKind::Aligned { ext1, ext2, def_point, .. } => {
                self.g(70, 1);
                self.point(10, p2(*def_point));
                self.point(13, p2(*ext1));
                self.point(14, p2(*ext2));
            }
            DimKind::Angular2Line { arc_point, line1, line2 } => {
                self.g(70, 2);
                self.point(13, p2(line1[0]));
                self.point(14, p2(line1[1]));
                self.point(15, p2(line2[0]));
                self.point(10, p2(line2[1]));
                self.point(16, *arc_point);
            }
            DimKind::Angular3Pt { def_point, ext1, ext2, vertex } => {
                self.g(70, 5);
                self.point(10, p2(*def_point));
                self.point(13, p2(*ext1));
                self.point(14, p2(*ext2));
                self.point(15, p2(*vertex));
            }
            DimKind::Diameter { chord_point, far_chord_point, .. } => {
                self.g(70, 3);
                self.point(10, p2(*far_chord_point));
                self.point(15, p2(*chord_point));
            }
            DimKind::Radius { center, chord_point, .. } | DimKind::LargeRadial { center, chord_point, .. } => {
                self.g(70, 4);
                self.point(10, p2(*center));
                self.point(15, p2(*chord_point));
            }
            DimKind::Ordinate { def_point, feature_location, leader_endpoint, .. } => {
                self.g(70, 6);
                self.point(10, p2(*def_point));
                self.point(13, p2(*feature_location));
                self.point(14, p2(*leader_endpoint));
            }
            DimKind::ArcLength { .. } => {
                self.g(70, 8);
            }
        }
        // The value in radians for an angle; the DXF reader works an angle out from its lines.
        if m.is_finite() && m > 0.0 && !matches!(dim.kind, DimKind::Angular2Line { .. } | DimKind::Angular3Pt { .. }) {
            self.g(42, m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_a_dwg_by_its_first_bytes() {
        assert!(is_dwg(b"AC1032\0\0"));
        assert!(!is_dwg(b"  0\nSECTION"));
        assert!(!is_dwg(b"AC"));
    }

    #[test]
    fn old_dwgs_say_why_they_are_not_read() {
        let e = to_dxf(b"AC1014\0\0\0\0").unwrap_err();
        assert!(e.contains("before AutoCAD 2000"), "{e}");
    }

    /// A drawing written by opendwg, read back through the DXF reader: the same lines, circle
    /// and arc, the arc's angles in degrees.
    #[test]
    fn a_written_dwg_reads_back() {
        use opendwg::object::{Arc, Circle, Line};
        let mut d = Drawing::new();
        let model = d.model_space();
        let layer = d.layer_by_name("0").unwrap();
        let line = Line { start: [0.0, 0.0, 0.0], end: [40.0, 0.0, 0.0], thickness: 0.0, extrusion: [0.0, 0.0, 1.0] };
        d.add_entity(model, EntityCommon::new(layer), Entity::Line(line)).unwrap();
        let circle = Circle { center: [20.0, 10.0, 0.0], radius: 5.0, thickness: 0.0, extrusion: [0.0, 0.0, 1.0] };
        d.add_entity(model, EntityCommon::new(layer), Entity::Circle(circle.clone())).unwrap();
        let arc = Arc { circle: Circle { radius: 8.0, ..circle }, start_angle: 0.0, end_angle: std::f64::consts::FRAC_PI_2 };
        d.add_entity(model, EntityCommon::new(layer), Entity::Arc(arc)).unwrap();
        let bytes = d.to_bytes().unwrap();
        assert!(is_dwg(&bytes));
        let drawing = crate::dxf::read(&bytes).unwrap();
        let shapes: Vec<_> = drawing.entities.iter().map(|e| e.shape.clone()).collect();
        assert!(shapes.contains(&crate::dxf::Shape::Line { a: [0.0, 0.0], b: [40.0, 0.0] }), "{shapes:?}");
        assert!(shapes.contains(&crate::dxf::Shape::Circle { centre: [20.0, 10.0], radius: 5.0 }), "{shapes:?}");
        assert!(shapes.iter().any(|s| matches!(s, crate::dxf::Shape::Arc { radius, end, .. } if *radius == 8.0 && (*end - 90.0).abs() < 1e-9)), "{shapes:?}");
    }

    /// Two anonymous blocks both named "*U", one inserting the other, as AutoCAD's files have
    /// them: each insert places its own block once, not itself over and over.
    #[test]
    fn anonymous_blocks_with_one_name_stay_apart() {
        use opendwg::object::{Insert, Line};
        let mut d = Drawing::new();
        let layer = d.layer_by_name("0").unwrap();
        let (inner, outer) = (d.add_block("A").unwrap(), d.add_block("B").unwrap());
        for h in [inner, outer] {
            d.block_record_mut(h).unwrap().entry.name = "*U".into();
        }
        let line = Line { start: [0.0, 0.0, 0.0], end: [10.0, 0.0, 0.0], thickness: 0.0, extrusion: [0.0, 0.0, 1.0] };
        d.add_entity(inner, EntityCommon::new(layer), Entity::Line(line)).unwrap();
        let insert = |block| Insert {
            insertion: [0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
            rotation: 0.0,
            extrusion: [0.0, 0.0, 1.0],
            block,
            attribs: EntityList::Owned(Vec::new()),
            seqend: None,
        };
        d.add_entity(outer, EntityCommon::new(layer), Entity::Insert(insert(inner))).unwrap();
        let model = d.model_space();
        d.add_entity(model, EntityCommon::new(layer), Entity::Insert(insert(outer))).unwrap();
        let drawing = crate::dxf::read(&d.to_bytes().unwrap()).unwrap();
        let shapes: Vec<_> = drawing.entities.iter().map(|e| e.shape.clone()).collect();
        assert_eq!(shapes, vec![crate::dxf::Shape::Line { a: [0.0, 0.0], b: [10.0, 0.0] }]);
    }
}

#[cfg(test)]
mod debug {
    /// `DWG=path cargo test --release dwg::debug::dump -- --ignored --nocapture` prints the size of
    /// the DXF text a DWG becomes, by entity; `DXF=out.dxf` also writes the text there.
    #[test]
    #[ignore]
    fn dump() {
        let path = std::env::var("DWG").expect("DWG=path");
        let text = super::to_dxf(&std::fs::read(path).unwrap()).unwrap();
        let mut sizes: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
        let mut cur = String::new();
        let lines: Vec<&str> = text.lines().collect();
        for pair in lines.chunks(2) {
            if pair[0].trim() == "0" && pair.len() == 2 {
                cur = pair[1].to_string();
                sizes.entry(cur.clone()).or_default().0 += 1;
            }
            sizes.entry(cur.clone()).or_default().1 += pair.iter().map(|l| l.len() + 1).sum::<usize>();
        }
        println!("{} bytes", text.len());
        if let Ok(out) = std::env::var("DXF") {
            std::fs::write(out, &text).unwrap();
        }
        for (k, (n, b)) in sizes {
            println!("{k}: {n} entities, {b} bytes");
        }
    }
}
