//! Finds the holes and pockets a drawing shows, to cut from the solid the views make.
//!
//! A closed loop inside a view's outline (a circle, a closed polyline, or lines and arcs that
//! close up) is the end of something cut into the part along the view's line of sight. The other
//! views say how deep: a hole drawn as a circle in the top view shows in the front view as two
//! hidden lines, one at each side of the circle, running as deep as the hole goes. Hidden lines
//! at both sides give the depth. A circle with no lines at its sides in any other view is taken
//! as a hole straight through. Visible lines at its sides mean something standing up from the
//! part, such as a boss. The views' outlines make a boss square (the front and side views each
//! show it as a block), so when every view agrees that nothing else stands at its height, the
//! part around its circle is cut away down to where it starts, which leaves it round.

use crate::map::HashMap;

use crate::dxf::{Drawing, Point, Shape, Style};
use crate::geom::{self, Extent};
use crate::views::{Layout, Role, View};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub fn index(self) -> usize {
        match self {
            Axis::X => 0,
            Axis::Y => 1,
            Axis::Z => 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Hole { diameter: f64 },
    Pocket { width: f64, length: f64 },
    /// Any other closed shape, by the size of its box.
    Cutout { width: f64, length: f64 },
    /// A cone into the part around a hole: its widest diameter and included angle in degrees.
    Countersink { diameter: f64, angle: f64 },
    /// What is left standing around round bosses, cut away so they are round: the bosses'
    /// diameters. The cut's loop is the view's outline; the bosses' circles inside it are not cut.
    /// `others`: the view's other loops outside the bosses' circles (a stepped shaft's larger
    /// step round a smaller one), their regions cut too, as nothing but the bosses stands there.
    AroundBosses { diameters: Vec<f64>, others: Vec<Vec<usize>> },
}

#[derive(Clone, Debug)]
pub struct Cut {
    /// The view the loop is drawn in; the cut runs along its line of sight.
    pub role: Role,
    /// The loop's entities.
    pub entities: Vec<usize>,
    pub kind: Kind,
    /// Where the cut starts and ends along the line of sight, in drawing units from the part's
    /// lowest side.
    pub depth: [f64; 2],
    /// Whether it runs right through the part.
    pub through: bool,
    /// The draft angle of its sides in degrees: positive widens along the line of sight.
    pub taper: f64,
    /// The loops drawn inside this one (a counterbore's hole inside it): the cut takes the
    /// regions inside them too, so it is the whole shape, not a ring.
    pub inner: Vec<Vec<usize>>,
    /// A circle no line of the drawing draws, its centre (on the view) and diameter: a
    /// counterbore or countersink only a note gives. The cut's loop is this circle.
    pub circle: Option<(Point, f64)>,
    /// The thread a hole's note gives it ("M6", "M6x1", "10-24 UNC", or "tapped" for a tap of
    /// no size): the hole is cut at its drawn size, the thread marked on it.
    pub thread: Option<String>,
    /// A hole its note says is one of several equally spaced on a pitch circle ("6x Ø8 EQ SP ON
    /// 50 PCD") where fewer are drawn: how many in all and the circle's centre (on the view).
    pub pattern: Option<(usize, Point)>,
}

pub struct Found {
    pub cuts: Vec<Cut>,
    /// Hole notes read: the note, how many holes it was used for, and whether its depth was
    /// (where the other views show none).
    pub notes: Vec<(String, usize, bool)>,
    /// Hidden lines, in the views used, that no cut accounts for.
    pub unused_hidden: usize,
    /// Loops inside a view that were left alone because nothing showed how deep they go.
    pub unsure: usize,
}

/// The two world axes a view shows, across and up, and the one it looks along.
pub fn axes(role: Role) -> Option<([Axis; 2], Axis)> {
    match role {
        Role::Front => Some(([Axis::X, Axis::Z], Axis::Y)),
        Role::Top | Role::Bottom => Some(([Axis::X, Axis::Y], Axis::Z)),
        Role::Right | Role::Left => Some(([Axis::Y, Axis::Z], Axis::X)),
        Role::Other => None,
    }
}

/// The pitch circle's diameter a note gives: "ON 50 PCD", "PCD 50", "ON Ø50 PCD", "50 BCD", and
/// as American drawings write a bolt circle, "ON Ø2.500 B.C.", "ON 2.5 BOLT CIRCLE".
fn pcd_value(text: &str) -> Option<f64> {
    let u = crate::callouts::plain(text).to_uppercase().replace("P.C.D.", "PCD").replace("P.C.D", "PCD").replace("B.C.D.", "PCD").replace("B.C.D", "PCD").replace("BCD", "PCD");
    let u = u.replace("BOLT CIRCLE", "PCD").replace("B.C.", "PCD").replace("B/C", "PCD");
    let u: String = u.split_whitespace().map(|w| if w.trim_end_matches(['.', ',']) == "BC" { "PCD" } else { w }).collect::<Vec<_>>().join(" ");
    let words: Vec<String> = u.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != 'Ø').to_string()).collect();
    let k = words.iter().position(|w| w == "PCD")?;
    let number = |w: &String| w.trim_start_matches('Ø').parse::<f64>().ok();
    [k.wrapping_sub(1), k + 1].iter().filter_map(|&i| words.get(i)).find_map(number).filter(|&d| d > 0.0)
}

/// Whether `p` lies within `x` (to `tol`).
fn inside_extent(x: Extent, p: Point, tol: f64) -> bool {
    p[0] >= x[0][0] - tol && p[0] <= x[1][0] + tol && p[1] >= x[0][1] - tol && p[1] <= x[1][1] + tol
}

/// Where a point of a view is on the part, along the two axes the view shows, measured from the
/// part's lowest corner.
pub(crate) fn world(view: &View, p: Point) -> [f64; 2] {
    let [lo, hi] = view.extent;
    match view.role {
        Role::Bottom => [p[0] - lo[0], hi[1] - p[1]],
        Role::Left => [hi[0] - p[0], p[1] - lo[1]],
        _ => [p[0] - lo[0], p[1] - lo[1]],
    }
}

