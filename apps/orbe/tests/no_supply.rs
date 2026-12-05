//! Unpowered microcontrollers: `orbe check` and `orbe lint` warn `scene.no_supply`, and a run
//! goes on to its end with the unpowered chip off while any powered chip and independent circuit
//! keep running.

mod live;
#[path = "registry_env.rs"]
mod registry_env;

use std::fs;
use std::path::Path;

use live::{common, orbe, project};
use serde_json::{Value, json};
use tempfile::TempDir;

/// Writes `text` to every copy of part `id` in the project, the board's nested copy included.
fn replace_part(dir: &Path, id: &str, text: &str) {
    let mut stack = vec![dir.join("parts")];
    while let Some(folder) = stack.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if !path.is_dir() {
                continue;
            }
            if path.file_name().unwrap() == id {
                fs::write(path.join("part.jsonc"), text).unwrap();
            }
            stack.push(path.join("parts"));
        }
    }
}

/// The `nano-button` project with `test` as its one test, its Nano running the button sketch,
/// and the Nano's USB socket holding no supply of its own, as a socket with no cable mated.
/// Nothing powers the board.
fn unpowered(test: &str) -> TempDir {
    let dir = project(test);
    let fixture = |name: &str| fs::read_to_string(common::fixture("mate").join(name)).unwrap();
    replace_part(dir.path(), "usb-mini-b", &fixture("socket.jsonc"));
    fs::create_dir_all(dir.path().join("parts/test-usb-cable")).unwrap();
    fs::write(
        dir.path().join("parts/test-usb-cable/part.jsonc"),
        fixture("cable.jsonc"),
    )
    .unwrap();
    dir
}

const MESSAGE: &str = "`nano.mcu` has no supply: no source reaches its `VCC` or `AVCC`, so it stays off and its firmware will not run";

#[test]
#[ignore = "mate is refused until USB cables launch"]
fn check_and_lint_warn_and_pass() {
    let dir = unpowered("open\n");

    let check = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(check.code, 0, "{}{}", check.stdout, check.stderr);
    assert!(
        check.stdout.contains(&format!(
            "warning[scene.no_supply]: {MESSAGE}\n  hint: feed `nano.5V`, the usb-mini-b socket `nano.usb` or `nano.VIN`"
        )),
        "{}",
        check.stdout
    );
    assert!(
        check.stdout.contains("scene.jsonc: ok, "),
        "{}",
        check.stdout
    );

    let check = orbe(dir.path(), &["check", "scene.jsonc", "--json"]).json();
    assert_eq!(check["ok"], true, "{check}");
    let found = check["data"]["diagnostics"].as_array().unwrap();
    assert_eq!(found.len(), 1, "{check}");
    assert_eq!(found[0]["code"], "scene.no_supply");
    assert_eq!(found[0]["message"], MESSAGE);

    let lint = orbe(dir.path(), &["lint", "scene.jsonc", "--json"]).json();
    assert_eq!(lint["ok"], true, "{lint}");
    let codes: Vec<&str> = lint["data"]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"scene.no_supply"), "{lint}");
}

