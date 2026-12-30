//! What the preview gate opens, run end to end through `orbe` as a user runs a scene. A build
//! with `--features preview` checks, lints and runs each scene through a session. The default
//! build, which a release ships, refuses the same scene. A feature's launch PR keeps its run
//! here, without the `cfg`, and drops its refusal.

use crate::common;
use crate::files::{SUPPLY, project};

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

/// A Nano lights an LED while a button is held, and the LED sits on a printed case's mount.
const MOUNTED: &str = r#"{
  "format": 4,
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
  "format": 13, "part": "case", "version": "0.1.0", "title": "Case", "license": "MIT",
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
    assert!(!check.stdout.contains("warning["), "{}", check.stdout);
    let test = orbe(dir.path(), &["test"]);
    assert_eq!(test.code, 0, "{}", test.stdout);
    assert!(test.stdout.contains("PASS tests/a.test"), "{}", test.stdout);
}

#[cfg(not(feature = "preview"))]
#[test]
fn the_default_build_refuses_a_scene_that_mounts() {
    let check = orbe(mounted(20).path(), &["check"]);
    assert_eq!(check.code, 1, "{}", check.stdout);
    for refusal in [
        "error[scene.syntax]: a part has no key `fit`",
        "error[scene.syntax]: a part has no key `mounts`",
        "error[scene.layout]: a placement has no key `mount`",
    ] {
        assert!(check.stdout.contains(refusal), "{}", check.stdout);
    }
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

/// A 128 x 64 panel with an SH1106 on I2C at 0x3C, with the engine circuit's values.
const PANEL: &str = r#"{
  "format": 13, "part": "panel", "version": "0.1.0", "title": "SH1106 panel", "license": "MIT",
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

/// A Nano drives an RF-300FA motor on a 6 V pack through half an L298, with a 1N4007 from each
/// output to each rail.
const DRIVEN: &str = r#"{
  "format": 4,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/drive.hex" },
    "usb": { "type": "usb-cable-mini-b" },
    "bat": { "type": "battery-aa-4x" },
    "drv": { "type": "./driver" },
    "motor": { "type": "dc-motor-rf300fa" },
    "d1": { "type": "diode-1n4007" },
    "d2": { "type": "diode-1n4007" },
    "d3": { "type": "diode-1n4007" },
    "d4": { "type": "diode-1n4007" },
  },
  "wires": [
    ["bat.pos", "drv.VS"], ["bat.neg", "drv.GND"], ["drv.SENSE", "drv.GND"],
    ["nano.5V", "drv.VSS"], ["nano.GND", "drv.GND"],
    ["nano.D9", "drv.EN"], ["nano.D8", "drv.IN1"], ["nano.D7", "drv.IN2"],
    ["drv.OUT1", "motor.+"], ["drv.OUT2", "motor.-"],
    ["drv.OUT1", "d1.anode"], ["d1.cathode", "drv.VS"],
    ["drv.OUT2", "d2.anode"], ["d2.cathode", "drv.VS"],
    ["d3.anode", "drv.GND"], ["d3.cathode", "drv.OUT1"],
    ["d4.anode", "drv.GND"], ["d4.cathode", "drv.OUT2"],
  ],
  "layout": {
    "nano": { "at": [0, 80, 0] },
    "usb": { "mate": "nano.usb" },
  },
}"#;

