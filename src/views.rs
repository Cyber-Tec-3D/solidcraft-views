//! Finds the views on a drawing and works out which is front, top and side.
//!
//! 1. Entities that touch are one group: a view's outline, its hidden lines and the centre lines
//!    that cross it hang together.
//! 2. The border goes, with the title block drawn against it: the group that surrounds everything
//!    else, when it is on a border layer, is a standard sheet size, or has dimensions inside it.
//! 3. A group inside another group's outline (holes inside a plate's top view) joins it.
//! 4. What is left are the views. Views whose outlines line up across or down the sheet are
//!    projections of one another; the view lined up both ways is the front.
//! 5. The projection (first- or third-angle) comes from the user's setting, a note on the
//!    drawing ("THIRD ANGLE PROJECTION"), the projection symbol in the title block, or where the
//!    top view sits; otherwise first-angle, the ISO default, is assumed and said so. The symbol is
//!    set aside before the views are grouped, so it is never taken for one.

use crate::map::HashMap;

use crate::dxf::{DimensionKind, Drawing, Point, Shape, Style};
use crate::geom::{self, Extent, Segment};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Projection {
    First,
    Third,
}

impl Projection {
    pub fn name(self) -> &'static str {
        match self {
            Projection::First => "first-angle",
            Projection::Third => "third-angle",
        }
    }
}

/// Where the projection came from, so the summary can say how sure it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Setting,
    Note,
    /// The projection symbol (ISO 5456-2): a truncated cone and its end view.
    Symbol,
    Layout,
    Assumed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Front,
    Top,
    Bottom,
    Left,
    Right,
    /// A view that does not line up with the front: a section, a detail, an isometric, or a
    /// view the plugin could not place.
    Other,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Front => "front",
            Role::Top => "top",
            Role::Bottom => "bottom",
            Role::Left => "left",
            Role::Right => "right",
            Role::Other => "other",
        }
    }
}

#[derive(Debug, Clone)]
pub struct View {
    pub role: Role,
    /// The box around the view's outline and hidden lines, without its centre lines, which run
    /// past the part.
    pub extent: Extent,
    /// Indexes into the drawing's entities.
    pub entities: Vec<usize>,
    /// Entities that are the view's outline though they lie inside its extent: a gear's teeth,
    /// drawn in from its tip circle (the extent stays the circle's).
    pub outline: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct Layout {
    /// Front first, then top or bottom, then the sides, then the rest.
    pub views: Vec<View>,
    /// The border and title block's entities, set aside.
    pub border: Vec<usize>,
    pub projection: Projection,
    pub source: Source,
    /// Groups of nothing but centre lines that belong to no view.
    pub loose: usize,
    /// Entities set aside as annotation: on a dimension or text layer, or in a group with no
    /// closed outline, such as a dimension exploded into plain lines.
    pub annotation: usize,
    /// The part's thickness (drawing units) when the drawing has one view, as a plate's does:
    /// from the import form or a note such as "6 MM PLATE". The view is then its top view.
    pub thickness: Option<(f64, Source)>,
    /// A drawing of one view that is a turned part's side view: the centre line it is
    /// symmetrical about, which diameters ("Ø") are measured across (drawing units, its ends
    /// past the view's). The part is the view's half on one side turned about it.
    pub turned: Option<[Point; 2]>,
    /// A plate's flat pattern: its bend lines with their notes, and how many bend lines have
    /// no note (left flat).
    pub bends: Vec<crate::sheet::Bend>,
    pub unnoted_bends: usize,
    /// The views' roles were given in the import form, not worked out.
    pub roles_given: bool,
    /// The views line up only roughly, not exactly (a drafting slip): by up to this much
    /// (drawing units); 0 when they line up exactly or there is one view.
    pub rough: f64,
    /// Sections drawn apart that are used: their label ("A-A"), the role they take and the view
    /// their cutting plane is drawn on.
    pub apart: Vec<(String, Role, Role)>,
    /// Views set aside as a disc the size of a disc-shaped front view: the same face drawn again
    /// (a part round from the front is not round from above or the side as well; two discs
    /// extruded and intersected are never the part).
    pub same_face: Vec<usize>,
}

/// One group of touching entities.
struct Group {
    entities: Vec<usize>,
    /// Outline and hidden lines only; none for a group of centre lines.
    outline: Option<Extent>,
    all: Extent,
}

impl Group {
    fn extent(&self) -> Extent {
        self.outline.unwrap_or(self.all)
    }
}

pub fn find(drawing: &Drawing, setting: Option<Projection>) -> Layout {
    let symbol = projection_symbol(drawing);
    let in_symbol = |i: usize| symbol.as_ref().is_some_and(|(_, ids)| ids.contains(&i));
    let detail = detail_circles(drawing);
    let mut annotation = drawing.entities.iter().enumerate().filter(|&(i, e)| (annotation_layer(&e.layer) || in_symbol(i) || detail.contains(&i)) && !geom::segments(&e.shape).is_empty()).count();
    let pieces: Vec<(usize, Vec<Segment>, bool)> = drawing
        .entities
        .iter()
        .enumerate()
        .filter(|&(i, e)| !annotation_layer(&e.layer) && !in_symbol(i) && !detail.contains(&i))
        .filter_map(|(i, e)| {
            let segs = geom::segments(&e.shape);
            let axis = matches!(e.style, Style::Centre | Style::Phantom);
            (!segs.is_empty()).then_some((i, segs, axis))
        })
        .collect();
    let (projection, source) = match setting {
        Some(p) => (p, Source::Setting),
        None => match (note(drawing), &symbol) {
            (Some(p), _) => (p, Source::Note),
            (None, Some((p, _))) => (*p, Source::Symbol),
            (None, None) => (Projection::First, Source::Assumed),
        },
    };
    let empty = Layout { views: Vec::new(), border: Vec::new(), projection, source, loose: 0, annotation: 0, thickness: None, turned: None, bends: Vec::new(), unnoted_bends: 0, roles_given: false, rough: 0.0, apart: Vec::new(), same_face: Vec::new() };
    let Some(all) = pieces.iter().filter_map(|(_, s, _)| geom::extent_of(s)).reduce(geom::union) else {
        return empty;
    };
    let size = geom::width(all).max(geom::height(all));
    // Things that meet: exactly, for CAD geometry; within its precision, for a scan.
    let tol = (size * 1e-5).max(1e-9).max(drawing.precision);

    let mut groups = touching_groups(&pieces, all, tol);
    // A hidden edge lies within the part's visible outline, always: a view's size is its visible
    // lines' box. (A dash of a centre line past the part, read as a hidden line on a coarse scan,
    // would make the view wider and keep it from lining up with the others.)
    // And, on a printed page, not a line dangling from it: a leader to a hole, an extension line
    // from an edge, a stroke of a note's lettering where the leader runs into it. Lines with a free end are
    // left out of the box, again and again, until every end meets another (what is left is
    // the outline and the lines across it); where nothing would be left, all count.
    for g in groups.iter_mut().filter(|g| g.outline.is_some()) {
        let solid: Vec<usize> = g.entities.iter().copied().filter(|&i| drawing.entities[i].style == Style::Solid).collect();
        let kept = if drawing.printed.is_some() { without_dangling(drawing, &solid, tol) } else { solid.clone() };
        let visible = kept.iter().map(|&i| &drawing.entities[i]).filter_map(|e| geom::extent_of(&geom::segments(&e.shape))).reduce(geom::union);
        if visible.is_some() {
            g.outline = visible;
        }
    }

    // 2. The border, with whatever touches it; and again, for a sheet drawn with its edge and a
    // frame inside it (the frame then holds every other group, as the edge did).
    let mut border = Vec::new();
    let mut border_outline: Option<Extent> = None;
    for _ in 0..3 {
        if groups.len() <= 1 {
            break;
        }
        let Some(b) = groups.iter().position(|g| {
            // It holds every group that matters: a note or a stray mark outside it (a scale note
            // under the frame, a speck on a scan) does not stop a border being one; only
            // something reaching across it does.
            g.outline.is_some_and(|o| {
                let big = geom::width(o).max(geom::height(o));
                let apart = |e: Extent| e[0][0] > o[1][0] || e[1][0] < o[0][0] || e[0][1] > o[1][1] || e[1][1] < o[0][1];
                groups.iter().all(|h| {
                    std::ptr::eq(g, h)
                        || geom::contains(o, h.all, tol)
                        || apart(h.all)
                        || geom::width(h.all).max(geom::height(h.all)) < big * 0.03
                })
            })
        }) else {
            break;
        };
        // (Again only for a frame just inside the first border, each side at least four fifths
        // of it, as an ISO frame's 20 mm binding margin leaves on A4: a part's outline inside a
        // border is no border, however it is dimensioned.)
        let inner = match (border_outline, groups[b].outline) {
            (Some(p), Some(o)) => geom::width(o) >= 0.8 * geom::width(p) && geom::height(o) >= 0.8 * geom::height(p),
            _ => true,
        };
        if !(inner && (is_border(drawing, &groups[b]) || frames_views(drawing, &groups, b, tol))) {
            break;
        }
        border_outline = groups[b].outline;
        border.extend(groups.remove(b).entities);
    }

    // 3. Groups inside another group's outline join it. Largest first, so a parent is placed
    // before what is inside it.
    groups.sort_by(|a, b| area(b.extent()).total_cmp(&area(a.extent())));
    let mut root: Vec<usize> = (0..groups.len()).collect();
    // Groups inside a view's box but clear of its part (lettering on a printed sheet): no view
    // of their own either.
    let mut clear_of_part = vec![false; groups.len()];
    for i in 0..groups.len() {
        let inner = groups[i].extent();
        let boxed: Vec<usize> = (0..i).filter(|&j| groups[j].outline.is_some_and(|o| geom::contains(o, inner, tol)) && !outside_round(drawing, &groups[j], inner, tol)).collect();
        let parent = boxed
            .iter()
            .copied()
            .filter(|&j| !(drawing.printed.is_some() && outside_material(drawing, &groups[j], inner)))
            .min_by(|&a, &b| area(groups[a].extent()).total_cmp(&area(groups[b].extent())));
        match parent {
            Some(j) => root[i] = root[j],
            // (Only what is small beside the view, as lettering is: a view inside a larger
            // view's box, clear of it, is a view.)
            None => clear_of_part[i] = boxed.iter().any(|&j| geom::width(inner).max(geom::height(inner)) * 10.0 < geom::width(groups[j].extent()).max(geom::height(groups[j].extent()))),
        }
    }
    let mut views: Vec<View> = Vec::new();
    let mut index_of_root: HashMap<usize, usize> = HashMap::default();
    let mut loose = 0;
    for i in 0..groups.len() {
        let r = root[i];
        if r == i {
            if groups[i].outline.is_none() {
                loose += 1;
                continue;
            }
            if clear_of_part[i] {
                annotation += groups[i].entities.len();
                continue;
            }
            index_of_root.insert(i, views.len());
            views.push(View { role: Role::Other, extent: groups[i].extent(), entities: groups[i].entities.clone(), outline: Vec::new() });
        } else if let Some(&v) = index_of_root.get(&r) {
            let view = &mut views[v];
            view.entities.extend(&groups[i].entities);
            if let Some(o) = groups[i].outline {
                view.extent = geom::union(view.extent, o);
            }
        }
    }
    for view in &mut views {
        view.entities.sort_unstable();
    }
    // On a printed page, what only touches a view is not of it: a leader or an extension line
    // dangling from the outline, and the lettering of a note its leader runs into (as a PDF
    // prints lettering, in strokes). Set aside as annotation, so it is neither sketched nor cut.
    // (In a DXF these are dimensions, leaders and texts of their own; a line is the part's.)
    for view in &mut views {
        let decoration = if drawing.printed.is_some() { decoration(drawing, &view.entities, tol) } else { Vec::new() };
        if !decoration.is_empty() {
            annotation += decoration.len();
            view.entities.retain(|i| decoration.binary_search(i).is_err());
        }
    }
    // (The largest group, closed or not: what lettering is small beside.)
    let biggest_any = views.iter().map(|v| geom::width(v.extent).max(geom::height(v.extent))).fold(0.0, f64::max);
    // A view has a closed outline; a group without one is annotation drawn as plain lines.
    views.retain(|v| {
        let closed = has_loop(drawing, &v.entities, tol);
        if !closed {
            annotation += v.entities.len();
        }
        closed
    });
    // A group far smaller than the largest view is annotation too: a letter or digit drawn as
    // lines (as CAD programs export text), a projection symbol, an arrowhead.
    let biggest = views.iter().map(|v| geom::width(v.extent).max(geom::height(v.extent))).fold(0.0, f64::max).max(if drawing.printed.is_some() { biggest_any } else { 0.0 });
    views.retain(|v| {
        // (And a target or registration mark, a circle with lines crossing at its centre, as a
        // drilling template or a sheet's corners have, is no view, however it lines up.)
        let small = geom::width(v.extent).max(geom::height(v.extent)) < biggest * 0.04 || is_mark(drawing, &v.entities);
        if small {
            annotation += v.entities.len();
        }
        !small
    });

    // 4 and 5.
    let mut layout = Layout { views, border, projection, source, loose, annotation, thickness: None, turned: None, bends: Vec::new(), unnoted_bends: 0, roles_given: false, rough: 0.0, apart: Vec::new(), same_face: Vec::new() };
    name_views(&mut layout, tol);
    sections_apart(drawing, &mut layout, tol);
    same_face(drawing, &mut layout);
    layout
}

/// A view taken as the front's top or side that is a disc the size of the front's disc is the
/// same face drawn again, not a top or side view: set it aside.
fn same_face(drawing: &Drawing, layout: &mut Layout) {
    let disc = |v: &View| -> Option<f64> {
        let big = geom::width(v.extent).max(geom::height(v.extent));
        v.entities
            .iter()
            .filter_map(|&i| match (&drawing.entities[i].style, &drawing.entities[i].shape) {
                (Style::Solid, Shape::Circle { radius, .. }) => Some(2.0 * radius),
                _ => None,
            })
            .fold(None, |m: Option<f64>, d| Some(m.map_or(d, |m| m.max(d))))
            .filter(|&d| d >= 0.9 * big)
    };
    let Some(front) = layout.views.iter().find(|v| v.role == Role::Front).and_then(|v| disc(v)) else { return };
    for k in 0..layout.views.len() {
        let v = &layout.views[k];
        if matches!(v.role, Role::Front | Role::Other) {
            continue;
        }
        if disc(v).is_some_and(|d| (d / front - 1.0).abs() <= 0.02) {
            layout.views[k].role = Role::Other;
            layout.same_face.push(k);
        }
    }
}

/// A section drawn apart: a view labelled "SECTION A-A" (or "A-A") that does not line up with
/// the others, and a cutting plane marked A at either end across one of the views that does.
/// The section shows the part cut along that plane, looking across it: the plane holds the
/// cutting line's direction and the view's line of sight, so the section is the view (front,
/// top or side) that shows those two axes. When that view is not on the drawing already, and
/// the section is the part's size along both, the section is used as it, and its hatching
/// read as for any section.
fn sections_apart(drawing: &Drawing, layout: &mut Layout, tol: f64) {
    let texts: Vec<(Point, String)> = drawing
        .entities
        .iter()
        .filter_map(|e| match &e.shape {
            Shape::Text { at, text } => Some((*at, plain_text(text))),
            _ => None,
        })
        .collect();
    for (at, text) in &texts {
        let Some(letter) = section_label(text) else { continue };
        // The section: the unused view the label is nearest, beside it.
        let near = |v: &View| {
            let [lo, hi] = v.extent;
            let dx = (lo[0] - at[0]).max(at[0] - hi[0]).max(0.0);
            let dy = (lo[1] - at[1]).max(at[1] - hi[1]).max(0.0);
            dx.hypot(dy)
        };
        let Some(k) = (0..layout.views.len())
            .filter(|&k| layout.views[k].role == Role::Other)
            .min_by(|&a, &b| near(&layout.views[a]).total_cmp(&near(&layout.views[b])))
        else {
            continue;
        };
        let section = &layout.views[k];
        let big = geom::width(section.extent).max(geom::height(section.extent));
        if near(section) > 0.5 * big {
            continue;
        }
        // The cutting plane: two lone letters, one either side of another view.
        let marks: Vec<Point> = texts.iter().filter(|(_, t)| t.len() == 1 && t.starts_with(letter)).map(|(p, _)| *p).collect();
        let mut plane = None;
        for (i, a) in marks.iter().enumerate() {
            for b in &marks[i + 1..] {
                let across = (b[0] - a[0]).abs() >= (b[1] - a[1]).abs();
                let (ax, other) = if across { (0, 1) } else { (1, 0) };
                let (lo, hi) = (a[ax].min(b[ax]), a[ax].max(b[ax]));
                let level = (a[other] + b[other]) / 2.0;
                if let Some(j) = (0..layout.views.len()).find(|&j| {
                    let v = &layout.views[j];
                    j != k && v.extent[0][ax] >= lo - tol && v.extent[1][ax] <= hi + tol && level >= v.extent[0][other] - tol && level <= v.extent[1][other] + tol
                }) {
                    plane = Some((j, ax));
                }
            }
        }
        let Some((j, ax)) = plane else { continue };
        // A drawing of that view and the section alone: nothing lines up to say what the view is,
        // so it is the plan, the cut drawn across it as usual.
        let cut_was_other = layout.views[j].role == Role::Other;
        if cut_was_other {
            if layout.views.iter().any(|v| v.role != Role::Other) {
                continue;
            }
            layout.views[j].role = Role::Top;
        }
        let cut_on = layout.views[j].role;
        let Some((shown, along)) = crate::features::axes(cut_on) else { continue };
        let want = [shown[ax], along];
        let Some(role) = [Role::Front, Role::Top, Role::Right].into_iter().find(|&r| {
            crate::features::axes(r).is_some_and(|(s, _)| (s[0] == want[0] && s[1] == want[1]) || (s[0] == want[1] && s[1] == want[0]))
        }) else {
            if cut_was_other {
                layout.views[j].role = Role::Other;
            }
            continue;
        };
        let taken = layout.views.iter().any(|v| v.role == role || (role == Role::Top && v.role == Role::Bottom) || (role == Role::Right && v.role == Role::Left));
        if taken {
            if cut_was_other {
                layout.views[j].role = Role::Other;
            }
            continue;
        }
        // The part's size along the two axes the section shows, as the other views draw it.
        let size = layout.part_size();
        let (s, _) = crate::features::axes(role).unwrap();
        let sizes = [size[s[0].index()], size[s[1].index()]];
        let fits = |want: Option<f64>, got: f64| want.is_none_or(|w| (got - w).abs() <= 0.02 * w + tol);
        let ext = layout.views[k].extent;
        let fits_size = fits(sizes[0], geom::width(ext)) && fits(sizes[1], geom::height(ext));
        if !fits_size {
            // (The plan given its role above stays: the section did not fit, so leave both.)
            if cut_was_other {
                layout.views[j].role = Role::Other;
            }
            continue;
        }
        layout.views[k].role = role;
        layout.apart.push((format!("{letter}-{letter}"), role, cut_on));
    }
    let rank = |r: Role| [Role::Front, Role::Top, Role::Bottom, Role::Right, Role::Left, Role::Other].iter().position(|&x| x == r);
    layout.views.sort_by_key(|v| rank(v.role));
}

/// A text as it reads: an MTEXT's formatting codes (\A1; \P {\fArial|b0;...}) and braces
/// taken out, upper case, trimmed.
fn plain_text(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('P') | Some('~') => out.push(' '),
                Some('\\') => out.push('\\'),
                Some(c) if c.is_ascii_alphabetic() => {
                    // A code with a value runs to its semicolon.
                    if matches!(c, 'A' | 'C' | 'c' | 'F' | 'f' | 'H' | 'h' | 'Q' | 'q' | 'T' | 't' | 'W' | 'w' | 'p') {
                        for c in chars.by_ref() {
                            if c == ';' {
                                break;
                            }
                        }
                    }
                }
                _ => {}
            },
            '{' | '}' => {}
            c => out.push(c),
        }
    }
    out.trim().to_ascii_uppercase()
}

