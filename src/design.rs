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

use crate::map::HashMap;

use serde_json::{Value, json};

use crate::dxf::{DimensionKind, Drawing, Point, Shape, Style};
use crate::features::{Axis, Cut, Kind, axes};
use crate::geom::{self, Extent};
use crate::views::{Layout, Role};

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
    /// The drawing's dimensions (entity indexes) put on a sketch, and those that found no place.
    pub placed: Vec<usize>,
    pub unplaced: Vec<(usize, &'static str)>,
    /// The parameter each placed dimension drives on its sketch, by entity index.
    pub params: Vec<(usize, String)>,
    /// How many extrudes and other views' dimensions take their size from a dimension.
    pub linked: usize,
    /// The corners rounded or chamfered after the part was built: whether a chamfer, its size
    /// (radius, or distance along each edge; mm), and whether only along part of the corner's
    /// length (the app could not round the rest).
    pub fillets: Vec<(bool, f64, bool)>,
    /// The radii a dimension drives, by view: mm, and the expression giving it (an "R10 TYP"
    /// drives every round of that size in its view).
    pub radii: Vec<(Role, f64, String)>,
    /// Radius dimensions on a sharp corner (a round too small to trace), left for the corner's
    /// fillet: entity indexes, neither placed nor unplaced yet.
    pub corners: Vec<usize>,
    /// Made by turning its one view about its centre line (a turned part).
    pub turned: bool,
    /// A flat pattern made as sheet metal: how many bends it was folded along (0 for none).
    pub folds: usize,
    /// Threaded holes (their notes' threads): the thread and a point on the hole's wall (mm).
    pub threads: Vec<(String, [f64; 3])>,
    /// The threads marked on the part, and those the app could not mark (why).
    pub threads_marked: Vec<(String, Option<String>)>,
}

/// One view's sketch to write, and the extrude after it.
struct Step {
    role: Role,
    plane: &'static str,
    sketch: Sketch,
    placement: Placement,
    /// A sketch of its own for one cut (bosses made round), not the view's: no dimensions go on
    /// it, and its name says what it is for.
    cut_only: Option<String>,
}

struct Extrude {
    name: String,
    operation: &'static str,
    /// The view whose sketch it extrudes, by its place in the steps.
    step: usize,
    /// The regions it takes, each by the curves around it; empty for all of the sketch.
    curves: Vec<Vec<String>>,
    distance: f64,
    start: f64,
    /// Draft angle of its sides in degrees, positive widening as it goes.
    taper: f64,
    /// The axis it runs along, when it runs through the whole part: its distance can then be the
    /// dimension that gives the part's size along that axis.
    through: Option<Axis>,
    /// The axis a cut runs along and the part's size that way (mm), so its depth and start can
    /// follow the dimensions of the same sizes.
    along: Option<(Axis, f64)>,
}