/// Half an L298 with the values of the engine's `h-bridge-l298` circuits, and its ratings from
/// ST's DS0218 Rev 5.
const DRIVER: &str = r#"{
  "format": 13, "part": "driver", "version": "0.1.0", "title": "Half an L298", "license": "MIT",
  "pins": { "VS": [1], "VSS": [2], "GND": [3], "EN": [4], "IN1": [5], "IN2": [6],
            "OUT1": [7], "OUT2": [8], "SENSE": [9] },
  "model": {
    "kind": "h_bridge",
    "control": "half_bridges",
    "pins": { "vs": "VS", "vcc": "VSS", "gnd": "GND", "enable": "EN", "in1": "IN1", "in2": "IN2",
              "standby": "EN", "out1": "OUT1", "out2": "OUT2", "sense": "SENSE" },
    "source": { "drop": { "value": 0.70, "unit": "V", "source": "user" }, "resistance": { "value": 0.65, "unit": "ohm", "source": "user" } },
    "sink": { "drop": { "value": 0.70, "unit": "V", "source": "user" }, "resistance": { "value": 0.50, "unit": "ohm", "source": "user" } },
    "input_threshold": {
      "low": { "value": 1.5, "unit": "V", "source": "user" },
      "high": { "value": 2.3, "unit": "V", "source": "user" },
    },
    "input_resistance": { "value": 166667.0, "unit": "ohm", "source": "user" },
    "input_delays": { "source_on": { "value": 2000000, "unit": "ps", "source": "user" }, "source_off": { "value": 1500000, "unit": "ps", "source": "user" }, "sink_on": { "value": 1600000, "unit": "ps", "source": "user" }, "sink_off": { "value": 700000, "unit": "ps", "source": "user" } },
    "enable_delays": { "source_on": { "value": 300000, "unit": "ps", "source": "user" }, "source_off": { "value": 3000000, "unit": "ps", "source": "user" }, "sink_on": { "value": 250000, "unit": "ps", "source": "user" }, "sink_off": { "value": 2200000, "unit": "ps", "source": "user" } },
    "vs": { "min": { "value": 4.8, "unit": "V", "source": "user" }, "release": { "value": 2.5, "unit": "V", "source": "user" },
      "off_current": { "value": 0.001, "unit": "A", "source": "user" }, "low_current": { "value": 0.00325, "unit": "A", "source": "user" },
      "high_current": { "value": 0.0125, "unit": "A", "source": "user" } },
    "vcc": { "min": { "value": 4.5, "unit": "V", "source": "user" }, "release": { "value": 2.5, "unit": "V", "source": "user" },
      "off_current": { "value": 0.0015, "unit": "A", "source": "user" }, "low_current": { "value": 0.006, "unit": "A", "source": "user" },
      "high_current": { "value": 0.00175, "unit": "A", "source": "user" } },
    "ratings": {
      "output_current": { "value": 2.0, "unit": "A", "source": "user" }, "power": { "value": 25.0, "unit": "W", "source": "user" },
      "vs_voltage": { "value": 50.0, "unit": "V", "source": "user" }, "vcc_voltage": { "value": 7.0, "unit": "V", "source": "user" },
      "input_voltage": { "value": 7.0, "unit": "V", "source": "user" }, "input_below_gnd": { "value": 0.3, "unit": "V", "source": "user" },
      "sense_voltage": { "value": 2.3, "unit": "V", "source": "user" }, "sense_below_gnd": { "value": 1.0, "unit": "V", "source": "user" },
    },
  },
}"#;

/// What the shaft does through the sketch's drives. 200 ms of brake leave it a tenth of
/// its speed, and 200 ms of coast two thirds.
const DRIVES: &str = r"open
step --until @nano.D8 high
# Forward at full duty, unloaded.
step 298ms
expect @motor.rpm > 5300rpm
expect @motor.rpm < 5500rpm
# Half duty. With no load the winding's current stops in each off time, so it falls little.
step 300ms
expect @motor.rpm > 5000rpm
expect @motor.rpm < 5200rpm
step 200ms
expect @motor.rpm > 5300rpm
# 200 ms of brake, both outputs low, takes nine tenths of the speed.
step 200ms
expect @motor.rpm < 600rpm
step 300ms
expect @motor.rpm > 5300rpm
# 200 ms of coast, both outputs off, leaves the friction alone to slow it.
step 200ms
expect @motor.rpm > 3500rpm
# Reverse.
step 300ms
expect @motor.rpm < -5200rpm
expect @drv.p < 1W
# As a drive lets go, the winding's current runs back into the pack through two diodes, which
# puts the pack and two diode drops across a 6 V motor.
expect warning rating.voltage @motor
close
";

