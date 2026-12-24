//! Writes tests/drawings/dwg-plate.dwg, a DWG drawing for the DWG reader's test case, with the
//! `opendwg` crate (no CAD program or file from elsewhere is needed):
//!
//! ```sh
//! cargo run --release --example make_test_dwg
//! ```
//!
//! A plate 60 x 40 x 10 mm with a 12 mm hole through its middle, drawn third-angle: the top view
//! above the front, the right view beside it, the hole hidden in the front and right views, and
//! the plate's width, depth, thickness and the hole's diameter dimensioned.

use opendwg::object::{
    Circle, DimCommon, DimKind, Dimension, Entity, EntityCommon, Layer, Line, LinetypeRef, Linetype, TableEntry,
};
use opendwg::object::tables::Dash;
use opendwg::{Drawing, Handle};

const Z: [f64; 3] = [0.0, 0.0, 1.0];

fn line(d: &mut Drawing, layer: Handle, lt: LinetypeRef, a: [f64; 2], b: [f64; 2]) {
    let mut c = EntityCommon::new(layer);
    c.linetype = lt;
    let l = Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0], thickness: 0.0, extrusion: Z };
    let model = d.model_space();
    d.add_entity(model, c, Entity::Line(l)).unwrap();
}

fn rect(d: &mut Drawing, layer: Handle, x: f64, y: f64, w: f64, h: f64) {
    let p = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
    for k in 0..4 {
        line(d, layer, LinetypeRef::ByLayer, p[k], p[(k + 1) % 4]);
    }
}

fn dimension(d: &mut Drawing, layer: Handle, kind: DimKind, text_at: [f64; 2], measurement: f64) {
    let dimstyle = d.dim_styles().next().map(|(h, _)| h).unwrap_or(Handle(0));
    let common = DimCommon {
        class_version: 0,
        extrusion: Z,
        text_midpoint: text_at,
        elevation: 0.0,
        flags: 0,
        user_text: String::new(),
        text_rotation: 0.0,
        horiz_dir: 0.0,
        ins_scale: [1.0, 1.0, 1.0],
        ins_rotation: 0.0,
        attachment: 5,
        line_spacing_style: 1,
        line_spacing_factor: 1.0,
        measurement,
        unknown_73: false,
        flip_arrows: [false, false],
        clone_point: [0.0, 0.0],
        dimstyle,
        block: Handle(0),
    };
    let dim = Dimension { common, kind, read: Default::default() };
    let model = d.model_space();
    d.add_entity(model, EntityCommon::new(layer), Entity::Dimension(Box::new(dim))).unwrap();
}

fn main() {
    let mut d = Drawing::new();
    // Millimetres, metric (a new drawing is in inches).
    d.header.insunits = 4;
    d.header.measurement = Some(1);
    let outline = d.add_layer(Layer::new("OUTLINE")).unwrap();
    let dims = d.add_layer(Layer::new("DIMENSIONS")).unwrap();
    let dash = |length: f64| Dash { length, shape_number: 0, offset: [0.0, 0.0], scale: 1.0, rotation: 0.0, flags: 0, style: Handle(0) };
    let hidden = d
        .add_linetype(Linetype {
            entry: TableEntry { name: "HIDDEN".into(), ..Default::default() },
            description: "Hidden __ __ __".into(),
            pattern_length: 4.5,
            alignment: b'A',
            dashes: vec![dash(3.0), dash(-1.5)],
            text_area: Vec::new(),
        })
        .unwrap();
    let hidden = LinetypeRef::Handle(hidden);

    // Front view: 60 x 10, the hole's sides hidden.
    rect(&mut d, outline, 0.0, 0.0, 60.0, 10.0);
    line(&mut d, outline, hidden, [24.0, 0.0], [24.0, 10.0]);
    line(&mut d, outline, hidden, [36.0, 0.0], [36.0, 10.0]);
    // Top view above it: 60 x 40 with the hole.
    rect(&mut d, outline, 0.0, 30.0, 60.0, 40.0);
    let model = d.model_space();
    let hole = Circle { center: [30.0, 50.0, 0.0], radius: 6.0, thickness: 0.0, extrusion: Z };
    d.add_entity(model, EntityCommon::new(outline), Entity::Circle(hole)).unwrap();
    // Right view beside the front: 40 x 10, the hole hidden.
    rect(&mut d, outline, 80.0, 0.0, 40.0, 10.0);
    line(&mut d, outline, hidden, [94.0, 0.0], [94.0, 10.0]);
    line(&mut d, outline, hidden, [106.0, 0.0], [106.0, 10.0]);

    // Width under the front view, depth beside the top view, thickness beside the right view.
    let width = DimKind::Linear { ext1: [0.0, 0.0, 0.0], ext2: [60.0, 0.0, 0.0], def_point: [60.0, -10.0, 0.0], ext_line_rotation: 0.0, rotation: 0.0 };
    dimension(&mut d, dims, width, [30.0, -10.0], 60.0);
    let depth = DimKind::Linear {
        ext1: [0.0, 30.0, 0.0],
        ext2: [0.0, 70.0, 0.0],
        def_point: [-10.0, 70.0, 0.0],
        ext_line_rotation: 0.0,
        rotation: std::f64::consts::FRAC_PI_2,
    };
    dimension(&mut d, dims, depth, [-10.0, 50.0], 40.0);
    let thick = DimKind::Linear {
        ext1: [120.0, 0.0, 0.0],
        ext2: [120.0, 10.0, 0.0],
        def_point: [130.0, 10.0, 0.0],
        ext_line_rotation: 0.0,
        rotation: std::f64::consts::FRAC_PI_2,
    };
    dimension(&mut d, dims, thick, [130.0, 5.0], 10.0);
    let r = 6.0 * std::f64::consts::FRAC_1_SQRT_2;
    let dia = DimKind::Diameter { chord_point: [30.0 + r, 50.0 + r, 0.0], far_chord_point: [30.0 - r, 50.0 - r, 0.0], leader_length: 0.0 };
    dimension(&mut d, dims, dia, [45.0, 62.0], 12.0);

    let bytes = d.to_bytes().expect("the drawing writes");
    std::fs::write("tests/drawings/dwg-plate.dwg", bytes).unwrap();
    println!("wrote tests/drawings/dwg-plate.dwg");
}