pub fn find(drawing: &Drawing, layout: &Layout) -> Found {
    let size = layout.part_size();
    let biggest = size.iter().flatten().fold(0.0f64, |a, b| a.max(*b));
    let tol = (biggest * 1e-3 + 1e-6).max(drawing.precision);
    let used: Vec<&View> = layout.views.iter().filter(|v| v.role != Role::Other).collect();
    // Views with no hidden lines (as Creo prints by default) cannot show a window through a
    // plate, in the plate's edge view, either: the views other than `role` that show `axis`.
    let blind = |role: Role, axis: Axis| {
        let showing: Vec<&&View> = used.iter().filter(|o| o.role != role && axes(o.role).is_some_and(|(s, _)| s.contains(&axis))).collect();
        !showing.is_empty() && showing.iter().all(|o| !o.entities.iter().any(|&i| drawing.entities[i].style == Style::Hidden))
    };
    // Thin along an axis: a plate cut from sheet, under a tenth of its other two sizes.
    let thin = |axis: usize| {
        let others: Vec<f64> = (0..3).filter(|&i| i != axis).filter_map(|i| size[i]).collect();
        others.len() == 2 && size[axis].is_some_and(|d| d > 0.0 && others.iter().all(|&o| d * 10.0 <= o))
    };

    let mut cuts = Vec::new();
    let mut explained: Vec<usize> = Vec::new();
    let mut unsure = 0;
    let callouts = crate::callouts::find(drawing);
    let depth_notes = crate::callouts::depth_notes(drawing);
    // The holes cut with a note: the cut, the note, the count it gives and the view.
    let mut noted: Vec<(usize, String, Option<usize>, Role)> = Vec::new();
    let mut notes: Vec<(String, usize, bool)> = Vec::new();
    let mut bosses: Vec<Boss> = Vec::new();
    // The box each cut takes, on the part's three axes.
    let mut boxes: Vec<[[f64; 2]; 3]> = Vec::new();
    for view in &used {
        let Some((shown, along)) = axes(view.role) else { continue };
        let found = loops(drawing, view, tol);
        for (entities, kind, extent) in found.iter().cloned() {
            // The loop's range on each axis the view shows.
            let [a, b] = [world(view, extent[0]), world(view, extent[1])];
            let ranges = [[a[0].min(b[0]), a[0].max(b[0])], [a[1].min(b[1]), a[1].max(b[1])]];

            let mut spans: Vec<[f64; 2]> = Vec::new();
            let mut standing = false;
            // Where visible lines at its sides in another view say it stands: (view, its span
            // along the line of sight, the axis of this view it shows).
            let mut stands: Vec<([f64; 2], usize)> = Vec::new();
            let mut hidden_used = Vec::new();
            // A circle whose width a visible line across an end of the part spans exactly, in a
            // view that sees the part from the side: the edge of a chamfered or turned-down end
            // seen end-on, not a hole.
            let mut end_face = false;
            for other in used.iter().filter(|o| o.role != view.role) {
                let Some((other_shown, _)) = axes(other.role) else { continue };
                // The other view must show the line of sight and one of this view's axes.
                let Some(d) = other_shown.iter().position(|&x| x == along) else { continue };
                let Some((k, side)) = shown.iter().enumerate().find_map(|(k, ax)| {
                    other_shown.iter().position(|x| x == ax).map(|side| (k, side))
                }) else {
                    continue;
                };
                // A scan's sizes, each rounded on its own, can be a step apart between views.
                // A range running to the part's edge (a slot or step open there).
                let extent = size[shown[k].index()].unwrap_or(f64::MAX);
                let open = [ranges[k][0] <= tol, ranges[k][1] >= extent - tol];
                let edges = sides(drawing, other, d, side, ranges[k], open, tol + 2.0 * drawing.precision);
                // Hidden sides another loop of this view fits better are that loop's (two holes
                // in line, 11 and 12 across, that a scan's tolerance cannot tell apart in a view
                // that sees them one behind the other).
                let fit = |r: [f64; 2], ids: &[usize]| {
                    let at: Vec<f64> = ids.iter().flat_map(|&i| straight(&drawing.entities[i].shape)).flat_map(|seg| [world(other, seg[0])[side], world(other, seg[1])[side]]).collect();
                    let (lo, hi) = at.iter().fold((f64::MAX, f64::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
                    (lo - r[0]).abs() + (hi - r[1]).abs()
                };
                let others_fit_better = |ids: &[usize]| {
                    let own = fit(ranges[k], ids);
                    found.iter().filter(|(e, _, _)| *e != entities).any(|(_, _, x)| {
                        let [p, q] = [world(view, x[0]), world(view, x[1])];
                        let r = [p[k].min(q[k]), p[k].max(q[k])];
                        fit(r, ids) + 1e-6 < own && (r[0] - ranges[k][0]).abs() < 2.0 * (tol + 2.0 * drawing.precision)
                    })
                };
                if let Some((span, ids)) = edges.hidden.filter(|(_, ids)| !others_fit_better(ids)) {
                    spans.push(span);
                    hidden_used.extend(ids);
                    // The pocket's floor and any other hidden line inside its box are its too.
                    hidden_used.extend(within(drawing, other, d, side, ranges[k], span, tol));
                } else if let Some(span) = edges.visible_span.filter(|&span| in_a_wall(drawing, other, d, side, ranges[k], span, tol + 2.0 * drawing.precision)) {
                    // A hole drawn cut in a section (its walls visible, the hatching either side
                    // too small to find on a coarse scan): its sides run between faces that carry
                    // on past them both ways, through a wall, where a boss's would stand out
                    // from a face to its own end.
                    spans.push(span);
                } else if edges.visible {
                    standing = true;
                    if let Some(span) = edges.visible_span {
                        stands.push((span, k));
                    }
                } else if matches!(kind, Kind::Hole { .. }) && end_edge(drawing, other, d, side, ranges[k], size[along.index()].unwrap_or(0.0), tol + 2.0 * drawing.precision) {
                    end_face = true;
                }
            }

            let depth_size = size[along.index()].unwrap_or(0.0);
            // A hole's note: its depth, where the other views show none (a blind hole they do
            // not show is otherwise cut through), from the face the view looks at.
            let note = match kind {
                Kind::Hole { diameter } => {
                    // (The view's holes, for a note's to be told by the row it points along.)
                    let holes: Vec<(Point, f64)> = found
                        .iter()
                        .filter_map(|(_, k, x)| match k {
                            Kind::Hole { diameter } => Some(([(x[0][0] + x[1][0]) / 2.0, (x[0][1] + x[1][1]) / 2.0], *diameter)),
                            _ => None,
                        })
                        .collect();
                    crate::callouts::for_hole(&callouts, [(extent[0][0] + extent[1][0]) / 2.0, (extent[0][1] + extent[1][1]) / 2.0], diameter, &holes)
                }
                _ => None,
            };
            // (A circle that is a note's counterbore takes its depth, not the hole's.)
            let note_depth = note
                .and_then(|(c, part)| match part {
                    crate::callouts::Part::Hole => c.depth,
                    crate::callouts::Part::Counterbore => c.counterbore.and_then(|(_, d)| d),
                    crate::callouts::Part::Countersink => None,
                })
                .filter(|&d| spans.is_empty() && !standing && d > tol && d < depth_size - tol);
            // A circle that is a note's countersink, its cone not drawn in the other views: the
            // cone, from the face the view looks at down to the hole inside it.
            if let (Some((c, crate::callouts::Part::Countersink)), Kind::Hole { diameter: outer }) = (note, &kind) {
                if spans.is_empty() && !standing {
                    if let Some(cut) = noted_countersink(view, &found, &entities, *outer, c, extent, depth_size, tol) {
                        match notes.iter_mut().find(|n| n.0 == c.text) {
                            Some(n) => {
                                n.1 += 1;
                                n.2 = true;
                            }
                            None => notes.push((c.text.clone(), 1, true)),
                        }
                        // (Patterned with its hole if the note says the holes go round a pitch circle.)
                        noted.push((cuts.len(), c.text.clone(), c.count, view.role));
                        cuts.push(cut);
                        continue;
                    }
                }
            }
            let thread = note.filter(|(_, part)| matches!(part, crate::callouts::Part::Hole)).and_then(|(c, _)| c.thread.clone());
            let note = note.map(|(c, _)| c);
            if let Some(c) = note {
                match notes.iter_mut().find(|n| n.0 == c.text) {
                    Some(n) => {
                        n.1 += 1;
                        n.2 |= note_depth.is_some();
                    }
                    None => notes.push((c.text.clone(), 1, note_depth.is_some())),
                }
            }
            // A depth note whose leader points into this loop and no loop inside it.
            let pocket_note: Option<(f64, String)> = depth_notes
                .iter()
                .filter(|(_, tip, _)| inside_extent(extent, *tip, tol))
                .filter(|(_, tip, _)| !found.iter().any(|(e, _, x)| *e != entities && inside_extent(*x, *tip, tol) && geom::width(*x) * geom::height(*x) < geom::width(extent) * geom::height(extent)))
                .find_map(|(d, _, text)| (d < &depth_size).then(|| (*d, text.clone())));
            let depth = if let Some(d) = note_depth {
                // The face nearest the viewer: the front (Y = 0), the top (Z = height), the
                // right (X = width); the bottom, the left at 0.
                Some(match view.role {
                    Role::Top | Role::Right => [depth_size - d, depth_size],
                    _ => [0.0, d],
                })
            } else if let Some(first) = spans.first() {
                // Where two views both show it, keep what they agree on.
                let mut d = *first;
                for s in &spans[1..] {
                    let both = [d[0].max(s[0]), d[1].min(s[1])];
                    if both[1] - both[0] > tol {
                        d = both;
                    }
                }
                Some([d[0].max(0.0), d[1].min(depth_size)])
            } else if let Some((d, text)) = pocket_note.filter(|_| !standing && !matches!(kind, Kind::Hole { .. })) {
                // A pocket's depth note on a leader into it ("6 DEEP"), where no view shows
                // how deep it goes: from the face the view looks at.
                match notes.iter_mut().find(|n| n.0 == text) {
                    Some(n) => n.1 += 1,
                    None => notes.push((text.clone(), 1, true)),
                }
                Some(match view.role {
                    Role::Top | Role::Right => [depth_size - d, depth_size],
                    _ => [0.0, d],
                })
            } else if end_face {
                None
            } else if !standing && (matches!(kind, Kind::Hole { .. }) || layout.flat() || (thin(along.index()) && blind(view.role, along))) && depth_size > 0.0 {
                // A hole, or any shape inside a plate's one view, goes through; so does any
                // shape in a plate's face where its edge views show no hidden lines at all.
                Some([0.0, depth_size])
            } else {
                None
            };
            // A circle with nothing at its sides: a countersink if hidden lines slope from its
            // sides to a smaller circle inside it; a hole through only if no other hidden line
            // falls within its width, which would mean something not understood.
            let depth = match depth {
                Some([0.0, d]) if spans.is_empty() && d == depth_size => {
                    if let Some((cut, ids)) = countersink(drawing, view, &used, &found, &entities, &kind, extent, tol) {
                        explained.extend(ids);
                        cuts.push(cut);
                        continue;
                    }
                    if hidden_within(drawing, view, &used, ranges, tol) {
                        unsure += 1;
                        continue;
                    }
                    Some([0.0, d])
                }
                other => other,
            };
            match depth {
                Some(depth) if depth[1] - depth[0] > tol => {
                    explained.extend(hidden_used);
                    // The same box cut already from another view (a step open at a corner shows
                    // as a loop in two views): once is enough.
                    let mut cube = [[0.0; 2]; 3];
                    cube[shown[0].index()] = ranges[0];
                    cube[shown[1].index()] = ranges[1];
                    cube[along.index()] = depth;
                    let same = |a: &[[f64; 2]; 3]| (0..3).all(|i| (a[i][0] - cube[i][0]).abs() <= tol && (a[i][1] - cube[i][1]).abs() <= tol);
                    if boxes.iter().any(same) {
                        continue;
                    }
                    boxes.push(cube);
                    let through = depth[0] <= tol && depth[1] >= depth_size - tol;
                    let inner = inside(&found, extent, tol);
                    // A counterbore or countersink only the note gives, no circle of its size
                    // drawn round the hole: cut on a circle of its own.
                    let extra = match (&kind, note) {
                        (Kind::Hole { diameter }, Some(c)) => noted_only(view, &found, &entities, *diameter, c, extent, depth_size, tol),
                        _ => None,
                    };
                    if let Some(c) = note {
                        noted.push((cuts.len(), c.text.clone(), c.count, view.role));
                    }
                    cuts.push(Cut { role: view.role, entities, kind, depth, through, taper: 0.0, inner, circle: None, thread, pattern: None });
                    if let (Some(c), Some(_)) = (note, &extra) {
                        noted.push((cuts.len(), c.text.clone(), c.count, view.role));
                    }
                    cuts.extend(extra);
                }
                _ if end_face => {}
                _ if !standing => unsure += 1,
                _ => {
                    // A circle standing up from a face: a boss, if the views agree where.
                    // The views can see it stand from different heights (one down through a slot
                    // beside it, another only above what stands in front of it), its top (or
                    // foot) the same: it stands over the height they all see.
                    if let (Kind::Hole { diameter }, Some((first, _))) = (&kind, stands.first()) {
                        let span = stands.iter().fold(*first, |a, (s, _)| [a[0].max(s[0]), a[1].min(s[1])]);
                        let end = |k: usize| stands.iter().all(|(s, _)| (s[k] - first[k]).abs() <= tol);
                        let agree = (end(0) || end(1)) && span[1] - span[0] > tol;
                        let on_something = span[0] > tol || span[1] < depth_size - tol;
                        if agree && on_something {
                            bosses.push(Boss { role: view.role, entities: entities.clone(), diameter: *diameter, ranges, span });
                        }
                    }
                }
            }
        }
    }
    bosses.extend(outline_bosses(drawing, &used, &size, tol));
    cuts.extend(around_bosses(drawing, &used, &bosses, &cuts, tol));

    // Holes equally spaced on a pitch circle where the drawing draws only one ("6x Ø8 EQ SP ON
    // 50 PCD"): patterned round the circle's centre, the centre of a circle through the hole
    // (the pitch circle drawn as a centre line) or else of a circle in the view the hole lies
    // the note's PCD from.
    let pitched = |t: &str| {
        let u = t.to_uppercase();
        ["EQ SP", "EQ. SP", "EQUI", "EQUALLY", "PCD", "P.C.D", "BCD", "B.C.D", "PITCH", "B.C.", "BOLT CIRCLE"].iter().any(|k| u.contains(k))
    };
    let centre_of = |i: usize| {
        cuts[i].circle.map(|(c, _)| c).or_else(|| {
            cuts[i].entities.iter().find_map(|&e| match drawing.entities[e].shape {
                Shape::Circle { centre, .. } => Some(centre),
                _ => None,
            })
        })
    };
    let mut patterned: Vec<(usize, usize, Point)> = Vec::new();
    for (i, text, count, role) in &noted {
        let Some(n) = count.filter(|&n| n >= 2) else { continue };
        // The only hole drawn for its note: every cut of the note (a counterbore's with its
        // hole's) on the one centre.
        let Some(own) = centre_of(*i) else { continue };
        let same: Vec<usize> = noted.iter().filter(|(_, t, _, _)| t == text).map(|(j, _, _, _)| *j).collect();
        if !pitched(text) || !same.iter().all(|&j| centre_of(j).is_some_and(|c| (c[0] - own[0]).hypot(c[1] - own[1]) <= tol)) {
            continue;
        }
        let Some(view) = used.iter().find(|v| v.role == *role) else { continue };
        let drawn = cuts[*i].entities.iter().find_map(|&e| match drawing.entities[e].shape {
            Shape::Circle { centre, radius } => Some((centre, radius)),
            _ => None,
        });
        let Some((hole, r)) = cuts[*i].circle.map(|(c, d)| (c, d / 2.0)).or(drawn) else { continue };
        let pcd = pcd_value(text);
        let circles: Vec<(Point, f64, bool)> = view
            .entities
            .iter()
            .filter_map(|&e| match drawing.entities[e].shape {
                Shape::Circle { centre, radius } if radius > 2.0 * r => Some((centre, radius, drawing.entities[e].style == Style::Centre)),
                _ => None,
            })
            .collect();
        let off = |c: Point| (c[0] - hole[0]).hypot(c[1] - hole[1]);
        let centre = circles
            .iter()
            .find(|(c, radius, centre_line)| *centre_line && (off(*c) - radius).abs() <= tol)
            .map(|(c, _, _)| *c)
            .or_else(|| pcd.and_then(|d| circles.iter().find(|(c, _, _)| (off(*c) - d / 2.0).abs() <= tol.max(0.01 * d)).map(|(c, _, _)| *c)));
        if let Some(c) = centre.filter(|c| off(*c) > tol) {
            patterned.push((*i, n, c));
        }
    }
    for (i, n, c) in patterned {
        cuts[i].pattern = Some((n, c));
    }

    // A turned part's one view: its circles centred on the centre line are holes across it (cut
    // through, side to side); its other closed shapes are its steps, nothing to cut.
    if let (true, Some([p, q])) = (layout.turned(), layout.turned) {
        let (k, at) = if (p[1] - q[1]).abs() < (p[0] - q[0]).abs() { (1, p[1]) } else { (0, p[0]) };
        cuts.retain(|c| {
            matches!(c.kind, Kind::Hole { .. })
                && c.entities.iter().any(|&e| drawing.entities[e].style == Style::Solid && matches!(drawing.entities[e].shape, Shape::Circle { centre, .. } if (centre[k] - at).abs() <= tol))
        });
    }
    explained.sort_unstable();
    explained.dedup();
    let hidden_total = used
        .iter()
        .flat_map(|v| v.entities.iter())
        .filter(|&&i| drawing.entities[i].style == Style::Hidden)
        .count();
    Found { cuts, notes, unused_hidden: hidden_total.saturating_sub(explained.len()), unsure }
}

/// A round boss: a circle in `role`'s view standing over `span` along its line of sight.
struct Boss {
    role: Role,
    /// Its circle.
    entities: Vec<usize>,
    diameter: f64,
    /// The circle's ranges on the two axes the view shows.
    ranges: [[f64; 2]; 2],
    span: [f64; 2],
}

/// Bosses that are part of a view's outline: a link's two bosses with a web between them, drawn
/// as whole circles in the top view. Another view shows each as a block standing above and below
/// the web; between the views, everything over a boss's width stands that tall, the web beside
/// it too. A whole circle in the outline whose width another view shows as a block over
/// heights where nothing but such blocks stands is a boss over those heights: above the highest
/// edge of the part outside the circles' widths, and below the lowest. `around_bosses` cuts the
/// rest away there (checking again that nothing else stands there).
fn outline_bosses(drawing: &Drawing, used: &[&View], size: &[Option<f64>; 3], tol: f64) -> Vec<Boss> {
    let mut out = Vec::new();
    for view in used {
        let Some((shown, along)) = axes(view.role) else { continue };
        let found = loops(drawing, view, tol);
        let in_loops: Vec<usize> = found.iter().flat_map(|(e, _, _)| e.iter().copied()).collect();
        let circles: Vec<(usize, f64, [[f64; 2]; 2])> = view.entities.iter().filter(|i| !in_loops.contains(i)).filter_map(|&i| {
            let e = &drawing.entities[i];
            match e.shape {
                Shape::Circle { centre, radius } if e.style == Style::Solid => {
                    let (a, b) = (world(view, [centre[0] - radius, centre[1] - radius]), world(view, [centre[0] + radius, centre[1] + radius]));
                    Some((i, 2.0 * radius, [[a[0].min(b[0]), a[0].max(b[0])], [a[1].min(b[1]), a[1].max(b[1])]]))
                }
                _ => None,
            }
        }).collect();
        if circles.len() < 2 {
            continue;
        }
        let height = size[along.index()].unwrap_or(0.0);
        for other in used.iter().filter(|o| o.role != view.role) {
            let Some((other_shown, _)) = axes(other.role) else { continue };
            let Some(d) = other_shown.iter().position(|&x| x == along) else { continue };
            let Some((k, side)) = shown.iter().enumerate().find_map(|(k, ax)| other_shown.iter().position(|x| x == ax).map(|side| (k, side))) else {
                continue;
            };
            let within = |x: f64| circles.iter().any(|(_, _, r)| x >= r[k][0] - tol && x <= r[k][1] + tol);
            // The heights of the part's edges across the line of sight, outside the circles.
            let mut levels: Vec<f64> = Vec::new();
            for &i in &other.entities {
                let e = &drawing.entities[i];
                if e.style != Style::Solid {
                    continue;
                }
                for seg in straight(&e.shape) {
                    let (p, q) = (world(other, seg[0]), world(other, seg[1]));
                    if (p[d] - q[d]).abs() > tol {
                        continue;
                    }
                    let mid = (p[side] + q[side]) / 2.0;
                    if !within(mid) {
                        levels.push(p[d]);
                    }
                }
            }
            let (Some(lo), Some(hi)) = (levels.iter().copied().reduce(f64::min), levels.iter().copied().reduce(f64::max)) else { continue };
            for span in [[hi, height], [0.0, lo]] {
                if span[1] - span[0] > tol && height > 0.0 {
                    out.extend(circles.iter().map(|&(i, diameter, ranges)| Boss { role: view.role, entities: vec![i], diameter, ranges, span }));
                }
            }
        }
    }
    out
}

/// The cuts that make bosses round: for each view and height, the view's outline cut over the
/// bosses' height, leaving their circles. Only where every other view agrees that nothing but
/// the bosses stands at that height, so nothing else is cut away.
fn around_bosses(drawing: &Drawing, used: &[&View], bosses: &[Boss], cuts: &[Cut], tol: f64) -> Vec<Cut> {
    let mut out = Vec::new();
    let mut done: Vec<usize> = Vec::new();
    for (i, b) in bosses.iter().enumerate() {
        if done.contains(&i) {
            continue;
        }
        let group: Vec<usize> = (i..bosses.len())
            .filter(|&j| bosses[j].role == b.role && (bosses[j].span[0] - b.span[0]).abs() <= tol && (bosses[j].span[1] - b.span[1]).abs() <= tol)
            .collect();
        done.extend(&group);
        let Some(view) = used.iter().find(|v| v.role == b.role) else { continue };
        let Some((shown, along)) = axes(b.role) else { continue };
        // Every other view showing the line of sight: within the bosses' height, its visible
        // lines are all within the bosses' sides. The lines that are not block it: a boss whose
        // circle stands from lower down (seen through a notch in a flange round it) is round
        // only above what stands beside it, so its height is cut back past them, from whichever
        // end leaves more, and checked again.
        let mut span = b.span;
        let mut checked = false;
        let mut clear = false;
        for _ in 0..4 {
            let mut blocks: Vec<[f64; 2]> = Vec::new();
            for other in used.iter().filter(|o| o.role != b.role) {
                let Some((other_shown, _)) = axes(other.role) else { continue };
                let Some(d) = other_shown.iter().position(|&x| x == along) else { continue };
                let Some((k, side)) = shown.iter().enumerate().find_map(|(k, ax)| other_shown.iter().position(|x| x == ax).map(|side| (k, side))) else {
                    continue;
                };
                checked = true;
                // A scan's sizes, each rounded on its own, can be a step apart between views.
                let slack = tol + 2.0 * drawing.precision;
                let within = |x: f64| group.iter().any(|&j| x >= bosses[j].ranges[k][0] - slack && x <= bosses[j].ranges[k][1] + slack);
                for &e in &other.entities {
                    let entity = &drawing.entities[e];
                    if entity.style != Style::Solid {
                        continue;
                    }
                    for seg in geom::segments(&entity.shape) {
                        for w in seg.windows(2) {
                            let (p, q) = (world(other, w[0]), world(other, w[1]));
                            let (lo, hi) = (p[d].min(q[d]), p[d].max(q[d]));
                            // Overlaps the bosses' height (not just touching it at an end).
                            if hi <= span[0] + tol || lo >= span[1] - tol {
                                continue;
                            }
                            if !(within(p[side]) && within(q[side])) {
                                blocks.push([lo, hi]);
                            }
                        }
                    }
                }
            }
            if blocks.is_empty() {
                clear = true;
                break;
            }
            let above = blocks.iter().map(|x| x[1]).fold(f64::MIN, f64::max);
            let below = blocks.iter().map(|x| x[0]).fold(f64::MAX, f64::min);
            span = if span[1] - above >= below - span[0] { [above.max(span[0]), span[1]] } else { [span[0], below.min(span[1])] };
            if span[1] - span[0] <= tol {
                break;
            }
        }
        if !checked || !clear {
            continue;
        }
        // The view's outline: its solid entities that are not in a loop inside it.
        let inner: Vec<usize> = cuts.iter().filter(|c| c.role == b.role).flat_map(|c| c.entities.iter().copied()).collect();
        let found = loops(drawing, view, tol);
        let in_loops: Vec<usize> = found.iter().flat_map(|(e, _, _)| e.iter().copied()).chain(inner).collect();
        let outline: Vec<usize> = view.entities.iter().copied().filter(|e| drawing.entities[*e].style == Style::Solid && !in_loops.contains(e)).collect();
        if outline.is_empty() {
            continue;
        }
        let boss_extents: Vec<Extent> = group.iter().filter_map(|&j| found.iter().find(|(e, _, _)| *e == bosses[j].entities).map(|(_, _, x)| *x)).collect();
        let within_boss = |e: &Extent| boss_extents.iter().any(|b| e[0][0] >= b[0][0] - tol && e[0][1] >= b[0][1] - tol && e[1][0] <= b[1][0] + tol && e[1][1] <= b[1][1] + tol);
        let others: Vec<Vec<usize>> = found.iter().filter(|(e, _, x)| !group.iter().any(|&j| bosses[j].entities == *e) && !within_boss(x)).map(|(e, _, _)| e.clone()).collect();
        out.push(Cut {
            role: b.role,
            entities: outline,
            kind: Kind::AroundBosses { diameters: group.iter().map(|&j| bosses[j].diameter).collect(), others },
            depth: span,
            through: false,
            taper: 0.0,
            // The bosses' circles.
            inner: group.iter().map(|&j| bosses[j].entities.clone()).collect(),
            circle: None,
            thread: None,
            pattern: None,
        });
    }
    out
}

/// Whether another view has a hidden line within `ranges` (the loop's ranges on the axes `view`
/// shows), on an axis it shares.
fn hidden_within(drawing: &Drawing, view: &View, used: &[&View], ranges: [[f64; 2]; 2], tol: f64) -> bool {
    let Some((shown, _)) = axes(view.role) else { return false };
    used.iter().filter(|o| o.role != view.role).any(|other| {
        let Some((other_shown, _)) = axes(other.role) else { return false };
        shown.iter().enumerate().any(|(k, ax)| {
            let Some(side) = other_shown.iter().position(|x| x == ax) else { return false };
            other.entities.iter().any(|&i| {
                drawing.entities[i].style == Style::Hidden
                    && geom::segments(&drawing.entities[i].shape).iter().flatten().any(|&p| {
                        let w = world(other, p);
                        w[side] > ranges[k][0] + tol && w[side] < ranges[k][1] - tol
                    })
            })
        })
    })
}

/// A countersink: the circle `outer` with a smaller circle at its centre, and in another view two
/// hidden lines sloping from the outer circle's sides to the inner one's. The cut starts at the
/// narrow end, from the circle there, and its sides draft out to the wide end.
#[allow(clippy::too_many_arguments)]
fn countersink(
    drawing: &Drawing,
    view: &View,
    used: &[&View],
    found: &[(Vec<usize>, Kind, Extent)],
    entities: &[usize],
    kind: &Kind,
    extent: Extent,
    tol: f64,
) -> Option<(Cut, Vec<usize>)> {
    let Kind::Hole { diameter: outer } = kind else { return None };
    let (shown, along) = axes(view.role)?;
    let centre = [(extent[0][0] + extent[1][0]) / 2.0, (extent[0][1] + extent[1][1]) / 2.0];
    let (inner_entities, inner) = found.iter().find_map(|(e, k, x)| match k {
        Kind::Hole { diameter } if diameter < outer && {
            let c = [(x[0][0] + x[1][0]) / 2.0, (x[0][1] + x[1][1]) / 2.0];
            (c[0] - centre[0]).abs() < tol && (c[1] - centre[1]).abs() < tol
        } => Some((e.clone(), *diameter)),
        _ => None,
    })?;
    let wc = world(view, centre);
    let (r_out, r_in) = (outer / 2.0, inner / 2.0);
    for other in used.iter().filter(|o| o.role != view.role) {
        let Some((other_shown, _)) = axes(other.role) else { continue };
        let Some(d) = other_shown.iter().position(|&x| x == along) else { continue };
        let Some((k, side)) = shown.iter().enumerate().find_map(|(k, ax)| other_shown.iter().position(|x| x == ax).map(|side| (k, side))) else {
            continue;
        };
        // Each side: a hidden line from the outer edge to the inner one, at the depths it gives.
        let mut ends = Vec::new();
        let mut ids = Vec::new();
        // (A view without the cone says nothing: the next is looked at, not the search given up.)
        let mut missing = false;
        for (out_at, in_at) in [(wc[k] - r_out, wc[k] - r_in), (wc[k] + r_out, wc[k] + r_in)] {
            let hit = other.entities.iter().find_map(|&i| {
                if drawing.entities[i].style != Style::Hidden {
                    return None;
                }
                straight(&drawing.entities[i].shape).into_iter().find_map(|seg| {
                    let (p, q) = (world(other, seg[0]), world(other, seg[1]));
                    let (p, q) = if (p[side] - out_at).abs() <= tol { (p, q) } else { (q, p) };
                    ((p[side] - out_at).abs() <= tol && (q[side] - in_at).abs() <= tol && (p[d] - q[d]).abs() > tol)
                        .then_some((i, p[d], q[d]))
                })
            });
            let Some((i, wide, narrow)) = hit else {
                missing = true;
                break;
            };
            ends.push((wide, narrow));
            ids.push(i);
        }
        if missing {
            continue;
        }
        let (wide, narrow) = ends[0];
        if (ends[1].0 - wide).abs() > tol || (ends[1].1 - narrow).abs() > tol {
            continue;
        }
        let half = ((r_out - r_in) / (wide - narrow).abs()).atan().to_degrees();
        // Cut from the narrow end towards the wide one: from the inner circle widening if the
        // wide end is further along the line of sight, else from the outer circle narrowing.
        let (entities, taper) = if wide > narrow { (inner_entities, half) } else { (entities.to_vec(), -half) };
        let start = if wide > narrow { inner } else { *outer };
        let start_extent = [[centre[0] - start / 2.0, centre[1] - start / 2.0], [centre[0] + start / 2.0, centre[1] + start / 2.0]];
        let cut = Cut {
            inner: inside(found, start_extent, tol),
            role: view.role,
            entities,
            kind: Kind::Countersink { diameter: *outer, angle: 2.0 * half },
            depth: [wide.min(narrow), wide.max(narrow)],
            through: false,
            taper,
            circle: None,
            thread: None,
            pattern: None,
        };
        return Some((cut, ids));
    }
    None
}

/// A countersink a note gives ("⌵Ø12 X 90°", 90° if it says no angle) on the circle of its size,
/// around the hole inside it: a cone from that circle on the face the view looks at (the top
/// face for a top view) narrowing to the hole.
#[allow(clippy::too_many_arguments)]
fn noted_countersink(view: &View, found: &[(Vec<usize>, Kind, Extent)], entities: &[usize], outer: f64, note: &crate::callouts::Callout, extent: Extent, depth_size: f64, tol: f64) -> Option<Cut> {
    let (_, angle) = note.countersink?;
    let angle = angle.filter(|a| *a > 10.0 && *a < 170.0).unwrap_or(90.0);
    let centre = [(extent[0][0] + extent[1][0]) / 2.0, (extent[0][1] + extent[1][1]) / 2.0];
    let (inner_entities, inner) = found.iter().find_map(|(e, k, x)| match k {
        Kind::Hole { diameter } if *diameter < outer - tol && {
            let c = [(x[0][0] + x[1][0]) / 2.0, (x[0][1] + x[1][1]) / 2.0];
            (c[0] - centre[0]).abs() < tol && (c[1] - centre[1]).abs() < tol
        } => Some((e.clone(), *diameter)),
        _ => None,
    })?;
    let half = angle / 2.0;
    let h = (outer - inner) / 2.0 / half.to_radians().tan();
    if h <= tol || h >= depth_size - tol {
        return None;
    }
    // The face nearest the viewer: the top (Z = height) and the right (X = width) are at the far
    // end of their axis, so the cone widens along it from the inner circle; the front, the left
    // and the bottom at 0, so it narrows along it from the outer circle.
    let far = matches!(view.role, Role::Top | Role::Right);
    let (entities, taper, start, depth) = if far { (inner_entities, half, inner, [depth_size - h, depth_size]) } else { (entities.to_vec(), -half, outer, [0.0, h]) };
    let start_extent = [[centre[0] - start / 2.0, centre[1] - start / 2.0], [centre[0] + start / 2.0, centre[1] + start / 2.0]];
    Some(Cut { inner: inside(found, start_extent, tol), role: view.role, entities, kind: Kind::Countersink { diameter: outer, angle }, depth, through: false, taper, circle: None, thread: None, pattern: None })
}

/// The counterbore or countersink a hole's note gives ("Ø6.6 THRU ⌴Ø11 ↧6.8", "⌵Ø12 X 90°")
/// when no circle of its size is drawn round the hole: a cut on a circle of its own, from the face
/// the view looks at. None when the circle is drawn (it is cut as itself), the hole is not the
/// note's hole, or the note gives no counterbore depth.
#[allow(clippy::too_many_arguments)]
fn noted_only(view: &View, found: &[(Vec<usize>, Kind, Extent)], entities: &[usize], hole: f64, note: &crate::callouts::Callout, extent: Extent, depth_size: f64, tol: f64) -> Option<Cut> {
    let close = |a: f64, b: f64| (a - b).abs() <= (0.005 * b).max(0.01);
    if !note.diameter.is_some_and(|d| close(hole, d)) {
        return None;
    }
    let centre = [(extent[0][0] + extent[1][0]) / 2.0, (extent[0][1] + extent[1][1]) / 2.0];
    let drawn = |d: f64| {
        found.iter().any(|(_, k, x)| {
            let c = [(x[0][0] + x[1][0]) / 2.0, (x[0][1] + x[1][1]) / 2.0];
            matches!(k, Kind::Hole { diameter } if close(*diameter, d)) && (c[0] - centre[0]).abs() < tol && (c[1] - centre[1]).abs() < tol
        })
    };
    let far = matches!(view.role, Role::Top | Role::Right);
    if let Some((d, Some(deep))) = note.counterbore {
        if d > hole + tol && !drawn(d) && deep > tol && deep < depth_size - tol {
            let depth = if far { [depth_size - deep, depth_size] } else { [0.0, deep] };
            return Some(Cut { role: view.role, entities: Vec::new(), kind: Kind::Hole { diameter: d }, depth, through: false, taper: 0.0, inner: vec![entities.to_vec()], circle: Some((centre, d)), thread: None, pattern: None });
        }
    }
    if let Some((d, angle)) = note.countersink {
        let angle = angle.filter(|a| *a > 10.0 && *a < 170.0).unwrap_or(90.0);
        let half = angle / 2.0;
        let h = (d - hole) / 2.0 / half.to_radians().tan();
        if d > hole + tol && !drawn(d) && h > tol && h < depth_size - tol {
            // From the far face the cone widens from the hole's own circle; from the near one
            // it narrows from a circle of the countersink's size.
            let kind = Kind::Countersink { diameter: d, angle };
            return Some(if far {
                Cut { role: view.role, entities: entities.to_vec(), kind, depth: [depth_size - h, depth_size], through: false, taper: half, inner: Vec::new(), circle: None, thread: None, pattern: None }
            } else {
                Cut { role: view.role, entities: Vec::new(), kind, depth: [0.0, h], through: false, taper: -half, inner: vec![entities.to_vec()], circle: Some((centre, d)), thread: None, pattern: None }
            });
        }
    }
    None
}

/// The loops among `found` lying inside the box `extent`, not touching it.
fn inside(found: &[(Vec<usize>, Kind, Extent)], extent: Extent, tol: f64) -> Vec<Vec<usize>> {
    found
        .iter()
        .filter(|(_, _, e)| {
            e[0][0] > extent[0][0] + tol && e[0][1] > extent[0][1] + tol && e[1][0] < extent[1][0] - tol && e[1][1] < extent[1][1] - tol
        })
        .map(|(entities, _, _)| entities.clone())
        .collect()
}

/// What a view shows at the two sides of a loop: straight lines along the line of sight at
/// both of the loop's edges.
struct Sides {
    /// The hidden lines' span along the line of sight, and the lines.
    hidden: Option<([f64; 2], Vec<usize>)>,
    visible: bool,
    /// Where visible lines stand at both sides, along the line of sight: what both sides cover.
    visible_span: Option<[f64; 2]>,
}

/// In `view`, the straight lines that run along its axis `d` and sit at `range[0]` or
/// `range[1]` on its axis `side`.
///
/// `open`: which ends of `range` are at the part's edge (a slot or step open there): no line
/// stands there, and hidden lines at the other end alone give its depth.
fn sides(drawing: &Drawing, view: &View, d: usize, side: usize, range: [f64; 2], open: [bool; 2], tol: f64) -> Sides {
    let mut hidden_at = [false, false];
    let mut visible_at = [false, false];
    let mut visible_spans: [Option<[f64; 2]>; 2] = [None, None];
    let mut span: Option<[f64; 2]> = None;
    let mut ids = Vec::new();
    for &i in &view.entities {
        let entity = &drawing.entities[i];
        if matches!(entity.style, Style::Centre | Style::Phantom) {
            continue;
        }
        for seg in straight(&entity.shape) {
            let (p, q) = (world(view, seg[0]), world(view, seg[1]));
            // A scrap a few times the drawing's precision long (a dash fragment on a scan) is not
            // a visible edge.
            if entity.style == Style::Solid && (p[0] - q[0]).hypot(p[1] - q[1]) < 5.0 * drawing.precision {
                continue;
            }
            // Along the line of sight: its other coordinate stays put.
            if (p[side] - q[side]).abs() > tol || (p[d] - q[d]).abs() <= tol {
                continue;
            }
            for (k, edge) in range.iter().enumerate() {
                if (p[side] - edge).abs() <= tol {
                    if entity.style == Style::Hidden {
                        hidden_at[k] = true;
                        let s = [p[d].min(q[d]), p[d].max(q[d])];
                        span = Some(span.map_or(s, |t| [t[0].min(s[0]), t[1].max(s[1])]));
                        ids.push(i);
                    } else {
                        visible_at[k] = true;
                        let v = [p[d].min(q[d]), p[d].max(q[d])];
                        visible_spans[k] = Some(visible_spans[k].map_or(v, |t| [t[0].min(v[0]), t[1].max(v[1])]));
                    }
                }
            }
        }
    }
    let hidden = ((hidden_at[0] || open[0]) && (hidden_at[1] || open[1]) && (hidden_at[0] || hidden_at[1])).then(|| (span.unwrap(), ids));
    let visible_span = match visible_spans {
        [Some(a), Some(b)] if a[0].max(b[0]) < a[1].min(b[1]) => Some([a[0].max(b[0]), a[1].min(b[1])]),
        _ => None,
    };
    Sides { hidden, visible: visible_at[0] && visible_at[1], visible_span }
}

/// Whether a visible straight line in `view` runs across its axis `d` (the line of sight of the
/// view the circle is in) at either end of the part (0 or `depth`), from `range[0]` to
/// `range[1]` on its axis `side` and no further, a chamfer (a slanted line) or a round (an arc)
/// leaving each of its ends: a turned end face as wide as the circle.
fn end_edge(drawing: &Drawing, view: &View, d: usize, side: usize, range: [f64; 2], depth: f64, tol: f64) -> bool {
    if depth <= tol {
        return false;
    }
    // Something other than `own` leaving `at`: an arc, or a line slanting to both axes.
    let eased = |own: usize, at: Point| {
        view.entities.iter().any(|&j| {
            let e = &drawing.entities[j];
            if j == own || e.style != Style::Solid {
                return false;
            }
            match &e.shape {
                Shape::Arc { .. } => geom::segments(&e.shape).iter().any(|s| [s[0], s[s.len() - 1]].iter().any(|p| (p[0] - at[0]).hypot(p[1] - at[1]) <= tol)),
                _ => straight(&e.shape).iter().any(|s| {
                    let near = [s[0], s[1]].iter().any(|p| (p[0] - at[0]).hypot(p[1] - at[1]) <= tol);
                    let (dx, dy) = ((s[1][0] - s[0][0]).abs(), (s[1][1] - s[0][1]).abs());
                    near && dx.min(dy) > 0.2 * dx.max(dy)
                }),
            }
        })
    };
    view.entities.iter().any(|&i| {
        let entity = &drawing.entities[i];
        entity.style == Style::Solid
            && straight(&entity.shape).iter().any(|seg| {
                let (p, q) = (world(view, seg[0]), world(view, seg[1]));
                let at_end = p[d].abs() <= tol || (p[d] - depth).abs() <= tol;
                let (lo, hi) = (p[side].min(q[side]), p[side].max(q[side]));
                (p[d] - q[d]).abs() <= tol && at_end && (lo - range[0]).abs() <= tol && (hi - range[1]).abs() <= tol && eased(i, seg[0]) && eased(i, seg[1])
            })
    })
}

/// Whether visible lines across the line of sight at both ends of `span` (on `view`'s axis `d`)
/// carry on past both sides of `range` (on its axis `side`): the faces of a wall the loop's
/// sides run through, not a boss's base and end.
fn in_a_wall(drawing: &Drawing, view: &View, d: usize, side: usize, range: [f64; 2], span: [f64; 2], tol: f64) -> bool {
    let past = tol.max(0.2 * (range[1] - range[0]));
    let mut reach = [[false; 2]; 2];
    for &i in &view.entities {
        let entity = &drawing.entities[i];
        if entity.style != Style::Solid {
            continue;
        }
        for seg in straight(&entity.shape) {
            let (p, q) = (world(view, seg[0]), world(view, seg[1]));
            if (p[d] - q[d]).abs() > tol {
                continue;
            }
            let (lo, hi) = (p[side].min(q[side]), p[side].max(q[side]));
            for (e, end) in span.iter().enumerate() {
                if (p[d] - end).abs() > tol {
                    continue;
                }
                // Out past the side, from it (a piece touching it, or one line across).
                if lo <= range[0] - past && hi >= range[0] - tol {
                    reach[e][0] = true;
                }
                if hi >= range[1] + past && lo <= range[1] + tol {
                    reach[e][1] = true;
                }
            }
        }
    }
    reach.iter().all(|r| r[0] && r[1])
}

/// The hidden entities of `view` lying inside the box `range` on its axis `side` by `span` on
/// its axis `d`.
fn within(drawing: &Drawing, view: &View, d: usize, side: usize, range: [f64; 2], span: [f64; 2], tol: f64) -> Vec<usize> {
    view.entities
        .iter()
        .copied()
        .filter(|&i| drawing.entities[i].style == Style::Hidden)
        .filter(|&i| {
            geom::segments(&drawing.entities[i].shape).iter().flatten().all(|&p| {
                let w = world(view, p);
                w[side] >= range[0] - tol && w[side] <= range[1] + tol && w[d] >= span[0] - tol && w[d] <= span[1] + tol
            })
        })
        .collect()
}

/// An entity's straight segments: a line, or a polyline's straight parts.
fn straight(shape: &Shape) -> Vec<[Point; 2]> {
    match shape {
        Shape::Line { a, b } => vec![[*a, *b]],
        Shape::Polyline { vertices, closed } => {
            let n = vertices.len();
            let count = if *closed { n } else { n.saturating_sub(1) };
            (0..count).filter(|&k| vertices[k].1.abs() < 1e-9).map(|k| [vertices[k].0, vertices[(k + 1) % n].0]).collect()
        }
        _ => Vec::new(),
    }
}

/// The closed loops of visible edges inside a view's outline, touching none of its sides: each
/// with its entities, what it looks like, and its box on the drawing.
fn loops(drawing: &Drawing, view: &View, tol: f64) -> Vec<(Vec<usize>, Kind, Extent)> {
    let [lo, hi] = view.extent;
    let inside = |e: Extent| {
        e[0][0] > lo[0] + tol && e[0][1] > lo[1] + tol && e[1][0] < hi[0] - tol && e[1][1] < hi[1] - tol
    };
    let mut out = Vec::new();
    // Ends of open pieces, to chain into loops.
    let mut open: Vec<(usize, Point, Point)> = Vec::new();
    for &i in &view.entities {
        let entity = &drawing.entities[i];
        if entity.style != Style::Solid || view.outline.contains(&i) {
            continue;
        }
        let segs = geom::segments(&entity.shape);
        let Some(extent) = geom::extent_of(&segs) else { continue };
        if !inside(extent) {
            continue;
        }
        match &entity.shape {
            Shape::Circle { radius, .. } => out.push((vec![i], Kind::Hole { diameter: 2.0 * radius }, extent)),
            Shape::Ellipse { .. } => out.push((vec![i], Kind::Cutout { width: geom::width(extent), length: geom::height(extent) }, extent)),
            Shape::Polyline { vertices, closed: true } => out.push((vec![i], shape_kind(vertices.len(), vertices.iter().all(|v| v.1.abs() < 1e-9), extent), extent)),
            _ => {
                let (first, last) = (segs[0][0], segs[segs.len() - 1][1]);
                open.push((i, first, last));
            }
        }
    }

    // Chain the open pieces: a group whose every end meets exactly one other end is a loop.
    let key = |p: Point| ((p[0] / tol).round() as i64, (p[1] / tol).round() as i64);
    let mut ends: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    for (k, (_, a, b)) in open.iter().enumerate() {
        ends.entry(key(*a)).or_default().push(k);
        ends.entry(key(*b)).or_default().push(k);
    }
    let mut seen = vec![false; open.len()];
    for start in 0..open.len() {
        if seen[start] {
            continue;
        }
        let mut group = vec![start];
        seen[start] = true;
        let mut k = 0;
        while k < group.len() {
            let (_, a, b) = open[group[k]];
            for p in [a, b] {
                for &m in &ends[&key(p)] {
                    if !seen[m] {
                        seen[m] = true;
                        group.push(m);
                    }
                }
            }
            k += 1;
        }
        let closed = group.iter().all(|&m| {
            let (_, a, b) = open[m];
            ends[&key(a)].len() == 2 && ends[&key(b)].len() == 2
        });
        if !closed || group.len() < 2 {
            continue;
        }
        let entities: Vec<usize> = group.iter().map(|&m| open[m].0).collect();
        let all_lines = entities.iter().all(|&i| matches!(drawing.entities[i].shape, Shape::Line { .. }));
        let extent = entities
            .iter()
            .filter_map(|&i| geom::extent_of(&geom::segments(&drawing.entities[i].shape)))
            .reduce(geom::union)
            .unwrap();
        out.push((entities.clone(), shape_kind(entities.len(), all_lines, extent), extent));
    }
    out.extend(open_to_edge(drawing, view, tol));
    out
}

/// Slots and steps open to an edge of the part: in this view, straight lines running in from one
/// side of the view's box and back out to the same side (a slot's two sides and its end), or out
/// to a side meeting it (a step at a corner), the box's sides between their ends edges of the
/// outline that run on across them (the floor's edges, seen from above, are the part's). They
/// and those edges make the loop; the cut takes the region they close (its sketch's curves, the
/// edges in pieces). Lines lying along the box's sides are the outline, not these.
fn open_to_edge(drawing: &Drawing, view: &View, tol: f64) -> Vec<(Vec<usize>, Kind, Extent)> {
    let [lo, hi] = view.extent;
    // Which side of the box a point is on: 0 left, 1 right, 2 bottom, 3 top.
    let side = |p: Point| -> Option<usize> {
        [(p[0] - lo[0]).abs(), (p[0] - hi[0]).abs(), (p[1] - lo[1]).abs(), (p[1] - hi[1]).abs()].iter().position(|&d| d <= tol)
    };
    let along_side = |a: Point, b: Point| {
        let near = |x: f64, y: f64| (x - y).abs() <= tol;
        (near(a[0], lo[0]) && near(b[0], lo[0])) || (near(a[0], hi[0]) && near(b[0], hi[0])) || (near(a[1], lo[1]) && near(b[1], lo[1])) || (near(a[1], hi[1]) && near(b[1], hi[1]))
    };
    let mut pieces: Vec<(usize, Point, Point)> = Vec::new();
    let mut edges: Vec<(usize, Point, Point)> = Vec::new();
    for &i in &view.entities {
        let e = &drawing.entities[i];
        if e.style != Style::Solid {
            continue;
        }
        let Shape::Line { a, b } = e.shape else { continue };
        if along_side(a, b) {
            edges.push((i, a, b));
        } else {
            pieces.push((i, a, b));
        }
    }
    let key = |p: Point| ((p[0] / tol).round() as i64, (p[1] / tol).round() as i64);
    let mut ends: HashMap<(i64, i64), Vec<usize>> = HashMap::default();
    for (k, (_, a, b)) in pieces.iter().enumerate() {
        ends.entry(key(*a)).or_default().push(k);
        ends.entry(key(*b)).or_default().push(k);
    }
    // Chains of pieces meeting end to end, two at each joint; each chain's two free ends.
    let mut out = Vec::new();
    let mut seen = vec![false; pieces.len()];
    for start in 0..pieces.len() {
        if seen[start] {
            continue;
        }
        let mut group = vec![start];
        seen[start] = true;
        let mut k = 0;
        let mut forked = false;
        while k < group.len() {
            let (_, a, b) = pieces[group[k]];
            for p in [a, b] {
                let here = &ends[&key(p)];
                forked |= here.len() > 2;
                for &m in here {
                    if !seen[m] {
                        seen[m] = true;
                        group.push(m);
                    }
                }
            }
            k += 1;
        }
        let free: Vec<Point> = group.iter().flat_map(|&m| [pieces[m].1, pieces[m].2]).filter(|p| ends[&key(*p)].len() == 1).collect();
        if forked || group.len() < 2 || free.len() != 2 {
            continue;
        }
        let (Some(s0), Some(s1)) = (side(free[0]), side(free[1])) else { continue };
        // The outline's edge along a side running on across a point (and the other end too,
        // when both are on that side).
        let covers = |s: usize, pts: &[Point]| {
            edges.iter().find(|&&(_, a, b)| {
                let on = |p: Point| {
                    let (u, l) = ([b[0] - a[0], b[1] - a[1]], (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-12));
                    let t = ((p[0] - a[0]) * u[0] + (p[1] - a[1]) * u[1]) / (l * l);
                    (-1e-9..=1.0 + 1e-9).contains(&t) && ((p[0] - a[0]) * u[1] - (p[1] - a[1]) * u[0]).abs() / l <= tol
                };
                let at = |p: Point| match s {
                    0 => (p[0] - lo[0]).abs() <= tol,
                    1 => (p[0] - hi[0]).abs() <= tol,
                    2 => (p[1] - lo[1]).abs() <= tol,
                    _ => (p[1] - hi[1]).abs() <= tol,
                };
                at(a) && at(b) && pts.iter().all(|&p| on(p))
            }).map(|e| e.0)
        };
        // A slot: both ends on one side, its edge running across both. A step at a corner: the
        // ends on two sides that meet, each side's edge running on from its end to that corner.
        let closing: Vec<usize> = if s0 == s1 {
            match covers(s0, &free) {
                Some(e) => vec![e],
                None => continue,
            }
        } else if (s0 < 2) != (s1 < 2) {
            let corner = |s: usize, t: usize| {
                let x = if s == 0 || t == 0 { lo[0] } else { hi[0] };
                let y = if s == 2 || t == 2 { lo[1] } else { hi[1] };
                [x, y]
            };
            let c = corner(s0, s1);
            match (covers(s0, &[free[0], c]), covers(s1, &[free[1], c])) {
                (Some(e0), Some(e1)) => vec![e0, e1],
                _ => continue,
            }
        } else {
            continue;
        };
        let mut entities: Vec<usize> = group.iter().map(|&m| pieces[m].0).collect();
        let extent = entities.iter().filter_map(|&i| geom::extent_of(&geom::segments(&drawing.entities[i].shape))).reduce(geom::union).unwrap();
        // Not the whole view across (an edge running from one side to the other is a step of
        // the outline itself, not a slot in it).
        if geom::width(extent) >= geom::width(view.extent) - tol || geom::height(extent) >= geom::height(view.extent) - tol {
            continue;
        }
        let sides = entities.len() + closing.len();
        entities.extend(closing);
        let kind = shape_kind(sides, true, extent);
        out.push((entities, kind, extent));
    }
    out
}

/// A loop of `sides` straight sides filling its box is a pocket; anything else a cutout.
fn shape_kind(sides: usize, straight: bool, extent: Extent) -> Kind {
    let (width, length) = (geom::width(extent), geom::height(extent));
    if straight && sides == 4 { Kind::Pocket { width, length } } else { Kind::Cutout { width, length } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{dxf, views};

    fn found(name: &str, setting: Option<views::Projection>) -> Found {
        let path = format!("{}/tests/drawings/{name}", env!("CARGO_MANIFEST_DIR"));
        let d = dxf::read(&std::fs::read(path).unwrap()).unwrap();
        find(&d, &views::find(&d, setting))
    }

    /// A plate 60 x 40 x 15 with a boss of 20 on it, third-angle: the front view sees the boss's
    /// sides from 5 up to its top at 25 (down through an opening beside it, as a section or a
    /// notch shows it), the right view from `right_from` up.
    fn boss_beside_plate(right_from: f64) -> Found {
        let line = |a: Point, b: Point| dxf::Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| vec![line([x0, y0], [x1, y0]), line([x1, y0], [x1, y1]), line([x1, y1], [x0, y1]), line([x0, y1], [x0, y0])];
        let mut entities = rect(0.0, 0.0, 60.0, 15.0);
        entities.extend([line([20.0, 5.0], [20.0, 25.0]), line([40.0, 5.0], [40.0, 25.0]), line([20.0, 25.0], [40.0, 25.0])]);
        entities.extend(rect(0.0, 35.0, 60.0, 75.0));
        entities.push(dxf::Entity { shape: Shape::Circle { centre: [30.0, 55.0], radius: 10.0 }, layer: "0".into(), style: Style::Solid });
        entities.extend(rect(80.0, 0.0, 120.0, 15.0));
        entities.extend([line([90.0, right_from], [90.0, 25.0]), line([110.0, right_from], [110.0, 25.0]), line([90.0, 25.0], [110.0, 25.0])]);
        let mut layers = HashMap::default();
        layers.insert("0".to_string(), dxf::Layer { linetype: "CONTINUOUS".into(), shown: true });
        let d = Drawing { units: dxf::Units::Millimetres, precision: 0.0, layers, entities, printed: None };
        find(&d, &views::find(&d, None))
    }

    fn round_boss_depth(f: &Found) -> Vec<[f64; 2]> {
        f.cuts.iter().filter(|c| matches!(c.kind, Kind::AroundBosses { .. })).map(|c| c.depth).collect()
    }

    #[test]
    fn a_boss_is_round_over_the_height_every_view_sees_it_stand() {
        // The right view sees the boss only above the plate: it stands from 15 to 25 there, and
        // from 5 in the front view; its top the same, it is round over 15 to 25.
        assert_eq!(round_boss_depth(&boss_beside_plate(15.0)), vec![[15.0, 25.0]]);
    }

    #[test]
    fn a_boss_is_round_only_above_what_stands_beside_it() {
        // Both views see it from 5, but the plate's top edge, at 15, crosses its height in both:
        // round only above it.
        assert_eq!(round_boss_depth(&boss_beside_plate(5.0)), vec![[15.0, 25.0]]);
    }

    #[test]
    fn round_a_shafts_smaller_end_the_larger_ends_ring_is_cut_too() {
        // The repo's stepped shaft: its end view's circles 40, 30 and 20 across. Cutting round
        // the 20 step (its far end), the 30 step's ring outside it is cut as well, and the 20's
        // own circle is left; round the 30 step, the 20 (inside it) is not cut.
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/drawings/real/stepped-shaft.dxf")).unwrap();
        let d = dxf::read(&bytes).unwrap();
        let f = find(&d, &views::find(&d, None));
        let radius = |ids: &Vec<usize>| ids.iter().find_map(|&i| match d.entities[i].shape { Shape::Circle { radius, .. } => Some(radius), _ => None });
        let mut rounds: Vec<(f64, Vec<f64>)> = f
            .cuts
            .iter()
            .filter_map(|c| match &c.kind {
                Kind::AroundBosses { diameters, others } => Some((diameters[0], others.iter().filter_map(radius).collect())),
                _ => None,
            })
            .collect();
        rounds.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(rounds, vec![(20.0, vec![15.0]), (30.0, vec![])]);
    }

    #[test]
    fn a_pitch_circles_diameter_is_read_from_its_note() {
        assert_eq!(pcd_value("6x Ø8 EQ SP ON 70 PCD"), Some(70.0));
        assert_eq!(pcd_value("4 HOLES Ø6 ON P.C.D. 50"), Some(50.0));
        assert_eq!(pcd_value("8x M6 ON Ø120 BCD"), Some(120.0));
        assert_eq!(pcd_value("6x Ø8 EQ SP"), None);
        assert_eq!(pcd_value("4X Ø.257 THRU EQUALLY SPACED ON Ø2.500 B.C."), Some(2.5));
        assert_eq!(pcd_value("6X Ø.25 THRU ON 4.0 BOLT CIRCLE"), Some(4.0));
        assert_eq!(pcd_value("4X Ø.257 ON Ø3 BC"), Some(3.0));
    }

    #[test]
    fn a_hole_drawn_once_on_its_pitch_circle_is_patterned() {
        let path = format!("{}/tests/drawings/real/pcd-flange.dxf", env!("CARGO_MANIFEST_DIR"));
        let d = dxf::read(&std::fs::read(path).unwrap()).unwrap();
        let mut l = views::find(&d, None);
        l.set_thickness(&d, None);
        let f = find(&d, &l);
        let patterned: Vec<(usize, Point)> = f.cuts.iter().filter_map(|c| c.pattern).collect();
        assert_eq!(patterned, vec![(6, [60.0, 60.0])]);
        // A counterbored one: the hole and its counterbore, both.
        let path = format!("{}/tests/drawings/real/pcd-counterbored-flange.dxf", env!("CARGO_MANIFEST_DIR"));
        let d = dxf::read(&std::fs::read(path).unwrap()).unwrap();
        let mut l = views::find(&d, None);
        l.set_thickness(&d, None);
        let f = find(&d, &l);
        let patterned: Vec<(usize, Point)> = f.cuts.iter().filter_map(|c| c.pattern).collect();
        assert_eq!(patterned, vec![(6, [60.0, 60.0]), (6, [60.0, 60.0])]);
        // A countersunk one: the hole and its countersink, both.
        let path = format!("{}/tests/drawings/real/pcd-countersunk-flange.dxf", env!("CARGO_MANIFEST_DIR"));
        let d = dxf::read(&std::fs::read(path).unwrap()).unwrap();
        let mut l = views::find(&d, None);
        l.set_thickness(&d, None);
        let f = find(&d, &l);
        let patterned: Vec<(bool, usize)> = f.cuts.iter().filter_map(|c| c.pattern.map(|(n, _)| (matches!(c.kind, Kind::Countersink { .. }), n))).collect();
        assert_eq!(patterned, vec![(false, 6), (true, 6)]);
    }

    #[test]
    fn the_plates_four_holes_go_through_from_the_top() {
        let f = found("plate-with-holes.dxf", None);
        assert_eq!(f.cuts.len(), 4);
        for c in &f.cuts {
            assert_eq!(c.role, Role::Top);
            assert_eq!(c.kind, Kind::Hole { diameter: 8.0 });
            assert!(c.through);
            assert_eq!(c.depth, [0.0, 6.0]);
        }
        assert_eq!(f.unused_hidden, 0);
    }

    #[test]
    fn told_first_angle_the_plates_holes_still_go_through_along_the_other_axis() {
        let f = found("plate-with-holes.dxf", Some(views::Projection::First));
        assert_eq!(f.cuts.len(), 4);
        assert!(f.cuts.iter().all(|c| c.role == Role::Front && c.through));
    }

    #[test]
    fn the_blocks_pocket_is_10_deep_from_the_top_face() {
        let f = found("block-with-pocket.dxf", None);
        assert_eq!(f.cuts.len(), 1);
        let c = &f.cuts[0];
        assert_eq!(c.role, Role::Top);
        assert_eq!(c.kind, Kind::Pocket { width: 40.0, length: 20.0 });
        assert_eq!(c.depth, [20.0, 30.0]);
        assert!(!c.through);
        assert_eq!(f.unused_hidden, 0);
    }

    #[test]
    fn a_blind_hole_and_a_pocket_drawn_as_four_lines() {
        let f = found("block-with-blind-hole.dxf", None);
        let mut cuts: Vec<(Kind, [f64; 2], bool)> = f.cuts.iter().map(|c| (c.kind.clone(), c.depth, c.through)).collect();
        cuts.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
        assert_eq!(
            cuts,
            vec![
                (Kind::Hole { diameter: 10.0 }, [8.0, 20.0], false),
                (Kind::Pocket { width: 20.0, length: 20.0 }, [15.0, 20.0], false),
            ]
        );
        assert_eq!(f.unused_hidden, 0);
    }

    fn real(name: &str) -> Found {
        let path = format!("{}/tests/drawings/real/{name}", env!("CARGO_MANIFEST_DIR"));
        let d = dxf::read(&std::fs::read(path).unwrap()).unwrap();
        find(&d, &views::find(&d, None))
    }

    #[test]
    fn a_counterbore_is_two_cuts_and_a_countersink_a_cone_on_its_hole() {
        let f = real("countersunk-block.dxf");
        let mut cuts: Vec<(Kind, [f64; 2], f64)> = f.cuts.iter().map(|c| (c.kind.clone(), c.depth, c.taper)).collect();
        cuts.sort_by(|a, b| format!("{:?}", a.0).cmp(&format!("{:?}", b.0)));
        assert_eq!(cuts.len(), 4, "{cuts:?}");
        assert!(cuts.contains(&(Kind::Hole { diameter: 11.0 }, [16.0, 20.0], 0.0)));
        assert!(cuts.contains(&(Kind::Hole { diameter: 6.0 }, [0.0, 16.0], 0.0)));
        assert!(cuts.contains(&(Kind::Hole { diameter: 6.0 }, [0.0, 17.0], 0.0)));
        let csk = cuts.iter().find(|c| matches!(c.0, Kind::Countersink { .. })).unwrap();
        assert_eq!(csk.1, [17.0, 20.0]);
        assert!((csk.2 - 45.0).abs() < 1e-9);
        assert_eq!(f.unused_hidden, 0);
    }

    #[test]
    fn the_l_bracket_has_nothing_to_cut() {
        let f = found("l-bracket.dxf", None);
        assert!(f.cuts.is_empty());
        // Its one hidden line is the inside corner seen through the upright leg.
        assert_eq!(f.unused_hidden, 1);
        assert_eq!(f.unsure, 0);
    }
}
