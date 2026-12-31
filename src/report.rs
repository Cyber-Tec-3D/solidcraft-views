//! What the plugin found in a drawing, as data for the reply and as a few lines for the user.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::design::Built;
use crate::dxf::{Drawing, Point, Shape, Style, Units};
use crate::features::{Found, Kind};
use crate::geom;
use crate::views::{Layout, Role, Source};

pub struct Report {
    pub units: String,
    units_mm: Option<f64>,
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
            Shape::Ellipse { .. } => {
                if let Some(e) = geom::extent_of(&geom::segments(&entity.shape)) {
                    grow(e[0]);
                    grow(e[1]);
                }
                "ellipse"
            }
            Shape::Polyline { vertices, .. } => {
                for (p, _) in vertices {
                    grow(*p);
                }
                "polyline"
            }
            Shape::Dimension { kind, value, text, .. } => {
                dimensions.push((kind.name().to_string(), *value, text.clone()));
                "dimension"
            }
            Shape::Text { .. } => "text",
            // Set aside as annotation (a hole's note may be read through it).
            Shape::Leader { .. } => {
                *skipped.entry("LEADER".to_string()).or_insert(0) += 1;
                "other"
            }
            Shape::Other(name) => {
                *skipped.entry(name.clone()).or_insert(0) += 1;
                "other"
            }
        };
        *counts.entry(kind).or_insert(0) += 1;
        if matches!(kind, "line" | "circle" | "arc" | "ellipse" | "polyline") {
            *styles.entry(entity.style.name().to_string()).or_insert(0) += 1;
        }
    }

    // Unknown units are read as millimetres, so the report says mm too.
    let units_mm = drawing.units.to_mm().or((drawing.units == crate::dxf::Units::Unknown).then_some(1.0));
    Report { units: drawing.units.name(), units_mm, counts, styles, dimensions, skipped, extents }
}

impl Report {
    #[cfg(test)]
    pub fn hidden(&self) -> usize {
        self.styles.get(Style::Hidden.name()).copied().unwrap_or(0)
    }

    /// Sizes in millimetres when the drawing's units are known, else in drawing units.
    fn size(&self, values: &[f64]) -> String {
        let scale = self.units_mm.unwrap_or(1.0);
        let joined: Vec<String> = values.iter().map(|v| round(v * scale).to_string()).collect();
        let unit = if self.units_mm.is_some() { " mm" } else { " drawing units" };
        joined.join(" x ") + unit
    }

