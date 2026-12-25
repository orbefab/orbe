//! `scene.no_supply`: a chip that runs firmware whose supply pins reach no source is a warning,
//! with the inputs that would feed it in the hint. The scene still reads, and the chip stays off.

mod common;

use std::fs;
use std::path::Path;

use orbe_scene::{Code, Diagnostic, Files};

fn project(parts: &str, wires: &str, ground: &str) -> tempfile::TempDir {
    let dir = common::project("nano-button");
    let text = format!(
        "{{\n  \"format\": 1,\n  \"parts\": {{\n{parts}\n  }},\n  \"wires\": [\n{wires}\n  ],\n  \"ground\": \"{ground}\",\n}}\n"
    );
    fs::write(dir.path().join("scene.jsonc"), text).unwrap();
    dir
}

/// The scene's warnings. The scene reads, since `scene.no_supply` never refuses it.
fn warnings(dir: &Path) -> Vec<Diagnostic> {
    match orbe_scene::read(&Files::disk(), &dir.join("scene.jsonc")) {
        Ok(netlist) => netlist.warnings,
        Err(errors) => panic!("the scene reads: {errors:#?}"),
    }
}

const CHIP: &str =
    r#"    "u1": { "type": "atmega328p-dip28", "firmware": "build/button.ino.hex" },"#;

#[test]
fn a_bare_chip_with_no_source_has_no_supply() {
    let dir = project(CHIP, "", "u1.GND");
    let found = warnings(dir.path());
    assert_eq!(found.len(), 1, "{found:#?}");
    let d = &found[0];
    assert_eq!(d.code, Code::NoSupply);
    assert_eq!(d.code.as_str(), "scene.no_supply");
    assert_eq!(d.code.severity(), "warning");
    assert_eq!((d.file.as_str(), d.line, d.column), ("scene.jsonc", 4, 5));
    assert_eq!(
        d.message,
        "`u1` has no supply: no source reaches its `VCC` or `AVCC`, so it stays off and its firmware will not run"
    );
    assert_eq!(
        d.hint,
        "feed `u1.VCC` or `u1.AVCC`: wire the + of a battery or supply that suits that input to one of them, and its - to `u1.GND`"
    );
    let lint = orbe_scene::lint(&Files::disk(), &dir.path().join("scene.jsonc")).unwrap();
    assert!(lint.contains(d), "lint reports it too: {lint:#?}");
}

#[test]
fn a_supply_pin_shorted_to_ground_is_not_where_the_hint_puts_the_minus() {
    let dir = project(
        CHIP,
        r#"    ["u1.VCC", "u1.GND"],
    ["u1.AVCC", "u1.GND"],"#,
        "u1.GND",
    );
    let found = warnings(dir.path());
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(
        found[0].hint.ends_with("its - to `u1.GND`"),
        "{}",
        found[0].hint
    );
}

#[test]
fn a_battery_through_a_resistor_and_a_diode_supplies_the_chip() {
    let parts = format!(
        r#"{CHIP}
    "bat": {{ "type": "battery-aa-4x" }},
    "r1": {{ "type": "resistor-axial", "resistance": "10" }},
    "d1": {{ "type": "diode-1n4007" }},"#
    );
    let wires = r#"    ["bat.pos", "r1.a"], ["r1.b", "d1.anode"], ["d1.cathode", "u1.VCC"],
    ["bat.neg", "u1.GND"],"#;
    let dir = project(&parts, wires, "u1.GND");
    assert_eq!(warnings(dir.path()), []);
}

/// A diode only lets the supply's current through from anode to cathode, so one turned the
/// other way feeds nothing.
#[test]
fn a_diode_turned_against_the_battery_feeds_nothing() {
    let parts = format!(
        r#"{CHIP}
    "bat": {{ "type": "battery-aa-4x" }},
    "d1": {{ "type": "diode-1n4007" }},"#
    );
    let wires = r#"    ["bat.pos", "d1.cathode"], ["d1.anode", "u1.VCC"], ["bat.neg", "u1.GND"],"#;
    let dir = project(&parts, wires, "u1.GND");
    let codes: Vec<Code> = warnings(dir.path()).iter().map(|d| d.code).collect();
    assert_eq!(codes, [Code::NoSupply]);
}

/// A 5 V supply on a regulator's output feeds the chip on its input, through the regulator's own
/// diode. Behind a pull-up, as on the bus of a module that is off, it holds up a few millivolts.
#[test]
fn a_supply_comes_back_through_a_regulator_but_not_through_a_pull_up() {
    for (ohm, supplied) in [("1", true), ("4.7k", false), ("47k", false)] {
        let parts = format!(
            r#"{CHIP}
    "jack": {{ "type": "barrel-jack-dc21", "voltage": 5 }},
    "r1": {{ "type": "resistor-axial", "resistance": "{ohm}" }},
    "reg": {{ "type": "ams1117-sot223" }},"#
        );
        let wires = r#"    ["jack.center", "r1.a"], ["r1.b", "reg.OUT"], ["reg.IN", "u1.VCC"],
    ["reg.GND", "u1.GND"], ["jack.sleeve", "u1.GND"],"#;
        let dir = project(&parts, wires, "u1.GND");
        assert_eq!(warnings(dir.path()).is_empty(), supplied, "{ohm}");
    }
}

