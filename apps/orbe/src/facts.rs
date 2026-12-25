//! `orbe facts`: what a hand needs to build the scene, each fact by the scene's own names.
//! Every part with the hole of each leg and what tells its legs apart, every wire with both
//! ends and its colour, the rails, the power, and how to load the program. It orders no step.
//! `orbe draw` takes the same names, and `--json` carries the same facts.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use orbe_scene::{
    Board, Facts, Files, Leg, PartRow, Program, Shop, Sits, Text, Use, Way, WireSide,
};
use serde_json::json;

pub(crate) fn facts(scene: &Path, out: Option<&Path>, json: bool) -> ExitCode {
    if let Some(exit) = crate::no_scene(scene, json) {
        return exit;
    }
    let facts = match orbe_scene::facts(&Files::disk(), scene) {
        Ok(facts) => facts,
        Err(errors) => return crate::invalid(scene, errors, json),
    };
    let verdict = crate::verdict::last(scene);
    let sketches: Vec<Option<Sketch>> = (facts.programs.iter())
        .map(|program| Sketch::find(scene, program))
        .collect();
    if json {
        let mut data = json!(facts);
        data["scene"] = json!(scene.display().to_string());
        data["verdict"] = json!(verdict);
        data["test_network"] = json!(facts.sheet.network);
        for (program, sketch) in data["programs"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .zip(&sketches)
        {
            if let Some(sketch) = sketch {
                program["sketch"] = json!(sketch.shown);
                program["includes"] = json!(sketch.includes);
            }
        }
        crate::print_json(&json!({ "ok": true, "data": data }));
    } else {
        let text = text(scene, &facts, &verdict, &sketches);
        match out {
            Some(file) => return crate::out::to_file(&text, file),
            None => crate::out::text(&text),
        }
    }
    ExitCode::SUCCESS
}

/// The Arduino sketch a built image came from: `firmware/<name>/<name>.ino` or
/// `<name>/<name>.ino` beside the scene, for `<name>.ino.hex` or `<name>.ino.bin`.
struct Sketch {
    shown: String,
    /// The headers it includes, which name its libraries.
    includes: Vec<String>,
    folder: String,
    /// It takes the maker's Wi-Fi settings only when built with this flag, as the wifi skill
    /// shows.
    flash_flag: bool,
}

impl Sketch {
    fn find(scene: &Path, program: &Program) -> Option<Sketch> {
        let beside = scene.parent().unwrap_or(Path::new(""));
        let image = program.files.values().find_map(|path| {
            let name = Path::new(path).file_name()?.to_str()?;
            name.strip_suffix(".ino.hex")
                .or_else(|| name.strip_suffix(".ino.bin"))
                .map(str::to_string)
        });
        let name = image?;
        let folder = [format!("firmware/{name}"), name.clone()]
            .into_iter()
            .find(|folder| beside.join(folder).join(format!("{name}.ino")).is_file())?;
        let shown = format!("{folder}/{name}.ino");
        let code = fs::read_to_string(beside.join(&shown)).unwrap_or_default();
        let includes = (code.lines())
            .filter_map(|line| {
                let rest = line.trim().strip_prefix('#')?.trim_start();
                let rest = rest.strip_prefix("include")?.trim_start();
                Some(rest.strip_prefix('<')?.split_once('>')?.0.to_string())
            })
            .collect();
        Some(Sketch {
            flash_flag: code.contains("ORBE_FLASH"),
            shown,
            includes,
            folder,
        })
    }
}

fn text(scene: &Path, facts: &Facts, verdict: &[String], sketches: &[Option<Sketch>]) -> Text {
    let mut said = Text::default();
    let _ = writeln!(said, "{}", scene.display());
    for line in verdict {
        said.push_str("  ");
        said.push(&crate::verdict::marked(line));
        said.push_str("\n");
    }
    let mut out = String::new();
    for board in &facts.boards {
        board_text(&mut out, board);
    }
    for row in &facts.parts {
        row_text(&mut out, row);
    }
    wires_text(&mut out, facts);
    power_text(&mut out, facts);
    for (program, sketch) in facts.programs.iter().zip(sketches) {
        let part = (facts.parts.iter())
            .find(|row| row.uses.iter().any(|part| part.r#ref == program.r#ref))
            .map_or("", |row| row.part.as_str());
        program_text(
            &mut out,
            part,
            program,
            sketch.as_ref(),
            facts.sheet.network,
        );
    }
    let look: Vec<(&PartRow, &orbe_scene::Look)> = (facts.parts.iter())
        .flat_map(|row| row.look.iter().map(move |look| (row, look)))
        .collect();
    if !look.is_empty() {
        out.push_str("\nLook at the real part before you wire it\n");
        for (row, look) in look {
            let refs: Vec<&str> = row.uses.iter().map(|u| u.r#ref.as_str()).collect();
            let _ = writeln!(out, "  {}: {}. {}", refs.join(", "), look.what, look.why);
        }
    }
    out.push_str("\n`orbe part <id> --notes` prints the notes of a part in full.\n");
    // A scene of one part has nothing to wire it to.
    if !(facts.wires.is_empty() && facts.touching.is_empty()) && !facts.wired_to_nothing.is_empty()
    {
        let _ = writeln!(
            out,
            "Wired to no other part: {}",
            facts.wired_to_nothing.join(", ")
        );
    }
    said.push_str(&out);
    said
}

fn board_text(out: &mut String, board: &Board) {
    let title = board.title.as_deref().unwrap_or(&board.part);
    let _ = writeln!(out, "\n{}: {title} ({})", board.r#ref, board.part);
    let runs: Vec<String> = (board.joined.iter())
        .map(|[first, last]| format!("{first} to {last}"))
        .collect();
    let _ = writeln!(
        out,
        "  Hold it with column 1 on the left and row a at the bottom. In each column, holes {} are joined.",
        runs.join(" are joined, and "),
    );
    if board.turn != 0.0 {
        let _ = writeln!(
            out,
            "  The scene and its pictures turn it by {} degrees.",
            board.turn
        );
    }
    if !board.rails_without_sign.is_empty() {
        let lacks = lacks(&board.part, "`rails` under `holes`", "which is + or -");
        let _ = writeln!(
            out,
            "  Each of the rows {} is a rail. {lacks}.",
            board.rails_without_sign.join(", "),
        );
    }
    for rail in &board.rails {
        let (Some(first), Some(last)) = (rail.used.first(), rail.used.last()) else {
            let _ = writeln!(out, "  {}: not used", rail.say);
            continue;
        };
        let columns = if first == last {
            format!("column {first}")
        } else {
            format!("columns {first} to {last}")
        };
        let halves = if rail.both_halves {
            ", on both halves of the board"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "  {}: {}, used at {columns}{halves}",
            rail.say,
            or_nothing(&rail.carries),
        );
    }
    shops_text(out, &board.buy, None);
}

/// What to say of a `part` file without the field `key`, which tells `what`. A project's own part
/// has no newer copy to fetch.
fn lacks(part: &str, key: &str, what: &str) -> String {
    if part.contains('/') {
        format!("`{part}` has no {key}, which says {what}")
    } else {
        format!(
            "This copy of `{part}` does not say {what}. `orbe update {part}` writes a newer copy when there is one"
        )
    }
}

fn or_nothing(carries: &str) -> &str {
    if carries.is_empty() {
        "no part's pin"
    } else {
        carries
    }
}

fn row_text(out: &mut String, row: &PartRow) {
    let title = row.title.as_deref().unwrap_or(&row.part);
    let value = (row.value.as_ref())
        .map(|value| format!(", {value}"))
        .unwrap_or_default();
    let count = match row.uses.len() {
        1 => String::new(),
        n => format!(", {n} of them"),
    };
    let _ = writeln!(out, "\n{title}{value} ({}){count}", row.part);
    if let Some(bands) = &row.bands {
        let words: Vec<String> = [(&bands.four, "four"), (&bands.five, "five")]
            .into_iter()
            .filter_map(|(bands, many)| Some(format!("{} with {many}", bands.as_ref()?)))
            .collect();
        if !words.is_empty() {
            let _ = writeln!(out, "  bands: {}", words.join(", or "));
        }
    }
    let on_board = row.uses.iter().any(|u| !u.legs.is_empty());
    let way = match row.way_round {
        Way::Either => "either way round is right",
        Way::One if row.legs_look_alike => {
            "its two pins differ, and orbe does not say what marks each on the real part"
        }
        Way::One => "one way round only",
        Way::Reverses if row.legs_look_alike => {
            "swapping its two wires only turns it the other way, and orbe does not say what marks each on the real part"
        }
        Way::Reverses => "swapping its two wires only turns it the other way",
        Way::HalfTurn => "half a turn makes no difference, a quarter turn does",
        Way::Unknown => "orbe does not say what marks its front, so go by the pin names",
    };
    if on_board || !matches!(row.way_round, Way::Unknown) {
        let _ = writeln!(out, "  {way}");
    }
    let _ = writeln!(out, "  notes: {}", notes(row));
    shops_text(out, &row.buy, row.value.as_deref());
    for part in &row.uses {
        use_text(out, part);
    }
}

/// What a part's notes are about.
fn notes(row: &PartRow) -> String {
    match (row.notes.is_empty(), row.notes_inside.is_empty()) {
        (true, true) => "none".into(),
        (true, false) => format!("only on parts inside it, {}", row.notes_inside.join(", ")),
        _ => row.notes.join("; "),
    }
}

fn shops_text(out: &mut String, shops: &[Shop], value: Option<&str>) {
    for shop in shops {
        let _ = write!(
            out,
            "  shop: {} {} (checked {})",
            shop.seller, shop.url, shop.checked
        );
        if let (Some(shows), Some(value)) = (&shop.shows, value) {
            let _ = write!(out, ". The link shows {shows}, so order {value} instead");
        }
        out.push('\n');
    }
}

/// The words for what is printed beside a socket, and `after` them.
fn marked(mark: Option<&str>, after: &str) -> String {
    mark.map_or_else(String::new, |mark| format!(", marked {mark}{after}"))
}

fn use_text(out: &mut String, part: &Use) {
    let mut words: Vec<String> = Vec::new();
    match &part.sits {
        Sits::PlugsInto { into, mark } => {
            words.push(format!("plugs into {into}{}", marked(mark.as_deref(), "")));
        }
        Sits::Touches => words.push("in no board, and touches what `Touching` lists".into()),
        Sits::Mounted { on } => words.push(format!("mounted on {on}")),
        Sits::Loose => words.push("in no board".into()),
        Sits::Board => {}
    }
    words.extend((part.faces.iter()).map(|face| {
        let mark = marked(face.mark.as_deref(), ",");
        format!("{}{mark} points {}", face.what, face.points)
    }));
    words.extend((part.marks.iter()).map(|mark| format!("{} is the {}", mark.pin, mark.mark)));
    if part.pins_unmarked {
        let which = if part.marks.is_empty() { "" } else { "other " };
        words.push(format!(
            "orbe does not say what marks its {which}pins on the real part"
        ));
    }
    if let Some(why) = &part.not_simulated {
        words.push(format!("not simulated: {}", why.trim_end_matches('.')));
    }
    if part.legs.is_empty() {
        let _ = writeln!(out, "  {}: {}", part.r#ref, words.join("; "));
        return;
    }
    let mut legs: Vec<(&str, Vec<&Leg>)> = Vec::new();
    for leg in &part.legs {
        match legs.iter_mut().find(|(pin, _)| *pin == leg.pin) {
            Some((_, on)) => on.push(leg),
            None => legs.push((&leg.pin, vec![leg])),
        }
    }
    let legs: Vec<String> = (legs.iter())
        .map(|(pin, on)| {
            let holes: Vec<&str> = on.iter().map(|leg| leg.say.as_str()).collect();
            let mark = (on.iter().find_map(|leg| leg.mark.as_ref()))
                .map(|mark| format!(" ({mark})"))
                .unwrap_or_default();
            format!("{pin} in {}{mark}", holes.join(" and "))
        })
        .collect();
    let words = if words.is_empty() {
        String::new()
    } else {
        format!("{}. ", words.join("; "))
    };
    let _ = writeln!(out, "  {}: {words}{}", part.r#ref, legs.join(", "));
}

fn wires_text(out: &mut String, facts: &Facts) {
    let end = |side: &WireSide| {
        let rail = facts.boards.iter().flat_map(|b| &b.rails);
        let on_rail = rail.into_iter().any(|r| side.say.starts_with(&r.say));
        let own = side.pins.contains(&side.say);
        if on_rail || own || side.pins.is_empty() {
            side.say.clone()
        } else {
            format!("{} ({})", side.say, side.pins.join(", "))
        }
    };
    if !facts.touching.is_empty() {
        let _ = writeln!(out, "\nTouching with no wire, {}", facts.touching.len());
    }
    for touch in &facts.touching {
        let _ = writeln!(
            out,
            "  {} touches {}, carries {}",
            end(&touch.from),
            end(&touch.to),
            or_nothing(&touch.carries),
        );
    }
    if facts.wires.is_empty() {
        return;
    }
    let _ = writeln!(out, "\nWires, {}", facts.wires.len());
    for wire in &facts.wires {
        let _ = writeln!(
            out,
            "  {} {}: {} to {}, carries {}",
            wire.id,
            wire.colour,
            end(&wire.from),
            end(&wire.to),
            or_nothing(&wire.carries),
        );
    }
    let mut jumpers: BTreeMap<String, Vec<(&str, usize)>> = BTreeMap::new();
    let mut own = Vec::new();
    for wire in &facts.wires {
        let (Some(from), Some(to)) = (wire.from.takes, wire.to.takes) else {
            own.push(wire.id.as_str());
            continue;
        };
        let mut ends = [from, to];
        ends.sort_unstable();
        let colours = jumpers.entry(ends.join(" to ")).or_default();
        match colours.iter_mut().find(|(c, _)| *c == wire.colour) {
            Some((_, n)) => *n += 1,
            None => colours.push((&wire.colour, 1)),
        }
    }
    for (ends, colours) in jumpers {
        let all: usize = colours.iter().map(|(_, n)| n).sum();
        let colours: Vec<String> = (colours.iter()).map(|(c, n)| format!("{n} {c}")).collect();
        let _ = writeln!(out, "  jumpers, {ends}: {all}, {}", colours.join(", "));
    }
    if !own.is_empty() {
        let _ = writeln!(
            out,
            "  on a part's own lead or terminal at one end, so perhaps no jumper: {}",
            own.join(", ")
        );
    }
}

fn power_text(out: &mut String, facts: &Facts) {
    out.push_str("\nPower\n");
    for supply in &facts.supplies {
        let volts = (supply.volts).map_or("a voltage that changes".into(), |v| format!("{v} V"));
        let amps = (supply.rated_amps)
            .map(|a| format!(", rated {}", orbe_session::current(a)))
            .unwrap_or_default();
        let into = (supply.into.as_ref())
            .map(|into| format!(", plugged into {into}"))
            .unwrap_or_default();
        let _ = write!(out, "  {}: {volts}{amps}{into}", supply.r#ref);
        let fed: Vec<&str> = (supply.feeds.iter())
            .flat_map(|net| net.pins.iter().map(String::as_str))
            .collect();
        if !fed.is_empty() {
            let _ = write!(out, ", feeds {}", fed.join(", "));
        }
        out.push('\n');
    }
    if facts.supplies.is_empty() {
        out.push_str("  no supply in the scene\n");
    }
    let _ = writeln!(out, "  ground: {}", facts.ground.pins.join(", "));
    for tab in &facts.tabs {
        let on = if tab.carries == "ground" {
            ", on ground".into()
        } else if tab.pins.is_empty() {
            String::new()
        } else {
            format!(", wired to {}", tab.pins.join(", "))
        };
        let _ = writeln!(
            out,
            "  {}'s metal tab is live: it is joined to its {} pin{on}. Keep it off other metal.",
            tab.r#ref, tab.pin
        );
    }
}

fn program_text(
    out: &mut String,
    part: &str,
    program: &Program,
    sketch: Option<&Sketch>,
    network: bool,
) {
    let files: Vec<String> = (program.files.iter())
        .map(|(param, path)| format!("{param} {path}"))
        .collect();
    let _ = writeln!(out, "\nProgram of {}: {}", program.r#ref, files.join(", "));
    let Some(load) = &program.load else {
        let _ = writeln!(
            out,
            "  {}",
            lacks(part, "`load`", "how a program goes into it")
        );
        return;
    };
    if let Some(sketch) = sketch {
        let _ = writeln!(out, "  sketch: {}", sketch.shown);
        if !sketch.includes.is_empty() {
            let _ = writeln!(out, "  it includes: {}", sketch.includes.join(", "));
        }
        let _ = writeln!(
            out,
            "  from the Arduino IDE: open the sketch, pick the board \"{}\" and its port, then Upload",
            load.arduino_ide
        );
        let _ = writeln!(
            out,
            "  from a terminal: arduino-cli compile --upload --fqbn {} --port <port> {}",
            load.fqbn, sketch.folder
        );
        // The IDE's board menu does not carry what the FQBN sets after the board.
        if let Some(options) = load.fqbn.splitn(4, ':').nth(3) {
            let _ = writeln!(
                out,
                "  in the IDE's Tools menu, set what arduino-cli calls {}",
                options.replace(',', ", ")
            );
        }
    } else {
        let _ = writeln!(
            out,
            "  the Arduino IDE names the board \"{}\", and arduino-cli {}",
            load.arduino_ide, load.fqbn
        );
    }
    if network {
        out.push_str("  the scene's Wi-Fi is a test network, so the real board needs the maker's own settings\n");
        if sketch.is_some_and(|sketch| sketch.flash_flag) {
            out.push_str("  this sketch takes them when built with --build-property \"compiler.cpp.extra_flags=-DORBE_FLASH\"\n");
        }
    }
    if let Some(fix) = &load.if_it_fails {
        let _ = writeln!(out, "  if the upload fails: {fix}");
    }
}