    /// The import report SolidCraft shows: a one-line summary, one item per finding (the window
    /// groups them by title, worst first), and what the plugin read, under Details.
    #[allow(clippy::too_many_arguments)]
    pub fn loss_report(
        &self,
        file: &str,
        drawing: &Drawing,
        layout: &Layout,
        built: &Built,
        found: &Found,
        problem: Option<&str>,
        cut_problem: Option<&str>,
    ) -> Value {
        let names: Vec<&str> = built.sketched.iter().map(|r| r.name()).collect();
        let how = match layout.source {
            Source::Setting => "as chosen",
            Source::Note => "as the drawing says",
            Source::Symbol => "from the projection symbol",
            Source::Layout => "from the layout",
            Source::Assumed => "assumed",
        };
        let holes: usize = found.cuts.iter().filter(|c| matches!(c.kind, Kind::Hole { .. })).map(|c| c.pattern.map_or(1, |(n, _)| n)).sum();
        let sinks: usize = found.cuts.iter().filter(|c| matches!(c.kind, Kind::Countersink { .. })).map(|c| c.pattern.map_or(1, |(n, _)| n)).sum();
        let pockets = found.cuts.iter().filter(|c| matches!(c.kind, Kind::Pocket { .. })).count();
        let cutouts = found.cuts.iter().filter(|c| matches!(c.kind, Kind::Cutout { .. })).count();
        let bosses: usize = boss_list(found).len();
        let mut cut = Vec::new();
        if holes > 0 {
            cut.push(plural(holes, "hole"));
        }
        if sinks > 0 {
            cut.push(plural(sinks, "countersink"));
        }
        if pockets > 0 {
            cut.push(plural(pockets, "pocket"));
        }
        if cutouts > 0 {
            cut.push(plural(cutouts, "cutout"));
        }
        let mut done = Vec::new();
        if built.cuts > 0 && !cut.is_empty() {
            done.push(format!("cut {}", list(&cut.iter().map(String::as_str).collect::<Vec<_>>())));
        }
        if bosses > 0 && built.cuts > 0 {
            done.push(format!("made {} round", if bosses == 1 { "1 boss".to_string() } else { format!("{bosses} bosses") }));
        }
        let chamfers = built.fillets.iter().filter(|f| f.0).count();
        if built.fillets.len() > chamfers {
            done.push(format!("filleted {}", plural(built.fillets.len() - chamfers, "corner")));
        }
        if chamfers > 0 {
            done.push(format!("chamfered {}", plural(chamfers, "corner")));
        }
        if !built.placed.is_empty() {
            done.push(format!("placed {}", plural(built.placed.len(), "dimension")));
        }
        let done_text = match done.len() {
            0 => String::new(),
            1 => format!(" and {}", done[0]),
            _ => format!(", {}", list(&done.iter().map(String::as_str).collect::<Vec<_>>())),
        };
        let thickness = layout.thickness.filter(|_| layout.flat()).map(|(t, source)| {
            let from = if source == Source::Setting { "as given" } else { "from the note on the drawing" };
            (self.size(&[t]), from)
        });
        let summary = if let (true, Some((t, from))) = (built.solid, &thickness) {
            if built.folds > 0 {
                format!("Made the part from its one view as sheet metal {t} thick ({from}), folded along {}{done_text}.", plural(built.folds, "bend"))
            } else {
                format!("Made the part from its one view as a plate {t} thick ({from}){done_text}.")
            }
        } else if built.solid && built.turned {
            format!("Made the part from its one view, turned about its centre line{done_text}.")
        } else if built.solid {
            if layout.roles_given {
                format!("Made the part from its {} views{done_text} (views as chosen).", list(&names))
            } else {
                format!("Made the part from its {} views{done_text} ({}, {how}).", list(&names), layout.projection.name())
            }
        } else if problem.is_some() {
            "Could not make a solid from the views, so they are in the design as sketches.".to_string()
        } else if !names.is_empty() {
            format!("Only the {} view could be used, so it is in the design as a sketch.", list(&names))
        } else if !layout.views.is_empty() {
            format!("Found {} but could not tell which is which. Name them in Views when you open the drawing, by the numbers below.", plural(layout.views.len(), "view"))
        } else if layout.annotation > 0 || !layout.border.is_empty() {
            "No views found: no lines close up into an outline (besides the border, dimensions and lettering).".to_string()
        } else {
            "No views found: the drawing has no lines, circles, arcs or polylines.".to_string()
        };

        // A drawing of several parts: the solid is them merged, or one of them.
        let several = crate::assembly::several_parts(drawing);
        let summary = match &several {
            Some(_) if built.solid => format!("{summary} The drawing looks like several parts, read as one: see the report."),
            _ => summary,
        };
        let mut items = Vec::new();
        let mut item = |severity: &str, title: &str, subject: String, message: String, code: &str| {
            items.push(json!({"severity": severity, "title": title, "subject": subject, "message": short(&message), "code": code}));
        };
        if let Some(why) = &several {
            item("degraded", "Several parts", file.into(), format!("Read as one part, but {why}. Open each part's own drawing, or name one part's views in Views."), "several-parts");
        }
        if let Some(why) = problem {
            item("degraded", "No solid made", file.into(), format!("Extruding and intersecting the views failed: {why}"), "no-solid");
        }
        if let Some(why) = cut_problem {
            item("degraded", "Holes and pockets not cut", file.into(), format!("Cutting them broke the solid ({why}), so it is left whole. Their sketches are not in the design."), "cuts-failed");
        }
        if let Some((plan, side)) = layout.mismatch() {
            item("degraded", "Views disagree", file.into(), format!("The plan and side views show different depths: {} and {}.", self.size(&[plan]), self.size(&[side])), "depth-mismatch");
        }
        if drawing.units == Units::Unknown {
            item("degraded", "Units assumed", file.into(), "The drawing does not say its units, so they were read as millimetres. If it is drawn in other units, choose them in Units when you open it.".into(), "units-assumed");
        }
        let numbers = layout.numbers();
        for (label, role, cut_on) in &layout.apart {
            item(
                "info",
                "Section drawn apart",
                format!("section {label}"),
                format!("Used as the {} view: its cutting plane is drawn across the {} view, so it shows the part cut along that plane, as the {} view would see it.", role.name(), cut_on.name(), role.name()),
                "section-apart",
            );
        }
        // A small group by a bigger unused one (a pictorial's lugs or rims, traced apart from
        // it) is told with it, not as a view of its own.
        let others: Vec<usize> = layout.views.iter().enumerate().filter(|(_, v)| v.role == Role::Other).map(|(k, _)| k).collect();
        let hosts = pieces_of(&others.iter().map(|&k| layout.views[k].extent).collect::<Vec<_>>());
        let host = |k: usize| others.iter().position(|&o| o == k).and_then(|i| hosts[i]).map(|h| others[h]);
        for &k in &others {
            if host(k).is_some() {
                continue;
            }
            let v = &layout.views[k];
            let size = self.size(&[geom::width(v.extent), geom::height(v.extent)]);
            let pieces: Vec<String> = others.iter().copied().filter(|&p| host(p) == Some(k)).map(|p| format!("view {}", numbers[p])).collect();
            let with = match pieces.len() {
                0 => String::new(),
                1 => format!("With {} beside it, most likely a piece of it. ", pieces[0]),
                _ => format!("With {} beside it, most likely pieces of it. ", pieces.join(" and ")),
            };
            let why = if layout.same_face.contains(&k) && !layout.roles_given {
                format!("{with}It is a disc the size of the front view's: most likely the same face drawn again, as a part round from the front is not round from above or the side too. If it is a top or side view, name it in Views.")
            } else if layout.roles_given {
                format!("{with}Not named in the import form's Views.")
            } else {
                format!("{with}It does not line up with the front view (details, pictorials and unlabelled sections are not used). If it is a front, top or side view, name it in Views.")
            };
            item("dropped", "Views not used", format!("view {} ({size})", numbers[k]), why, "view-not-used");
        }
        // Kinds of entity that are only ever annotation or construction aids are set aside
        // quietly; anything else not read might have been part of the part.
        let quiet = |name: &str| {
            matches!(
                name,
                "SOLID" | "HATCH" | "LEADER" | "MULTILEADER" | "MLEADER" | "TOLERANCE" | "ATTDEF" | "ATTRIB" | "POINT"
                    | "VIEWPORT" | "WIPEOUT" | "IMAGE" | "ARC_DIMENSION" | "ACAD_TABLE" | "TABLE" | "XLINE" | "RAY" | "OLE2FRAME" | "FILL"
            )
        };
        let aside: Vec<String> = self.skipped.iter().filter(|(n, _)| quiet(n)).map(|(n, c)| format!("{c} {n}")).collect();
        if !aside.is_empty() {
            item("info", "Annotation set aside", file.into(), format!("Not part of the part: {}.", aside.join(", ")), "annotation-entities");
        }
        for (name, count) in self.skipped.iter().filter(|(n, _)| !quiet(n)) {
            let things = if *count == 1 { "1 entity".to_string() } else { format!("{count} entities") };
            item("dropped", "Drawing entities not read", name.clone(), format!("{things} of this kind not read."), "entity-not-read");
        }
        for v in layout.views.iter().filter(|v| v.role != Role::Other) {
            let hidden = v.entities.iter().filter(|&&i| drawing.entities[i].style == Style::Hidden).count();
            let extra = if hidden > 0 { format!(", {}", plural(hidden, "hidden line")) } else { String::new() };
            let k = layout.views.iter().position(|w| std::ptr::eq(w, v)).unwrap_or(0);
            let how = if layout.roles_given { " (as chosen)" } else { "" };
            item("info", "Views found", format!("view {}: {} view{how}", numbers[k], v.role.name()), format!("{}{extra}", self.size(&[geom::width(v.extent), geom::height(v.extent)])), "view");
        }
        if layout.rough > 0.0 && layout.views.iter().filter(|v| v.role != Role::Other).count() > 1 {
            item("degraded", "Views line up only roughly", file.into(), format!("No two views line up exactly; they were matched where they line up to within {}. Check the part against the drawing.", self.size(&[layout.rough])), "views-rough");
        }
        let [x, y, z] = layout.part_size();
        if let (Some(x), Some(y), Some(z)) = (x, y, z) {
            item("info", "Part size", file.into(), format!("About {} (width x depth x height), as drawn.", self.size(&[x, y, z])), "part-size");
        }
        if !built.solid && problem.is_none() && layout.views.len() == 1 && layout.thickness.is_none() {
            item("info", "One view", file.into(), "If the part is a plate, give its thickness when you open the drawing (or write one on it, such as \"6 MM PLATE\") and it is made as a solid.".into(), "one-view");
        }
        if built.solid && built.turned {
            item("info", "Turned", file.into(), "The one view is a turned part's side view: symmetrical about its centre line, with diameters measured across it. Its half on one side is turned a full circle about the centre line, less any bore its hidden lines draw along it. Diameters stay either side of the centre line when changed.".into(), "turned");
        }
        if let (true, Some((t, from))) = (built.solid, &thickness) {
            if built.folds > 0 {
                item("info", "Thickness", file.into(), format!("{t} ({from}): the one view is the sheet's flat pattern, made as sheet metal this thick (the rule \"Sheet\"). The parameter `thickness` changes it."), "thickness");
            } else {
                item("info", "Thickness", file.into(), format!("{t} ({from}): the one view is the plate's top face, extruded this thick. The parameter `thickness` changes it."), "thickness");
            }
        }
        if built.folds > 0 {
            for (n, b) in layout.bends.iter().enumerate() {
                let way = if b.up { "up" } else { "down" };
                let radius = b.radius.map(|r| format!(", inside radius {}", self.size(&[r]))).unwrap_or_default();
                item("info", "Bends", format!("Bend {}", n + 1), format!("Folded {way} {}°{radius} along its bend line, as the note \"{}\" says. The flat pattern is the drawing's.", round(b.angle), b.note), "bend");
            }
        }
        // A note rounding every corner, on a part folded as sheet metal: not done there yet.
        // (Rounded while the sheet is unfolded; said when none could be.)
        if let (true, Some((chamfer, size))) = (built.folds > 0 && built.fillets.is_empty(), crate::fillets::corner_note(drawing)) {
            let what = if chamfer { format!("chamfers every corner {}", self.size(&[size])) } else { format!("rounds every corner to radius {}", self.size(&[size])) };
            item("dropped", "Corners not rounded", file.into(), format!("The drawing's note {what}, but its corners could not be rounded on the part made as sheet metal: they are left sharp."), "corners-sheet");
        }
        if layout.unnoted_bends > 0 && layout.flat() {
            item("dropped", "Bends not folded", file.into(), format!("{} with no note saying which way and how far it bends (\"UP 90°\", \"DOWN 45° R2\"): left flat.", plural(layout.unnoted_bends, "bend line")), "bend-unnoted");
        }
        let projection = match layout.source {
            _ if layout.roles_given => "Not needed: the views were named when the drawing was opened.".to_string(),
            Source::Assumed if layout.views.len() > 1 => "Nothing on the drawing says, so first-angle was assumed. Choose the projection when you open it if that is wrong.".to_string(),
            _ => format!("{} ({how}).", capital(layout.projection.name())),
        };
        if layout.views.len() > 1 {
            item("info", "Projection", file.into(), projection, "projection");
        }
        if layout.annotation > 0 {
            let (what, verb) = if layout.annotation == 1 { ("1 line or curve", "is") } else { (&*format!("{} lines and curves", layout.annotation), "are") };
            item("info", "Annotation set aside", file.into(), format!("{what} on dimension, text or etching layers, or in groups with no closed outline (such as dimensions drawn as plain lines), {verb} not part of the part."), "annotation");
        }
        if layout.loose > 0 {
            item("info", "Centre lines set aside", file.into(), format!("{} of centre lines belong to no view.", plural(layout.loose, "group")), "loose-centre-lines");
        }
        if !layout.border.is_empty() {
            item("info", "Border set aside", file.into(), "The border and title block are not part of the part.".into(), "border");
        }
        let (mut rounds, mut bevels) = (0, 0);
        for (chamfer, r, partly) in &built.fillets {
            let partly = if *partly { " Only along part of the corner: where the faces beside it leave too little room, the app could not round it and it is left sharp." } else { "" };
            if *chamfer {
                bevels += 1;
                item("info", "Corners chamfered", format!("Chamfer {bevels}"), format!("{} mm x 45°: a chamfered corner, built sharp and then chamfered, so its size is a parameter of its own.{partly}", round(*r)), "chamfer");
            } else {
                rounds += 1;
                item("info", "Corners filleted", format!("Fillet {rounds}"), format!("R{}: a rounded corner, built sharp and then filleted, so its radius is a parameter of its own.{partly}", round(*r)), "fillet");
            }
        }
        if built.cuts > 0 {
            let mut counts: crate::map::HashMap<&str, usize> = crate::map::HashMap::default();
            for (n, (role, d, heights)) in boss_list(found).into_iter().enumerate() {
                let text = if heights.len() == 1 {
                    format!("{} diameter, {} tall, round from the {} view: the part around it is cut away down to its foot, or to what stands beside it.", self.size(&[d]), self.size(&[heights[0]]), role.name())
                } else {
                    // A boss standing both above and below a web (a link's): cut round on each side.
                    let tall: Vec<String> = heights.iter().map(|h| self.size(&[*h])).collect();
                    format!("{} diameter, round from the {} view where it stands alone ({} tall): the part around it is cut away there.", self.size(&[d]), role.name(), tall.join(" and "))
                };
                item("info", "Bosses made round", format!("Boss {}", n + 1), text, "boss");
            }
            for c in &found.cuts {
                if let Kind::AroundBosses { .. } = &c.kind {
                    continue;
                }
                let (what, shape) = match c.kind {
                    Kind::Hole { diameter } => ("Hole", format!("{} diameter", self.size(&[diameter]))),
                    Kind::Pocket { width, length } => ("Pocket", format!("{} pocket", self.size(&[width, length]))),
                    Kind::Cutout { width, length } => ("Cutout", format!("cutout in a {} box", self.size(&[width, length]))),
                    Kind::Countersink { diameter, angle } => ("Countersink", format!("{} countersink, {}°", self.size(&[diameter]), round(angle))),
                    Kind::AroundBosses { .. } => unreachable!(),
                };
                let n = counts.entry(what).or_insert(0);
                *n += 1;
                let depth = if c.through { "through".to_string() } else { format!("{} deep", self.size(&[c.depth[1] - c.depth[0]])) };
                item("info", "Holes and pockets cut", format!("{what} {n}"), format!("{shape}, {depth}, from the {} view.", c.role.name()), "cut");
            }
        }
        for (text, holes, deep) in &found.notes {
            let thread = crate::callouts::parse(text).and_then(|c| c.thread);
            let what = if crate::callouts::depth_only(text).is_some() { "pocket" } else { "hole" };
            let mut message = format!("Read for {}", plural(*holes, what));
            if *deep {
                message.push_str(": cut as deep as it says, which the other views do not show");
            }
            let count = crate::callouts::parse(text).and_then(|c| c.count);
            if let Some(n) = count.filter(|&n| found.cuts.iter().any(|c| c.pattern.is_some_and(|(m, _)| m == n))) {
                message.push_str(&format!(", and patterned {n} times round its pitch circle (the drawing draws one)"));
            }
            if let Some(t) = thread {
                match built.threads_marked.iter().find(|(m, _)| *m == t) {
                    Some((_, None)) => message.push_str(&format!(". The thread ({t}) is marked on the hole as a cosmetic thread: the hole stays at its drawn size")),
                    Some((_, Some(why))) => message.push_str(&format!(". The thread ({t}) is not marked: {why}. The hole is cut at its drawn size")),
                    None => message.push_str(&format!(". The thread ({t}) is not modelled: the hole is cut at its drawn size")),
                }
            }
            message.push('.');
            item("info", "Hole notes", text.clone(), message, "hole-note");
        }
        // Threads not of a hole's note: a turned part's step a thread note points at.
        let of_notes: Vec<String> = found.notes.iter().filter_map(|(text, _, _)| crate::callouts::parse(text).and_then(|c| c.thread)).collect();
        for (t, why) in built.threads_marked.iter().filter(|(t, _)| !of_notes.contains(t)) {
            let message = match why {
                None => format!("Marked on the step the note points at as a cosmetic {t} thread: the step stays at its drawn size."),
                Some(why) => format!("Not marked on the step the note points at: {why}."),
            };
            item("info", "Threads", t.clone(), message, "thread");
        }
        if found.unsure > 0 && !built.turned {
            item("info", "Shapes not cut", file.into(), format!("{} inside the views have nothing in the other views showing how deep they go, so they were not cut.", plural(found.unsure, "closed shape")), "cut-unsure");
        }
        if built.solid && found.unused_hidden > 0 {
            let verb = if found.unused_hidden == 1 { "shows an edge" } else { "show edges" };
            item("info", "Hidden lines not used", file.into(), format!("{} {verb} behind the part, or features not recognised yet. They are in the sketches as construction lines.", plural(found.unused_hidden, "hidden line")), "hidden-not-used");
        }
        if !built.placed.is_empty() {
            let linked = if built.linked > 0 {
                format!(" {} {} them (extrudes, and the same size on other views), so changing one changes the part everywhere it shows.", plural(built.linked, "other size"), if built.linked == 1 { "follows" } else { "follow" })
            } else {
                String::new()
            };
            item("info", "Dimensions placed", file.into(), format!("{} of the {} found on the drawing are on the sketches as parameters.{linked}", built.placed.len(), plural(self.dimensions.len(), "dimension")), "dimensions-placed");
        }
        for (i, why) in &built.unplaced {
            let what = match &drawing.entities[*i].shape {
                Shape::Dimension { kind, value, text, .. } => {
                    let v = crate::design::dimension_value(*value, text.as_deref());
                    let shown = match kind {
                        crate::dxf::DimensionKind::Angular => v.map(|v| format!("{}°", round(v))).unwrap_or_default(),
                        _ => v.map(|v| self.size(&[v])).unwrap_or_default(),
                    };
                    format!("{} {shown}", kind.name())
                }
                _ => "dimension".into(),
            };
            item("degraded", "Dimensions not placed", what.trim().to_string(), format!("Not placed because {why}."), "dimension-not-placed");
        }

        json!({"summary": short(&summary), "items": items, "details": self.details(file, layout)})
    }