fn driven() -> TempDir {
    drives(DRIVEN, DRIVES)
}

fn drives(scene: &str, test: &str) -> TempDir {
    let hex = common::repo().join("apps/orbe/tests/firmware/drive/drive.hex");
    project(&[
        ("scene.jsonc", scene.as_bytes()),
        ("driver/part.jsonc", DRIVER.as_bytes()),
        ("build/drive.hex", &fs::read(hex).unwrap()),
        ("tests/a.test", test.as_bytes()),
    ])
}

#[cfg(feature = "preview")]
#[test]
fn an_l298_drives_brakes_and_reverses_a_motor() {
    let test = orbe(driven().path(), &["test", "-v"]);
    assert_eq!(test.code, 0, "{}", test.stdout);
}

/// The wire from D8 to IN1 is missing, so the motor stands still.
#[cfg(feature = "preview")]
#[test]
fn a_driver_s_input_with_no_wire_fails_the_test_and_names_its_net() {
    let wire = r#"["nano.D8", "drv.IN1"], "#;
    assert!(DRIVEN.contains(wire));
    let test = "open\nstep 100ms\nexpect @motor.rpm < 1rpm\nclose\n";
    let dir = drives(&DRIVEN.replace(wire, ""), test);
    let test = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(test.code, 1, "{}", test.stdout);
    assert!(
        test.stdout.contains("net.floating") && test.stdout.contains("drv.IN1"),
        "{}",
        test.stdout
    );
}

#[cfg(not(feature = "preview"))]
#[test]
fn the_default_build_refuses_a_part_that_names_an_h_bridge() {
    let check = orbe(driven().path(), &["check"]);
    assert_eq!(check.code, 1, "{}", check.stdout);
    let refusal = "the engine model `h_bridge` is not in this orbe yet";
    assert!(check.stdout.contains(refusal), "{}", check.stdout);
}

/// An ESP32-S3 board and a CST9217, wired as the engine's `cst9217` tests wire theirs. `GPIO4`
/// asks the sketch to read by interrupt, and `GPIO5` keeps the chip awake.
const TOUCHED: &str = r#"{
  "format": 4,
  "parts": {
    "board": { "type": "esp32s3-devkitc-1", "app": "build/app.bin", "partitions": "build/partitions.bin" },
    "usb": { "type": "usb-cable-micro-b" },
    "tp": { "type": "./touch" },
    "rsda": { "type": "resistor-axial", "resistance": "2.2k" },
    "rscl": { "type": "resistor-axial", "resistance": "2.2k" },
    "rint": { "type": "resistor-axial", "resistance": "10k" },
  },
  "wires": [
    ["board.3V3", "tp.VCC"], ["board.GND", "tp.GND"],
    ["board.GPIO9", "tp.SDA"], ["board.GPIO10", "tp.SCL"],
    ["board.GPIO7", "tp.INT"], ["board.GPIO8", "tp.RST"],
    ["rsda.a", "tp.VCC"], ["rsda.b", "tp.SDA"],
    ["rscl.a", "tp.VCC"], ["rscl.b", "tp.SCL"],
    ["rint.a", "tp.VCC"], ["rint.b", "tp.INT"],
    ["board.GPIO4", "tp.VCC"], ["board.GPIO5", "tp.VCC"],
  ],
  "layout": {
    "board": { "at": [0, 0, 0] },
    "usb": { "mate": "board.j2" },
  },
}"#;

/// A CST9217 with the values of the engine's `cst9217` tests.
const TOUCH: &str = r#"{
  "format": 13, "part": "touch", "version": "0.1.0", "title": "CST9217", "license": "MIT",
  "pins": { "VCC": [1], "GND": [2], "SCL": [3], "SDA": [4], "INT": [5], "RST": [6] },
  "model": {
    "kind": "cst9217",
    "pins": { "VCC": "VCC", "GND": "GND", "SCL": "SCL", "SDA": "SDA", "INT": "INT", "RST": "RST" },
    "low_drop": { "value": 0.0, "unit": "V", "source": "user" },
    "low_resistance": { "value": 133.3, "unit": "ohm", "source": "user" },
    "input_threshold": {
      "low": { "value": 0.3, "unit": "1", "source": "user" },
      "high": { "value": 0.7, "unit": "1", "source": "user" },
    },
  },
}"#;

