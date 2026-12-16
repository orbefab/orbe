//! What the preview gate opens, run end to end through `orbe` as a user runs a scene. A build
//! with `--features preview` checks, lints and runs each scene through a session. The default
//! build, which a release ships, refuses the same scene. A feature's launch PR keeps its run
//! here, without the `cfg`, and drops its refusal.

#[path = "../../../packages/scene/tests/common/mod.rs"]
mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

struct Run {
    code: i32,
    stdout: String,
}

/// Runs `orbe` in `dir`.
fn orbe(dir: &Path, args: &[&str]) -> Run {
    let output = Command::new(env!("CARGO_BIN_EXE_orbe"))
        .args(args)
        .current_dir(dir)
        .env_remove("ORBE_TEST_STEP_BUDGET")
        .env_remove("ORBE_TEST_STEP_PROGRESS")
        .output()
        .unwrap();
    Run {
        code: output.status.code().unwrap(),
        stdout: String::from_utf8(output.stdout).unwrap(),
    }
}

/// A project of `files`, by path, beside the catalog parts and `registry.jsonc`.
fn project(files: &[(&str, &[u8])]) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    for (path, bytes) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    dir
}

/// A Nano lights an LED while a button is held, and the LED sits on a printed case's mount.
const MOUNTED: &str = r#"{
  "format": 5,
  "parts": {
    "case": { "type": "./case" },
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "usb": { "type": "usb-cable-mini-b" },
    "btn1": { "type": "tactile-switch-6mm" },
    "r2": { "type": "resistor-axial", "resistance": "10k" },
    "r1": { "type": "resistor-axial", "resistance": "220" },
    "led1": { "type": "led-5mm" },
  },
  "wires": [
    ["nano.D2", "btn1.a"],
    ["btn1.b", "nano.5V"],
    ["nano.D2", "r2.a"],
    ["r2.b", "nano.GND"],
    ["nano.D13", "r1.a"],
    ["r1.b", "led1.anode"],
    ["led1.cathode", "nano.GND"],
  ],
  "layout": {
    "case": { "at": [0, 0, 0] },
    "nano": { "at": [0, 80, 0] },
    "usb": { "mate": "nano.usb" },
    "btn1": { "at": [0, 140, 0] },
    "r2": { "at": [30, 140, 0] },
    "r1": { "at": [60, 140, 0] },
    "led1": { "mount": "case.top" },
  },
}"#;

/// A printed case, a 40 x 30 x 20 mm block from (5, -10, 0), with a mount `top` at height `z`.
fn case(z: u32) -> String {
    format!(
        r#"{{
  "format": 14, "part": "case", "version": "0.1.0", "title": "Case", "license": "MIT",
  "fit": "mesh",
  "mounts": {{ "top": {{ "at": [25, 5, {z}], "hole": 3.0 }} }},
}}"#
    )
}

/// [`MOUNTED`], with the case's mount at height `z` and a test that presses the button.
fn mounted(z: u32) -> TempDir {
    let glb = fs::read(
        common::repo()
            .join("packages/scene/tests/fixtures/mechanics/parts/test-case/test-case.glb"),
    )
    .unwrap();
    let hex = fs::read(common::firmware()).unwrap();
    let test = "open\nstep 100ms\nexpect @led1 off\npress @btn1\n\
                step --until @led1 lit --timeout 50ms\nexpect @nano.D13 high\nclose\n";
    project(&[
        ("scene.jsonc", MOUNTED.as_bytes()),
        ("case/part.jsonc", case(z).as_bytes()),
        ("case/case.glb", &glb),
        ("build/button.ino.hex", &hex),
        ("tests/a.test", test.as_bytes()),
    ])
}

#[cfg(feature = "preview")]
#[test]
fn a_part_on_a_printed_case_s_mount_checks_fits_and_runs() {
    let dir = mounted(20);
    let check = orbe(dir.path(), &["check"]);
    assert_eq!(check.code, 0, "{}", check.stdout);
    let lint = orbe(dir.path(), &["lint"]);
    assert_eq!(lint.code, 0, "{}", lint.stdout);
    assert_eq!(lint.stdout, "scene.jsonc: no warnings\n");
    let test = orbe(dir.path(), &["test"]);
    assert_eq!(test.code, 0, "{}", test.stdout);
    assert!(test.stdout.contains("PASS tests/a.test"), "{}", test.stdout);
}

#[cfg(feature = "preview")]
#[test]
fn the_fit_check_finds_a_part_mounted_into_the_case_s_solid() {
    let dir = mounted(15);
    let lint = orbe(dir.path(), &["lint"]);
    assert_eq!(lint.code, 0, "{}", lint.stdout);
    assert!(
        lint.stdout
            .contains("warning[scene.fit]: `led1` cuts 5.0 mm into `case`"),
        "{}",
        lint.stdout
    );
}

#[cfg(not(feature = "preview"))]
#[test]
fn the_default_build_refuses_a_scene_that_mounts() {
    let check = orbe(mounted(20).path(), &["check"]);
    assert_eq!(check.code, 1, "{}", check.stdout);
    assert!(
        check
            .stdout
            .contains("format 5 is newer than this binary reads"),
        "{}",
        check.stdout
    );
}

