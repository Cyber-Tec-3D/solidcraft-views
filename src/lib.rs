//! Model from Views: builds a part from the views on a drawing.
//!
//! An importer: SolidCraft hands it the drawing the user opened (File › Open, drag and drop, or
//! the Plugins menu), and it writes back a new design. This version reads DXF, vector PDF and
//! scanned (PNG, JPEG) drawings, finds the
//! front, top and side views, sketches each on its plane, builds the part by extruding the front
//! and intersecting the others with it, and cuts the holes and pockets the views show. The
//! drawing's dimensions come next; see README.md.

wit_bindgen::generate!({ path: "wit", world: "importer-plugin" });

mod assembly;
mod callouts;
mod design;
mod dwg;
mod dxf;
mod features;
mod fillets;
mod gear;
mod geom;
mod glyphs;
mod manual;
/// Maps that iterate in the same order on every run: the readers' results never depend on a
/// random hash seed (std's HashMap is seeded randomly on most targets, not in the sandbox).
mod map {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::BuildHasherDefault;
    pub type HashMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<DefaultHasher>>;
}
mod ocr;
mod page;
mod pdf;
mod photo;
mod report;
mod scan;
mod sections;
mod sheet;
mod views;

use craft::plugin::types::{FieldFailure, PluginError};
use craft::plugin::{design as host_design, evaluate, source};
use exports::craft::plugin::importer::Guest;
use serde_json::{json, Value};

/// The largest drawing read, so one import stays well inside its memory budget.
const MAX_BYTES: u64 = 32 << 20;
/// How much one host call reads or writes; the host allows up to 1 MiB.
const CHUNK: usize = 1 << 20;

struct Importer;

