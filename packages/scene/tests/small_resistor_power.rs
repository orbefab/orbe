//! 0603/0805 resistor power ratings: a swapped sensor lead burns a small resistor and warns,
//! while modules wired right and internal stand-in resistances stay quiet.

use std::fs;
use std::path::Path;

use orbe_engine::Session;
use orbe_model::Time;
use orbe_scene::Files;

use crate::common;

const MS: u64 = 1_000_000_000;

const SUPPLY: &str = r#"{
  "format": 1,
  "pins": { "pos": [1], "neg": [2] },
  "params": { "voltage": { "unit": "V", "required": true, "sets": "/voltage" } },
  "model": { "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" } }
}
"#;

/// Idle AVR firmware (`rjmp -1` at address 0).
const IDLE_HEX: &str = ":02000000FFCF30\n:00000001FF\n";

fn run_scene(project: &Path, scene_json: &str, ms: u64) -> Vec<String> {
    let scene = project.join("scene.jsonc");
    fs::write(&scene, scene_json).unwrap();
    let netlist =
        orbe_scene::read(&Files::disk(), &scene).unwrap_or_else(|found| panic!("{found:#?}"));
    let mut session = Session::open_json(netlist.json.as_bytes(), &netlist.blobs).unwrap();
    session.advance_to(Time::from_ps(ms * MS));
    session
        .diagnostics()
        .iter()
        .filter(|d| d.code() != "net.floating")
        .map(|d| format!("{} {}", d.code(), d.refs()[0]))
        .collect()
}

fn water_scene(swapped: bool) -> String {
    let (vcc_wire, s_wire) = if swapped {
        (r#"["nano.A0", "sensor.VCC"]"#, r#"["nano.5V", "sensor.S"]"#)
    } else {
        (r#"["nano.5V", "sensor.VCC"]"#, r#"["nano.A0", "sensor.S"]"#)
    };
    format!(
        r#"{{
  "format": 4,
  "parts": {{
    "nano": {{ "type": "nano-board", "firmware": "idle.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "sensor": {{ "type": "water-level-sensor", "water": 0 }}
  }},
  "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }},
  "nets": {{ "GND": "nano.GND" }},
  "wires": [
    {vcc_wire},
    ["nano.GND", "sensor.GND"],
    {s_wire}
  ]
}}"#
    )
}

#[test]
fn water_sensor_with_swapped_s_and_vcc_warns_on_r2_and_wired_right_is_clean() {
    let project = common::project("nano-button");
    fs::write(project.path().join("idle.hex"), IDLE_HEX).unwrap();

    let right = run_scene(project.path(), &water_scene(false), 100);
    assert!(right.is_empty(), "wired right should be clean: {right:?}");

    let swapped = run_scene(project.path(), &water_scene(true), 100);
    assert!(
        swapped
            .iter()
            .any(|line| line == "rating.power #sensor__r2.p" || line == "rating.power sensor__r2.p"),
        "expected rating.power on sensor__r2.p when S and VCC are swapped, got: {swapped:?}"
    );
}

#[test]
fn mq2_and_fc51_and_batteries_do_not_warn_on_internal_or_board_resistors() {
    let project = common::project("nano-button");
    fs::create_dir_all(project.path().join("supply")).unwrap();
    fs::write(project.path().join("supply/part.jsonc"), SUPPLY).unwrap();

    for (part, volts) in [("gas-sensor-mq2", 5.0), ("ir-obstacle-fc51", 5.0)] {
        let scene = format!(
            r#"{{
  "format": 4,
  "parts": {{
    "v1": {{ "type": "./supply/part.jsonc", "voltage": {volts} }},
    "u": {{ "type": "{part}" }}
  }},
  "wires": [["v1.pos", "u.VCC"], ["v1.neg", "u.GND"]],
  "ground": "v1.neg"
}}"#
        );
        let got = run_scene(project.path(), &scene, 100);
        assert!(got.is_empty(), "{part} at {volts}V warned: {got:?}");
    }

    // 4xAA at ~500 mA (11.1 ohm load -> 6 V / 12 ohm = 500 mA): r_int takes 0.225 W and stays quiet.
    let aa_scene = r#"{
  "format": 4,
  "parts": {
    "bat": { "type": "battery-aa-4x" },
    "load": { "type": "resistor-sqp15", "resistance": "12" }
  },
  "wires": [["bat.pos", "load.a"], ["bat.neg", "load.b"]],
  "ground": "bat.neg"
}"#;
    let got = run_scene(project.path(), aa_scene, 100);
    assert!(
        !got.iter().any(|line| line.contains("rating.power")),
        "battery-aa-4x warned rating.power: {got:?}"
    );

    // Waveshare 1.3" ST7789 on a 5 V Uno (BL driven high): panel VDD/backlight warn as expected,
    // and r1 (10 ohm, unrated because Waveshare publishes no size) stays quiet on rating.power.
    fs::write(project.path().join("idle.hex"), IDLE_HEX).unwrap();
    let lcd_scene = r#"{
  "format": 4,
  "parts": {
    "uno": { "type": "uno-board", "firmware": "idle.hex" },
    "usb": { "type": "usb-cable-b" },
    "lcd": { "type": "lcd-st7789-240x240" }
  },
  "layout": { "uno": { "at": [0, 0, 0] }, "usb": { "mate": "uno.usb" } },
  "nets": { "GND": "uno.GND" },
  "wires": [
    ["uno.5V", "lcd.VCC"],
    ["uno.GND", "lcd.GND"],
    ["uno.5V", "lcd.BL"],
    ["uno.D11", "lcd.DIN"],
    ["uno.D13", "lcd.CLK"],
    ["uno.D10", "lcd.CS"],
    ["uno.D9", "lcd.DC"],
    ["uno.D8", "lcd.RST"]
  ]
}"#;
    let got = run_scene(project.path(), lcd_scene, 100);
    assert!(
        !got.iter().any(|line| line.contains("rating.power")),
        "lcd-st7789-240x240 on Uno warned rating.power: {got:?}"
    );
}
