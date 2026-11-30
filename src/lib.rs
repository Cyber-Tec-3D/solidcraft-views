//! The plugin's code. SolidCraft calls `execute` with an entry's name, from plugin.json, and the
//! values of its form as JSON. Each entry is one arm of the `match`.

wit_bindgen::generate!({ path: "wit", world: "command-plugin" });

use craft::plugin::commands;
use craft::plugin::types::{FieldFailure, PluginError};
use exports::craft::plugin::entry::Guest;
use serde_json::{Value, json};

struct Plugin;

impl Guest for Plugin {
    fn execute(entry: String, params: String) -> Result<String, PluginError> {
        let params: Value = serde_json::from_str(&params).map_err(|e| invalid("params", e))?;
        match entry.as_str() {
            "block" => {
                let length = number(&params, "length", 40.0)?;
                let width = number(&params, "width", 20.0)?;
                let height = number(&params, "height", 10.0)?;
                // Runs a SolidCraft command, as `solidcraft-cli exec solid.box` would. Every command
                // a plugin runs must be listed in plugin.json under `runtime.commands`.
                let args = json!({"length": length, "width": width, "height": height});
                commands::run("solid.box", &args.to_string())?;
                Ok(json!({"block": [length, width, height]}).to_string())
            }
            _ => Err(invalid("entry", format!("no entry `{entry}`"))),
        }
    }
}

/// A positive number from the form, or its default when the field is left out.
fn number(params: &Value, field: &str, default: f64) -> Result<f64, PluginError> {
    match params.get(field) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => match value.as_f64() {
            Some(n) if n.is_finite() && n > 0.0 => Ok(n),
            _ => Err(invalid(field, "must be a number above 0")),
        },
    }
}

fn invalid(field: &str, reason: impl ToString) -> PluginError {
    PluginError::InvalidInput(FieldFailure { field: field.into(), reason: reason.to_string() })
}

export!(Plugin);