/// The letter of a section's label: "SECTION A-A", "A-A", "SECTION A - A" (the same letter
/// twice, a dash between).
fn section_label(text: &str) -> Option<char> {
    let t: String = text.trim_start_matches("SECTION").chars().filter(|c| !c.is_whitespace()).map(|c| if c == '–' || c == '—' { '-' } else { c }).collect();
    let mut cs = t.chars();
    match (cs.next(), cs.next(), cs.next(), cs.next()) {
        (Some(a), Some('-'), Some(b), None) if a == b && a.is_ascii_uppercase() => Some(a),
        _ => None,
    }
}

/// Whether a layer's name says it holds dimensions, text or other annotation, or marks etched or
/// engraved on the part (a laser cutting drawing's part number or bend marks), which are not cut.
fn annotation_layer(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    let marks = n.split(|c: char| !c.is_ascii_alphabetic()).any(|w| w.starts_with("ETCH") || w.starts_with("ENGRAV") || w.starts_with("SCRIB") || w == "MARKING" || w == "MARKINGS");
    n.contains("DIM") || n.contains("ANNO") || n.contains("HATCH") || n.contains("NOTE") || n == "TEXT" || n.contains("LEADER") || marks
}

/// Whether `inner` lies wholly outside a round outline, though inside the box around it: the
/// corners of a disc's box are not the disc, and a title lettered there (as a sheet drawn on the
/// part's own page has) is not of the part.
fn outside_round(drawing: &Drawing, g: &Group, inner: Extent, tol: f64) -> bool {
    let Some(o) = g.outline else { return false };
    let round = g.entities.iter().filter_map(|&i| match (&drawing.entities[i].style, &drawing.entities[i].shape) {
        (Style::Solid, Shape::Circle { centre, radius }) => Some((*centre, *radius)),
        _ => None,
    });
    let Some((c, r)) = round.max_by(|a, b| a.1.total_cmp(&b.1)) else { return false };
    if (2.0 * r - geom::width(o)).abs() > 2.0 * tol || (2.0 * r - geom::height(o)).abs() > 2.0 * tol {
        return false;
    }
    let near = [c[0].clamp(inner[0][0], inner[1][0]), c[1].clamp(inner[0][1], inner[1][1])];
    dist(near, c) > r + tol
}

/// Whether `inner` lies clear of the part in `g`'s view, though inside the box around it: from
/// its corners and centre, each, a straight ray up, down, left or right meets nothing of the
/// view. Lettering over the narrow middle of an arm, on a printed sheet, is not of the arm;
/// anything inside a ring or a bore, the view all round it, still is.
fn outside_material(drawing: &Drawing, g: &Group, inner: Extent) -> bool {
    let segs: Vec<Segment> = g.entities.iter().filter(|&&i| drawing.entities[i].style == Style::Solid).flat_map(|&i| geom::segments(&drawing.entities[i].shape)).collect();
    if segs.is_empty() {
        return false;
    }
    // Whether a ray from p along axis k (0: x, 1: y), up (+) or down (-), meets a segment.
    let meets = |p: Point, k: usize, up: bool| {
        let o = 1 - k;
        segs.iter().any(|s| {
            let (a, b) = (s[0], s[1]);
            if (a[o] - p[o]) * (b[o] - p[o]) > 0.0 {
                return false;
            }
            let t = if (b[o] - a[o]).abs() < 1e-12 { 0.0 } else { (p[o] - a[o]) / (b[o] - a[o]) };
            let at = a[k] + (b[k] - a[k]) * t;
            if up { at >= p[k] } else { at <= p[k] }
        })
    };
    let clear = |p: Point| [(0, true), (0, false), (1, true), (1, false)].into_iter().any(|(k, up)| !meets(p, k, up));
    let (w, h) = (geom::width(inner), geom::height(inner));
    // (A line, or a thing hardly wider than one, is of the part's edges: lettering has area.)
    if w.min(h) < 0.1 * w.max(h) {
        return false;
    }
    let at = |fx: f64, fy: f64| [inner[0][0] + w * fx, inner[0][1] + h * fy];
    [at(0.5, 0.5), at(0.02, 0.02), at(0.98, 0.02), at(0.02, 0.98), at(0.98, 0.98)].into_iter().all(clear)
}