impl Guest for Importer {
    fn import_file(entry: String, file: source::FileInfo, options: String) -> Result<String, PluginError> {
        if entry != "drawing" {
            return Err(invalid("entry", format!("no entry `{entry}`")));
        }
        let options: Value = serde_json::from_str(&options).map_err(|e| invalid("options", e))?;
        let setting = match options.get("projection").and_then(Value::as_str).unwrap_or("auto") {
            "auto" => None,
            "first-angle" => Some(views::Projection::First),
            "third-angle" => Some(views::Projection::Third),
            other => return Err(invalid("projection", format!("`{other}` is not auto, first-angle or third-angle"))),
        };
        if file.size > MAX_BYTES {
            return Err(PluginError::Unsupported(format!(
                "{} is {} MB; this version reads drawings up to {} MB",
                file.name,
                file.size >> 20,
                MAX_BYTES >> 20
            )));
        }
        let bytes = read_all(file.size)?;
        let scale = match options.get("scale").and_then(Value::as_str).map(str::trim) {
            None | Some("") => None,
            Some(s) if s.eq_ignore_ascii_case("auto") => None,
            Some(s) => Some(parse_scale(s).ok_or_else(|| invalid("scale", "write the drawing's scale as 1:1, 1:2, 2:1 and so on, or auto"))?),
        };
        let dpi = options.get("dpi").and_then(Value::as_f64).filter(|d| *d > 0.0);
        match options.get("mode").and_then(Value::as_str).unwrap_or("build the part") {
            "build the part" => {}
            "image to sketch over" => {
                let stem = file.name.rsplit_once('.').map_or(file.name.as_str(), |(s, _)| s);
                let (design, reply) = manual::open(&file.name, stem, &bytes, scale, dpi)?;
                for chunk in design.to_string().as_bytes().chunks(CHUNK) {
                    host_design::write(chunk)?;
                }
                return Ok(reply.to_string());
            }
            other => return Err(invalid("mode", format!("`{other}` is not build the part or image to sketch over"))),
        }
        let mut from_scan = None;
        let mut from_photo = None;
        let thickness_mm = options.get("thickness").and_then(Value::as_f64).filter(|t| *t > 0.0);
        let image = options.get("image").and_then(Value::as_str).unwrap_or("auto");
        if !matches!(image, "auto" | "drawing" | "part photo") {
            return Err(invalid("image", format!("`{image}` is not auto, drawing or part photo")));
        }
        let (drawing, from_pdf) = if scan::is_image(&bytes) {
            // A photo of a part on the marker sheet, if the sheet's squares are in it; else a
            // drawing.
            let spacing = options.get("marker_spacing").and_then(Value::as_f64).filter(|s| *s > 0.0);
            let photo = if image == "drawing" { None } else { photo::read(&bytes, thickness_mm.unwrap_or(0.0), spacing).map_err(|e| invalid("file", e))? };
            if let Some((d, info)) = photo {
                from_photo = Some(info);
                (d, None)
            } else if image == "part photo" {
                return Err(invalid("file", "the marker sheet's four black squares were not found: print docs/marker-sheet-a4.pdf at 100%, lay the part on it and photograph it with all four squares in view"));
            } else {
                // "auto" (or nothing): the numbers printed on the scan say the scale, else 1:1.
                let (d, info) = scan::read(&bytes, scale, dpi).map_err(|e| invalid("file", e))?;
                from_scan = Some(info);
                (d, None)
            }
        } else if pdf::is_pdf(&bytes) {
            let page = options.get("page").and_then(Value::as_u64).map(|n| n as usize);
            let (d, info) = pdf::read(&bytes, page).map_err(|e| invalid("page", e))?;
            (d, Some(info))
        } else {
            let d = dxf::read(&bytes).map_err(|e| invalid("file", e))?;
            (d, None)
        };
        let mut drawing = drawing;
        // Units chosen in the form: a DXF's own say-so, or its lack of one, is overridden. PDFs
        // and scans are measured on the paper, so their units are not a choice.
        let units = match options.get("units").and_then(Value::as_str).unwrap_or("auto") {
            "auto" => None,
            "mm" => Some(dxf::Units::Millimetres),
            "cm" => Some(dxf::Units::Centimetres),
            "m" => Some(dxf::Units::Metres),
            "in" => Some(dxf::Units::Inches),
            "ft" => Some(dxf::Units::Feet),
            other => return Err(invalid("units", format!("`{other}` is not auto, mm, cm, m, in or ft"))),
        };
        let is_dxf = from_scan.is_none() && from_pdf.is_none() && from_photo.is_none();
        let mut chosen_units = None;
        if let Some(u) = units {
            if is_dxf {
                chosen_units = Some(drawing.units);
                drawing.units = u;
            }
        }
        // A DXF drawn at a scale: read at full size. Its dimensions say the scale (or the form
        // does); where they only mostly agree, the drawing is not to scale, and those that
        // disagree are set aside so they cannot pull the sketch out of shape.
        let drawn = if is_dxf { read_at_scale(&mut drawing, scale) } else { None };
        let mut layout = views::find(&drawing, setting);
        // A gear drawn as circles with a note of its teeth: its teeth drawn in. (The views stay
        // as found from the tip circle, so the gear's size lines up with its other views.)
        let gear = gear::teeth(&mut drawing, &mut layout);
        // A scan's sizes, rounded to the step the drawing is dimensioned in, and its views found
        // again from them.
        if from_scan.is_some() || from_photo.is_some() {
            let step = scan::step(options.get("round").and_then(Value::as_f64).unwrap_or(0.5), drawing.precision);
            if step > 0.0 {
                scan::round_views(&mut drawing, &layout, step);
                layout = views::find(&drawing, setting);
            }
            if let Some(info) = from_scan.as_mut() {
                info.rounded = step;
            }
            if let Some(info) = from_photo.as_mut() {
                info.rounded = step;
            }
        }
        // Half sections: the cut half's inside edges made hidden lines on both sides.
        let sections = sections::half_sections(&mut drawing, &layout);
        if !sections.is_empty() {
            layout = views::find(&drawing, setting);
        }
        // Which view is which, as the form says, by the numbers the import report shows.
        let roles = options.get("views").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if !roles.is_empty() {
            layout.assign(&roles).map_err(|e| invalid("views", e))?;
        }
        let scale = drawing.units.to_mm().unwrap_or(1.0);
        // A drawing of one view: a plate as thick as the form or a note on the drawing says.
        let thickness = thickness_mm.map(|t| t / scale);
        layout.set_thickness(&drawing, thickness);
        let stem = file.name.rsplit_once('.').map_or(file.name.as_str(), |(s, _)| s);

        // Build the solid with its holes and pockets and check it opens and makes one body. If
        // the cuts break it, try without them; if the views make no solid, hand over the
        // sketches alone, so the user still gets the views to work from.
        let found = features::find(&drawing, &layout);
        let mut built = design::build(stem, &drawing, &layout, scale, true, &found.cuts);
        let mut problem = None;
        let mut cut_problem = None;
        if built.solid {
            let expected = layout.part_size().map(|v| v.map(|v| v * scale));
            // Dimensions that together pull a sketch past solving (one placed on the wrong
            // points, a number misread): the part built without them, then put back half by
            // half while it still builds, those that break it left out and said so.
            if check(&built.design, expected).is_err() {
                if let Some(dropped) = without_conflicts(&mut built.design, |d| check(d, expected).is_ok()) {
                    for name in dropped {
                        if let Some(&(i, _)) = built.params.iter().find(|(_, p)| *p == name) {
                            built.placed.retain(|&k| k != i);
                            built.unplaced.push((i, "with the other dimensions, the sketch could not be solved (it is placed on the wrong points, or disagrees with them)"));
                        }
                    }
                }
            }
            if let Err(why) = check(&built.design, expected) {
                if built.cuts > 0 {
                    let plain = design::build(stem, &drawing, &layout, scale, true, &[]);
                    if check(&plain.design, expected).is_ok() {
                        cut_problem = Some(why);
                        built = plain;
                    } else {
                        problem = Some(why);
                    }
                } else {
                    problem = Some(why);
                }
                if problem.is_some() {
                    built = design::build(stem, &drawing, &layout, scale, false, &[]);
                }
            }
        }

        // Rounded corners as fillets: the part built with its corners sharp, then each filleted.
        // Kept only when it builds and comes out the same size as with the corners drawn round
        // (a fillet that takes the wrong edge, or none, changes it).
        if built.solid && problem.is_none() && cut_problem.is_none() {
            let (sharp, sharp_layout, corners) = fillets::sharpen(&drawing, &layout, &found.cuts, scale);
            if !corners.is_empty() {
                let expected = layout.part_size().map(|v| v.map(|v| v * scale));
                let mut trial = design::build(stem, &sharp, &sharp_layout, scale, true, &found.cuts);
                let sharp_volume = check(&trial.design, expected);
                // Sheet metal: rounded while unfolded, where every corner of the blank is where
                // the drawing has it, then folded back up (a flange's corners move as it folds).
                let unfolded = trial.folds > 0 && sheet_step(&mut trial.design, false);
                if trial.cuts == built.cuts && sharp_volume.is_ok() {
                    if let Ok(listing) = list_edges(&trial.design) {
                        let edges = fillets::edges(&listing);
                        let biggest = layout.part_size().iter().flatten().fold(0.0f64, |a, b| a.max(*b));
                        let tol = ((biggest * 1e-3).max(3.0 * drawing.precision) + 1e-6) * scale;
                        let step = if drawing.precision > 0.0 { 0.5 } else { 1e-3 };
                        let driven = trial.radii.clone();
                        let mut made = fillets::add(&mut trial.design, &corners, &edges, &driven, scale, tol, |r| ((r / step).round() * step).max(step));
                        if unfolded {
                            sheet_step(&mut trial.design, true);
                        }
                        // A round the app cannot make along all of its corner (a face beside
                        // one piece of the edge leaves too little room) is kept along the
                        // pieces it can: each piece left out in turn while the round fails.
                        let mut partly: Vec<String> = Vec::new();
                        if let Ok(failing) = failing_features(&trial.design) {
                            for name in failing.iter().filter(|n| made.iter().any(|m| &m.name == *n)) {
                                if trim_fillet(&mut trial.design, name) {
                                    partly.push(name.clone());
                                }
                            }
                        }
                        // Those the app cannot make at all are left out, the corner sharp.
                        if let Ok(failing) = failing_features(&trial.design) {
                            if made.iter().any(|m| failing.contains(&m.name)) {
                                if let Some(list) = trial.design["features"].as_array_mut() {
                                    list.retain(|f| f["name"].as_str().is_none_or(|n| !failing.iter().any(|x| x == n)));
                                }
                                made.retain(|m| !failing.contains(&m.name));
                            }
                        }
                        if !made.is_empty() {
                            if let (Ok(after), Ok(before)) = (check(&trial.design, expected), check(&built.design, expected)) {
                                // A turned part's round end edge, drawn chamfered or round in a
                                // side view: the drawn corner, cut straight through, takes off
                                // less than the ring it really is. There, the size to match is
                                // the sharp part's less the rings.
                                let rings: f64 = made.iter().filter_map(|m| m.ring.map(|r| fillets::ring_volume(m.chamfer, m.size, r))).sum();
                                let turned = rings > 0.0 && sharp_volume.as_ref().is_ok_and(|&v| (after - (v - rings)).abs() <= 0.005 * before);
                                // Corners a note rounds, drawn sharp (a plate's, so its edges run
                                // through its thickness, up Z): each fillet takes off (or, in an
                                // inside corner, adds) at most its corner's sliver that deep.
                                let noted: f64 = made
                                    .iter()
                                    .filter(|m| m.noted)
                                    .map(|m| if m.chamfer { 0.5 } else { 1.0 - std::f64::consts::FRAC_PI_4 } * m.size * m.size * expected[2].unwrap_or(0.0))
                                    .sum();
                                let by_note = noted > 0.0 && (after - before).abs() <= noted + 0.005 * before;
                                if (after - before).abs() <= 0.005 * before || turned || by_note {
                                    trial.fillets = made.iter().map(|m| (m.chamfer, m.size, partly.contains(&m.name))).collect();
                                    trial.placed.extend(made.iter().filter_map(|m| m.dim));
                                    built = trial;
                                }
                            }
                        }
                    }
                }
            }
        }

        // Threads holes' notes give, marked on the holes (cosmetic threads: the holes stay at
        // their drawn size); one the app cannot mark (a size that does not fit the hole drawn)
        // is left out and said.
        if built.solid && problem.is_none() && cut_problem.is_none() && !built.threads.is_empty() {
            mark_threads(&mut built);
        }

        // A radius on a sharp corner is placed when the corner was filleted.
        for i in std::mem::take(&mut built.corners) {
            if !built.placed.contains(&i) {
                built.unplaced.push((i, "it rounds a corner too small to trace, which could not be filleted"));
            }
        }
        let text = built.design.to_string();
        for chunk in text.as_bytes().chunks(CHUNK) {
            host_design::write(chunk)?;
        }
        let report = report::report(&drawing);
        let mut reply = report.loss_report(&file.name, &drawing, &layout, &built, &found, problem.as_deref(), cut_problem.as_deref());
        if let Some(info) = from_pdf {
            report::pdf_items(&mut reply, &file.name, &info);
        }
        if let Some(info) = from_scan {
            report::scan_items(&mut reply, &file.name, &info);
        }
        if let Some(info) = &from_photo {
            report::photo_items(&mut reply, &file.name, info);
        }
        if let Some((found, given)) = &drawn {
            report::dxf_scale_items(&mut reply, &file.name, found, *given);
        }
        report::section_items(&mut reply, &layout, &sections);
        if let Some(g) = &gear {
            report::gear_items(&mut reply, &file.name, g, scale_mm(&drawing));
        }
        report::choice_items(&mut reply, &file.name, &drawing, units.filter(|_| !is_dxf), chosen_units);
        Ok(reply.to_string())
    }
}