/// A switch counts open or closed, since a user can close it.
#[test]
fn a_switch_between_the_battery_and_the_chip_supplies_it() {
    let parts = format!(
        r#"{CHIP}
    "bat": {{ "type": "battery-aa-4x" }},
    "sw1": {{ "type": "tactile-switch-6mm" }},"#
    );
    let wires = r#"    ["bat.pos", "sw1.a"], ["sw1.b", "u1.VCC"], ["bat.neg", "u1.GND"],"#;
    let dir = project(&parts, wires, "u1.GND");
    assert_eq!(warnings(dir.path()), []);
}

#[test]
fn a_regulator_fed_chip_is_supplied() {
    let parts = format!(
        r#"{CHIP}
    "bat": {{ "type": "battery-9v" }},
    "reg": {{ "type": "lm7805-to220" }},"#
    );
    let wires = r#"    ["bat.pos", "reg.IN"], ["reg.OUT", "u1.VCC"], ["reg.GND", "u1.GND"],
    ["bat.neg", "u1.GND"],"#;
    let dir = project(&parts, wires, "u1.GND");
    assert_eq!(warnings(dir.path()), []);
}

/// A battery that reaches the chip only through a signal pin is not its supply: the engine
/// leaves out the pin's protection diodes, so the chip stays off.
#[test]
fn a_battery_on_a_signal_pin_only_does_not_supply_the_chip() {
    let parts = format!(
        r#"{CHIP}
    "bat": {{ "type": "battery-aa-4x" }},
    "r1": {{ "type": "resistor-axial", "resistance": "1k" }},"#
    );
    let wires = r#"    ["bat.pos", "r1.a"], ["r1.b", "u1.PD2"], ["bat.neg", "u1.GND"],"#;
    let dir = project(&parts, wires, "u1.GND");
    let codes: Vec<Code> = warnings(dir.path()).iter().map(|d| d.code).collect();
    assert_eq!(codes, [Code::NoSupply]);
}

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

/// The Nano whose USB socket declares `mate` and holds no supply, as a socket will once a cable
/// brings the host's 5 V. With nothing mated, the board has no supply, and the hint names its
/// inputs. A cable mated into the socket supplies it.
#[test]
fn a_board_whose_socket_holds_no_supply_has_none_until_a_cable_mates() {
    let fixture = |name: &str| fs::read_to_string(common::fixture("mate").join(name)).unwrap();
    let scene = |cable: &str| {
        let dir = common::project("nano-button");
        replace_part(dir.path(), "usb-mini-b", &fixture("socket.jsonc"));
        fs::create_dir_all(dir.path().join("parts/test-usb-cable")).unwrap();
        fs::write(
            dir.path().join("parts/test-usb-cable/part.jsonc"),
            fixture("cable.jsonc"),
        )
        .unwrap();
        let (part, layout) = if cable.is_empty() {
            ("", r#""nano": { "at": [0, 0, 0] }"#.to_string())
        } else {
            (
                cable,
                r#""nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" }"#.into(),
            )
        };
        let text = format!(
            "{{\n  \"format\": 4,\n  \"parts\": {{\n    \"nano\": {{ \"type\": \"nano-board\", \"firmware\": \"build/button.ino.hex\" }},\n{part}\n  }},\n  \"layout\": {{ {layout} }},\n}}\n"
        );
        fs::write(dir.path().join("scene.jsonc"), text).unwrap();
        dir
    };

    let bare = scene("");
    let found = warnings(bare.path());
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, Code::NoSupply);
    assert_eq!(
        found[0].message,
        "`nano.mcu` has no supply: no source reaches its `VCC` or `AVCC`, so it stays off and its firmware will not run"
    );
    assert_eq!(
        found[0].hint,
        "mate a `test-usb-cable` into `nano.usb`, or feed `nano.5V` or `nano.VIN`: wire the + of a battery or supply that suits that input to one of them, and its - to `nano.GND`"
    );

    let cabled = scene(r#"    "usb": { "type": "test-usb-cable" },"#);
    assert_eq!(warnings(cabled.path()), []);
}

/// Every catalog Block's scene gets its supply from a board's USB socket or a source of its
/// own, so none has this warning.
#[test]
fn no_block_has_no_supply() {
    for id in common::block_ids() {
        let scene = common::repo().join("blocks").join(&id).join("scene.jsonc");
        let read = orbe_scene::read(&Files::disk(), &scene);
        match read {
            Ok(netlist) => assert_eq!(netlist.warnings, [], "{id}"),
            Err(errors) => panic!("{id}: {errors:#?}"),
        }
    }
}