/// Whether the visible edges among `entities` close up somewhere: some run of them makes a loop.
fn has_loop(drawing: &Drawing, entities: &[usize], tol: f64) -> bool {
    let key = |p: [f64; 2]| ((p[0] / tol).round() as i64, (p[1] / tol).round() as i64);
    let mut ends: HashMap<(i64, i64), usize> = HashMap::default();
    for &i in entities {
        let e = &drawing.entities[i];
        if matches!(e.style, Style::Centre | Style::Phantom) {
            continue;
        }
        for seg in geom::segments(&e.shape) {
            if key(seg[0]) == key(seg[1]) {
                continue;
            }
            let n = ends.len();
            ends.entry(key(seg[0])).or_insert(n);
            let n = ends.len();
            ends.entry(key(seg[1])).or_insert(n);
        }
    }
    // An edge joining two ends already connected closes a loop. Edges that cross without sharing
    // an end stay apart, as loose dimension lines do.
    let mut parent: Vec<usize> = (0..ends.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for &i in entities {
        let e = &drawing.entities[i];
        if matches!(e.style, Style::Centre | Style::Phantom) {
            continue;
        }
        for seg in geom::segments(&e.shape) {
            if key(seg[0]) == key(seg[1]) {
                continue;
            }
            let (a, b) = (root(&mut parent, ends[&key(seg[0])]), root(&mut parent, ends[&key(seg[1])]));
            if a == b {
                return true; // this edge closes a loop
            }
            parent[a] = b;
        }
    }
    false
}

/// Groups entities whose segments touch, using a grid so a large drawing is not every entity
/// against every other.
fn touching_groups(pieces: &[(usize, Vec<Segment>, bool)], all: Extent, tol: f64) -> Vec<Group> {
    let n = pieces.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }

    let cells = 64usize;
    let cell = (geom::width(all).max(geom::height(all)) / cells as f64).max(tol);
    let col = |x: f64| (((x - all[0][0]) / cell).floor().max(0.0) as usize).min(cells - 1);
    let row = |y: f64| (((y - all[0][1]) / cell).floor().max(0.0) as usize).min(cells - 1);
    let mut grid: HashMap<(usize, usize), Vec<(usize, usize)>> = HashMap::default();
    for (p, (_, segs, _)) in pieces.iter().enumerate() {
        for (s, seg) in segs.iter().enumerate() {
            let e = geom::extent_of(&[*seg]).unwrap();
            for cx in col(e[0][0] - tol)..=col(e[1][0] + tol) {
                for cy in row(e[0][1] - tol)..=row(e[1][1] + tol) {
                    grid.entry((cx, cy)).or_default().push((p, s));
                }
            }
        }
    }
    // First the part's own lines; then each centre line joins what it touches (a hole's centre
    // lines join it to the block it is in), but one that runs through several views side by side
    // (a centre line drawn across a row of views) joins none, or it would make them one.
    let mut axis_touches: Vec<Vec<usize>> = vec![Vec::new(); n];
    for members in grid.values() {
        for (a, &(pa, sa)) in members.iter().enumerate() {
            for &(pb, sb) in &members[a + 1..] {
                if pa == pb || (pieces[pa].2 && pieces[pb].2) {
                    continue;
                }
                if geom::distance(pieces[pa].1[sa], pieces[pb].1[sb]) > tol {
                    continue;
                }
                match (pieces[pa].2, pieces[pb].2) {
                    (true, false) => axis_touches[pa].push(pb),
                    (false, true) => axis_touches[pb].push(pa),
                    _ => {
                        let (ra, rb) = (find(&mut parent, pa), find(&mut parent, pb));
                        if ra != rb {
                            parent[ra] = rb;
                        }
                    }
                }
            }
        }
    }
    let mut extent_of_root: HashMap<usize, Extent> = HashMap::default();
    for p in (0..n).filter(|&p| !pieces[p].2) {
        let r = find(&mut parent, p);
        if let Some(e) = geom::extent_of(&pieces[p].1) {
            let merged = extent_of_root.get(&r).map_or(e, |&x| geom::union(x, e));
            extent_of_root.insert(r, merged);
        }
    }
    let mut joins: Vec<(usize, Vec<usize>)> = Vec::new();
    for p in 0..n {
        let mut roots: Vec<usize> = axis_touches[p].iter().map(|&q| find(&mut parent, q)).collect();
        roots.sort_unstable();
        roots.dedup();
        let boxes: Vec<Extent> = roots.iter().filter_map(|r| extent_of_root.get(r).copied()).collect();
        let Some(&outer) = boxes.iter().max_by(|a, b| area(**a).total_cmp(&area(**b))) else { continue };
        if boxes.iter().all(|&b| geom::contains(outer, b, tol)) {
            joins.push((p, roots));
        }
    }
    for (p, roots) in joins {
        for r in roots {
            let (a, b) = (find(&mut parent, p), find(&mut parent, r));
            if a != b {
                parent[a] = b;
            }
        }
    }

    let mut by_root: HashMap<usize, Vec<usize>> = HashMap::default();
    for p in 0..n {
        let r = find(&mut parent, p);
        by_root.entry(r).or_default().push(p);
    }
    let mut groups: Vec<Group> = by_root
        .into_values()
        .map(|members| {
            let all = members.iter().filter_map(|&p| geom::extent_of(&pieces[p].1)).reduce(geom::union).unwrap();
            let outline =
                members.iter().filter(|&&p| !pieces[p].2).filter_map(|&p| geom::extent_of(&pieces[p].1)).reduce(geom::union);
            Group { entities: members.iter().map(|&p| pieces[p].0).collect(), outline, all }
        })
        .collect();
    // A steady order, whatever order the map gave.
    groups.sort_by_key(|g| g.entities[0]);
    groups
}

/// Whether the group that surrounds everything is a border, not a view of a part with features
/// inside it.
/// A view's entities (sorted) that are not of the part: its solid lines dangling from the rest
/// (see `without_dangling`), and, of what is left, the small pieces apart from its outline made
/// of nothing but straight lines (the closed loops of letters drawn in strokes: an O, a 6),
/// under a fortieth of the outline's size. Circles and arcs, a hole's, stay. Sorted.
fn decoration(drawing: &Drawing, entities: &[usize], tol: f64) -> Vec<usize> {
    let solid: Vec<usize> = entities.iter().copied().filter(|&i| drawing.entities[i].style == Style::Solid && !geom::segments(&drawing.entities[i].shape).is_empty()).collect();
    if solid.len() < 2 {
        return Vec::new();
    }
    let kept = without_dangling(drawing, &solid, tol);
    // Only what reaches out past the outline's box: a leader, an extension line, a note. A line
    // ending inside it (an edge stopping where a boss's side runs on) is the part's.
    let Some(boxed) = kept.iter().filter_map(|&i| geom::extent_of(&geom::segments(&drawing.entities[i].shape))).reduce(geom::union) else { return Vec::new() };
    let outside = |e: Extent| e[0][0] < boxed[0][0] - tol || e[0][1] < boxed[0][1] - tol || e[1][0] > boxed[1][0] + tol || e[1][1] > boxed[1][1] + tol;
    let mut out: Vec<usize> = solid
        .iter()
        .copied()
        .filter(|i| !kept.contains(i))
        .filter(|&i| geom::extent_of(&geom::segments(&drawing.entities[i].shape)).is_some_and(outside))
        .collect();
    // The pieces of what is left, by what touches what.
    let pieces: Vec<(usize, Vec<Segment>, bool)> = kept.iter().map(|&i| (i, geom::segments(&drawing.entities[i].shape), false)).collect();
    if let Some(all) = pieces.iter().filter_map(|(_, s, _)| geom::extent_of(s)).reduce(geom::union) {
        let groups = touching_groups(&pieces, all, tol);
        if let Some(main) = groups.iter().max_by(|a, b| area(a.all).total_cmp(&area(b.all))) {
            let big = geom::width(main.all).max(geom::height(main.all));
            for g in groups.iter().filter(|g| !std::ptr::eq(*g, main)) {
                let lines_only = g.entities.iter().all(|&i| matches!(drawing.entities[i].shape, Shape::Line { .. }));
                let beyond = !geom::contains(boxed, g.all, tol);
                if lines_only && beyond && geom::width(g.all).max(geom::height(g.all)) < big / 40.0 {
                    out.extend(&g.entities);
                }
            }
        }
    }
    out.sort_unstable();
    out
}

/// `entities` less those dangling from the rest: a line, arc or open polyline with an end that
/// meets no other's end or side is taken away, and again, until none is left. All of them if
/// that would leave nothing.
fn without_dangling(drawing: &Drawing, entities: &[usize], tol: f64) -> Vec<usize> {
    let ends = |i: usize| -> Option<[Point; 2]> {
        match &drawing.entities[i].shape {
            Shape::Line { a, b } => Some([*a, *b]),
            Shape::Arc { .. } | Shape::Polyline { closed: false, .. } => {
                let segs = geom::segments(&drawing.entities[i].shape);
                Some([segs.first()?[0], segs.last()?[1]])
            }
            _ => None,
        }
    };
    let segs: Vec<(usize, Vec<Segment>)> = entities.iter().map(|&i| (i, geom::segments(&drawing.entities[i].shape))).collect();
    // A grid of the segments, to find what an end meets.
    // (Cells wide enough that an end on an arc is in a cell its chords reach.)
    let sag = entities.iter().map(|&i| match &drawing.entities[i].shape {
        Shape::Circle { radius, .. } | Shape::Arc { radius, .. } => radius * (1.0 - (11.25f64 / 2.0).to_radians().cos()),
        _ => 0.0,
    }).fold(0.0, f64::max);
    let cell = (tol * 50.0).max(2.0 * sag).max(1e-9);
    let key = |p: Point| ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<(usize, usize)>> = HashMap::default();
    for (k, (_, ss)) in segs.iter().enumerate() {
        for (n, sg) in ss.iter().enumerate() {
            let e = geom::extent_of(&[*sg]).unwrap();
            let (lo, hi) = (key([e[0][0] - tol - sag, e[0][1] - tol - sag]), key([e[1][0] + tol + sag, e[1][1] + tol + sag]));
            for x in lo.0..=hi.0 {
                for y in lo.1..=hi.1 {
                    grid.entry((x, y)).or_default().push((k, n));
                }
            }
        }
    }
    let mut alive = vec![true; segs.len()];
    loop {
        let mut removed = false;
        for k in 0..segs.len() {
            if !alive[k] {
                continue;
            }
            let Some(pe) = ends(segs[k].0) else { continue };
            // (Against a true arc or circle, not the chords it is drawn with: an end on a large
            // arc can be further than `tol` from its chords.)
            let meets = |j: usize, n: usize, p: Point| match &drawing.entities[segs[j].0].shape {
                Shape::Circle { centre, radius } => (dist(*centre, p) - radius).abs() <= tol,
                Shape::Arc { centre, radius, start, end } => {
                    let a = (p[1] - centre[1]).atan2(p[0] - centre[0]).to_degrees().rem_euclid(360.0);
                    let (s0, sweep) = (start.rem_euclid(360.0), (end - start).rem_euclid(360.0));
                    // Within its span, or past either end by no more than `tol` along it.
                    let past = |from: f64, to: f64| (to - from).rem_euclid(360.0).min((from - to).rem_euclid(360.0));
                    let off = past(a, s0).min(past(a, s0 + sweep));
                    let on = (a - s0).rem_euclid(360.0) <= sweep || dist(*centre, p) * off.to_radians() <= tol;
                    (dist(*centre, p) - radius).abs() <= tol && on
                }
                _ => geom::distance(segs[j].1[n], [p, p]) <= tol,
            };
            let free = pe.iter().any(|&p| !grid.get(&key(p)).into_iter().flatten().any(|&(j, n)| j != k && alive[j] && meets(j, n, p)));
            if free {
                alive[k] = false;
                removed = true;
            }
        }
        if !removed {
            break;
        }
    }
    let kept: Vec<usize> = (0..segs.len()).filter(|&k| alive[k]).map(|k| segs[k].0).collect();
    if kept.is_empty() { entities.to_vec() } else { kept }
}

/// A target mark: circles about one centre and straight lines through that centre reaching
/// past the largest of them (at least two, not all parallel), and nothing else drawn solid.
/// Circles the part's edges run across, two or more lines each passing in one side and out the
/// other, or crossing into it from outside: a detail's circle drawn over a view ("SEE DETAIL A"),
/// never a hole or a boss, which are drawn whole with nothing across them but centre lines.
fn detail_circles(drawing: &Drawing) -> Vec<usize> {
    let lines: Vec<(Point, Point)> = drawing
        .entities
        .iter()
        .filter(|e| e.style == Style::Solid && !annotation_layer(&e.layer))
        .filter_map(|e| match e.shape {
            Shape::Line { a, b } => Some((a, b)),
            _ => None,
        })
        .collect();
    drawing
        .entities
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match (&e.style, &e.shape, annotation_layer(&e.layer)) {
            (Style::Solid, Shape::Circle { centre, radius }, false) => Some((i, *centre, *radius)),
            _ => None,
        })
        .filter(|&(_, c, r)| {
            let tol = r * 0.02;
            let through = lines
                .iter()
                .filter(|(a, b)| {
                    let (da, db) = (dist(*a, c), dist(*b, c));
                    // (Not a centre mark's arm, or a line through the centre: aimed at it.)
                    let len = dist(*a, *b);
                    if len <= 0.0 || ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / len < 0.2 * r {
                        return false;
                    }
                    // One end well inside and the other well outside: across its edge (an edge,
                    // at least as long as the radius, not a stroke of something drawn inside).
                    if len >= r && ((da < r - tol && db > r + tol) || (db < r - tol && da > r + tol)) {
                        return true;
                    }
                    // Both ends well outside, the line's nearest point well inside.
                    if da < r + tol || db < r + tol {
                        return false;
                    }
                    let d = [b[0] - a[0], b[1] - a[1]];
                    let len2 = d[0] * d[0] + d[1] * d[1];
                    if len2 <= 0.0 {
                        return false;
                    }
                    let t = (((c[0] - a[0]) * d[0] + (c[1] - a[1]) * d[1]) / len2).clamp(0.0, 1.0);
                    dist([a[0] + d[0] * t, a[1] + d[1] * t], c) < r - tol
                })
                .take(2)
                .count();
            through >= 2
        })
        .map(|(i, _, _)| i)
        .collect()
}

fn is_mark(drawing: &Drawing, entities: &[usize]) -> bool {
    let solid: Vec<&Shape> = entities.iter().map(|&i| &drawing.entities[i]).filter(|e| e.style == Style::Solid).map(|e| &e.shape).collect();
    let circles: Vec<(Point, f64)> = solid.iter().filter_map(|s| match s {
        Shape::Circle { centre, radius } => Some((*centre, *radius)),
        _ => None,
    }).collect();
    let Some(&(c, _)) = circles.first() else { return false };
    let r = circles.iter().map(|x| x.1).fold(0.0, f64::max);
    if circles.iter().any(|x| dist(x.0, c) > 1e-3 * r) {
        return false;
    }
    let mut directions: Vec<f64> = Vec::new();
    for s in &solid {
        match s {
            Shape::Circle { .. } => {}
            Shape::Line { a, b } => {
                // Through the centre, reaching past the circle at least one way.
                let (u, w) = ([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]);
                let len = u[0].hypot(u[1]);
                if len <= 0.0 || (u[0] * w[1] - u[1] * w[0]).abs() / len > 1e-3 * r || dist(*a, c).max(dist(*b, c)) <= r {
                    return false;
                }
                directions.push(u[1].atan2(u[0]).rem_euclid(std::f64::consts::PI));
            }
            _ => return false,
        }
    }
    directions.len() >= 2 && directions.iter().any(|d| (d - directions[0]).abs() > 0.1 && (d - directions[0]).abs() < std::f64::consts::PI - 0.1)
}

