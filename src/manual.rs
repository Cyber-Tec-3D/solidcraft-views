//! Image to sketch over: a scanned or photographed drawing opened as a canvas image at the part's
//! full size, for the user to sketch the part over by hand.
//!
//! The scan is read as for building the part (see scan.rs) only to learn its size: its
//! resolution (from the file, or the page it fills), its scale (as chosen, or from the numbers
//! printed on it) and how far it is turned. The design holds the image alone, on the XY plane,
//! centred on the origin, half see-through, turned straight and sized so that a length on it is
//! the length on the part. Nothing is traced: the user sketches, or runs Canvas to Sketch.

use crate::design::FORMAT;
use crate::scan;
use crate::PluginError;
use serde_json::{json, Value};

/// The design and the import report for `bytes`, a PNG or JPEG drawing named `file`.
pub fn open(file: &str, stem: &str, bytes: &[u8], scale: Option<f64>, dpi: Option<f64>) -> Result<(Value, Value), PluginError> {
    let format = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpeg"
    } else {
        return Err(PluginError::Unsupported(
            "an image to sketch over is opened from a PNG or JPEG: a DXF's or a PDF's lines are read as they are, so open it to build the part".into(),
        ));
    };
    let (w, h, _, file_dpi) = scan::decode(bytes).map_err(|e| crate::invalid("file", e))?;
    let mut items = Vec::new();
    let place = match scan::read(bytes, scale, dpi) {
        Ok((_, info)) => {
            // Read's width and dpi are both of the image as read (halved when large): their
            // ratio is the paper's width whatever was done to it.
            let paper = [info.width as f64 / info.dpi * 25.4, info.height as f64 / info.dpi * 25.4];
            // What the scan says of its size; not what it says of tracing it.
            let mut reply = json!({"items": []});
            crate::report::scan_items(&mut reply, file, &info);
            items = reply["items"].as_array().cloned().unwrap_or_default();
            items.retain(|i| !matches!(i["code"].as_str(), Some("scan-sizes" | "scan-fills")));
            Place { paper, scale: info.scale, tilt: info.tilt, assumed: matches!(info.scale_source, crate::pdf::ScaleSource::Assumed) }
        }
        Err(e) => {
            // Not readable as a drawing (no lines found): its size from what is known.
            let screen = file_dpi.is_some_and(|d| (d - 72.0).abs() < 0.5 || (d - 96.0).abs() < 0.5);
            let d = file_dpi.filter(|_| !screen).or(dpi).unwrap_or(300.0);
            items.push(json!({"severity": "degraded", "title": "Size assumed", "subject": file,
                "message": format!("Its lines could not be read ({e}), so it is taken at {} dpi and {}. Calibrate the canvas on a length you know.",
                    crate::report::round(d), ratio(scale.unwrap_or(1.0))), "code": "manual-size-assumed"}));
            Place { paper: [w as f64 / d * 25.4, h as f64 / d * 25.4], scale: scale.unwrap_or(1.0), tilt: 0.0, assumed: scale.is_none() }
        }
    };
    let width = place.paper[0] * place.scale;
    let height = place.paper[1] * place.scale;
    let canvas = json!({
        "angle": if place.tilt == 0.0 { 0.0 } else { -place.tilt },
        "center": [0.0, 0.0],
        "data": base64(bytes),
        "format": format,
        "id": 1,
        "name": stem,
        "opacity": 0.5,
        "pixels": [w, h],
        "plane": {"name": "XY", "type": "origin"},
        "visible": true,
        "width": width,
    });
    let design = json!({
        "canvases": [canvas],
        "features": [],
        "format": FORMAT,
        "name": stem,
        "next_component_color_index": 0,
        "next_id": 2,
        "params": [],
        "units": "mm",
    });
    let size = |v: f64| crate::report::round((v * 10.0).round() / 10.0);
    let summary = format!(
        "Opened the drawing as an image to sketch over, at {}{}: {} x {} mm at the part's size, on the XY plane. Sketch on it, or trace it with Canvas to Sketch.",
        ratio(place.scale),
        if place.assumed { " (assumed: nothing on it gives its scale, so calibrate it on a length you know)" } else { "" },
        size(width),
        size(height)
    );
    items.push(json!({"severity": "info", "title": "Image to sketch over", "subject": file,
        "message": "Nothing was traced. Check its size on a length you know (Calibrate Canvas) before sketching; Frame Sketch ties it to a rectangle you can dimension.",
        "code": "manual-image"}));
    Ok((design, json!({"summary": summary, "items": items})))
}