/// A person presses the glass once the chip scans it, drags to its corner and lets go.
const TOUCHES: &str = r#"open
step --until serial contains "ready CST9217" --timeout 2s
step 100ms
press @tp 233 100
step 40ms
expect serial contains "at 233 100"
press @tp 465 465
step 40ms
expect serial contains "at 465 465"
release @tp
step 40ms
expect serial contains "up"
expect no diagnostics
close
"#;

fn touched(test: &str) -> TempDir {
    let fixtures = common::repo().join("packages/scene/tests/fixtures");
    let app = orbe_scratch::program(&fixtures.join("esp32s3-stock-cst9217sensor/app.bin"));
    let table = fs::read(fixtures.join("esp32s3-stock-blink/partitions.bin")).unwrap();
    project(&[
        ("scene.jsonc", TOUCHED.as_bytes()),
        ("touch/part.jsonc", TOUCH.as_bytes()),
        ("build/app.bin", &app),
        ("build/partitions.bin", &table),
        ("tests/a.test", test.as_bytes()),
    ])
}

#[cfg(feature = "preview")]
#[test]
fn a_finger_on_a_cst9217_s_glass_reaches_the_sketch() {
    let test = orbe(touched(TOUCHES).path(), &["test", "-v"]);
    assert_eq!(test.code, 0, "{}", test.stdout);
}

#[cfg(feature = "preview")]
#[test]
fn a_press_off_a_cst9217_s_glass_is_refused() {
    let off = "open\npress @tp 466 0\nclose\n";
    let test = orbe(touched(off).path(), &["test", "-v"]);
    assert_ne!(test.code, 0, "{}", test.stdout);
    let hint = "a touch controller takes x and y from 0 to 465";
    assert!(test.stdout.contains(hint), "{}", test.stdout);
}

#[cfg(not(feature = "preview"))]
#[test]
fn the_default_build_refuses_a_part_that_names_a_cst9217() {
    let check = orbe(touched(TOUCHES).path(), &["check"]);
    assert_eq!(check.code, 1, "{}", check.stdout);
    let refusal = "the engine model `cst9217` is not in this orbe yet";
    assert!(check.stdout.contains(refusal), "{}", check.stdout);
}

/// An ESP32-S3 board and a QMI8658, wired as the engine's `qmi8658` tests wire theirs. `GPIO4` asks
/// the sketch to read by interrupt.
const MOVED: &str = r#"{
  "format": 4,
  "parts": {
    "board": { "type": "esp32s3-devkitc-1", "app": "build/app.bin", "partitions": "build/partitions.bin" },
    "usb": { "type": "usb-cable-micro-b" },
    "imu": { "type": "./motion" },
    "rsda": { "type": "resistor-axial", "resistance": "2.2k" },
    "rscl": { "type": "resistor-axial", "resistance": "2.2k" },
  },
  "wires": [
    ["board.3V3", "imu.VDD"], ["board.3V3", "imu.VDDIO"], ["board.GND", "imu.GND"],
    ["board.GPIO9", "imu.SDA"], ["board.GPIO10", "imu.SCL"], ["board.GPIO7", "imu.INT2"],
    ["imu.SA0", "imu.GND"], ["imu.CS", "imu.VDDIO"],
    ["rsda.a", "imu.VDD"], ["rsda.b", "imu.SDA"],
    ["rscl.a", "imu.VDD"], ["rscl.b", "imu.SCL"],
    ["board.GPIO4", "imu.VDD"], ["board.GPIO5", "imu.GND"],
    ["board.GPIO1", "imu.GND"], ["board.GPIO2", "imu.GND"], ["board.GPIO3", "imu.GND"],
  ],
  "layout": {
    "board": { "at": [0, 0, 0] },
    "usb": { "mate": "board.j2" },
  },
}"#;

