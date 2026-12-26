//! `orbe sheet`: a Markdown build sheet from the scene, with the parts list and buy links, the
//! wiring, the power and the bench checklist. `--only` prints one section and `--json` carries
//! the same facts. `--pictures <folder>` draws the layout and
//! the wiring there, and the sheet links them.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use orbe_scene::{Code, Diagnostic, Files, Place, Rank, Sheet, SheetWire, Text, WrittenValue};
use serde_json::{Value, json};

/// A section of the sheet, in the order the whole sheet prints them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    Parts,
    Wiring,
    Power,
    Bench,
}

const SECTIONS: [Section; 4] = [
    Section::Parts,
    Section::Wiring,
    Section::Power,
    Section::Bench,
];

impl Section {
    /// The section reads the warnings `orbe check` gives the scene, which leave out those that
    /// read the chips while the firmware is not built: the bench list, and the power section
    /// of a scene with no supply of its own, which says whether it warns of it.
    fn reads_warnings(self, sheet: &Sheet) -> bool {
        match self {
            Section::Bench => true,
            Section::Power => sheet.supplies.is_empty(),
            Section::Parts | Section::Wiring => false,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Section::Parts => "parts",
            Section::Wiring => "wiring",
            Section::Power => "power",
            Section::Bench => "bench",
        }
    }
}

/// The section `--only` names.
pub(crate) fn section(name: &str) -> Result<Section, String> {
    if name == "steps" {
        return Err("the sheet has no build steps. `orbe facts` gives what they need, and `orbe skills get instructions` how to write them".into());
    }
    (SECTIONS.into_iter().find(|section| section.key() == name))
        .ok_or_else(|| "write parts, wiring, power or bench".into())
}

/// A picture the sheet links: what it shows, and the file.
struct Picture {
    section: Section,
    title: &'static str,
    file: PathBuf,
}