struct Place {
    /// The page's width and height on the paper, in mm.
    paper: [f64; 2],
    /// The part's size over the drawing's (2 for 1:2).
    scale: f64,
    /// How far the scan is turned, in degrees.
    tilt: f64,
    /// Whether the scale is a guess: none given, and nothing on the drawing says it.
    assumed: bool,
}

fn ratio(scale: f64) -> String {
    if scale >= 1.0 {
        format!("1:{}", crate::report::round(scale))
    } else {
        format!("{}:1", crate::report::round(1.0 / scale))
    }
}

/// Standard base64, padded.
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            if k <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xFF, 0xD8, 0xFF]), "/9j/");
    }

    #[test]
    fn a_scan_at_1_to_2_is_an_image_twice_the_papers_size() {
        let path = format!("{}/tests/drawings/scan/plate-with-holes.png", env!("CARGO_MANIFEST_DIR"));
        let bytes = std::fs::read(path).unwrap();
        let (design, reply) = open("plate-with-holes.png", "plate-with-holes", &bytes, Some(2.0), None).unwrap();
        let canvas = &design["canvases"][0];
        let (w, _, _, dpi) = scan::decode(&bytes).unwrap();
        let paper = w as f64 / dpi.unwrap() * 25.4;
        assert!((canvas["width"].as_f64().unwrap() - 2.0 * paper).abs() < 1e-6);
        assert_eq!(canvas["format"], "png");
        assert_eq!(design["features"].as_array().unwrap().len(), 0);
        assert!(reply["summary"].as_str().unwrap().starts_with("Opened the drawing as an image to sketch over, at 1:2"));
        assert!(open("x.dxf", "x", b"0\nSECTION\n", None, None).is_err());
    }

    #[test]
    fn a_scale_nothing_gives_is_said_to_be_assumed() {
        // The plate with no resolution in its file says nothing of its scale: 1:1 is a guess,
        // and the summary says so. Given one, it is not.
        let path = format!("{}/tests/drawings/scan/plate-no-dpi.png", env!("CARGO_MANIFEST_DIR"));
        let bytes = std::fs::read(path).unwrap();
        let (_, reply) = open("plate-no-dpi.png", "plate-no-dpi", &bytes, None, None).unwrap();
        let summary = reply["summary"].as_str().unwrap();
        assert!(summary.starts_with("Opened the drawing as an image to sketch over, at 1:1 (assumed:"), "{summary}");
        assert!(reply["items"].as_array().unwrap().iter().any(|i| i["title"] == "Scale assumed" && i["severity"] == "degraded"));
        let (_, reply) = open("plate-no-dpi.png", "plate-no-dpi", &bytes, Some(1.0), None).unwrap();
        assert!(!reply["summary"].as_str().unwrap().contains("assumed"));
    }

    #[test]
    fn a_turned_scan_is_turned_back_on_its_canvas() {
        // Scanned turned 1.2 degrees anticlockwise; a canvas's angle turns it anticlockwise.
        let path = format!("{}/tests/drawings/scan/mounting-bracket.jpg", env!("CARGO_MANIFEST_DIR"));
        let bytes = std::fs::read(path).unwrap();
        let (design, _) = open("mounting-bracket.jpg", "mounting-bracket", &bytes, None, None).unwrap();
        let canvas = &design["canvases"][0];
        assert_eq!(canvas["format"], "jpeg");
        assert!((canvas["angle"].as_f64().unwrap() + 1.2).abs() < 0.05, "{}", canvas["angle"]);
        assert_eq!(canvas["pixels"], json!([2480, 1754]));
    }
}