/// A group that is only a hole: its solid lines all circles or arcs about one centre.
fn is_hole(drawing: &Drawing, group: &Group) -> bool {
    let Some(o) = group.outline else { return false };
    let near = 1e-3 * geom::width(o).max(geom::height(o));
    let mut centre: Option<Point> = None;
    group.entities.iter().map(|&i| &drawing.entities[i]).filter(|e| e.style == Style::Solid).all(|e| match e.shape {
        Shape::Circle { centre: c, .. } | Shape::Arc { centre: c, .. } => {
            let first = *centre.get_or_insert(c);
            dist(first, c) <= near
        }
        _ => false,
    })
}

fn is_border(drawing: &Drawing, group: &Group) -> bool {
    let outline = group.outline.unwrap();
    let named = group.entities.iter().any(|&i| {
        let layer = drawing.entities[i].layer.to_ascii_uppercase();
        ["BORDER", "FRAME", "TITLE", "SHEET"].iter().any(|w| layer.contains(w))
    });
    // A dimension line inside it: views have their dimensions beside them, not inside. Unless a
    // dimension measures the outline itself: then it is a part (a plate drawn in one view, its
    // window dimensioned inside it), not a border.
    let tol = 1e-4 * geom::width(outline).max(geom::height(outline));
    let on_edge = |p: Point| {
        let near = |a: f64, b: f64| (a - b).abs() <= tol;
        near(p[0], outline[0][0]) || near(p[0], outline[1][0]) || near(p[1], outline[0][1]) || near(p[1], outline[1][1])
    };
    let mut dimensioned = false;
    for e in &drawing.entities {
        if let Shape::Dimension { kind: DimensionKind::Linear | DimensionKind::Aligned, at, from, to, .. } = &e.shape {
            if [from, to].iter().any(|p| p.is_some_and(on_edge)) {
                dimensioned = false;
                break;
            }
            dimensioned |= at.is_some_and(|p| geom::contains_point(outline, p));
        }
    }
    // (The paper's size, for a printed page read at another scale than 1:1.)
    let scale = drawing.printed.unwrap_or(drawing.units.to_mm().unwrap_or(1.0));
    let sheet = sheet_size(geom::width(outline) * scale, geom::height(outline) * scale);
    named || dimensioned || sheet
}

/// Whether group `b`, which holds every other group, is a frame around views though it is no
/// standard sheet (a drawing opened at another scale than it was printed at, so its border is not
/// the sheet's size): it is a rectangle, it holds two closed views or more, they fill under half
/// of it, and a straight line runs from its edge to well inside it (a title block). A plate's outline holding
/// its windows has none: the windows are groups of their own.
fn frames_views(drawing: &Drawing, groups: &[Group], b: usize, tol: f64) -> bool {
    let Some(o) = groups[b].outline else { return false };
    let views: Vec<Extent> = groups
        .iter()
        .enumerate()
        // (Nothing but circles and arcs about one centre is a hole in a part, a tapped one drawn
        // with its thread's three-quarter arc too: not a view.)
        .filter(|&(k, g)| k != b && g.outline.is_some() && has_loop(drawing, &g.entities, tol))
        .filter(|(_, g)| !is_hole(drawing, g))
        .filter_map(|(_, g)| g.outline)
        .filter(|e| geom::contains(o, *e, tol) && geom::width(*e).max(geom::height(*e)) > 0.1 * geom::width(o).min(geom::height(o)))
        .collect();
    if views.len() < 2 || views.iter().map(|e| area(*e)).sum::<f64>() >= 0.5 * area(o) {
        return false;
    }
    // A title block: a straight line from the frame's edge to well inside it (a round corner's
    // arc, or a photo's wavering edge, stays by the edge).
    let size = geom::width(o).max(geom::height(o));
    let on_edge = |p: Point| {
        let near = |a: f64, b: f64| (a - b).abs() <= 0.005 * size;
        near(p[0], o[0][0]) || near(p[0], o[1][0]) || near(p[1], o[0][1]) || near(p[1], o[1][1])
    };
    // And a rectangle: lines along its box's edges cover nearly all of them (an L-shaped part's
    // outline runs inside its box).
    let along: f64 = groups[b]
        .entities
        .iter()
        .filter_map(|&i| match drawing.entities[i].shape {
            Shape::Line { a, b } if on_edge(a) && on_edge(b) && ((a[0] - b[0]).abs() <= 0.005 * size || (a[1] - b[1]).abs() <= 0.005 * size) => Some(dist(a, b)),
            _ => None,
        })
        .sum();
    if along < 0.9 * 2.0 * (geom::width(o) + geom::height(o)) {
        return false;
    }
    let deep = 0.05 * size;
    let inside = |p: Point| p[0] > o[0][0] + deep && p[0] < o[1][0] - deep && p[1] > o[0][1] + deep && p[1] < o[1][1] - deep;
    groups[b].entities.iter().any(|&i| match drawing.entities[i].shape {
        Shape::Line { a, b } => (on_edge(a) && inside(b)) || (on_edge(b) && inside(a)),
        _ => false,
    })
}

/// Whether a rectangle of `w` x `h` mm is a standard sheet, or a border drawn up to 50 mm inside
/// one.
fn sheet_size(w: f64, h: f64) -> bool {
    const SHEETS: [(f64, f64); 10] = [
        (297.0, 210.0), (420.0, 297.0), (594.0, 420.0), (841.0, 594.0), (1189.0, 841.0), // A4 to A0
        (279.4, 215.9), (431.8, 279.4), (558.8, 431.8), (863.6, 558.8), (1117.6, 863.6), // ANSI A to E
    ];
    let (long, short) = if w >= h { (w, h) } else { (h, w) };
    SHEETS.iter().any(|&(sl, ss)| {
        let (ml, ms) = (sl - long, ss - short);
        (-0.01 * sl..=50.0).contains(&ml) && (-0.01 * ss..=50.0).contains(&ms) && (ml - ms).abs() <= 25.0
    })
}

/// A projection named in the drawing's text, as title blocks often do.
fn note(drawing: &Drawing) -> Option<Projection> {
    let mut first = false;
    let mut third = false;
    for e in &drawing.entities {
        if let Shape::Text { text, .. } = &e.shape {
            let t = text.to_ascii_uppercase();
            first |= t.contains("FIRST ANGLE") || t.contains("1ST ANGLE");
            third |= t.contains("THIRD ANGLE") || t.contains("3RD ANGLE");
        }
    }
    match (first, third) {
        (true, false) => Some(Projection::First),
        (false, true) => Some(Projection::Third),
        _ => None,
    }
}

/// The projection symbol (ISO 5456-2), if the drawing has one, and its entities: two circles
/// about one centre (the cone's end view) beside a trapezoid (the cone side on) whose two ends
/// are as long as the circles are across. The end view stands on the side of the cone it is
/// seen from: by the narrow end in third-angle, by the wide end in first-angle. The lines are
/// matched from their ends, so the symbol is found in a CAD file, a PDF or a scan alike, on any
/// layer and in any weight. Two symbols that disagree say nothing.
fn projection_symbol(drawing: &Drawing) -> Option<(Projection, Vec<usize>)> {
    let circles: Vec<(usize, Point, f64)> = drawing
        .entities
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match e.shape {
            Shape::Circle { centre, radius } if radius > 0.0 => Some((i, centre, radius)),
            _ => None,
        })
        .collect();
    // (An arc stands for its chord: on a coarse scan the cone's short narrow end, its corners
    // rounded by the ink, can trace as a half circle.)
    let chord = |shape: &Shape| match *shape {
        Shape::Line { a, b } => Some((a, b)),
        Shape::Arc { centre, radius, start, end } => {
            let at = |t: f64| [centre[0] + radius * t.to_radians().cos(), centre[1] + radius * t.to_radians().sin()];
            Some((at(start), at(end)))
        }
        _ => None,
    };
    let lines: Vec<(usize, Point, Point)> = drawing.entities.iter().enumerate().filter_map(|(i, e)| chord(&e.shape).map(|(a, b)| (i, a, b))).collect();
    let mut found: Vec<(Projection, Vec<usize>)> = Vec::new();
    for &(i, c, big) in &circles {
        for &(j, c2, small) in &circles {
            let ratio = big / small;
            if i == j || !(1.5..=3.0).contains(&ratio) || dist(c, c2) > 0.08 * big {
                continue;
            }
            let near = |p: Point| (p[0] - c[0]).abs() <= 6.0 * big && (p[1] - c[1]).abs() <= 1.4 * big;
            let tol = 0.2 * big;
            // The trapezoid's ends: upright lines across the circles' centre line, as long as
            // each circle is across, on one side of them.
            let ends = |r: f64| -> Vec<(usize, f64)> {
                lines
                    .iter()
                    .filter(|&&(_, a, b)| near(a) && near(b) && (a[0] - b[0]).abs() <= tol / 2.0)
                    .filter(|&&(_, a, b)| ((a[1] + b[1]) / 2.0 - c[1]).abs() <= tol && ((a[1] - b[1]).abs() - 2.0 * r).abs() <= 0.25 * 2.0 * r)
                    .map(|&(k, a, b)| (k, (a[0] + b[0]) / 2.0 - c[0]))
                    .filter(|&(_, x)| x.abs() > big)
                    .collect()
            };
            for (wide, xw) in ends(big) {
                for (narrow, xn) in ends(small) {
                    if wide == narrow || xw.signum() != xn.signum() || (xw - xn).abs() < big {
                        continue;
                    }
                    // A side joining an end of one to an end of the other.
                    let corners = |k: usize| chord(&drawing.entities[k].shape).map(|(a, b)| [a, b]).unwrap_or([[f64::NAN; 2]; 2]);
                    let (cw, cn) = (corners(wide), corners(narrow));
                    let sides: Vec<usize> = lines
                        .iter()
                        .filter(|&&(k, a, b)| {
                            k != wide && k != narrow && ((cw.iter().any(|&p| dist(p, a) <= tol) && cn.iter().any(|&p| dist(p, b) <= tol)) || (cw.iter().any(|&p| dist(p, b) <= tol) && cn.iter().any(|&p| dist(p, a) <= tol)))
                        })
                        .map(|&(k, _, _)| k)
                        .collect();
                    if sides.is_empty() {
                        continue;
                    }
                    let projection = if xn.abs() < xw.abs() { Projection::Third } else { Projection::First };
                    // With it go its centre lines: level lines along the circles' centre line, and
                    // upright ones through it, within the symbol.
                    let reach = xw.abs().max(xn.abs()) + tol;
                    let axes = lines.iter().filter(|&&(_, a, b)| {
                        let within = |p: Point| (p[0] - c[0]).abs() <= reach + tol && (p[1] - c[1]).abs() <= big + tol;
                        within(a) && within(b) && (((a[1] - c[1]).abs() <= tol / 2.0 && (b[1] - c[1]).abs() <= tol / 2.0) || ((a[0] - c[0]).abs() <= tol / 2.0 && (b[0] - c[0]).abs() <= tol / 2.0))
                    });
                    let mut ids: Vec<usize> = vec![i, j, wide, narrow];
                    ids.extend(sides);
                    ids.extend(axes.map(|&(k, _, _)| k));
                    ids.sort_unstable();
                    ids.dedup();
                    found.push((projection, ids));
                }
            }
        }
    }
    let first = found.iter().position(|f| f.0 == Projection::First);
    let third = found.iter().position(|f| f.0 == Projection::Third);
    match (first, third) {
        (Some(_), Some(_)) | (None, None) => None,
        (Some(k), None) | (None, Some(k)) => {
            let projection = found[k].0;
            let mut ids: Vec<usize> = found.into_iter().flat_map(|f| f.1).collect();
            ids.sort_unstable();
            ids.dedup();
            Some((projection, ids))
        }
    }
}

