//! Signs that a drawing shows several parts, not one: an assembly drawing or a sheet of parts.
//! Model from Views makes one part from a drawing's views, so for such a drawing the solid is
//! the parts merged (or one of them), and the report says so instead of claiming the part.

use crate::callouts::plain;
use crate::dxf::{Drawing, Shape};

const MATERIALS: [&str; 17] = [
    "STEEL", "BRASS", "BRONZE", "CAST IRON", "IRON", "ALUMINIUM", "ALUMINUM", "COPPER", "NYLON", "ACETAL", "DELRIN", "PTFE", "RUBBER", "PLASTIC", "WOOD", "PLYWOOD", "TITANIUM",
];

/// What shows the drawing has several parts, in a few words, quoting it; None if nothing does.
pub fn several_parts(drawing: &Drawing) -> Option<String> {
    let texts: Vec<String> = drawing.entities.iter().filter_map(|e| match &e.shape { Shape::Text { text, .. } => Some(plain(text)), _ => None }).collect();
    let upper: Vec<String> = texts.iter().map(|t| t.to_uppercase()).collect();
    let all = upper.join(" | ");
    // A parts list.
    if all.contains("BILL OF MATERIAL") || all.contains("PARTS LIST") || (all.contains("QTY") && (all.contains("ITEM") || all.contains("PART NO"))) {
        return Some("it has a parts list".into());
    }
    // Parts named with their materials, two materials or more: "BUSHING - BRASS",
    // "BEARING - STEEL".
    let named: Vec<(usize, &str)> = upper
        .iter()
        .enumerate()
        .filter_map(|(k, t)| {
            let (name, material) = t.split_once(" - ")?;
            let m = MATERIALS.iter().find(|m| material.trim() == **m)?;
            (!name.trim().is_empty() && name.split_whitespace().count() <= 3).then_some((k, *m))
        })
        .collect();
    let mut materials: Vec<&str> = named.iter().map(|n| n.1).collect();
    materials.sort_unstable();
    materials.dedup();
    if named.len() >= 2 && materials.len() >= 2 {
        let quoted: Vec<String> = named.iter().take(3).map(|(k, _)| format!("\"{}\"", texts[*k])).collect();
        return Some(format!("it names parts of different materials ({})", quoted.join(", ")));
    }
    // Parts each named over their material in brackets: "MOTOR COUPLING" over "(MILD STEEL)",
    // "FLEXIBLE COUPLING" over "(RUBBER TUBING 3/16" ID)": two or more different ones (one
    // part's material can be written twice).
    let mut bracketed: Vec<usize> = Vec::new();
    for k in 0..upper.len() {
        let t = upper[k].trim();
        let material = t.starts_with('(') && MATERIALS.iter().any(|m| t.contains(m));
        if material && !bracketed.iter().any(|&j| upper[j].trim() == t) {
            bracketed.push(k);
        }
    }
    if bracketed.len() >= 2 {
        let quoted: Vec<String> = bracketed.iter().take(3).map(|k| format!("\"{}\"", texts[*k])).collect();
        return Some(format!("it names several parts' materials ({})", quoted.join(", ")));
    }
    // A sheet of parts, each with how many to make: "Q4 - [x2]", "BRACKET (2 OFF)".
    let counted: Vec<usize> = (0..upper.len())
        .filter(|&k| {
            let t = &upper[k];
            let bracket = t.find("[X").is_some_and(|i| t[i + 2..].chars().next().is_some_and(|c| c.is_ascii_digit()) && t[i..].contains(']'));
            let off = t.split_whitespace().collect::<Vec<_>>().windows(2).any(|w| w[0].trim_start_matches('(').parse::<u32>().is_ok() && (w[1].starts_with("OFF") || w[1].starts_with("REQD") || w[1].starts_with("REQ'D")));
            bracket || off
        })
        .collect();
    if counted.len() >= 2 {
        let quoted: Vec<String> = counted.iter().take(3).map(|k| format!("\"{}\"", texts[*k])).collect();
        return Some(format!("it gives how many to make of several parts ({})", quoted.join(", ")));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dxf::{Entity, Style};

    fn drawing(texts: &[&str]) -> Drawing {
        let entities = texts.iter().map(|t| Entity { shape: Shape::Text { at: [0.0, 0.0], text: t.to_string() }, layer: "0".into(), style: Style::Solid }).collect();
        Drawing { units: crate::dxf::Units::Millimetres, precision: 0.0, layers: Default::default(), entities, printed: false }
    }

    #[test]
    fn an_assembly_or_a_sheet_of_parts_is_told_from_one_part() {
        assert!(several_parts(&drawing(&["BUSHING - BRASS", "BEARING - STEEL", "SUPPORT - CAST IRON"])).unwrap().contains("BUSHING - BRASS"));
        assert!(several_parts(&drawing(&["Q4 - [x2]", "Q9 - [x8]", "Q3"])).is_some());
        assert!(several_parts(&drawing(&["ITEM", "PART NO.", "QTY"])).is_some());
        assert!(several_parts(&drawing(&["MOTOR COUPLING", "(MILD STEEL)", "FLEXIBLE COUPLING", "(RUBBER TUBING 3/16\" ID)"])).is_some());
        assert!(several_parts(&drawing(&["BRACKET", "(MILD STEEL)", "SEE NOTE", "(MILD STEEL)"])).is_none());
        // One part's notes: a material, screws to fit.
        assert!(several_parts(&drawing(&["MATERIAL: STEEL", "6. Screws ISO 7045: M3x6 (2 pcs) at H2, H4", "PLATE - STEEL"])).is_none());
    }
}