/// An ATmega328P at 5 V fills an SH1106 panel on a 3.3 V rail over I2C, as the engine's
/// `atmega-sh1106` circuit does, page by page from the column its D2 strap picks.
const FILLED: &str = r#"{
  "format": 4,
  "parts": {
    "v5": { "type": "./supply", "voltage": "5" },
    "v3": { "type": "./supply", "voltage": "3.3" },
    "mcu": { "type": "atmega328p-dip28", "firmware": "build/fill.hex" },
    "oled": { "type": "./panel" },
    "rscl": { "type": "resistor-axial", "resistance": "4.7k" },
    "rsda": { "type": "resistor-axial", "resistance": "4.7k" },
    "rres": { "type": "resistor-axial", "resistance": "4.7k" },
    "rstart": { "type": "resistor-axial", "resistance": "10k" },
  },
  "wires": [
    ["v5.pos", "mcu.VCC"], ["v5.pos", "mcu.AVCC"], ["v5.neg", "mcu.GND"],
    ["v3.pos", "oled.VDD"], ["v3.neg", "oled.VSS"], ["v3.neg", "v5.neg"],
    ["oled.SCL", "mcu.PC5"], ["oled.SDA", "mcu.PC4"],
    ["rscl.a", "v3.pos"], ["rscl.b", "mcu.PC5"],
    ["rsda.a", "v3.pos"], ["rsda.b", "mcu.PC4"],
    ["rres.a", "v3.pos"], ["rres.b", "oled.RES"],
    ["rstart.a", "v3.pos"], ["rstart.b", "mcu.PD2"],
  ],
  "ground": "v5.neg",
}"#;

const SUPPLY: &str = r#"{
  "format": 1, "part": "supply", "version": "0.1.0", "title": "Supply", "license": "MIT",
  "pins": { "pos": [1], "neg": [2] },
  "params": { "voltage": { "unit": "V", "required": true, "sets": "/voltage" } },
  "model": { "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" } },
}"#;

/// A 128 x 64 panel with an SH1106 on I2C at 0x3C, with the engine circuit's values.
const PANEL: &str = r#"{
  "format": 12, "part": "panel", "version": "0.1.0", "title": "SH1106 panel", "license": "MIT",
  "pins": { "VDD": [1], "VSS": [2], "SCL": [3], "SDA": [4], "RES": [5] },
  "model": {
    "kind": "sh1106",
    "address": 60,
    "low_drop": { "value": 0.0, "unit": "V", "source": "user" },
    "low_resistance": { "value": 133.333, "unit": "ohm", "source": "user" },
    "input_threshold": {
      "low": { "value": 0.2, "unit": "1", "source": "user" },
      "high": { "value": 0.8, "unit": "1", "source": "user" },
    },
    "pins": { "VDD": "VDD", "VSS": "VSS", "SCL": "SCL", "SDA": "SDA", "RES": "RES" },
  },
  "readings": { "screen": { "of": "screen" } },
}"#;

/// [`FILLED`], with the engine circuit's sketch and a test that the glass fills.
fn filled() -> TempDir {
    let circuit = common::repo().join("packages/engine/tests/circuits/atmega-sh1106/netlist.json");
    let netlist: serde_json::Value = serde_json::from_slice(&fs::read(circuit).unwrap()).unwrap();
    let mcu = netlist["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["name"] == "mcu")
        .unwrap();
    let hex = mcu["firmware"].as_str().unwrap();
    let full = format!("{}\n", "#".repeat(128)).repeat(64);
    // The sketch starts 66 ms after power-on and sends its last page before 130 ms.
    let test = "open\nstep 130ms\nexpect @oled.screen shows tests/full.screen\n\
                expect no diagnostics\nclose\n";
    project(&[
        ("scene.jsonc", FILLED.as_bytes()),
        ("supply/part.jsonc", SUPPLY.as_bytes()),
        ("panel/part.jsonc", PANEL.as_bytes()),
        ("build/fill.hex", hex.as_bytes()),
        ("tests/full.screen", full.as_bytes()),
        ("tests/a.test", test.as_bytes()),
    ])
}

#[cfg(feature = "preview")]
#[test]
fn an_sh1106_panel_fills_through_a_session() {
    let dir = filled();
    let test = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(test.code, 0, "{}", test.stdout);
    assert!(
        test.stdout
            .contains("oled.screen sh1106 128x64 on, 8192 pixels lit, as tests/full.screen"),
        "{}",
        test.stdout
    );
}

#[cfg(not(feature = "preview"))]
#[test]
fn the_default_build_refuses_an_sh1106_panel() {
    let check = orbe(filled().path(), &["check"]);
    assert_eq!(check.code, 1, "{}", check.stdout);
    assert!(
        check
            .stdout
            .contains("the engine model `sh1106` is not in this orbe yet"),
        "{}",
        check.stdout
    );
}