/// Whether any of `lines` ends on one of the `circles` (within a thousandth of its radius).
fn runs_into(drawing: &Drawing, lines: &[usize], circles: &[usize]) -> bool {
    let rings: Vec<(Point, f64)> = circles.iter().filter_map(|&c| match drawing.entities[c].shape {
        Shape::Circle { centre, radius } => Some((centre, radius)),
        _ => None,
    }).collect();
    lines.iter().any(|&i| {
        crate::geom::segments(&drawing.entities[i].shape).iter().flat_map(|seg| [seg[0], seg[seg.len() - 1]]).any(|p| {
            rings.iter().any(|(c, r)| (((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt() - r).abs() <= 1e-3 * r + 1e-6 + 2.0 * drawing.precision)
        })
    })
}

/// The design for a drawing's views, with `cuts` cut from the solid. `solid` false gives the
/// sketches only. `scale` turns drawing units into millimetres.
pub fn build(name: &str, drawing: &Drawing, layout: &Layout, scale: f64, solid: bool, cuts: &[Cut]) -> Built {
    let [x, y, z] = layout.part_size();
    let mut steps: Vec<Step> = Vec::new();
    let mut extrudes: Vec<Extrude> = Vec::new();
    let mut sketched = Vec::new();

    // The front first: its extrude makes the body the others are intersected with.
    for role in [Role::Front, Role::Top, Role::Bottom, Role::Right, Role::Left] {
        let Some(view) = layout.view(role) else { continue };
        let Some((_, along)) = axes(role) else { continue };
        let through = [x, y, z][along_index(along)];
        let placement = Placement { extent: view.extent, role, scale };
        let sketch = sketch(drawing, &view.entities, &placement);
        sketched.push(role);
        // Each extrude needs the size it runs through, which another view gives.
        if let Some(through) = through.filter(|t| solid && *t > 0.0) {
            let first = extrudes.is_empty();
            extrudes.push(Extrude {
                name: format!("{} view {}", capitalised(role.name()), if first { "extrude" } else { "intersect" }),
                operation: if first { "new_body" } else { "intersect" },
                step: steps.len(),
                curves: Vec::new(),
                distance: through * scale,
                start: 0.0,
                taper: 0.0,
                through: Some(along),
                along: None,
            });
        }
        steps.push(Step { role, plane: plane(role), sketch, placement, cut_only: None });
    }

    // A turned part's one view: its half on one side of the centre line, turned about it. The
    // centre line goes on the sketch as a line, the view's points are held mirrored about it (so
    // a diameter across it moves both sides), and the regions along it are picked to turn.
    let mut turn: Option<(String, Vec<Point>)> = None;
    // Cross holes cut from sketches of their own: the step and the circle's centre there.
    let mut crossing: Vec<(usize, Point)> = Vec::new();
    // Threads notes give a turned part's steps: the thread and a point on the step (mm).
    let mut turned_threads: Vec<(String, [f64; 3])> = Vec::new();
    // (Only when a solid is asked for: the sketches alone, handed over when the part cannot be
    // made, are not turned.)
    if let (true, true, Some([p, q])) = (solid, layout.turned(), layout.turned) {
        if let Some(k) = steps.iter().position(|st| st.role == Role::Front) {
            let placement = Placement { extent: steps[k].placement.extent, role: Role::Front, scale };
            let view = layout.view(Role::Front).expect("the front view");
            let tol = 1e-3 * (geom::width(view.extent).max(geom::height(view.extent))) * scale + 1e-6;
            if let Some((pick, inner, hidden)) = turn_picks(drawing, view, [p, q]) {
                if let Some(axis) = steps[k].sketch.turn_about(placement.place(p), placement.place(q), tol) {
                    steps[k].sketch.construction(&inner, true);
                    steps[k].sketch.construction(&hidden, false);
                    turn = Some((axis, vec![placement.place(pick)]));
                    // Holes across the part, centred on the centre line (a pin's cross hole),
                    // seen side-on as circles: each cut through from a sketch of its own (the
                    // centre line on the view's sketch would split its circle), its circle
                    // construction on the view's sketch, where its dimensions are placed.
                    let (ka, at) = if (p[1] - q[1]).abs() < (p[0] - q[0]).abs() { (1, p[1]) } else { (0, p[0]) };
                    let radius_across = 0.5 * if ka == 1 { geom::height(view.extent) } else { geom::width(view.extent) } * scale;
                    for &e in &view.entities {
                        let Shape::Circle { centre, .. } = drawing.entities[e].shape else { continue };
                        if drawing.entities[e].style != Style::Solid || (centre[ka] - at).abs() > tol / scale {
                            continue;
                        }
                        // (Only the holes asked for: none when the part is built without its cuts.)
                        if !cuts.iter().any(|c| c.entities.contains(&e)) {
                            continue;
                        }
                        steps[k].sketch.construction(&[e], true);
                        // Its own sketch: the circle, and the view's other lines as construction,
                        // so a dimension placing the hole from an end of the part places it here
                        // too.
                        let mut with: Vec<usize> = vec![e];
                        with.extend(view.entities.iter().copied().filter(|&o| o != e && drawing.entities[o].style == Style::Solid && matches!(drawing.entities[o].shape, Shape::Line { .. })));
                        let mut own = sketch(drawing, &with, &placement);
                        own.construction(&with[1..], true);
                        let n = crossing.len() + 1;
                        extrudes.push(Extrude {
                            taper: 0.0,
                            name: format!("Cross hole {n}"),
                            operation: "cut",
                            step: steps.len(),
                            curves: Vec::new(),
                            distance: 2.0 * radius_across,
                            start: -radius_across,
                            through: None,
                            along: None,
                        });
                        crossing.push((steps.len(), placement.place(centre)));
                        steps.push(Step { role: Role::Front, plane: plane(Role::Front), sketch: own, placement: Placement { extent: placement.extent, role: Role::Front, scale }, cut_only: Some(format!("Cross hole {n}")) });
                    }
                    // A thread note on a leader to a step's side ("M20"): the thread, marked on that
                    // step once the part is built, at the point the leader touches.
                    for c in crate::callouts::find(drawing) {
                        let (Some(thread), None, Some(t)) = (c.thread.clone(), c.diameter, c.tip) else { continue };
                        let on_side = view.entities.iter().any(|&e| {
                            let en = &drawing.entities[e];
                            let Shape::Line { a, b } = en.shape else { return false };
                            let along_ax = 1 - ka;
                            en.style == Style::Solid
                                && (a[ka] - b[ka]).abs() <= tol / scale
                                && (a[ka] - at).abs() > tol / scale
                                && (t[ka] - a[ka]).abs() <= 3.0 * tol / scale
                                && t[along_ax] >= a[along_ax].min(b[along_ax]) - tol / scale
                                && t[along_ax] <= a[along_ax].max(b[along_ax]) + tol / scale
                        });
                        if !on_side {
                            continue;
                        }
                        if let Some((shown, along)) = crate::features::axes(Role::Front) {
                            let w = crate::features::world(view, t);
                            let mut point = [0.0; 3];
                            point[shown[0].index()] = w[0] * scale;
                            point[shown[1].index()] = w[1] * scale;
                            point[along.index()] = 0.0;
                            turned_threads.push((thread, point));
                        }
                    }
                }
            }
        }
    }

    // A plate's flat pattern with noted bend lines: made as sheet metal from its outline (its
    // holes left out of the base, so no cut is needed) and folded along each bend line. The
    // outline's curves and each bend line's, on the plate's sketch.
    let mut sheet: Option<(Vec<String>, Vec<(String, crate::sheet::Bend)>)> = None;
    if solid && layout.flat() && !layout.bends.is_empty() {
        if let (Some(k), Some(view)) = (steps.iter().position(|st| st.role == Role::Top), layout.view(Role::Top)) {
            let inner: Vec<usize> = cuts.iter().flat_map(|c| c.entities.iter().chain(c.inner.iter().flatten()).copied()).collect();
            let of = |e: &usize| steps[k].sketch.of_entity.get(e).cloned().unwrap_or_default();
            let outer: Vec<String> = view.entities.iter().filter(|&&e| drawing.entities[e].style == Style::Solid && !inner.contains(&e)).flat_map(of).collect();
            let bends: Vec<(String, crate::sheet::Bend)> = layout.bends.iter().filter_map(|b| of(&b.entity).first().map(|id| (id.clone(), b.clone()))).collect();
            if !outer.is_empty() && bends.len() == layout.bends.len() {
                sheet = Some((outer, bends));
            }
        }
    }

    // Two views make a solid between them; one view does with a thickness, or turned.
    let solid = extrudes.len() >= 2 || (extrudes.len() == 1 && (layout.flat() || turn.is_some()));
    let mut made = if solid { crossing.len() } else { 0 };
    let mut threads: Vec<(String, [f64; 3])> = if solid { turned_threads } else { Vec::new() };
    // Cuts patterned round a pitch circle: the cut's name, how many in all, the axis.
    let mut patterns: Vec<(String, usize, [f64; 3], [f64; 3])> = Vec::new();
    if solid {
        let mut counts: HashMap<&str, u32> = HashMap::default();
        // (A turned part's one view shows no holes or pockets to cut: its inner lines are its
        // steps' edges.)
        if sheet.is_some() {
            made += cuts.len();
        }
        for cut in cuts.iter().filter(|_| turn.is_none()) {
            let Some(k) = steps.iter().position(|s| s.role == cut.role) else { continue };
            // A hole a note says is threaded: a point on its wall, halfway down, where the thread
            // is marked once the part is built.
            if let (Some(thread), Kind::Hole { diameter }, Some(view), Some((shown, along))) = (&cut.thread, &cut.kind, layout.view(cut.role), crate::features::axes(cut.role)) {
                let centre = cut.circle.map(|(c, _)| c).or_else(|| {
                    cut.entities.iter().find_map(|&e| match drawing.entities[e].shape {
                        Shape::Circle { centre, .. } => Some(centre),
                        _ => None,
                    })
                });
                if let Some(c) = centre {
                    let w = crate::features::world(view, [c[0] + diameter / 2.0, c[1]]);
                    let mut at = [0.0; 3];
                    at[shown[0].index()] = w[0] * scale;
                    at[shown[1].index()] = w[1] * scale;
                    at[along.index()] = (cut.depth[0] + cut.depth[1]) / 2.0 * scale;
                    threads.push((thread.clone(), at));
                    // Patterned round a pitch circle: each copy's wall too, turned round its centre.
                    if let Some((count, centre)) = cut.pattern {
                        let o = crate::features::world(view, centre);
                        let (ox, oy) = (o[0] * scale, o[1] * scale);
                        let (dx, dy) = (at[shown[0].index()] - ox, at[shown[1].index()] - oy);
                        for k in 1..count {
                            let t = std::f64::consts::TAU * k as f64 / count as f64;
                            let mut p = at;
                            p[shown[0].index()] = ox + dx * t.cos() - dy * t.sin();
                            p[shown[1].index()] = oy + dx * t.sin() + dy * t.cos();
                            threads.push((thread.clone(), p));
                        }
                    }
                }
            }
            // (Sheet metal's base leaves its holes out: nothing to cut. Its threads, marked while
            // it is unfolded, are where the drawing has them.)
            if sheet.is_some() {
                // Holes drawn once round a pitch circle: each copy's circle on the sketch, which
                // the base leaves out as it does the holes drawn.
                if let (Some((count, origin)), Kind::Hole { diameter }) = (cut.pattern, &cut.kind) {
                    let centre = cut.circle.map(|(c, _)| c).or_else(|| {
                        cut.entities.iter().find_map(|&e| match drawing.entities[e].shape {
                            Shape::Circle { centre, .. } => Some(centre),
                            _ => None,
                        })
                    });
                    if let Some(c) = centre {
                        let (dx, dy) = (c[0] - origin[0], c[1] - origin[1]);
                        for n in 1..count {
                            let a = std::f64::consts::TAU * n as f64 / count as f64;
                            let p = [origin[0] + dx * a.cos() - dy * a.sin(), origin[1] + dx * a.sin() + dy * a.cos()];
                            let at = steps[k].placement.place(p);
                            let r = diameter / 2.0 * steps[k].placement.scale;
                            steps[k].sketch.circle(at, r, false);
                        }
                    }
                }
                continue;
            }
            // A circle no line draws (a counterbore only a note gives): drawn on the view's
            // sketch for this cut.
            let drawn_circle: Vec<String> = cut
                .circle
                .and_then(|(c, d)| {
                    let at = steps[k].placement.place(c);
                    let r = d / 2.0 * steps[k].placement.scale;
                    steps[k].sketch.circle(at, r, false)
                })
                .into_iter()
                .collect();
            let of = |entities: &[usize]| -> Vec<String> {
                entities.iter().flat_map(|e| steps[k].sketch.of_entity.get(e).cloned().unwrap_or_default()).collect()
            };
            // Bosses made round, where the view's other lines run into a boss's circle: the cut
            // taken from the view's outline would leave what they close off against the circle
            // standing (the floor of a notch behind the boss). So everything at their height but
            // the bosses, from a sketch of its own: a frame round the view with the bosses'
            // circles in it (the frame's region less the circles inside it). That sketch has no
            // dimensions: a dimension moving a boss does not move its circle there, so it is only
            // for these; a boss whose circle nothing runs into is cut from the view's outline,
            // which follows the dimensions.
            if matches!(cut.kind, Kind::AroundBosses { .. }) && runs_into(drawing, &cut.entities, &cut.inner.concat()) {
                let view = &steps[k].placement;
                let placement = Placement { extent: view.extent, role: view.role, scale: view.scale };
                let mut own = sketch(drawing, &cut.inner.concat(), &placement);
                let [lo, hi] = view.extent;
                let m = 0.05 * (hi[0] - lo[0]).max(hi[1] - lo[1]) + 1.0;
                let corners = [[lo[0] - m, lo[1] - m], [hi[0] + m, lo[1] - m], [hi[0] + m, hi[1] + m], [lo[0] - m, hi[1] + m]];
                let frame: Vec<String> = (0..4).filter_map(|i| own.line(placement.place(corners[i]), placement.place(corners[(i + 1) % 4]), false)).collect();
                if frame.len() != 4 || own.curves.len() <= 4 {
                    continue;
                }
                let n = counts.entry("Round bosses").or_insert(0);
                *n += 1;
                extrudes.push(Extrude {
                    taper: 0.0,
                    name: format!("Round bosses {n}"),
                    operation: "cut",
                    step: steps.len(),
                    curves: vec![frame],
                    distance: (cut.depth[1] - cut.depth[0]) * scale,
                    start: cut.depth[0] * scale,
                    through: None,
                    along: axes(cut.role).and_then(|(_, along)| [x, y, z][along_index(along)].map(|size| (along, size * scale))),
                });
                steps.push(Step { role: cut.role, plane: plane(cut.role), sketch: own, placement, cut_only: Some(format!("Round bosses {n}")) });
                made += 1;
                continue;
            }
            let outer = if drawn_circle.is_empty() { of(&cut.entities) } else { drawn_circle };
            if outer.is_empty() {
                continue;
            }
            // The loop's own region, and the regions of the loops inside it, so a loop with
            // another inside cuts the whole shape.
            // (A round-boss cut's inner loops are its bosses' circles, which it leaves; the view's
            // other loops outside them it cuts.)
            let inner: &[Vec<usize>] = if let Kind::AroundBosses { others, .. } = &cut.kind { others } else { &cut.inner };
            let curves: Vec<Vec<String>> = std::iter::once(outer).chain(inner.iter().map(|e| of(e)).filter(|c| !c.is_empty())).collect();
            let what = match &cut.kind {
                Kind::Hole { .. } => "Hole",
                Kind::Pocket { .. } => "Pocket",
                Kind::Cutout { .. } => "Cutout",
                Kind::Countersink { .. } => "Countersink",
                Kind::AroundBosses { .. } => "Round bosses",
            };
            let n = counts.entry(what).or_insert(0);
            *n += 1;
            // Equally spaced on a pitch circle, the others not drawn: patterned round its centre.
            if let (Some((count, centre)), Some(view), Some((shown, along))) = (cut.pattern, layout.view(cut.role), axes(cut.role)) {
                let w = crate::features::world(view, centre);
                let mut origin = [0.0; 3];
                origin[shown[0].index()] = w[0] * scale;
                origin[shown[1].index()] = w[1] * scale;
                let mut dir = [0.0; 3];
                dir[along.index()] = 1.0;
                patterns.push((format!("{what} {n}"), count, origin, dir));
                made += count - 1;
            }
            extrudes.push(Extrude {
                taper: cut.taper,
                name: format!("{what} {n}"),
                operation: "cut",
                step: k,
                curves,
                distance: (cut.depth[1] - cut.depth[0]) * scale,
                start: cut.depth[0] * scale,
                through: if cut.through { axes(cut.role).map(|(_, along)| along) } else { None },
                along: axes(cut.role).and_then(|(_, along)| [x, y, z][along_index(along)].map(|size| (along, size * scale))),
            });
            made += 1;
        }
    }

    // The drawing's dimensions, each on the sketch of the view it is drawn on. Their parameters
    // are named first, d1 on, and the extrudes' after them.
    let mut placed = Vec::new();
    let mut dim_params: Vec<(usize, String)> = Vec::new();
    let mut unplaced = Vec::new();
    let mut next_param = 0u32;
    // What each placed across or up dimension sizes: the world axis, its value in mm, its
    // parameter, the view it is on, and where it runs along that axis (mm from the part's
    // lowest side).
    let mut sizes: Vec<(Axis, f64, String, Role, [f64; 2])> = Vec::new();
    // A plate's thickness is a parameter of its own, which its extrude and through cuts follow.
    let thickness = layout.thickness.filter(|_| solid && layout.flat()).map(|(t, _)| t * scale);
    if let Some(t) = thickness {
        sizes.push((Axis::Z, t, "thickness".into(), Role::Other, [0.0, t]));
    }
    // Angle dimensions placed: the angle in degrees and its parameter.
    let mut angles: Vec<(f64, String)> = Vec::new();
    // Diameters and radii placed: the view, the circle's centre and radius on its sketch, and
    // the parameter as a diameter (an expression for a radius).
    let mut rounds: Vec<(Role, Point, f64, String)> = Vec::new();
    // Diameters given straight across a side view (a boss's or a bore's sides): the axis, value,
    // parameter, view and span, as `sizes`.
    let mut across: Vec<(Axis, f64, String, Role, [f64; 2])> = Vec::new();
    let mut corners: Vec<usize> = Vec::new();
    for (i, entity) in drawing.entities.iter().enumerate() {
        let Shape::Dimension { kind, value, text, from, to, angle, lines, .. } = &entity.shape else { continue };
        if *kind == DimensionKind::Angular {
            let (Some(lines), Some(degrees)) = (lines, dimension_value(*value, text.as_deref())) else {
                unplaced.push((i, "the file does not say which lines it measures"));
                continue;
            };
            let mut done = false;
            // A scan's line ends can be off its view's box by a little.
            let slack = 3.0 * drawing.precision;
            for step in steps.iter_mut().filter(|st| st.cut_only.is_none()) {
                if !lines.iter().flatten().all(|p| step.placement.holds_within(*p, slack)) {
                    continue;
                }
                let placed_lines = lines.map(|pair| pair.map(|p| step.placement.place(p)));
                let param = format!("d{}", next_param + 1);
                if step.sketch.angle(placed_lines, degrees, &param, slack * scale) {
                    next_param += 1;
                    dim_params.push((i, param.clone()));
                    angles.push((degrees, param));
                    done = true;
                    break;
                }
            }
            if done { placed.push(i) } else { unplaced.push((i, "no sketch has both of the lines it measures")) }
            continue;
        }
        if !matches!(kind, DimensionKind::Linear | DimensionKind::Aligned | DimensionKind::Diameter | DimensionKind::Radius) {
            unplaced.push((i, "ordinate dimensions are not placed yet"));
            continue;
        }
        let Some(value) = dimension_value(*value, text.as_deref()) else {
            unplaced.push((i, "its value could not be read"));
            continue;
        };
        let (Some(from), Some(to)) = (from, to) else {
            unplaced.push((i, "the file does not say what it measures"));
            continue;
        };
        if *kind == DimensionKind::Radius && from == to {
            corners.push(i);
            continue;
        }
        let value = (value * scale * 1e6).round() / 1e6;
        // How far a scan's dimension may land from the point it measures to: its ends are found
        // on the unrounded lines, the part's points were rounded since.
        let slack = 3.0 * drawing.precision * scale;
        let mut why = "it measures to a point no sketch has, such as the middle of an edge";
        let mut done = false;
        let mut tried = false;
        // A CAD drawing's dimension can measure from points rounded off (every coordinate to 0.1,
        // say, where the edge is at 39.74): it lands within half that rounding of the edge.
        let rounded = rounding(&[*from, *to]).map_or(0.0, |r| r / 2.0 * scale);
        // First on the sketch of the view both its ends are on; then, for an across or up
        // dimension one end of which is off to the side of a view (its extension line drawn out
        // past the outline, from a centre line or an edge), on that view.
        'passes: for pass in [false, true] {
        for step in steps.iter_mut().filter(|st| st.cut_only.is_none()) {
            let (from, to) = if !pass {
                if !step.placement.holds(*from) || !step.placement.holds(*to) {
                    continue;
                }
                (*from, *to)
            } else {
                match step.placement.beside(*kind, *angle, *from, *to, slack) {
                    Some(ends) => ends,
                    None => continue,
                }
            };
            let (a, b) = (step.placement.place(from), step.placement.place(to));
            tried = true;
            let param = format!("d{}", next_param + 1);
            let before = step.sketch.dimensions.len();
            let slack = slack.max(rounded);
            let result = step.sketch.dimension(*kind, a, b, *angle, value, &param, slack);
            if matches!(result, Ok(None)) && step.sketch.dimensions.len() > before && matches!(kind, DimensionKind::Diameter | DimensionKind::Radius) {
                let d = |p: Point, q: Point| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt();
                let (centre, radius, as_diameter) = if *kind == DimensionKind::Diameter {
                    ([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0], d(a, b) / 2.0, param.clone())
                } else {
                    (a, d(a, b), format!("2 * {param}"))
                };
                rounds.push((step.role, centre, radius, as_diameter));
            }
            match result {
                Ok(Some((ax, lo, hi))) => {
                    next_param += 1;
                    dim_params.push((i, param.clone()));
                    if let Some((shown, _)) = axes(step.role) {
                        let s = sign(step.role, shown[ax]);
                        let (a, b) = (s * lo, s * hi);
                        if text.as_deref().is_some_and(|t| t.contains('Ø')) {
                            across.push((shown[ax], value, param.clone(), step.role, [a.min(b), a.max(b)]));
                        }
                        sizes.push((shown[ax], value, param, step.role, [a.min(b), a.max(b)]));
                    }
                    done = true;
                    break 'passes;
                }
                Ok(None) => {
                    next_param += 1;
                    dim_params.push((i, param.clone()));
                    done = true;
                    break 'passes;
                }
                Err(Some(reason)) => why = reason,
                Err(None) => {}
            }
        }
        }
        if !done && !tried {
            why = "it is not on any of the views used (on a detail, a pictorial, a view not used or off to the side)";
        }
        if done { placed.push(i) } else { unplaced.push((i, why)) }
    }

    // A dimension on one view goes on the other views that show the same span (the same two
    // levels along the same axis), as the expression naming it, so changing it changes them all.
    // Where another view has its own dimension of that span, that one becomes the expression.
    let full = [x, y, z].map(|v| v.map(|v| v * scale));
    let mut linked_sizes = 0;
    let mut linked_sizes_across = 0;
    let mut derived: Vec<String> = Vec::new();
    for (axis, value, param, role, span) in sizes.clone() {
        if derived.contains(&param) {
            continue;
        }
        let whole = full[along_index(axis)].is_some_and(|size| span[0].abs() <= 1e-3 && (span[1] - size).abs() <= 1e-3);
        for step in steps.iter_mut().filter(|st| st.role != role && st.cut_only.is_none()) {
            let Some((shown, _)) = axes(step.role) else { continue };
            let Some(ax) = shown.iter().position(|&a| a == axis) else { continue };
            let s = sign(step.role, axis);
            let (lo, hi) = ((s * span[0]).min(s * span[1]), (s * span[0]).max(s * span[1]));
            if let Some(own) = step.sketch.tie(ax, lo, hi, &param) {
                derived.push(own);
                linked_sizes += 1;
                continue;
            }
            if step.sketch.spanned(ax, lo, hi) {
                continue;
            }
            // A span other than the whole part's only where the other view has an edge at each
            // end: the same feature seen from the side.
            if !whole && !step.sketch.edges_at(ax, lo, hi) {
                continue;
            }
            let name = format!("d{}", next_param + 1);
            if step.sketch.link(ax, lo, hi, value, &name, &param) {
                next_param += 1;
                linked_sizes += 1;
            }
        }
    }
    // A diameter given straight across a side view drives the circle it is the width of in
    // another view (the same size, spanning the same levels): the circle's diameter is that
    // parameter, and so (below) the circle drives the sides in the other views as well.
    for (axis, value, param, role, span) in across {
        let mut driven = false;
        for step in steps.iter_mut().filter(|st| st.role != role) {
            let Some((shown, _)) = axes(step.role) else { continue };
            let Some(k) = shown.iter().position(|&a| a == axis) else { continue };
            let s = sign(step.role, axis);
            let slack = 3.0 * drawing.precision * scale + 1e-3;
            let found = step.sketch.round.iter().copied().find(|&(pc, r, _)| {
                let c = step.sketch.pos[pc][k];
                let (a, b) = (s * (c - r), s * (c + r));
                (2.0 * r - value).abs() <= slack && (a.min(b) - span[0]).abs() <= slack && (a.max(b) - span[1]).abs() <= slack
            });
            let Some((pc, r, curve)) = found else { continue };
            if step.sketch.diameter_of(curve, value, &format!("d{}", next_param + 1), &param) {
                next_param += 1;
                linked_sizes_across += 1;
                driven = true;
                if step.cut_only.is_none() {
                    rounds.push((step.role, step.sketch.pos[pc], r, param.clone()));
                }
            }
        }
        // On its own view, the near side stays the circle's centre less half the diameter, so
        // the sides spread either side of the centre as the circle does.
        if driven {
            let (near, middle) = (span[0], (span[0] + span[1]) / 2.0);
            for step in steps.iter_mut().filter(|st| st.role == role && st.cut_only.is_none()) {
                let Some((shown, _)) = axes(step.role) else { continue };
                let Some(ax) = shown.iter().position(|&a| a == axis) else { continue };
                let s2 = sign(step.role, axis);
                let (from, to) = ((s2 * near).min(0.0), (s2 * near).max(0.0));
                // (Its other dimensions may touch both levels, each to a third: unlike in the
                // other views, check for one between these two.)
                if near > 1e-3 && !step.sketch.measures(ax, from, to) {
                    let name = format!("d{}", next_param + 1);
                    if step.sketch.link(ax, from, to, near, &name, &format!("{} - ({param}) / 2", number(middle))) {
                        next_param += 1;
                        linked_sizes_across += 1;
                    }
                }
            }
        }
    }
    linked_sizes += linked_sizes_across;
    // A cross hole's place along the part, placed on the view's sketch, places it on its own.
    for &(k, centre) in &crossing {
        for (axis, value, param, role, span) in sizes.clone() {
            if role != Role::Front {
                continue;
            }
            let Some((shown, _)) = axes(Role::Front) else { continue };
            let Some(ax) = shown.iter().position(|&a| a == axis) else { continue };
            let s = sign(Role::Front, axis);
            let (lo, hi) = ((s * span[0]).min(s * span[1]), (s * span[0]).max(s * span[1]));
            // (A dimension to the hole's centre, from a line of the part.)
            if (lo - centre[ax]).abs() > 1e-3 && (hi - centre[ax]).abs() > 1e-3 {
                continue;
            }
            let name = format!("d{}", next_param + 1);
            if steps[k].sketch.link(ax, lo, hi, value, &name, &param) {
                next_param += 1;
                linked_sizes += 1;
            }
        }
    }
    // A cross hole's diameter, placed on the view's sketch, drives its own sketch's circle.
    for &(k, centre) in &crossing {
        let found = rounds.iter().find(|(role, c, _, _)| *role == Role::Front && (c[0] - centre[0]).hypot(c[1] - centre[1]) < 1e-3).map(|(_, _, r, d)| (*r, d.clone()));
        let Some((r, diameter)) = found else { continue };
        let Some(&(_, _, curve)) = steps[k].sketch.round.first() else { continue };
        if steps[k].sketch.diameter_of(curve, 2.0 * r, &format!("d{}", next_param + 1), &diameter) {
            next_param += 1;
            linked_sizes += 1;
        }
    }
    // A circle's diameter drives the lines at its sides in the other views (a boss's or a hole's
    // sides), and keeps them either side of its centre.
    let radii: Vec<(Role, f64, String)> = rounds
        .iter()
        .map(|(role, _, radius, diameter)| (*role, *radius, diameter.strip_prefix("2 * ").map(str::to_string).unwrap_or_else(|| format!("{diameter} / 2"))))
        .collect();
    for (role, centre, radius, diameter) in rounds {
        let Some((shown, _)) = axes(role) else { continue };
        for (k, &axis) in shown.iter().enumerate() {
            let s = sign(role, axis);
            let (a, b) = (s * (centre[k] - radius), s * (centre[k] + radius));
            let (near, far) = (a.min(b), a.max(b));
            let middle = (near + far) / 2.0;
            for step in steps.iter_mut().filter(|st| st.role != role && st.cut_only.is_none()) {
                let Some((other, _)) = axes(step.role) else { continue };
                let Some(ax) = other.iter().position(|&o| o == axis) else { continue };
                let s2 = sign(step.role, axis);
                let (lo, hi) = ((s2 * near).min(s2 * far), (s2 * near).max(s2 * far));
                if !step.sketch.edges_at(ax, lo, hi) || step.sketch.spanned(ax, lo, hi) {
                    continue;
                }
                let (from, to) = ((s2 * near).min(0.0), (s2 * near).max(0.0));
                let place_side = near > 1e-3 && !step.sketch.spanned(ax, from, to);
                let name = format!("d{}", next_param + 1);
                if !step.sketch.link(ax, lo, hi, 2.0 * radius, &name, &diameter) {
                    continue;
                }
                next_param += 1;
                linked_sizes += 1;
                // Its near side from the part's lowest side: the centre less half the diameter.
                if place_side {
                    let name = format!("d{}", next_param + 1);
                    if step.sketch.link(ax, from, to, near, &name, &format!("{} - ({diameter}) / 2", number(middle))) {
                        next_param += 1;
                        linked_sizes += 1;
                    }
                }
            }
        }
    }

    // Write the features: each view's sketch, then the extrudes that make the solid, then the
    // cuts, all from the views' sketches.
    let mut params = Vec::new();
    if let Some(t) = thickness {
        params.push(json!({"expr": number(t), "model": true, "name": "thickness", "unit": "mm"}));
    }
    let mut features = Vec::new();
    let mut sketch_ids = Vec::new();
    let mut next_id = 1u32;
    let outline: Vec<usize> = (0..extrudes.len()).filter(|&e| extrudes[e].operation != "cut").collect();
    let cut_list: Vec<usize> = (0..extrudes.len()).filter(|&e| extrudes[e].operation == "cut").collect();
    let write_extrude = |e: &Extrude, sketch_id: u32, next_id: &mut u32, next_param: &mut u32, features: &mut Vec<Value>, linked: &mut usize| {
        *next_param += 1;
        let mut names = vec![format!("d{next_param}")];
        // Through the whole part: the dimension giving the part's size that way, if one does.
        let distance = e
            .through
            .and_then(|ax| sizes.iter().find(|(a, v, _, _, _)| *a == ax && (v - e.distance).abs() < 1e-6))
            .map(|(_, _, p, _, _)| {
                *linked += 1;
                p.clone()
            })
            .unwrap_or_else(|| number(e.distance));
        // A cut that is not through: its depth is the dimension of that size along its axis, if
        // the drawing has one, and when it reaches the far face, it starts at the part's size
        // there less that depth, so both follow when either changes.
        let size_named = |v: f64, ax: Axis| sizes.iter().find(|(a, w, _, _, _)| *a == ax && (w - v).abs() < 1e-6).map(|(_, _, p, _, _)| p.clone());
        let mut distance = distance;
        let mut start = number(e.start);
        if e.through.is_none() {
            if let Some((ax, full)) = e.along {
                let named_ends = (e.start > 1e-6).then(|| size_named(e.start, ax).zip(size_named(e.start + e.distance, ax))).flatten();
                let mut start_named = false;
                if let Some(name) = size_named(e.distance, ax) {
                    distance = name;
                    *linked += 1;
                } else if let Some((from, to)) = named_ends {
                    // No dimension of its own length, but both its ends are dimensioned (a boss
                    // from the plate's top face to the boss's top): it runs between them.
                    start = from.clone();
                    distance = format!("{to} - {from}");
                    start_named = true;
                    *linked += 2;
                }
                if !start_named && e.start > 1e-6 && (e.start + e.distance - full).abs() < 1e-6 {
                    if let Some(whole) = size_named(full, ax) {
                        start = format!("{whole} - {distance}");
                        *linked += 1;
                    }
                }
            }
        }
        // A view's intersect runs 10 mm past the part at each end: its caps on the part's own
        // faces would be coincident faces, which the kernel names by whichever it meets first, so
        // a fillet's edge picked on one face is lost when a size change makes the other win (and
        // a scan's views, a millimetre apart, re-solve a millimetre or so off one another). The
        // other two views' outlines bound the part that way too, so the part is the same.
        let overshoot = e.operation == "intersect" && e.start.abs() < 1e-6;
        if overshoot {
            distance = format!("{distance} + 20");
        }
        let mut extent = json!({"convention": "total_distance", "direction": "positive", "distance": distance});
        if overshoot {
            extent["start_offset"] = json!("-10");
            *next_param += 1;
            names.push(format!("d{next_param}"));
        }
        // A cut that starts inside the part starts this far along the plane's normal; the
        // offset is a parameter of its own. (One that starts behind the plane: a turned part's
        // cross hole, from one side of the centre line to the other.)
        if e.start > 1e-6 || (e.start < -1e-6 && !overshoot) {
            extent["start_offset"] = json!(start);
            *next_param += 1;
            names.push(format!("d{next_param}"));
        }
        // Sides drafted out (a countersink's cone): the angle is a parameter of its own too. When
        // the drawing dimensions the cone's included angle, the draft is half of it.
        if e.taper.abs() > 1e-9 {
            let sign = if e.taper < 0.0 { "-" } else { "" };
            let taper = angles
                .iter()
                .find(|(deg, _)| (deg - 2.0 * e.taper.abs()).abs() < 1e-6)
                .map(|(_, p)| {
                    *linked += 1;
                    format!("{sign}{p} / 2")
                })
                .unwrap_or_else(|| number(e.taper));
            extent["taper"] = json!(taper);
            *next_param += 1;
            names.push(format!("d{next_param}"));
        }
        let profiles = if e.curves.is_empty() { json!({"type": "all"}) } else { json!({"loops": e.curves, "type": "curves"}) };
        let mut feature = json!({
            "extent": extent,
            "id": *next_id,
            "name": e.name,
            "operation": e.operation,
            "param_names": names,
            "profiles": profiles,
            "sketch": sketch_id,
            "suppressed": false,
            "type": "extrude",
        });
        if e.operation == "new_body" {
            feature["body_names"] = json!([body_name(name)]);
        }
        *next_id += 1;
        features.push(feature);
    };
    let mut linked = 0;
    // (A drawing traced from pixels or a page's curves, whose rounds are where the ink was, not
    // where their tangencies put them: their levels are held too.)
    let traced = drawing.precision > 0.0;
    let role_of: Vec<Role> = steps.iter().map(|st| st.role).collect();
    for (k, step) in steps.into_iter().enumerate() {
        let sketch_id = next_id;
        next_id += 1;
        features.push(json!({
            "id": sketch_id,
            "name": step.cut_only.clone().map(|n| format!("{n} sketch")).unwrap_or_else(|| format!("{} view", capitalised(step.role.name()))),
            "plane": {"name": step.plane, "type": "origin"},
            // (The Front plane's sketch y is -Z: down the part.)
            "sketch": step.sketch.finish(&mut params, [true, step.role != Role::Front], traced),
            "suppressed": false,
            "type": "sketch",
        }));
        sketch_ids.push(sketch_id);
        for &e in outline.iter().filter(|&&e| extrudes[e].step == k) {
            if let (Some((axis, picks)), Role::Front) = (&turn, role_of[k]) {
                next_param += 1;
                features.push(json!({
                    "angle": "360 deg",
                    "axis": {"curve": axis, "sketch": sketch_id, "type": "sketch_line"},
                    "id": next_id,
                    "name": "Front view turned",
                    "operation": "new_body",
                    "param_names": [format!("d{next_param}")],
                    "profiles": {"points": picks, "type": "points"},
                    "sketch": sketch_id,
                    "suppressed": false,
                    "type": "revolve",
                    "body_names": [body_name(name)],
                }));
                next_id += 1;
                continue;
            }
            if let (Some((outer, bends)), Role::Top) = (&sheet, role_of[k]) {
                features.push(json!({
                    "body_names": [body_name(name)],
                    "id": next_id,
                    "name": "Top view sheet",
                    "profiles": {"loops": [outer], "type": "curves"},
                    "rule": "Sheet",
                    "sketch": sketch_id,
                    "suppressed": false,
                    "type": "sheet_base",
                }));
                next_id += 1;
                let view = layout.view(Role::Top).expect("the plate's view");
                for (n, (curve, bend)) in bends.iter().enumerate() {
                    let at = |p: Point| {
                        let w = crate::features::world(view, p);
                        [w[0] * scale, w[1] * scale, 0.0]
                    };
                    next_param += 1;
                    let mut fold = json!({
                        "a": at(bend.a),
                        "angle": format!("{} deg", bend.angle),
                        "b": at(bend.b),
                        "curve": curve,
                        "id": next_id,
                        "name": format!("Bend {}", n + 1),
                        "param_names": [format!("d{next_param}")],
                        "position": "centerline",
                        "sketch": sketch_id,
                        "suppressed": false,
                        "type": "sheet_fold",
                    });
                    if !bend.up {
                        fold["flip"] = json!(true);
                    }
                    // (Its own radius, where its note gives one; else the rule's.)
                    if let Some(r) = bend.radius {
                        fold["radius"] = json!(format!("{} mm", r * scale));
                    }
                    features.push(fold);
                    next_id += 1;
                }
                // Countersinks (the base leaves the holes out, so nothing else cuts them): each a
                // chamfer on its hole's top edge, made while the sheet is unfolded, where every
                // hole is where the drawing has it, then folded back up.
                let circle_of = |c: &Cut| {
                    c.circle.or_else(|| {
                        c.entities.iter().find_map(|&e| match drawing.entities[e].shape {
                            Shape::Circle { centre, radius } => Some((centre, 2.0 * radius)),
                            _ => None,
                        })
                    })
                };
                let t = layout.thickness.map(|(t, _)| t * scale);
                let sinks: Vec<([f64; 3], f64, f64)> = cuts
                    .iter()
                    .filter_map(|c| match c.kind {
                        Kind::Countersink { diameter, angle } => Some((c, diameter, angle)),
                        _ => None,
                    })
                    .filter_map(|(c, diameter, angle)| {
                        let (centre, _) = circle_of(c)?;
                        // Its hole: the cut round the same centre, smaller.
                        let hole = cuts.iter().filter(|h| matches!(h.kind, Kind::Hole { .. })).filter_map(circle_of).filter(|(hc, d)| (hc[0] - centre[0]).hypot(hc[1] - centre[1]) < 1e-3 * diameter.max(1.0) && *d < diameter).map(|(_, d)| d).next()?;
                        let w = crate::features::world(view, centre);
                        // (A point on the edge off the hole's seam, at 45°: on the seam, once the
                        // thickness changes and the point is no longer on the edge, the app takes
                        // the seam's edge, which cannot be cut.)
                        let r = hole / 2.0 * scale * std::f64::consts::FRAC_1_SQRT_2;
                        let edge = [w[0] * scale + r, w[1] * scale + r, t?];
                        Some((edge, (diameter - hole) / 2.0 * scale, angle))
                    })
                    .collect();
                if !sinks.is_empty() {
                    features.push(json!({"type": "sheet_unfold", "id": next_id, "name": "Unfold", "suppressed": false}));
                    next_id += 1;
                    for (n, (edge, width, angle)) in sinks.iter().enumerate() {
                        let mut chamfer = json!({"distance": format!("{width}"), "edges": [edge], "id": next_id, "name": format!("Countersink {}", n + 1), "suppressed": false, "type": "chamfer"});
                        // (Its cone's side, from the face: square to it less half the angle.)
                        if (angle - 90.0).abs() > 1e-6 {
                            chamfer["angle"] = json!(format!("{} deg", 90.0 - angle / 2.0));
                        }
                        features.push(chamfer);
                        next_id += 1;
                    }
                    features.push(json!({"type": "sheet_unfold", "id": next_id, "name": "Fold back up", "refold": true, "suppressed": false}));
                    next_id += 1;
                }
                continue;
            }
            write_extrude(&extrudes[e], sketch_id, &mut next_id, &mut next_param, &mut features, &mut linked);
        }
    }
    for &e in &cut_list {
        let sketch_id = sketch_ids[extrudes[e].step];
        write_extrude(&extrudes[e], sketch_id, &mut next_id, &mut next_param, &mut features, &mut linked);
    }
    for (n, (cut, count, origin, dir)) in patterns.iter().enumerate() {
        let Some(id) = features.iter().find(|f| f["name"] == cut.as_str()).and_then(|f| f["id"].as_u64()) else { continue };
        features.push(json!({
            "features": [id],
            "id": next_id,
            "name": format!("Pitch circle {}", n + 1),
            "param_names": [format!("d{}", next_param + 1), format!("d{}", next_param + 2)],
            "pattern": {"angle": "360 deg", "axis": dir, "count": count.to_string(), "origin": origin, "type": "circular"},
            "suppressed": false,
            "type": "pattern",
        }));
        next_param += 2;
        next_id += 1;
    }

    let mut design = json!({
        "features": features,
        "format": FORMAT,
        "name": name,
        "next_component_color_index": 0,
        "next_id": next_id,
        "params": params,
        "reserved_body_names": if outline.is_empty() { json!([]) } else { json!([body_name(name)]) },
        "units": "mm",
    });
    // A sheet metal part's rule: the plate's thickness, and a bend radius of the thickness for
    // the bends whose notes give none.
    let folds = sheet.as_ref().map_or(0, |(_, b)| b.len());
    if sheet.is_some() {
        let radius = "thickness";
        design["sheet"] = json!({"active": "Sheet", "rules": [{
            "bend_radius": radius,
            "corner_relief": "Thickness * 4.0",
            "corner_relief_shape": "notch",
            "gap": "Thickness",
            "hem_gap": "0.01 mm",
            "k_factor": "0.44",
            "name": "Sheet",
            "relief_depth": "Thickness * 0.5",
            "relief_width": "Thickness",
            "thickness": "thickness",
        }]});
    }
    Built { design, sketched, solid, folds, cuts: made, placed, unplaced, params: dim_params, linked: linked + linked_sizes, fillets: Vec::new(), radii, corners, turned: solid && turn.is_some(), threads, threads_marked: Vec::new() }
}

/// How to turn a turned part's view about its centre line `axis` (drawing units): a point to
/// pick its half by, to one side of the centre line midway between the end faces (the first and
/// last visible lines crossing it), in the material there (past a bore's hidden wall, if the
/// first line above the centre line is one); the visible lines crossing it between them (the
/// steps' and chamfers' edges), which are made construction so the half is one region; and the
/// hidden lines, made real so a bore drawn hidden along the centre line is a region of its own,
/// left out. None where fewer than two lines cross it, or nothing is above it there.
fn turn_picks(drawing: &Drawing, view: &crate::views::View, axis: [Point; 2]) -> Option<(Point, Vec<usize>, Vec<usize>)> {
    let [p, q] = axis;
    let (k, at) = if (p[1] - q[1]).abs() < (p[0] - q[0]).abs() { (1, p[1]) } else { (0, p[0]) };
    let along = 1 - k;
    let half = (if k == 1 { geom::height(view.extent) } else { geom::width(view.extent) }) / 2.0;
    let tol = 1e-3 * 2.0 * half + 1e-9;
    let mut cross: Vec<(f64, usize)> = Vec::new();
    let mut hidden: Vec<usize> = Vec::new();
    for &i in &view.entities {
        let e = &drawing.entities[i];
        if e.style == Style::Hidden {
            hidden.push(i);
        }
        if e.style != Style::Solid {
            continue;
        }
        for seg in geom::segments(&e.shape) {
            for w in seg.windows(2) {
                let (s0, s1) = (w[0][k] - at, w[1][k] - at);
                if (s0 > tol && s1 > tol) || (s0 < -tol && s1 < -tol) || (s0.abs() <= tol && s1.abs() <= tol) {
                    continue;
                }
                let t = if (s1 - s0).abs() < 1e-12 { 0.0 } else { (-s0 / (s1 - s0)).clamp(0.0, 1.0) };
                cross.push((w[0][along] + t * (w[1][along] - w[0][along]), i));
            }
        }
    }
    let lo = cross.iter().map(|c| c.0).fold(f64::MAX, f64::min);
    let hi = cross.iter().map(|c| c.0).fold(f64::MIN, f64::max);
    if cross.len() < 2 || hi - lo <= tol {
        return None;
    }
    let mut inner: Vec<usize> = Vec::new();
    for &(_, i) in &cross {
        let all_inside = cross.iter().filter(|c| c.1 == i).all(|c| c.0 > lo + tol && c.0 < hi - tol);
        if all_inside && !inner.contains(&i) {
            inner.push(i);
        }
    }
    // Up from the centre line midway: the lines met, nearest first, visible or hidden.
    let mid = (lo + hi) / 2.0;
    let mut up: Vec<(f64, bool)> = Vec::new();
    for &i in &view.entities {
        let e = &drawing.entities[i];
        if !matches!(e.style, Style::Solid | Style::Hidden) {
            continue;
        }
        for seg in geom::segments(&e.shape) {
            for w in seg.windows(2) {
                let (a0, a1) = (w[0][along] - mid, w[1][along] - mid);
                if (a0 > 0.0 && a1 > 0.0) || (a0 < 0.0 && a1 < 0.0) || (a1 - a0).abs() < 1e-12 {
                    continue;
                }
                let t = -a0 / (a1 - a0);
                let h = w[0][k] + t * (w[1][k] - w[0][k]) - at;
                if h > tol {
                    up.push((h, e.style == Style::Hidden));
                }
            }
        }
    }
    up.sort_by(|a, b| a.0.total_cmp(&b.0));
    let height = match up.as_slice() {
        [(h0, true), (h1, _), ..] => (h0 + h1) / 2.0,
        [(h0, false), ..] => h0 / 2.0,
        _ => return None,
    };
    let mut c = [0.0; 2];
    c[along] = mid;
    c[k] = at + height;
    Some((c, inner, hidden))
}

/// Which way a sketch's axis runs against the world axis it shows: the Front plane's sketch y is
/// -Z; every other axis runs the same way.
fn sign(role: Role, axis: Axis) -> f64 {
    if role == Role::Front && axis == Axis::Z { -1.0 } else { 1.0 }
}

fn plane(role: Role) -> &'static str {
    match role {
        Role::Front => "XZ",
        Role::Top | Role::Bottom => "XY",
        _ => "YZ",
    }
}

