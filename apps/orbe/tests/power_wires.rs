//! A supply or ground wire left out, or the two swapped, is a problem in `orbe test`, and a
//! build powered in any sound way is not.

mod live;
#[path = "registry_env.rs"]
mod registry_env;

use std::fs;

use live::{common, orbe, project};
use tempfile::TempDir;

const CLEAN: &str = "open\nstep 20ms\nexpect @nano.GND < 1V\n";

/// A copy of the Block `id` with each of `edits` made in its scene, and [`CLEAN`] as its test.
fn block(id: &str, edits: &[(&str, &str)]) -> TempDir {
    let dir = project(CLEAN);
    let from = common::repo().join("blocks").join(id);
    let mut scene = fs::read_to_string(from.join("scene.jsonc")).unwrap();
    for (old, new) in edits {
        assert_eq!(scene.matches(old).count(), 1, "{id}: {old}");
        scene = scene.replace(old, new);
    }
    fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
    for entry in fs::read_dir(from.join("build")).unwrap() {
        let entry = entry.unwrap().path();
        fs::copy(
            &entry,
            dir.path().join("build").join(entry.file_name().unwrap()),
        )
        .unwrap();
    }
    dir
}

/// A Nano with `parts` and `wires`, on its USB cable when `usb`.
fn nano(usb: bool, parts: &str, wires: &str) -> TempDir {
    let dir = project(CLEAN);
    let (cable, mate) = if usb {
        (
            r#", "usb": { "type": "usb-cable-mini-b" }"#,
            r#", "usb": { "mate": "nano.usb" }"#,
        )
    } else {
        ("", "")
    };
    fs::write(
        dir.path().join("scene.jsonc"),
        format!(
            r#"{{ "format": 4, "parts": {{ "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }}{cable}{parts} }}, "nets": {{ "GND": "nano.GND" }}, "layout": {{ "nano": {{ "at": [0, 0, 0] }}{mate} }}, "wires": [{wires}] }}"#
        ),
    )
    .unwrap();
    dir
}

/// Each problem `orbe test` lists, by its code and message.
fn problems(dir: &TempDir) -> Vec<String> {
    let run = orbe(dir.path(), &["test"]);
    let found: Vec<String> = run
        .stdout
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("problem "))
        .filter_map(|line| line.split_once("warning["))
        .map(|(_, line)| line.replacen(']', ":", 1).replace(" (tests/a.test)", ""))
        .collect();
    assert_eq!(
        run.code,
        i32::from(!found.is_empty()),
        "{}{}",
        run.stdout,
        run.stderr
    );
    found
}

