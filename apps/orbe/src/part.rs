//! Text for `orbe part` and `orbe search`.

use std::collections::BTreeMap;

use orbe_scene::{
    BlockCard, Card, NotSimulated, Rating, holes_text, param_sentence, si_amount, strip_text,
};
use orbe_session::BRIGHTNESS_WINDOW;

/// What a direct dependency leaves out, under the refs that place it.
pub struct ChildNotes {
    pub refs: Vec<String>,
    pub id: String,
    pub notes: Vec<NotSimulated>,
}

/// When `card` lists no ratings, `from_children` is printed in their place, each part id once.
/// `child_notes` follow the card's own `not_simulated` notes.
pub fn text(
    card: &Card,
    breadboard: Option<&str>,
    read: &str,
    from_children: &[(String, Vec<Rating>)],
    child_notes: &[ChildNotes],
) -> String {
    let mut lines = Vec::new();
    lines.push(format!("{}  {}", card.name, card.version));
    lines.push(card.title.clone());
    if let Some(line) = maker_line(card) {
        lines.push(line);
    }
    if let Some(datasheet) = &card.real.datasheet {
        lines.push(format!("datasheet  {datasheet}"));
    }
    lines.push(format!("license  {}", card.license));
    if let Some(description) = &card.description {
        lines.push(String::new());
        lines.push(description.clone());
    }
    if let Some(categories) = &card.categories {
        lines.push(format!("categories  {}", categories.join(", ")));
    }
    if !read.is_empty() {
        lines.push(String::new());
        lines.push(read.to_string());
    }
    lines.push(String::new());
    lines.push("pins".into());
    let hole = |name: &str| {
        card.holes
            .as_ref()
            .is_some_and(|holes| holes.strips.iter().flatten().any(|h| h == name))
    };
    let pins: Vec<_> = card.pins.iter().filter(|pin| !hole(&pin.name)).collect();
    if pins.is_empty() && card.holes.is_some() {
        lines.push("  only its holes".into());
    } else {
        push_or_none(&mut lines, pins.is_empty());
    }
    for pin in pins {
        let detail = if let Some(leads) = &pin.leads {
            leads
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        } else if let Some(refs) = &pin.refs {
            refs.join(", ")
        } else {
            String::new()
        };
        if detail.is_empty() {
            lines.push(format!("  {}", pin.name));
        } else {
            lines.push(format!("  {}  {detail}", pin.name));
        }
    }
    if let Some(holes) = &card.holes {
        lines.push(String::new());
        lines.push(format!(
            "holes  {} mm deep, each a pin with one lead; a strip joins its holes",
            holes.depth
        ));
        lines.push(format!(
            "  {}",
            holes_text(
                card.pins
                    .iter()
                    .map(|p| p.name.as_str())
                    .filter(|n| hole(n))
            )
        ));
        let mut sizes: Vec<usize> = holes.strips.iter().map(Vec::len).collect();
        sizes.sort_unstable();
        sizes.dedup();
        for size in sizes {
            let strips: Vec<String> = holes
                .strips
                .iter()
                .filter(|strip| strip.len() == size)
                .map(|strip| strip_text(strip, ""))
                .collect();
            lines.push(format!("  strips of {size}  {}", strips.join("; ")));
        }
    }
    lines.push(String::new());
    lines.push("params".into());
    push_or_none(&mut lines, card.params.is_empty());
    for param in &card.params {
        lines.push(format!("  {}: {}", param.name, param_sentence(param)));
    }
    lines.push(String::new());
    lines.push("ratings".into());
    if !card.ratings.is_empty() {
        for rating in &card.ratings {
            lines.push(rating_line(rating, "  "));
        }
    } else if !from_children.is_empty() {
        for (id, ratings) in from_children {
            lines.push(format!("  {id}"));
            for rating in ratings {
                lines.push(rating_line(rating, "    "));
            }
        }
    } else {
        lines.push("  none".into());
    }
    lines.push(String::new());
    lines.push("not simulated".into());
    push_or_none(
        &mut lines,
        card.not_simulated.is_empty() && child_notes.is_empty(),
    );
    for gap in &card.not_simulated {
        lines.push(gap_line(gap, "  "));
    }
    for child in child_notes {
        if child.refs.is_empty() {
            lines.push(format!("  {}", child.id));
        } else {
            lines.push(format!("  {}  {}", child.refs.join(", "), child.id));
        }
        for gap in &child.notes {
            lines.push(gap_line(gap, "    "));
        }
    }
    lines.push(String::new());
    lines.push("buy".into());
    let links = card.buy.as_deref().unwrap_or_default();
    push_or_none(&mut lines, links.is_empty());
    for link in links {
        lines.push(format!("  {}  {}  {}", link.seller, link.url, link.checked));
    }
    if !card.uses.is_empty() {
        lines.push(String::new());
        lines.push("uses".into());
        for (id, version) in &card.uses {
            lines.push(format!("  {id}  {version}"));
        }
    }
    if !card.used_by.is_empty() {
        lines.push(String::new());
        lines.push("used by".into());
        for id in &card.used_by {
            lines.push(format!("  {id}"));
        }
    }
    if card.lit.is_some() || card.dim.is_some() {
        lines.push(String::new());
        lines.push("brightness".into());
        lines.push(format!("  the average i over {BRIGHTNESS_WINDOW}"));
        if let Some(lit) = &card.lit {
            lines.push(format!(
                "  lit while that average is above {}",
                si_amount(lit.above, &lit.unit)
            ));
        }
        if let Some(dim) = &card.dim {
            let above = si_amount(dim.above, &dim.unit);
            if let Some(lit) = &card.lit {
                lines.push(format!(
                    "  dim while that average is above {above} and at or below {}",
                    si_amount(lit.above, &lit.unit)
                ));
            } else {
                lines.push(format!("  dim while that average is above {above}"));
            }
            lines.push(format!("  off while that average is at or below {above}"));
        }
    }
    if card.pressable {
        lines.push("press and release close and open it".into());
    }
    if let Some(line) = breadboard {
        lines.push(String::new());
        lines.push(line.to_string());
    }
    lines.push(String::new());
    lines.join("\n")
}

