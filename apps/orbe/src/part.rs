//! Text for `orbe part` and `orbe search`.

use std::collections::BTreeMap;

use orbe_registry::{Kind, Row};
use orbe_scene::{
    BlockCard, Card, CardValue, NotSimulated, Rating, holes_text, is_estimate, param_sentence,
    rating_note, rating_sources, si_amount, source_text, strip_text,
};
use orbe_session::BRIGHTNESS_WINDOW;

/// What a part inside a module or a board leaves out, under the ref paths that place it.
pub struct ChildNotes {
    pub refs: Vec<String>,
    pub id: String,
    pub notes: Vec<NotSimulated>,
}

/// What `orbe part` adds to its card: each value's source, and the inner notes whole.
#[derive(Clone, Copy, Default)]
pub struct More {
    pub sources: bool,
    pub notes: bool,
}

/// When `card` lists no ratings, `from_children` is printed in their place, each part id once.
/// `child_notes` follow the card's own `not_simulated` notes, by title unless `more.notes`.
pub fn text(
    card: &Card,
    model: &str,
    breadboard: Option<&str>,
    read: &str,
    from_children: &[(String, Vec<Rating>)],
    child_notes: &[ChildNotes],
    more: More,
) -> String {
    let mut lines = Vec::new();
    lines.push(format!("{}  {}", card.name, card.version));
    lines.push(card.title.clone());
    let checks: Vec<Vec<String>> = (card.not_simulated.iter())
        .filter_map(|gap| check_lines(&gap.why, gap.tell.as_deref(), gap.r#do.as_deref()))
        .collect();
    if !checks.is_empty() {
        lines.push(String::new());
        lines.push("look at the real part before you wire it".into());
        lines.extend(checks.into_iter().flatten().map(|line| format!("  {line}")));
        lines.push(String::new());
    }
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
        if let Some(wiring) = &holes.wiring {
            lines.push(format!(
                "  wiring  {}{} for each strip a net reaches, counted by the edge check only",
                si_amount(wiring.value, &wiring.unit),
                est(wiring.source.as_ref())
            ));
            // The allowance is the card's own estimate, so its basis shows without `--sources`.
            lines.push(format!("    {}", source_text(wiring.source.as_ref())));
        }
    }
    lines.push(String::new());
    lines.push("params".into());
    push_or_none(&mut lines, card.params.is_empty());
    for param in &card.params {
        lines.push(format!("  {}: {}", param.name, param_sentence(param)));
    }
    if !card.values.is_empty() {
        lines.push(String::new());
        lines.push("values".into());
        for value in &card.values {
            lines.push(value_line(value, "  "));
            if more.sources {
                lines.push(format!("    {}", source_text(value.source.as_ref())));
            }
        }
    }
    lines.push(String::new());
    lines.push("ratings".into());
    if !card.ratings.is_empty() {
        for rating in &card.ratings {
            lines.push(rating_line(rating, "  "));
            if more.sources {
                push_rating_sources(&mut lines, rating, "    ");
            }
        }
    } else if !from_children.is_empty() {
        for (id, ratings) in from_children {
            lines.push(format!("  {id}"));
            for rating in ratings {
                lines.push(rating_line(rating, "    "));
                if more.sources {
                    push_rating_sources(&mut lines, rating, "      ");
                }
            }
        }
    } else {
        lines.push("  none".into());
    }
    if !card.margin.is_empty() {
        lines.push(String::new());
        lines.push("outside the guarantee".into());
        for margin in &card.margin {
            let part = margin
                .part
                .as_ref()
                .map(|part| format!(", adds {part}"))
                .unwrap_or_default();
            lines.push(format!(
                "  {}  {} fix{part}. {}",
                margin.warning, margin.size, margin.fix
            ));
            let odds = margin.odds.as_deref().unwrap_or(orbe_session::NO_ODDS);
            lines.push(format!("    odds: {}", odds.trim_end_matches('.')));
            lines.push(format!("    first sign: {}", margin.first_sign));
        }
    }
    lines.push(String::new());
    lines.push("not simulated".into());
    // The card opens with the notes that say how to tell.
    let gaps: Vec<_> = (card.not_simulated.iter())
        .filter(|gap| gap.tell.is_none())
        .collect();
    push_or_none(&mut lines, gaps.is_empty() && child_notes.is_empty());
    for gap in gaps {
        lines.push(gap_line(gap, "  "));
    }
    for child in child_notes {
        lines.push(format!("  {}  {}", child.refs.join(", "), child.id));
        for gap in &child.notes {
            if more.notes {
                lines.push(gap_line(gap, "    "));
            } else {
                lines.push(format!("    {}{}", gap.what, gap_pins(gap)));
            }
        }
    }
    if !child_notes.is_empty() && !more.notes {
        lines.push("  `--notes` prints the inner notes whole".into());
    }
    if !more.sources && has_sources(card, from_children) {
        lines.push(String::new());
        lines.push(
            "est. marks a value the sheet does not give; `--sources` says what each value rests on"
                .into(),
        );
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
    // `--notes` asks for the notes, and a large board's fill most of what a reply prints.
    if !more.notes || breadboard.is_some() {
        lines.push(String::new());
    }
    if !more.notes {
        lines.push(model.to_string());
    }
    if let Some(line) = breadboard {
        lines.push(line.to_string());
    }
    lines.push(String::new());
    lines.join("\n")
}

/// How big the part's 3D model is, as the card's line and its `--json` fields. `file` is
/// `<id>.glb`, when the part has one, or why it did not arrive. orbe says the size and leaves it to the reader to compare
/// it with the sheet.
pub fn model(id: &str, file: Result<Option<&[u8]>, &str>) -> (String, serde_json::Value) {
    let bytes = match file {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return (
                "3D model  none".into(),
                serde_json::json!({ "size_mm": null }),
            );
        }
        Err(why) => {
            return (
                format!("3D model  size not known. {why}"),
                serde_json::json!({ "size_mm": null, "error": why }),
            );
        }
    };
    match orbe_session::model_size(&format!("{id}.glb"), bytes) {
        Ok(size) => {
            let size = size.map(|mm| (mm * 10.0).round() / 10.0);
            let [x, y, z] = size;
            (
                format!(
                    "3D model  {x:.1} x {y:.1} x {z:.1} mm in x, y and z, leads included and inner parts not"
                ),
                serde_json::json!({ "size_mm": size }),
            )
        }
        Err(why) => (
            format!("3D model  cannot be drawn. {why}"),
            serde_json::json!({ "size_mm": null, "error": why }),
        ),
    }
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
        "a Block. `orbe part {0} --files` prints its scene, sketch and tests. install it with `orbe add {0}` in an empty folder",
        card.name
    ));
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