/// The run reaches 10 ms. The chip stays off, so the LED it would light stays off. `open`
/// reports the `scene.no_supply` warning, the one diagnostic, and the run finds nothing more:
/// `expect no diagnostics` counts what a run finds while time runs, as it does for
/// `net.floating`.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn an_unpowered_nano_runs_to_its_end_with_the_warning() {
    let dir = unpowered("open\nstep 10ms\nexpect @led1 off\nexpect no diagnostics\n");
    let run = orbe(dir.path(), &["test", "--json", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let test = &run.json()["data"]["tests"][0];
    let replies: Vec<&Value> = test["replies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r["reply"])
        .collect();
    let step = replies[1];
    assert_eq!(step["ok"], true, "{step}");
    assert_eq!(step["t_ps"], 10_000_000_000u64, "{step}");

    let open = replies[0];
    let found = open["data"]["diagnostics"].as_array().unwrap();
    let codes: Vec<(&str, &str)> = found
        .iter()
        .map(|d| (d["code"].as_str().unwrap(), d["severity"].as_str().unwrap()))
        .collect();
    assert_eq!(codes, [("scene.no_supply", "warning")], "{open}");
    assert_eq!(found[0]["refs"], serde_json::json!(["#nano__mcu"]));
    assert_eq!(
        found[0]["message"],
        "#nano__mcu (nano.mcu) has no supply: no source reaches its VCC or AVCC, so it stays off and its firmware will not run"
    );
}

/// A catalog-parts project with two bare ATmega328P chips (`u1` and `u2`) running `two_delays.hex`
/// (which toggles `PB5` and prints `boot` then `tick` at 115200 baud), plus an independent 4xAA
/// battery -> 390 ohm resistor -> red 5 mm LED circuit sharing ground. `u1` is powered from a 9 V
/// battery through an LM7805 5 V regulator; `u2` is powered from the same 5 V rail only when
/// `power_u2` is true.
fn two_chip_project(power_u2: bool, test: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let catalog = common::repo().join("parts");
    for id in [
        "atmega328p-dip28",
        "battery-9v",
        "lm7805-to220",
        "battery-aa-4x",
        "resistor-axial",
        "led-5mm",
    ] {
        let dest = dir.path().join("parts").join(id);
        common::copy_dir(&catalog.join(id), &dest);
        common::nest_uses(&catalog, &dest, &mut Vec::new());
    }
    fs::create_dir_all(dir.path().join("build")).unwrap();
    fs::copy(
        common::repo().join("packages/engine/tests/firmware/sketch/two_delays.hex"),
        dir.path().join("build/two_delays.hex"),
    )
    .unwrap();

    let mut wires = vec![
        json!(["bat_mcu.neg", "u1.GND"]),
        json!(["reg.GND", "u1.GND"]),
        json!(["u2.GND", "u1.GND"]),
        json!(["bat_led.neg", "u1.GND"]),
        json!(["led_bat.cathode", "u1.GND"]),
        json!(["bat_mcu.pos", "reg.IN"]),
        json!(["reg.OUT", "u1.VCC"]),
        json!(["reg.OUT", "u1.AVCC"]),
        json!(["bat_led.pos", "r_led.a"]),
        json!(["r_led.b", "led_bat.anode"]),
    ];
    if power_u2 {
        wires.push(json!(["reg.OUT", "u2.VCC"]));
        wires.push(json!(["reg.OUT", "u2.AVCC"]));
    }

    let scene = json!({
        "format": 1,
        "parts": {
            "u1": { "type": "atmega328p-dip28", "firmware": "build/two_delays.hex" },
            "u2": { "type": "atmega328p-dip28", "firmware": "build/two_delays.hex" },
            "bat_mcu": { "type": "battery-9v" },
            "reg": { "type": "lm7805-to220" },
            "bat_led": { "type": "battery-aa-4x" },
            "r_led": { "type": "resistor-axial", "resistance": "390" },
            "led_bat": { "type": "led-5mm" }
        },
        "wires": wires,
        "ground": "u1.GND"
    });
    fs::write(
        dir.path().join("scene.jsonc"),
        serde_json::to_string_pretty(&scene).unwrap(),
    )
    .unwrap();
    fs::create_dir_all(dir.path().join("tests")).unwrap();
    fs::write(dir.path().join("tests/a.test"), test).unwrap();
    dir
}

/// Checks that `led_bat` (4xAA 6.0 V pack with 0.9 ohm internal resistance -> 390 ohm resistor ->
/// red Kingbright WP7113ID LED, Vf ~ 1.90 V at 10 mA) is lit and agrees with Ohm's law.
fn assert_battery_led_ohms_law(label: &str, led: &Value, v_bat_pin: &Value, v_anode_pin: &Value) {
    assert_eq!(led["data"]["value"]["state"], "lit", "{label}: {led}");
    let current_a = led["data"]["value"]["i"].as_f64().unwrap();
    let v_bat = v_bat_pin["data"]["value"]["v"].as_f64().unwrap();
    let vf = v_anode_pin["data"]["value"]["v"].as_f64().unwrap();

    // Kingbright WP7113ID forward fit passes through (1.90 V, 10 mA) and (2.00 V, 20 mA).
    assert!(
        (1.85..=1.95).contains(&vf),
        "{label}: expected LED forward voltage near 1.90 V, got {vf} V"
    );
    // 4xAA pack Thevenin source: 6.0 V EMF in series with 0.9 ohm internal resistance.
    let expected_v_bat = 6.0 - current_a * 0.9;
    assert!(
        (v_bat - expected_v_bat).abs() < 1e-3,
        "{label}: v_bat={v_bat} V vs 6.0 - {current_a}*0.9 = {expected_v_bat} V"
    );
    // Ohm's law across the 390 ohm series resistor and across the full loop.
    let ohms_resistor = (v_bat - vf) / 390.0;
    let ohms_loop = (6.0 - vf) / (390.0 + 0.9);
    assert!(
        (current_a - ohms_resistor).abs() < 1e-5,
        "{label}: led current {current_a} A vs (v_bat - vf)/390 = {ohms_resistor} A"
    );
    assert!(
        (current_a - ohms_loop).abs() < 1e-5,
        "{label}: led current {current_a} A vs (6.0 - vf)/390.9 = {ohms_loop} A"
    );
    // With nominal Vf ~ 1.90 V: (6.0 - 1.90) / 390.9 = 10.49 mA.
    assert!(
        (0.0103..=0.0107).contains(&current_a),
        "{label}: expected ~10.5 mA, got {} mA",
        current_a * 1e3
    );
}

#[test]
fn two_chips_with_one_unpowered_keeps_the_rest_running() {
    let main_test = "\
open
get @led_bat
get @r_led.a
get @led_bat.anode
expect @led_bat lit
expect @u2.PB5 low
expect @u2.PD1 low
expect @u2.VCC < 0.01V
expect @u2.AVCC < 0.01V
expect @u2.PC6 < 0.01V
step --until @u1.PB5 high --timeout 150ms
expect @u1.PB5 high
step --until serial contains \"boot\" --timeout 100ms
step --until @u1.PB5 low --timeout 100ms
expect @u1.PB5 low
step --until @u1.PB5 high --timeout 100ms
expect @u1.PB5 high
step --until serial contains \"tick\" --timeout 100ms
snapshot
get @led_bat
get @r_led.a
get @led_bat.anode
expect @led_bat lit
expect @u2.PB5 low
expect @u2.PD1 low
expect @u2.VCC < 0.01V
expect @u2.AVCC < 0.01V
expect @u2.PC6 < 0.01V
step 900ms
snapshot
get @led_bat
get @r_led.a
get @led_bat.anode
expect @led_bat lit
expect @u2.PB5 low
expect @u2.PD1 low
expect @u2.VCC < 0.01V
expect @u2.AVCC < 0.01V
expect @u2.PC6 < 0.01V
expect no diagnostics
";

    let dir = two_chip_project(false, main_test);

    // 1. `orbe check` passes with one `scene.no_supply` warning naming `u2` and not `u1`.
    let check_text = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(
        check_text.code, 0,
        "{}{}",
        check_text.stdout, check_text.stderr
    );
    let expected_msg = "`u2` has no supply: no source reaches its `VCC` or `AVCC`, so it stays off and its firmware will not run";
    assert!(
        check_text
            .stdout
            .contains(&format!("warning[scene.no_supply]: {expected_msg}")),
        "{}",
        check_text.stdout
    );
    assert!(
        !check_text.stdout.contains("`u1`"),
        "warning should not name the powered chip u1:\n{}",
        check_text.stdout
    );
    assert!(
        check_text.stdout.contains("scene.jsonc: ok, "),
        "{}",
        check_text.stdout
    );

    let check_json = orbe(dir.path(), &["check", "scene.jsonc", "--json"]).json();
    assert_eq!(check_json["ok"], true, "{check_json}");
    let diags = check_json["data"]["diagnostics"].as_array().unwrap();
    assert_eq!(diags.len(), 1, "{check_json}");
    assert_eq!(diags[0]["code"], "scene.no_supply", "{check_json}");
    assert_eq!(diags[0]["message"], expected_msg, "{check_json}");

    // 1, 2, 3, 4. Full >1 s simulation run.
    let run = orbe(dir.path(), &["test", "--json", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let run_json = run.json();
    let replies: Vec<&Value> = run_json["data"]["tests"][0]["replies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r["reply"])
        .collect();

    // `open` warns once with `scene.no_supply` naming `#u2` and not `u1`, with no errors.
    let open = replies[0];
    assert_eq!(open["ok"], true, "{open}");
    let open_diags = open["data"]["diagnostics"].as_array().unwrap();
    assert!(
        open_diags.iter().all(|d| d["severity"] == "warning"
            && matches!(d["code"].as_str(), Some("scene.no_supply" | "net.floating"))),
        "unexpected open diagnostics: {open}"
    );
    let no_supply: Vec<&Value> = open_diags
        .iter()
        .filter(|d| d["code"] == "scene.no_supply")
        .collect();
    assert_eq!(no_supply.len(), 1, "{open}");
    assert_eq!(no_supply[0]["refs"], json!(["#u2"]), "{open}");
    assert!(
        !no_supply[0]["message"].as_str().unwrap().contains("u1"),
        "{open}"
    );

    // Battery LED matches Ohm's law at t=0, mid-run (~156 ms), and end (>1.05 s).
    assert_battery_led_ohms_law("t=0", replies[1], replies[2], replies[3]);
    assert_battery_led_ohms_law("mid-run", replies[19], replies[20], replies[21]);
    assert_battery_led_ohms_law("end", replies[30], replies[31], replies[32]);

    // Powered chip `u1` toggled PB5 and printed clean serial; unpowered `u2` contributed nothing.
    let mid_snap = replies[18];
    assert_eq!(mid_snap["data"]["serial"], "boot\ntick", "{mid_snap}");
    assert_eq!(mid_snap["data"]["serial_held"], 0, "{mid_snap}");

    let end_snap = replies[29];
    assert!(
        end_snap["t_ps"].as_u64().unwrap() > 1_000_000_000_000,
        "run should exceed 1 s: {end_snap}"
    );
    let end_lines: Vec<&str> = end_snap["data"]["serial"]
        .as_str()
        .unwrap()
        .lines()
        .collect();
    assert_eq!(end_lines.len(), 10, "{end_snap}");
    assert!(
        end_lines.iter().all(|&line| line == "tick"),
        "expected only clean u1 ticks with no u2 serial or reboot: {end_snap}"
    );
    assert_eq!(end_snap["data"]["serial_held"], 0, "{end_snap}");

    // 3 (exhaustive). Neither `u2.PB5` nor `u2.PD1` (UART TX) ever rises across the entire 1.1 s.
    for pin in ["@u2.PB5", "@u2.PD1"] {
        let quiet = two_chip_project(
            false,
            &format!("open\nstep --until {pin} high --timeout 1.1s\n"),
        );
        let res = orbe(quiet.path(), &["test", "--json", "-v"]);
        assert_eq!(
            res.code, 1,
            "{pin} should stay low for the whole 1.1 s run:\n{}",
            res.stdout
        );
        let entry = &res.json()["data"]["tests"][0];
        assert_eq!(entry["error"]["code"], "until_timeout", "{pin}: {entry}");
        assert_eq!(
            entry["replies"][1]["reply"]["t_ps"], 1_100_000_000_000u64,
            "{pin} timed out early: {entry}"
        );
    }

    // 5. Powering `u2` in the same scene removes `scene.no_supply` and makes `u2` run too.
    let powered_test = "\
open
step --until @u2.PB5 high --timeout 150ms
expect @u1.PB5 high
expect @u2.PB5 high
expect @u2.PD1 high
step --until @u2.PD1 low --timeout 50ms
step --until @u2.PB5 low --timeout 50ms
expect @u1.PB5 low
expect @u2.PB5 low
step --until @u2.PB5 high --timeout 100ms
expect @u1.PB5 high
expect @u2.PB5 high
step 100ms
get @led_bat
get @r_led.a
get @led_bat.anode
expect @led_bat lit
expect no diagnostics
";
    let powered = two_chip_project(true, powered_test);

    let check_powered = orbe(powered.path(), &["check", "scene.jsonc", "--json"]).json();
    assert_eq!(check_powered["ok"], true, "{check_powered}");
    assert_eq!(
        check_powered["data"]["diagnostics"],
        json!([]),
        "powering u2 removes scene.no_supply: {check_powered}"
    );

    let run_powered = orbe(powered.path(), &["test", "--json", "-v"]);
    assert_eq!(
        run_powered.code, 0,
        "{}{}",
        run_powered.stdout, run_powered.stderr
    );
    let powered_json = run_powered.json();
    let powered_replies: Vec<&Value> = powered_json["data"]["tests"][0]["replies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r["reply"])
        .collect();
    let powered_open_diags = powered_replies[0]["data"]["diagnostics"]
        .as_array()
        .unwrap();
    assert!(
        powered_open_diags
            .iter()
            .all(|d| d["severity"] == "warning" && d["code"] == "net.floating"),
        "open reports no scene.no_supply or error once u2 is powered: {}",
        powered_replies[0]
    );
    assert_battery_led_ohms_law(
        "both-powered",
        powered_replies[13],
        powered_replies[14],
        powered_replies[15],
    );
}
