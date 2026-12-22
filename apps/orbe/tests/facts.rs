//! `orbe facts`, `orbe draw` and `orbe pack`: the facts of every Block rebuild its circuit, the
//! words a builder needs are in them, and a picture shows what it was asked for.

#[path = "../../../packages/scene/tests/common/mod.rs"]
mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn orbe(dir: &Path, args: &[&str]) -> Run {
    let output = Command::new(env!("CARGO_BIN_EXE_orbe"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    Run {
        code: output.status.code().unwrap(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// What `orbe <args>` prints in the Block `block`.
fn printed(block: &str, args: &[&str]) -> String {
    let run = orbe(&common::repo().join("blocks").join(block), args);
    assert_eq!(run.code, 0, "{block}: {}{}", run.stdout, run.stderr);
    run.stdout
}

fn data(block: &str, args: &[&str]) -> Value {
    let value: Value = serde_json::from_str(&printed(block, args)).unwrap();
    assert_eq!(value["ok"], true, "{block}: {value}");
    value["data"].clone()
}

fn blocks() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(common::repo().join("blocks"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.join("scene.jsonc").is_file())
        .map(|path| path.file_name().unwrap().to_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

/// A circuit put together joint by joint.
#[derive(Default)]
struct Circuit {
    up: BTreeMap<String, String>,
    pins: BTreeSet<String>,
}

impl Circuit {
    fn root(&self, of: &str) -> String {
        let mut at = of;
        while let Some(up) = self.up.get(at) {
            at = up;
        }
        at.to_string()
    }

    fn join(&mut self, a: &str, b: &str) {
        let (a, b) = (self.root(a), self.root(b));
        if a != b {
            self.up.insert(a, b);
        }
    }
}

/// What a breadboard joins to the hole a text names, by the words a person reads: the five holes
/// of its half column, or its rail. `None` for a text that names no hole.
fn strip(hole: &str) -> Option<String> {
    if let Some((rail, column)) = hole.split_once(" rail at ") {
        column.parse::<u32>().ok()?;
        return Some(format!("{rail} rail"));
    }
    let (board, hole) = hole.rsplit_once(' ').unwrap_or(("", hole));
    let row = hole.chars().next()?;
    let column: u32 = hole[row.len_utf8()..].parse().ok()?;
    let half = match row {
        'a'..='e' => "a to e",
        'f'..='j' => "f to j",
        _ => return None,
    };
    Some(format!("{board} column {column}, {half}"))
}

/// The words before a hole's own, such as the `D13 in ` of `D13 in d1`, and each hole.
fn leg(text: &str) -> Option<(&str, Vec<&str>)> {
    let text = text.split(" (").next()?;
    let (pin, holes) = text.split_once(" in ")?;
    let holes: Vec<&str> = holes.split(" and ").collect();
    (holes.iter().all(|hole| strip(hole).is_some())).then_some((pin, holes))
}

/// Builds the circuit the text of `orbe facts` tells of, as someone with the page would.
fn build(text: &str) -> Circuit {
    let mut circuit = Circuit::default();
    let mut wires = 0;
    for line in text.lines() {
        let Some((name, rest)) = line.strip_prefix("  ").and_then(|l| l.split_once(": ")) else {
            continue;
        };
        if let Some((from, rest)) = rest.split_once(" to ").filter(|_| {
            let id = name.split(' ').next().unwrap();
            id.strip_prefix('w')
                .is_some_and(|n| n.parse::<u32>().is_ok())
        }) {
            wires += 1;
            let (to, _) = rest.split_once(", carries ").unwrap();
            let ends = [from, to].map(|end| {
                let end = end.split(" (").next().unwrap();
                strip(end).unwrap_or_else(|| {
                    assert!(end.contains('.'), "{line}");
                    circuit.pins.insert(end.to_string());
                    end.to_string()
                })
            });
            circuit.join(&ends[0], &ends[1]);
            continue;
        }
        if name.contains(' ') {
            continue;
        }
        // A sentence on which way the part faces may come before its legs.
        let legs = (rest.rsplit_once(". ")).map_or(rest, |(_, legs)| legs);
        for (pin, holes) in legs.split(", ").filter_map(leg) {
            let pin = format!("{name}.{pin}");
            for hole in holes {
                circuit.join(&pin, &strip(hole).unwrap());
            }
            circuit.pins.insert(pin);
        }
    }
    let said = text.lines().find_map(|l| l.strip_prefix("Wires, "));
    assert_eq!(said.map_or(0, |n| n.parse().unwrap()), wires, "{text}");
    circuit
}

/// Compares the circuit the facts of `block` tell of with the scene's own nets.
fn rebuild(block: &str) -> Result<usize, String> {
    let text = printed(block, &["facts"]);
    let built = build(&text);
    // A part whose legs differ says how to tell them apart. Makers mark the + of a buzzer and of
    // a bare motor in ways of their own.
    let mut title = "";
    for line in text.lines() {
        if !line.starts_with(' ') {
            title = line;
        } else if line.contains("orbe does not say what marks each")
            && !["buzzer", "motor"].iter().any(|own| title.contains(own))
        {
            return Err(format!(
                "{block}: {title} has legs to tell apart, and no `marks`"
            ));
        }
    }
    let nets = data(block, &["nets", "--json"]);
    // The lines of the boards parts plug into, and of the parts that plug into another part,
    // whose plug the facts tell of in words.
    let named = |line: &str| line.trim_start().split(": ").next().unwrap().to_string();
    let lines: Vec<&str> = text.lines().collect();
    let boards: BTreeSet<String> = (lines.windows(2))
        .filter(|two| two[1].starts_with("  Hold it with column 1"))
        .map(|two| named(two[0]))
        .collect();
    let plugged: BTreeSet<String> = (lines.iter())
        .filter(|line| line.contains(": plugs into ") || line.contains(": mounted on "))
        .map(|line| named(line))
        .collect();
    let mut net_of: BTreeMap<&str, &str> = BTreeMap::new();
    for net in nets["nets"].as_array().unwrap() {
        let pins: Vec<&str> = (net["pins"].as_array().unwrap().iter())
            .map(|pin| pin.as_str().unwrap())
            .filter(|pin| !boards.contains(pin.split('.').next().unwrap()))
            .collect();
        let parts: BTreeSet<&str> = pins.iter().map(|p| p.split('.').next().unwrap()).collect();
        for &pin in &pins {
            net_of.insert(pin, net["name"].as_str().unwrap());
        }
        // One pin of each part will do, since a board may join two of its own, as 5V and IOREF.
        for part in &parts {
            let told = pins
                .iter()
                .any(|pin| pin.split('.').next() == Some(*part) && built.pins.contains(*pin));
            if parts.len() > 1 && !plugged.contains(*part) && !told {
                let pin = pins
                    .iter()
                    .find(|pin| pin.split('.').next() == Some(*part))
                    .unwrap();
                return Err(format!("{block}: the facts do not say where {pin} goes"));
            }
        }
    }
    let known: Vec<(&String, String)> = (built.pins.iter())
        .map(|pin| (pin, built.root(pin)))
        .collect();
    for (i, (a, a_on)) in known.iter().enumerate() {
        let a_net = net_of.get(a.as_str());
        for (b, b_on) in &known[i + 1..] {
            let same = a_net.is_some() && a_net == net_of.get(b.as_str());
            if same != (a_on == b_on) {
                let how = if same { "joins" } else { "does not join" };
                return Err(format!(
                    "{block}: the scene {how} {a} and {b}, unlike the facts"
                ));
            }
        }
    }
    Ok(known.len())
}

#[test]
fn the_facts_of_every_block_rebuild_its_circuit() {
    let blocks = blocks();
    assert!(blocks.len() >= 42, "{blocks:?}");
    let wrong: Vec<String> = (common::in_parallel(&blocks, |block| match rebuild(block) {
        // The knob has its screen and its chip on one board, and no wire.
        Ok(0) if block != "knob-dial" => Some(format!("{block}: no pin")),
        Ok(_) => None,
        Err(error) => Some(error),
    })
    .into_iter())
    .flatten()
    .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same text with one hole off by one is another circuit, so the test above can fail.
#[test]
fn one_wrong_hole_is_another_circuit() {
    let text = printed("nano-shift-leds", &["facts"]);
    let right = build(&text);
    let wrong = build(&text.replace("r1: a in a32, b in a36", "r1: a in a32, b in a35"));
    assert_eq!(right.root("r1.b"), right.root("led1.anode"));
    assert_ne!(wrong.root("r1.b"), wrong.root("led1.anode"));
}

#[test]
fn the_facts_say_what_a_hand_needs() {
    let text = printed("nano-shift-leds", &["facts"]);
    for says in [
        "bottom + rail: nano.5V, used at columns 11 to 23",
        "bottom - rail: ground, used at columns 13 to 55, on both halves of the board",
        "top + rail: not used",
        "bands: red red brown gold with four, or red red black black brown with five",
        "u1: notch points toward column 1.",
        "nano: usb socket (usb-mini-b) points toward column 1.",
        "led1: anode in b36 (longer leg), cathode in b37 (shorter leg)",
        "w1 red: a12 (nano.5V) to bottom + rail at 11, carries nano.5V",
        "usb: 5 V, rated 500 mA, plugged into nano.usb",
        "sketch: firmware/shift/shift.ino",
        "--fqbn arduino:avr:nano --port <port> firmware/shift",
        "if the upload fails: ",
    ] {
        assert!(text.contains(says), "no `{says}`:\n{text}");
    }
    assert!(text.len() < 7000, "{} characters", text.len());
}

#[test]
fn the_facts_say_which_tab_is_live_and_when_a_link_shows_another_value() {
    let text = printed("nano-9v-regulator", &["facts"]);
    assert!(text.contains("reg's metal tab is live: "), "{text}");
    assert!(
        text.contains(", on ground. Keep it off other metal."),
        "{text}"
    );
    assert!(text.contains("The link shows 220 ohm, so order "), "{text}");
    let text = printed("nano-dc-motor-mosfet", &["facts"]);
    assert!(
        text.contains("q1's metal tab is live: it is joined to its drain pin, wired to "),
        "{text}"
    );
}

/// A project keeps the copy it added, so an older one says what it lacks and what brings it.
#[test]
fn an_older_copy_of_a_part_says_what_it_lacks() {
    let dir = tempfile::tempdir().unwrap();
    let block = dir.path().join("blocks/nano-button-led");
    let from = common::repo().join("blocks/nano-button-led");
    fs::create_dir_all(block.join("build")).unwrap();
    for file in ["scene.jsonc", "block.jsonc"] {
        fs::copy(from.join(file), block.join(file)).unwrap();
    }
    for file in fs::read_dir(from.join("build")).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), block.join("build").join(file.file_name())).unwrap();
    }
    common::link_parts(dir.path());
    for (part, key) in [
        ("breadboard-400", "\"rails\":"),
        ("nano-board", "\"load\":"),
    ] {
        let path = dir.path().join("parts").join(part).join("part.jsonc");
        let text = fs::read_to_string(&path).unwrap();
        let kept: Vec<&str> = (text.lines())
            .filter(|line| !line.trim_start().starts_with(key))
            .collect();
        assert!(kept.len() < text.lines().count(), "{part} has no {key}");
        // The file is a hard link to this repo's own.
        fs::remove_file(&path).unwrap();
        fs::write(&path, kept.join("\n")).unwrap();
    }
    let run = orbe(&block, &["facts"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    for says in [
        "Each of the rows W, X, Y, Z is a rail, and this copy of the part does not say which is + or -. `orbe update breadboard-400`",
        "this copy of `nano-board` does not say how a program goes into it. `orbe update nano-board`",
    ] {
        assert!(run.stdout.contains(says), "no `{says}`:\n{}", run.stdout);
    }
}

/// `orbe draw --json` in the Block `block`, into a folder of its own.
fn drawn(block: &str, args: &[&str]) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("a.png");
    let mut all = vec!["draw", "--json", "--out", out.to_str().unwrap()];
    all.extend_from_slice(args);
    let data = data(block, &all);
    assert!(fs::read(&out).unwrap().starts_with(b"\x89PNG"));
    data
}

fn strs(value: &Value) -> Vec<&str> {
    (value.as_array().unwrap().iter())
        .map(|v| v.as_str().unwrap())
        .collect()
}

fn texts(data: &Value) -> Vec<&str> {
    (data["labels"].as_array().unwrap().iter())
        .map(|label| label["text"].as_str().unwrap())
        .collect()
}

#[test]
fn a_picture_shows_what_it_names_and_says_the_rest() {
    let data = drawn(
        "nano-shift-leds",
        &["--show", "led1-led3,u1.VCC", "--fade", "r1-r8"],
    );
    let legs = data["legs"].as_array().unwrap();
    assert!(
        legs.iter()
            .any(|l| l["ref"] == "led3" && l["hole"] == "bb.b42")
    );
    assert!(texts(&data).contains(&"b36 longer"), "{data}");
    assert!(texts(&data).contains(&"f18"), "{data}");
    assert_eq!(strs(&data["faded"]).len(), 8);
    assert!(strs(&data["left_out"]).contains(&"nano"));
}

#[test]
fn wire_numbers_start_where_asked_and_sit_at_both_ends() {
    let args = ["--show", "w4-w6", "--number", "w4-w6", "--number-from", "9"];
    let data = drawn("nano-shift-leds", &args);
    let mut texts = texts(&data);
    texts.sort();
    assert_eq!(texts, ["10", "10", "11", "11", "9", "9"]);
}

#[test]
fn a_wire_under_another_is_named_with_the_one_over_it() {
    let args = ["--show", "w8,w9", "--no-labels"];
    let hidden = drawn("nano-shift-leds", &args)["hidden"].clone();
    assert_eq!(hidden[0]["wire"], "w8", "{hidden}");
    assert_eq!(hidden[0]["by"], "w9", "{hidden}");
    let alone = drawn("nano-shift-leds", &["--show", "w8", "--no-labels"]);
    assert_eq!(alone["hidden"].as_array().unwrap().len(), 0, "{alone}");
}

/// A crop puts the same two holes further apart in the picture.
#[test]
fn a_crop_is_a_close_picture() {
    let apart = |args: &[&str]| {
        let mut all = vec!["--show", "led1"];
        all.extend_from_slice(args);
        let data = drawn("nano-shift-leds", &all);
        let at = |text: &str| {
            let label = (data["labels"].as_array().unwrap().iter())
                .find(|label| label["text"] == text)
                .unwrap_or_else(|| panic!("no {text}: {data}"));
            label["at"][0].as_f64().unwrap()
        };
        at("b37 shorter") - at("b36 longer")
    };
    assert!(apart(&["--crop", "led1"]) > 1.4 * apart(&[]));
}

#[test]
fn a_name_the_scene_lacks_stops_the_picture() {
    let dir = common::repo().join("blocks/nano-button-led");
    let out = tempfile::tempdir().unwrap();
    let out = out.path().join("a.png");
    let out = out.to_str().unwrap();
    for (flag, name, says) in [
        ("--show", "led7", "the scene has no part or wire `led7`"),
        ("--show", "led1-r1", "`led1-r1` is no run of names"),
        ("--show", "led1.gate", "no leg `led1.gate`"),
        ("--show", "bb.k3", "the board `bb` has no hole `k3`"),
        ("--fade", "rest", "`rest` in --fade needs a --show"),
    ] {
        let run = orbe(&dir, &["draw", "--out", out, flag, name]);
        assert_eq!(run.code, 2, "{name}: {}{}", run.stdout, run.stderr);
        assert!(run.stderr.contains(says), "{name}: {}", run.stderr);
        assert!(!Path::new(out).exists());
    }
}

#[test]
fn a_first_page_packs_into_one_file() {
    let dir = tempfile::tempdir().unwrap();
    let start = orbe(dir.path(), &["pack", "--start", "page"]);
    assert_eq!(start.code, 0, "{}{}", start.stdout, start.stderr);
    let run = orbe(dir.path(), &["pack", "page/page.html", "--out", "one.html"]);
    assert_eq!(run.code, 3, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("PICTURE.png"), "{}", run.stderr);
    assert!(!dir.path().join("one.html").exists());

    fs::write(
        dir.path().join("page/PICTURE.png"),
        b"\x89PNG\r\n\x1a\npicture",
    )
    .unwrap();
    let run = orbe(dir.path(), &["pack", "page/page.html", "--out", "one.html"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let one = fs::read_to_string(dir.path().join("one.html")).unwrap();
    for gone in ["style.css\"", "PICTURE.png", "<link", "<!--", "http"] {
        assert!(!one.contains(gone), "{gone}");
    }
    assert!(one.contains("data:image/png;base64,"));

    // A page someone wrote is never written over, by --start or by its own packing.
    let again = orbe(dir.path(), &["pack", "--start", "page"]);
    assert_eq!(again.code, 3, "{}{}", again.stdout, again.stderr);
    let own = orbe(
        dir.path(),
        &["pack", "page/page.html", "--out", "page/page.html"],
    );
    assert_eq!(own.code, 3, "{}{}", own.stdout, own.stderr);
}