/// What to do about a part orbe does not have.
pub const MAKE_ONE: &str = "`orbe skills get parts` says how to make a part of your own";

/// The parts, then the Blocks, that match, each under its heading, and each Block with its
/// description.
pub fn search_text(parts: &[&Row], blocks: &[&Row], words: &[String]) -> String {
    if parts.is_empty() && blocks.is_empty() {
        let mut text = format!(
            "orbe has no part or Block that matches {}\n",
            words.join(" ")
        );
        if let Some(word) = words.first().filter(|_| words.len() > 1) {
            text.push_str(&format!(
                "hint: every word must match; try one word, such as 'orbe search {word}'\n"
            ));
        }
        text.push_str(&format!("hint: {MAKE_ONE}\n"));
        return text;
    }
    let mut lines = Vec::new();
    for (heading, found) in [("parts", parts), ("blocks", blocks)] {
        if found.is_empty() {
            continue;
        }
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(heading.to_string());
        for row in found {
            lines.push(format!("  {}  {}", row.name, row.title));
            if row.kind == Kind::Block
                && let Some(description) = &row.description
            {
                lines.push(format!("    {description}"));
            }
        }
    }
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

/// ` est.` after a value the sheet does not give.
fn est(source: Option<&serde_json::Value>) -> &'static str {
    if is_estimate(source) { " est." } else { "" }
}

fn value_line(value: &CardValue, indent: &str) -> String {
    format!(
        "{indent}{}  {}{}",
        value.name,
        si_amount(value.value, &value.unit),
        est(value.source.as_ref())
    )
}

fn rating_line(rating: &Rating, indent: &str) -> String {
    let shown = match (rating.value, rating.unit.as_deref()) {
        (Some(value), Some(unit)) => si_amount(value, unit),
        _ => "unrated".to_string(),
    };
    format!(
        "{indent}{}  {shown}{}{}",
        rating.name,
        est(rating.source.as_ref()),
        rating_note(rating)
    )
}

/// What a rating and each value of its basis rest on, one line each, such as
/// `time constant: estimate: <note>`.
fn push_rating_sources(lines: &mut Vec<String>, rating: &Rating, indent: &str) {
    if rating.value.is_some() && rating.source.is_none() {
        lines.push(format!("{indent}{}", source_text(None)));
    }
    for (name, source) in rating_sources(rating) {
        let text = source_text(Some(source));
        if name.is_empty() {
            lines.push(format!("{indent}{text}"));
        } else {
            lines.push(format!("{indent}{name}: {text}"));
        }
    }
}

/// Whether the card shows a value or a rating whose source `--sources` would print.
fn has_sources(card: &Card, from_children: &[(String, Vec<Rating>)]) -> bool {
    card.values.iter().any(|value| value.source.is_some())
        || card
            .ratings
            .iter()
            .chain(from_children.iter().flat_map(|(_, ratings)| ratings))
            .any(|rating| !rating_sources(rating).is_empty())
}

/// The pins of `gap` in brackets, or nothing when its `what` names the first and the last of
/// them, as `GPIO33 to GPIO37` does.
fn gap_pins(gap: &NotSimulated) -> String {
    let named = |pin: &String| {
        gap.what
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .any(|word| word == pin)
    };
    match gap.pins.as_deref() {
        Some([first, .., last]) if named(first) && named(last) => String::new(),
        Some([only]) if named(only) => String::new(),
        Some(pins) => format!(" ({})", pins.join(", ")),
        None => String::new(),
    }
}

fn gap_line(gap: &NotSimulated, indent: &str) -> String {
    format!("{indent}{}{}: {}", gap.what, gap_pins(gap), gap.why)
}

/// A note on what may differ on the real part, as `orbe add`, `orbe part` and the sheet print
/// it. `None` for one that does not say how to tell and what to do.
pub(crate) fn check_lines(
    why: &str,
    tell: Option<&str>,
    action: Option<&str>,
) -> Option<Vec<String>> {
    Some(vec![
        format!("may differ: {why}"),
        format!("how to tell: {}", tell?),
        format!("what to do: {}", action?),
    ])
}

fn push_or_none(lines: &mut Vec<String>, empty: bool) {
    if empty {
        lines.push("  none".into());
    }
}

#[cfg(test)]
mod tests {}