/// A QMI8658 with the values of the engine's `qmi8658` tests.
const MOTION: &str = r#"{
  "format": 13, "part": "motion", "version": "0.1.0", "title": "QMI8658", "license": "MIT",
  "pins": {
    "VDD": [1], "VDDIO": [2], "GND": [3], "SCL": [4], "SDA": [5], "SA0": [6], "CS": [7],
    "INT1": [8], "INT2": [9],
  },
  "params": {
    "accel_x": { "unit": "g", "default": 0, "min": -16, "max": 16, "step": 0.01, "sets": "/accel_x", "live": true },
    "accel_y": { "unit": "g", "default": 0, "min": -16, "max": 16, "step": 0.01, "sets": "/accel_y", "live": true },
    "accel_z": { "unit": "g", "default": 1, "min": -16, "max": 16, "step": 0.01, "sets": "/accel_z", "live": true },
    "gyro_x": { "unit": "deg/s", "default": 0, "min": -2048, "max": 2048, "step": 1, "sets": "/gyro_x", "live": true },
    "gyro_y": { "unit": "deg/s", "default": 0, "min": -2048, "max": 2048, "step": 1, "sets": "/gyro_y", "live": true },
    "gyro_z": { "unit": "deg/s", "default": 0, "min": -2048, "max": 2048, "step": 1, "sets": "/gyro_z", "live": true },
  },
  "model": {
    "kind": "qmi8658",
    "pins": {
      "VDD": "VDD", "VDDIO": "VDDIO", "GND": "GND", "SCL": "SCL", "SDA": "SDA", "SA0": "SA0",
      "CS": "CS", "INT1": "INT1", "INT2": "INT2",
    },
    "low_resistance": { "value": 110.0, "unit": "ohm", "source": "user" },
    "input_threshold": {
      "low": { "value": 0.3, "unit": "1", "source": "user" },
      "high": { "value": 0.7, "unit": "1", "source": "user" },
    },
    "ratings": {
      "supply_voltage": { "value": 3.6, "unit": "V", "source": "user" },
      "pin_margin": { "value": 0.3, "unit": "V", "source": "user" },
    },
  },
}"#;

/// A person tilts the board and turns it.
const MOVES: &str = r#"open
step --until serial contains "0.00 0.00 1.00 g 0.0 0.0 0.0 dps" --timeout 3s
step 200ms
set @imu.accel_x 0.5
set @imu.accel_z -0.87
set @imu.gyro_z -90
step 20ms
expect serial contains "0.50 0.00 -0.87 g 0.0 0.0 -90.0 dps"
expect no diagnostics
close
"#;

fn moved() -> TempDir {
    let fixtures = common::repo().join("packages/scene/tests/fixtures");
    let app = orbe_scratch::program(&fixtures.join("esp32s3-stock-qmi8658sensor/app.bin"));
    let table = fs::read(fixtures.join("esp32s3-stock-blink/partitions.bin")).unwrap();
    project(&[
        ("scene.jsonc", MOVED.as_bytes()),
        ("motion/part.jsonc", MOTION.as_bytes()),
        ("build/app.bin", &app),
        ("build/partitions.bin", &table),
        ("tests/a.test", MOVES.as_bytes()),
    ])
}

#[cfg(feature = "preview")]
#[test]
fn a_tilt_and_a_turn_of_a_qmi8658_reach_the_sketch() {
    let test = orbe(moved().path(), &["test", "-v"]);
    assert_eq!(test.code, 0, "{}", test.stdout);
}

#[cfg(not(feature = "preview"))]
#[test]
fn the_default_build_refuses_a_part_that_names_a_qmi8658() {
    let check = orbe(moved().path(), &["check"]);
    assert_eq!(check.code, 1, "{}", check.stdout);
    let refusal = "the engine model `qmi8658` is not in this orbe yet";
    assert!(check.stdout.contains(refusal), "{}", check.stdout);
}