fn dist(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// A plate's thickness written on the drawing, in drawing units: "THK 6", "6 THK", "6 MM THICK",
/// "THICKNESS: 6", "T=6", "6 MM PLATE", "PLATE 6", "PL6". A number with "MM" or "IN" after it is
/// converted from that unit.
pub fn thickness_note(drawing: &Drawing) -> Option<f64> {
    let to_mm = drawing.units.to_mm().unwrap_or(1.0);
    let noted = drawing.entities.iter().find_map(|e| match &e.shape {
        Shape::Text { text, .. } => thickness_in(text).map(|(v, mm)| match mm {
            Some(mm) => v * mm / to_mm,
            None => v,
        }),
        _ => None,
    });
    // Else a sheet's gauge, "16 GA" (the table for the material the drawing names, steel if none).
    let texts: Vec<&str> = drawing.entities.iter().filter_map(|e| match &e.shape {
        Shape::Text { text, .. } => Some(text.as_str()),
        _ => None,
    }).collect();
    let noted = noted.or_else(|| texts.iter().find_map(|t| gauge_in(t)).and_then(|g| gauge_mm(g, material(&texts))).map(|mm| mm / to_mm));
    // Else a note that is a length alone, "2 MM" (a sheet's material, as "2 мм" is written on
    // whitequark's sheets), if it is the only one: a dimension's number is the dimension's.
    noted.or_else(|| {
        let bare: Vec<f64> = drawing.entities.iter().filter_map(|e| match &e.shape {
            Shape::Text { text, .. } => bare_mm(text),
            _ => None,
        }).collect();
        match bare[..] {
            [v] => Some(v / to_mm),
            _ => None,
        }
    })
}

/// A sheet's gauge in a note: "16 GA", "16GA", "14 GAUGE", "GA 16", "#16 GA".
fn gauge_in(text: &str) -> Option<u32> {
    let t = text.to_ascii_uppercase();
    if t.chars().count() > 60 {
        return None;
    }
    let words: Vec<&str> = t.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let gauge = |w: &str| w == "GA" || w == "GAUGE" || w == "GAGE" || w == "SWG";
    let number = |w: &str| w.parse::<u32>().ok().filter(|g| (3..=30).contains(g));
    for (i, w) in words.iter().enumerate() {
        // "16GA" as one word.
        if let Some(n) = w.strip_suffix("GA").or_else(|| w.strip_suffix("GAUGE")).and_then(number) {
            return Some(n);
        }
        if gauge(w) {
            if let Some(n) = i.checked_sub(1).and_then(|k| number(words[k])).or_else(|| words.get(i + 1).and_then(|n| number(n))) {
                return Some(n);
            }
        }
    }
    None
}

/// The sheet material the drawing's notes name, for its gauge table.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Material {
    Steel,
    Galvanised,
    Stainless,
    Aluminium,
}

fn material(texts: &[&str]) -> Material {
    let words: Vec<String> = texts.iter().flat_map(|t| t.to_ascii_uppercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect::<Vec<_>>()).collect();
    let has = |ks: &[&str]| words.iter().any(|w| ks.iter().any(|k| w == k));
    if has(&["ALUMINIUM", "ALUMINUM", "ALUM", "AL", "5052", "6061", "3003", "5083", "1050"]) {
        Material::Aluminium
    } else if has(&["STAINLESS", "SS", "SST", "304", "304L", "316", "316L"]) || texts.iter().any(|t| t.to_ascii_uppercase().contains("S/S")) {
        Material::Stainless
    } else if has(&["GALV", "GALVANISED", "GALVANIZED", "ZINTEC"]) {
        Material::Galvanised
    } else {
        Material::Steel
    }
}

/// A gauge's thickness, mm: the manufacturers' standard gauge for steel, and the usual tables for
/// galvanised and stainless steel and for aluminium (Brown & Sharpe).
fn gauge_mm(gauge: u32, material: Material) -> Option<f64> {
    const STEEL: [(u32, f64); 23] = [(3, 0.2391), (4, 0.2242), (5, 0.2092), (6, 0.1943), (7, 0.1793), (8, 0.1644), (9, 0.1495), (10, 0.1345), (11, 0.1196), (12, 0.1046), (13, 0.0897), (14, 0.0747), (15, 0.0673), (16, 0.0598), (17, 0.0538), (18, 0.0478), (19, 0.0418), (20, 0.0359), (22, 0.0299), (24, 0.0239), (26, 0.0179), (28, 0.0149), (30, 0.0120)];
    const GALV: [(u32, f64); 18] = [(8, 0.1681), (9, 0.1532), (10, 0.1382), (11, 0.1233), (12, 0.1084), (13, 0.0934), (14, 0.0785), (15, 0.0710), (16, 0.0635), (17, 0.0575), (18, 0.0516), (19, 0.0456), (20, 0.0396), (22, 0.0336), (24, 0.0276), (26, 0.0217), (28, 0.0187), (30, 0.0157)];
    const STAINLESS: [(u32, f64); 19] = [(7, 0.1875), (8, 0.1719), (9, 0.1563), (10, 0.1406), (11, 0.1250), (12, 0.1094), (13, 0.0940), (14, 0.0781), (15, 0.0703), (16, 0.0625), (17, 0.0563), (18, 0.0500), (19, 0.0438), (20, 0.0375), (22, 0.0313), (24, 0.0250), (26, 0.0188), (28, 0.0156), (30, 0.0125)];
    const ALUMINIUM: [(u32, f64); 20] = [(7, 0.1443), (8, 0.1285), (9, 0.1144), (10, 0.1019), (11, 0.0907), (12, 0.0808), (13, 0.0720), (14, 0.0641), (15, 0.0571), (16, 0.0508), (17, 0.0453), (18, 0.0403), (19, 0.0359), (20, 0.0320), (21, 0.0285), (22, 0.0253), (24, 0.0201), (26, 0.0159), (28, 0.0126), (30, 0.0100)];
    let table: &[(u32, f64)] = match material {
        Material::Steel => &STEEL,
        Material::Galvanised => &GALV,
        Material::Stainless => &STAINLESS,
        Material::Aluminium => &ALUMINIUM,
    };
    table.iter().find(|(g, _)| *g == gauge).map(|(_, inch)| inch * 25.4)
}

/// "2 MM", "2MM", "1.5 mm": a length in millimetres and nothing else.
fn bare_mm(text: &str) -> Option<f64> {
    let t = text.trim().to_ascii_uppercase();
    let n = t.strip_suffix("MM")?.trim_end();
    if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') {
        return None;
    }
    n.replace(',', ".").parse::<f64>().ok().filter(|v| *v > 0.0)
}

/// The thickness a note gives, and the millimetres per unit it names, if it names one.
fn thickness_in(text: &str) -> Option<(f64, Option<f64>)> {
    // Words: runs of letters, numbers (with a decimal point or comma) and "=" or ":", so "6MM",
    // "PL6" and "T=6" split as they read.
    let t = text.to_ascii_uppercase();
    let mut words: Vec<String> = Vec::new();
    let mut kind = 0u8;
    let chars: Vec<char> = t.chars().collect();
    for (j, &c) in chars.iter().enumerate() {
        // (A decimal point starts a number too, ".5" as inch drawings write a half.)
        let leading_point = c == '.' && kind != 2 && chars.get(j + 1).is_some_and(|d| d.is_ascii_digit());
        let k = if c.is_ascii_digit() || leading_point || ((c == '.' || c == ',' || c == '/') && kind == 2) {
            2
        } else if c.is_ascii_alphabetic() {
            1
        } else if c == '=' || c == ':' {
            3
        } else if c == '"' {
            4
        } else {
            0
        };
        if k != 0 && (k != kind || k >= 3) {
            words.push(String::new());
        }
        if k != 0 {
            words.last_mut().unwrap().push(c);
        }
        kind = k;
    }
    let number = |w: &str| {
        let w = w.replace(',', ".");
        let w = w.trim_end_matches(['.', '/']);
        match w.split_once('/') {
            Some((a, b)) => a.parse::<f64>().ok().zip(b.parse::<f64>().ok()).filter(|(_, b)| *b > 0.0).map(|(a, b)| a / b),
            None => w.parse::<f64>().ok(),
        }
        .filter(|v| *v > 0.0)
    };
    let unit = |w: Option<&String>| match w.map(String::as_str) {
        Some("MM") => Some(Some(1.0)),
        Some("IN" | "INCH" | "INCHES" | "\"") => Some(Some(25.4)),
        _ => None,
    };
    for (i, w) in words.iter().enumerate() {
        let after_only = matches!(w.as_str(), "T" | "PL");
        let keyword = matches!(w.as_str(), "THK" | "THICK" | "THICKNESS" | "PLATE" | "T" | "PL");
        if !keyword {
            continue;
        }
        // After it: "THK 6", "THICKNESS: 6 MM", "T=6", "PL6". "T" needs its "=".
        let mut j = i + 1;
        let had_sign = words.get(j).is_some_and(|w| w == "=" || w == ":");
        if had_sign {
            j += 1;
        }
        if w != "T" || had_sign {
            if let Some(v) = words.get(j).and_then(|w| number(w)) {
                return Some((v, unit(words.get(j + 1)).flatten()));
            }
        }
        if after_only {
            continue;
        }
        // Before it: "6 THK", "6 MM PLATE".
        if i >= 1 {
            let (u, k) = match unit(words.get(i - 1)) {
                Some(u) => (u, i.checked_sub(2)),
                None => (None, Some(i - 1)),
            };
            if let Some(v) = k.and_then(|k| number(&words[k])) {
                return Some((v, u));
            }
        }
    }
    // A material note: one length in millimetres with the sheet or plate's material, "10mm MS
    // PLATE", "3MM ALUMINIUM SHEET", "MATL: 304 SS 1.2MM", "5 mm acrylic". Not a hole's or a
    // size's note (a diameter, a depth, "100 X 50").
    const MATERIALS: [&str; 44] = [
        "PLATE", "SHEET", "MATERIAL", "MATL", "MS", "MILD", "STEEL", "ALI", "ALU", "ALUM", "ALUMINIUM", "ALUMINUM", "SS", "STAINLESS", "GALV", "ZINTEC",
        "ACRYLIC", "PERSPEX", "PLY", "PLYWOOD", "MDF", "HDPE", "ACETAL", "DELRIN", "NYLON", "BRASS", "COPPER", "POLYCARBONATE", "PVC",
        "RUBBER", "NEOPRENE", "CORK", "FELT", "FOAM", "GASKET", "LEATHER", "PTFE", "UHMW", "POLYPROPYLENE", "TUFNOL", "G10", "FR4", "CARBON", "TITANIUM",
    ];
    let holey = ["Ø", "%%C", "DIA", "HOLE", "THRU", "DEEP", "DEPTH", "TAP", "R"].iter().any(|k| t.split(|c: char| !c.is_alphanumeric() && c != '%' && c != 'Ø').any(|w| w == *k || (k.len() > 1 && w.starts_with(k))));
    // (A radius or a thread, "R5", "M6".)
    let holey = holey || t.split(|c: char| !c.is_alphanumeric()).any(|w| (w.starts_with('R') || w.starts_with('M')) && w[1..].chars().next().is_some_and(|c| c.is_ascii_digit()));
    let crossed = words.iter().any(|w| w == "X" || w == "×");
    let material = words.iter().any(|w| MATERIALS.contains(&w.as_str())) || t.contains("M.S.") || t.contains("S/S");
    let lengths: Vec<f64> = words.windows(2).filter(|p| p[1] == "MM").filter_map(|p| number(&p[0])).collect();
    if material && !holey && !crossed && lengths.len() == 1 {
        return Some((lengths[0], Some(1.0)));
    }
    None
}

fn area(e: Extent) -> f64 {
    geom::width(e) * geom::height(e)
}

/// Whether two ranges match closely enough to be one part's edges seen in two views.
fn same(a: [f64; 2], b: [f64; 2], tol: f64) -> bool {
    let t = 0.01 * (a[1] - a[0]).max(b[1] - b[0]) + tol;
    (a[0] - b[0]).abs() <= t && (a[1] - b[1]).abs() <= t
}

fn xs(e: Extent) -> [f64; 2] {
    [e[0][0], e[1][0]]
}

fn ys(e: Extent) -> [f64; 2] {
    [e[0][1], e[1][1]]
}

/// Views lined up with view `i` down the sheet (same left and right edges) and across it (same
/// top and bottom edges).
fn neighbours(views: &[View], i: usize, tol: f64) -> (Vec<usize>, Vec<usize>) {
    let e = views[i].extent;
    let down = (0..views.len()).filter(|&j| j != i && same(xs(e), xs(views[j].extent), tol)).collect();
    let across = (0..views.len()).filter(|&j| j != i && same(ys(e), ys(views[j].extent), tol)).collect();
    (down, across)
}

/// Of views lined up only down the sheet (`down`) or only across it, the largest with views lined
/// up with it that way; none if the views lined up the other way hold a larger one (a plate and
/// its edge view side by side are the views, not two pieces of a pictorial in a column).
fn column_or_row(views: &[View], lined_up: &[(Vec<usize>, Vec<usize>)], down: bool) -> Option<usize> {
    let area = |i: usize| geom::width(views[i].extent) * geom::height(views[i].extent);
    let biggest = |down: bool| {
        (0..views.len())
            .filter(|&i| !if down { &lined_up[i].0 } else { &lined_up[i].1 }.is_empty())
            .max_by(|&a, &b| area(a).total_cmp(&area(b)))
    };
    let mine = biggest(down)?;
    match biggest(!down) {
        Some(other) if area(other) > area(mine) => None,
        _ => Some(mine),
    }
}

