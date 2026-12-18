//! `orbe sheet`: the build sheet from a scene, one section with `--only`, the same facts in
//! `--json`, and a long sheet in a file.

#[path = "../../../packages/scene/tests/common/mod.rs"]
mod common;

use std::path::Path;
use std::process::Command;

use serde_json::Value;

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
            "## Check these on the bench",
            "## Steps"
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
    assert!(
        text.contains("Power the build: plug `usb` into `board.j2`."),
        "{text}"
    );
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
    let board = placed.iter().find(|p| p["ref"] == "board").unwrap();
    assert_eq!(board["how"], "on");
    assert_eq!(board["pin"], "GPIO8");
    assert_eq!(board["hole"], "bb.h11");

    assert_eq!(data["power"]["ground"], "GND");
    let supplies = data["power"]["supplies"].as_array().unwrap();
    assert_eq!(supplies.len(), 1, "{supplies:?}");
    let usb = &supplies[0];
    assert_eq!(usb["ref"], "usb");
    assert_eq!(usb["part"], "usb-cable-micro-b");
    assert_eq!(usb["volts"], 5.0);
    assert_eq!(usb["rated_amps"], 0.5);
    assert_eq!(usb["current"], "@usb.i");
    assert_eq!(usb["feeds"][0]["pin"], "usb.VBUS");
    assert_eq!(strs(&usb["feeds"][0]["pins"]), ["board.5V"]);

    let steps = strs(&data["steps"]["steps"]);
    assert_eq!(steps.first(), Some(&"Get each part in the parts list."));
    assert!(steps.contains(&"Run the 4 wires in the wiring table, each from hole to hole."));
    let files = data["steps"]["files"].as_array().unwrap();
    assert!(
        files
            .iter()
            .any(|f| f["ref"] == "board" && f["param"] == "app"),
        "{files:?}"
    );
}

#[test]
fn a_nano_block_and_a_battery_block() {
    let nano = data("nano-button-led", &[]);
    let supplies = nano["power"]["supplies"].as_array().unwrap();
    assert_eq!(supplies.len(), 1, "{supplies:?}");
    assert_eq!(supplies[0]["part"], "usb-cable-mini-b");
    assert_eq!(
        supplies[0]["current"],
        format!("@{}.i", supplies[0]["ref"].as_str().unwrap())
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
    assert_eq!(supplies[0]["ref"], "bat");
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
    assert!(whole.contains("## Steps"), "{whole}");
    assert!(
        whole.starts_with(run.stdout.lines().next().unwrap()),
        "{whole}"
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
    for block in common::block_ids() {
        let data = data(&block, &[]);
        let placed: Vec<&str> = data["wiring"]["placed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["ref"].as_str().unwrap())
            .collect();
        let listed: usize = data["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["refs"].as_array().unwrap().len())
            .sum();
        assert_eq!(listed, placed.len(), "{block}: {data}");
        // A board that holds its own supply, such as a charger, names none.
        if block != "knob-dial" {
            assert!(
                !data["power"]["supplies"].as_array().unwrap().is_empty(),
                "{block} names no supply"
            );
        }
    }
    let run = orbe(&["sheet", &scene("knob-dial"), "--only", "power"]);
    assert!(
        run.stdout.contains("each board's supply is inside it"),
        "{}",
        run.stdout
    );
}