fn along_index(axis: Axis) -> usize {
    match axis {
        Axis::X => 0,
        Axis::Y => 1,
        Axis::Z => 2,
    }
}

/// A dimension's value in drawing units: the number its text gives, when the drafter typed one
/// over the measurement, else what it measures. "<>" in a text stands for the measurement. A
/// count in front ("2X", "4 X", "6x") is not the size, and symbols (Ø, %%c, R) and words after
/// it ("THRU", "B.C.") are not part of it.
pub fn dimension_value(measured: Option<f64>, text: Option<&str>) -> Option<f64> {
    let Some(text) = text.filter(|t| !t.contains("<>")) else { return measured.filter(|v| *v > 0.0) };
    // MTEXT formatting codes: "\A1;" and the like, and "\P" or "\X" line breaks; the size is on
    // the first line.
    let mut plain = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('P') | Some('X') => break,
                Some(_) => {
                    // Skip a code up to its ";", if it has one before the next space.
                    let rest: String = chars.clone().take_while(|c| *c != ' ').collect();
                    if let Some(end) = rest.find(';') {
                        for _ in 0..=end {
                            chars.next();
                        }
                    }
                }
                None => break,
            }
        } else if c != '{' && c != '}' {
            plain.push(c);
        }
    }
    let mut t = plain.trim().to_string();
    // A count in front: digits, then X or × (spaces either side), then more text.
    let lower = lower_aligned(&t);
    let digits = lower.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let rest = lower[digits..].trim_start();
        if (rest.starts_with('x') || rest.starts_with('×')) && rest.chars().nth(1).is_some_and(|c| c == ' ' || c == '%' || c == 'ø' || c == 'r' || c == '.' || c.is_ascii_digit()) {
            let skip = t.len() - rest.len() + rest.chars().next().unwrap().len_utf8();
            t = t[skip..].trim_start().to_string();
        }
    }
    // A count joined by a dash, as Japanese and Chinese drawings write it: "2-Ø10", "8-R2", "4-M6".
    // (Not a fraction's "1-1/2": a sign or a letter follows the dash.)
    {
        let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 {
            let rest = t[digits..].trim_start();
            if let Some(after) = rest.strip_prefix('-') {
                let after = after.trim_start();
                let upper = after.to_uppercase();
                if ["R", "Ø", "⌀", "%%C", "M", "DIA", "PHI", "Φ"].iter().any(|k| upper.starts_with(k)) && after.chars().any(|c| c.is_ascii_digit()) {
                    t = after.to_string();
                }
            }
        }
    }
    // A count in words in front: "4 OFF Ø6", "4 HOLES Ø6", "2 PLCS R3", the size after it.
    let lower = lower_aligned(&t);
    let digits = lower.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let rest = lower[digits..].trim_start();
        let word: String = rest.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
        let after = rest[word.len()..].trim_start_matches(|c: char| c == '.' || c == ' ' || c == '-');
        if ["off", "holes", "hole", "plcs", "plc", "places", "pl"].contains(&word.as_str()) && after.chars().any(|c| c.is_ascii_digit()) {
            t = t[t.len() - after.len()..].to_string();
        }
    }
    // (A fraction, "3/8", or limits, "25.1/24.9", are read whole.)
    let start = t.find(|c: char| c.is_ascii_digit() || c == '.');
    match start.and_then(|i| crate::geom::number_at(&t[i..])) {
        Some((v, _)) if v > 0.0 => Some(v),
        _ => measured.filter(|v| *v > 0.0),
    }
}