fn name_views(layout: &mut Layout, tol: f64) {
    let views = &mut layout.views;
    if views.is_empty() {
        return;
    }
    if views.len() == 1 {
        views[0].role = Role::Front;
        return;
    }
    let mut lined_up: Vec<(Vec<usize>, Vec<usize>)> = (0..views.len()).map(|i| neighbours(views, i, tol)).collect();
    // None line up exactly: then roughly, each end within a fiftieth of the span (a hand-drafted
    // view a hair taller than the one beside it), and the report says by how much.
    if lined_up.iter().all(|(d, a)| d.is_empty() && a.is_empty()) {
        let close = |a: [f64; 2], b: [f64; 2]| {
            let span = (a[1] - a[0]).max(b[1] - b[0]);
            let off = (a[0] - b[0]).abs().max((a[1] - b[1]).abs());
            (off <= 0.02 * span).then_some(off)
        };
        let mut worst: f64 = 0.0;
        lined_up = (0..views.len())
            .map(|i| {
                let e = views[i].extent;
                let mut pick = |f: &dyn Fn(Extent) -> [f64; 2]| -> Vec<usize> {
                    (0..views.len())
                        .filter(|&j| j != i)
                        .filter(|&j| close(f(e), f(views[j].extent)).inspect(|&o| worst = worst.max(o)).is_some())
                        .collect()
                };
                (pick(&xs), pick(&ys))
            })
            .collect();
        layout.rough = worst;
    }
    let centre_y = |v: &View| (v.extent[0][1] + v.extent[1][1]) / 2.0;
    let centre_x = |v: &View| (v.extent[0][0] + v.extent[1][0]) / 2.0;

    // A view lined up both ways is the front, and where its top view sits gives the projection.
    let corner = (0..views.len())
        .filter(|&i| !lined_up[i].0.is_empty() && !lined_up[i].1.is_empty())
        .max_by_key(|&i| lined_up[i].0.len() + lined_up[i].1.len());
    let front = if let Some(f) = corner {
        if layout.source == Source::Assumed {
            let above = lined_up[f].0.iter().any(|&j| centre_y(&views[j]) > centre_y(&views[f]));
            let below = lined_up[f].0.iter().any(|&j| centre_y(&views[j]) < centre_y(&views[f]));
            if above != below {
                layout.projection = if above { Projection::Third } else { Projection::First };
                layout.source = Source::Layout;
            }
        }
        Some(f)
    } else if let Some(i) = column_or_row(views, &lined_up, true) {
        // Views only lined up down the sheet: the front is the middle one of three, or for two,
        // the upper in first-angle (top view below it) and the lower in third-angle.
        let mut column: Vec<usize> = std::iter::once(i).chain(lined_up[i].0.iter().copied()).collect();
        column.sort_by(|&a, &b| centre_y(&views[b]).total_cmp(&centre_y(&views[a])));
        Some(match (column.len(), layout.projection) {
            (2, Projection::First) => column[0],
            (2, Projection::Third) => column[1],
            (n, _) => column[n / 2],
        })
    } else if let Some(i) = column_or_row(views, &lined_up, false) {
        // Views only lined up across: the front is the middle one of three, or the left of two.
        let mut row: Vec<usize> = std::iter::once(i).chain(lined_up[i].1.iter().copied()).collect();
        row.sort_by(|&a, &b| centre_x(&views[a]).total_cmp(&centre_x(&views[b])));
        Some(if row.len() == 2 { row[0] } else { row[row.len() / 2] })
    } else {
        None
    };
    let Some(f) = front else { return };

    views[f].role = Role::Front;
    let third = layout.projection == Projection::Third;
    let (fx, fy) = (centre_x(&views[f]), centre_y(&views[f]));
    // The nearest lined-up view on each side of the front; any further ones stay Other.
    let nearest = |list: &[usize], side: &dyn Fn(&View) -> f64| {
        list.iter().copied().filter(|&j| side(&views[j]) > 0.0).min_by(|&a, &b| side(&views[a]).total_cmp(&side(&views[b])))
    };
    let above = nearest(&lined_up[f].0, &|v| centre_y(v) - fy);
    let below = nearest(&lined_up[f].0, &|v| fy - centre_y(v));
    let right = nearest(&lined_up[f].1, &|v| centre_x(v) - fx);
    let left = nearest(&lined_up[f].1, &|v| fx - centre_x(v));
    for (view, if_third, if_first) in [
        (above, Role::Top, Role::Bottom),
        (below, Role::Bottom, Role::Top),
        (right, Role::Right, Role::Left),
        (left, Role::Left, Role::Right),
    ] {
        if let Some(j) = view {
            views[j].role = if third { if_third } else { if_first };
        }
    }

    let rank = |r: Role| match r {
        Role::Front => 0,
        Role::Top => 1,
        Role::Bottom => 2,
        Role::Right => 3,
        Role::Left => 4,
        Role::Other => 5,
    };
    views.sort_by_key(|v| rank(v.role));
}

/// A one-view drawing's centre line that the view is a turned part's side view about: a centre
/// line level or upright across the whole view, inside it, the view's lines (visible and
/// hidden) symmetrical about it, straight sides along it (not a disc's face view), and a diameter ("Ø") measured across it, from a point to its mirror. Its ends are moved
/// past the view's, so it runs through all the part's end faces.
fn turned_axis(drawing: &Drawing, view: &View) -> Option<[Point; 2]> {
    let [lo, hi] = view.extent;
    let size = geom::width(view.extent).max(geom::height(view.extent));
    let tol = (size * 1e-3 + 1e-6).max(2.0 * drawing.precision);
    // The view's own line ends, sorted, to find a point's mirror among them.
    let mut ends: Vec<Point> = view
        .entities
        .iter()
        .filter(|&&i| matches!(drawing.entities[i].style, Style::Solid | Style::Hidden))
        .flat_map(|&i| geom::segments(&drawing.entities[i].shape))
        .flat_map(|s| [s[0], s[s.len() - 1]])
        .collect();
    if ends.len() < 4 {
        return None;
    }
    ends.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let has = |p: Point| {
        let from = ends.partition_point(|q| q[0] < p[0] - tol);
        ends[from..].iter().take_while(|q| q[0] <= p[0] + tol).any(|q| (q[1] - p[1]).abs() <= tol)
    };
    for e in &drawing.entities {
        if e.style != Style::Centre {
            continue;
        }
        let Shape::Line { a, b } = e.shape else { continue };
        // Level (k = 1: its y is the axis) or upright (k = 0: its x is).
        let k = if (a[1] - b[1]).abs() <= tol { 1 } else if (a[0] - b[0]).abs() <= tol { 0 } else { continue };
        let along = 1 - k;
        let at = (a[k] + b[k]) / 2.0;
        let (from, to) = (a[along].min(b[along]), a[along].max(b[along]));
        // Across the whole view, inside it, not along its edge.
        if from > lo[along] + tol || to < hi[along] - tol || at <= lo[k] + 10.0 * tol || at >= hi[k] - 10.0 * tol {
            continue;
        }
        let mirror = |p: Point| {
            let mut q = p;
            q[k] = 2.0 * at - p[k];
            q
        };
        if !ends.iter().all(|&p| has(mirror(p))) {
            continue;
        }
        // A turned part's side view has straight sides along the centre line, off it (a
        // cylinder's outline seen side-on); a disc's face view, symmetrical too, has none.
        let sides = view.entities.iter().any(|&i| {
            let e = &drawing.entities[i];
            let Shape::Line { a, b } = e.shape else { return false };
            e.style == Style::Solid && (a[k] - b[k]).abs() <= tol && (a[k] - at).abs() > 10.0 * tol && (a[along] - b[along]).abs() >= 0.05 * (hi[along] - lo[along])
        });
        if !sides {
            continue;
        }
        // A diameter measured across it, end to mirrored end.
        let across = drawing.entities.iter().any(|d| {
            let Shape::Dimension { kind, text, from: Some(f), to: Some(t), .. } = &d.shape else { return false };
            let marked = *kind == DimensionKind::Diameter || text.as_deref().is_some_and(|t| {
                let t = t.to_uppercase();
                t.contains('Ø') || t.contains('⌀') || t.contains("%%C") || t.contains("DIA")
            });
            marked && (f[along] - t[along]).abs() <= tol && ((f[k] + t[k]) / 2.0 - at).abs() <= tol && (f[k] - t[k]).abs() > tol
        });
        if !across {
            continue;
        }
        let past = 0.05 * (hi[along] - lo[along]);
        let mut p = [0.0; 2];
        let mut q = [0.0; 2];
        p[k] = at;
        q[k] = at;
        p[along] = lo[along] - past;
        q[along] = hi[along] + past;
        return Some([p, q]);
    }
    None
}

impl Layout {
    pub fn view(&self, role: Role) -> Option<&View> {
        self.views.iter().find(|v| v.role == role)
    }

    /// The part's width (X), depth (Y) and height (Z) as drawn, from whichever views show them:
    /// the front shows width and height, the top and bottom width and depth, the sides depth and
    /// height.
    pub fn part_size(&self) -> [Option<f64>; 3] {
        let plan = self.view(Role::Top).or(self.view(Role::Bottom));
        let side = self.view(Role::Right).or(self.view(Role::Left));
        let front = self.view(Role::Front);
        let x = front.or(plan).map(|v| geom::width(v.extent));
        let y = plan.map(|v| geom::height(v.extent)).or(side.map(|v| geom::width(v.extent)));
        let z = front.or(side).map(|v| geom::height(v.extent));
        // A turned part is as deep as it is wide across its axis.
        let y = y.or(self.turned.and_then(|[a, b]| if (a[1] - b[1]).abs() < (a[0] - b[0]).abs() { z } else { x }));
        let t = self.thickness.map(|(t, _)| t);
        [x.or(t), y.or(t), z.or(t)]
    }

    /// A drawing of one view and a thickness: a plate, drawn as its top view and extruded that
    /// thick. `thickness` (drawing units) comes from the import form (`Source::Setting`) or else
    /// from a note on the drawing. With more than one view, or none, it is not needed.
    pub fn set_thickness(&mut self, drawing: &Drawing, setting: Option<f64>) {
        let used: Vec<usize> = (0..self.views.len()).filter(|&i| self.views[i].role != Role::Other).collect();
        if used.len() != 1 {
            return;
        }
        let thickness = match setting {
            Some(t) => Some((t, Source::Setting)),
            None => thickness_note(drawing).map(|t| (t, Source::Note)),
        };
        if let Some(t) = thickness.filter(|(t, _)| *t > 0.0) {
            self.thickness = Some(t);
            // Lying flat, unless the form said which view it is.
            if !self.roles_given {
                self.views[used[0]].role = Role::Top;
            }
            // A flat pattern: bend lines across the plate, folded where notes say how.
            let (bends, unnoted) = crate::sheet::find(drawing, &self.views[used[0]]);
            self.bends = bends;
            self.unnoted_bends = unnoted;
        } else if self.views[used[0]].role == Role::Front {
            self.turned = turned_axis(drawing, &self.views[used[0]]);
        }
    }

    /// One view of a turned part: see `turned`.
    pub fn turned(&self) -> bool {
        self.turned.is_some() && self.thickness.is_none() && self.views.iter().filter(|v| v.role != Role::Other).count() == 1
    }

    /// One view and a thickness: see `set_thickness`.
    pub fn flat(&self) -> bool {
        self.thickness.is_some() && self.views.iter().filter(|v| v.role != Role::Other).count() == 1
    }

