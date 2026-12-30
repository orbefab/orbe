//! The wiring section of `orbe sheet`, `orbe draw` and `orbe pack`: the facts of every Block
//! rebuild its circuit, the words a builder needs are in them, and a picture shows what it was
//! asked for.

use crate::common;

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

    /// Joins `from`, a hole or a pin, to the one `rest` starts with, before what it carries.
    fn joint(&mut self, from: &str, rest: &str) {
        let (to, _) = rest.split_once(", carries ").unwrap();
        let ends = [from, to].map(|end| {
            let end = end.split(" (").next().unwrap();
            strip(end).unwrap_or_else(|| {
                assert!(end.contains('.'), "{from} to {rest}");
                self.pins.insert(end.to_string());
                end.to_string()
            })
        });
        self.join(&ends[0], &ends[1]);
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

/// Builds the circuit the text of the wiring section tells of, as someone with the page would.
fn build(text: &str) -> Circuit {
    let mut circuit = Circuit::default();
    let mut wires = 0;
    for line in text.lines() {
        // A contact, as `r1.a touches bb1 a30, carries ground`.
        if let Some((from, rest)) = line
            .trim_start()
            .split_once(" touches ")
            .filter(|(from, _)| !from.contains(": "))
        {
            circuit.joint(from, rest);
            continue;
        }
        let Some((name, rest)) = line.strip_prefix("  ").and_then(|l| l.split_once(": ")) else {
            continue;
        };
        if let Some((from, rest)) = rest.split_once(" to ").filter(|_| {
            let id = name.split(' ').next().unwrap();
            id.strip_prefix('w')
                .is_some_and(|n| n.parse::<u32>().is_ok())
        }) {
            wires += 1;
            circuit.joint(from, rest);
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

/// Joins pairs of pins that a part's own traces join internally (such as `GND` and `E_MINUS` on
/// `hx711-module`, or `5V` and `IOREF` on `uno-board`).
fn join_part_internals(block: &str, built: &mut Circuit) {
    let dir = common::repo().join("blocks").join(block);
    let scene_text = fs::read_to_string(dir.join("scene.jsonc")).unwrap();
    let scene = orbe_scene::read_value(&scene_text).unwrap();
    let Some(parts) = scene.get("parts").and_then(Value::as_object) else {
        return;
    };
    let catalog = common::repo().join("parts");
    for (inst, entry) in parts {
        let Some(kind) = entry.get("type").and_then(Value::as_str) else {
            continue;
        };
        let path = if kind.starts_with("./") || kind.starts_with("../") {
            dir.join(kind).join("part.jsonc")
        } else {
            catalog.join(kind).join("part.jsonc")
        };
        let Ok(part_text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(part) = orbe_scene::read_value(&part_text) else {
            continue;
        };
        let Some(wires) = part.get("wires").and_then(Value::as_array) else {
            continue;
        };
        let mut inside = Circuit::default();
        if let Some(pins) = part.get("pins").and_then(Value::as_object) {
            for (name, target) in pins {
                if let Some(to) = target.as_str() {
                    inside.join(name, to);
                } else if let Some(list) = target.as_array() {
                    for to in list.iter().filter_map(Value::as_str) {
                        inside.join(name, to);
                    }
                }
            }
        }
        for wire in wires {
            let Some(ends) = wire.as_array() else {
                continue;
            };
            let (Some(a), Some(b)) = (
                ends.first().and_then(Value::as_str),
                ends.get(1).and_then(Value::as_str),
            ) else {
                continue;
            };
            inside.join(a, b);
        }
        let pins: Vec<String> = built
            .pins
            .iter()
            .filter_map(|p| p.strip_prefix(inst)?.strip_prefix('.').map(str::to_string))
            .collect();
        for (i, a) in pins.iter().enumerate() {
            let root = inside.root(a);
            for b in &pins[i + 1..] {
                if inside.root(b) == root {
                    built.join(&format!("{inst}.{a}"), &format!("{inst}.{b}"));
                }
            }
        }
    }
}

/// Compares the circuit the facts of `block` tell of with the scene's own nets.
fn rebuild(block: &str) -> Result<usize, String> {
    let text = printed(block, &["sheet", "--only", "wiring"]);
    let mut built = build(&text);
    join_part_internals(block, &mut built);
    // A part whose legs differ says how to tell them apart. Makers mark the + of a buzzer in ways
    // of their own, and swapping a motor's wires only turns it the other way.
    let mut title = "";
    for line in text.lines() {
        if !line.starts_with(' ') {
            title = line;
        } else if line.contains("orbe does not say what marks each")
            && !line.contains("only turns it the other way")
            && !title.contains("buzzer")
        {
            return Err(format!(
                "{block}: {title} has legs to tell apart, and no `marks`"
            ));
        }
    }
    let nets = data(block, &["check", "--nets", "--json"]);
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
    let blocks = common::block_ids();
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

#[test]
fn the_facts_say_what_a_hand_needs() {
    let text = printed("nano-shift-leds", &["sheet", "--only", "wiring"]);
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
fn out_writes_the_facts_whole_and_prints_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("facts.txt");
    let block = "nano-9v-regulator";
    let reply = printed(
        block,
        &["sheet", "--only", "wiring", "--out", file.to_str().unwrap()],
    );
    let whole = fs::read_to_string(&file).unwrap();
    let lines = whole.lines().count();
    assert_eq!(reply, format!("wrote {}, {lines} lines\n", file.display()));
    assert_eq!(whole, printed(block, &["sheet", "--only", "wiring"]));
}

#[test]
fn the_facts_say_which_tab_is_live_and_when_a_link_shows_another_value() {
    let text = printed("nano-9v-regulator", &["sheet", "--only", "wiring"]);
    assert!(text.contains("reg's metal tab is live: "), "{text}");
    assert!(
        text.contains(", on ground. Keep it off other metal."),
        "{text}"
    );
    assert!(text.contains("The link shows 220 ohm, so order "), "{text}");
    let text = printed("nano-dc-motor-mosfet", &["sheet", "--only", "wiring"]);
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
    let run = orbe(&block, &["sheet", "--only", "wiring"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    for says in [
        "Each of the rows W, X, Y, Z is a rail. This copy of `breadboard-400` does not say which is + or -. `orbe update breadboard-400`",
        "This copy of `nano-board` does not say how a program goes into it. `orbe update nano-board`",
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

/// A picture at an angle has room for the whole part, the far corner of its top too.
#[test]
fn a_tall_part_is_whole_at_an_angle() {
    for (block, part) in [("nano-servo-sweep", "servo"), ("nano-lcd-st7789", "lcd")] {
        let args = ["--view", "angle", "--crop", part, "--number", part];
        let data = drawn(block, &args);
        // The number points at the middle of the part's top, so half the top lies over it.
        let y = data["labels"][0]["at"][1].as_f64().unwrap();
        assert!(y > 200.0, "{part}: {data}");
    }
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
    for gone in [
        "style.css\"",
        "PICTURE.png",
        "<link",
        "<!--",
        "http:",
        "https:",
    ] {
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

/// A folder with this repo's parts, `scene` as its scene.jsonc, and no `orbe.jsonc`.
fn folder(scene: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
    dir
}

/// A resistor lies across two breadboards, each leg in a hole by a contact, and two jumpers.
const ACROSS: &str = r#"{
  "format": 4,
  "parts": {
    "bb1": { "type": "breadboard-400" },
    "bb2": { "type": "breadboard-400" },
    "bat": { "type": "battery-9v" },
    "r1": { "type": "resistor-axial", "resistance": "1k" },
  },
  "layout": {
    "bb1": { "at": [0, 0, 0] },
    "bb2": { "at": [83.82, 0, 0] },
    "bat": { "at": [-50, 0, 0] },
    "r1": { "at": [41.91, -13.97, 8.5] },
  },
  "ground": "bat.neg",
  "wires": [
    ["r1.a", "bb1.a30", { "kind": "contact" }],
    ["bat.pos", "bb1.e30"],
    ["r1.b", "bb2.a1", { "kind": "contact" }],
    ["bat.neg", "bb2.e1"],
  ],
}"#;

#[test]
fn a_contact_is_told_of_apart_from_the_wires() {
    let dir = folder(ACROSS);
    let text = orbe(dir.path(), &["sheet", "--only", "wiring"]).stdout;
    for says in [
        "Wires, 2\n  w2 orange: bat.pos to bb1 e30, carries 9 V from bat.pos\n  w4 yellow: ",
        "Touching with no wire, 2\n  r1.a touches bb1 a30, carries 9 V from bat.pos\n  r1.b touches bb2 a1, carries ground\n",
    ] {
        assert!(text.contains(says), "no `{says}`:\n{text}");
    }
    let built = build(&text);
    assert_eq!(built.root("r1.a"), built.root("bat.pos"));
    assert_eq!(built.root("r1.b"), built.root("bat.neg"));
    assert_ne!(built.root("r1.a"), built.root("r1.b"));

    let sheet = orbe(dir.path(), &["sheet", "--only", "wiring", "--json"]).stdout;
    let sheet: Value = serde_json::from_str(&sheet).unwrap();
    let from = |key: &str| -> Vec<Value> {
        let list = sheet["data"]["wiring"][key].as_array();
        list.into_iter()
            .flatten()
            .map(|w| w["from"].clone())
            .collect()
    };
    assert_eq!(from("wires"), ["bat.pos", "bat.neg"]);
    assert_eq!(from("touching"), ["r1.a", "r1.b"]);

    let run = orbe(dir.path(), &["draw", "--out", "a.png", "--number", "w1"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stderr
            .contains("`w1` is no wire to draw. r1.a touches bb1 a30"),
        "{}",
        run.stderr
    );
    // What it says it numbered is what the picture has.
    let run = orbe(
        dir.path(),
        &["draw", "--json", "--out", "a.png", "--number", "wires"],
    );
    let data: Value = serde_json::from_str(&run.stdout).unwrap();
    let data = &data["data"];
    assert_eq!(texts(data).len(), 4, "{data}");
    assert_eq!(data["wires"].as_array().unwrap().len(), 2, "{data}");
    assert_eq!(data["not_labelled"].as_array().unwrap().len(), 0, "{data}");
}

/// A knob turned round, on the rail of a regulator.
const TURNED: &str = r#"{
  "format": 4,
  "parts": {
    "bb": { "type": "breadboard-400" },
    "bat": { "type": "battery-9v" },
    "knob": { "type": "potentiometer-wh148", "resistance": "10k" },
    "reg": { "type": "lm7805-to220" },
  },
  "layout": {
    "bb": { "at": [0, 0, 0] },
    "bat": { "at": [-100, 0, 0] },
    "knob": { "on": { "a": "bb.a30" }, "rotate": [0, 0, 180] },
    "reg": { "on": { "IN": "bb.f5" } },
  },
  "ground": "bat.neg",
  "wires": [
    ["bat.pos", "bb.j5"], ["bat.neg", "bb.j6"], ["bb.j7", "bb.e30"], ["bat.neg", "bb.e26"],
  ],
}"#;

/// A regulator's rail goes by the regulator, whatever other pin is on it.
#[test]
fn a_rail_goes_by_its_regulator() {
    let text = orbe(folder(TURNED).path(), &["sheet", "--only", "wiring"]).stdout;
    assert!(
        text.contains("j7 (reg.OUT) to e30 (knob.a), carries reg.OUT"),
        "{text}"
    );
}

/// A knob's own left leg lies to the right when the knob is turned round, so no label says left.
#[test]
fn a_turned_knobs_label_names_no_side() {
    let dir = folder(TURNED);
    let args = ["draw", "--json", "--out", "a.png", "--show", "knob"];
    let data: Value = serde_json::from_str(&orbe(dir.path(), &args).stdout).unwrap();
    let mut labels = texts(&data["data"]);
    labels.sort_unstable();
    assert_eq!(labels, ["a26", "a28 middle", "a30"]);
}

/// Only a full-size board with each rail in one strip may have a cut the scene does not show.
#[test]
fn only_a_full_size_rail_in_one_piece_is_used_on_both_halves() {
    for block in ["devkitc-ds18b20", "nano-9v-regulator"] {
        let text = printed(block, &["sheet", "--only", "wiring"]);
        assert!(!text.contains("both halves"), "{block}:\n{text}");
    }
    // A full-size board whose file cuts one rail in two, used at both ends of its left half.
    let dir = folder(
        r#"{
          "format": 4,
          "parts": { "bb": { "type": "./split" }, "bat": { "type": "battery-9v" } },
          "layout": { "bb": { "at": [0, 0, 0] } },
          "ground": "bat.neg",
          "wires": [
            ["bat.pos", "bb.W3"], ["bb.W25", "bb.a10"],
            ["bat.neg", "bb.X3"], ["bb.X53", "bb.a41"],
          ],
        }"#,
    );
    common::copy_dir(
        &common::repo().join("parts/breadboard-830"),
        &dir.path().join("split"),
    );
    let path = dir.path().join("split/part.jsonc");
    let part = fs::read_to_string(&path).unwrap();
    let cut = part.replacen("\"W31\", \"W33\"", "\"W31\"], [\"W33\"", 1);
    assert_ne!(cut, part);
    fs::write(&path, cut).unwrap();
    let run = orbe(dir.path(), &["sheet", "--only", "wiring"]);
    for says in [
        "bottom + rail, columns 3 to 31: 9 V from bat.pos, used at columns 3 to 25\n",
        "bottom - rail: ground, used at columns 3 to 53, on both halves of the board\n",
    ] {
        assert!(run.stdout.contains(says), "{}{}", run.stdout, run.stderr);
    }
}

/// A part with no place and a part whose 3D file is wrong each say which it is.
#[test]
fn a_part_whose_3d_file_is_wrong_is_not_said_to_have_no_place() {
    let dir = folder(
        r#"{
          "format": 4,
          "parts": { "bat": { "type": "battery-9v" }, "r1": { "type": "./own", "resistance": "1k" } },
          "layout": { "bat": { "at": [0, 0, 0] }, "r1": { "at": [0, 60, 0] } },
          "ground": "bat.neg",
          "wires": [["bat.pos", "r1.a"], ["r1.b", "bat.neg"]],
        }"#,
    );
    let (from, own) = (
        dir.path().join("parts/resistor-axial"),
        dir.path().join("own"),
    );
    fs::create_dir(&own).unwrap();
    for file in ["part.jsonc", "resistor-axial.anchors.json"] {
        let text = fs::read_to_string(from.join(file)).unwrap();
        fs::write(own.join(file), text).unwrap();
    }
    fs::write(own.join("resistor-axial.glb"), "no model").unwrap();
    let run = orbe(dir.path(), &["draw", "--out", "a.png"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    for says in [
        "Not drawn, since a 3D file is wrong: r1\n",
        "@r1: own/resistor-axial.glb: ",
        "not a GLB",
    ] {
        assert!(run.stdout.contains(says), "no `{says}`:\n{}", run.stdout);
    }
    assert!(!run.stdout.contains("no place"), "{}", run.stdout);
    let run = orbe(dir.path(), &["draw", "--out", "b.png", "--show", "r1"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("not a GLB"), "{}", run.stderr);
    assert!(!run.stderr.contains("no place"), "{}", run.stderr);
}

/// A bare motor's two wires need no right way round, and a knob's three legs do.
#[test]
fn the_facts_tell_a_motors_wires_and_a_knobs_legs() {
    let text = printed("nano-dc-motor-mosfet", &["sheet", "--only", "wiring"]);
    let says = "swapping its two wires only turns it the other way";
    assert!(text.contains(says), "{text}");
    let dir = folder(
        r#"{
          "format": 4,
          "parts": {
            "bb": { "type": "breadboard-400" },
            "knob": { "type": "potentiometer-wh148", "resistance": "10k" },
          },
          "layout": { "bb": { "at": [0, 0, 0] }, "knob": { "on": { "a": "bb.j5" } } },
          "ground": "knob.b",
        }"#,
    );
    let run = orbe(dir.path(), &["sheet", "--only", "wiring"]);
    let says = "(left leg with the shaft toward you and the legs down), wiper in j7 (middle leg)";
    assert!(run.stdout.contains(says), "{}{}", run.stdout, run.stderr);
    // No part here has a note to look at, and the facts leave the heading out.
    assert!(
        !run.stdout.contains("Look at the real part"),
        "{}",
        run.stdout
    );
}

#[test]
fn a_picture_of_nothing_is_refused() {
    let dir = folder(
        r#"{ "format": 4, "parts": { "bat": { "type": "battery-9v" } }, "ground": "bat.neg" }"#,
    );
    for show in ["", "wires"] {
        let run = orbe(dir.path(), &["draw", "--out", "a.png", "--show", show]);
        assert_eq!(run.code, 2, "{show}: {}{}", run.stdout, run.stderr);
        assert!(run.stderr.contains("nothing to draw"), "{}", run.stderr);
        assert!(!dir.path().join("a.png").exists());
    }
}

/// `orbe update` knows catalog parts only, so a project's own file gets the field it lacks.
#[test]
fn a_projects_own_part_says_which_field_it_lacks() {
    let dir = folder(
        r#"{
          "format": 4,
          "parts": {
            "bb": { "type": "./my-bb" },
            "nano": { "type": "./my-nano", "firmware": "app.hex" },
          },
          "ground": "nano.GND",
          "layout": { "bb": { "at": [0, 0, 0] }, "nano": { "on": { "D13": "bb.d1" } } },
        }"#,
    );
    fs::copy(
        common::repo().join("blocks/nano-button-led/build/button.ino.hex"),
        dir.path().join("app.hex"),
    )
    .unwrap();
    for (part, own, key) in [
        ("breadboard-400", "my-bb", "\"rails\":"),
        ("nano-board", "my-nano", "\"load\":"),
    ] {
        common::copy_dir(
            &common::repo().join("parts").join(part),
            &dir.path().join(own),
        );
        let path = dir.path().join(own).join("part.jsonc");
        let text = fs::read_to_string(&path).unwrap();
        let kept: Vec<&str> = (text.lines())
            .filter(|line| !line.trim_start().starts_with(key))
            .collect();
        fs::write(&path, kept.join("\n")).unwrap();
    }
    let run = orbe(dir.path(), &["sheet", "--only", "wiring"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    for says in [
        "`my-bb/part.jsonc` has no `rails`",
        "`my-nano/part.jsonc` has no `load`",
    ] {
        assert!(run.stdout.contains(says), "no `{says}`:\n{}", run.stdout);
    }
    assert!(!run.stdout.contains("orbe update"), "{}", run.stdout);
}

#[test]
fn a_part_on_loose_wires_says_what_marks_its_pins_or_that_orbe_does_not_know() {
    for (block, says) in [
        (
            "devkitc-ds18b20",
            "j2 socket (usb-micro-b), marked UART, points toward column 1",
        ),
        (
            "devkitc-ds18b20",
            "j4 socket (usb-micro-b), marked USB, points toward column 1",
        ),
        ("devkitc-ds18b20", "usb: plugs into board.j2, marked UART"),
        (
            "nano-aa-pack",
            "bat: in no board; pos is the red wire; neg is the black wire",
        ),
        (
            "nano-aa-pack",
            "servo: in no board; GND is the brown wire; VCC is the red wire; SIGNAL is the orange wire",
        ),
        (
            "nano-keypad",
            "R1 is the 1st pin from the left, keys up and ribbon down",
        ),
        (
            "nano-keypad",
            "C4 is the 8th pin from the left, keys up and ribbon down",
        ),
        (
            "nano-relay-led",
            "relay: in no board; orbe does not say what marks its pins on the real part",
        ),
    ] {
        let text = printed(block, &["sheet", "--only", "wiring"]);
        assert!(text.contains(says), "{block}: no `{says}`:\n{text}");
    }
    // Neither end of a plain resistor needs a mark.
    let text = orbe(folder(ACROSS).path(), &["sheet", "--only", "wiring"]).stdout;
    assert!(!text.contains("orbe does not say"), "{text}");
}

/// One longest leg of four says nothing of the other three.
#[test]
fn a_part_with_one_pin_marked_says_that_the_others_are_not() {
    for part in ["led-5mm-rgb-cc", "led-5mm-rgb-ca"] {
        let dir = folder(&format!(
            r#"{{
              "format": 4,
              "parts": {{ "bat": {{ "type": "battery-9v" }}, "rgb": {{ "type": "{part}" }} }},
              "ground": "bat.neg",
              "wires": [["bat.neg", "rgb.COM"]],
            }}"#
        ));
        let run = orbe(dir.path(), &["sheet", "--only", "wiring"]);
        let says = "rgb: in no board; COM is the longest leg; orbe does not say what marks its other pins on the real part\n";
        assert!(run.stdout.contains(says), "{}{}", run.stdout, run.stderr);
        // Each of a battery's two wires has its mark.
        assert!(
            run.stdout.contains("neg is the black wire\n"),
            "{}",
            run.stdout
        );
    }
}

/// `orbe test` keeps its record in a project, so running it again elsewhere brings none.
#[test]
fn a_folder_with_no_project_says_that_a_test_keeps_no_record_there() {
    let dir = folder(ACROSS);
    let run = orbe(dir.path(), &["sheet"]);
    let says = "No test record, since `orbe test` keeps one only in a project with `orbe.jsonc`.";
    assert!(run.stdout.contains(says), "{}", run.stdout);
    assert!(!run.stdout.contains("Run `orbe test`"), "{}", run.stdout);
}

#[test]
fn letters_that_do_not_fit_beside_a_picture_are_told_of() {
    let said = |block: &str, width: &str| {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("a.png");
        let args = ["draw", "--out", out.to_str().unwrap(), "--width", width];
        printed(block, &args)
    };
    let narrow = said("nano-button-led", "250");
    assert!(
        narrow.contains("Left off the edges, with no room at this width: the row letters, and the column numbers but each fifth."),
        "{narrow}"
    );
    assert!(!said("nano-button-led", "900").contains("Left off the edges"));
    // 63 columns leave no room for each fifth either.
    for (width, left) in [("200", "."), ("320", " but each fifth.")] {
        let text = said("nano-lcd1602", width);
        let says = format!("at this width: the row letters, and the column numbers{left}\n");
        assert!(text.contains(&says), "{width}: {text}");
    }
}