pub fn block_text(card: &BlockCard) -> String {
    let mut lines = vec![
        format!("{}  {}", card.name, card.version),
        card.title.clone(),
    ];
    if let Some(description) = &card.description {
        lines.push(String::new());
        lines.push(description.clone());
    }
    lines.push(String::new());
    lines.push(format!(
        "a Block. install it with `orbe add {}` in an empty folder",
        card.name
    ));
    lines.push(String::new());
    lines.join("\n")
}

pub fn blocks_text(blocks: &[(String, String, Option<String>)]) -> String {
    let mut lines = Vec::new();
    for (name, title, description) in blocks {
        lines.push(format!("{name}  {title}"));
        if let Some(description) = description {
            lines.push(format!("  {description}"));
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

/// Parts grouped by their first category, then the Blocks. Every part is listed: a part that
/// only a board uses is still a part a scene can name.
pub fn catalog_groups(
    parts: &[(String, Option<String>, String)],
    blocks: &[(String, String)],
) -> Vec<(String, Vec<(String, String)>)> {
    let mut groups: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (id, categories, title) in parts {
        let category = categories.clone().unwrap_or_else(|| "other".to_string());
        groups
            .entry(category)
            .or_default()
            .push((id.clone(), title.clone()));
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    for (_, items) in &mut groups {
        items.sort();
    }
    let mut blocks: Vec<_> = blocks.to_vec();
    blocks.sort();
    groups.push(("blocks".to_string(), blocks));
    groups
}

pub fn catalog_text(groups: &[(String, Vec<(String, String)>)]) -> String {
    let mut lines = Vec::new();
    for (index, (category, items)) in groups.iter().enumerate() {
        if index > 0 {
            lines.push(String::new());
        }
        lines.push(category.clone());
        for (id, title) in items {
            lines.push(format!("{id}  {title}"));
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

pub fn search_text(found: &[(String, String)], words: &[String]) -> String {
    if found.is_empty() {
        let mut text = String::from("no parts match\n");
        if let Some(word) = words.first().filter(|_| words.len() > 1) {
            text.push_str(&format!(
                "hint: every word must match; try one word, such as 'orbe search {word}'\n"
            ));
        }
        return text;
    }
    let mut lines: Vec<String> = found
        .iter()
        .map(|(id, title)| format!("{id}  {title}"))
        .collect();
    lines.push(String::new());
    lines.join("\n")
}

fn maker_line(card: &Card) -> Option<String> {
    let maker = card.real.maker.as_deref().unwrap_or("");
    let number = card.real.number.as_deref().unwrap_or("");
    if maker.is_empty() && number.is_empty() && !card.real.generic {
        return None;
    }
    let mut line = match (maker.is_empty(), number.is_empty()) {
        (false, false) => format!("{maker}  {number}"),
        (false, true) => maker.to_string(),
        (true, false) => number.to_string(),
        (true, true) => String::new(),
    };
    if card.real.generic {
        if line.is_empty() {
            line = "generic".to_string();
        } else {
            line.push_str(", generic");
        }
    }
    Some(line)
}

fn rating_line(rating: &Rating, indent: &str) -> String {
    let shown = match (rating.value, rating.unit.as_deref()) {
        (Some(value), Some(unit)) => si_amount(value, unit),
        _ => "unrated".to_string(),
    };
    let basis = rating.basis.as_ref().map(basis_text).unwrap_or_default();
    let note = if rating.characterized {
        " (characterized load)"
    } else {
        ""
    };
    format!("{indent}{}  {shown}{basis}{note}", rating.name)
}

fn gap_line(gap: &NotSimulated, indent: &str) -> String {
    let pins = gap
        .pins
        .as_ref()
        .map(|pins| format!(" ({})", pins.join(", ")))
        .unwrap_or_default();
    format!("{indent}{}{pins}: {}", gap.what, gap.why)
}

fn push_or_none(lines: &mut Vec<String>, empty: bool) {
    if empty {
        lines.push("  none".into());
    }
}

/// `, peak`, `, mean with a 54.5 ms time constant`, or that and `, peak 5.5 A`, from a
/// rating's `basis`.
fn basis_text(basis: &serde_json::Value) -> String {
    if basis.as_str() == Some("peak") {
        return ", peak".into();
    }
    let sustained = &basis["sustained"];
    let average = match sustained["average"].as_str() {
        Some("rms") => "RMS",
        Some("mean") => "mean",
        _ => return String::new(),
    };
    let Some(seconds) = sustained["tau"]["value"].as_f64() else {
        return String::new();
    };
    let peak = &sustained["peak"];
    let peak = match (peak["value"].as_f64(), peak["unit"].as_str()) {
        (Some(value), Some(unit)) => format!(", peak {}", si_amount(value, unit)),
        _ => String::new(),
    };
    format!(
        ", {average} with a {} time constant{peak}",
        si_amount(seconds, "s")
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use orbe_scene::cards;

    use super::text;

    #[test]
    fn part_card_text_shows_live_range_step_unit_and_bool() {
        let part_json = r#"{
          "format": 8,
          "part": "test-sensor",
          "version": "0.1.0",
          "title": "Test live sensor",
          "license": "MIT",
          "pins": { "VCC": [1], "GND": [2], "OUT0": [3] },
          "params": {
            "distance": { "unit": "m", "min": 0.02, "max": 4, "step": 0.01, "default": 0.5, "sets": "/distance", "live": true },
            "motion": { "bool": true, "default": false, "sets": "/motion", "live": true }
          }
        }"#;
        let parts = BTreeMap::from([(
            "test-sensor".to_string(),
            BTreeMap::from([("part.jsonc".to_string(), part_json.as_bytes().to_vec())]),
        )]);
        let built = cards(&parts).expect("cards built");
        let c = built
            .iter()
            .find(|c| c.name == "test-sensor")
            .expect("card built");
        let rendered = text(c, None, "", &[], &[]);
        assert!(
            rendered.contains("  distance: a value in m from 0.02 to 4 m, step 0.01 m, 0.5 m by default, and `set` changes it while a session runs\n"),
            "{rendered}"
        );
        assert!(
            rendered.contains("  motion: true or false, false by default, and `set` changes it while a session runs\n"),
            "{rendered}"
        );
    }
}