    /// The views' numbers, as a person reads the sheet: the top row first, each row left to
    /// right. `numbers()[i]` is view i's number, from 1. The import report shows these, and the
    /// import form's "views" option uses them.
    pub fn numbers(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.views.len()).collect();
        // Highest first; a view whose height range overlaps the row's first view is in its row.
        order.sort_by(|&a, &b| self.views[b].extent[1][1].total_cmp(&self.views[a].extent[1][1]));
        let mut rows: Vec<Vec<usize>> = Vec::new();
        for i in order {
            let e = self.views[i].extent;
            match rows.last_mut() {
                Some(row) if e[1][1] > self.views[row[0]].extent[0][1] => row.push(i),
                _ => rows.push(vec![i]),
            }
        }
        let mut numbers = vec![0; self.views.len()];
        let mut n = 0;
        for mut row in rows {
            row.sort_by(|&a, &b| self.views[a].extent[0][0].total_cmp(&self.views[b].extent[0][0]));
            for i in row {
                n += 1;
                numbers[i] = n;
            }
        }
        numbers
    }

    /// Gives the views the roles the import form names, such as "1 front, 2 top, 3 right" (the
    /// numbers the import report shows). Views not named are not used. "plan" is the top view
    /// and "elevation" the front.
    pub fn assign(&mut self, text: &str) -> Result<(), String> {
        let numbers = self.numbers();
        let count = self.views.len();
        let mut roles: Vec<(usize, Role)> = Vec::new();
        let words: Vec<String> = text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(|w| w.to_ascii_lowercase())
            .filter(|w| !matches!(w.as_str(), "view" | "views" | "is" | "as" | "and"))
            .collect();
        if words.len() % 2 != 0 {
            return Err(format!("write each view's number and what it is, such as \"1 front, 2 top\" (\"{text}\" has an odd number of words)"));
        }
        for pair in words.chunks(2) {
            let (n, name) = match (pair[0].parse::<usize>(), pair[1].parse::<usize>()) {
                (Ok(n), Err(_)) => (n, &pair[1]),
                (Err(_), Ok(n)) => (n, &pair[0]),
                _ => return Err(format!("\"{} {}\" is not a view's number and what it is, such as \"2 top\"", pair[0], pair[1])),
            };
            let role = match name.as_str() {
                "front" | "elevation" => Role::Front,
                "top" | "plan" => Role::Top,
                "bottom" => Role::Bottom,
                "left" => Role::Left,
                "right" => Role::Right,
                other => return Err(format!("`{other}` is not a view: use front, top, bottom, left or right")),
            };
            if n == 0 || n > count {
                let have = if count == 1 { "1 view".to_string() } else { format!("{count} views, numbered 1 to {count} in the import report") };
                return Err(format!("there is no view {n}: the drawing has {have}"));
            }
            if roles.iter().any(|(m, _)| *m == n) {
                return Err(format!("view {n} is named twice"));
            }
            if roles.iter().any(|(_, r)| *r == role) {
                return Err(format!("two views are named {}", role.name()));
            }
            roles.push((n, role));
        }
        if roles.is_empty() {
            return Ok(());
        }
        for (i, view) in self.views.iter_mut().enumerate() {
            view.role = roles.iter().find(|(n, _)| *n == numbers[i]).map_or(Role::Other, |(_, r)| *r);
        }
        let rank = |r: Role| [Role::Front, Role::Top, Role::Bottom, Role::Right, Role::Left, Role::Other].iter().position(|&x| x == r);
        self.views.sort_by_key(|v| rank(v.role));
        self.roles_given = true;
        Ok(())
    }

    /// Where the views disagree: the depth seen in the plan and in the side view.
    pub fn mismatch(&self) -> Option<(f64, f64)> {
        let plan = self.view(Role::Top).or(self.view(Role::Bottom))?;
        let side = self.view(Role::Right).or(self.view(Role::Left))?;
        let (a, b) = (geom::height(plan.extent), geom::width(side.extent));
        (!same([0.0, a], [0.0, b], 0.0)).then_some((a, b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sections_label_is_read() {
        assert_eq!(section_label(&plain_text("SECTION A-A")), Some('A'));
        assert_eq!(section_label(&plain_text("\\A1;{\\fArial|b0;Section B - B}")), Some('B'));
        assert_eq!(section_label(&plain_text("C–C")), Some('C'));
        assert_eq!(section_label(&plain_text("A-B")), None);
        assert_eq!(section_label(&plain_text("DETAIL A")), None);
        assert_eq!(plain_text("\\A1;SECTION A-A\\Pscale 1:1"), "SECTION A-A SCALE 1:1");
    }
    #[test]
    fn etching_layers_are_marks_not_the_part() {
        for name in ["ETCH", "Etching", "LASER-ETCH", "ENGRAVE", "Engraving", "SCRIBE", "MARKING"] {
            assert!(annotation_layer(name), "{name}");
        }
        for name in ["0", "OBJECT", "CUT", "MARK-1", "OUTLINE", "SKETCH"] {
            assert!(!annotation_layer(name), "{name}");
        }
    }
    use crate::dxf;

    #[test]
    fn views_are_numbered_as_read_and_named_from_the_form() {
        // block-with-pocket: front, top above it, right beside the front (third-angle).
        let mut l = layout("block-with-pocket.dxf", None);
        let numbered: Vec<(usize, &str)> = {
            let n = l.numbers();
            let mut v: Vec<(usize, &str)> = l.views.iter().enumerate().map(|(i, v)| (n[i], v.role.name())).collect();
            v.sort();
            v
        };
        assert_eq!(numbered, vec![(1, "top"), (2, "front"), (3, "right")]);
        assert!(l.clone().assign("1 top, 2 front, 3 left").is_ok());
        assert!(l.clone().assign("4 top").unwrap_err().contains("no view 4"));
        assert!(l.clone().assign("1 top, 2 top").unwrap_err().contains("two views are named top"));
        assert!(l.clone().assign("1 top 2").unwrap_err().contains("odd number"));
        assert!(l.clone().assign("1 side").unwrap_err().contains("`side` is not a view"));
        // Named in any order and wording; views not named are not used.
        l.assign("plan = view 1; elevation: 2").unwrap();
        assert!(l.roles_given);
        assert_eq!(roles(&l).iter().map(|(r, _)| *r).collect::<Vec<_>>(), vec!["front", "top", "other"]);
    }

    #[test]
    fn thickness_notes() {
        let t = |s: &str| thickness_in(s);
        assert_eq!(t("6 MM PLATE"), Some((6.0, Some(1.0))));
        // A length alone, as a sheet's material is noted: "2 MM" (only the one on the drawing).
        assert_eq!(bare_mm("2 MM"), Some(2.0));
        assert_eq!(bare_mm("1,5mm"), Some(1.5));
        assert_eq!(bare_mm("M3 2 MM"), None);
        assert_eq!(bare_mm("MM"), None);
        assert_eq!(t("MATERIAL: MILD STEEL, THK 8"), Some((8.0, None)));
        assert_eq!(t("THICKNESS: 2.5 MM"), Some((2.5, Some(1.0))));
        assert_eq!(t("T=10"), Some((10.0, None)));
        assert_eq!(t("PL6"), Some((6.0, None)));
        assert_eq!(t("1/4\" THK"), Some((0.25, Some(25.4))));
        assert_eq!(t("0.25 IN THICK"), Some((0.25, Some(25.4))));
        assert_eq!(t("12mm thk aluminium"), Some((12.0, Some(1.0))));
        assert_eq!(t("FINISH ZINC PLATE"), None);
        assert_eq!(t("T 6"), None);
        assert_eq!(t("4 HOLES DIA 8"), None);
        // A number with no whole part, as inch drawings write it.
        assert_eq!(t("THK .5"), Some((0.5, None)));
        assert_eq!(t(".25 THK"), Some((0.25, None)));
        assert_eq!(t("PLATE .375\""), Some((0.375, Some(25.4))));
        // A sheet's gauge.
        assert_eq!(gauge_in("16 GA"), Some(16));
        assert_eq!(gauge_in("MATERIAL: 14GA MILD STEEL"), Some(14));
        assert_eq!(gauge_in("10 GAUGE ALUMINIUM"), Some(10));
        assert_eq!(gauge_in("GA 18"), Some(18));
        assert_eq!(gauge_in("GALV 16"), None);
        assert_eq!(gauge_in("4 HOLES DIA 8"), None);
        assert_eq!(material(&["16 GA", "MATERIAL: 5052-H32 ALUMINUM"]), Material::Aluminium);
        assert_eq!(material(&["16 GA 304 STAINLESS"]), Material::Stainless);
        assert_eq!(material(&["16 GA S/S"]), Material::Stainless);
        assert_eq!(material(&["16 GA GALV"]), Material::Galvanised);
        assert_eq!(material(&["16 GA", "MILD STEEL"]), Material::Steel);
        assert!((gauge_mm(16, Material::Steel).unwrap() - 1.51892).abs() < 1e-9);
        assert!((gauge_mm(16, Material::Aluminium).unwrap() - 1.29032).abs() < 1e-9);
        assert_eq!(gauge_mm(2, Material::Steel), None);
        // A material note.
        assert_eq!(t("10mm MS PLATE"), Some((10.0, Some(1.0))));
        assert_eq!(t("10 MM M.S. PLATE"), Some((10.0, Some(1.0))));
        assert_eq!(t("MATERIAL: 3MM ALUMINIUM SHEET"), Some((3.0, Some(1.0))));
        assert_eq!(t("2MM SHEET"), Some((2.0, Some(1.0))));
        assert_eq!(t("MATL: 304 SS 1.2MM"), Some((1.2, Some(1.0))));
        assert_eq!(t("5 mm acrylic"), Some((5.0, Some(1.0))));
        assert_eq!(t("3mm S/S"), Some((3.0, Some(1.0))));
        assert_eq!(t("USE 2MM OR 3/32\" ADHESIVE BACKED RUBBER."), Some((2.0, Some(1.0))));
        assert_eq!(t("3MM NEOPRENE GASKET"), Some((3.0, Some(1.0))));
        // Not a hole's or a size's note, and not two lengths.
        assert_eq!(t("Ø10 MM HOLES IN STEEL"), None);
        assert_eq!(t("100 X 50 X 6 MM STEEL"), None);
        assert_eq!(t("STEEL 3 MM OR 4 MM"), None);
        assert_eq!(t("R5 MM CORNERS, STEEL"), None);
    }

    #[test]
    fn lettering_in_the_corner_of_a_discs_box_is_not_of_the_disc() {
        use crate::dxf::{Entity, Layer, Units};
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let circle = |c: Point, r: f64| Entity { shape: Shape::Circle { centre: c, radius: r }, layer: "0".into(), style: Style::Solid };
        // A disc 180 across with a hole, and an "O" lettered as a closed square in the corner of
        // its box, outside the disc (as a sheet's title over a round part is); and a square inside
        // the disc, which is the part's.
        let square = |x: f64, y: f64, a: f64| vec![line([x, y], [x + a, y]), line([x + a, y], [x + a, y + a]), line([x + a, y + a], [x, y + a]), line([x, y + a], [x, y])];
        let mut es = vec![circle([90.0, 90.0], 90.0), circle([90.0, 130.0], 10.0)];
        es.extend(square(5.0, 170.0, 4.0));
        es.extend(square(80.0, 40.0, 20.0));
        let mut layers = HashMap::default();
        layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
        let d = Drawing { units: Units::Millimetres, precision: 0.0, layers, entities: es, printed: None };
        let l = find(&d, None);
        assert_eq!(l.views.len(), 1);
        assert_eq!(l.views[0].entities, vec![0, 1, 6, 7, 8, 9]);
    }

    #[test]
    fn a_disc_drawn_twice_is_one_face_not_a_front_and_a_top() {
        use crate::dxf::{Entity, Layer, Units};
        let circle = |c: Point, r: f64| Entity { shape: Shape::Circle { centre: c, radius: r }, layer: "0".into(), style: Style::Solid };
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let mut layers = HashMap::default();
        layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
        // A wheel drawn face-on twice, one above the other: one face, not a front and a top.
        let es = vec![circle([50.0, 50.0], 50.0), circle([50.0, 50.0], 5.0), circle([50.0, 200.0], 50.0), circle([50.0, 200.0], 5.0)];
        let d = Drawing { units: Units::Millimetres, precision: 0.0, layers, entities: es, printed: None };
        let l = find(&d, None);
        assert_eq!(l.views.iter().filter(|v| v.role == Role::Other).count(), 1);
        assert_eq!(l.same_face.len(), 1);
        // A disc and the 10 mm thick plate it is from above stay a front and a top.
        let mut es = vec![circle([50.0, 50.0], 50.0), circle([50.0, 50.0], 5.0)];
        es.extend([line([0.0, 150.0], [100.0, 150.0]), line([100.0, 150.0], [100.0, 160.0]), line([100.0, 160.0], [0.0, 160.0]), line([0.0, 160.0], [0.0, 150.0])]);
        let d = Drawing { entities: es, ..d };
        let l = find(&d, None);
        assert!(l.same_face.is_empty());
        assert_eq!(l.views.iter().filter(|v| v.role == Role::Other).count(), 0);
    }

    #[test]
    fn a_plate_and_its_edge_view_side_by_side_are_the_views_not_two_pieces_in_a_column() {
        use crate::dxf::{Entity, Layer, Units};
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| vec![line([x0, y0], [x1, y0]), line([x1, y0], [x1, y1]), line([x1, y1], [x0, y1]), line([x0, y1], [x0, y0])];
        // A plate 73 x 134 and its edge view 6 wide beside it, lined up across; and far off, two
        // small pieces of a pictorial, 11 wide, one above the other, lined up down the sheet.
        let mut es = rect(0.0, 0.0, 73.0, 134.0);
        es.extend(rect(150.0, 0.0, 156.0, 134.0));
        es.extend(rect(300.0, 200.0, 311.0, 208.0));
        es.extend(rect(300.0, 220.0, 311.0, 230.0));
        let mut layers = HashMap::default();
        layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
        let d = Drawing { units: Units::Millimetres, precision: 0.0, layers, entities: es, printed: None };
        let l = find(&d, None);
        let front = l.views.iter().find(|v| v.role == Role::Front).unwrap();
        assert_eq!(front.extent, [[0.0, 0.0], [73.0, 134.0]]);
    }

    #[test]
    fn a_detail_circle_over_a_view_is_not_of_it() {
        use crate::dxf::{Entity, Layer, Units};
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let circle = |c: Point, r: f64| Entity { shape: Shape::Circle { centre: c, radius: r }, layer: "0".into(), style: Style::Solid };
        // A bar 200 x 12 with a hole, and a detail's circle (r 15) drawn over its edges.
        let es = vec![line([0.0, 0.0], [200.0, 0.0]), line([200.0, 0.0], [200.0, 12.0]), line([200.0, 12.0], [0.0, 12.0]), line([0.0, 12.0], [0.0, 0.0]), circle([40.0, 6.0], 3.0), circle([120.0, 6.0], 15.0)];
        let mut layers = HashMap::default();
        layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
        let d = Drawing { units: Units::Millimetres, precision: 0.0, layers, entities: es, printed: None };
        let l = find(&d, None);
        assert_eq!(l.views.len(), 1);
        assert_eq!(l.views[0].extent, [[0.0, 0.0], [200.0, 12.0]]);
        assert!(!l.views[0].entities.contains(&5));
        assert!(l.views[0].entities.contains(&4));
        // Round its right end (an arc inside the circle the edges cross into), the circle over it.
        let es = vec![line([0.0, 0.0], [200.0, 0.0]), Entity { shape: Shape::Arc { centre: [200.0, 6.0], radius: 6.0, start: 270.0, end: 90.0 }, layer: "0".into(), style: Style::Solid }, line([200.0, 12.0], [0.0, 12.0]), line([0.0, 12.0], [0.0, 0.0]), circle([40.0, 6.0], 3.0), circle([200.0, 6.0], 15.0)];
        let d = Drawing { entities: es, ..d };
        let l = find(&d, None);
        assert_eq!(l.views.len(), 1);
        assert_eq!(l.views[0].extent, [[0.0, 0.0], [206.0, 12.0]]);
    }

    #[test]
    fn lettering_by_a_narrow_arm_is_not_of_it() {
        use crate::dxf::{Entity, Layer, Units};
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        // An arm 200 long, 60 tall at its ends and 20 in the middle (a printed sheet), a hole in
        // one end, and an "O" lettered as a closed square above the narrow middle, inside the
        // arm's box but not on the arm.
        let pts = [[0.0, 0.0], [200.0, 0.0], [200.0, 60.0], [160.0, 60.0], [160.0, 20.0], [40.0, 20.0], [40.0, 60.0], [0.0, 60.0]];
        let mut es: Vec<Entity> = (0..8).map(|k| line(pts[k], pts[(k + 1) % 8])).collect();
        es.push(Entity { shape: Shape::Circle { centre: [20.0, 40.0], radius: 5.0 }, layer: "0".into(), style: Style::Solid });
        let square = |x: f64, y: f64, a: f64| vec![line([x, y], [x + a, y]), line([x + a, y], [x + a, y + a]), line([x + a, y + a], [x, y + a]), line([x, y + a], [x, y])];
        es.extend(square(100.0, 40.0, 4.0));
        let mut layers = HashMap::default();
        layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
        let d = Drawing { units: Units::Millimetres, precision: 0.0, layers, entities: es, printed: Some(1.0) };
        let l = find(&d, None);
        let arm = l.views.iter().find(|v| v.entities.contains(&0)).unwrap();
        assert!(arm.entities.contains(&8));
        assert!(!arm.entities.contains(&9));
    }

    #[test]
    fn a_frame_with_a_title_block_is_a_border_at_any_size() {
        use crate::dxf::{Entity, Layer, Units};
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| vec![line([x0, y0], [x1, y0]), line([x1, y0], [x1, y1]), line([x1, y1], [x0, y1]), line([x0, y1], [x0, y0])];
        // A frame 150 x 100 (no standard sheet: a drawing at half size opened at 1:1), its title
        // block in the corner, and a front and a top view inside it.
        let mut es = rect(0.0, 0.0, 150.0, 100.0);
        es.push(line([100.0, 0.0], [100.0, 15.0]));
        es.push(line([100.0, 15.0], [150.0, 15.0]));
        es.extend(rect(20.0, 25.0, 60.0, 40.0));
        es.extend(rect(20.0, 50.0, 60.0, 75.0));
        let mut layers = HashMap::default();
        layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
        let d = Drawing { units: Units::Millimetres, precision: 0.0, layers, entities: es, printed: None };
        let l = find(&d, None);
        assert_eq!(l.border.len(), 6, "{:?}", l.border);
        assert_eq!(l.views.len(), 2);
        // A plate with two windows is not a frame: no title block.
        let mut es = rect(0.0, 0.0, 150.0, 100.0);
        es.extend(rect(20.0, 25.0, 60.0, 40.0));
        es.extend(rect(80.0, 25.0, 120.0, 40.0));
        let d = Drawing { entities: es, ..d };
        let l = find(&d, None);
        assert!(l.border.is_empty());
        assert_eq!(l.views.len(), 1);
    }

    #[test]
    fn a_printed_sheet_read_at_another_scale_is_a_border() {
        use crate::dxf::{Entity, Layer, Units};
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| vec![line([x0, y0], [x1, y0]), line([x1, y0], [x1, y1]), line([x1, y1], [x0, y1]), line([x0, y1], [x0, y0])];
        // A Letter sheet's frame printed to fit the page, read at 1.369 times its size: 372 x 288,
        // no standard sheet but the paper's Letter. One view inside it, no title block.
        let k = 1.369;
        let mut es = rect(0.0, 0.0, 271.9 * k, 210.2 * k);
        es.extend(rect(40.0, 60.0, 180.0, 110.0));
        let mut layers = HashMap::default();
        layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
        let d = Drawing { units: Units::Millimetres, precision: 0.0, layers, entities: es, printed: Some(1.0 / k) };
        let l = find(&d, None);
        assert_eq!(l.border.len(), 4, "{:?}", l.border);
        assert_eq!(l.views.len(), 1);
        // Not printed (a DXF), the same frame is a part with a window.
        let d = Drawing { printed: None, ..d };
        assert!(find(&d, None).border.is_empty());
    }

    #[test]
    fn the_projection_symbol_says_which_angle_and_is_not_a_view() {
        use crate::dxf::{Entity, Layer, Units};
        let line = |a: Point, b: Point| Entity { shape: Shape::Line { a, b }, layer: "0".into(), style: Style::Solid };
        let circle = |r: f64| Entity { shape: Shape::Circle { centre: [0.0, 0.0], radius: r }, layer: "0".into(), style: Style::Solid };
        // The cone to the right of its end view, its narrow end (5 across) nearer: third-angle;
        // its wide end (10 across) nearer: first-angle. Without its sloping sides, no symbol.
        let symbol = |narrow_x: f64, wide_x: f64, sides: bool| {
            let mut es = vec![circle(5.0), circle(2.5), line([narrow_x, -2.5], [narrow_x, 2.5]), line([wide_x, -5.0], [wide_x, 5.0])];
            if sides {
                es.push(line([narrow_x, -2.5], [wide_x, -5.0]));
                es.push(line([narrow_x, 2.5], [wide_x, 5.0]));
            }
            let mut layers = HashMap::default();
            layers.insert("0".to_string(), Layer { linetype: "CONTINUOUS".into(), shown: true });
            Drawing { units: Units::Millimetres, precision: 0.0, layers, entities: es, printed: None }
        };
        let third = projection_symbol(&symbol(10.0, 22.0, true)).unwrap();
        assert_eq!(third.0, Projection::Third);
        assert_eq!(third.1, vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(projection_symbol(&symbol(22.0, 10.0, true)).unwrap().0, Projection::First);
        assert!(projection_symbol(&symbol(10.0, 22.0, false)).is_none());
        let l = find(&symbol(10.0, 22.0, true), None);
        assert!(l.views.is_empty());
        assert_eq!((l.projection, l.source), (Projection::Third, Source::Symbol));
        // A coarse scan's cone with its short narrow end traced as a half circle: still its end.
        let mut rounded = symbol(10.0, 22.0, true);
        rounded.entities[2] = Entity { shape: Shape::Arc { centre: [10.0, 0.0], radius: 2.5, start: 90.0, end: 270.0 }, layer: "0".into(), style: Style::Solid };
        assert_eq!(projection_symbol(&rounded).unwrap().0, Projection::Third);
    }

    fn layout(name: &str, setting: Option<Projection>) -> Layout {
        let path = format!("{}/tests/drawings/{name}", env!("CARGO_MANIFEST_DIR"));
        find(&dxf::read(&std::fs::read(path).unwrap()).unwrap(), setting)
    }

    #[test]
    fn a_one_view_shaft_with_diameters_across_its_centre_line_is_turned() {
        let path = format!("{}/tests/drawings/real/turned-shaft.dxf", env!("CARGO_MANIFEST_DIR"));
        let d = dxf::read(&std::fs::read(path).unwrap()).unwrap();
        let mut l = find(&d, None);
        l.set_thickness(&d, None);
        assert!(l.turned());
        let [a, b] = l.turned.unwrap();
        assert!((a[1] - 50.0).abs() < 1e-9 && (b[1] - 50.0).abs() < 1e-9 && a[0] < 10.0 && b[0] > 85.0);
        // A washer's face, symmetrical with a diameter across its centre line, has no straight
        // sides along it: not turned.
        let face = dxf::read(&std::fs::read(format!("{}/tests/drawings/real/disc-face.dxf", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap();
        let mut fl = find(&face, None);
        fl.set_thickness(&face, None);
        assert!(!fl.turned());
        // Without the "Ø" marks, the same outline could be a flat plate: not turned.
        let mut plain = d.clone();
        for e in &mut plain.entities {
            if let Shape::Dimension { text, .. } = &mut e.shape {
                *text = Some("<>".into());
            }
        }
        let mut l = find(&plain, None);
        l.set_thickness(&plain, None);
        assert!(!l.turned());
    }

    fn roles(l: &Layout) -> Vec<(&'static str, [f64; 2])> {
        let r = |v: f64| (v * 1000.0).round() / 1000.0;
        l.views.iter().map(|v| (v.role.name(), [r(geom::width(v.extent)), r(geom::height(v.extent))])).collect()
    }

    #[test]
    fn plate_with_holes_is_a_front_and_a_top_in_third_angle_from_its_title_block() {
        let l = layout("plate-with-holes.dxf", None);
        assert_eq!(roles(&l), vec![("front", [100.0, 6.0]), ("top", [100.0, 60.0])]);
        assert_eq!((l.projection, l.source), (Projection::Third, Source::Note));
        assert!(!l.border.is_empty());
        assert_eq!(l.part_size(), [Some(100.0), Some(60.0), Some(6.0)]);
        // The four holes and their centre lines are part of the top view.
        let top = l.view(Role::Top).unwrap();
        let circles = top.entities.iter().filter(|&&i| matches!(l_entities("plate-with-holes.dxf")[i], Shape::Circle { .. })).count();
        assert_eq!(circles, 4);
        assert_eq!(l.loose, 0);
    }

    fn l_entities(name: &str) -> Vec<Shape> {
        let path = format!("{}/tests/drawings/{name}", env!("CARGO_MANIFEST_DIR"));
        dxf::read(&std::fs::read(path).unwrap()).unwrap().entities.into_iter().map(|e| e.shape).collect()
    }

    #[test]
    fn l_bracket_is_first_angle_from_where_its_top_view_sits() {
        let l = layout("l-bracket.dxf", None);
        assert_eq!(roles(&l), vec![("front", [60.0, 50.0]), ("top", [60.0, 30.0]), ("left", [30.0, 50.0])]);
        assert_eq!((l.projection, l.source), (Projection::First, Source::Layout));
        assert_eq!(l.part_size(), [Some(60.0), Some(30.0), Some(50.0)]);
        assert_eq!(l.mismatch(), None);
    }

    #[test]
    fn block_with_pocket_is_third_angle_with_a_right_view() {
        let l = layout("block-with-pocket.dxf", None);
        assert_eq!(roles(&l), vec![("front", [80.0, 30.0]), ("top", [80.0, 50.0]), ("right", [50.0, 30.0])]);
        assert_eq!((l.projection, l.source), (Projection::Third, Source::Layout));
        assert_eq!(l.part_size(), [Some(80.0), Some(50.0), Some(30.0)]);
    }

    #[test]
    fn the_setting_overrides_the_drawing() {
        // Told first-angle, the plate's upper view is the front and the lower one its top.
        let l = layout("plate-with-holes.dxf", Some(Projection::First));
        assert_eq!(roles(&l), vec![("front", [100.0, 60.0]), ("top", [100.0, 6.0])]);
        assert_eq!(l.source, Source::Setting);
    }

    #[test]
    fn a_single_view_with_holes_is_not_taken_for_a_border() {
        let body = "0\nLWPOLYLINE\n8\n0\n90\n4\n70\n1\n10\n0\n20\n0\n10\n50\n20\n0\n10\n50\n20\n30\n10\n0\n20\n30\n\
                    0\nCIRCLE\n8\n0\n10\n10\n20\n10\n40\n3\n0\nCIRCLE\n8\n0\n10\n40\n20\n20\n40\n3\n";
        let text = format!("0\nSECTION\n2\nENTITIES\n{body}0\nENDSEC\n0\nEOF\n");
        let l = find(&dxf::read(text.as_bytes()).unwrap(), None);
        assert!(l.border.is_empty());
        assert_eq!(roles(&l), vec![("front", [50.0, 30.0])]);
        assert_eq!(l.views[0].entities.len(), 3);
    }

    #[test]
    fn standard_sheets_and_borders_drawn_inside_them() {
        assert!(sheet_size(297.0, 210.0));
        assert!(sheet_size(210.0, 297.0));
        assert!(sheet_size(277.0, 190.0)); // A4 with a 10 mm margin
        assert!(sheet_size(400.0, 277.0)); // A3 with ISO 5457 margins (20 left, 10 elsewhere)
        assert!(!sheet_size(100.0, 60.0));
        assert!(!sheet_size(297.0, 100.0));
    }
}