/// "1:2" is 2 (the part twice the size drawn), "2:1" is 0.5, "1" is 1.
/// A DXF drawn at a scale, read at full size: at the scale the form gives, else the one its
/// dimensions say. Where they only mostly agree, the drawing is not to scale, and those that
/// disagree are set aside (measured from the drawing, not typed) so they cannot pull the sketch
/// out of shape. What was found, and whether the form gave it, for the report.
fn read_at_scale(drawing: &mut dxf::Drawing, given: Option<f64>) -> Option<(dxf::DrawnScale, bool)> {
    let found = match given {
        Some(g) => dxf::DrawnScale::Exact(g),
        None => dxf::drawn_scale(drawing),
    };
    match &found {
        dxf::DrawnScale::Exact(k) => dxf::rescale(drawing, *k),
        dxf::DrawnScale::Rough(k, off) => {
            dxf::rescale(drawing, *k);
            for &i in off {
                let measured = dxf::measured_length(&drawing.entities[i]);
                if let dxf::Shape::Dimension { text, value, .. } = &mut drawing.entities[i].shape {
                    *text = None;
                    *value = measured;
                }
            }
        }
        dxf::DrawnScale::Full => return None,
    }
    Some((found, given.is_some()))
}

fn parse_scale(text: &str) -> Option<f64> {
    let mut parts = text.split([':', '/']).map(|p| p.trim().parse::<f64>().ok());
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(a), Some(b)) if a > 0.0 && b > 0.0 => Some(b / a),
        (Some(a), None) if a > 0.0 => Some(a),
        _ => None,
    }
}