/// Each case's scene, by what it is.
type Cases = Vec<(&'static str, TempDir)>;

#[test]
fn a_missing_supply_or_ground_wire_is_a_problem() {
    let relay_vcc = r##"    ["bb.Y13", "relay.VCC", { "color": "#d12b2b" }],"##;
    let relay_gnd = r##"    ["bb.Z14", "relay.GND", { "color": "#161616" }],"##;
    let cases = [
        (
            block("nano-relay-led", &[(relay_vcc, "")]),
            "`relay` has no wire on VCC",
        ),
        (
            block("nano-relay-led", &[(relay_gnd, "")]),
            "`relay` has no wire on GND",
        ),
        (
            block(
                "nano-mpu6050",
                &[(r##"["bb.b12", "bb.b27", { "color": "#d12b2b" }],"##, "")],
            ),
            "`imu` has no wire on VCC",
        ),
        (
            block(
                "nano-mpu6050",
                &[(r##"["bb.b14", "bb.b26", { "color": "#161616" }],"##, "")],
            ),
            "`imu` has no wire on GND",
        ),
        (
            block(
                "nano-lcd1602-i2c",
                &[(r##"["bb.a12", "lcd.VCC", { "color": "#d12b2b" }],"##, "")],
            ),
            "`lcd` has no wire on VCC",
        ),
        (
            block(
                "nano-lcd1602-i2c",
                &[(r##"["bb.a14", "lcd.GND", { "color": "#161616" }],"##, "")],
            ),
            "`lcd` has no wire on GND",
        ),
        // The rail both modules share has no wire to the board.
        (
            block(
                "nano-relay-led",
                &[(r##"["bb.W20", "bb.Y20", { "color": "#d12b2b" }],"##, "")],
            ),
            "`relay.VCC` is wired, and no supply reaches that wire",
        ),
        // The pull-up from the sensors' supply to their data line feeds nothing.
        (
            block(
                "nano-ds18b20",
                &[(r##"["bb.j22", "bb.Y22", { "color": "#d12b2b" }],"##, "")],
            ),
            "`s2.VDD` is wired, and no supply reaches that wire",
        ),
        // The trimmer between the two rails grounds nothing.
        (
            block(
                "nano-lcd1602",
                &[(r##"["bb.a14", "bb.X13", { "color": "#161616" }],"##, "")],
            ),
            "`lcd.VSS` is wired, and that wire does not reach ground",
        ),
        (
            block(
                "nano-dc-motor-mosfet",
                &[(r##"["bat.neg", "bb.Z29", { "color": "#161616" }],"##, "")],
            ),
            "`bat` has no wire on neg",
        ),
        // The board on USB and the motor on its battery share a gate and no ground.
        (
            block(
                "nano-dc-motor-mosfet",
                &[(r##"["bb.j12", "bb.Z13", { "color": "#161616" }],"##, "")],
            ),
            "`nano.D9` is wired to a circuit that `bat` powers, and no wire joins the ground of the two",
        ),
        // The battery feeds VIN, and nothing joins its other end to the board.
        (
            nano(
                false,
                r#", "bat": { "type": "barrel-jack-dc21", "voltage": 9 }"#,
                r#"["bat.center", "nano.VIN"]"#,
            ),
            "`nano` has no wire on GND",
        ),
    ];
    // The LCD's lines sit under its floating ground, which `rating.voltage` says as well.
    for (dir, want) in cases {
        let mut found = problems(&dir);
        found.retain(|line| !line.starts_with("rating.voltage: lcd."));
        assert_eq!(found, [format!("scene.unconnected: {want}")]);
    }
}

/// Every warning names the module's own pin the maker swapped, once, and no signal pin.
#[test]
fn a_reversed_module_is_one_problem_on_the_pin_the_maker_wired() {
    let on = |ty: &str, wires: &str| nano(true, &format!(r#", "u": {{ "type": "{ty}" }}"#), wires);
    let i2c = r#"["nano.5V", "u.GND"], ["nano.GND", "u.VCC"], ["nano.A4", "u.SDA"], ["nano.A5", "u.SCL"]"#;
    let pixels = r#"["nano.5V", "u.GND"], ["nano.GND", "u.5V"], ["nano.D6", "u.DIN"]"#;
    let relay = r#"["nano.5V", "u.GND"], ["nano.GND", "u.VCC"], ["nano.D2", "u.IN"]"#;
    for (dir, pin) in [
        (on("relay-module-1ch", relay), "u.VCC"),
        (on("oled-ssd1306-128x64", i2c), "u.VCC"),
        (on("gy-521", i2c), "u.VCC"),
        (on("gy-bmp280", i2c), "u.VCC"),
        (on("lcd1602-i2c", i2c), "u.VCC"),
        (on("neopixel-ring-16", pixels), "u.5V"),
        (on("neopixel-stick-8", pixels), "u.5V"),
        (
            nano(
                true,
                r#", "bat": { "type": "barrel-jack-dc21", "voltage": 9 }"#,
                r#"["bat.center", "nano.GND"], ["bat.sleeve", "nano.VIN"]"#,
            ),
            "nano.VIN",
        ),
    ] {
        let found = problems(&dir);
        assert_eq!(found.len(), 1, "{pin}: {found:?}");
        assert!(
            found[0].starts_with(&format!("rating.supply_reversed: {pin} supply is reversed")),
            "{pin}: {found:?}"
        );
    }
}

/// A sound build has no problem, however its power comes in.
#[test]
fn a_sound_build_is_quiet_however_it_is_powered() {
    let jack = r#", "jack": { "type": "barrel-jack-dc21", "voltage": 9 }"#;
    let sonar = r#", "u": { "type": "hc-sr04" }"#;
    let echo = r#"["nano.D9", "u.TRIG"], ["nano.D10", "u.ECHO"]"#;
    let cases: Cases = vec![
        ("a Nano on USB", nano(true, "", "")),
        (
            "a Nano on VIN",
            nano(
                false,
                jack,
                r#"["jack.center", "nano.VIN"], ["jack.sleeve", "nano.GND"]"#,
            ),
        ),
        (
            "a Nano on USB with a button between two pins",
            nano(
                true,
                r#", "sw": { "type": "tactile-switch-6mm" }"#,
                r#"["nano.D2", "sw.a"], ["sw.b", "nano.D3"]"#,
            ),
        ),
        (
            "a module powered from a pin",
            nano(
                true,
                sonar,
                &format!(r#"["nano.D7", "u.VCC"], ["u.GND", "nano.GND"], {echo}"#),
            ),
        ),
        (
            "a module whose ground a pin switches",
            nano(
                true,
                sonar,
                &format!(r#"["nano.5V", "u.VCC"], ["u.GND", "nano.D7"], {echo}"#),
            ),
        ),
        (
            "a relay whose contacts switch a separate battery",
            nano(
                true,
                r#", "relay": { "type": "relay-module-1ch" }, "jack": { "type": "barrel-jack-dc21", "voltage": 9 }, "r": { "type": "resistor-axial", "resistance": "1k" }, "led": { "type": "led-5mm" }"#,
                r#"["nano.5V", "relay.VCC"], ["nano.GND", "relay.GND"], ["nano.D2", "relay.IN"], ["jack.center", "relay.COM"], ["relay.NO", "r.a"], ["r.b", "led.anode"], ["led.cathode", "jack.sleeve"], ["jack.sleeve", "nano.GND"]"#,
            ),
        ),
    ];
    for (what, dir) in cases {
        let found = problems(&dir);
        assert!(found.is_empty(), "{what}: {found:?}");
    }
}

/// Two boards that share nothing, as two that talk by radio, each have their cable's ground.
#[test]
fn a_board_on_its_own_cable_needs_no_ground_wire_to_another() {
    let dir = project(CLEAN);
    fs::write(
        dir.path().join("scene.jsonc"),
        r#"{ "format": 4, "parts": { "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" }, "usb": { "type": "usb-cable-mini-b" }, "other": { "type": "nano-board", "firmware": "build/button.ino.hex" }, "usb2": { "type": "usb-cable-mini-b" } }, "nets": { "GND": "nano.GND" }, "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" }, "other": { "at": [80, 0, 0] }, "usb2": { "mate": "other.usb" } }, "wires": [], "ground": "nano.GND" }"#,
    )
    .unwrap();
    let run = orbe(dir.path(), &["lint", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("scene.unconnected"), "{}", run.stdout);
}

/// A scene accepts a pin it leaves open on purpose, by the pin.
#[test]
fn a_scene_accepts_an_open_supply_pin() {
    let dir = nano(
        true,
        r#", "u": { "type": "hc-sr04", "accept": [{ "warning": "scene.unconnected", "pin": "VCC", "why": "It is off for this test." }] }"#,
        r#"["u.GND", "nano.GND"], ["nano.D9", "u.TRIG"], ["nano.D10", "u.ECHO"]"#,
    );
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains(
            "accepted     scene.unconnected on u.VCC in the scene. It is off for this test.\n"
        ),
        "{}",
        run.stdout
    );
}

/// A pin that is no supply and no ground, on a small part, stays a lint.
#[test]
fn an_open_pin_that_is_no_supply_is_a_lint_alone() {
    let dir = nano(
        true,
        r#", "r": { "type": "resistor-axial", "resistance": "10k" }"#,
        r#"["nano.D4", "r.a"]"#,
    );
    assert!(problems(&dir).is_empty());
    let lint = orbe(dir.path(), &["lint", "scene.jsonc"]);
    assert!(
        lint.stdout
            .contains("warning[scene.unconnected]: `r` has no wire on b"),
        "{}",
        lint.stdout
    );
}
