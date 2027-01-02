//! An Espressif chip's reset pin when its supply is switched off. Espressif's circuit, 10 kohm to
//! the 3.3 V supply and 1 uF to ground, holds the pin over the falling supply for a few
//! milliseconds at every switch-off, which is no fault. A pin another supply holds up is one. The
//! DevKitC's USB bridge has the board's own supply, so its line falls with it.

use crate::common;

use std::fs;
use std::path::Path;

use orbe_engine::Session;
use orbe_model::Time;
use orbe_scene::Files;

const MS: u64 = 1_000_000_000;

const HELD: &str = r#"{
  "format": 1,
  "pins": { "pos": [1], "neg": [2] },
  "params": { "voltage": { "unit": "V", "required": true, "sets": "/voltage" } },
  "model": { "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" } }
}
"#;

/// 3.3 V, switched to 0 V at 60 ms.
const SWITCHED: &str = r#"{
  "format": 1,
  "pins": { "pos": [1], "neg": [2] },
  "model": {
    "kind": "voltage_source",
    "pins": { "p": "pos", "n": "neg" },
    "voltage": {
      "kind": "steps",
      "initial": { "value": 3.3, "unit": "V", "source": "user" },
      "events": [{ "t_ps": 60000000000, "level": { "value": 0.0, "unit": "V", "source": "user" } }]
    }
  }
}
"#;

const APP: &str = r#""app": "app.bin", "partitions": "partitions.bin""#;

/// The pins `rating.voltage` names after 100 ms of `parts` and `wires`, with `off` the switched
/// supply and `v5` 5 V.
fn over(parts: &str, wires: &str) -> Vec<String> {
    let project = common::project("esp32s3-devkitc");
    let dir = project.path();
    for (name, text) in [("held", HELD), ("switched", SWITCHED)] {
        fs::create_dir_all(dir.join(name)).unwrap();
        fs::write(dir.join(name).join("part.jsonc"), text).unwrap();
    }
    let built = common::repo().join("packages/socs/espressif/tests/fixtures/esp32");
    for file in ["bootloader.bin", "partitions.bin", "blink/blink.ino.bin"] {
        let name = Path::new(file).file_name().unwrap();
        let to = dir.join("classic").join(name);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(to, orbe_scratch::program(&built.join(file))).unwrap();
    }
    let scene = format!(
        r#"{{ "format": 4, "parts": {{ "off": {{ "type": "./switched" }}, {parts} }},
          "wires": [{wires}], "ground": "off.neg" }}"#
    );
    fs::write(dir.join("scene.jsonc"), scene).unwrap();
    let netlist = orbe_scene::read(&Files::disk(), &dir.join("scene.jsonc"))
        .unwrap_or_else(|found| panic!("{found:#?}"));
    let mut session = Session::open_json(netlist.json.as_bytes(), &netlist.blobs).unwrap();
    session.advance_to(Time::from_ps(100 * MS));
    assert!(session.fault().is_none(), "{:?}", session.fault());
    (session.diagnostics().iter())
        .filter(|found| found.code() == "rating.voltage")
        .flat_map(|found| found.refs())
        .map(|pin| pin.to_string())
        .collect()
}

/// The bare chip with 10 kohm from its supply to `CHIP_PU` and `farads` from there to ground.
fn chip(farads: &str, parts: &str, wires: &str) -> Vec<String> {
    over(
        &format!(
            r#""u1": {{ "type": "esp32s3-qfn56", {APP} }},
            "ren": {{ "type": "resistor-axial", "resistance": "10k" }},
            "cen": {{ "type": "capacitor-ceramic-disc", "capacitance": "{farads}" }}{parts}"#
        ),
        &format!(
            r#"["off.pos", "u1.VCC"], ["off.neg", "u1.GND"], ["u1.VCC", "ren.a"],
            ["ren.b", "u1.CHIP_PU"], ["u1.CHIP_PU", "cen.a"], ["cen.b", "u1.GND"]{wires}"#
        ),
    )
}