fn read_all(size: u64) -> Result<Vec<u8>, PluginError> {
    // The path "" is the file being imported.
    let mut bytes = Vec::with_capacity(size as usize);
    while (bytes.len() as u64) < size {
        let chunk = source::read("", bytes.len() as u64, CHUNK as u32)?;
        if chunk.is_empty() {
            break;
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Opens the design in a private session and measures it: it must open and make one body.
/// The edges of the solid `design` makes, as SolidCraft lists them.
fn list_edges(design: &Value) -> Result<Value, String> {
    let text = design.to_string();
    for chunk in text.as_bytes().chunks(CHUNK) {
        evaluate::stage(chunk).map_err(|e| format!("{e:?}"))?;
    }
    let reply = evaluate::run("model.edges", r#"{"body":"Body1"}"#).map_err(|e| format!("{e:?}"));
    evaluate::reset();
    serde_json::from_str(&reply?).map_err(|e| e.to_string())
}

/// Adds to a sheet metal design an unfold of all its bends, or (`refold`) the refold after it.
fn sheet_step(design: &mut Value, refold: bool) -> bool {
    let id = design["next_id"].as_u64().unwrap_or(1);
    let Some(list) = design["features"].as_array_mut() else { return false };
    let feature = if refold {
        serde_json::json!({"type": "sheet_unfold", "id": id, "name": "Fold back up", "refold": true, "suppressed": false})
    } else {
        serde_json::json!({"type": "sheet_unfold", "id": id, "name": "Unfold", "suppressed": false})
    };
    list.push(feature);
    design["next_id"] = serde_json::json!(id + 1);
    true
}

/// Builds `design` in SolidCraft: its volume (mm³) when it makes one solid about the size the
/// views say, or why not.
fn check(design: &Value, expected: [Option<f64>; 3]) -> Result<f64, String> {
    let text = design.to_string();
    for chunk in text.as_bytes().chunks(CHUNK) {
        evaluate::stage(chunk).map_err(|e| format!("{e:?}"))?;
    }
    let reply = evaluate::run("inspect.measure", "{}").map_err(|e| format!("{e:?}"));
    evaluate::reset();
    let reply: Value = serde_json::from_str(&reply?).map_err(|e| e.to_string())?;
    if let Some(error) = reply.get("error").and_then(Value::as_str) {
        return Err(error.to_string());
    }
    match reply.get("body_count").and_then(Value::as_u64) {
        Some(1) => {}
        Some(0) | None => return Err("the views have no solid in common".into()),
        Some(n) => return Err(format!("the views make {n} separate bodies")),
    }
    let bbox = &reply["bodies"][0]["bbox"];
    let corner = |k: &str| -> Option<[f64; 3]> {
        let v = bbox[k].as_array()?;
        Some([v.first()?.as_f64()?, v.get(1)?.as_f64()?, v.get(2)?.as_f64()?])
    };
    if let (Some(lo), Some(hi)) = (corner("min"), corner("max")) {
        if let Some(why) = too_small([hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]], expected) {
            return Err(why);
        }
    }
    Ok(reply["bodies"][0]["volume_mm3"].as_f64().or_else(|| reply["total"]["volume_mm3"].as_f64()).unwrap_or(0.0))
}

/// When `design` builds without its dimension constraints: they are put back, half by half
/// (a half that breaks it split again), each kept while the part still builds. The parameters
/// of those left out (their constraints removed, the parameters kept, as expressions elsewhere
/// may use them); none if it does not build even so, or has no dimensions to leave out. The
/// trials build the views alone (their sketches and the extrudes between them, no cuts), as it
/// is whether the sketches solve that is tried; the whole design is checked by the caller.
fn without_conflicts(design: &mut Value, builds: impl Fn(&Value) -> bool) -> Option<Vec<String>> {
    let features = design["features"].as_array()?;
    // (feature, constraint) of each dimension constraint, in order.
    let dims: Vec<(usize, Value)> = features
        .iter()
        .enumerate()
        .flat_map(|(f, feature)| feature["sketch"]["constraints"].as_array().into_iter().flatten().filter(|c| c.get("param").is_some()).map(move |c| (f, c.clone())))
        .collect();
    if dims.is_empty() {
        return None;
    }
    let strip = |d: &mut Value| {
        // (Only sketch features hold constraints: an extrude's "sketch" is its sketch's number.)
        for feature in d["features"].as_array_mut().into_iter().flatten() {
            if let Some(list) = feature.get_mut("sketch").and_then(|s| s.get_mut("constraints")).and_then(Value::as_array_mut) {
                list.retain(|c| c.get("param").is_none());
            }
        }
    };
    // The views alone: sketches, and the extrudes of views (not cuts).
    let mut views = design.clone();
    if let Some(list) = views["features"].as_array_mut() {
        list.retain(|f| f["type"] == "sketch" || f["name"].as_str().is_some_and(|n| n.contains(" view ")));
    }
    strip(&mut views);
    if !builds(&views) {
        return None;
    }
    // Puts the dimensions `set` (by their place in `dims`) back on their sketches, found by id.
    let ids: Vec<Value> = dims.iter().map(|(f, _)| design["features"][*f]["id"].clone()).collect();
    let with = |d: &mut Value, set: &[usize]| {
        for &k in set {
            let at = d["features"].as_array().and_then(|l| l.iter().position(|x| x["id"] == ids[k]));
            if let Some(list) = at.and_then(|f| d["features"][f]["sketch"]["constraints"].as_array_mut()) {
                list.push(dims[k].1.clone());
            }
        }
    };
    let mut kept: Vec<usize> = Vec::new();
    let mut dropped: Vec<usize> = Vec::new();
    // Half by half: a set that builds is kept whole; one that does not is split.
    let mut todo: Vec<Vec<usize>> = vec![(0..dims.len()).collect()];
    while let Some(set) = todo.pop() {
        let mut trial = views.clone();
        with(&mut trial, &kept.iter().chain(&set).copied().collect::<Vec<_>>());
        if builds(&trial) {
            kept.extend(set);
        } else if set.len() == 1 {
            dropped.extend(set);
        } else {
            let (a, b) = set.split_at(set.len() / 2);
            todo.push(b.to_vec());
            todo.push(a.to_vec());
        }
    }
    let mut out = design.clone();
    strip(&mut out);
    kept.sort();
    with(&mut out, &kept);
    *design = out;
    dropped.sort();
    Some(dropped.into_iter().filter_map(|k| dims[k].1["param"].as_str().map(str::to_string)).collect())
}

/// The names of the design's features the app could not make.
/// Keeps the failing fillet or chamfer `name` along the pieces of its edge it can be made on:
/// each piece tried alone, then those that build alone tried together. True when it then builds,
/// on fewer pieces than before; otherwise the feature is left as it was.
fn trim_fillet(design: &mut Value, name: &str) -> bool {
    let Some(i) = design["features"].as_array().and_then(|l| l.iter().position(|f| f["name"] == name)) else { return false };
    let original = design["features"][i].clone();
    let count = original["edges"].as_array().map_or(0, Vec::len);
    if count < 2 || original["edge_names"].as_array().map_or(0, Vec::len) != count {
        return false;
    }
    // What failed before, but for this round: a piece that makes another feature fail is no good.
    let before: Vec<String> = failing_features(design).unwrap_or_default().into_iter().filter(|n| n != name).collect();
    let set = |design: &mut Value, pieces: &[usize]| -> Option<bool> {
        let f = &mut design["features"][i];
        f["edges"] = Value::Array(pieces.iter().map(|&k| original["edges"][k].clone()).collect());
        f["edge_names"] = Value::Array(pieces.iter().map(|&k| original["edge_names"][k].clone()).collect());
        failing_features(design).ok().map(|failing| failing.iter().all(|n| before.contains(n)))
    };
    let mut good = Vec::new();
    for k in 0..count {
        match set(design, &[k]) {
            Some(true) => good.push(k),
            Some(false) => {}
            None => break,
        }
    }
    let ok = !good.is_empty() && good.len() < count && set(design, &good) == Some(true);
    if !ok {
        design["features"][i] = original;
    }
    ok
}

/// Adds a cosmetic Thread feature for each of `built.threads`, keeps those the app makes, and
/// notes in `built.threads_marked` which were marked and which not (with the app's reason).
fn mark_threads(built: &mut design::Built) {
    // Sheet metal's threads: marked while it is unfolded, where every hole is where the drawing
    // has it, then folded back up.
    let unfolded = built.folds > 0 && sheet_step(&mut built.design, false);
    let mut next = built.design["next_id"].as_u64().unwrap_or(10_000);
    let mut names: Vec<(String, String)> = Vec::new();
    for (k, (thread, at)) in built.threads.iter().enumerate() {
        let name = format!("Thread {}", k + 1);
        let mut f = json!({"continuous_flanks": true, "face": at, "id": next, "name": name, "suppressed": false, "type": "thread"});
        if let Some(d) = callouts::designation(thread) {
            f["designation"] = json!(d);
        }
        if let Some(list) = built.design["features"].as_array_mut() {
            list.push(f);
        }
        names.push((name, thread.clone()));
        next += 1;
    }
    built.design["next_id"] = json!(next);
    if unfolded {
        sheet_step(&mut built.design, true);
    }
    let failing = failing_features(&built.design).map_err(|e| format!("it could not be checked ({e})"));
    let mut why: Vec<(String, String)> = Vec::new();
    if let Ok(failing) = &failing {
        if !failing.is_empty() {
            why = thread_errors(&built.design, failing);
        }
    }
    if let Some(list) = built.design["features"].as_array_mut() {
        list.retain(|f| {
            let n = f["name"].as_str().unwrap_or("");
            !names.iter().any(|(m, _)| m == n) || failing.as_ref().is_ok_and(|bad| !bad.iter().any(|b| b == n))
        });
    }
    built.threads_marked = names
        .into_iter()
        .map(|(name, thread)| {
            let reason = match &failing {
                Err(e) => Some(e.clone()),
                Ok(bad) if bad.contains(&name) => Some(why.iter().find(|(n, _)| *n == name).map(|(_, w)| w.clone()).unwrap_or_else(|| "the app could not mark it".into())),
                Ok(_) => None,
            };
            (thread, reason)
        })
        .collect();
}

/// The app's reasons the features `failing` failed, by name.
fn thread_errors(design: &Value, failing: &[String]) -> Vec<(String, String)> {
    let text = design.to_string();
    for chunk in text.as_bytes().chunks(CHUNK) {
        if evaluate::stage(chunk).is_err() {
            return Vec::new();
        }
    }
    let reply = evaluate::run("document.inspect", "{}");
    evaluate::reset();
    let Ok(reply) = reply else { return Vec::new() };
    let Ok(reply) = serde_json::from_str::<Value>(&reply) else { return Vec::new() };
    reply["timeline"]
        .as_array()
        .map(|t| t.iter().filter_map(|f| Some((f["name"].as_str()?.to_string(), f["error"].as_str()?.to_string()))).filter(|(n, _)| failing.contains(n)).collect())
        .unwrap_or_default()
}

/// Millimetres per drawing unit.
fn scale_mm(drawing: &dxf::Drawing) -> f64 {
    drawing.units.to_mm().unwrap_or(1.0)
}

fn failing_features(design: &Value) -> Result<Vec<String>, String> {
    let text = design.to_string();
    for chunk in text.as_bytes().chunks(CHUNK) {
        evaluate::stage(chunk).map_err(|e| format!("{e:?}"))?;
    }
    let reply = evaluate::run("document.inspect", "{}").map_err(|e| format!("{e:?}"));
    evaluate::reset();
    let reply: Value = serde_json::from_str(&reply?).map_err(|e| e.to_string())?;
    let timeline = reply["timeline"].as_array().ok_or("no timeline")?;
    Ok(timeline.iter().filter(|f| !f["error"].is_null()).filter_map(|f| f["name"].as_str().map(str::to_string)).collect())
}

/// Whether a solid `got` (its box's sizes, mm) is far smaller than the views say the part is
/// (`expected`, mm): under half the size along any of them, sizes compared largest to largest.
/// Views of a part the importer cannot build (sections it does not read, shapes no view's
/// outline extruded makes) can intersect in a sliver; that is not the part.
fn too_small(got: [f64; 3], expected: [Option<f64>; 3]) -> Option<String> {
    let mut e: Vec<f64> = expected.iter().flatten().copied().collect();
    if e.len() < 3 {
        return None;
    }
    let mut g = got.to_vec();
    g.sort_by(f64::total_cmp);
    e.sort_by(f64::total_cmp);
    let r = |v: f64| (v * 10.0).round() / 10.0;
    g.iter().zip(&e).any(|(g, e)| *g < 0.5 * e).then(|| {
        format!("the views' solid in common is far smaller than the part they show ({} x {} x {} mm, not about {} x {} x {})", r(g[2]), r(g[1]), r(g[0]), r(e[2]), r(e[1]), r(e[0]))
    })
}

pub(crate) fn invalid(field: &str, reason: impl ToString) -> PluginError {
    PluginError::InvalidInput(FieldFailure { field: field.into(), reason: reason.to_string() })
}

export!(Importer);


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimensions_that_break_a_sketch_are_left_out() {
        use serde_json::json;
        // A sketch with sixteen dimensions, d11 making it unsolvable with the others (as the app
        // would say); an extrude naming its sketch by number, and a cut.
        let dim = |n: u32| json!({"id": format!("k{n}"), "type": "distance_x", "p": 1, "q": 2, "param": format!("d{n}"), "value": 10.0});
        let mut design = json!({"features": [
            {"id": 1, "type": "sketch", "name": "Front view", "sketch": {"constraints": std::iter::once(json!({"id": "k0", "type": "vertical", "l": 0})).chain((1..=16).map(dim)).collect::<Vec<_>>()}},
            {"id": 2, "type": "extrude", "name": "Front view extrude", "sketch": 1},
            {"id": 3, "type": "extrude", "name": "Hole 1", "sketch": 1},
        ]});
        let tried = std::cell::Cell::new(0);
        let builds = |d: &Value| {
            tried.set(tried.get() + 1);
            // The trials are of the views alone: no cut.
            assert!(d["features"].as_array().unwrap().iter().all(|f| f["name"] != "Hole 1"));
            let has = |p: &str| d["features"][0]["sketch"]["constraints"].as_array().unwrap().iter().any(|c| c["param"] == p);
            !has("d11")
        };
        let dropped = without_conflicts(&mut design, builds).unwrap();
        assert_eq!(dropped, vec!["d11"]);
        let kept: Vec<&str> = design["features"][0]["sketch"]["constraints"].as_array().unwrap().iter().filter_map(|c| c["param"].as_str()).collect();
        assert_eq!(kept, (1..=16).filter(|&n| n != 11).map(|n| format!("d{n}")).collect::<Vec<_>>());
        // The rest kept: the cut, the extrude's sketch number, the constraint with no parameter.
        assert_eq!(design["features"][2]["name"], "Hole 1");
        assert_eq!(design["features"][1]["sketch"], 1);
        assert_eq!(design["features"][0]["sketch"]["constraints"][0]["id"], "k0");
        // Half by half: far fewer trials than one for each dimension.
        assert!(tried.get() <= 10, "{}", tried.get());
        // Nothing to leave out, or not building even without them: none.
        let mut plain = json!({"features": [{"id": 1, "type": "sketch", "name": "Front view", "sketch": {"constraints": []}}]});
        assert!(without_conflicts(&mut plain, |_| true).is_none());
        let mut broken = design.clone();
        assert!(without_conflicts(&mut broken, |_| false).is_none());
    }

    #[test]
    fn a_sliver_is_not_the_part() {
        let part = [Some(150.0), Some(88.0), Some(120.0)];
        assert!(too_small([1.0, 12.0, 18.0], part).is_some());
        // Turned (the box's sizes in another order) and a little short: the part.
        assert!(too_small([120.0, 150.0, 80.0], part).is_none());
        // Two views only: nothing to compare.
        assert!(too_small([1.0, 1.0, 1.0], [Some(10.0), None, Some(10.0)]).is_none());
    }
}

/// For developers: prints the import report for every test drawing, and writes each design to
/// target/designs/ so `solidcraft-cli eval` can measure it.
/// Run with `cargo test print_reports -- --ignored --nocapture`.
#[cfg(test)]
mod print_reports {
    use super::*;

    #[test]
    #[ignore]
    fn print_reports() {
        let root = env!("CARGO_MANIFEST_DIR");
        let out = format!("{root}/target/designs");
        std::fs::create_dir_all(&out).unwrap();
        // DRAWING=/path/to/file reports on that one file alone (read as a scan or photo by the
        // folder it is in, else by its contents).
        let only = std::env::var("DRAWING").ok();
        let dirs: Vec<String> = match &only {
            Some(path) => vec![std::path::Path::new(path).parent().unwrap().to_string_lossy().into_owned()],
            None => ["tests/drawings", "tests/drawings/real", "tests/drawings/pdf", "tests/drawings/scan", "tests/drawings/photo"].iter().map(|d| format!("{root}/{d}")).collect(),
        };
        for full_dir in &dirs {
            let dir = full_dir.as_str();
            let mut names: Vec<String> = std::fs::read_dir(dir)
                .unwrap()
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter(|n| [".dxf", ".dwg", ".pdf", ".png", ".jpg"].iter().any(|x| n.ends_with(x)))
                .filter(|n| only.as_ref().is_none_or(|p| p.ends_with(&format!("/{n}"))))
                .collect();
            names.sort();
            for name in names {
                let bytes = std::fs::read(format!("{dir}/{name}")).unwrap();
                let mut from_scan = None;
                let mut from_photo = None;
                // Thicknesses the import form would give, where the drawing does not say (a scan's
                // text is not read).
                let given = match name.as_str() {
                    n if n.starts_with("field-sketch") => Some(10.0),
                    "gasket-plate.png" | "photo-plate.jpg" => Some(6.0),
                    "photo-bracket.jpg" | "photo-shrunk.jpg" => Some(5.0),
                    "real-sanding-disc.jpg" => Some(1.0),
                    "real-coins.jpg" => Some(1.85),
                    n if n.starts_with("corner-plate") => Some(10.0),
                    _ => None,
                };
                let photo = if dir.ends_with("photo") { photo::read(&bytes, given.unwrap_or(0.0), None).unwrap() } else { None };
                let (drawing, from_pdf) = if let Some((d, info)) = photo {
                    from_photo = Some(info);
                    (d, None)
                } else if scan::is_image(&bytes) {
                    // As the cases give it (tests/<name>.json); else worked out, as the plugin's
                    // "auto" does.
                    let scale = if name.contains("block-with-pocket") || name.contains("textbook") { Some(2.0) } else if name.contains("corner-plate-web") { Some(2.9) } else if name.contains("link-web") { Some(1.25) } else { None };
                    let (d, info) = scan::read(&bytes, scale, None).unwrap();
                    from_scan = Some(info);
                    (d, None)
                } else if pdf::is_pdf(&bytes) {
                    let (d, info) = pdf::read(&bytes, None).unwrap();
                    (d, Some(info))
                } else {
                    (dxf::read(&bytes).unwrap(), None)
                };
                let mut drawing = drawing;
                let is_dxf = from_scan.is_none() && from_pdf.is_none() && from_photo.is_none();
                let drawn = if is_dxf { read_at_scale(&mut drawing, None) } else { None };
                let mut layout = views::find(&drawing, None);
                let _gear = gear::teeth(&mut drawing, &mut layout);
                if from_scan.is_some() || from_photo.is_some() {
                    let step = scan::step(0.5, drawing.precision);
                    scan::round_views(&mut drawing, &layout, step);
                    layout = views::find(&drawing, None);
                }
                let sections = sections::half_sections(&mut drawing, &layout);
                if !sections.is_empty() {
                    layout = views::find(&drawing, None);
                }
                layout.set_thickness(&drawing, given);
                let found = features::find(&drawing, &layout);
                let scale = drawing.units.to_mm().unwrap_or(1.0);
                let stem = name.split('.').next().unwrap();
                let stem = &if dir.ends_with("pdf") { format!("pdf-{stem}") } else if dir.ends_with("scan") { format!("scan-{stem}") } else { stem.to_string() };
                let built = design::build(stem, &drawing, &layout, scale, true, &found.cuts);
                std::fs::write(format!("{out}/{stem}.json"), built.design.to_string()).unwrap();
                let mut r = report::report(&drawing).loss_report(&name, &drawing, &layout, &built, &found, None, None);
                if let Some(info) = from_pdf {
                    report::pdf_items(&mut r, &name, &info);
                }
                if let Some(info) = from_scan {
                    report::scan_items(&mut r, &name, &info);
                }
                if let Some(info) = &from_photo {
                    report::photo_items(&mut r, &name, info);
                }
                if let Some((found, given)) = &drawn {
                    report::dxf_scale_items(&mut r, &name, found, *given);
                }
                report::section_items(&mut r, &layout, &sections);
                println!("=== {}/{name}\n{}", dir.strip_prefix(&format!("{root}/")).unwrap_or(dir), r["summary"].as_str().unwrap());
                for item in r["items"].as_array().unwrap() {
                    let s = |k: &str| item[k].as_str().unwrap_or("").to_string();
                    println!("  [{}] {}: {} - {}", s("severity"), s("title"), s("subject"), s("message"));
                }
            }
        }
    }
}