pub(crate) fn sheet(
    scene: &Path,
    only: Option<Section>,
    json: bool,
    pictures: Option<&Path>,
    out: Option<&Path>,
) -> ExitCode {
    if let Some(exit) = crate::no_scene(scene, json) {
        return exit;
    }
    let sheet = match orbe_scene::sheet(&Files::disk(), scene) {
        Ok(sheet) => sheet,
        Err(errors) => return crate::invalid(scene, errors, json),
    };
    let warnings = crate::placed(scene, sheet.warnings.clone());
    // The margin warnings and near readings the last fresh `orbe test` saw.
    let record = crate::verdict::last_record(scene).unwrap_or_default();
    // What a run of the scene simplifies, from its netlist, so the list needs no test first.
    let simplified = if only.is_none_or(|section| section == Section::Bench) {
        orbe_scene::read_unbuilt(&Files::disk(), scene)
            .ok()
            .and_then(Result::ok)
            .map(|netlist| orbe_session::not_checked(&netlist))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let sections: Vec<Section> = match only {
        Some(section) => vec![section],
        None => SECTIONS.to_vec(),
    };
    let drawn = match pictures {
        Some(folder) => match draw(scene, &sheet, folder, &sections) {
            Ok(drawn) => drawn,
            Err(message) => return crate::io_exit(&message, json),
        },
        None => Vec::new(),
    };
    // The note on firmware not built yet goes only with a section it changes.
    let unbuilt = if sections.iter().any(|s| s.reads_warnings(&sheet)) {
        crate::built_hints(scene, sheet.unbuilt.clone())
    } else {
        Vec::new()
    };
    if json {
        let mut data = json!({ "scene": scene.display().to_string() });
        if only.is_none() {
            data["verdict"] = crate::verdict::last(scene).into();
        }
        for section in &sections {
            data[section.key()] = section_json(*section, &sheet, &warnings, &record, &simplified);
            if *section == Section::Parts {
                data["jumpers"] = json!(sheet.jumpers);
            }
        }
        if !unbuilt.is_empty() {
            data["unbuilt"] = unbuilt.iter().map(crate::diagnostic_json).collect();
        }
        if pictures.is_some() {
            data["pictures"] = drawn
                .iter()
                .map(|p| json!({ "section": p.section.key(), "title": p.title, "file": p.file.display().to_string() }))
                .collect();
        }
        crate::print_json(&json!({ "ok": true, "data": data }));
        return ExitCode::SUCCESS;
    }
    let mut text = Text::default();
    if only.is_none() {
        let _ = writeln!(text, "# Build sheet: {}\n", name(scene));
        let _ = writeln!(text, "From {}, as orbe reads it.\n", scene.display());
        let _ = writeln!(text, "```text");
        for line in crate::verdict::last(scene) {
            text.push(&crate::verdict::marked(&line));
            text.push_str("\n");
        }
        let _ = writeln!(text, "```\n");
    }
    if !unbuilt.is_empty() {
        let _ = writeln!(
            text,
            "The firmware is not built yet, so the warnings that read the chips are left out:\n"
        );
        for error in crate::once(&unbuilt) {
            text.push_str("    ");
            text.push(&error.map(|part| part.replace('\n', "\n    ")));
            text.push_str("\n");
        }
        text.push_str("\n");
    }
    for (index, section) in sections.iter().enumerate() {
        if index > 0 {
            text.push_str("\n");
        }
        let start = text.as_str().len();
        section_text(&mut text, *section, &sheet, &warnings, &record, &simplified);
        // A picture goes under its section's heading.
        for picture in drawn.iter().filter(|p| p.section == *section) {
            let at = text.as_str()[start..]
                .find("\n\n")
                .map_or(text.as_str().len(), |n| start + n + 2);
            let file = linked(&picture.file, out);
            let link = format!("![{}](<{}>)\n\n", picture.title, file.display());
            text.insert_str(at, &link);
        }
    }
    if let Some(file) = out {
        return crate::out::to_file(&text, file);
    }
    crate::out::text(&text);
    ExitCode::SUCCESS
}

/// The path that links `picture` from the sheet. A sheet written to `out` links from its folder.
fn linked(picture: &Path, out: Option<&Path>) -> PathBuf {
    let folder = out.and_then(Path::parent);
    let Some(folder) = folder.filter(|folder| !folder.as_os_str().is_empty()) else {
        return picture.to_path_buf();
    };
    match (picture.canonicalize(), folder.canonicalize()) {
        (Ok(real), Ok(folder)) => orbe_session::test::shown(&real, &folder),
        _ => picture.to_path_buf(),
    }
}

/// Draws the pictures of `sections` at rest into `folder`: the layout from the viewer's 3D
/// view with each part named, and the wiring from above with the hole each wire end goes into.
fn draw(
    scene: &Path,
    sheet: &Sheet,
    folder: &Path,
    sections: &[Section],
) -> Result<Vec<Picture>, String> {
    let wanted = [
        (
            Section::Parts,
            "Layout",
            "layout.png",
            orbe_render::View::Iso,
            orbe_render::Labels::Parts,
        ),
        (
            Section::Wiring,
            "Wiring",
            "wiring.png",
            orbe_render::View::Top,
            orbe_render::Labels::Holes,
        ),
    ];
    let wanted: Vec<_> = wanted
        .into_iter()
        .filter(|w| sections.contains(&w.0))
        .collect();
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let (message, models) = orbe_session::viewer::layout_scene(&Files::disk(), scene)?;
    let mut pins = BTreeMap::new();
    for wire in &sheet.wires {
        pins.insert(wire.from.clone(), wire.from_pins.clone());
        pins.insert(wire.to.clone(), wire.to_pins.clone());
    }
    std::fs::create_dir_all(folder)
        .map_err(|error| format!("cannot make `{}`: {error}", folder.display()))?;
    let mut drawn = Vec::new();
    for (section, title, name, view, labels) in wanted {
        let input = orbe_render::Input {
            scene: &message,
            frame: &Value::Null,
            models: &models,
            pins: &pins,
        };
        let options = orbe_render::Options {
            view,
            labels,
            threads: std::thread::available_parallelism().map_or(1, |n| n.get().min(8)),
            ..orbe_render::Options::default()
        };
        let picture = orbe_render::render(&input, &options)?;
        let file = folder.join(name);
        std::fs::write(&file, &picture.png)
            .map_err(|error| format!("cannot write `{}`: {error}", file.display()))?;
        crate::log::picture(&file);
        drawn.push(Picture {
            section,
            title,
            file,
        });
    }
    Ok(drawn)
}

/// The project's name: the scene's folder.
fn name(scene: &Path) -> String {
    let folder = scene.parent().filter(|p| !p.as_os_str().is_empty());
    let folder = match folder {
        Some(folder) => folder.to_path_buf(),
        None => std::env::current_dir().unwrap_or_default(),
    };
    let folder = folder.canonicalize().unwrap_or(folder);
    folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| scene.display().to_string())
}