#[test]
fn a_switched_off_devkitc_does_not_warn_about_its_own_circuit() {
    let found = over(
        &format!(r#""board": {{ "type": "esp32s3-devkitc-1", {APP} }}"#),
        r#"["off.pos", "board.3V3"], ["off.neg", "board.GND"]"#,
    );
    assert_eq!(found, [""; 0]);
}

/// The ESP32-DevKitC V4's transistor that resets it for an upload pulls its `EN` up from the
/// board's own 3.3 V while it idles.
#[test]
fn a_switched_off_devkitc_v4_does_not_warn_and_does_with_another_supply_on_en() {
    let board = r#""board": { "type": "esp32-devkitc-v4", "app": "classic/blink.ino.bin",
        "bootloader": "classic/bootloader.bin", "partitions": "classic/partitions.bin" }"#;
    let off = r#"["off.pos", "board.3V3"], ["off.neg", "board.GND"]"#;
    assert_eq!(over(board, off), [""; 0]);
    let found = over(
        &format!(r#"{board}, "v3": {{ "type": "./held", "voltage": "3.3" }}"#),
        &format!(r#"{off}, ["v3.neg", "board.GND"], ["v3.pos", "board.EN"]"#),
    );
    assert!(
        found.iter().any(|pin| pin.ends_with("CHIP_PU")),
        "{found:?}"
    );
}

#[test]
fn espressif_s_reset_circuit_does_not_warn_and_a_larger_capacitor_does() {
    assert_eq!(chip("1u", "", ""), [""; 0]);
    assert_eq!(chip("10u", "", ""), [""; 0]);
    assert_eq!(chip("100u", "", ""), ["#u1.pin.CHIP_PU"]);
}

/// Makers add 1 to 10 uF on `EN` or `RST` so automatic uploads work reliably. Even on top of a
/// board's own reset capacitor (up to 1.1 uF), it discharges through the pull-up and the chip's
/// clamp diode when power drops, so switching the board off does not warn.
#[test]
fn an_auto_upload_capacitor_on_en_or_rst_does_not_warn_at_switch_off() {
    let s3 = format!(r#""board": {{ "type": "esp32s3-devkitc-1", {APP} }}"#);
    let classic = r#""board": { "type": "esp32-devkitc-v4", "app": "classic/blink.ino.bin",
        "bootloader": "classic/bootloader.bin", "partitions": "classic/partitions.bin" }"#;
    for (board, pin) in [(s3.as_str(), "RST"), (classic, "EN")] {
        for cap in ["1u", "10u"] {
            let parts = format!(
                r#"{board}, "cap": {{ "type": "capacitor-ceramic-disc", "capacitance": "{cap}" }}"#
            );
            let wires = format!(
                r#"["off.pos", "board.3V3"], ["off.neg", "board.GND"], ["board.{pin}", "cap.a"], ["cap.b", "board.GND"]"#
            );
            assert_eq!(over(&parts, &wires), [""; 0], "{pin} with {cap}");
        }
    }
}

/// A GPIO that shares the reset pin's net is no part of Espressif's circuit, and can drive it.
#[test]
fn a_reset_pin_wired_to_one_of_the_chip_s_own_pins_warns_and_so_does_that_pin() {
    let both = ["#u1.pin.CHIP_PU", "#u1.pin.GPIO4"];
    let mut found = chip("1u", "", r#", ["u1.GPIO4", "u1.CHIP_PU"]"#);
    found.sort();
    assert_eq!(found, both);
    let found = over(
        &format!(r#""board": {{ "type": "esp32s3-devkitc-1", {APP} }}"#),
        r#"["off.pos", "board.3V3"], ["off.neg", "board.GND"], ["board.GPIO4", "board.RST"]"#,
    );
    for pin in ["CHIP_PU", "GPIO4"] {
        assert!(
            found.iter().any(|found| found.ends_with(pin)),
            "{pin}: {found:?}"
        );
    }
}

#[test]
fn a_reset_pin_another_supply_holds_up_warns() {
    let v5 = r#", "v5": { "type": "./held", "voltage": "5" }"#;
    let direct = r#", ["v5.neg", "u1.GND"], ["v5.pos", "u1.CHIP_PU"]"#;
    assert_eq!(chip("1u", v5, direct), ["#u1.pin.CHIP_PU"]);
    let v3 = r#", "v3": { "type": "./held", "voltage": "3.3" },
        "pull": { "type": "resistor-axial", "resistance": "1k" }"#;
    let pulled = r#", ["v3.neg", "u1.GND"], ["v3.pos", "pull.a"], ["pull.b", "u1.CHIP_PU"]"#;
    assert_eq!(chip("1u", v3, pulled), ["#u1.pin.CHIP_PU"]);
}

/// A diode from the chip's own supply adds nothing that supply does not hold up. One from another
/// supply does, and one the other way round is no way for the supply to charge the capacitor.
#[test]
fn a_diode_keeps_the_ceiling_unless_it_points_from_the_chip_s_supply_to_the_reset_pin() {
    let diode = r#", "d": { "type": "diode-1n4007" }"#;
    let own = r#", ["u1.VCC", "d.anode"], ["d.cathode", "u1.CHIP_PU"]"#;
    assert_eq!(chip("1u", diode, own), [""; 0]);
    let turned = r#", ["u1.CHIP_PU", "d.anode"], ["d.cathode", "u1.VCC"]"#;
    assert_eq!(chip("1u", diode, turned), ["#u1.pin.CHIP_PU"]);
    let other = r#", ["v3.neg", "u1.GND"], ["v3.pos", "d.anode"], ["d.cathode", "u1.CHIP_PU"]"#;
    let v3 = format!(r#"{diode}, "v3": {{ "type": "./held", "voltage": "3.3" }}"#);
    assert_eq!(chip("1u", &v3, other), ["#u1.pin.CHIP_PU"]);
}
