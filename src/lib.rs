//! Model from Views: builds a part from the views on a drawing.
//!
//! This version reads a DXF drawing, finds its views and reports what it found. The next steps
//! build the part from the views and add the drawing's dimensions; see README.md.
//!
//! SolidCraft calls `execute` with an entry's name, from plugin.json, and the values of its form
//! as JSON. Each entry is one arm of the `match`.

wit_bindgen::generate!({ path: "wit", world: "command-with-folders" });

mod dxf;
mod geom;
mod report;
mod views;

use craft::plugin::folders;
use craft::plugin::log::{self, Level};
use craft::plugin::types::{FieldFailure, PluginError};
use exports::craft::plugin::entry::Guest;
use serde_json::Value;

/// The largest drawing read, so one run stays well inside its memory budget.
const MAX_BYTES: u64 = 16 << 20;
/// How much one host call reads; the host allows up to 1 MiB.
const CHUNK: u32 = 1 << 20;

struct Plugin;

impl Guest for Plugin {
    fn execute(entry: String, params: String) -> Result<String, PluginError> {
        let params: Value = serde_json::from_str(&params).map_err(|e| invalid("params", e))?;
        match entry.as_str() {
            "read-drawing" => read_drawing(&params),
            _ => Err(invalid("entry", format!("no entry `{entry}`"))),
        }
    }
}

fn read_drawing(params: &Value) -> Result<String, PluginError> {
    let folder = text(params, "folder");
    if folder.is_empty() {
        return Err(invalid("folder", "choose the folder the drawing is in"));
    }
    let name = text(params, "file");
    if name.is_empty() {
        return Err(invalid("file", "type the drawing's file name, such as bracket.dxf"));
    }
    if !name.to_ascii_lowercase().ends_with(".dxf") {
        return Err(PluginError::Unsupported(format!(
            "{name} is not a DXF file. This version reads DXF drawings only; PDFs, scans and photos come later."
        )));
    }

    // The grant is the form field's key. `resolve` also finds the file when its name's case
    // differs, as it often does on Windows.
    let Some(path) = folders::resolve("folder", &name)? else {
        return Err(invalid("file", format!("there is no {name} in that folder")));
    };
    let Some(size) = folders::size("folder", &path)? else {
        return Err(invalid("file", format!("{name} is not a file")));
    };
    if size > MAX_BYTES {
        return Err(PluginError::Unsupported(format!(
            "{name} is {} MB; this version reads drawings up to {} MB",
            size >> 20,
            MAX_BYTES >> 20
        )));
    }
    let mut bytes = Vec::with_capacity(size as usize);
    while (bytes.len() as u64) < size {
        let chunk = folders::read("folder", &path, bytes.len() as u64, CHUNK)?;
        if chunk.is_empty() {
            break;
        }
        bytes.extend_from_slice(&chunk);
    }

    let setting = match text(params, "projection").as_str() {
        "" | "auto" => None,
        "first-angle" => Some(views::Projection::First),
        "third-angle" => Some(views::Projection::Third),
        other => return Err(invalid("projection", format!("`{other}` is not auto, first-angle or third-angle"))),
    };

    let drawing = dxf::read(&bytes).map_err(|e| invalid("file", format!("{name}: {e}")))?;
    let layout = views::find(&drawing, setting);
    let report = report::report(&drawing);
    let reply = report.to_json(&path, &layout, &drawing);
    for line in reply["summary"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        log::log(Level::Info, line);
    }
    Ok(reply.to_string())
}

/// A text field's value, trimmed, or empty when it is left out.
fn text(params: &Value, field: &str) -> String {
    params.get(field).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

fn invalid(field: &str, reason: impl ToString) -> PluginError {
    PluginError::InvalidInput(FieldFailure { field: field.into(), reason: reason.to_string() })
}

export!(Plugin);