/// A table cell: a `|` would end it, and a line break would end the row.
fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

fn volts(value: f64) -> String {
    format!("{} V", orbe_session::number(value))
}

/// Each part's title, by its id.
fn titles(sheet: &Sheet) -> BTreeMap<&str, &str> {
    sheet
        .parts
        .iter()
        .filter_map(|p| Some((p.part.as_str(), p.title.as_deref()?)))
        .collect()
}

fn refs(names: &[String]) -> String {
    names
        .iter()
        .map(|n| format!("`{n}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn place_text(place: &Place) -> String {
    match place {
        Place::On { pin, hole, turn } if *turn != 0.0 => {
            format!(
                "{pin} in `{hole}`, turned {} degrees",
                orbe_session::number(*turn)
            )
        }
        Place::On { pin, hole, .. } => format!("{pin} in `{hole}`"),
        Place::Mate { into } => format!("plugged into `{into}`"),
        Place::Mount { on } => format!("mounted on `{on}`"),
        Place::Free => "on its own".to_string(),
    }
}

fn pins_text(pins: &[String]) -> String {
    if pins.is_empty() {
        "no pin".to_string()
    } else {
        refs(pins)
    }
}

fn section_text(
    text: &mut Text,
    section: Section,
    sheet: &Sheet,
    warnings: &[Diagnostic],
    record: &Value,
    simplified: &[String],
) {
    match section {
        Section::Parts => parts_text(text, sheet),
        Section::Wiring => wiring_text(text, sheet),
        Section::Power => power_text(text, sheet, warnings),
        Section::Bench => bench_text(text, sheet, warnings, record, simplified),
    }
}

/// A value a part is bought by, such as `2.2 kohm`. A part bought by several values names each.
fn value_text(values: &[WrittenValue]) -> String {
    let one = |value: &WrittenValue| -> String {
        if let (Some(amount), Some(unit)) = (value.amount, value.unit.as_deref()) {
            orbe_scene::si_amount(amount, unit)
        } else if let Some(text) = &value.text {
            text.clone()
        } else if let Some(flag) = value.flag {
            flag.to_string()
        } else {
            value.file.clone().unwrap_or_default()
        }
    };
    match values {
        [only] => cell(&one(only)),
        many => many
            .iter()
            .map(|value| format!("{} {}", value.name, cell(&one(value))))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

fn parts_text(text: &mut Text, sheet: &Sheet) {
    let _ = writeln!(text, "## Parts\n");
    let _ = writeln!(text, "| Qty | Part | Value | In the scene | Buy |");
    let _ = writeln!(text, "| ---: | --- | --- | --- | --- |");
    let mut unlinked = 0;
    let mut unlinked_ids: Vec<&str> = Vec::new();
    for part in &sheet.parts {
        let title = match &part.title {
            Some(title) => format!("{} (`{}`)", cell(title), part.part),
            None => format!("`{}`", part.part),
        };
        let buy = if part.buy.is_empty() {
            // A part at several values takes several rows and counts once.
            if !unlinked_ids.contains(&part.part.as_str()) {
                unlinked_ids.push(&part.part);
                unlinked += 1;
            }
            match &part.search {
                Some(words) => format!("no link yet, search for {}", cell(words)),
                None => "no link yet".to_string(),
            }
        } else {
            part.buy
                .iter()
                .map(|b| {
                    let example = match &b.shows {
                        Some(shows) => format!(", shows {}", cell(shows)),
                        None if part.buy_example => ", an example value".to_string(),
                        None => String::new(),
                    };
                    format!(
                        "[{}]({}){example}, checked {}",
                        cell(&b.seller),
                        b.url,
                        b.checked
                    )
                })
                .collect::<Vec<_>>()
                .join("; ")
        };
        let _ = writeln!(
            text,
            "| {} | {title} | {} | {} | {buy} |",
            part.refs.len(),
            value_text(&part.values),
            refs(&part.refs)
        );
    }
    let mut own = 0;
    let mut more = "";
    for jumpers in &sheet.jumpers {
        match jumpers.ends {
            Some([from, to]) => {
                more = "more ";
                let _ = writeln!(
                    text,
                    "| {} | Jumper wire, {from} to {to} |  | the scene's wires | any colour |",
                    jumpers.qty
                );
            }
            None => own += jumpers.qty,
        }
    }
    text.push_str("\n");
    if own > 0 {
        let run = if own == 1 {
            format!("1 {more}wire runs")
        } else {
            format!("{own} {more}wires run")
        };
        let _ = writeln!(
            text,
            "{run} from a part's own lead or terminal, which may need no jumper."
        );
    }
    let _ = writeln!(
        text,
        "Each part inside a board or a module comes with it. A link was a seller's page on the day it was checked; check the stock and the part number before you order."
    );
    if sheet.parts.iter().any(|part| part.buy_example) {
        let _ = writeln!(
            text,
            "A part with a value takes a row for each value the scene writes. Its link shows the part at one value, as an example, so order the value in the row."
        );
    }
    if unlinked > 0 {
        let has = if unlinked == 1 {
            "part has"
        } else {
            "parts have"
        };
        let _ = writeln!(
            text,
            "{unlinked} {has} no link yet. Search a shop for the words in the row."
        );
    }
}

fn wiring_text(text: &mut Text, sheet: &Sheet) {
    let _ = writeln!(text, "## Wiring\n");
    let _ = writeln!(text, "| Part | Where |");
    let _ = writeln!(text, "| --- | --- |");
    for placed in &sheet.placed {
        let marks = (placed.marks.iter())
            .map(|mark| format!("; {} is the {}", mark.pin, mark.mark))
            .collect::<String>();
        let place = place_text(&placed.at);
        let _ = writeln!(text, "| `{}` | {place}{marks} |", placed.r#ref);
    }
    text.push_str("\n");
    let (wires, touching) = sheet.split_wires();
    if !touching.is_empty() {
        let _ = writeln!(text, "Touching with no wire to run:\n");
        for (_, touch) in touching {
            let _ = writeln!(text, "- `{}` touches `{}`", touch.from, touch.to);
        }
        text.push_str("\n");
    }
    if wires.is_empty() {
        let _ = writeln!(text, "The scene runs no wires.");
        return;
    }
    let _ = writeln!(text, "| From | To | Colour | Net | Pins at each end |");
    let _ = writeln!(text, "| --- | --- | --- | --- | --- |");
    for (_, wire) in wires {
        let _ = writeln!(
            text,
            "| `{}` | `{}` | {} | {} | {} to {} |",
            wire.from,
            wire.to,
            wire.color.as_deref().map(cell).unwrap_or_default(),
            wire.net.as_deref().unwrap_or(""),
            pins_text(&wire.from_pins),
            pins_text(&wire.to_pins)
        );
    }
    text.push_str("\n");
    let _ = writeln!(
        text,
        "A hole joins the pins seated in its strip, and \"no pin\" means none is. `orbe check --nets` lists every net with its pins."
    );
}

fn power_text(text: &mut Text, sheet: &Sheet, warnings: &[Diagnostic]) {
    let _ = writeln!(text, "## Power\n");
    if sheet.supplies.is_empty() {
        if warnings.iter().any(|w| w.code == Code::NoSupply) {
            let _ = writeln!(
                text,
                "No part in the scene supplies the build, and `orbe check` warns that a board has no supply."
            );
        } else {
            let _ = writeln!(
                text,
                "No part in the scene is a supply of its own, so each board's supply is inside it. `orbe part <id>` says how the board is powered."
            );
        }
        return;
    }
    let titles = titles(sheet);
    let _ = writeln!(text, "| Supply | Voltage | Rated | Feeds |");
    let _ = writeln!(text, "| --- | --- | --- | --- |");
    for supply in &sheet.supplies {
        let title = titles
            .get(supply.part.as_str())
            .map_or_else(|| supply.part.clone(), |t| cell(t));
        let feeds = supply
            .feeds
            .iter()
            .map(|feed| {
                if let Some(into) = &feed.into {
                    // The pins it feeds are inside the board it plugs into.
                    format!("`{}` into `{into}`", feed.pin)
                } else if feed.pins.is_empty() {
                    format!("`{}` (net {})", feed.pin, feed.net)
                } else {
                    format!("`{}` (net {}) to {}", feed.pin, feed.net, refs(&feed.pins))
                }
            })
            .collect::<Vec<_>>()
            .join("; ");
        let _ = writeln!(
            text,
            "| `{}`, {title} | {} | {} | {} |",
            supply.r#ref,
            supply.volts.map(volts).unwrap_or_else(|| "varies".into()),
            supply
                .rated_amps
                .map(orbe_session::current)
                .unwrap_or_else(|| "unrated".into()),
            if feeds.is_empty() {
                "nothing".into()
            } else {
                feeds
            }
        );
    }
    text.push_str("\n");
    let reads: Vec<String> = sheet
        .supplies
        .iter()
        .map(|s| format!("`orbe get {}`", s.current))
        .collect();
    let _ = writeln!(
        text,
        "Ground is net {}. In a session, {} reads the current a supply gives; a source's current reads negative while it supplies.",
        sheet.ground,
        reads.join(" or ")
    );
}

/// The record's list under `key`, `bench` or `near`, empty when there is none.
fn listed<'a>(record: &'a Value, key: &str) -> &'a [Value] {
    record[key].as_array().map_or(&[], Vec::as_slice)
}

/// What the last test run simplified that a run of the scene does not, naming the tests it ran.
fn tested_only<'a>(record: &'a Value, simplified: &[String]) -> Vec<&'a str> {
    (listed(record, "not_checked").iter())
        .filter_map(Value::as_str)
        .filter(|note| !simplified.iter().any(|s| s == note))
        .collect()
}

/// What a run of the scene simplifies, so orbe does not check it, then what the last test run
/// simplified beyond that, naming the tests it ran.
fn simplified_text(text: &mut Text, record: &Value, simplified: &[String]) {
    if !simplified.is_empty() {
        let _ = writeln!(
            text,
            "A run of this scene simplifies these, so orbe does not check them:\n"
        );
        for note in simplified {
            let _ = writeln!(text, "- {note}");
        }
        text.push_str("\n");
    }
    let tested = tested_only(record, simplified);
    if tested.is_empty() {
        return;
    }
    let tests: Vec<&str> = listed(record, "tests")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let _ = writeln!(
        text,
        "The last `orbe test`, of {}, also ran these simplified, so it did not check them:\n",
        tests.join(", ")
    );
    for note in tested {
        let _ = writeln!(text, "- {note}");
    }
    text.push_str("\n");
}

/// The margin warnings and near readings of the last test run, each with its fix, its odds and
/// its first sign, then each fix part the build places.
fn tested_text(text: &mut Text, sheet: &Sheet, record: &Value) {
    let bench = listed(record, "bench");
    let near = listed(record, "near");
    if !bench.is_empty() || !near.is_empty() {
        let _ = writeln!(
            text,
            "The last `orbe test` ran these outside the part's guarantee, or close to a limit. The real part may differ:\n"
        );
    }
    for warning in bench {
        let margin = &warning["margin"];
        let said = format!(
            "warning[{}] {}",
            warning["code"].as_str().unwrap_or_default(),
            warning["message"].as_str().unwrap_or_default()
        );
        // The verdict that opens a whole sheet says it first.
        let told = text.found().iter().any(|found| found.brief.contains(&said));
        text.push_str("- ");
        if told {
            text.push_str(&said);
        } else {
            text.push(&Text::finding(Rank::Margin, said.as_str(), said.as_str()));
        }
        text.push_str("\n");
        if margin.is_object() {
            let _ = writeln!(text, "  - Fix: {}", orbe_session::fix_text(margin));
            let _ = writeln!(
                text,
                "  - Odds: {}.",
                margin["odds"]
                    .as_str()
                    .unwrap_or(orbe_session::NO_ODDS)
                    .trim_end_matches('.')
            );
            let _ = writeln!(
                text,
                "  - First sign: {}",
                margin["first_sign"].as_str().unwrap_or_default()
            );
        }
    }
    for read in near {
        let _ = writeln!(
            text,
            "- near {}",
            read["message"].as_str().unwrap_or_default()
        );
        let _ = writeln!(
            text,
            "  - Fix: {}",
            read["fix"].as_str().unwrap_or_default()
        );
    }
    if !bench.is_empty() || !near.is_empty() {
        text.push_str("\n");
    }
    let kept = kept(sheet, bench);
    if !kept.is_empty() {
        let _ = writeln!(text, "These parts keep the build in spec:\n");
        for keeps in kept {
            let held: Vec<String> = keeps
                .keeps
                .iter()
                .map(|kept| format!("`{}` {}", kept.r#ref, and(&kept.pins)))
                .collect();
            let _ = writeln!(
                text,
                "- {} ({}) keeps {} in spec. {} The shortcut leaves it out, and orbe then warns `{}`.",
                refs(&keeps.refs),
                keeps.part,
                held.join(", "),
                keeps.fix,
                keeps.warning
            );
        }
        text.push_str("\n");
    }
}

/// Each fix part the build places, with only the pins it carries that the last test run did
/// not warn on, and none left out of the list when no pin is left.
fn kept(sheet: &Sheet, bench: &[Value]) -> Vec<orbe_scene::Keeps> {
    sheet
        .keeps
        .iter()
        .filter_map(|keeps| {
            let mut keeps = keeps.clone();
            for kept in &mut keeps.keeps {
                let part = kept.r#ref.clone();
                kept.pins
                    .retain(|pin| !warned(bench, &keeps.warning, &part, pin));
            }
            keeps.keeps.retain(|kept| !kept.pins.is_empty());
            (!keeps.keeps.is_empty()).then_some(keeps)
        })
        .collect()
}

/// Whether the last test run warned `code` on `part`'s `pin`, so no fix part keeps it in
/// spec.
fn warned(bench: &[Value], code: &str, part: &str, pin: &str) -> bool {
    let name = format!("{part}.{pin}");
    bench.iter().any(|warning| {
        warning["code"] == code
            && warning["refs"].as_array().is_some_and(|refs| {
                refs.iter()
                    .filter_map(Value::as_str)
                    .any(|r| r.trim_start_matches('@') == name)
            })
    })
}

/// `DIN`, `DIN and CLK`, or `DIN, CLK and LOAD`.
fn and(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!(
            "{} and {last}",
            rest.iter()
                .map(|n| n.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn bench_text(
    text: &mut Text,
    sheet: &Sheet,
    warnings: &[Diagnostic],
    record: &Value,
    simplified: &[String],
) {
    let _ = writeln!(text, "## Check these on the bench\n");
    tested_text(text, sheet, record);
    simplified_text(text, record, simplified);
    let titles = titles(sheet);
    if !warnings.is_empty() {
        let _ = writeln!(
            text,
            "`orbe check` warns of these. Fix each one, or check it on the bench:\n"
        );
        for warning in crate::once(warnings) {
            text.push_str("- ");
            text.push(&warning.map(|part| part.replace('\n', "\n  ")));
            text.push_str("\n");
        }
        text.push_str("\n");
    }
    if sheet.network {
        let _ = writeln!(
            text,
            "The image you flash differs from the one tested in its Wi-Fi settings. Check that the board joins your network.\n"
        );
    }
    if sheet.bench.is_empty() {
        let _ = writeln!(
            text,
            "No part in the scene lists anything orbe does not simulate."
        );
        return;
    }
    let _ = writeln!(
        text,
        "orbe does not simulate these. Check each one on the real build.\n"
    );
    for part in &sheet.bench {
        let title = titles
            .get(part.part.as_str())
            .map_or_else(String::new, |t| format!(", {}", cell(t)));
        let _ = writeln!(text, "### {}{title}\n", refs(&part.refs));
        if let Some(why) = &part.not_simulated {
            let _ = writeln!(
                text,
                "- the whole part: The scene keeps it for drawing only, and orbe simulates none of it. {}",
                why.replace('\n', " ")
            );
        }
        for note in &part.notes {
            // A note that names its pins already needs no list after it.
            let pins = if note.pins.iter().all(|pin| note.what.contains(pin.as_str())) {
                String::new()
            } else {
                format!(" ({})", note.pins.join(", "))
            };
            let _ = writeln!(text, "- {}{pins}: {}", note.what, note.why);
        }
        if !part.inside.is_empty() {
            let _ = writeln!(
                text,
                "- The parts inside it list more, which `orbe part <id> --notes` prints: {}.",
                refs(&part.inside)
            );
        }
        text.push_str("\n");
    }
    // One blank line ends the section, as the others end.
    while text.as_str().ends_with("\n\n") {
        text.truncate(text.as_str().len() - 1);
    }
}

fn section_json(
    section: Section,
    sheet: &Sheet,
    warnings: &[Diagnostic],
    record: &Value,
    simplified: &[String],
) -> Value {
    match section {
        Section::Parts => json!(sheet.parts),
        Section::Wiring => {
            let (wires, touching) = sheet.split_wires();
            let list = |wires: Vec<_>| -> Value {
                wires
                    .into_iter()
                    .map(|(_, wire): (usize, &SheetWire)| json!(wire))
                    .collect()
            };
            json!({ "placed": sheet.placed, "wires": list(wires), "touching": list(touching) })
        }
        Section::Power => json!({ "ground": sheet.ground, "supplies": sheet.supplies }),
        Section::Bench => json!({
            "warnings": warnings.iter().map(crate::diagnostic_json).collect::<Vec<_>>(),
            "parts": sheet.bench,
            "flashed_differs": sheet.network,
            "margin": listed(record, "bench"),
            "near": listed(record, "near"),
            "not_checked": (simplified.iter().map(String::as_str))
                .chain(tested_only(record, simplified))
                .collect::<Vec<_>>(),
            "keeps": kept(sheet, listed(record, "bench")),
        }),
    }
}