/// An ESP32-S3 board and an AXP2101 on its 5 V, with a battery and a key. `GPIO4` to `GPIO7` ask
/// the sketch for nothing.
const POWERED: &str = r#"{
  "format": 4,
  "parts": {
    "board": { "type": "esp32s3-devkitc-1", "app": "build/app.bin", "partitions": "build/partitions.bin" },
    "usb": { "type": "usb-cable-micro-b" },
    "power": { "type": "./power" },
    "cell": { "type": "./supply", "voltage": "3.9" },
    "key": { "type": "tactile-switch-6mm" },
    "rsda": { "type": "resistor-axial", "resistance": "2.2k" },
    "rscl": { "type": "resistor-axial", "resistance": "2.2k" },
  },
  "wires": [
    ["board.5V", "power.VBUS"], ["cell.pos", "power.BAT"], ["cell.neg", "board.GND"],
    ["board.GND", "power.GND"], ["board.GPIO9", "power.SDA"], ["board.GPIO10", "power.SCK"],
    ["rsda.a", "board.3V3"], ["rsda.b", "power.SDA"],
    ["rscl.a", "board.3V3"], ["rscl.b", "power.SCK"],
    ["key.a", "power.PWRON"], ["key.b", "board.GND"],
    ["board.GPIO4", "board.GND"], ["board.GPIO5", "board.GND"],
    ["board.GPIO6", "board.GND"], ["board.GPIO7", "board.GND"],
  ],
  "layout": {
    "board": { "at": [0, 0, 0] },
    "usb": { "mate": "board.j2" },
  },
}"#;

/// An AXP2101 with the values of the engine's `axp2101` tests.
const POWER: &str = r#"{
  "format": 13, "part": "power", "version": "0.1.0", "title": "AXP2101", "license": "MIT",
  "pins": {
    "VBUS": [1], "BAT": [2], "VSYS": [3], "GND": [4], "DCDC1": [5], "ALDO1": [6], "SCK": [7],
    "SDA": [8], "IRQ": [9], "PWROK": [10], "PWRON": [11],
  },
  "params": {
    "battery_charge": { "unit": "1", "default": 0.8, "min": 0, "max": 1, "step": 0.01, "sets": "/battery_charge", "live": true },
  },
  "model": {
    "kind": "axp2101",
    "pins": {
      "VBUS": "VBUS", "BAT": "BAT", "VSYS": "VSYS", "GND": "GND", "DCDC1": "DCDC1",
      "ALDO1": "ALDO1", "SCK": "SCK", "SDA": "SDA", "IRQ": "IRQ", "PWROK": "PWROK",
      "PWRON": "PWRON",
    },
    "rails": {
      "DCDC1": { "voltage": { "value": 3.3, "unit": "V", "source": "user" }, "on": true },
      "ALDO1": { "voltage": { "value": 3.3, "unit": "V", "source": "user" }, "on": true },
    },
    "low_resistance": { "value": 80, "unit": "ohm", "source": "user" },
    "vbus_resistance": { "value": 0.1, "unit": "ohm", "source": "user" },
    "battery_resistance": { "value": 0.05, "unit": "ohm", "source": "user" },
    "ratings": {
      "vbus_voltage": { "value": 12.0, "unit": "V", "source": "user" },
      "pin_voltage": { "value": 7.0, "unit": "V", "source": "user" },
      "below_ground": { "value": 0.3, "unit": "V", "source": "user" },
    },
  },
}"#;

/// A person presses PWR, and the battery sinks.
const POWERS: &str = r#"open
step --until serial contains " 80%, USB " --timeout 3s
expect serial contains "ready, 3.3 V rails 3300 and 3300 mV"
press @key
step 200ms
release @key
step --until serial contains "PWR short" --timeout 1s
set @power.battery_charge 0.42
step --until serial contains " 42%, USB " --timeout 1s
expect serial contains "constant current"
expect no diagnostics
close
"#;