/// `s` in small letters, each character changed only where its small letter is one character as
/// many bytes long, so places in it are places in `s` (see `callouts::upper_aligned`).
fn lower_aligned(s: &str) -> String {
    s.chars()
        .map(|c| {
            let mut low = c.to_lowercase();
            match (low.next(), low.next()) {
                (Some(l), None) if l.len_utf8() == c.len_utf8() => l,
                _ => c,
            }
        })
        .collect()
}

/// The rounding a dimension's points show: 0.1 or 0.01, where every coordinate is a whole
/// multiple of it (to a millionth) and not all of ten times it. None for points not rounded so,
/// and for whole numbers (a drawing laid out on whole numbers is exact).
fn rounding(points: &[Point]) -> Option<f64> {
    let multiple = |step: f64| points.iter().flatten().all(|v| ((v / step).round() * step - v).abs() < 1e-6);
    [0.1, 0.01].into_iter().find(|&step| multiple(step) && !multiple(10.0 * step))
}

fn body_name(_file: &str) -> String {
    "Body1".into()
}

fn capitalised(word: &str) -> String {
    let mut c = word.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// A length as the design file writes it: a plain number in millimetres, without float noise.
pub fn number(mm: f64) -> String {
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

    /// Whether a point of the drawing is on this view (its box, with a little room).
    fn holds(&self, p: Point) -> bool {
        self.holds_within(p, 0.0)
    }

    /// Whether `p` is on the view, or within `slack` of its box.
    fn holds_within(&self, p: Point, slack: f64) -> bool {
        let [lo, hi] = self.extent;
        let room = (hi[0] - lo[0]).max(hi[1] - lo[1]) * 1e-3 + 1e-6 + slack;
        p[0] >= lo[0] - room && p[0] <= hi[0] + room && p[1] >= lo[1] - room && p[1] <= hi[1] + room
    }

    /// The ends of an across or up dimension moved onto this view, where one end is on it and
    /// the other is off to its side: level with the view, but out past it across the dimension
    /// (an extension line from a centre line or an edge, drawn out to where the dimension is).
    /// Such a dimension only fixes a difference along its own axis, so the end is moved across
    /// onto the view's box. Its end may be as far past the view along the dimension as a point
    /// may be from what it measures (`slack`, a scan's). None when it is not such a dimension, or both ends are on the view.
    fn beside(&self, kind: DimensionKind, angle: f64, from: Point, to: Point, slack: f64) -> Option<(Point, Point)> {
        if kind != DimensionKind::Linear {
            return None;
        }
        let turn = angle.rem_euclid(180.0);
        let ax = if turn < 1e-6 || turn > 180.0 - 1e-6 {
            0
        } else if (turn - 90.0).abs() < 1e-6 {
            1
        } else {
            return None;
        };
        let [lo, hi] = self.extent;
        let room = (hi[0] - lo[0]).max(hi[1] - lo[1]) * 1e-3 + 1e-6;
        let level = |p: Point| p[ax] >= lo[ax] - room - slack && p[ax] <= hi[ax] + room + slack;
        let (in_from, in_to) = (self.holds(from), self.holds(to));
        if in_from == in_to || !level(from) || !level(to) {
            return None;
        }
        let across = 1 - ax;
        let onto = |mut p: Point| {
            p[across] = p[across].clamp(lo[across], hi[across]);
            p
        };
        Some((onto(from), onto(to)))
    }

    /// Whether the placement mirrors the drawing, which turns arcs the other way.
    fn mirrors(&self) -> bool {
        matches!(self.role, Role::Front | Role::Bottom | Role::Left)
    }
}

/// A view's entities as a sketch: visible edges as curves, hidden and centre lines as
/// construction geometry, which is shown but takes no part in profiles.
fn sketch(drawing: &Drawing, entities: &[usize], placement: &Placement) -> Sketch {
    let mut s = Sketch::new();
    for &i in entities {
        let entity = &drawing.entities[i];
        let construction = entity.style != Style::Solid;
        let mut ids = Vec::new();
        match &entity.shape {
            Shape::Line { a, b } => ids.extend(s.line(placement.place(*a), placement.place(*b), construction)),
            Shape::Circle { centre, radius } => ids.extend(s.circle(placement.place(*centre), radius * placement.scale, construction)),
            Shape::Ellipse { centre, major, ratio } => {
                let end = placement.place([centre[0] + major[0], centre[1] + major[1]]);
                let minor = (major[0] * major[0] + major[1] * major[1]).sqrt() * ratio * placement.scale;
                ids.extend(s.ellipse(placement.place(*centre), end, minor, construction));
            }
            Shape::Arc { centre, radius, start, end } => {
                let at = |deg: f64| {
                    let r = deg.to_radians();
                    [centre[0] + radius * r.cos(), centre[1] + radius * r.sin()]
                };
                let (p0, p1) = (placement.place(at(*start)), placement.place(at(*end)));
                let c = placement.place(*centre);
                ids.extend(if placement.mirrors() { s.arc(c, p1, p0, construction) } else { s.arc(c, p0, p1, construction) });
            }
            Shape::Polyline { vertices, closed } => {
                let n = vertices.len();
                let count = if *closed { n } else { n.saturating_sub(1) };
                for k in 0..count {
                    let (p0, bulge) = vertices[k];
                    let p1 = vertices[(k + 1) % n].0;
                    if bulge.abs() < 1e-9 {
                        ids.extend(s.line(placement.place(p0), placement.place(p1), construction));
                    } else if let Some(c) = geom::bulge_centre(p0, p1, bulge) {
                        // A positive bulge turns counter-clockwise from p0 to p1.
                        let (a, b) = if (bulge > 0.0) != placement.mirrors() { (p0, p1) } else { (p1, p0) };
                        ids.extend(s.arc(placement.place(c), placement.place(a), placement.place(b), construction));
                    }
                }
            }
            Shape::Dimension { .. } | Shape::Text { .. } | Shape::Leader { .. } | Shape::Other(_) => {}
        }
        if !ids.is_empty() {
            s.of_entity.insert(i, ids);
        }
    }
    s.tangents();
    s.collinears();
    s.equals();
    s.on_edges();
    s.anchor();
    s
}

/// A sketch being written: points shared by the curves that meet at them, so profiles close.
struct Sketch {
    points: Vec<Value>,
    pos: Vec<Point>,
    at: HashMap<(i64, i64), usize>,
    curves: Vec<Value>,
    /// Circles and arcs by their centre point, with their radius and curve index.
    round: Vec<(usize, f64, usize)>,
    constraints: Vec<Value>,
    counters: HashMap<&'static str, u32>,
    /// Dimensions: the constraint without its id, its parameter's name, its value (mm, or
    /// radians for an angle), the expression it takes from another dimension or the angle in
    /// degrees, and the parameter's unit.
    dimensions: Vec<(Value, String, f64, Option<String>, &'static str)>,
    /// The curves each of the drawing's entities became, by entity index.
    of_entity: HashMap<usize, Vec<String>>,
    /// Parameters with no constraint of their own, that dimensions' expressions use: name, value.
    extra: Vec<(String, f64)>,
}

fn key(p: Point) -> (i64, i64) {
    ((p[0] * 1000.0).round() as i64, (p[1] * 1000.0).round() as i64)
}

impl Sketch {
    fn new() -> Sketch {
        let mut s = Sketch {
            points: Vec::new(),
            pos: Vec::new(),
            at: HashMap::default(),
            curves: Vec::new(),
            round: Vec::new(),
            constraints: Vec::new(),
            counters: HashMap::default(),
            dimensions: Vec::new(),
            of_entity: HashMap::default(),
            extra: Vec::new(),
        };
        s.points.push(json!({"fixed": true, "id": "origin", "pos": [0.0, 0.0]}));
        s.pos.push([0.0, 0.0]);
        s.at.insert((0, 0), 0);
        s
    }

    fn next(&mut self, kind: &'static str) -> u32 {
        let n = self.counters.entry(kind).or_insert(0);
        *n += 1;
        *n
    }

    /// The point at `p`, made if there is none there yet. Points within a micrometre are one.
    fn point(&mut self, p: Point, id: String) -> usize {
        let k = key(p);
        // The origin itself (index 0) is fixed and never a curve's end: a curve that starts on
        // it gets its own point, held there by a coincident constraint, as SolidCraft does.
        if let Some(&i) = self.at.get(&k).filter(|&&i| i != 0) {
            return i;
        }
        // Ends meant to meet that round to neighbouring micrometres (a line's end and the arc a
        // PDF's curve became, 0.8 µm apart) are one point too.
        let near = (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (k.0 + dx, k.1 + dy))).filter_map(|c| self.at.get(&c).copied()).filter(|&i| i != 0).map(|i| (i, (self.pos[i][0] - p[0]).hypot(self.pos[i][1] - p[1]))).filter(|&(_, d)| d <= 1.5e-3).min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = near {
            return i;
        }
        let i = self.points.len();
        self.points.push(json!({"fixed": false, "id": id, "pos": [p[0], p[1]]}));
        self.pos.push(p);
        self.at.insert(k, i);
        if k == (0, 0) {
            let n = self.next("k");
            self.constraints.push(json!({"id": format!("k{n}"), "p": 0, "q": i, "type": "coincident"}));
        }
        i
    }

    /// Holds curves that meet smoothly so: a line running along an arc where they share an end,
    /// or two arcs turning the same way through a shared end (to within about a hundredth of a
    /// degree, as an arc rebuilt from a PDF's curves is). SolidCraft does the same when you
    /// draw a fillet; without it, moving an edge bends a rounded corner out of shape.
    fn tangents(&mut self) {
        let ends = |c: &Value| -> Vec<usize> { ["a", "b"].iter().filter_map(|k| c[*k].as_u64().map(|v| v as usize)).collect() };
        let mut found = Vec::new();
        for (i, ci) in self.curves.iter().enumerate() {
            if ci["type"] != "arc" || ci["construction"] == true {
                continue;
            }
            let centre = self.pos[ci["c"].as_u64().unwrap() as usize];
            for (j, cj) in self.curves.iter().enumerate() {
                if j == i || cj["construction"] == true || !matches!(cj["type"].as_str(), Some("line") | Some("arc")) {
                    continue;
                }
                if cj["type"] == "arc" && j < i {
                    continue; // each pair of arcs once
                }
                for p in ends(ci).into_iter().filter(|p| ends(cj).contains(p)) {
                    let at = self.pos[p];
                    let r = [at[0] - centre[0], at[1] - centre[1]];
                    let smooth = if cj["type"] == "line" {
                        let other = ends(cj).into_iter().find(|&q| q != p).map(|q| self.pos[q]);
                        other.is_some_and(|o| {
                            let d = [o[0] - at[0], o[1] - at[1]];
                            let (ld, lr) = ((d[0] * d[0] + d[1] * d[1]).sqrt(), (r[0] * r[0] + r[1] * r[1]).sqrt());
                            ld > 0.0 && lr > 0.0 && (d[0] * r[0] + d[1] * r[1]).abs() < 2e-4 * ld * lr
                        })
                    } else {
                        let c2 = self.pos[cj["c"].as_u64().unwrap() as usize];
                        let r2 = [at[0] - c2[0], at[1] - c2[1]];
                        let (l1, l2) = ((r[0] * r[0] + r[1] * r[1]).sqrt(), (r2[0] * r2[0] + r2[1] * r2[1]).sqrt());
                        l1 > 0.0 && l2 > 0.0 && (r[0] * r2[1] - r[1] * r2[0]).abs() < 2e-4 * l1 * l2
                    };
                    if smooth {
                        found.push((i, j));
                    }
                }
            }
        }
        for (i, j) in found {
            let k = self.next("k");
            let (a, b) = if self.curves[j]["type"] == "line" { (j, i) } else { (i, j) };
            self.constraints.push(json!({"a": a, "b": b, "id": format!("k{k}"), "type": "tangent"}));
        }
    }

    /// Holds a curve's end on a straight outline edge it lies along (not at a corner): a line
    /// ending on another, such as a pocket's hidden side ending on the top face, so it follows
    /// the edge when a dimension moves it; or on a whole circle, as an edge run into a boss
    /// (meeting no other line there, the outline closes only through the circle).
    fn on_edges(&mut self) {
        let ends: Vec<usize> = {
            let mut v: Vec<usize> = self.curves.iter().flat_map(|c| ["a", "b"].iter().filter_map(|k| c[*k].as_u64().map(|x| x as usize)).collect::<Vec<_>>()).collect();
            v.sort_unstable();
            v.dedup();
            v
        };
        // Each curve's shape read once (a line by its ends, a whole circle by its centre and
        // radius; others none), and indexed by the cells of a coarse grid its box covers, so each
        // end looks only at the curves near it (a sheet's splines make thousands of lines).
        enum Edge {
            Line(usize, usize),
            Circle(usize, f64),
            None,
        }
        let edges: Vec<Edge> = self
            .curves
            .iter()
            .map(|c| {
                if c["construction"] == true {
                    return Edge::None;
                }
                match c["type"].as_str() {
                    Some("circle") => match (c["c"].as_u64(), c["r"].as_f64()) {
                        (Some(o), Some(r)) => Edge::Circle(o as usize, r),
                        _ => Edge::None,
                    },
                    Some("line") => match (c["a"].as_u64(), c["b"].as_u64()) {
                        (Some(a), Some(b)) => Edge::Line(a as usize, b as usize),
                        _ => Edge::None,
                    },
                    _ => Edge::None,
                }
            })
            .collect();
        let boxes: Vec<Option<[f64; 4]>> = edges
            .iter()
            .map(|e| match *e {
                Edge::Line(a, b) => Some([self.pos[a][0].min(self.pos[b][0]), self.pos[a][1].min(self.pos[b][1]), self.pos[a][0].max(self.pos[b][0]), self.pos[a][1].max(self.pos[b][1])]),
                Edge::Circle(o, r) => Some([self.pos[o][0] - r, self.pos[o][1] - r, self.pos[o][0] + r, self.pos[o][1] + r]),
                Edge::None => None,
            })
            .collect();
        let (lo, hi) = boxes.iter().flatten().fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), b| ([lo[0].min(b[0]), lo[1].min(b[1])], [hi[0].max(b[2]), hi[1].max(b[3])]));
        let cell = ((hi[0] - lo[0]).max(hi[1] - lo[1]) / 64.0).max(1e-6);
        let key = |x: f64, y: f64| (((x - lo[0]) / cell).floor() as i64, ((y - lo[1]) / cell).floor() as i64);
        let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
        for (i, b) in boxes.iter().enumerate() {
            let Some(b) = b else { continue };
            let ((x0, y0), (x1, y1)) = (key(b[0] - 1e-6, b[1] - 1e-6), key(b[2] + 1e-6, b[3] + 1e-6));
            for x in x0..=x1 {
                for y in y0..=y1 {
                    grid.entry((x, y)).or_default().push(i);
                }
            }
        }
        let mut found = Vec::new();
        for p in ends.into_iter().filter(|&p| p != 0) {
            let at = self.pos[p];
            let on = |i: usize| -> bool {
                match edges[i] {
                    // On a whole circle: an edge run into a boss.
                    Edge::Circle(centre, r) => {
                        let o = self.pos[centre];
                        ((at[0] - o[0]).hypot(at[1] - o[1]) - r).abs() < 1e-6
                    }
                    Edge::Line(a, b) => {
                        if a == p || b == p {
                            return false;
                        }
                        let (pa, pb) = (self.pos[a], self.pos[b]);
                        let d = [pb[0] - pa[0], pb[1] - pa[1]];
                        let len2 = d[0] * d[0] + d[1] * d[1];
                        if len2 < 1e-12 {
                            return false;
                        }
                        let t = ((at[0] - pa[0]) * d[0] + (at[1] - pa[1]) * d[1]) / len2;
                        let off = ((at[0] - pa[0]) * d[1] - (at[1] - pa[1]) * d[0]).abs() / len2.sqrt();
                        t > 1e-9 && t < 1.0 - 1e-9 && off < 1e-6
                    }
                    Edge::None => false,
                }
            };
            // (The first such curve, as a scan of them all in order would find.)
            let edge = grid.get(&key(at[0], at[1])).and_then(|near| near.iter().copied().filter(|&i| on(i)).min());
            if let Some(c) = edge {
                found.push((p, c));
            }
        }
        // A line ending on a circle square to its radius runs into it smoothly: tangent, so when a
        // dimension moves the circle the line goes with it, still meeting it there.
        let mut tangent = Vec::new();
        for &(p, c) in &found {
            if self.curves[c]["type"] != "circle" {
                continue;
            }
            let o = self.pos[self.curves[c]["c"].as_u64().unwrap() as usize];
            let at = self.pos[p];
            let r = [at[0] - o[0], at[1] - o[1]];
            for (l, cl) in self.curves.iter().enumerate() {
                if cl["type"] != "line" || cl["construction"] == true {
                    continue;
                }
                let (a, b) = (cl["a"].as_u64().unwrap() as usize, cl["b"].as_u64().unwrap() as usize);
                let other = if a == p { b } else if b == p { a } else { continue };
                let d = [self.pos[other][0] - at[0], self.pos[other][1] - at[1]];
                let (ld, lr) = (d[0].hypot(d[1]), r[0].hypot(r[1]));
                if ld > 0.0 && lr > 0.0 && (d[0] * r[0] + d[1] * r[1]).abs() < 0.035 * ld * lr {
                    tangent.push((l, c));
                }
            }
        }
        for (p, c) in found {
            let k = self.next("k");
            self.constraints.push(json!({"c": c, "id": format!("k{k}"), "p": p, "type": "point_on_curve"}));
        }
        for (l, c) in tangent {
            let k = self.next("k");
            self.constraints.push(json!({"a": l, "b": c, "id": format!("k{k}"), "type": "tangent"}));
        }
    }

    /// Holds level lines drawn on the same level in line, and upright ones the same: a plate's
    /// top either side of a boss, a slot's two shoulders. A dimension to one then moves them all.
    fn collinears(&mut self) {
        let mut groups: HashMap<(usize, i64), Vec<usize>> = HashMap::default();
        for (i, c) in self.curves.iter().enumerate() {
            if c["type"] != "line" || c["construction"] == true {
                continue;
            }
            let (a, b) = (self.pos[c["a"].as_u64().unwrap() as usize], self.pos[c["b"].as_u64().unwrap() as usize]);
            for ax in 0..2 {
                // Level (y the same at both ends) is axis 1's level, upright is axis 0's.
                let other = 1 - ax;
                if (a[other] - b[other]).abs() < 1e-6 && (a[ax] - b[ax]).abs() > 1e-6 {
                    groups.entry((other, (a[other] * 1000.0).round() as i64)).or_default().push(i);
                }
            }
        }
        let mut pairs: Vec<(usize, usize)> = groups.values().filter(|g| g.len() > 1).flat_map(|g| g.windows(2).map(|w| (w[0], w[1]))).collect();
        pairs.sort_unstable();
        for (a, b) in pairs {
            let k = self.next("k");
            self.constraints.push(json!({"a": a, "b": b, "id": format!("k{k}"), "type": "collinear"}));
        }
    }

    /// Holds arcs drawn the same radius equal, and circles drawn the same size equal, as a drawing
    /// that dimensions one fillet or one hole of several means ("R10 TYP", "4X Ø8"). Arcs and
    /// circles are kept apart: a hole the size of a fillet is not tied to it.
    fn equals(&mut self) {
        let mut groups: HashMap<(&str, i64), Vec<usize>> = HashMap::default();
        for (i, c) in self.curves.iter().enumerate() {
            let kind = match c["type"].as_str() {
                Some("arc") => "arc",
                Some("circle") => "circle",
                _ => continue,
            };
            if c["construction"] == true {
                continue;
            }
            let r = match kind {
                "circle" => c["r"].as_f64().unwrap_or(0.0),
                _ => {
                    let (a, centre) = (self.pos[c["a"].as_u64().unwrap() as usize], self.pos[c["c"].as_u64().unwrap() as usize]);
                    ((a[0] - centre[0]).powi(2) + (a[1] - centre[1]).powi(2)).sqrt()
                }
            };
            groups.entry((kind, (r * 1000.0).round() as i64)).or_default().push(i);
        }
        let mut pairs: Vec<(usize, usize)> = groups.values().filter(|g| g.len() > 1).flat_map(|g| g[1..].iter().map(move |&j| (g[0], j))).collect();
        pairs.sort_unstable();
        for (a, b) in pairs {
            let k = self.next("k");
            self.constraints.push(json!({"a": a, "b": b, "id": format!("k{k}"), "type": "equal"}));
        }
    }

    /// Pins the sketch in place when none of its outline's points sits on the origin (a part with
    /// rounded corners, say): the origin is held on the outline's straight edge along each axis,
    /// so a dimension moves the edges it measures, not the whole outline, and a corner's radius
    /// can still change. With no straight edge on an axis, the outline point on its left edge
    /// nearest the bottom is fixed instead.
    fn anchor(&mut self) {
        if self.constraints.iter().any(|c| c["type"] == "coincident" && c["p"] == 0) {
            return;
        }
        let mut held = 0;
        for ax in [0, 1] {
            // A straight outline edge lying on this axis's line through the origin: x = 0 for
            // ax 0 (an upright edge), y = 0 for ax 1 (a level one).
            let edge = self.curves.iter().position(|c| {
                c["type"] == "line" && c["construction"] == false && {
                    let (p, q) = (self.pos[c["a"].as_u64().unwrap() as usize], self.pos[c["b"].as_u64().unwrap() as usize]);
                    p[ax].abs() < 1e-6 && q[ax].abs() < 1e-6
                }
            });
            if let Some(c) = edge {
                let k = self.next("k");
                self.constraints.push(json!({"c": c, "id": format!("k{k}"), "p": 0, "type": "point_on_curve"}));
                held += 1;
            }
        }
        if held == 2 {
            return;
        }
        let mut points: Vec<usize> = self
            .curves
            .iter()
            .filter(|c| c["construction"] == false)
            .flat_map(|c| ["a", "b"].iter().filter_map(|k| c[*k].as_u64().map(|v| v as usize)).collect::<Vec<_>>())
            .collect();
        points.sort_unstable();
        points.dedup();
        if points.is_empty() {
            return;
        }
        let left = points.iter().map(|&i| self.pos[i][0]).fold(f64::INFINITY, f64::min);
        let pick = points
            .iter()
            .copied()
            .filter(|&i| (self.pos[i][0] - left).abs() < 1e-6)
            .min_by(|&i, &j| self.pos[i][1].total_cmp(&self.pos[j][1]))
            .unwrap();
        self.points[pick]["fixed"] = json!(true);
    }

    /// The point already at `p`, if any.
    fn find(&self, p: Point) -> Option<usize> {
        self.at.get(&key(p)).copied()
    }

    /// Adds an angle dimension between the straight curves through `lines[0]` and `lines[1]`
    /// (sketch coordinates), `degrees` as the drawing gives it. Of the angle and its supplement,
    /// the one matching how the two lines run is used. False when this sketch has no such lines.
    fn angle(&mut self, lines: [[Point; 2]; 2], degrees: f64, param: &str, slack: f64) -> bool {
        // The line the pair lies along: within `slack` of both its points (a scan's line is
        // off its rounded sketch by a little), running the same way within 3 degrees; the
        // nearest.
        let through = |pair: [Point; 2]| {
            let off = |c: &Value| -> Option<f64> {
                if c["type"] != "line" {
                    return None;
                }
                let (a, b) = (self.pos[c["a"].as_u64().unwrap() as usize], self.pos[c["b"].as_u64().unwrap() as usize]);
                let d = [b[0] - a[0], b[1] - a[1]];
                let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
                let e = [pair[1][0] - pair[0][0], pair[1][1] - pair[0][1]];
                let elen = (e[0] * e[0] + e[1] * e[1]).sqrt();
                if len < 1e-9 || elen < 1e-9 || (d[0] * e[0] + d[1] * e[1]).abs() / (len * elen) < 3f64.to_radians().cos() {
                    return None;
                }
                let worst = pair.iter().map(|p| ((p[0] - a[0]) * d[1] - (p[1] - a[1]) * d[0]).abs() / len).fold(0.0, f64::max);
                (worst < 1e-3 + slack).then_some(worst)
            };
            self.curves.iter().enumerate().filter_map(|(i, c)| off(c).map(|o| (i, o))).min_by(|x, y| x.1.total_cmp(&y.1)).map(|x| x.0)
        };
        let (Some(a), Some(b)) = (through(lines[0]), through(lines[1])) else { return false };
        if a == b {
            return false;
        }
        let dir = |c: usize| {
            let (p, q) = (self.pos[self.curves[c]["a"].as_u64().unwrap() as usize], self.pos[self.curves[c]["b"].as_u64().unwrap() as usize]);
            [q[0] - p[0], q[1] - p[1]]
        };
        let (u, v) = (dir(a), dir(b));
        let drawn = (u[0] * v[1] - u[1] * v[0]).atan2(u[0] * v[0] + u[1] * v[1]).abs().to_degrees();
        let value = if (drawn - degrees).abs() <= (drawn - (180.0 - degrees)).abs() { degrees } else { 180.0 - degrees };
        let constraint = json!({"a": a, "b": b, "type": "angle"});
        if self.dimensions.iter().any(|(c, _, _, _, _)| *c == constraint) {
            return true;
        }
        self.dimensions.push((constraint, param.to_string(), value.to_radians(), Some(number(value)), "deg"));
        true
    }

    /// The nearest point level with `p` along axis `ax` (same x for 0, same y for 1, within
    /// `slack`), other than `not`: the most nearly level, then the nearest.
    fn level(&self, p: Point, ax: usize, not: Option<usize>, slack: f64) -> Option<usize> {
        let off = |k: usize| {
            let d = (self.pos[k][ax] - p[ax]).abs();
            if d < 1e-3 { 0.0 } else { d }
        };
        (1..self.pos.len())
            .filter(|&i| Some(i) != not && (self.pos[i][ax] - p[ax]).abs() < 1e-3 + slack)
            .min_by(|&i, &j| {
                let d = |k: usize| (self.pos[k][0] - p[0]).powi(2) + (self.pos[k][1] - p[1]).powi(2);
                off(i).total_cmp(&off(j)).then(d(i).total_cmp(&d(j)))
            })
    }

    /// The point nearest `p`, within `slack`.
    fn near(&self, p: Point, slack: f64) -> Option<usize> {
        let d = |k: usize| (self.pos[k][0] - p[0]).hypot(self.pos[k][1] - p[1]);
        (1..self.pos.len()).filter(|&k| d(k) < slack).min_by(|&i, &j| d(i).total_cmp(&d(j)))
    }

    /// Adds a dimension measuring from `a` to `b` (sketch coordinates), with the parameter
    /// `param`. Gives the sketch axis an across or up dimension sizes (0 for x, 1 for y).
    /// `Err(None)` when this sketch lacks what it measures, `Err(Some(why))` when no sketch could
    /// take it.
    fn dimension(&mut self, kind: DimensionKind, a: Point, b: Point, angle: f64, value: f64, param: &str, slack: f64) -> Result<Option<(usize, f64, f64)>, Option<&'static str>> {
        let mut sizes = None;
        let constraint = match kind {
            // Across a round from side to side (a disc's width, as a plate drawn in one view is
            // often dimensioned; or a diameter drawn as a linear dimension, its extension lines
            // tangent to the circle): its diameter. Where an end has no point to measure to.
            DimensionKind::Linear | DimensionKind::Aligned if self.across_round(kind, a, b, angle, value, slack).is_some() => {
                json!({"c": self.across_round(kind, a, b, angle, value, slack).unwrap(), "type": "diameter"})
            }
            DimensionKind::Linear | DimensionKind::Aligned => {
                let turn = angle.rem_euclid(180.0);
                let axis = if kind == DimensionKind::Aligned {
                    None
                } else if turn < 1e-6 || turn > 180.0 - 1e-6 {
                    Some(0)
                } else if (turn - 90.0).abs() < 1e-6 {
                    Some(1)
                } else {
                    // Turned to another angle: as an aligned one, checked below.
                    None
                };
                // An across or up dimension only fixes a difference along its axis, so where it
                // measures from the middle of an edge, any point level with that spot will do.
                // Or, where no point is level with it, to the far side of an arc (a slot's round
                // end): measured to the arc's centre, the radius taken off (`offsets`).
                let mut offsets = [0.0, 0.0];
                let (p, q) = match axis {
                    Some(ax) => {
                        let p = match self.find(a).or_else(|| self.level(a, ax, None, slack)) {
                            Some(p) => p,
                            None => {
                                match self.arc_side(a, ax, slack) {
                                    Some((c, o)) => {
                                        offsets[0] = o;
                                        c
                                    }
                                    None => self.virtual_sharp(a, slack).ok_or(Some("it measures to a point no sketch has, such as the middle of an edge"))?,
                                }
                            }
                        };
                        let q = match self.find(b).or_else(|| self.level(b, ax, Some(p), slack)) {
                            Some(q) => q,
                            None => {
                                match self.arc_side(b, ax, slack) {
                                    Some((c, o)) => {
                                        offsets[1] = o;
                                        c
                                    }
                                    None => self.virtual_sharp(b, slack).ok_or(Some("it measures to a point no sketch has, such as the middle of an edge"))?,
                                }
                            }
                        };
                        (p, q)
                    }
                    None => match (self.find(a).or_else(|| self.near(a, slack)), self.find(b).or_else(|| self.near(b, slack))) {
                        (Some(p), Some(q)) => (p, q),
                        _ => return Err(None),
                    },
                };
                if p == q {
                    return Err(None);
                }
                // A linear dimension turned to an angle other than across or up: placed when its
                // two points lie along that angle (a slanted edge's length, as it usually is).
                if kind == DimensionKind::Linear && axis.is_none() {
                    let d = [self.pos[q][0] - self.pos[p][0], self.pos[q][1] - self.pos[p][1]];
                    let along = d[1].atan2(d[0]).to_degrees().rem_euclid(180.0);
                    let off = (along - turn).abs().min(180.0 - (along - turn).abs());
                    if off > 0.5 {
                        return Err(Some("it measures at an angle across its points, which is not placed yet"));
                    }
                }
                match axis {
                    Some(ax) => {
                        // Measured left to right or bottom to top, so the value is positive.
                        let (p, q, offsets) = if self.pos[p][ax] + offsets[0] <= self.pos[q][ax] + offsets[1] { (p, q, offsets) } else { (q, p, [offsets[1], offsets[0]]) };
                        if (self.pos[q][ax] - self.pos[p][ax]).abs() < 1e-6 {
                            return Err(None);
                        }
                        let constraint = json!({"p": p, "q": q, "type": if ax == 0 { "distance_x" } else { "distance_y" }});
                        if offsets != [0.0, 0.0] {
                            // To a round end: the parameter is the length as dimensioned, the
                            // centres held that less the radii (`{param}_centres`).
                            if self.dimensions.iter().any(|(c, _, _, _, _)| *c == constraint) {
                                return Ok(None);
                            }
                            let less = offsets[1] - offsets[0];
                            let centres = format!("{param}_centres");
                            self.extra.push((param.to_string(), value));
                            let expr = if less >= 0.0 { format!("{param} - {}", number(less)) } else { format!("{param} + {}", number(-less)) };
                            self.dimensions.push((constraint, centres, value - less, Some(expr), "mm"));
                            return Ok(None);
                        }
                        sizes = Some((ax, self.pos[p][ax], self.pos[q][ax]));
                        constraint
                    }
                    None => json!({"p": p, "q": q, "type": "distance"}),
                }
            }
            DimensionKind::Diameter | DimensionKind::Radius => {
                let (centre, radius) = if kind == DimensionKind::Diameter {
                    ([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0], ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() / 2.0)
                } else {
                    (a, ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt())
                };
                let Some(c) = self.find(centre).or_else(|| self.near(centre, slack)) else { return Err(None) };
                let Some(&(_, _, curve)) = self.round.iter().find(|(pc, r, _)| *pc == c && (r - radius).abs() < 1e-3 + 2.0 * slack) else {
                    return Err(None);
                };
                json!({"c": curve, "type": if kind == DimensionKind::Diameter { "diameter" } else { "radius" }})
            }
            _ => return Err(Some("angle and ordinate dimensions are not placed yet")),
        };
        // The same measurement twice is placed once.
        if self.dimensions.iter().any(|(c, _, _, _, _)| *c == constraint) {
            return Ok(None);
        }
        self.dimensions.push((constraint, param.to_string(), value, None, "mm"));
        Ok(sizes)
    }

    /// The round (its curve) a dimension from `a` to `b` measures across from side to side:
    /// both ends on it, opposite each other; or, for an across or up one, each end level with
    /// one of its sides (centre less and plus the radius, within one and a half radii of the
    /// centre the other way) and one end with no point to measure to. Its value is the diameter.
    fn across_round(&self, kind: DimensionKind, a: Point, b: Point, angle: f64, value: f64, slack: f64) -> Option<usize> {
        let tol = slack.max(1e-3);
        let turn = angle.rem_euclid(180.0);
        let axis = match kind {
            DimensionKind::Linear if turn < 1e-6 || turn > 180.0 - 1e-6 => Some(0),
            DimensionKind::Linear if (turn - 90.0).abs() < 1e-6 => Some(1),
            _ => None,
        };
        let unmatched = |ax: usize| [a, b].iter().any(|&p| self.find(p).is_none() && self.level(p, ax, None, slack).is_none());
        self.round.iter().find_map(|&(c, r, curve)| {
            if (value - 2.0 * r).abs() > 1e-3 + 2.0 * slack {
                return None;
            }
            let at = self.pos[c];
            let on = |p: Point| ((p[0] - at[0]).hypot(p[1] - at[1]) - r).abs() <= tol;
            let mid = ((a[0] + b[0]) / 2.0 - at[0]).hypot((a[1] + b[1]) / 2.0 - at[1]) <= tol;
            if on(a) && on(b) && mid {
                return Some(curve);
            }
            let ax = axis?;
            let (lo, hi) = if a[ax] <= b[ax] { (a, b) } else { (b, a) };
            let sides = (lo[ax] - (at[ax] - r)).abs() <= tol && (hi[ax] - (at[ax] + r)).abs() <= tol;
            let near = [a, b].iter().all(|p| (p[1 - ax] - at[1 - ax]).abs() <= 1.5 * r + tol);
            (sides && near && unmatched(ax)).then_some(curve)
        })
    }

    /// The arc (or circle) whose far side along axis `ax` is at `p`: its centre's point and the
    /// offset from it to `p` along that axis (plus or minus the radius).
    /// A virtual sharp at `p`: where an edge, carried on past an end where a round takes over
    /// from it, meets another edge, or that edge carried on past a round's end too (a web's side
    /// carried up past the blend at its root to the base it blends into, the corner a dimension
    /// is drawn to). Made as a construction point held on an edge it lies on, and in line with an
    /// edge it lies past by a construction line back to that edge's end, so it follows both.
    /// Within `slack` (and a micrometre) of `p`.
    fn virtual_sharp(&mut self, p: Point, slack: f64) -> Option<usize> {
        let tol = 1e-3 + slack;
        let ends = |c: &Value| Some((c["a"].as_u64()? as usize, c["b"].as_u64()? as usize));
        let lines: Vec<(usize, usize, usize)> = self
            .curves
            .iter()
            .enumerate()
            .filter(|(_, c)| c["type"] == "line" && c["construction"] != true)
            .filter_map(|(i, c)| ends(c).map(|(a, b)| (i, a, b)))
            .collect();
        let round_ends: Vec<usize> = self.curves.iter().filter(|c| c["type"] == "arc" && c["construction"] != true).filter_map(|c| ends(c)).flat_map(|(a, b)| [a, b]).collect();
        let on_segment = |a: Point, b: Point, x: Point| {
            let (d, l2) = ([b[0] - a[0], b[1] - a[1]], (b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2));
            let t = ((x[0] - a[0]) * d[0] + (x[1] - a[1]) * d[1]) / l2.max(1e-12);
            let q = [a[0] + t * d[0], a[1] + t * d[1]];
            (t, ((x[0] - q[0]).powi(2) + (x[1] - q[1]).powi(2)).sqrt())
        };
        let mut best: Option<(f64, Point, usize, usize, usize)> = None; // (miss, sharp, on, carried, its end)
        for &(i, a1, b1) in &lines {
            let (s1, e1) = (self.pos[a1], self.pos[b1]);
            let (t, off) = on_segment(s1, e1, p);
            // On the edge, or on it carried on past an end where a round starts.
            let past = if t > 1.0 { round_ends.contains(&b1) } else if t < 0.0 { round_ends.contains(&a1) } else { true };
            if off > tol || !past {
                continue;
            }
            let d1 = [e1[0] - s1[0], e1[1] - s1[1]];
            for &(j, a2, b2) in &lines {
                if j == i {
                    continue;
                }
                let (s2, e2) = (self.pos[a2], self.pos[b2]);
                let d2 = [e2[0] - s2[0], e2[1] - s2[1]];
                let cross = d1[0] * d2[1] - d1[1] * d2[0];
                let (n1, n2) = ((d1[0] * d1[0] + d1[1] * d1[1]).sqrt(), (d2[0] * d2[0] + d2[1] * d2[1]).sqrt());
                if cross.abs() < (10f64).to_radians().sin() * n1 * n2 {
                    continue;
                }
                // Where the two meet, carried on: past the end of the second where a round starts.
                let u = ((s2[0] - s1[0]) * d2[1] - (s2[1] - s1[1]) * d2[0]) / cross;
                let x = [s1[0] + u * d1[0], s1[1] + u * d1[1]];
                let (t2, _) = on_segment(s2, e2, x);
                let end = if t2 > 1.0 { b2 } else if t2 < 0.0 { a2 } else { continue };
                if !round_ends.contains(&end) {
                    continue;
                }
                let miss = ((x[0] - p[0]).powi(2) + (x[1] - p[1]).powi(2)).sqrt();
                if miss <= tol && best.is_none_or(|b| miss < b.0) {
                    best = Some((miss, x, i, j, end));
                }
            }
        }
        let (_, x, on, carried, end) = best?;
        let n = self.next("v");
        let v = self.point(x, format!("v{n}"));
        // In line with each edge: on the one it lies on, or by a construction line back to the
        // round's end of an edge it lies past.
        for (line, its_end) in [(on, None), (carried, Some(end))] {
            let (a, b) = ends(&self.curves[line])?;
            let (t, _) = on_segment(self.pos[a], self.pos[b], x);
            let end = its_end.or(if t > 1.0 + 1e-6 { Some(b) } else if t < -1e-6 { Some(a) } else { None });
            match end {
                None => {
                    let k = self.next("k");
                    self.constraints.push(json!({"c": line, "id": format!("k{k}"), "p": v, "type": "point_on_curve"}));
                }
                Some(e) => {
                    self.line(x, self.pos[e], true)?;
                    let k = self.next("k");
                    self.constraints.push(json!({"a": self.curves.len() - 1, "b": line, "id": format!("k{k}"), "type": "collinear"}));
                }
            }
        }
        Some(v)
    }

    fn arc_side(&self, p: Point, ax: usize, slack: f64) -> Option<(usize, f64)> {
        self.round
            .iter()
            .filter_map(|&(c, r, _)| {
                let at = self.pos[c];
                let o = p[ax] - at[ax];
                ((o.abs() - r).abs() <= slack && (p[1 - ax] - at[1 - ax]).abs() <= slack.max(0.05 * r)).then_some((c, if o > 0.0 { r } else { -r }))
            })
            .min_by(|a, b| (p[ax] - self.pos[a.0][ax] - a.1).abs().total_cmp(&(p[ax] - self.pos[b.0][ax] - b.1).abs()))
    }

    /// Whether this sketch already has dimensions along axis `ax` at both of the levels `lo` and
    /// `hi`, which would make a dimension between them one too many.
    fn spanned(&self, ax: usize, lo: f64, hi: f64) -> bool {
        let kind = if ax == 0 { "distance_x" } else { "distance_y" };
        let touches = |level: f64| {
            self.dimensions.iter().any(|(c, _, _, _, _)| {
                c["type"] == kind
                    && ["p", "q"].iter().any(|k| c[*k].as_u64().is_some_and(|i| (self.pos[i as usize][ax] - level).abs() < 1e-3))
            })
        };
        touches(lo) && touches(hi)
    }

    /// Whether this sketch has a dimension along axis `ax` from level `lo` to level `hi`.
    fn measures(&self, ax: usize, lo: f64, hi: f64) -> bool {
        let kind = if ax == 0 { "distance_x" } else { "distance_y" };
        let at = |c: &Value, k: &str| c[k].as_u64().map(|i| self.pos[i as usize][ax]);
        self.dimensions.iter().any(|(c, _, _, _, _)| {
            c["type"] == kind
                && matches!((at(c, "p"), at(c, "q")), (Some(p), Some(q)) if (p.min(q) - lo).abs() < 1e-3 && (p.max(q) - hi).abs() < 1e-3)
        })
    }

    /// This sketch's own dimension along axis `ax` from level `lo` to `hi`, if it has one with no
    /// expression yet: it becomes the expression `expr`. Returns its parameter.
    fn tie(&mut self, ax: usize, lo: f64, hi: f64, expr: &str) -> Option<String> {
        let kind = if ax == 0 { "distance_x" } else { "distance_y" };
        let at = |c: &Value, k: &str| c[k].as_u64().map(|i| self.pos[i as usize][ax]);
        let i = self.dimensions.iter().position(|(c, param, _, e, _)| {
            if c["type"] != kind || e.is_some() || param == expr {
                return false;
            }
            let (Some(p), Some(q)) = (at(c, "p"), at(c, "q")) else { return false };
            let (a, b) = (p.min(q), p.max(q));
            (a - lo).abs() < 1e-3 && (b - hi).abs() < 1e-3
        })?;
        self.dimensions[i].3 = Some(expr.to_string());
        Some(self.dimensions[i].1.clone())
    }

    /// Whether this sketch has a solid (not construction) line square to axis `ax` at each of
    /// the levels `lo` and `hi`: edges a dimension between them would measure.
    fn edges_at(&self, ax: usize, lo: f64, hi: f64) -> bool {
        let edge_at = |level: f64| {
            self.curves.iter().any(|c| {
                c["type"] == "line" && c["construction"] == false && {
                    let (a, b) = (c["a"].as_u64().unwrap() as usize, c["b"].as_u64().unwrap() as usize);
                    (self.pos[a][ax] - level).abs() < 1e-3 && (self.pos[b][ax] - level).abs() < 1e-3
                }
            })
        };
        edge_at(lo) && edge_at(hi)
    }

    /// Adds a dimension along axis `ax` between the levels `lo` and `hi` whose parameter
    /// `param` is the expression `expr`: another view's dimension of the same size.
    fn link(&mut self, ax: usize, lo: f64, hi: f64, value: f64, param: &str, expr: &str) -> bool {
        let mut at = [0.0, 0.0];
        at[ax] = lo;
        let Some(p) = self.level(at, ax, None, 0.0) else { return false };
        at[ax] = hi;
        let Some(q) = self.level(at, ax, Some(p), 0.0) else { return false };
        let (p, q) = if self.pos[p][ax] <= self.pos[q][ax] { (p, q) } else { (q, p) };
        let constraint = json!({"p": p, "q": q, "type": if ax == 0 { "distance_x" } else { "distance_y" }});
        self.dimensions.push((constraint, param.to_string(), value, Some(expr.to_string()), "mm"));
        true
    }

    /// A diameter on circle (or arc) `curve` whose parameter `param` is the expression `expr`,
    /// unless it has one already.
    fn diameter_of(&mut self, curve: usize, value: f64, param: &str, expr: &str) -> bool {
        if self.dimensions.iter().any(|(c, _, _, _, _)| c["c"].as_u64() == Some(curve as u64)) {
            return false;
        }
        self.dimensions.push((json!({"c": curve, "type": "diameter"}), param.to_string(), value, Some(expr.to_string()), "mm"));
        true
    }

    /// Puts a turned part's centre line `a`–`b` on the sketch and holds each point mirrored about
    /// it with its mirror (within `tol`): the line's id.
    fn turn_about(&mut self, a: Point, b: Point, tol: f64) -> Option<String> {
        let before = self.pos.len();
        let id = self.line(a, b, false)?;
        let l = self.curves.len() - 1;
        let (k, at) = if (a[1] - b[1]).abs() < (a[0] - b[0]).abs() { (1, a[1]) } else { (0, a[0]) };
        let mut order: Vec<usize> = (1..before).collect();
        order.sort_by(|&i, &j| self.pos[i][0].total_cmp(&self.pos[j][0]));
        let mut pairs = Vec::new();
        for i in 1..before {
            let p = self.pos[i];
            if (p[k] - at).abs() <= tol {
                continue;
            }
            let mut m = p;
            m[k] = 2.0 * at - p[k];
            let from = order.partition_point(|&j| self.pos[j][0] < m[0] - tol);
            let found = order[from..].iter().copied().take_while(|&j| self.pos[j][0] <= m[0] + tol).find(|&j| j != i && (self.pos[j][1] - m[1]).abs() <= tol);
            if let Some(j) = found.filter(|&j| i < j) {
                pairs.push((i, j));
            }
        }
        for (i, j) in pairs {
            let n = self.next("k");
            self.constraints.push(json!({"id": format!("k{n}"), "l": l, "p": i, "q": j, "type": "symmetric"}));
        }
        Some(id)
    }

    /// Makes the curves `entities` became construction, or not.
    fn construction(&mut self, entities: &[usize], construction: bool) {
        for e in entities {
            for id in self.of_entity.get(e).cloned().unwrap_or_default() {
                if let Some(c) = self.curves.iter_mut().find(|c| c["id"] == id.as_str()) {
                    c["construction"] = json!(construction);
                }
            }
        }
    }

    fn line(&mut self, a: Point, b: Point, construction: bool) -> Option<String> {
        if (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6 {
            return None;
        }
        let n = self.next("l");
        let pa = self.point(a, format!("l{n}.start"));
        let pb = self.point(b, format!("l{n}.end"));
        // A line drawn exactly level or upright is held so, as SolidCraft does when you draw one:
        // without it a dimension moves one corner instead of an edge.
        let curve = self.curves.len();
        let (pa_pos, pb_pos) = (self.pos[pa], self.pos[pb]);
        let held = if (pa_pos[1] - pb_pos[1]).abs() < 1e-6 {
            Some("horizontal")
        } else if (pa_pos[0] - pb_pos[0]).abs() < 1e-6 {
            Some("vertical")
        } else {
            None
        };
        if let Some(kind) = held {
            let k = self.next("k");
            self.constraints.push(json!({"id": format!("k{k}"), "l": curve, "type": kind}));
        }
        self.curves.push(json!({"a": pa, "b": pb, "construction": construction, "id": format!("l{n}"), "type": "line"}));
        Some(format!("l{n}"))
    }

    fn circle(&mut self, c: Point, r: f64, construction: bool) -> Option<String> {
        if r <= 1e-6 {
            return None;
        }
        let n = self.next("c");
        let pc = self.point(c, format!("c{n}.center"));
        self.round.push((pc, r, self.curves.len()));
        self.curves.push(json!({"c": pc, "construction": construction, "id": format!("c{n}"), "r": r, "type": "circle"}));
        Some(format!("c{n}"))
    }

    /// An ellipse about `c`, its major axis ending at `m`, with minor radius `r`.
    fn ellipse(&mut self, c: Point, m: Point, r: f64, construction: bool) -> Option<String> {
        if r <= 1e-6 {
            return None;
        }
        let n = self.next("e");
        let pc = self.point(c, format!("e{n}.center"));
        let pm = self.point(m, format!("e{n}.major"));
        if pc == pm {
            return None;
        }
        self.curves.push(json!({"c": pc, "construction": construction, "id": format!("e{n}"), "m": pm, "r": r, "type": "ellipse"}));
        Some(format!("e{n}"))
    }

    /// An arc counter-clockwise from `a` to `b` about `c`.
    fn arc(&mut self, c: Point, a: Point, b: Point, construction: bool) -> Option<String> {
        let n = self.next("a");
        let pc = self.point(c, format!("a{n}.center"));
        let pa = self.point(a, format!("a{n}.start"));
        let pb = self.point(b, format!("a{n}.end"));
        if pa == pb {
            return None;
        }
        let r = ((a[0] - c[0]).powi(2) + (a[1] - c[1]).powi(2)).sqrt();
        self.round.push((pc, r, self.curves.len()));
        self.curves.push(json!({"a": pa, "b": pb, "c": pc, "construction": construction, "id": format!("a{n}"), "type": "arc"}));
        Some(format!("a{n}"))
    }

    /// The sketch as the design file writes it, adding its dimensions' parameters to `params`.
    /// Holds each level of the sketch nothing else holds where it is drawn: a size no number
    /// sets stays as drawn when a dimension elsewhere changes, as the import report says it is.
    /// Along each axis, the points the sketch's level and upright lines, its distances along that
    /// axis and its coincidences tie together are one level; a level tied to no fixed point
    /// would drift as the solver moves its neighbours (a base's top, 6 above its bottom with no
    /// number on it, moving 0.05 when the upright beside it is made thicker). It is held at its
    /// drawn distance from the nearest level that is fixed, by a constraint with no parameter.
    /// A level with a point on an arc, a circle, a slanted line or any other constraint is left
    /// to them.
    fn hold_levels(&mut self, upward: [bool; 2], traced: bool) {
        let n = self.points.len();
        let curve_points = |c: &Value| -> Vec<usize> { ["a", "b", "c", "m"].iter().filter_map(|k| c[*k].as_u64().map(|v| v as usize)).collect() };
        let mut busy = vec![false; n];
        let mut level_lines: Vec<(usize, usize, usize)> = Vec::new(); // (axis held equal, a, b)
        // Points of the part's own curves, not construction: only their levels are held.
        let mut real = vec![false; n];
        let mut round = vec![false; n];
        let held: HashMap<usize, usize> = self
            .constraints
            .iter()
            .filter_map(|k| {
                let l = k["l"].as_u64()? as usize;
                match k["type"].as_str()? {
                    "horizontal" => Some((l, 1)),
                    "vertical" => Some((l, 0)),
                    _ => None,
                }
            })
            .collect();
        for (i, c) in self.curves.iter().enumerate() {
            if c["construction"] != true {
                curve_points(c).into_iter().for_each(|p| real[p] = true);
            }
            match (c["type"].as_str(), held.get(&i)) {
                (Some("line"), Some(&ax)) => level_lines.push((ax, c["a"].as_u64().unwrap() as usize, c["b"].as_u64().unwrap() as usize)),
                _ => curve_points(c).into_iter().for_each(|p| busy[p] = true),
            }
            // (A round's points: its centre and ends, which its radius and tangency place.)
            if c["construction"] != true && c["type"] != "line" {
                curve_points(c).into_iter().for_each(|p| round[p] = true);
            }
        }
        // A turned part's mirrored points whose distance across the centre line no dimension
        // gives (a step with no diameter dimensioned): that distance held as drawn, so holding
        // one level of the part (below) leaves no step free to slide in or out.
        let mut sizes: Vec<Value> = Vec::new();
        let mut seen: Vec<(usize, f64, f64)> = Vec::new();
        for k in &self.constraints {
            let (Some("symmetric"), Some(p), Some(q), Some(l)) = (k["type"].as_str(), k["p"].as_u64(), k["q"].as_u64(), k["l"].as_u64()) else { continue };
            let Some(&ax) = held.get(&(l as usize)) else { continue };
            let (p, q) = (p as usize, q as usize);
            let (lo, hi) = (self.pos[p][ax].min(self.pos[q][ax]), self.pos[p][ax].max(self.pos[q][ax]));
            let kind = if ax == 0 { "distance_x" } else { "distance_y" };
            let driven = self.dimensions.iter().any(|d| {
                let (Some(a), Some(b)) = (d.0["p"].as_u64(), d.0["q"].as_u64()) else { return false };
                let (a, b) = (self.pos[a as usize][ax], self.pos[b as usize][ax]);
                d.0["type"] == kind && (a.min(b) - lo).abs() < 1e-3 && (a.max(b) - hi).abs() < 1e-3
            });
            if driven || seen.iter().any(|&(x, a, b)| x == ax && (a - lo).abs() < 1e-3 && (b - hi).abs() < 1e-3) {
                continue;
            }
            seen.push((ax, lo, hi));
            let (from, to) = if self.pos[p][ax] <= self.pos[q][ax] { (p, q) } else { (q, p) };
            sizes.push(json!({"p": from, "q": to, "type": kind, "value": hi - lo}));
        }
        for mut c in sizes {
            let n = self.next("k");
            c["id"] = json!(format!("k{n}"));
            self.constraints.push(c);
        }
        let all: Vec<&Value> = self.constraints.iter().chain(self.dimensions.iter().map(|d| &d.0)).collect();
        let mut ties: Vec<(Option<usize>, usize, usize)> = Vec::new(); // (axis or both, p, q)
        for k in &all {
            let (p, q) = (k["p"].as_u64().map(|v| v as usize), k["q"].as_u64().map(|v| v as usize));
            match (k["type"].as_str(), p, q) {
                (Some("horizontal" | "vertical"), _, _) => {}
                (Some("coincident"), Some(p), Some(q)) => ties.push((None, p, q)),
                (Some("distance_x"), Some(p), Some(q)) => ties.push((Some(0), p, q)),
                (Some("distance_y"), Some(p), Some(q)) => ties.push((Some(1), p, q)),
                // Points held mirrored about a level or upright line (a turned part's centre
                // line): their levels across it go with each other and with the line's, so one
                // hold places them all and a diameter moves both sides.
                (Some("symmetric"), Some(p), Some(q)) if k["l"].as_u64().and_then(|l| held.get(&(l as usize))).is_some() => {
                    let l = k["l"].as_u64().unwrap() as usize;
                    let ax = held[&l];
                    ties.push((Some(ax), p, q));
                    ties.push((Some(ax), p, self.curves[l]["a"].as_u64().unwrap() as usize));
                }
                // A point held on a level or upright line is at that line's level; where along
                // it is its own.
                (Some("point_on_curve"), Some(p), None) if k["c"].as_u64().and_then(|c| held.get(&(c as usize))).is_some() => {
                    let c = k["c"].as_u64().unwrap() as usize;
                    ties.push((Some(held[&c]), p, self.curves[c]["a"].as_u64().unwrap() as usize));
                }
                _ => {
                    // (A point held on a round goes with the round: a web's edge ending on a boss.)
                    if let (Some("point_on_curve"), Some(p), Some(c)) = (k["type"].as_str(), p, k["c"].as_u64()) {
                        if self.curves.get(c as usize).is_some_and(|c| c["type"] != "line" && c["construction"] != true) {
                            round[p] = true;
                        }
                    }
                    for key in ["p", "q"] {
                        if let Some(v) = k[key].as_u64() {
                            busy[v as usize] = true;
                        }
                    }
                    for key in ["l", "a", "b", "c"] {
                        if let Some(v) = k[key].as_u64() {
                            if let Some(c) = self.curves.get(v as usize) {
                                curve_points(c).into_iter().for_each(|p| busy[p] = true);
                            }
                        }
                    }
                }
            }
        }
        let fixed: Vec<bool> = self.points.iter().map(|p| p["fixed"] == true).collect();
        for ax in 0..2 {
            let mut root: Vec<usize> = (0..n).collect();
            fn find(root: &mut [usize], mut i: usize) -> usize {
                while root[i] != i {
                    root[i] = root[root[i]];
                    i = root[i];
                }
                i
            }
            let join = |root: &mut Vec<usize>, a: usize, b: usize| {
                let (ra, rb) = (find(root, a), find(root, b));
                if ra != rb {
                    root[ra] = rb;
                }
            };
            for &(lax, a, b) in &level_lines {
                if lax == ax {
                    join(&mut root, a, b);
                }
            }
            for &(tax, p, q) in &ties {
                if tax.is_none_or(|t| t == ax) {
                    join(&mut root, p, q);
                }
            }
            // Each level: its points, whether any is fixed, whether any is busy.
            let mut levels: HashMap<usize, (Vec<usize>, bool, bool, bool)> = HashMap::default();
            for i in 0..n {
                let r = find(&mut root, i);
                let e = levels.entry(r).or_insert_with(|| (Vec::new(), false, false, false));
                e.0.push(i);
                e.1 |= fixed[i];
                // (Construction follows the part; it does not hold it.)
                e.2 |= round[i];
                e.3 |= real[i];
            }
            // Held from a point that is fixed itself (not one a dimension ties to it, which moves
            // when the dimension changes): a loose level stays where it is drawn on the part.
            let anchored: Vec<usize> = (0..n).filter(|&i| fixed[i]).collect();
            // Each loose level, by the point of the part's own nearest the part's lowest corner
            // along this axis: the one held, the same in every view, so a dimension linked across
            // views moves the same edge in each.
            let lowest = |lv: &Vec<usize>| -> usize {
                *lv.iter().filter(|&&p| real[p]).min_by(|&&a, &&b| {
                    let (va, vb) = (self.pos[a][ax], self.pos[b][ax]);
                    if upward[ax] { va.total_cmp(&vb) } else { vb.total_cmp(&va) }
                }).unwrap_or(&lv[0])
            };
            // (Not one at the same place as a level that is held, fixed or tied by a dimension: a
            // plate's top either side of a boss is held in line with the other side, and moves
            // with it.)
            let tied: Vec<f64> = levels.values().filter(|l| l.1).flat_map(|l| l.0.iter().map(|&p| self.pos[p][ax])).collect();
            let mut loose: Vec<Vec<usize>> = levels
                .into_values()
                .filter(|l| !l.1 && (!l.2 || traced) && l.3 && l.0.len() > 1)
                .filter(|l| !l.0.iter().any(|&p| tied.iter().any(|&v| (v - self.pos[p][ax]).abs() < 1e-6)))
                .map(|l| l.0)
                .collect();
            loose.sort();
            for lv in loose.iter_mut() {
                let p = lowest(lv);
                lv.retain(|&q| q != p);
                lv.insert(0, p);
            }
            while !loose.is_empty() && !anchored.is_empty() {
                let gap = |lv: &Vec<usize>| -> (f64, usize, usize) {
                    let p = lv[0];
                    let q = *anchored.iter().min_by(|&&a, &&b| (self.pos[a][ax] - self.pos[p][ax]).abs().total_cmp(&(self.pos[b][ax] - self.pos[p][ax]).abs())).unwrap();
                    ((self.pos[q][ax] - self.pos[p][ax]).abs(), p, q)
                };
                let (best, _) = loose.iter().enumerate().map(|(i, lv)| (i, gap(lv).0)).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
                let lv = loose.swap_remove(best);
                let (d, p, q) = gap(&lv);
                if d > 1e-6 {
                    let (p, q) = if self.pos[p][ax] <= self.pos[q][ax] { (p, q) } else { (q, p) };
                    let k = self.next("k");
                    self.constraints.push(json!({"id": format!("k{k}"), "p": p, "q": q, "type": if ax == 0 { "distance_x" } else { "distance_y" }, "value": d}));
                }
            }
        }
    }

    fn finish(mut self, params: &mut Vec<Value>, upward: [bool; 2], traced: bool) -> Value {
        self.hold_levels(upward, traced);
        for (mut constraint, name, value, expr, unit) in std::mem::take(&mut self.dimensions) {
            let n = self.next("k");
            constraint["id"] = json!(format!("k{n}"));
            constraint["param"] = json!(name);
            constraint["value"] = json!(value);
            self.constraints.push(constraint);
            params.push(json!({"expr": expr.unwrap_or_else(|| number(value)), "model": true, "name": name, "unit": unit}));
        }
        // Parameters a dimension's expression uses, not on a constraint of their own (a slot's
        // length, its centres held that less the radii).
        for (name, value) in std::mem::take(&mut self.extra) {
            params.push(json!({"expr": number(value), "model": true, "name": name, "unit": "mm"}));
        }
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

    #[test]
    fn a_turned_steps_thread_note_is_marked_on_the_step() {
        // The threaded shaft's "M20" on a leader to the 20 step's top edge at (55, 60): on the
        // turned part, 45 along it, on its silhouette 25 up (the centre line at 15).
        let path = format!("{}/tests/drawings/real/threaded-shaft.dxf", env!("CARGO_MANIFEST_DIR"));
        let d = dxf::read(&std::fs::read(path).unwrap()).unwrap();
        let mut l = views::find(&d, None);
        l.set_thickness(&d, None);
        let cuts = crate::features::find(&d, &l).cuts;
        let b = build("threaded-shaft", &d, &l, 1.0, true, &cuts);
        assert!(b.turned);
        assert_eq!(b.threads.len(), 1);
        let (thread, at) = &b.threads[0];
        assert_eq!(thread, "M20");
        assert!((at[0] - 45.0).abs() < 1e-6 && at[1].abs() < 1e-6 && (at[2] - 25.0).abs() < 1e-6, "{at:?}");
        // The sketches alone mark nothing.
        assert!(build("threaded-shaft", &d, &l, 1.0, false, &[]).threads.is_empty());
    }

    #[test]
    fn each_patterned_tapped_hole_gets_its_thread() {
        // "6x M8 EQ SP ON 70 PCD", one 6.8 hole drawn: six M8 threads, each on a wall 35 + 3.4
        // from the flange's centre (50, 50 on the part), halfway through its 10.
        let path = format!("{}/tests/drawings/real/pcd-tapped-flange.dxf", env!("CARGO_MANIFEST_DIR"));
        let d = dxf::read(&std::fs::read(path).unwrap()).unwrap();
        let mut l = views::find(&d, None);
        l.set_thickness(&d, None);
        let cuts = crate::features::find(&d, &l).cuts;
        let b = build("pcd-tapped-flange", &d, &l, 1.0, true, &cuts);
        assert_eq!(b.threads.len(), 6);
        for (t, at) in &b.threads {
            assert_eq!(t, "M8");
            assert!(((at[0] - 50.0).hypot(at[1] - 50.0) - 38.4).abs() < 1e-6 && (at[2] - 5.0).abs() < 1e-6, "{at:?}");
        }
    }

    #[test]
    fn a_tapped_holes_thread_is_marked_on_its_wall() {
        // The noted block's "M6 TAP THRU": the 6 mm hole at (30, 20) on the top, through the
        // 20 high block; the thread goes on its wall, halfway down.
        let b = built("real/noted-holes-block.dxf");
        assert_eq!(b.threads.len(), 1);
        let (thread, at) = &b.threads[0];
        assert_eq!(thread, "M6");
        assert!((at[0] - 33.0).abs() < 1e-6 && (at[1] - 20.0).abs() < 1e-6 && (at[2] - 10.0).abs() < 1e-6, "{at:?}");
    }

    #[test]
    fn a_turned_parts_fallbacks_are_not_turned_or_cut() {
        let open = |name: &str| {
            let d = dxf::read(&std::fs::read(format!("{}/tests/drawings/real/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap();
            let mut l = views::find(&d, None);
            l.set_thickness(&d, None);
            let cuts = crate::features::find(&d, &l).cuts;
            (d, l, cuts)
        };
        let names = |b: &Built| -> Vec<String> { b.design["features"].as_array().unwrap().iter().filter(|f| f["type"] != "sketch").map(|f| f["name"].as_str().unwrap().to_string()).collect() };
        // Turned and cut as asked.
        let (d, l, cuts) = open("cross-pin.dxf");
        let b = build("cross-pin", &d, &l, 1.0, true, &cuts);
        assert!(b.solid && b.turned);
        assert_eq!(names(&b), vec!["Front view turned", "Cross hole 1"]);
        // Its place along the pin, dimensioned on the view's sketch, places its own circle.
        let own = &b.design["features"].as_array().unwrap().iter().find(|f| f["name"] == "Cross hole 1 sketch").unwrap()["sketch"]["constraints"];
        assert!(own.as_array().unwrap().iter().any(|c| c["type"] == "distance_x" && c["param"].is_string()), "{own}");
        // Without its cuts (they broke it): turned, no cross hole.
        let b = build("cross-pin", &d, &l, 1.0, true, &[]);
        assert_eq!(names(&b), vec!["Front view turned"]);
        // The sketches alone (no solid could be made): nothing turned or cut, and no part claimed.
        let b = build("cross-pin", &d, &l, 1.0, false, &[]);
        assert!(!b.solid && !b.turned);
        assert!(names(&b).is_empty(), "{:?}", names(&b));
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
    fn a_level_no_dimension_holds_is_held_as_drawn() {
        // The mounting bracket's front view, from its top left corner: 80 across and 50 down
        // dimensioned, the upright 6 thick dimensioned, the base's top 6 down not. A hidden
        // line's end held on the base's top does not hold it.
        let mut s = Sketch::new();
        let outline = [[0.0, 0.0], [80.0, 0.0], [80.0, -6.0], [6.0, -6.0], [6.0, -50.0], [0.0, -50.0]];
        for i in 0..outline.len() {
            s.line(outline[i], outline[(i + 1) % outline.len()], false);
        }
        s.line([30.0, -6.0], [30.0, 2.0], true);
        let (k, c) = (s.next("k"), s.curves.len() - 1);
        let p = s.curves[c]["a"].as_u64().unwrap();
        s.constraints.push(json!({"c": 2, "id": format!("k{k}"), "p": p, "type": "point_on_curve"}));
        for (a, b, v, name) in [([0.0, 0.0], [80.0, 0.0], 80.0, "d1"), ([0.0, -50.0], [0.0, 0.0], 50.0, "d2"), ([0.0, -50.0], [6.0, -50.0], 6.0, "d3")] {
            s.dimension(DimensionKind::Linear, a, b, if a[0] == b[0] { 90.0 } else { 0.0 }, v, name, 0.0).unwrap();
        }
        let before = s.constraints.len();
        s.hold_levels([true, false], false);
        let added: Vec<&Value> = s.constraints[before..].iter().collect();
        assert_eq!(added.len(), 1, "{added:?}");
        assert_eq!((added[0]["type"].as_str(), added[0]["value"].as_f64()), (Some("distance_y"), Some(6.0)));
        assert!(added[0]["param"].is_null());
        let ys: Vec<f64> = [added[0]["p"].as_u64().unwrap(), added[0]["q"].as_u64().unwrap()].iter().map(|&i| s.pos[i as usize][1]).collect();
        assert_eq!(ys, vec![-6.0, 0.0]);
    }

    #[test]
    fn a_dimension_to_a_virtual_sharp_measures_to_where_the_edges_would_meet() {
        // A step's top (y = 20) and a slanted edge up to (30, 60), an R15 blend between them in
        // place of their corner at (40, 20): the 40 from the left edge is drawn to that corner.
        let mut s = Sketch::new();
        let (t1, t2, c) = ([51.72, 20.0], [36.37, 34.53], [51.72, 35.0]);
        for (a, b) in [([0.0, 0.0], [100.0, 0.0]), ([100.0, 0.0], [100.0, 20.0]), ([100.0, 20.0], t1), (t2, [30.0, 60.0]), ([30.0, 60.0], [0.0, 60.0]), ([0.0, 60.0], [0.0, 0.0])] {
            s.line(a, b, false);
        }
        s.arc(c, t2, t1, false);
        let placed = s.dimension(DimensionKind::Linear, [0.0, 60.0], [40.0, 20.0], 0.0, 40.0, "d1", 0.1);
        assert!(placed.is_ok(), "{placed:?}");
        // A construction point where the two edges meet, held in line with both.
        let v = s.points.iter().position(|p| p["id"].as_str().is_some_and(|id| id.starts_with('v'))).expect("the sharp");
        assert!((s.pos[v][0] - 40.0).hypot(s.pos[v][1] - 20.0) < 0.05, "{:?}", s.pos[v]);
        assert_eq!(s.constraints.iter().filter(|k| k["type"] == "collinear").count(), 2);
        // Nothing there, and no round next to it: not a sharp.
        assert!(s.dimension(DimensionKind::Linear, [0.0, 60.0], [70.0, 10.0], 0.0, 70.0, "d2", 0.1).is_err());
    }

    #[test]
    fn a_loose_level_is_held_where_it_is_on_the_part_the_same_in_every_view() {
        // A front view (sketch y is -Z), from its top left corner: a step 75 up and a top 45
        // above it, tied to each other by the 45 but to nothing fixed. Held at the point nearest
        // the part's bottom (the step, 75 up), from the fixed origin, not from a level a
        // dimension moves: changing the 45 moves the top, here as in any other view held so.
        let mut s = Sketch::new();
        let outline = [[0.0, 0.0], [150.0, 0.0], [150.0, -75.0], [100.0, -75.0], [100.0, -120.0], [50.0, -120.0], [50.0, -75.0], [0.0, -75.0]];
        for i in 0..outline.len() {
            s.line(outline[i], outline[(i + 1) % outline.len()], false);
        }
        s.dimension(DimensionKind::Linear, [100.0, -120.0], [100.0, -75.0], 90.0, 45.0, "d1", 0.0).unwrap();
        s.dimension(DimensionKind::Linear, [0.0, 0.0], [150.0, 0.0], 0.0, 150.0, "d2", 0.0).unwrap();
        let before = s.constraints.len();
        s.hold_levels([true, false], false);
        let held: Vec<(f64, f64, f64)> = s.constraints[before..]
            .iter()
            .filter(|k| k["type"] == "distance_y")
            .map(|k| (s.pos[k["p"].as_u64().unwrap() as usize][1], s.pos[k["q"].as_u64().unwrap() as usize][1], k["value"].as_f64().unwrap()))
            .collect();
        // (Both sides of the step, each held at 75: the top's level is held through the 45.)
        assert!(!held.is_empty() && held.iter().all(|h| *h == (-75.0, 0.0, 75.0)), "{held:?}");
    }

    #[test]
    fn a_level_in_line_with_a_tied_one_is_left_to_it() {
        // A plate 8 thick (dimensioned on its left), its bottom either side of a boss: the right
        // piece is at the same place as the left, which the 8 ties, so it is not held on its own
        // (it is held in line with it, and moves with it).
        let mut s = Sketch::new();
        for (a, b) in [([0.0, 0.0], [100.0, 0.0]), ([100.0, 0.0], [100.0, -8.0]), ([100.0, -8.0], [65.0, -8.0]), ([65.0, -8.0], [65.0, -28.0]), ([65.0, -28.0], [35.0, -28.0]), ([35.0, -28.0], [35.0, -8.0]), ([35.0, -8.0], [0.0, -8.0]), ([0.0, -8.0], [0.0, 0.0])] {
            s.line(a, b, false);
        }
        s.dimension(DimensionKind::Linear, [0.0, -8.0], [0.0, 0.0], 90.0, 8.0, "d1", 0.0).unwrap();
        let before = s.constraints.len();
        s.hold_levels([true, false], false);
        assert!(!s.constraints[before..].iter().any(|k| k["type"] == "distance_y" && s.pos[k["p"].as_u64().unwrap() as usize][1] == -8.0 && s.pos[k["q"].as_u64().unwrap() as usize][0] > 50.0), "{:?}", &s.constraints[before..]);
    }

    #[test]
    fn a_boss_is_made_round_from_a_frame_round_its_circle() {
        // The slot's sides run into the boss's circle in the top view, closing the plate's
        // outline off against it: cut from the outline, the corners behind the boss's front
        // would stay. The cut has a sketch of its own instead, a frame round the view with the
        // boss's circle in it, and takes the frame's region (less the circle): everything at
        // the boss's height but the boss, 15 to 25.
        let b = built("real/notched-boss.dxf");
        let features = b.design["features"].as_array().unwrap();
        let sketch = features.iter().find(|f| f["name"] == "Round bosses 1 sketch").unwrap();
        assert_eq!(sketch["plane"]["name"], features.iter().find(|f| f["name"] == "Top view").unwrap()["plane"]["name"]);
        let kinds: Vec<&str> = sketch["sketch"]["curves"].as_array().unwrap().iter().map(|c| c["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, vec!["circle", "line", "line", "line", "line"]);
        let cut = features.iter().find(|f| f["name"] == "Round bosses 1").unwrap();
        assert_eq!(cut["profiles"]["loops"], json!([["l1", "l2", "l3", "l4"]]));
        assert_eq!(cut["extent"]["start_offset"], "15");
        let distance = cut["extent"]["distance"].as_str().unwrap();
        let value = b.design["params"].as_array().unwrap().iter().find(|p| p["name"] == distance).map(|p| p["expr"].as_str().unwrap().to_string()).unwrap_or(distance.to_string());
        assert_eq!(value, "10");
    }

    #[test]
    fn a_leg_run_into_a_boss_is_held_on_it_and_tangent() {
        // The lug's side view: the leg's sides end on the boss's whole circle, square to its
        // radius, meeting no other line there. Each end is held on the circle and each side
        // tangent to it, so a dimension moving the boss takes the leg with it.
        let b = built("real/lug.dxf");
        let side = b.design["features"].as_array().unwrap().iter().find(|f| f["name"] == "Right view").unwrap();
        let curves = side["sketch"]["curves"].as_array().unwrap();
        let circle = curves.iter().position(|c| c["type"] == "circle").unwrap();
        let constraints = side["sketch"]["constraints"].as_array().unwrap();
        let on = constraints.iter().filter(|c| c["type"] == "point_on_curve" && c["c"] == circle).count();
        let tangent = constraints.iter().filter(|c| c["type"] == "tangent" && c["b"] == circle && curves[c["a"].as_u64().unwrap() as usize]["type"] == "line").count();
        assert_eq!((on, tangent), (2, 2));
    }

    #[test]
    fn the_l_bracket_is_three_sketches_and_an_extrude_and_two_intersects() {
        let b = built("l-bracket.dxf");
        assert!(b.solid);
        assert_eq!(b.sketched, vec![Role::Front, Role::Top, Role::Left]);
        // Each runs through the part, so its distance is the dimension giving that size: 30 deep
        // (d5, on the left view), 50 tall (d2) and 60 wide (d1).
        assert_eq!(
            extrudes(&b),
            vec![
                ("Front view extrude".into(), "new_body".into(), "d5".into()),
                ("Top view intersect".into(), "intersect".into(), "d2 + 20".into()),
                ("Left view intersect".into(), "intersect".into(), "d1 + 20".into()),
            ]
        );
        // (Each intersect 10 mm past the part each end, its caps off the part's faces.)
        assert!(b.design["features"].as_array().unwrap().iter().filter(|f| f["operation"] == "intersect").all(|f| f["extent"]["start_offset"] == "-10"));
        // The three extrudes, three overall sizes carried to the views that show them too, and the
        // 5 mm leg carried to the top view, where the leg's edges show it too.
        assert_eq!(b.linked, 7);
        // The front's L lands with its corner on the origin, Z drawn as the plane's -y.
        let front = &b.design["features"][0]["sketch"];
        let pos: Vec<[f64; 2]> = front["points"].as_array().unwrap().iter().map(|p| [p["pos"][0].as_f64().unwrap(), p["pos"][1].as_f64().unwrap()]).collect();
        assert!(pos.contains(&[60.0, 0.0]) && pos.contains(&[0.0, -50.0]) && pos.contains(&[5.0, -5.0]), "{pos:?}");
        assert_eq!(front["curves"].as_array().unwrap().len(), 6);
        let constraints: Vec<(String, f64)> = front["constraints"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["type"].as_str().unwrap().to_string(), c["value"].as_f64().unwrap_or(0.0)))
            .collect();
        let kinds = |t: &str| constraints.iter().filter(|c| c.0 == t).count();
        // The L's six edges are all level or upright, and held so; one corner sits on the origin.
        assert_eq!((kinds("horizontal"), kinds("vertical"), kinds("coincident")), (3, 3, 1));
        let dims: Vec<(String, f64)> = constraints.iter().filter(|c| c.0.starts_with("distance")).cloned().collect();
        let expect = [("distance_x", 60.0), ("distance_y", 50.0), ("distance_y", 5.0), ("distance_x", 5.0)];
        assert_eq!(dims, expect.map(|(t, v)| (t.to_string(), v)).to_vec());
        assert_eq!((b.placed.len(), b.unplaced.len()), (5, 0));
    }

    /// Where each of a drawing's dimensions went: the sketch's name, the constraint and value.
    fn dimensions(b: &Built) -> Vec<(String, String, f64)> {
        let mut out = Vec::new();
        for f in b.design["features"].as_array().unwrap().iter().filter(|f| f["type"] == "sketch") {
            for c in f["sketch"]["constraints"].as_array().unwrap().iter().filter(|c| c.get("param").is_some()) {
                out.push((f["name"].as_str().unwrap().into(), c["type"].as_str().unwrap().into(), c["value"].as_f64().unwrap()));
            }
        }
        out
    }

    #[test]
    fn every_dimension_of_the_plate_lands_and_drives_the_holes() {
        let b = built("plate-with-holes.dxf");
        assert!(b.unplaced.is_empty(), "{:?}", b.unplaced);
        let d = dimensions(&b);
        assert!(d.contains(&("Front view".into(), "distance_x".into(), 100.0)));
        assert!(d.contains(&("Front view".into(), "distance_y".into(), 6.0)));
        assert!(d.contains(&("Top view".into(), "distance_y".into(), 60.0)));
        // From the plate's corner to a hole's centre: both are in the top view's sketch.
        assert!(d.contains(&("Top view".into(), "distance_x".into(), 10.0)), "{d:?}");
        assert!(d.contains(&("Top view".into(), "diameter".into(), 8.0)), "{d:?}");
        // The holes are cut from their circles in the top view's sketch, through the plate's
        // thickness: the front view's 6 mm dimension, d2.
        let holes: Vec<_> = extrudes(&b).into_iter().filter(|e| e.1 == "cut").collect();
        assert_eq!(holes.len(), 4);
        assert!(holes.iter().all(|h| h.2 == "d2"), "{holes:?}");
        // Parameters are numbered across the design, extrudes included, each once.
        let mut names: Vec<String> = b.design["params"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().into()).collect();
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!((count, names.len()), (6, 6));
        // The width, dimensioned on the front view only, is carried to the top view as "d1".
        let width = b.design["params"].as_array().unwrap().iter().find(|p| p["expr"] == "d1").unwrap();
        let name = width["name"].as_str().unwrap();
        let top = b.design["features"].as_array().unwrap().iter().find(|f| f["name"] == "Top view").unwrap();
        let c = top["sketch"]["constraints"].as_array().unwrap().iter().find(|c| c["param"] == name).unwrap();
        assert_eq!((c["type"].as_str(), c["value"].as_f64()), (Some("distance_x"), Some(100.0)));
    }

    #[test]
    fn a_slots_length_to_its_round_ends_and_a_turned_dimension_are_placed() {
        // The spacer's slot, 20 over its R4 ends: its centres held 20 - 8 apart, by a parameter
        // of its own that follows the length.
        let b = built("real/spacer-r12.dxf");
        assert!(b.unplaced.is_empty(), "{:?}", b.unplaced);
        let params = b.design["params"].as_array().unwrap();
        let centres = params.iter().find(|p| p["name"].as_str().unwrap().ends_with("_centres")).unwrap();
        let length = centres["name"].as_str().unwrap().trim_end_matches("_centres");
        assert_eq!(centres["expr"], format!("{length} - 8"));
        assert!(params.iter().any(|p| p["name"] == length && p["expr"] == "20"));
        // A linear dimension turned to 135 degrees along the plate's slanted edge.
        let b = built("real/angled-plate.dxf");
        assert!(b.unplaced.is_empty(), "{:?}", b.unplaced);
    }

    #[test]
    fn a_dimension_from_an_extension_line_drawn_out_past_the_view_lands() {
        // The plate's 60 deep, on the top view, with one end out to the left of the view: where a
        // scan's extension line, drawn out from an edge or a centre line, ends.
        let path = format!("{}/tests/drawings/plate-with-holes.dxf", env!("CARGO_MANIFEST_DIR"));
        let mut d = dxf::read(&std::fs::read(path).unwrap()).unwrap();
        let l = views::find(&d, None);
        let top = l.views.iter().find(|v| v.role == Role::Top).unwrap();
        let left = top.extent[0][0];
        let mut moved = 0;
        for e in d.entities.iter_mut() {
            if let Shape::Dimension { value: Some(v), angle, to: Some(to), .. } = &mut e.shape {
                if (*v - 60.0).abs() < 1e-6 && (angle.rem_euclid(180.0) - 90.0).abs() < 1e-6 {
                    to[0] = left - 15.0;
                    moved += 1;
                }
            }
        }
        assert_eq!(moved, 1);
        let cuts = crate::features::find(&d, &l).cuts;
        let b = build("plate-with-holes", &d, &l, 1.0, true, &cuts);
        assert!(b.unplaced.is_empty(), "{:?}", b.unplaced);
        assert!(dimensions(&b).contains(&("Top view".into(), "distance_y".into(), 60.0)));
    }

    #[test]
    fn the_pocket_is_cut_from_the_top_views_sketch_with_its_dimensions() {
        let b = built("block-with-pocket.dxf");
        assert!(b.unplaced.is_empty(), "{:?}", b.unplaced);
        let d = dimensions(&b);
        assert!(d.contains(&("Top view".into(), "distance_x".into(), 40.0)));
        assert!(d.contains(&("Top view".into(), "distance_y".into(), 20.0)));
        // The pocket is cut from its rectangle in the top view's sketch: as deep as its 10 mm
        // depth dimension (d6, on the right view), starting at the 30 mm height (d2) less that.
        let pocket = b.design["features"].as_array().unwrap().iter().find(|f| f["name"] == "Pocket 1").unwrap();
        assert_eq!(pocket["profiles"]["loops"][0].as_array().unwrap().len(), 4);
        assert_eq!((pocket["extent"]["distance"].as_str(), pocket["extent"]["start_offset"].as_str()), (Some("d6"), Some("d2 - d6")));
        assert!(d.contains(&("Right view".into(), "distance_x".into(), 50.0)));
    }

    #[test]
    fn ends_a_micrometre_apart_across_a_rounding_boundary_are_one_point() {
        let mut s = Sketch::new();
        let a = s.point([10.0004, 5.0], "a".into());
        let b = s.point([10.0012, 5.0], "b".into());
        let c = s.point([10.0040, 5.0], "c".into());
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn a_dimension_rounded_to_a_tenth_shows_that_rounding_and_exact_ones_none() {
        assert_eq!(rounding(&[[-39.7, -161.7], [-39.7, -61.7]]), Some(0.1));
        assert_eq!(rounding(&[[12.35, 0.0], [20.0, 0.0]]), Some(0.01));
        assert_eq!(rounding(&[[60.0, 0.0], [120.0, 40.0]]), None);
        assert_eq!(rounding(&[[39.7413, 0.0], [0.0, 0.0]]), None);
    }

    #[test]
    fn a_typed_value_wins_over_the_measured_one() {
        assert_eq!(dimension_value(Some(9.8), Some("10")), Some(10.0));
        assert_eq!(dimension_value(Some(9.8), Some("%%c8")), Some(8.0));
        assert_eq!(dimension_value(Some(9.8), Some("\\A1;12,5")), Some(12.5));
        assert_eq!(dimension_value(Some(9.8), Some("<> TYP")), Some(9.8));
        assert_eq!(dimension_value(Some(9.8), Some("REF")), Some(9.8));
        assert_eq!(dimension_value(None, None), None);
        // A count in front is not the size.
        assert_eq!(dimension_value(Some(7.9), Some("2X %%c8 THRU")), Some(8.0));
        assert_eq!(dimension_value(Some(0.37), Some("4X %%c.375 THRU")), Some(0.375));
        assert_eq!(dimension_value(Some(4.9), Some("6 x Ø5")), Some(5.0));
        assert_eq!(dimension_value(Some(4.9), Some("6× R5")), Some(5.0));
        // A letter whose small letter is longer ("İ") does not split a character.
        assert_eq!(dimension_value(Some(4.9), Some("6İ x Ø5")), Some(6.0));
        assert_eq!(dimension_value(Some(4.9), Some("2 x İØ5")), Some(5.0));
        // A count in words: "OFF", "HOLES", "PLCS".
        assert_eq!(dimension_value(Some(5.9), Some("4 OFF %%c6")), Some(6.0));
        assert_eq!(dimension_value(Some(5.9), Some("4 HOLES Ø6")), Some(6.0));
        assert_eq!(dimension_value(Some(2.9), Some("2 PLCS R3")), Some(3.0));
        assert_eq!(dimension_value(Some(9.9), Some("3 OFF 10")), Some(10.0));
        // A number and a word that is no count keep the number.
        assert_eq!(dimension_value(Some(9.9), Some("10 OFFSET")), Some(10.0));
        assert_eq!(dimension_value(Some(9.9), Some("4 OFF")), Some(4.0));
        // A count joined by a dash.
        assert_eq!(dimension_value(Some(2.1), Some("8-R2")), Some(2.0));
        assert_eq!(dimension_value(Some(9.9), Some("2-Ø10")), Some(10.0));
        assert_eq!(dimension_value(Some(9.9), Some("4- %%c10")), Some(10.0));
        assert_eq!(dimension_value(Some(1.4), Some("1-1/2")), Some(1.5));
        assert_eq!(dimension_value(Some(2.9), Some("%%c3.000 B.C.")), Some(3.0));
        assert_eq!(dimension_value(Some(10.9), Some("%%c11 \\X4 DEEP")), Some(11.0));
        assert_eq!(dimension_value(Some(29.0), Some("{\\fArial;30}")), Some(30.0));
        // A number that is the size, not a count: "12 X 90° CSK" keeps 12 (the X is followed by a
        // number, so it reads as a count only with a symbol or decimal after it).
        assert_eq!(dimension_value(Some(11.9), Some("%%c12 X 90%%d CSK")), Some(12.0));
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
