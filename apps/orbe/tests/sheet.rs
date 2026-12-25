//! `orbe sheet`: the build sheet from a scene, one section with `--only`, the same facts in
//! `--json`, and a long sheet in a file.

#[path = "../../../packages/scene/tests/common/mod.rs"]
mod common;

use std::path::Path;
use std::process::Command;

use orbe_scene::Files;
use serde_json::{Value, json};

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn orbe_with(dir: &Path, args: &[&str], tmp: Option<&Path>) -> Run {
    let mut command = Command::new(env!("CARGO_BIN_EXE_orbe"));
    command.args(args).current_dir(dir);
    if let Some(tmp) = tmp {
        command.env("TMPDIR", tmp);
    }
    let output = command.output().unwrap();
    Run {
        code: output.status.code().unwrap(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

fn orbe(args: &[&str]) -> Run {
    orbe_with(&common::repo(), args, None)
}

fn scene(block: &str) -> String {
    format!("blocks/{block}/scene.jsonc")
}

fn data(block: &str, extra: &[&str]) -> Value {
    let scene = scene(block);
    let mut args = vec!["sheet", scene.as_str(), "--json"];
    args.extend_from_slice(extra);
    let run = orbe(&args);
    assert_eq!(run.code, 0, "{block}: {}{}", run.stdout, run.stderr);
    let value: Value = serde_json::from_str(&run.stdout).unwrap();
    assert_eq!(value["ok"], true, "{block}: {value}");
    value["data"].clone()
}

/// A Block named `name` with `scene` as its scene, beside a copy of this repo's catalog, as a
/// Block in this repo reads it. It has no `build/`, so its firmware is not built.
fn block_in_catalog(name: &str, scene: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    let block = dir.path().join("blocks").join(name);
    std::fs::create_dir_all(&block).unwrap();
    std::fs::write(
        block.join("block.jsonc"),
        format!(
            "{{ \"format\": 1, \"block\": \"{name}\", \"version\": \"0.1.0\", \"title\": \"A test\", \"summary\": \"A test.\", \"license\": \"MIT\" }}\n"
        ),
    )
    .unwrap();
    std::fs::write(block.join("scene.jsonc"), scene).unwrap();
    dir
}

/// `orbe sheet --json` with `extra`, run in the Block `name` of `dir`.
fn data_in(dir: &Path, name: &str, extra: &[&str]) -> Value {
    let mut args = vec!["sheet", "--json"];
    args.extend_from_slice(extra);
    let run = orbe_with(&dir.join("blocks").join(name), &args, None);
    assert_eq!(run.code, 0, "{name}: {}{}", run.stdout, run.stderr);
    let value: Value = serde_json::from_str(&run.stdout).unwrap();
    assert_eq!(value["ok"], true, "{name}: {value}");
    value["data"].clone()
}

fn bme280_scene() -> String {
    std::fs::read_to_string(common::repo().join(scene("devkitc-bme280"))).unwrap()
}

fn strs(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect()
}

#[test]
fn the_sheet_lists_parts_with_links_the_wiring_and_the_supply() {
    let run = orbe(&["sheet", &scene("devkitc-bme280")]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let text = &run.stdout;
    assert!(text.len() < 8000, "{} characters:\n{text}", text.len());
    assert!(
        text.starts_with("# Build sheet: devkitc-bme280\n"),
        "{text}"
    );
    let headings: Vec<&str> = text.lines().filter(|l| l.starts_with("## ")).collect();
    assert_eq!(
        headings,
        [
            "## Parts",
            "## Wiring",
            "## Power",
            "## Check these on the bench"
        ]
    );

    // A buy link on every part, and no part without one.
    for (part, link) in [
        ("breadboard-400", "https://www.adafruit.com/product/64"),
        ("esp32s3-devkitc-1", "https://zaitronics.com.au/"),
        ("usb-cable-micro-b", "https://www.adafruit.com/product/592"),
        ("gy-bme280", "https://"),
    ] {
        let row = text
            .lines()
            .find(|l| l.contains(&format!("(`{part}`)")))
            .unwrap_or_else(|| panic!("no row for {part}:\n{text}"));
        assert!(row.contains(link), "{row}");
        assert!(row.contains(", checked 20"), "{row}");
    }
    assert!(!text.contains("no link yet"), "{text}");

    // Each wire in the scene, with the pins seated at each end.
    for row in [
        "| `bb.j22` | `bb.j30` | #d12b2b | board__3V3 | `board.3V3` to `env.VCC` |",
        "| `bb.j1` | `bb.j29` | #161616 | GND | `board.GND` to `env.GND` |",
        "| `bb.j8` | `bb.j28` |  | board__GPIO9 | `board.GPIO9` to `env.SCL` |",
        "| `bb.j11` | `bb.j27` |  | board__GPIO8 | `board.GPIO8` to `env.SDA` |",
    ] {
        assert!(text.contains(row), "no {row}:\n{text}");
    }
    assert!(text.contains("| `board` | GPIO8 in `bb.h11`"), "{text}");
    assert!(
        text.contains("| `usb` | plugged into `board.j2` |"),
        "{text}"
    );

    // The USB cable is the one supply, and it feeds the board's 5V pin.
    assert!(
        text.contains("| `usb`, USB cable, micro-B plug | 5 V | 500 mA | `usb.VBUS` (net board__5V) to `board.5V` |"),
        "{text}"
    );
    assert!(text.contains("`orbe get @usb.i`"), "{text}");
}

#[test]
fn only_prints_one_section() {
    let run = orbe(&["sheet", &scene("devkitc-bme280"), "--only", "wiring"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.starts_with("## Wiring\n"), "{}", run.stdout);
    let headings: Vec<&str> = run.stdout.lines().filter(|l| l.starts_with('#')).collect();
    assert_eq!(headings, ["## Wiring"]);

    let data = data("devkitc-bme280", &["--only", "wiring"]);
    let mut keys: Vec<&str> = data
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(keys, ["scene", "wiring"]);

    let run = orbe(&["sheet", &scene("devkitc-bme280"), "--only", "cables"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("write parts, wiring, power or bench"));
    let run = orbe(&["sheet", &scene("devkitc-bme280"), "--only", "steps"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("`orbe facts`"), "{}", run.stderr);
}

#[test]
fn json_carries_the_same_facts() {
    let data = data("devkitc-bme280", &[]);
    for part in data["parts"].as_array().unwrap() {
        let buy = part["buy"].as_array().unwrap();
        assert!(!buy.is_empty(), "{part}");
        for link in buy {
            assert!(
                link["url"].as_str().unwrap().starts_with("https://"),
                "{link}"
            );
            assert!(
                link["seller"].is_string() && link["checked"].is_string(),
                "{link}"
            );
        }
    }
    let wires = data["wiring"]["wires"].as_array().unwrap();
    assert_eq!(wires.len(), 4);
    assert_eq!(wires[0]["from"], "bb.j22");
    assert_eq!(wires[0]["to"], "bb.j30");
    assert_eq!(wires[0]["color"], "#d12b2b");
    assert_eq!(strs(&wires[0]["from_pins"]), ["board.3V3"]);
    assert_eq!(strs(&wires[0]["to_pins"]), ["env.VCC"]);
    assert_eq!(wires[0]["net"], "board__3V3");

    let placed = data["wiring"]["placed"].as_array().unwrap();
    let board = placed.iter().find(|p| p["refs"][0] == "board").unwrap();
    assert_eq!(board["how"], "on");
    assert_eq!(board["pin"], "GPIO8");
    assert_eq!(board["hole"], "bb.h11");

    assert_eq!(data["power"]["ground"], "GND");
    let supplies = data["power"]["supplies"].as_array().unwrap();
    assert_eq!(supplies.len(), 1, "{supplies:?}");
    let usb = &supplies[0];
    assert_eq!(usb["refs"][0], "usb");
    assert_eq!(usb["part"], "usb-cable-micro-b");
    assert_eq!(usb["volts"], 5.0);
    assert_eq!(usb["rated_amps"], 0.5);
    assert_eq!(usb["current"], "@usb.i");
    assert_eq!(usb["feeds"][0]["pin"], "usb.VBUS");
    assert_eq!(strs(&usb["feeds"][0]["pins"]), ["board.5V"]);
}

#[test]
fn a_nano_block_and_a_battery_block() {
    let nano = data("nano-button-led", &[]);
    let supplies = nano["power"]["supplies"].as_array().unwrap();
    assert_eq!(supplies.len(), 1, "{supplies:?}");
    assert_eq!(supplies[0]["part"], "usb-cable-mini-b");
    assert_eq!(
        supplies[0]["current"],
        format!("@{}.i", supplies[0]["refs"][0].as_str().unwrap())
    );
    let run = orbe(&["sheet", &scene("nano-button-led"), "--only", "power"]);
    assert!(
        run.stdout.contains(
            "| `usb`, USB cable, mini-B plug | 5 V | 500 mA | `usb.VBUS` into `nano.usb` |"
        ),
        "{}",
        run.stdout
    );
    assert!(
        nano["parts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["part"] == "nano-board")
    );

    // A battery holds a source and its internal resistance, so its current reads the source.
    let battery = data("nano-9v-regulator", &["--only", "power"]);
    let supplies = battery["power"]["supplies"].as_array().unwrap();
    assert_eq!(supplies.len(), 1, "{supplies:?}");
    assert_eq!(supplies[0]["refs"][0], "bat");
    assert_eq!(supplies[0]["volts"], 9.0);
    assert_eq!(supplies[0]["current"], "@bat.cell.i");
    let feeds: Vec<&str> = strs(&supplies[0]["feeds"][0]["pins"]);
    assert!(
        feeds.contains(&"nano.VIN") && feeds.contains(&"reg.IN"),
        "{feeds:?}"
    );
}

#[test]
fn a_long_sheet_goes_to_a_file() {
    let tmp = tempfile::tempdir().unwrap();
    let run = orbe_with(
        &common::repo(),
        &["sheet", &scene("nano-9v-regulator")],
        Some(tmp.path()),
    );
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.len() < 8000, "{}", run.stdout);
    let path = run
        .stdout
        .lines()
        .last()
        .and_then(|l| l.split(" are in ").nth(1))
        .unwrap_or_else(|| panic!("no file named:\n{}", run.stdout))
        .trim_end_matches('.');
    let whole = std::fs::read_to_string(path).unwrap();
    assert!(whole.len() > 8000, "{}", whole.len());
    assert!(whole.contains("## Check these on the bench"), "{whole}");
    assert!(
        whole.starts_with(run.stdout.lines().next().unwrap()),
        "{whole}"
    );

    // `--out` writes the same text whole and prints the path. Its pictures link from its folder.
    let sheet = tmp.path().join("sheet.md");
    let run = orbe(&[
        "sheet",
        &scene("nano-9v-regulator"),
        "--out",
        sheet.to_str().unwrap(),
    ]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout
            .starts_with(&format!("wrote {}, ", sheet.display())),
        "{}",
        run.stdout
    );
    assert_eq!(std::fs::read_to_string(&sheet).unwrap(), whole);
    let pictures = tmp.path().join("pictures");
    let run = orbe(&[
        "sheet",
        &scene("nano-led-fade"),
        "--only",
        "parts",
        "--pictures",
        pictures.to_str().unwrap(),
        "--out",
        sheet.to_str().unwrap(),
    ]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let linked = std::fs::read_to_string(&sheet).unwrap();
    assert!(
        linked.contains("![Layout](<pictures/layout.png>)"),
        "{linked}"
    );
    let missing = tmp.path().join("none/sheet.md");
    let run = orbe(&[
        "sheet",
        &scene("nano-led-fade"),
        "--out",
        missing.to_str().unwrap(),
    ]);
    assert_eq!(run.code, 3);
    assert!(
        run.stderr.starts_with("error[io_error]: cannot write"),
        "{}",
        run.stderr
    );

    // `--json` is never cut.
    let run = orbe_with(
        &common::repo(),
        &["sheet", &scene("nano-9v-regulator"), "--json"],
        Some(tmp.path()),
    );
    assert_eq!(run.code, 0);
    serde_json::from_str::<Value>(&run.stdout).unwrap();
}

#[test]
fn a_scene_that_does_not_read_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("scene.jsonc"),
        "{ \"format\": 1, \"parts\": {",
    )
    .unwrap();
    let run = orbe_with(dir.path(), &["sheet"], None);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("error[scene.syntax]"), "{}", run.stdout);

    let run = orbe_with(dir.path(), &["sheet", "nope.jsonc"], None);
    assert_eq!(run.code, 3, "{}{}", run.stdout, run.stderr);
}

#[test]
fn every_block_has_a_sheet() {
    // The call `orbe sheet` makes for its facts, on every Block.
    let placed = common::in_parallel(&common::block_ids(), |block| {
        let path = common::repo().join(scene(block));
        let sheet = orbe_scene::as_command(|| orbe_scene::sheet(&Files::disk(), &path))
            .unwrap_or_else(|found| panic!("{block}: {found:#?}"));
        assert!(!sheet.placed.is_empty(), "{block} places no part");
        let listed: usize = sheet.parts.iter().map(|part| part.refs.len()).sum();
        assert_eq!(listed, sheet.placed.len(), "{block}: {:?}", sheet.parts);
        let run: usize = sheet.jumpers.iter().map(|jumpers| jumpers.qty).sum();
        assert_eq!(
            run,
            sheet.split_wires().0.len(),
            "{block}: {:?}",
            sheet.jumpers
        );
        // A board that holds its own supply, such as a charger, names none.
        let inside = common::ON_THE_KNOB.contains(&block.as_str());
        assert_eq!(sheet.supplies.is_empty(), inside, "{block}: its supplies");
        (block.clone(), sheet.placed.len(), sheet.supplies.len())
    });
    // What the command prints of two of them, one with two supplies and one with none.
    for (id, named) in [("nano-dc-motor-mosfet", 2), ("knob-dial", 0)] {
        let (block, placed, supplies) = placed.iter().find(|(block, ..)| block == id).unwrap();
        assert_eq!(*supplies, named, "{block}");
        let data = data(block, &[]);
        let count = |list: &Value| list.as_array().unwrap().len();
        let listed: usize = (data["parts"].as_array().unwrap().iter())
            .map(|part| count(&part["refs"]))
            .sum();
        assert_eq!(listed, *placed, "{block}: {data}");
        assert_eq!(count(&data["wiring"]["placed"]), *placed, "{block}: {data}");
        assert_eq!(count(&data["power"]["supplies"]), named, "{block}: {data}");
    }
    for block in common::ON_THE_KNOB {
        let run = orbe(&["sheet", &scene(block), "--only", "power"]);
        assert!(
            run.stdout.contains("each board's supply is inside it"),
            "{block}: {}",
            run.stdout
        );
    }
}

/// A source feeds its `p` net. A cable's data pins and a battery's negative feed nothing,
/// even where they reach another part's pins.
#[test]
fn a_supply_feeds_only_the_net_its_source_feeds() {
    // In the DevKitC-1's native USB socket, the cable's DM and DP reach GPIO19 and GPIO20.
    let dir = block_in_catalog("j4usb", &bme280_scene().replace("board.j2", "board.j4"));
    let data = data_in(dir.path(), "j4usb", &["--only", "power"]);
    let feeds = data["power"]["supplies"][0]["feeds"].as_array().unwrap();
    assert_eq!(feeds.len(), 1, "{feeds:?}");
    assert_eq!(feeds[0]["pin"], "usb.VBUS");
    assert_eq!(strs(&feeds[0]["pins"]), ["board.5V"]);

    // Two batteries in series: the upper one's negative sits on the lower one's positive.
    let scene = r#"{
  "format": 1,
  "parts": {
    "bat1": { "type": "battery-9v" },
    "bat2": { "type": "battery-9v" },
    "r1": { "type": "resistor-axial", "resistance": "1k" },
  },
  "ground": "bat1.neg",
  "wires": [["bat1.pos", "bat2.neg"], ["bat2.pos", "r1.a"], ["r1.b", "bat1.neg"]],
}
"#;
    let dir = block_in_catalog("series", scene);
    let data = data_in(dir.path(), "series", &["--only", "power"]);
    let supplies = data["power"]["supplies"].as_array().unwrap();
    let feeds = |name: &str| -> Vec<(String, Vec<String>)> {
        let supply = supplies.iter().find(|s| s["refs"][0] == name).unwrap();
        supply["feeds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                let pins = strs(&f["pins"]).iter().map(|p| p.to_string()).collect();
                (f["pin"].as_str().unwrap().to_string(), pins)
            })
            .collect()
    };
    assert_eq!(
        feeds("bat1"),
        [("bat1.pos".to_string(), vec!["bat2.neg".to_string()])]
    );
    assert_eq!(
        feeds("bat2"),
        [("bat2.pos".to_string(), vec!["r1.a".to_string()])]
    );
}

/// A part bought by a value, such as a resistor, takes a row for each value the scene writes,
/// and its link shows one value as an example.
#[test]
fn a_part_with_values_takes_a_row_for_each_value() {
    let comparator = data("nano-light-comparator", &["--only", "parts"]);
    let rows: Vec<&Value> = comparator["parts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["part"] == "resistor-axial")
        .collect();
    let each: Vec<(Vec<&str>, f64)> = rows
        .iter()
        .map(|row| {
            let other = row["values"][0]["amount"] != 220.0;
            assert_eq!(row["buy_example"] == true, other, "{row}");
            assert_eq!(row["values"][0]["name"], "resistance", "{row}");
            assert_eq!(row["values"][0]["unit"], "ohm", "{row}");
            (
                strs(&row["refs"]),
                row["values"][0]["amount"].as_f64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        each,
        [
            (vec!["rbot"], 2200.0),
            (vec!["rset"], 4700.0),
            (vec!["rhys"], 68000.0),
            (vec!["rled"], 220.0)
        ]
    );
    let board = comparator["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["part"] == "nano-board")
        .unwrap();
    assert!(
        board.get("values").is_none() && board.get("buy_example").is_none(),
        "{board}"
    );

    let run = orbe(&["sheet", &scene("nano-light-comparator"), "--only", "parts"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let text = &run.stdout;
    assert!(
        text.contains("| Qty | Part | Value | In the scene | Buy |"),
        "{text}"
    );
    assert!(
        text.contains("| 1 | Resistor, 1/4 W axial (`resistor-axial`) | 2.2 kohm | `rbot` | [DigiKey](https://www.digikey.com/en/products/detail/yageo/CFR-25JB-52-220R/1295), shows 220 ohm, checked 2026-11-08 |"),
        "{text}"
    );
    assert!(
        text.contains("| 1 | Trimmer potentiometer, 1/4 inch square (3362P) (`trimmer-3362p`) | 10 kohm | `trim` |"),
        "{text}"
    );
    assert!(
        text.contains("| 1 | Nano (CH340 clone) (`nano-board`) |  | `nano` |"),
        "{text}"
    );
    let link = |row: &Value| row["buy"][0]["shows"].as_str().map(str::to_string);
    let shows: Vec<Option<String>> = rows.iter().map(|row| link(row)).collect();
    let other = Some("220 ohm".to_string());
    assert_eq!(shows, [other.clone(), other.clone(), other, None]);
    assert_eq!(rows[1]["bands"]["four"], "yellow violet red gold");
    assert_eq!(rows[1]["bands"]["five"], "yellow violet black brown brown");
    assert!(
        text.contains("as an example, so order the value in the row."),
        "{text}"
    );

    // Two parts at one value share a row.
    let battery = data("nano-9v-regulator", &["--only", "parts"]);
    let rows: Vec<(Vec<&str>, f64)> = battery["parts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["part"].as_str().unwrap().starts_with("resistor-"))
        .map(|p| (strs(&p["refs"]), p["values"][0]["amount"].as_f64().unwrap()))
        .collect();
    assert_eq!(
        rows,
        [
            (vec!["r_led"], 470.0),
            (vec!["r_top", "r_bot", "r_pd"], 10000.0),
            (vec!["r_g"], 220.0),
            (vec!["r_load"], 25.0)
        ]
    );
}

/// The jumper wires are on the list, counted by the ends they take. A wire on a part's own lead
/// is counted apart, and a servo's connector takes a jumper's pin.
#[test]
fn the_parts_list_counts_the_jumper_wires() {
    let jumpers = |block: &str| data(block, &["--only", "parts"])["jumpers"].clone();
    assert_eq!(
        jumpers("nano-oled"),
        json!([{ "qty": 4, "ends": ["pin", "pin"] }])
    );
    assert_eq!(
        jumpers("nano-rotary-encoder"),
        json!([{ "qty": 3, "ends": ["pin", "pin"] }, { "qty": 5, "ends": ["pin", "socket"] }])
    );
    assert_eq!(
        jumpers("nano-aa-pack"),
        json!([{ "qty": 9, "ends": ["pin", "pin"] }, { "qty": 2 }])
    );
    assert_eq!(jumpers("knob-dial"), json!([]));
    let wiring = data("nano-oled", &["--only", "wiring"]);
    assert!(wiring.get("jumpers").is_none(), "{wiring}");

    let text = orbe(&["sheet", &scene("nano-aa-pack"), "--only", "parts"]).stdout;
    for says in [
        "| 9 | Jumper wire, pin to pin |  | the scene's wires | any colour |",
        "2 more wires run from a part's own lead or terminal, which may need no jumper.",
    ] {
        assert!(text.contains(says), "no `{says}`:\n{text}");
    }

    // With no jumper before them, the wires on a part's own lead are not `more` of anything.
    let dir = block_in_catalog(
        "leads",
        r#"{ "format": 1,
             "parts": { "bat": { "type": "battery-9v" }, "r1": { "type": "resistor-axial", "resistance": "10k" } },
             "ground": "bat.neg",
             "wires": [["bat.pos", "r1.a"], ["r1.b", "bat.neg"]] }"#,
    );
    let run = orbe_with(
        &dir.path().join("blocks/leads"),
        &["sheet", "--only", "parts"],
        None,
    );
    assert!(
        run.stdout.contains(
            "\n2 wires run from a part's own lead or terminal, which may need no jumper.\n"
        ),
        "{}{}",
        run.stdout,
        run.stderr
    );
}

/// A link that opens at the value the row takes says nothing of an example.
#[test]
fn a_link_at_the_rows_own_value_is_no_example() {
    let text = orbe(&["sheet", &scene("nano-led-fade"), "--only", "parts"]).stdout;
    assert!(text.contains(" 220 ohm | "), "{text}");
    assert!(!text.contains("example"), "{text}");
    let list = data("nano-button-led", &["--only", "parts"]);
    let examples: Vec<(&Value, bool)> = (list["parts"].as_array().unwrap().iter())
        .filter(|row| row["part"] == "resistor-axial")
        .map(|row| (&row["values"][0]["amount"], row["buy_example"] == true))
        .collect();
    assert_eq!(examples, [(&json!(10_000.0), true), (&json!(220.0), false)]);
}

/// A part with no link says what to search for: its maker and number, or else its title.
#[test]
fn a_part_with_no_link_says_what_to_search_for() {
    for (block, part, words) in [
        ("nano-buzzer", "npn-2n2222-to92", "onsemi P2N2222A"),
        (
            "nano-max7219-matrix",
            "max7219-matrix-8x8",
            "MAX7219 8 x 8 LED dot matrix module (FC-16)",
        ),
    ] {
        let list = data(block, &["--only", "parts"]);
        for row in list["parts"].as_array().unwrap() {
            let expected = if row["part"] == part {
                json!(words)
            } else {
                Value::Null
            };
            assert_eq!(row["search"], expected, "{row}");
        }
        let text = orbe(&["sheet", &scene(block), "--only", "parts"]).stdout;
        let says = format!("| no link yet, search for {words} |");
        assert!(text.contains(&says), "no `{says}`:\n{text}");
    }
}

/// Two parts at the same values share a row, whatever order the scene writes the values in.
#[test]
fn values_written_in_another_order_share_a_row() {
    let scene = r#"{
  "format": 1,
  "parts": {
    "bat": { "type": "battery-9v" },
    "r1": { "type": "resistor-axial", "resistance": "1k" },
    "l1": { "type": "inductor-0805", "inductance": "10u", "series_resistance": "1" },
    "l2": { "type": "inductor-0805", "series_resistance": "1", "inductance": "10u" },
  },
  "ground": "bat.neg",
  "wires": [["bat.pos", "r1.a"], ["r1.b", "l1.1"], ["l1.2", "l2.1"], ["l2.2", "bat.neg"]],
}
"#;
    let dir = block_in_catalog("order", scene);
    let data = data_in(dir.path(), "order", &["--only", "parts"]);
    let rows: Vec<Vec<&str>> = data["parts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["part"] == "inductor-0805")
        .map(|p| strs(&p["refs"]))
        .collect();
    assert_eq!(rows, [vec!["l1", "l2"]]);
}

/// A project's own supply whose model holds its source beside a resistor names its source's
/// current by the model entry, which a session reads.
#[test]
fn a_supply_with_several_model_entries_names_a_current_a_session_reads() {
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    let part = dir.path().join("shunted");
    std::fs::create_dir_all(&part).unwrap();
    std::fs::write(
        part.join("part.jsonc"),
        r#"{
  "format": 4,
  "part": "shunted",
  "version": "0.0.1",
  "title": "Bench supply with a shunt",
  "summary": "A 5 V source behind a 1 ohm shunt.",
  "license": "MIT OR Apache-2.0",
  "pins": { "pos": [1], "neg": [2], "sense": [3] },
  "model": {
    "supply": { "kind": "voltage_source", "voltage": { "value": 5, "unit": "V", "source": "user" }, "ratings": { "current": null }, "pins": { "p": "sense", "n": "neg" } },
    "shunt": { "kind": "resistor", "resistance": { "value": 1, "unit": "ohm", "source": "user" }, "ratings": { "power": null }, "pins": { "a": "sense", "b": "pos" } }
  }
}"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("scene.jsonc"),
        r#"{
  "format": 1,
  "parts": {
    "bench1": { "type": "./shunted" },
    "r1": { "type": "resistor-axial", "resistance": "1k" },
  },
  "ground": "bench1.neg",
  "wires": [["bench1.pos", "r1.a"], ["r1.b", "bench1.neg"]],
}
"#,
    )
    .unwrap();
    let run = orbe_with(dir.path(), &["sheet", "--only", "power", "--json"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let value: Value = serde_json::from_str(&run.stdout).unwrap();
    let current = value["data"]["power"]["supplies"][0]["current"]
        .as_str()
        .unwrap();
    assert_eq!(current, "@bench1.supply.i");

    let tests = dir.path().join("tests");
    std::fs::create_dir_all(&tests).unwrap();
    std::fs::write(
        tests.join("supply.test"),
        format!("open\nstep 1ms\nget {current}\nexpect {current} < -4mA\n"),
    )
    .unwrap();
    let run = orbe_with(dir.path(), &["test"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
}

/// `--json` names the socket a cable plugs into, as the text does.
#[test]
fn json_names_the_socket_a_cable_feeds() {
    let nano = data("nano-button-led", &["--only", "power"]);
    let feed = &nano["power"]["supplies"][0]["feeds"][0];
    assert_eq!(feed["pin"], "usb.VBUS");
    assert_eq!(feed["into"], "nano.usb", "{feed}");
    assert!(strs(&feed["pins"]).is_empty(), "{feed}");

    // A feed that reaches a scene pin names that pin and no socket.
    let devkitc = data("devkitc-bme280", &["--only", "power"]);
    let feed = &devkitc["power"]["supplies"][0]["feeds"][0];
    assert!(feed.get("into").is_none(), "{feed}");
}

#[test]
fn only_may_come_before_the_command() {
    let run = orbe(&["--only", "wiring", "sheet", &scene("devkitc-bme280")]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.starts_with("## Wiring\n"), "{}", run.stdout);
}

/// A part the scene keeps for drawing only goes on the bench list with the scene's reason.
#[test]
fn the_bench_lists_a_part_the_scene_does_not_simulate() {
    let dir = block_in_catalog(
        "open-header",
        r#"{ "format": 1,
             "parts": {
               "bb": { "type": "breadboard-400" },
               "bat": { "type": "battery-9v" },
               "r1": { "type": "resistor-axial", "resistance": "10k" },
               "header": { "type": "pin-header-1x3", "not_simulated": "Nothing in the circuit is wired to it." } },
             "layout": { "bb": { "at": [0, 0, 0] }, "header": { "on": { "1": "bb.f26" } } },
             "ground": "bat.neg",
             "wires": [["bat.pos", "r1.a"], ["r1.b", "bat.neg"]] }"#,
    );
    let block = dir.path().join("blocks/open-header");
    let run = orbe_with(&block, &["sheet", "--only", "bench"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("### `header`, Pin header, 1 x 3, 2.54 mm\n\n- the whole part: The scene keeps it for drawing only, and orbe simulates none of it. Nothing in the circuit is wired to it.\n"),
        "{}",
        run.stdout
    );
    let data = data_in(dir.path(), "open-header", &["--only", "bench"]);
    let header = data["bench"]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["part"] == "pin-header-1x3")
        .unwrap_or_else(|| panic!("{data}"));
    assert_eq!(strs(&header["refs"]), ["header"]);
    assert_eq!(
        header["not_simulated"],
        "Nothing in the circuit is wired to it."
    );
}

/// The note on firmware not built yet goes only with a section whose text it changes.
#[test]
fn the_unbuilt_firmware_note_goes_only_with_the_bench() {
    let dir = block_in_catalog("unbuilt", &bme280_scene());
    let block = dir.path().join("blocks/unbuilt");
    let note = "The firmware is not built yet";
    for section in ["parts", "wiring", "power"] {
        let run = orbe_with(&block, &["sheet", "--only", section], None);
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
        assert!(!run.stdout.contains(note), "{section}: {}", run.stdout);
        let data = data_in(dir.path(), "unbuilt", &["--only", section]);
        assert!(data.get("unbuilt").is_none(), "{section}: {data}");
    }
    let run = orbe_with(&block, &["sheet", "--only", "bench"], None);
    assert!(run.stdout.starts_with(note), "{}", run.stdout);
    let data = data_in(dir.path(), "unbuilt", &["--only", "bench"]);
    assert_eq!(data["unbuilt"][0]["code"], "firmware_missing", "{data}");
    let run = orbe_with(&block, &["sheet"], None);
    assert!(run.stdout.contains(note), "{}", run.stdout);
}

/// The bench lists what a run of the scene simplifies from the scene itself, before any test,
/// so the line `open` prints names a command that lists them.
#[test]
fn the_bench_lists_what_a_run_simplifies_before_any_test() {
    let run = orbe(&["sheet", &scene("nano-lcd-st7789"), "--only", "bench"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("A run of this scene simplifies these, so orbe does not check them:\n\n- lcd.display takes SPI as whole records"),
        "{}",
        run.stdout
    );
    let data = data("nano-lcd-st7789", &["--only", "bench"]);
    assert_eq!(
        data["bench"]["not_checked"].as_array().map(Vec::len),
        Some(2),
        "{data}"
    );
}

/// `orbe test` in a folder with no `orbe.jsonc` writes no test record, and the sheet still lists
/// as many things as the test counted.
#[test]
fn the_bench_lists_what_a_test_counted_in_a_folder_without_a_project() {
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    let block = dir.path().join("blocks/st7789");
    common::copy_dir(&common::repo().join("blocks/nano-lcd-st7789"), &block);
    let run = orbe_with(&block, &["test"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("2 things not checked in this scene; `orbe sheet --only bench` lists them"),
        "{}",
        run.stdout
    );
    let data = data_in(dir.path(), "st7789", &["--only", "bench"]);
    assert_eq!(
        data["bench"]["not_checked"].as_array().map(Vec::len),
        Some(2),
        "{data}"
    );
}