fn powered() -> TempDir {
    let fixtures = common::repo().join("packages/scene/tests/fixtures");
    let app = orbe_scratch::program(&fixtures.join("esp32s3-stock-axp2101/app.bin"));
    let table = fs::read(fixtures.join("esp32s3-stock-blink/partitions.bin")).unwrap();
    project(&[
        ("scene.jsonc", POWERED.as_bytes()),
        ("power/part.jsonc", POWER.as_bytes()),
        ("supply/part.jsonc", SUPPLY.as_bytes()),
        ("build/app.bin", &app),
        ("build/partitions.bin", &table),
        ("tests/a.test", POWERS.as_bytes()),
    ])
}

#[cfg(feature = "preview")]
#[test]
fn a_sketch_reads_an_axp2101_and_its_key() {
    let test = orbe(powered().path(), &["test", "-v"]);
    assert_eq!(test.code, 0, "{}", test.stdout);
}

#[cfg(not(feature = "preview"))]
#[test]
fn the_default_build_refuses_a_part_that_names_an_axp2101() {
    let check = orbe(powered().path(), &["check"]);
    assert_eq!(check.code, 1, "{}", check.stdout);
    let refusal = "the engine model `axp2101` is not in this orbe yet";
    assert!(check.stdout.contains(refusal), "{}", check.stdout);
}

/// An ESP32-S3 on a 3.3 V supply, with the chip's own part file and a 32 MB flash.
const FLASHED: &str = r#"{
  "format": 4,
  "parts": {
    "v3": { "type": "./supply", "voltage": "3.3" },
    "mcu": { "type": "./chip", "app": "build/app.bin", "partitions": "build/partitions.bin" },
    "rpu": { "type": "resistor-axial", "resistance": "10k" },
  },
  "wires": [
    ["v3.pos", "mcu.VCC"], ["v3.neg", "mcu.GND"],
    ["v3.pos", "rpu.a"], ["rpu.b", "mcu.CHIP_PU"],
  ],
  "ground": "v3.neg",
}"#;

/// The sketch keeps a text in the flash's last data sector and finds it after a restart.
const FLASHES: &str = r#"open
step --until serial contains "id ef4019, 32 MB, 32 MB" --timeout 3s
step --until serial contains "found at 01fef000: kept past 16 MB" --timeout 3s
expect no diagnostics
close
"#;

fn flashed() -> TempDir {
    let fixtures = common::repo().join("packages/scene/tests/fixtures/esp32s3-stock-flash32");
    let app = orbe_scratch::program(&fixtures.join("app.bin"));
    let table = fs::read(fixtures.join("partitions.bin")).unwrap();
    let part = common::repo().join("parts/esp32s3-qfn56/part.jsonc");
    let kind = r#""kind": "esp32s3","#;
    let chip = fs::read_to_string(part).unwrap();
    assert!(chip.contains(kind));
    let chip = chip.replace(kind, &format!(r#"{kind} "flash_size": "32mb","#));
    project(&[
        ("scene.jsonc", FLASHED.as_bytes()),
        ("supply/part.jsonc", SUPPLY.as_bytes()),
        ("chip/part.jsonc", chip.as_bytes()),
        ("build/app.bin", &app),
        ("build/partitions.bin", &table),
        ("tests/a.test", FLASHES.as_bytes()),
    ])
}

#[cfg(feature = "preview")]
#[test]
fn a_sketch_uses_a_32_mb_flash_past_16_mb() {
    let test = orbe(flashed().path(), &["test", "-v"]);
    assert_eq!(test.code, 0, "{}", test.stdout);
}

#[cfg(not(feature = "preview"))]
#[test]
fn the_default_build_refuses_a_part_that_names_a_flash_size() {
    let check = orbe(flashed().path(), &["check"]);
    assert_eq!(check.code, 1, "{}", check.stdout);
    let refusal = "the engine model `esp32s3` has no key `flash_size` in this orbe yet";
    assert!(check.stdout.contains(refusal), "{}", check.stdout);
}