    /// What the plugin read, for the report's Details.
    fn details(&self, file: &str, layout: &Layout) -> Value {
        let [x, y, z] = layout.part_size();
        json!({
            "projection": layout.projection.name(),
            "views": layout.views.iter().map(|v| json!({
                "name": v.role.name(),
                "size": [round(geom::width(v.extent)), round(geom::height(v.extent))],
                "min": [round(v.extent[0][0]), round(v.extent[0][1])],
                "entities": v.entities.len(),
            })).collect::<Vec<_>>(),
            "part_size": [x.map(round), y.map(round), z.map(round)],
            "file": file,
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

/// What a PDF drawing adds to the import report: the scale it was read at and where that came
/// from, the pages not read, and that its dimensions are not read yet.
pub fn pdf_items(reply: &mut Value, file: &str, info: &crate::pdf::Read) {
    let mut add = |severity: &str, title: &str, message: String, code: &str| {
        if let Some(items) = reply["items"].as_array_mut() {
            items.push(json!({"severity": severity, "title": title, "subject": file, "message": short(&message), "code": code}));
        }
    };
    let ratio = |s: f64| if s >= 1.0 { format!("1:{}", round(s)) } else { format!("{}:1", round(1.0 / s)) };
    match info.source {
        crate::pdf::ScaleSource::Given => add("info", "Scale", format!("Read at {}, as chosen when it was opened.", ratio(info.scale)), "pdf-scale"),
        crate::pdf::ScaleSource::Dimensions if info.inches => add("info", "Scale", format!("Read at {}, worked out from its dimensions, which are in inches: their numbers are in millimetres in the design.", ratio(info.scale)), "pdf-scale"),
        crate::pdf::ScaleSource::Dimensions => add("info", "Scale", format!("Read at {}, worked out from its dimensions.", ratio(info.scale)), "pdf-scale"),
        crate::pdf::ScaleSource::Note => add("info", "Scale", format!("Read at {}, as the drawing says.", ratio(info.scale)), "pdf-scale"),
        crate::pdf::ScaleSource::Assumed => add("degraded", "Scale assumed", "Nothing on the drawing gives its scale, so it was read as drawn full size (1:1). If it is not, the part is the wrong size.".into(), "pdf-scale-assumed"),
    }
    if let Some(note) = info.note_disagrees {
        add("degraded", "Scale note does not match", format!("The note says {}, but the dimensions say {}; the dimensions were used.", ratio(note), ratio(info.scale)), "pdf-scale-mismatch");
    }
    if info.pages > 1 {
        let why = match info.page_source {
            crate::pdf::PageSource::Given => "as chosen in Page".to_string(),
            _ => "the one with the most drawing on it; choose another in Page when you open it".to_string(),
        };
        add("info", "Page read", format!("Page {} of {} was read, {why}. The others were not.", info.page, info.pages), "pdf-pages");
    }
}

/// What the import form's choices changed: units chosen for a DXF (and what the file said), or
/// units chosen for a drawing that has none to choose.
/// A DXF drawn at a scale, read at full size (see `dxf::drawn_scale`).
pub fn dxf_scale_items(reply: &mut Value, file: &str, found: &crate::dxf::DrawnScale, given: bool) {
    let ratio = |k: f64| if k < 1.0 { format!("{}:1", round(1.0 / k)) } else { format!("1:{}", round(k)) };
    let mut add = |severity: &str, title: &str, message: String, code: &str| {
        if let Some(items) = reply["items"].as_array_mut() {
            items.push(json!({"severity": severity, "title": title, "subject": file, "message": short(&message), "code": code}));
        }
    };
    match found {
        crate::dxf::DrawnScale::Exact(k) if given => add("info", "Scale", format!("Read at {}, as chosen when it was opened.", ratio(*k)), "dxf-scale"),
        crate::dxf::DrawnScale::Exact(k) => add("info", "Scale", format!("Drawn at {}, as its dimensions say: read at full size.", ratio(*k)), "dxf-scale"),
        crate::dxf::DrawnScale::Rough(k, off) => add(
            "degraded",
            "Not drawn to scale",
            format!(
                "Most of its dimensions say it is drawn at about {}, but not all: it was read at that scale, so its shape is as drawn and its sizes are only roughly right. {} that disagree{} with it by more than 8% {} set aside, measured from the drawing instead of typed. Check the part, and type the right sizes into Parameters.",
                ratio(*k),
                plural(off.len(), "dimension"),
                if off.len() == 1 { "s" } else { "" },
                if off.len() == 1 { "was" } else { "were" }
            ),
            "dxf-not-to-scale",
        ),
        crate::dxf::DrawnScale::Full => {}
    }
}

pub fn choice_items(reply: &mut Value, file: &str, drawing: &Drawing, ignored: Option<Units>, replaced: Option<Units>) {
    let mut add = |severity: &str, title: &str, message: String, code: &str| {
        if let Some(items) = reply["items"].as_array_mut() {
            items.push(json!({"severity": severity, "title": title, "subject": file, "message": short(&message), "code": code}));
        }
    };
    if let Some(was) = replaced {
        let said = if was == Units::Unknown { "does not say its units".to_string() } else { format!("says {}", was.name()) };
        add("info", "Units", format!("Read in {}, as chosen (the file {said}).", drawing.units.name()), "units-chosen");
    }
    if ignored.is_some() {
        add("info", "Units not used", "PDFs and scans are measured on the paper, so the units chosen were not used; the scale sets their size.".into(), "units-ignored");
    }
}

/// What a photo of a part on the marker sheet adds to the import report: how the camera was
/// worked out, the thickness used, and what to check.
pub fn photo_items(reply: &mut Value, file: &str, info: &crate::photo::Read) {
    let mut add = |severity: &str, title: &str, message: String, code: &str| {
        if let Some(items) = reply["items"].as_array_mut() {
            items.push(json!({"severity": severity, "title": title, "subject": file, "message": short(&message), "code": code}));
        }
    };
    let focal = match info.focal_from {
        crate::photo::Focal::Exif => "as the photo's EXIF says",
        crate::photo::Focal::Perspective => "worked out from the sheet's perspective",
        crate::photo::Focal::Assumed => "assumed (a usual phone lens): the photo was too square-on to tell",
    };
    add("info", "Photo", format!("A part on the marker sheet: {} x {} pixels, a {} mm (35 mm equivalent) lens, {focal}. The camera was {} mm above the sheet, leaning {}° from straight down.", info.width, info.height, round(info.focal_35), round(info.camera_height), round(info.lean)), "photo");
    let pct = round(info.print_scale * 100.0);
    match info.printed {
        crate::photo::Printed::Given => add("info", "Marker sheet", format!("Printed at {pct}% (from the marker spacing given)."), "photo-print-scale"),
        crate::photo::Printed::Paper => add("info", "Marker sheet", format!("Printed at {pct}%, not 100%: the A4 paper measures wider than the squares say, so the printer shrank them to fit. Sizes are corrected for it; print at actual size for the best accuracy."), "photo-print-scale"),
        crate::photo::Printed::Assumed => add("info", "Marker sheet", "Taken as printed at 100%. If its 100 mm scale bar does not measure 100 mm, measure the bottom squares' centres apart and give it as Marker spacing.".into(), "photo-print-scale"),
    }
    if info.thickness > 0.0 {
        let walls = if info.wall_mm2 >= 1.0 { format!(" {} mm² of wall seen beside it was left out.", round(info.wall_mm2)) } else { String::new() };
        add("info", "Top face", format!("The outline is the part's top face, {} mm above the sheet.{walls}", round(info.thickness)), "photo-top-face");
    } else {
        add("degraded", "Thickness not given", "Without the part's thickness, the outline is what the camera saw, walls and all, so it is a little big. Give the thickness when you open the photo.".into(), "photo-no-thickness");
    }
    if info.turned.abs() >= 0.05 {
        add("info", "Turned square", format!("The part lay turned {}° on the sheet; its outline was turned square to the axes.", round(info.turned)), "photo-turned");
    }
    if info.rounded > 0.0 {
        add("info", "Sizes rounded", format!("Sizes measured from the photo, rounded to {} mm. Check them against the part, and type the right values into Parameters.", round(info.rounded)), "photo-rounded");
    }
    if info.others > 0 {
        add("dropped", "Other things on the sheet", format!("{} besides the part (the biggest) were left out.", if info.others == 1 { "1 other thing".to_string() } else { format!("{} other things", info.others) }), "photo-others");
    }
    // Everything on the sheet, measured where it lay: for checking the photo against things of
    // known size.
    for (k, t) in info.things.iter().enumerate() {
        let what = if k == 0 { "the part".to_string() } else { format!("thing {}", k + 1) };
        let shape = match t.round {
            Some((d, rms)) => format!("round, {} mm across (edge within {} mm of a circle)", round(d), round(rms)),
            None => format!("{} x {} mm", round(t.size[0]), round(t.size[1])),
        };
        add("info", "Measured on the sheet", format!("{what}: {shape}, its middle {} mm across and {} mm up the sheet.", round(t.centre[0]), round(t.centre[1])), "photo-measured");
    }
    if info.at_edge {
        add("degraded", "Part at the edge", "The part touches the sheet's edge or something printed on it (a square, a corner tick, the notes), where the photo is not read, so some of it may be cut off. Lay it clear of them.".into(), "photo-at-edge");
    }
}

/// What a scan adds to the import report: its resolution and where that came from, how far it was
/// straightened, the scale it was read at, and that its numbers are not read yet.
pub fn scan_items(reply: &mut Value, file: &str, info: &crate::scan::Read) {
    let mut add = |severity: &str, title: &str, message: String, code: &str| {
        if let Some(items) = reply["items"].as_array_mut() {
            items.push(json!({"severity": severity, "title": title, "subject": file, "message": short(&message), "code": code}));
        }
    };
    let halved = if info.halved { ", halved to read it" } else { "" };
    if let Some(f) = &info.flattened {
        let shape = match f.page {
            Some(page) => format!("the shape of {} {page} page", if page.starts_with(['A', 'E', 'I', 'O', 'U']) { "an" } else { "a" }),
            None => format!("{} wide to 1 high, worked out from the perspective", round(f.aspect)),
        };
        add("info", "Page flattened", format!("The page was photographed at an angle: its four corners were found against what it lies on and mapped to a rectangle, {shape}, before it was read."), "scan-flattened");
    }
    if info.hatching > 0 {
        add("info", "Hatching set aside", format!("{} of hatching (evenly spaced parallel slanted lines) set aside from the outlines: read as hatching where a view is a section, not as edges.", if info.hatching == 1 { "1 line".to_string() } else { format!("{} lines", info.hatching) }), "scan-hatching");
    }
    if info.fills > 0 {
        add("info", "Shading set aside", format!("{} of solid ink (a shaded picture, a filled area) set aside: it is not lines.", if info.fills == 1 { "1 area".to_string() } else { format!("{} areas", info.fills) }), "scan-fills");
    }
    if info.dpi_from_file {
        add("info", "Resolution", format!("{} x {} pixels at {} dpi, as the file says{halved}.", info.width, info.height, round(info.dpi)), "scan-dpi");
    } else if let Some(page) = info.page {
        let says = match info.screen_dpi {
            Some(d) => format!("The file says {} dpi, a screen's default, not the scan's.", round(d)),
            None => "The file does not say its resolution.".to_string(),
        };
        add("info", "Resolution worked out", format!("{says} It is the shape of a whole {page} page, and {page} gives its outlines the usual weight, so {} dpi{halved}. If the page was cropped or is another size, give the scan's resolution when you open it.", round(info.dpi)), "scan-dpi-page");
    } else {
        let says = match info.screen_dpi {
            Some(d) => format!("The file says {} dpi, a screen's default, not the scan's", round(d)),
            None => "The file does not say its resolution".to_string(),
        };
        add("degraded", "Resolution assumed", format!("{says}, so {} dpi was used{halved}. If that is wrong, the part is the wrong size: give the scan's resolution when you open it.", round(info.dpi)), "scan-dpi-assumed");
    }
    if info.tilt.abs() > 0.0 {
        add("info", "Straightened", format!("The scan was turned {}°; it was turned back.", round(info.tilt)), "scan-tilt");
    }
    let ratio = if info.scale >= 1.0 { format!("1:{}", round(info.scale)) } else { format!("{}:1", round(1.0 / info.scale)) };
    match info.scale_source {
        crate::pdf::ScaleSource::Given => add("info", "Scale", format!("Read at {ratio}, as chosen when it was opened."), "scan-scale"),
        crate::pdf::ScaleSource::Dimensions => add("info", "Scale", format!("Read at {ratio}, worked out from the numbers printed on it."), "scan-scale"),
        crate::pdf::ScaleSource::Note => add("info", "Scale", format!("Read at {ratio}, as the drawing says."), "scan-scale"),
        crate::pdf::ScaleSource::Assumed => add("degraded", "Scale assumed", format!("Read at {ratio}: its numbers did not say its scale. If the part is the wrong size, give the drawing's scale when you open it."), "scan-scale"),
    }
    if !info.unsure.is_empty() {
        let each: Vec<String> = info.unsure.iter().map(|(text, at)| format!("like \"{text}\", {} mm across and {} mm down the sheet", at[0].round(), at[1].round())).collect();
        let n = info.unsure.len();
        add("degraded", "Numbers not read for certain", format!("{} could not be read for certain ({}), so {} no size: the sizes there are as drawn. Check them, and type the right values into Parameters.", if n == 1 { "1 number".to_string() } else { format!("{n} numbers") }, each.join("; "), if n == 1 { "it sets" } else { "they set" }), "scan-number-unsure");
    }
    let rounding = if info.rounded > 0.0 { format!("rounded to {} mm", round(info.rounded)) } else { "not rounded".to_string() };
    if info.numbers > 0 {
        if !info.unmatched.is_empty() {
            let n = info.unmatched.len();
            add("degraded", "Numbers not matched", format!("{} read off the scan {} matched to no dimension line, so {} no size: {}. {} as drawn: check {} against the drawing, and type the right {} into Parameters.", if n == 1 { "1 number".to_string() } else { format!("{n} numbers") }, if n == 1 { "was" } else { "were" }, if n == 1 { "it sets" } else { "they set" }, info.unmatched.join(", "), if n == 1 { "The size it gives is" } else { "The sizes they give are" }, if n == 1 { "it" } else { "them" }, if n == 1 { "value" } else { "values" }), "scan-number-unmatched");
        }
        let set = info.numbers - info.unmatched.len().min(info.numbers);
        add("info", "Numbers read", format!("{} numbers were read off the scan, {set} of them matched to a dimension line (see the dimensions). A number that could not be read at all is not counted, nor is its dimension: sizes not set by a number come from how it is drawn, {rounding}. Check them against the drawing.", info.numbers), "scan-sizes");
    } else {
        add("info", "Sizes as drawn", format!("No numbers could be read off the scan: sizes come from how it is drawn, {rounding}. Check them against the drawing, and type the right values into Parameters."), "scan-sizes");
    }
}

/// At most 240 characters, which the import report allows per line.
/// For each group's box, the bigger group it is most likely a piece of, if any (by index): a
/// quarter of its area or less, and within six tenths of its size of its box (a pictorial's lugs
/// or rims, traced apart from the rest of the picture). The biggest such neighbour.
fn pieces_of(extents: &[geom::Extent]) -> Vec<Option<usize>> {
    let area = |e: geom::Extent| geom::width(e) * geom::height(e);
    let beside = |s: geom::Extent, b: geom::Extent| {
        let grow = 0.6 * geom::width(b).max(geom::height(b));
        area(s) < 0.25 * area(b) && s[0][0] >= b[0][0] - grow && s[0][1] >= b[0][1] - grow && s[1][0] <= b[1][0] + grow && s[1][1] <= b[1][1] + grow
    };
    (0..extents.len())
        .map(|k| (0..extents.len()).filter(|&b| b != k && beside(extents[k], extents[b])).max_by(|&x, &y| area(extents[x]).total_cmp(&area(extents[y]))))
        .collect()
}

fn short(text: &str) -> String {
    if text.chars().count() <= 240 { text.to_string() } else { text.chars().take(239).collect::<String>() + "…" }
}

fn capital(word: &str) -> String {
    let mut c = word.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// "front", "front and top", "front, top and left".
fn list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// "1 line", "2 lines".
fn plural(n: usize, word: &str) -> String {
    if n == 1 { format!("1 {word}") } else { format!("{n} {word}s") }
}

/// Rounds to 0.001, which is finer than any drawing is dimensioned, so test results and the
/// summary do not carry floating-point noise.
pub(crate) fn round(v: f64) -> f64 {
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
    fn a_pictorials_loose_pieces_are_told_with_it() {
        // The textbook bracket's picture and its two lugs traced apart, below it; a detail view
        // far off, as big as the lugs, is a view of its own.
        let picture = [[277.9, 446.9], [397.4, 546.6]];
        let lug = [[322.5, 385.3], [347.4, 402.3]];
        let other_lug = [[264.8, 417.7], [291.8, 431.5]];
        let far = [[10.0, 10.0], [35.0, 27.0]];
        assert_eq!(pieces_of(&[picture, lug, other_lug, far]), vec![None, Some(0), Some(0), None]);
    }

    #[test]
    fn a_fillet_made_along_part_of_its_corner_says_so() {
        let d = drawing("plate-with-holes.dxf");
        let layout = crate::views::find(&d, None);
        let found = crate::features::find(&d, &layout);
        let mut built = crate::design::build("plate", &d, &layout, 1.0, true, &found.cuts);
        built.fillets = vec![(false, 6.0, true), (false, 3.0, false)];
        let reply = report(&d).loss_report("plate.dxf", &d, &layout, &built, &found, None, None);
        let fillets: Vec<&str> = reply["items"].as_array().unwrap().iter().filter(|i| i["code"] == "fillet").map(|i| i["message"].as_str().unwrap()).collect();
        assert_eq!(fillets.len(), 2);
        assert!(fillets[0].contains("Only along part of the corner"), "{fillets:?}");
        assert!(!fillets[1].contains("Only along"), "{fillets:?}");
    }

    #[test]
    fn a_corner_note_on_sheet_metal_says_the_corners_are_left_sharp() {
        let mut d = drawing("real/flat-bracket.dxf");
        let mut layout = crate::views::find(&d, None);
        layout.set_thickness(&d, None);
        let found = crate::features::find(&d, &layout);
        let codes = |d: &Drawing, layout: &crate::views::Layout| -> Vec<String> {
            let built = crate::design::build("bracket", d, layout, 1.0, true, &found.cuts);
            assert!(built.folds > 0);
            let reply = report(d).loss_report("bracket.dxf", d, layout, &built, &found, None, None);
            reply["items"].as_array().unwrap().iter().filter(|i| i["code"] == "corners-sheet").map(|i| i["message"].as_str().unwrap().to_string()).collect()
        };
        assert!(codes(&d, &layout).is_empty());
        d.entities.push(dxf::Entity { shape: crate::dxf::Shape::Text { at: [0.0, 74.0], text: "ALL CORNERS R5".into() }, layer: "0".into(), style: crate::dxf::Style::Solid });
        let said = codes(&d, &layout);
        assert_eq!(said.len(), 1);
        assert!(said[0].contains("radius 5 mm") && said[0].contains("left sharp"), "{said:?}");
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
    fn entities_not_read_are_counted_by_kind() {
        let d = dxf::read(b"0\nSECTION\n2\nENTITIES\n0\n3DFACE\n8\n0\n0\n3DFACE\n8\n0\n0\nENDSEC\n0\nEOF\n").unwrap();
        assert_eq!(report(&d).skipped.get("3DFACE"), Some(&2));
    }
}

/// A gear's teeth drawn in from its note.
pub fn gear_items(reply: &mut Value, file: &str, g: &crate::gear::Gear, mm: f64) {
    let Some(items) = reply["items"].as_array_mut() else { return };
    let message = format!(
        "{} teeth, module {} mm, pressure angle {}° (from the note \"{}\"): the tip circle is drawn as the teeth's standard involute outline (addendum one module, dedendum 1.25), so the part is made with its teeth. The tip circle's diameter dimension is not on the teeth.",
        g.teeth,
        (g.module * mm * 1000.0).round() / 1000.0,
        g.pressure_angle,
        g.note
    );
    items.push(json!({"code": "gear", "message": message, "severity": "info", "subject": file, "title": "Gear teeth"}));
}

/// The sections and half sections read, by the view each is.
pub fn section_items(reply: &mut Value, layout: &crate::views::Layout, sections: &[crate::sections::HalfSection]) {
    for s in sections {
        let c = [(s.extent[0][0] + s.extent[1][0]) / 2.0, (s.extent[0][1] + s.extent[1][1]) / 2.0];
        let view = layout.views.iter().find(|v| geom::contains_point(v.extent, c)).map_or("a", |v| v.role.name());
        let halves = if s.upright { "left and right of" } else { "above and below" };
        let edges = if s.edges == 1 { "1 edge".to_string() } else { format!("{} edges", s.edges) };
        let (title, code, message) = if s.full {
            ("Section read", "section", format!("The {view} view is a section, cut right across: the walls of the holes and hollows it cuts through ({edges}) are taken as hidden lines, as an uncut view draws them."))
        } else {
            ("Half section read", "half-section", format!("The {view} view is a half section: the edges inside the part it shows in its cut half ({edges}) are taken as hidden lines, {halves} its centre line."))
        };
        if let Some(items) = reply["items"].as_array_mut() {
            items.push(json!({"severity": "info", "title": title, "subject": format!("{view} view"), "message": short(&message), "code": code}));
        }
    }
}

/// The bosses made round, each once: its view, diameter, and how tall each round cut around it is.
/// Cuts on one view around the same bosses (a link's, standing above and below its web) are the
/// same bosses at two heights.
fn boss_list(found: &Found) -> Vec<(Role, f64, Vec<f64>)> {
    let mut groups: Vec<(Role, Vec<f64>, Vec<f64>)> = Vec::new();
    for c in &found.cuts {
        let Kind::AroundBosses { diameters, .. } = &c.kind else { continue };
        let h = c.depth[1] - c.depth[0];
        match groups.iter_mut().find(|(r, ds, _)| *r == c.role && ds == diameters) {
            Some(g) => g.2.push(h),
            None => groups.push((c.role, diameters.clone(), vec![h])),
        }
    }
    groups.into_iter().flat_map(|(r, ds, hs)| ds.into_iter().map(move |d| (r, d, hs.clone()))).collect()
}
