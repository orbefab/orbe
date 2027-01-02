//! A supply or ground wire left out, or the two swapped, is a problem in `orbe test`. Where orbe
//! only finds no way from a supply or ground pin, the verdict says so in a `seen` line, and a
//! build powered in any sound way has neither.

use crate::live;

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

/// The build of [`nano`] with an Uno in the Nano's place.
fn uno(usb: bool, parts: &str, wires: &str) -> TempDir {
    let dir = nano(usb, parts, wires);
    for file in ["scene.jsonc", "tests/a.test"] {
        let path = dir.path().join(file);
        let text = fs::read_to_string(&path).unwrap();
        let text = text
            .replace("cable-mini-b", "cable-b")
            .replace("nano", "uno");
        fs::write(&path, text).unwrap();
    }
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

/// The facts of the verdict's `seen` lines on a build with no problem.
fn seen(dir: &TempDir) -> Vec<String> {
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    (run.stdout.lines())
        .filter_map(|line| line.trim_start().strip_prefix("seen "))
        .map(|fact| fact.trim().to_string())
        .collect()
}

const SUPPLY: &str = r#"{ "format": 1, "pins": { "pos": [1], "neg": [2] },
    "params": { "voltage": { "unit": "V", "required": true, "sets": "/voltage" } },
    "model": { "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" } } }"#;

/// A source at `initial` volts that steps to each of `events`, by its time in ms.
fn steps(initial: f64, events: &[(u64, f64)]) -> String {
    let level = |v: f64| format!(r#"{{ "value": {v}, "unit": "V", "source": "user" }}"#);
    let events: Vec<String> = (events.iter())
        .map(|&(ms, v)| {
            let at = ms * 1_000_000_000;
            format!(r#"{{ "t_ps": {at}, "level": {} }}"#, level(v))
        })
        .collect();
    format!(
        r#"{{ "format": 1, "pins": {{ "pos": [1], "neg": [2] }}, "model": {{ "kind": "voltage_source", "pins": {{ "p": "pos", "n": "neg" }}, "voltage": {{ "kind": "steps", "initial": {}, "events": [{}] }} }} }}"#,
        level(initial),
        events.join(", ")
    )
}

/// `parts` and `wires` with no board, the ground at `ground`, and `files` beside the scene. A
/// `./supply` takes a voltage. The test runs 10 ms.
fn bench(parts: &str, wires: &str, ground: &str, files: &[(&str, &str)]) -> TempDir {
    let dir = project(&format!("open\nstep 10ms\nexpect @{ground} < 1V\n"));
    for (id, text) in [("supply", SUPPLY)].iter().chain(files) {
        fs::create_dir_all(dir.path().join(id)).unwrap();
        fs::write(dir.path().join(id).join("part.jsonc"), text).unwrap();
    }
    fs::write(
        dir.path().join("scene.jsonc"),
        format!(
            r#"{{ "format": 1, "parts": {{ {parts} }}, "wires": [{wires}], "ground": "{ground}" }}"#
        ),
    )
    .unwrap();
    dir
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
                &[(r##"["bb.b12", "bb.c30", { "color": "#d12b2b" }],"##, "")],
            ),
            "`imu` has no wire on VCC",
        ),
        (
            block(
                "nano-mpu6050",
                &[(r##"["bb.a14", "bb.b29", { "color": "#161616" }],"##, "")],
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
    for (dir, want) in cases {
        assert_eq!(problems(&dir), [format!("scene.unconnected: {want}")]);
    }
    // Its supply sits on a rail of the board that feeds an LED chip too, and its own load joins that
    // rail to its ground. Each signal then sits under its ground pin.
    let lcd = block(
        "devkitc-lcd-st7789",
        &[(r##"["bb.j1", "bb.h24", { "color": "#161616" }],"##, "")],
    );
    let found = problems(&lcd);
    let want = "scene.unconnected: `lcd` has no wire on GND";
    assert!(found.iter().any(|line| line == want), "{found:?}");
}

/// A module on its two signal wires alone gets its missing wires named, also as the sketch calls it.
#[test]
fn a_module_on_its_signal_wires_alone_misses_its_power() {
    let vcc = r##"["bb.b12", "bb.c30", { "color": "#d12b2b" }],"##;
    let gnd = r##"["bb.a14", "bb.b29", { "color": "#161616" }],"##;
    let dir = block("nano-mpu6050", &[(vcc, ""), (gnd, "")]);
    fs::write(dir.path().join("tests/a.test"), CLEAN.replace("20ms", "1s")).unwrap();
    let want = ["GND", "VCC"].map(|pin| format!("scene.unconnected: `imu` has no wire on {pin}"));
    assert_eq!(problems(&dir), want);
}

/// The parts of a rail that nothing joins to a source, not even a signal, are problems too.
#[test]
fn a_rail_with_no_source_at_all_is_a_problem() {
    let dir = nano(
        true,
        r#", "u": { "type": "tmp36" }, "w": { "type": "tmp36" }"#,
        r#"["u.VS", "w.VS"], ["u.GND", "nano.GND"], ["w.GND", "nano.GND"]"#,
    );
    assert_eq!(
        problems(&dir),
        [
            "scene.unconnected: `u.VS` is wired, and no supply reaches that wire",
            "scene.unconnected: `w.VS` is wired, and no supply reaches that wire",
        ]
    );
}

/// Two parts whose ground pins meet on one wire that reaches no ground are named once as a build
/// problem, first in the verdict, and so is a part whose ground meets only an LED's cathode.
#[test]
fn a_shared_forgotten_ground_is_named_once_as_a_problem() {
    let on_board = |id: &str, board: &str, cut: &str| {
        let dir = block(id, &[(cut, "")]);
        let test = format!("open\nstep 20ms\nexpect @{board}.GND < 1V\n");
        fs::write(dir.path().join("tests/a.test"), test).unwrap();
        dir
    };
    let cases = [
        (
            on_board(
                "nano-ds18b20",
                "nano",
                r##"["bb.j12", "bb.Z11", { "color": "#161616" }],"##,
            ),
            "`s1.GND` and `s2.GND` share a wire, and that wire does not reach ground",
        ),
        (
            on_board(
                "devkitc-ds18b20",
                "board",
                r##"["bb.j1", "bb.Z1", { "color": "#161616" }],"##,
            ),
            "`s1.GND` and `s2.GND` share a wire, and that wire does not reach ground",
        ),
        (
            on_board(
                "esp32-bmp280-oled",
                "board",
                r##"["bb.j6", "bb.Z7", { "color": "#161616" }],"##,
            ),
            "`oled.GND` and `mod.GND` share a wire, and that wire does not reach ground",
        ),
        (
            on_board(
                "nano-relay-led",
                "nano",
                r##"["bb.X20", "bb.Z20", { "color": "#161616" }],"##,
            ),
            "`relay.GND` is wired, and that wire does not reach ground",
        ),
        (
            on_board(
                "nano-relay-led",
                "nano",
                r##"["bb.a14", "bb.X14", { "color": "#161616" }],"##,
            ),
            "`relay.GND` is wired, and that wire does not reach ground",
        ),
    ];
    for (dir, want) in cases {
        let found = problems(&dir);
        let unconnected: Vec<&str> = found
            .iter()
            .filter(|line| line.starts_with("scene.unconnected:"))
            .map(String::as_str)
            .collect();
        let line = format!("scene.unconnected: {want}");
        assert_eq!(unconnected, [line.as_str()], "{found:#?}");
        assert_eq!(found[0], line, "{found:#?}");
        let lint = orbe(dir.path(), &["check", "scene.jsonc"]);
        assert_eq!(
            lint.stdout.matches("warning[scene.unconnected]").count(),
            1,
            "{}",
            lint.stdout
        );
        assert!(
            lint.stdout
                .contains(&format!("warning[scene.unconnected]: {want}\n")),
            "{}",
            lint.stdout
        );
        assert!(
            lint.stdout.contains("\n1 build problem;"),
            "{}",
            lint.stdout
        );
    }
}

/// Modules on a supply wire that nothing feeds are no supply to each other. Each says so before
/// anything else, however many there are, and whatever else is on the wire.
#[test]
fn modules_whose_joined_supply_nothing_feeds_are_a_problem() {
    let bus = |module: &str| {
        format!(
            r#"["nano.A4", "{module}.SDA"], ["nano.A5", "{module}.SCL"], ["nano.GND", "{module}.GND"]"#
        )
    };
    let two = r#", "m": { "type": "oled-ssd1306-128x64" }, "n": { "type": "gy-521" }"#;
    let joined = format!(r#"{}, {}, ["m.VCC", "n.VCC"]"#, bus("m"), bus("n"));
    let on = |parts: &str, wires: &str| {
        nano(
            true,
            &format!("{two}{parts}"),
            &format!("{joined}, {wires}"),
        )
    };
    let button = nano(
        true,
        &format!(r#"{two}, "k": {{ "type": "tactile-switch-6mm" }}"#),
        &format!(
            r#"{}, {}, ["m.VCC", "k.a"], ["k.b", "n.VCC"]"#,
            bus("m"),
            bus("n")
        ),
    );
    let relay = block(
        "nano-relay-led",
        &[(r##"["bb.W20", "bb.Y20", { "color": "#d12b2b" }],"##, "")],
    );
    let cases = [
        (nano(true, two, &joined), &["m.VCC", "n.VCC"][..]),
        (uno(true, two, &joined), &["m.VCC", "n.VCC"]),
        (
            on(
                r#", "o": { "type": "gy-bmp280" }"#,
                &format!(r#"{}, ["n.VCC", "o.VCC"]"#, bus("o")),
            ),
            &["m.VCC", "n.VCC", "o.VCC"],
        ),
        (
            on(
                r#", "u": { "type": "tmp36" }"#,
                r#"["u.VS", "m.VCC"], ["u.GND", "nano.GND"], ["u.VOUT", "nano.A0"]"#,
            ),
            &["m.VCC", "n.VCC", "u.VS"],
        ),
        (
            on(
                r#", "c": { "type": "capacitor-electrolytic-radial", "capacitance": "10u" }"#,
                r#"["c.pos", "m.VCC"], ["c.neg", "nano.GND"]"#,
            ),
            &["m.VCC", "n.VCC"],
        ),
        (button, &["m.VCC", "n.VCC"]),
        (relay, &["relay.VCC"]),
    ];
    for (dir, pins) in cases {
        let found = problems(&dir);
        for (line, pin) in found.iter().zip(pins) {
            let want =
                format!("scene.unconnected: `{pin}` is wired, and no supply reaches that wire");
            assert_eq!(*line, want, "{found:#?}");
        }
        assert!(found.len() >= pins.len(), "{found:#?}");
    }
    // One wire from 5V, and nothing is missing.
    let fed = on("", r#"["nano.5V", "m.VCC"]"#);
    assert!(problems(&fed).is_empty());
}

/// A servo on the Nano's D9 and its ground, with `parts` and `wires` for its supply.
fn servo(parts: &str, wires: &str) -> TempDir {
    nano(
        true,
        &format!(r#", "s": {{ "type": "servo-sg90" }}{parts}"#),
        &format!(r#"["nano.D9", "s.SIGNAL"], ["s.GND", "nano.GND"], {wires}"#),
    )
}

/// A diode wired backwards, a capacitor, a relay's coil and a regulator from its output to its
/// input pass no supply on. `orbe check` and `orbe test` each say so once.
#[test]
fn a_supply_that_a_part_does_not_pass_on_is_a_problem() {
    let raw = nano(
        false,
        r#", "s": { "type": "servo-sg90" }, "jack": { "type": "barrel-jack-dc21", "voltage": 5 }"#,
        r#"["jack.center", "nano.VCC"], ["jack.sleeve", "nano.GND"], ["nano.D9", "s.SIGNAL"], ["s.GND", "nano.GND"], ["nano.RAW", "s.VCC"]"#,
    );
    let scene = raw.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(&scene, text.replace("nano-board", "pro-mini-board")).unwrap();
    let cases = [
        (
            servo(
                r#", "d": { "type": "diode-1n4007" }"#,
                r#"["nano.5V", "d.cathode"], ["d.anode", "s.VCC"]"#,
            ),
            Some("d"),
        ),
        (
            servo(
                r#", "c": { "type": "capacitor-ceramic-disc", "capacitance": "100n" }"#,
                r#"["nano.5V", "c.a"], ["c.b", "s.VCC"]"#,
            ),
            Some("c"),
        ),
        (
            servo(
                r#", "relay": { "type": "relay-module-1ch" }"#,
                r#"["nano.5V", "relay.VCC"], ["relay.GND", "nano.GND"], ["nano.D2", "relay.IN"], ["relay.NO", "s.VCC"]"#,
            ),
            None,
        ),
        (raw, Some("nano")),
    ];
    for (dir, by) in cases {
        let want = match by {
            Some(by) => format!("`s.VCC` is wired, and `{by}` passes no supply on to it"),
            None => "`s.VCC` is wired, and no supply reaches that wire".to_string(),
        };
        assert_eq!(problems(&dir), [format!("scene.unconnected: {want}")]);
        let lint = orbe(dir.path(), &["check", "scene.jsonc"]);
        let said = lint.stdout.matches("warning[scene.unconnected]").count();
        assert_eq!(said, 1, "{}", lint.stdout);
        assert!(lint.stdout.contains(&want), "{}", lint.stdout);
        assert!(
            lint.stdout.contains("\n1 build problem;"),
            "{}",
            lint.stdout
        );
    }
}

/// A supply on the other side of ground is no supply, whatever else is wired to ground.
#[test]
fn no_supply_comes_through_ground() {
    let resistors = bench(
        r#""v5": { "type": "./supply", "voltage": 5 }, "load": { "type": "resistor-axial", "resistance": "1k" }, "down": { "type": "resistor-axial", "resistance": "1k" }, "u": { "type": "tmp36" }"#,
        r#"["v5.pos", "load.a"], ["load.b", "v5.neg"], ["u.VS", "down.a"], ["down.b", "v5.neg"], ["u.GND", "v5.neg"]"#,
        "v5.neg",
        &[],
    );
    let screen = nano(
        true,
        r#", "u": { "type": "lcd-st7789-240x240" }, "d": { "type": "diode-1n4007" }"#,
        r#"["nano.3V3", "d.cathode"], ["d.anode", "u.VCC"], ["u.GND", "nano.GND"], ["u.DIN", "nano.GND"], ["u.CLK", "nano.GND"], ["u.CS", "nano.GND"], ["u.DC", "nano.GND"], ["u.RST", "nano.GND"], ["u.BL", "nano.GND"]"#,
    );
    for (dir, want) in [
        (
            resistors,
            "`u.VS` is wired, and no supply reaches that wire",
        ),
        (
            screen,
            "`u.VCC` is wired, and `d` passes no supply on to it",
        ),
    ] {
        assert_eq!(problems(&dir)[0], format!("scene.unconnected: {want}"));
    }
}

/// The part that stops a supply is named, not one that only sits on the same wire with a gate or
/// a contact, though its name comes first. Of two that stop it, neither is.
#[test]
fn only_the_one_part_that_stops_a_supply_is_named() {
    let relay = (
        r#""a": { "type": "relay-module-1ch" }"#,
        r#"["v5.pos", "a.VCC"], ["v5.neg", "a.GND"], ["v5.neg", "a.IN"], ["u.VS", "a.COM"], ["a.NO", "v5.neg"]"#,
    );
    let gate = (
        r#""a": { "type": "nmos-irf520-to220" }, "up": { "type": "resistor-axial", "resistance": "10k" }"#,
        r#"["u.VS", "a.gate"], ["v5.pos", "up.a"], ["up.b", "a.drain"], ["a.source", "v5.neg"]"#,
    );
    let capacitor = (
        r#""a": { "type": "capacitor-ceramic-disc", "capacitance": "100n" }"#,
        r#"["v5.pos", "a.a"], ["a.b", "u.VS"]"#,
    );
    for ((parts, wires), want) in [
        (relay, "`d` passes no supply on to it"),
        (gate, "`d` passes no supply on to it"),
        (capacitor, "no supply reaches that wire"),
    ] {
        let dir = bench(
            &format!(
                r#""v5": {{ "type": "./supply", "voltage": 5 }}, {parts}, "d": {{ "type": "diode-1n4007" }}, "u": {{ "type": "tmp36" }}"#
            ),
            &format!(
                r#"["v5.pos", "d.cathode"], ["d.anode", "u.VS"], ["u.GND", "v5.neg"], {wires}"#
            ),
            "v5.neg",
            &[],
        );
        let want = format!("scene.unconnected: `u.VS` is wired, and {want}");
        assert_eq!(problems(&dir)[0], want, "{parts}");
    }
}

/// A transistor with its base tied to its own collector leads nowhere, so a capacitor on that wire
/// is no charge pump.
#[test]
fn a_transistor_tied_to_itself_makes_no_charge_pump() {
    let dir = bench(
        r#""v5": { "type": "./supply", "voltage": 5 }, "c": { "type": "capacitor-ceramic-disc", "capacitance": "100n" }, "q": { "type": "npn-2n2222-to92" }, "u": { "type": "tmp36" }"#,
        r#"["v5.pos", "c.a"], ["c.b", "u.VS"], ["q.base", "u.VS"], ["q.collector", "u.VS"], ["q.emitter", "v5.neg"], ["u.GND", "v5.neg"]"#,
        "v5.neg",
        &[],
    );
    let want = "scene.unconnected: `u.VS` is wired, and `c` passes no supply on to it";
    assert_eq!(problems(&dir)[0], want);
}

/// A supply that a contact may still switch on is no problem in a test that ends before it does,
/// nor is one that comes in a way orbe does not follow, as through a charge pump or back through
/// a regulator's diode.
#[test]
fn a_supply_that_may_still_come_is_no_problem() {
    let cases: Cases = vec![
        (
            "a relay the test never closes",
            servo(
                r#", "relay": { "type": "relay-module-1ch" }"#,
                r#"["nano.5V", "relay.VCC"], ["relay.GND", "nano.GND"], ["relay.IN", "nano.GND"], ["nano.5V", "relay.COM"], ["relay.NO", "s.VCC"]"#,
            ),
        ),
        (
            "a slide switch that is off",
            servo(
                r#", "k": { "type": "slide-switch-ss12d00" }"#,
                r#"["nano.5V", "k.3"], ["k.2", "s.VCC"]"#,
            ),
        ),
        (
            "a charge pump on a pin",
            servo(
                r#", "c": { "type": "capacitor-ceramic-disc", "capacitance": "1u" }, "d": { "type": "diode-1n4007" }, "e": { "type": "diode-1n4007" }"#,
                r#"["nano.D3", "c.a"], ["c.b", "d.cathode"], ["d.anode", "nano.GND"], ["c.b", "e.anode"], ["e.cathode", "s.VCC"]"#,
            ),
        ),
        ("a Nano's VIN on USB", servo("", r#"["nano.VIN", "s.VCC"]"#)),
        // No supply comes this way, but the wiring reads as a charge pump's.
        (
            "a capacitor before a transistor that switches",
            servo(
                r#", "c": { "type": "capacitor-ceramic-disc", "capacitance": "100n" }, "q": { "type": "pmos-irf9540n-to220" }"#,
                r#"["nano.5V", "c.a"], ["c.b", "q.source"], ["q.drain", "s.VCC"], ["nano.D3", "q.gate"]"#,
            ),
        ),
    ];
    for (what, dir) in cases {
        assert_eq!(problems(&dir), [""; 0], "{what}");
    }
}

/// A charge pump feeds a part through anything that rectifies, not only a diode.
#[test]
fn a_charge_pump_on_any_rectifier_is_a_supply() {
    let pulse = r#"{ "format": 1, "pins": { "pos": [1], "neg": [2] }, "model": { "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" }, "voltage": { "kind": "pulse", "initial": { "value": 0, "unit": "V", "source": "user" }, "pulsed": { "value": 5, "unit": "V", "source": "user" }, "delay_ps": 100000000, "width_ps": 200000000, "period_ps": 400000000 } } }"#;
    for (rectifier, wires) in [
        (
            "pnp-2n3906-to92",
            r#"["c.b", "q.emitter"], ["q.base", "q.collector"], ["q.collector", "u.VS"]"#,
        ),
        (
            "npn-2n2222-to92",
            r#"["c.b", "q.collector"], ["q.base", "q.collector"], ["q.emitter", "u.VS"]"#,
        ),
        (
            "pmos-irf9540n-to220",
            r#"["c.b", "q.drain"], ["q.gate", "q.source"], ["q.source", "u.VS"]"#,
        ),
        (
            "zener-1n4733a",
            r#"["c.b", "q.anode"], ["q.cathode", "u.VS"]"#,
        ),
    ] {
        let dir = bench(
            &format!(
                r#""p1": {{ "type": "./pulse" }}, "r": {{ "type": "resistor-axial", "resistance": "10" }}, "c": {{ "type": "capacitor-ceramic-disc", "capacitance": "10u" }}, "d": {{ "type": "diode-1n4007" }}, "q": {{ "type": "{rectifier}" }}, "cl": {{ "type": "capacitor-ceramic-disc", "capacitance": "1u" }}, "u": {{ "type": "tmp36" }}"#
            ),
            &format!(
                r#"["p1.pos", "r.a"], ["r.b", "c.a"], ["c.b", "d.cathode"], ["d.anode", "p1.neg"], {wires}, ["cl.a", "u.VS"], ["cl.b", "p1.neg"], ["u.GND", "p1.neg"]"#
            ),
            "p1.neg",
            &[("pulse", pulse)],
        );
        let test = "open\nstep 20ms\nexpect @u.VS > 3V\n";
        fs::write(dir.path().join("tests/a.test"), test).unwrap();
        assert_eq!(problems(&dir), [""; 0], "{rectifier}");
    }
    // One that pumps below ground, with the part's plus side on ground through a resistor.
    let below = bench(
        r#""p1": { "type": "./pulse" }, "r": { "type": "resistor-axial", "resistance": "10" }, "c": { "type": "capacitor-ceramic-disc", "capacitance": "10u" }, "d": { "type": "diode-1n4007" }, "e": { "type": "diode-1n4007" }, "f": { "type": "resistor-axial", "resistance": "10" }, "cl": { "type": "capacitor-ceramic-disc", "capacitance": "1u" }, "u": { "type": "tmp36" }"#,
        r#"["p1.pos", "r.a"], ["r.b", "c.a"], ["c.b", "d.anode"], ["d.cathode", "p1.neg"], ["c.b", "e.cathode"], ["e.anode", "u.GND"], ["p1.neg", "f.a"], ["f.b", "u.VS"], ["cl.a", "u.VS"], ["cl.b", "u.GND"]"#,
        "p1.neg",
        &[("pulse", pulse)],
    );
    let test = "open\nstep 20ms\nexpect @u.GND < -3V\n";
    fs::write(below.path().join("tests/a.test"), test).unwrap();
    assert_eq!(problems(&below), [""; 0]);
}

/// What orbe reads from the wiring alone may be wrong, so it fails no test. `orbe check` warns
/// and counts no build problem, and the verdict states it.
#[test]
fn a_doubtful_supply_or_ground_is_a_seen_line_and_a_lint() {
    let bmp = r#", "u": { "type": "gy-bmp280" }"#;
    let i2c = r#"["nano.A4", "u.SDA"], ["nano.A5", "u.SCL"]"#;
    let cases = [
        // The pull-up from the sensors' supply to their data line feeds nothing.
        (
            block(
                "nano-ds18b20",
                &[(r##"["bb.j22", "bb.Y22", { "color": "#d12b2b" }],"##, "")],
            ),
            "orbe finds no supply within 1 kohm of `s2.VDD`",
        ),
        // The trimmer between the two rails grounds nothing.
        (
            block(
                "nano-lcd1602",
                &[(r##"["bb.a14", "bb.X13", { "color": "#161616" }],"##, "")],
            ),
            "orbe finds no ground within 1 kohm of `lcd.VSS`",
        ),
        (
            block(
                "nano-dc-motor-mosfet",
                &[(r##"["bat.neg", "bb.Z29", { "color": "#161616" }],"##, "")],
            ),
            "`bat` has no wire on neg",
        ),
        (
            block(
                "nano-dc-motor-mosfet",
                &[(r##"["bat.pos", "bb.Y29", { "color": "#d12b2b" }],"##, "")],
            ),
            "`bat` has no wire on pos",
        ),
        (
            nano(
                true,
                bmp,
                &format!(r#"["nano.5V", "u.VCC"], ["nano.5V", "u.GND"], {i2c}"#),
            ),
            "orbe finds no ground within 1 kohm of `u.GND`",
        ),
        (
            nano(
                true,
                r#", "u": { "type": "relay-module-1ch" }"#,
                r#"["nano.5V", "u.VCC"], ["nano.5V", "u.GND"], ["nano.D2", "u.IN"]"#,
            ),
            "orbe finds no ground within 1 kohm of `u.GND`",
        ),
        (
            nano(
                true,
                r#", "u": { "type": "relay-module-1ch" }, "r": { "type": "resistor-axial", "resistance": "100k" }"#,
                r#"["nano.5V", "r.a"], ["r.b", "u.VCC"], ["u.GND", "nano.GND"], ["nano.D2", "u.IN"]"#,
            ),
            "orbe finds no supply within 1 kohm of `u.VCC`",
        ),
        // The scene's ground names the loose lead, which is no wire.
        (
            bench(
                r#""c1": { "type": "./supply", "voltage": 3 }, "c2": { "type": "./supply", "voltage": 5 }, "u": { "type": "tmp36" }"#,
                r#"["c1.pos", "c2.neg"], ["c2.pos", "u.VS"], ["c2.neg", "u.GND"]"#,
                "c1.neg",
                &[],
            ),
            "`c1` has no wire on neg",
        ),
        // The signal pin on the ground's own wire is not the one to name.
        (
            nano(
                true,
                r#", "u": { "type": "relay-module-1ch" }"#,
                r#"["nano.5V", "u.VCC"], ["u.IN", "u.GND"], ["u.IN", "nano.3V3"]"#,
            ),
            "orbe finds no ground within 1 kohm of `u.GND`",
        ),
    ];
    for (dir, want) in cases {
        let run = orbe(dir.path(), &["test"]);
        assert!(
            run.stdout.contains(&format!("  seen         {want}\n")),
            "{want}: {}",
            run.stdout
        );
        assert!(!run.stdout.contains("scene.unconnected"), "{}", run.stdout);
        let lint = orbe(dir.path(), &["check", "scene.jsonc"]);
        assert!(
            lint.stdout
                .contains(&format!("warning[scene.unconnected]: {want}\n")),
            "{want}: {}",
            lint.stdout
        );
        let count = "\nno build problem before a run; ";
        assert!(lint.stdout.contains(count), "{want}: {}", lint.stdout);
    }
}

/// A sensor with its `SDA` wire left out, and one whose `SCL` wire ends in a row no board is on. The
/// verdict names the pin, and so does `orbe check`.
#[test]
fn an_i2c_part_with_one_line_open_is_a_seen_line_and_a_lint() {
    let bmp = r#", "u": { "type": "gy-bmp280" }"#;
    let power = r#"["nano.3V3", "u.VCC"], ["nano.GND", "u.GND"]"#;
    let open = |wires: &str| nano(true, bmp, &format!("{power}, {wires}"));
    let two = r#", "u": { "type": "gy-bmp280" }, "w": { "type": "gy-bmp280" }"#;
    let apart = r#"["nano.3V3", "w.VCC"], ["nano.GND", "w.GND"], ["nano.A4", "u.SDA"], ["u.SDA", "w.SDA"], ["u.SCL", "w.SCL"]"#;
    let cases = [
        (
            open(r#"["nano.A5", "u.SCL"]"#),
            "`u` has no wire on SDA, so `u` never answers on I2C",
        ),
        (
            nano(true, two, &format!("{power}, {apart}")),
            "`w.SCL` is wired, and that wire reaches no board, so `w` never answers on I2C",
        ),
    ];
    for (dir, want) in cases {
        let found = seen(&dir);
        assert!(found.iter().any(|fact| fact == want), "{want}: {found:?}");
        let lint = orbe(dir.path(), &["check", "scene.jsonc"]);
        let line = format!("warning[scene.unconnected]: {want}\n");
        assert!(lint.stdout.contains(&line), "{want}: {}", lint.stdout);
        let record = orbe(dir.path(), &["test", "--json"]).json();
        let facts = record["data"]["verdicts"][0]["facts"].as_array().unwrap();
        let fact = facts.iter().find(|fact| fact["message"] == want).unwrap();
        assert_eq!(fact["kind"], "line_open", "{fact}");
    }
    // A sensor wired for SPI, its chip select on a pin or on ground, has no I2C line to miss. One
    // with it on its supply runs on I2C.
    for (select, spi) in [("nano.D10", true), ("nano.GND", true), ("nano.3V3", false)] {
        let wired = open(&format!(r#"["nano.D13", "u.SCL"], ["{select}", "u.CSB"]"#));
        let told = seen(&wired).iter().any(|fact| fact.contains("I2C"));
        assert_eq!(told, !spi, "{select}");
    }
    let whole = open(r#"["nano.A4", "u.SDA"], ["nano.A5", "u.SCL"]"#);
    assert!(!seen(&whole).iter().any(|fact| fact.contains("I2C")));
    // A module on nothing but its supply may be left so.
    let neither = nano(true, bmp, power);
    assert!(!seen(&neither).iter().any(|fact| fact.contains("I2C")));
    // An unused part with one line tied to 3V3 or GND and the other open stays quiet.
    for rail in ["nano.3V3", "nano.GND"] {
        let unused = open(&format!(r#"["{rail}", "u.SCL"]"#));
        assert!(
            !seen(&unused).iter().any(|fact| fact.contains("I2C")),
            "{rail}"
        );
    }
}

/// An I2C line wired straight to a supply or ground is named in `orbe check` and `orbe test`,
/// without repeating the unwired board pin in `orbe test`.
#[test]
fn an_i2c_line_on_a_rail_or_ground_is_named_without_repeating_the_board_pin() {
    let run_block = |id: &str, board: &str, ms: u32, edits: &[(&str, &str)]| {
        let dir = block(id, edits);
        let test = format!("open\nstep {ms}ms\nexpect @{board}.GND < 1V\n");
        fs::write(dir.path().join("tests/a.test"), test).unwrap();
        dir
    };
    let cases = [
        (
            run_block("nano-oled", "nano", 270, &[(r#""bb.c8""#, r#""bb.c2""#)]),
            "`oled.SDA` is wired to a supply, so `oled` never answers on I2C",
        ),
        (
            run_block("nano-oled", "nano", 270, &[(r#""bb.c8""#, r#""bb.c14""#)]),
            "`oled.SDA` is wired to ground, so `oled` never answers on I2C",
        ),
        (
            run_block("nano-oled", "nano", 270, &[(r#""bb.c9""#, r#""bb.c2""#)]),
            "`oled.SCL` is wired to a supply, so `oled` never answers on I2C",
        ),
        (
            run_block("nano-oled", "nano", 270, &[(r#""bb.c9""#, r#""bb.c14""#)]),
            "`oled.SCL` is wired to ground, so `oled` never answers on I2C",
        ),
        (
            run_block(
                "nano-plant-light",
                "nano",
                300,
                &[(r#"["bb.a8", "clock.SDA""#, r#"["bb.a2", "clock.SDA""#)],
            ),
            "`clock.SDA` is wired to a supply, so `clock` never answers on I2C",
        ),
        (
            run_block(
                "nano-plant-light",
                "nano",
                300,
                &[(r#"["bb.a8", "clock.SDA""#, r#"["bb.X1", "clock.SDA""#)],
            ),
            "`clock.SDA` is wired to ground, so `clock` never answers on I2C",
        ),
        (
            run_block(
                "esp32-bmp280-oled",
                "board",
                250,
                &[(r#""bb.j13""#, r#""bb.Y20""#)],
            ),
            "`mod.SDA` is wired to a supply, so `mod` never answers on I2C",
        ),
        (
            run_block(
                "esp32-bmp280-oled",
                "board",
                250,
                &[(r#""bb.j13""#, r#""bb.Z20""#)],
            ),
            "`mod.SDA` is wired to ground, so `mod` never answers on I2C",
        ),
        (
            run_block(
                "devkitc-gy-bmp280",
                "board",
                360,
                &[(r#""bb.j11""#, r#""bb.j21""#)],
            ),
            "`mod.SDA` is wired to a supply, so `mod` never answers on I2C",
        ),
        (
            run_block(
                "devkitc-gy-bmp280",
                "board",
                360,
                &[(r#""bb.j11""#, r#""bb.i1""#)],
            ),
            "`mod.SDA` is wired to ground, so `mod` never answers on I2C",
        ),
    ];
    for (dir, want) in cases {
        let lint = orbe(dir.path(), &["check", "scene.jsonc"]);
        let line = format!("warning[scene.unconnected]: {want}\n");
        assert!(lint.stdout.contains(&line), "{want}: {}", lint.stdout);
        let found = seen(&dir);
        assert!(found.iter().any(|fact| fact == want), "{want}: {found:?}");
        assert!(
            !found
                .iter()
                .any(|fact| fact.starts_with("the sketch drove ")),
            "{want}: repeated unwired board pin: {found:?}"
        );
    }
}

/// An I2C line on the wrong GPIO pin, SDA and SCL swapped, or a powered module with neither line
/// wired while the sketch runs I2C are each named once in `orbe test`, and right builds stay quiet.
#[test]
fn an_i2c_line_on_the_wrong_pin_or_swapped_or_neither_is_named() {
    let run_block = |id: &str, board: &str, ms: u32, edits: &[(&str, &str)]| {
        let dir = block(id, edits);
        let test = format!("open\nstep {ms}ms\nexpect @{board}.GND < 1V\n");
        fs::write(dir.path().join("tests/a.test"), test).unwrap();
        dir
    };
    let cases = [
        // Wrong GPIO pin (single module and two-module bus, all three boards).
        (
            run_block("nano-oled", "nano", 270, &[(r#""bb.c8""#, r#""bb.c7""#)]),
            "`oled.SDA` is wired to `nano.A3`, not `nano.A4`, so `oled` never answers on I2C",
        ),
        (
            run_block("nano-oled", "nano", 270, &[(r#""bb.c9""#, r#""bb.c7""#)]),
            "`oled.SCL` is wired to `nano.A3`, not `nano.A5`, so `oled` never answers on I2C",
        ),
        (
            run_block(
                "nano-plant-light",
                "nano",
                300,
                &[(r#"["bb.a8", "clock.SDA""#, r#"["bb.a7", "clock.SDA""#)],
            ),
            "`clock.SDA` is wired to `nano.A3`, not `nano.A4`, so `clock` never answers on I2C",
        ),
        (
            run_block(
                "esp32-bmp280-oled",
                "board",
                250,
                &[(r#""bb.j13""#, r#""bb.j11""#)],
            ),
            "`oled.SDA` is wired to `board.GPIO25`, not `board.GPIO32`, so `oled` never answers on I2C",
        ),
        (
            run_block(
                "devkitc-gy-bmp280",
                "board",
                360,
                &[(r#""bb.j11""#, r#""bb.j19""#)],
            ),
            "`mod.SDA` is wired to `board.GPIO4`, not `board.GPIO8`, so `mod` never answers on I2C",
        ),
        // Swapped SDA and SCL.
        (
            run_block(
                "nano-oled",
                "nano",
                270,
                &[
                    (r#"["bb.c9", "bb.d22""#, r#"["bb.c8", "bb.d22""#),
                    (r#"["bb.c8", "bb.e23""#, r#"["bb.c9", "bb.e23""#),
                ],
            ),
            "`oled.SDA` and `oled.SCL` are swapped, so `oled` never answers on I2C",
        ),
        (
            run_block(
                "nano-plant-light",
                "nano",
                300,
                &[
                    (r#"["bb.a8", "clock.SDA""#, r#"["bb.a9", "clock.SDA""#),
                    (r#"["bb.a9", "clock.SCL""#, r#"["bb.a8", "clock.SCL""#),
                ],
            ),
            "`clock.SDA` and `clock.SCL` are swapped, so `clock` never answers on I2C",
        ),
        (
            run_block(
                "esp32-bmp280-oled",
                "board",
                250,
                &[
                    (r#"["bb.j12", "bb.i27""#, r#"["bb.j13", "bb.i27""#),
                    (r#"["bb.j13", "bb.i28""#, r#"["bb.j12", "bb.i28""#),
                ],
            ),
            "`oled.SDA` and `oled.SCL` are swapped, so `oled` never answers on I2C",
        ),
        (
            run_block(
                "devkitc-gy-bmp280",
                "board",
                360,
                &[
                    (r#"["bb.j8", "bb.j28"]"#, r#"["bb.j11", "bb.j28"]"#),
                    (r#"["bb.j11", "bb.j27"]"#, r#"["bb.j8", "bb.j27"]"#),
                ],
            ),
            "`mod.SDA` and `mod.SCL` are swapped, so `mod` never answers on I2C",
        ),
        // Supply wired, neither SDA nor SCL.
        (
            run_block(
                "nano-oled",
                "nano",
                270,
                &[
                    (
                        r##"    ["bb.c9", "bb.d22", { "color": "#f1c40f" }], // A5 to SCL"##,
                        "",
                    ),
                    (
                        r##"    ["bb.c8", "bb.e23", { "color": "#2980b9" }], // A4 to SDA"##,
                        "",
                    ),
                ],
            ),
            "`oled` has no wire on SDA or SCL, so `oled` never answers on I2C",
        ),
        (
            run_block(
                "nano-plant-light",
                "nano",
                300,
                &[
                    (
                        r##"    ["bb.a8", "clock.SDA", { "color": "#2f7de1" }], // A4"##,
                        "",
                    ),
                    (
                        r##"    ["bb.a9", "clock.SCL", { "color": "#e8c21a" }], // A5"##,
                        "",
                    ),
                ],
            ),
            "`clock` has no wire on SDA or SCL, so `clock` never answers on I2C",
        ),
        (
            run_block(
                "devkitc-gy-bmp280",
                "board",
                360,
                &[
                    (r#"    ["bb.j8", "bb.j28"], // GPIO9 (SCL) to SCL"#, ""),
                    (r#"    ["bb.j11", "bb.j27"], // GPIO8 (SDA) to SDA"#, ""),
                ],
            ),
            "`mod` has no wire on SDA or SCL, so `mod` never answers on I2C",
        ),
    ];
    for (dir, want) in cases {
        let found = seen(&dir);
        assert!(found.iter().any(|fact| fact == want), "{want}: {found:?}");
        assert!(
            !found
                .iter()
                .any(|fact| fact.starts_with("the sketch drove ")),
            "{want}: repeated unwired board pin: {found:?}"
        );
    }
    // Right builds stay quiet: custom ESP32 pins (GPIO32/33), S3 default pins, and a module behind
    // a BSS138 level shifter.
    let shifted = nano(
        true,
        r#", "sh": { "type": "bss138-level-shifter" }, "u": { "type": "gy-bmp280" }"#,
        r#"["nano.5V", "sh.HV"], ["nano.3V3", "sh.LV"], ["nano.GND", "sh.GND"], ["nano.A4", "sh.HV1"], ["nano.A5", "sh.HV2"], ["sh.LV1", "u.SDA"], ["sh.LV2", "u.SCL"], ["nano.3V3", "u.VCC"], ["nano.GND", "u.GND"]"#,
    );
    let hex = common::repo().join("blocks/nano-oled/build/hello.ino.hex");
    fs::copy(hex, shifted.path().join("build/button.ino.hex")).unwrap();
    fs::write(
        shifted.path().join("tests/a.test"),
        "open\nstep 270ms\nexpect @nano.GND < 1V\n",
    )
    .unwrap();
    for dir in [
        run_block("esp32-bmp280-oled", "board", 250, &[]),
        run_block("devkitc-gy-bmp280", "board", 360, &[]),
        shifted,
    ] {
        let found = seen(&dir);
        assert!(
            !found.iter().any(|fact| fact.contains("I2C")),
            "sound build warned: {found:?}"
        );
    }
}

/// An I2C module whose line reaches an unmodeled part (a custom mux, a `joins_only` part, or a
/// `not_simulated` part) stays quiet; one whose lines are wired to nowhere says so rather than
/// claiming they have no wire; and an unpowered module without SDA/SCL keeps the driven bus pins.
#[test]
fn i2c_unmodeled_wired_nowhere_and_unpowered_cases() {
    let hex = common::repo().join("blocks/nano-oled/build/hello.ino.hex");
    let setup = |parts: &str, wires: &str, mux: Option<&str>| {
        let dir = nano(true, parts, wires);
        fs::copy(&hex, dir.path().join("build/button.ino.hex")).unwrap();
        fs::write(
            dir.path().join("tests/a.test"),
            "open\nstep 270ms\nexpect @nano.GND < 1V\n",
        )
        .unwrap();
        if let Some(body) = mux {
            fs::create_dir_all(dir.path().join("mux")).unwrap();
            fs::write(dir.path().join("mux/part.jsonc"), body).unwrap();
        }
        dir
    };

    // Point 2: behind an unmodeled mux (with and without joins_only) stays quiet on I2C.
    let mux_wires = r#"["nano.3V3", "u.VCC"], ["nano.GND", "u.GND"], ["nano.3V3", "o.VCC"], ["nano.GND", "o.GND"], ["nano.A4", "o.SDA"], ["nano.A5", "o.SCL"], ["nano.5V", "m.VIN"], ["nano.GND", "m.GND"], ["nano.A4", "m.SDA"], ["nano.A5", "m.SCL"], ["m.SD0", "u.SDA"], ["m.SC0", "u.SCL"]"#;
    let mux_parts = r#", "m": { "type": "./mux" }, "u": { "type": "gy-bmp280" }, "o": { "type": "oled-ssd1306-128x64" }"#;
    for (label, body) in [
        (
            "no_model mux",
            r#"{"format": 1, "pins": {"VIN": [1], "GND": [2], "SDA": [3], "SCL": [4], "SD0": [5], "SC0": [6]}}"#,
        ),
        (
            "joins_only mux",
            r#"{"format": 1, "joins_only": true, "pins": {"VIN": [1], "GND": [2], "SDA": [3], "SCL": [4], "SD0": [5], "SC0": [6]}}"#,
        ),
    ] {
        let dir = setup(mux_parts, mux_wires, Some(body));
        let run = orbe(dir.path(), &["test"]);
        assert!(
            !run.stdout.contains("I2C"),
            "{label}: unexpected I2C line:\n{}",
            run.stdout
        );
    }

    // Point 4: wired to empty breadboard rows or to another module says "is wired ... reaches no
    // board", not "has no wire on".
    let wrong_row = setup(
        r#", "bb": { "type": "breadboard-400" }, "u": { "type": "gy-bmp280" }, "o": { "type": "oled-ssd1306-128x64" }"#,
        r#"["nano.3V3", "o.VCC"], ["nano.GND", "o.GND"], ["nano.A4", "o.SDA"], ["nano.A5", "o.SCL"], ["nano.3V3", "u.VCC"], ["nano.GND", "u.GND"], ["bb.a3", "u.SDA"], ["bb.a5", "u.SCL"]"#,
        None,
    );
    let two_joined = setup(
        r#", "u": { "type": "gy-bmp280" }, "w": { "type": "gy-bmp280" }, "o": { "type": "oled-ssd1306-128x64" }"#,
        r#"["nano.3V3", "o.VCC"], ["nano.GND", "o.GND"], ["nano.A4", "o.SDA"], ["nano.A5", "o.SCL"], ["nano.3V3", "u.VCC"], ["nano.GND", "u.GND"], ["nano.3V3", "w.VCC"], ["nano.GND", "w.GND"], ["u.SDA", "w.SDA"], ["u.SCL", "w.SCL"]"#,
        None,
    );
    for (label, dir) in [("wrong row", wrong_row), ("two joined", two_joined)] {
        let found = seen(&dir);
        let want = "`u.SDA` and `u.SCL` are wired, and neither wire reaches a board, so `u` never answers on I2C";
        assert!(
            found.iter().any(|f| f == want),
            "{label}: expected {want:?}, got {found:?}"
        );
    }

    // Point 5: missing GND, SDA and SCL keeps the driven unwired A4/A5 seen line.
    let no_gnd = setup(
        r#", "o": { "type": "oled-ssd1306-128x64" }"#,
        r#"["nano.5V", "o.VCC"]"#,
        None,
    );
    let run = orbe(no_gnd.path(), &["test"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("warning[scene.unconnected] `o` has no wire on GND"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("the sketch drove nano.A4 and nano.A5, with nothing wired to them"),
        "{}",
        run.stdout
    );
}

/// An I2C miswiring stays named when the board resets after running I2C and the test ends before
/// the second boot reaches `Wire.begin()`.
#[test]
fn an_i2c_mistake_survives_a_reset_in_the_middle() {
    let hex = common::repo().join("blocks/nano-oled/build/hello.ino.hex");
    let reset_test =
        "open\nstep 270ms\npress @rst\nstep 20ms\nrelease @rst\nstep 10ms\nexpect @nano.GND < 1V\n";
    for (label, wires, want) in [
        (
            "reset wrong pin",
            r#"["nano.3V3", "o.VCC"], ["nano.GND", "o.GND"], ["nano.A3", "o.SDA"], ["nano.A5", "o.SCL"], ["nano.RESET", "rst.a"], ["rst.b", "nano.GND"]"#,
            "`o.SDA` is wired to `nano.A3`, not `nano.A4`, so `o` never answers on I2C",
        ),
        (
            "reset swapped",
            r#"["nano.3V3", "o.VCC"], ["nano.GND", "o.GND"], ["nano.A5", "o.SDA"], ["nano.A4", "o.SCL"], ["nano.RESET", "rst.a"], ["rst.b", "nano.GND"]"#,
            "`o.SDA` and `o.SCL` are swapped, so `o` never answers on I2C",
        ),
    ] {
        let dir = nano(
            true,
            r#", "o": { "type": "oled-ssd1306-128x64" }, "rst": { "type": "tactile-switch-6mm" }"#,
            wires,
        );
        fs::copy(&hex, dir.path().join("build/button.ino.hex")).unwrap();
        fs::write(dir.path().join("tests/a.test"), reset_test).unwrap();
        let found = seen(&dir);
        assert!(found.iter().any(|f| f == want), "{label}: {found:?}");
    }
}

/// A catalog `joins_only` part such as a pin header on an I2C bus is understood and silences
/// neither runtime nor static I2C checks.
#[test]
fn a_catalog_header_on_i2c_does_not_silence_mistakes() {
    let hex = common::repo().join("blocks/nano-oled/build/hello.ino.hex");
    let make = |wires: &str| {
        let dir = nano(
            true,
            r#", "o": { "type": "oled-ssd1306-128x64" }, "hdr": { "type": "pin-header-1x4" }"#,
            wires,
        );
        fs::copy(&hex, dir.path().join("build/button.ino.hex")).unwrap();
        fs::write(
            dir.path().join("tests/a.test"),
            "open\nstep 270ms\nexpect @nano.GND < 1V\n",
        )
        .unwrap();
        dir
    };
    let swapped = make(
        r#"["nano.3V3", "o.VCC"], ["nano.GND", "o.GND"], ["nano.A4", "hdr.1"], ["hdr.1", "o.SCL"], ["nano.A5", "hdr.2"], ["hdr.2", "o.SDA"]"#,
    );
    let found = seen(&swapped);
    assert!(
        found
            .iter()
            .any(|f| f == "`o.SDA` and `o.SCL` are swapped, so `o` never answers on I2C"),
        "hdr swapped: {found:?}"
    );
    let on_gnd = make(
        r#"["nano.3V3", "o.VCC"], ["nano.GND", "o.GND"], ["nano.A5", "hdr.1"], ["hdr.1", "o.SCL"], ["nano.GND", "o.SDA"]"#,
    );
    let want_gnd = "`o.SDA` is wired to ground, so `o` never answers on I2C";
    let lint = orbe(on_gnd.path(), &["check", "scene.jsonc"]);
    assert!(
        lint.stdout
            .contains(&format!("warning[scene.unconnected]: {want_gnd}\n")),
        "hdr on gnd check: {}",
        lint.stdout
    );
    let found = seen(&on_gnd);
    assert!(
        found.iter().any(|f| f == want_gnd),
        "hdr on gnd test: {found:?}"
    );
}

/// The board on USB and the motor on its battery share a gate and no ground, so the motor never
/// turns, and a test that does not look at it fails too.
#[test]
fn a_gate_wire_with_no_ground_wire_is_a_problem() {
    let ground = r##"["bb.j12", "bb.Z13", { "color": "#161616" }],"##;
    let dir = block("nano-dc-motor-mosfet", &[(ground, "")]);
    // Then a pin on the plus lead of a second supply, whose minus lead reaches no ground of its own.
    let plus = nano(
        true,
        r#", "bat": { "type": "barrel-jack-dc21", "voltage": 5 }, "r": { "type": "resistor-axial", "resistance": "330" }, "led": { "type": "led-5mm" }"#,
        r#"["nano.D2", "r.a"], ["r.b", "led.anode"], ["led.cathode", "bat.sleeve"], ["bat.center", "r.a"]"#,
    );
    for (dir, pin) in [(dir, "nano.D9"), (plus, "nano.D2")] {
        assert_eq!(
            problems(&dir)[0],
            format!(
                "scene.unconnected: `{pin}` goes to a circuit that `bat` powers, and no wire joins their grounds, so the signal cannot arrive"
            )
        );
    }
}

/// A ring with no ground wire still warns on `ring.DIN`, and the wire left out leads the verdict.
#[test]
fn a_missing_wire_leads_the_problems_it_causes() {
    let ground = r##"["bb.Z29", "ring.GND", { "color": "#161616" }],"##;
    let dir = block("nano-neopixel-ring", &[(ground, "")]);
    let found = problems(&dir);
    assert!(found.len() > 1, "{found:#?}");
    assert_eq!(found[0], "scene.unconnected: `ring` has no wire on GND");
}

/// An OLED with no supply holds an ESP32-S3's I2C bus low. The driver's bus clear runs, and the
/// sketch goes on past its I2C errors to the end of the test.
#[test]
fn a_sketch_runs_on_when_its_i2c_module_has_no_supply() {
    let supply = r##"["bb.j2", "bb.h29", { "color": "#d12b2b" }],"##;
    let dir = block("devkitc-oled-sh1106", &[(supply, "")]);
    let test = "open\nstep 300ms\nexpect @board.3V3 > 3V\n";
    fs::write(dir.path().join("tests/a.test"), test).unwrap();
    let found = problems(&dir);
    assert_eq!(found[0], "scene.unconnected: `oled` has no wire on VCC");
}

/// A BMP280 with its core and its I/O supply on one 5 V rail is over its limit once.
#[test]
fn two_supply_pins_on_one_rail_say_an_overvoltage_once() {
    let dir = bench(
        r#""v1": { "type": "./supply", "voltage": 5 }, "u": { "type": "bmp280" }"#,
        r#"["v1.pos", "u.VDD"], ["v1.pos", "u.VDDIO"], ["v1.neg", "u.GND"], ["v1.pos", "u.CSB"], ["v1.pos", "u.SDI"], ["v1.pos", "u.SCK"], ["v1.neg", "u.SDO"]"#,
        "v1.neg",
        &[],
    );
    let found = problems(&dir);
    let supply = found.iter().filter(|line| line.contains("u.VDD"));
    assert_eq!(supply.count(), 1, "{found:#?}");
}

/// No hint joins two supplies: a loose battery lead goes to what the battery powers, and a
/// ground pin on a supply's wire moves off it.
#[test]
fn a_hint_never_joins_two_supplies() {
    let bat = block(
        "nano-dc-motor-mosfet",
        &[(r##"["bat.pos", "bb.Y29", { "color": "#d12b2b" }],"##, "")],
    );
    let ground = nano(
        true,
        r#", "u": { "type": "hc-sr04" }"#,
        r#"["nano.5V", "u.VCC"], ["nano.5V", "u.GND"], ["nano.D9", "u.TRIG"], ["nano.D10", "u.ECHO"]"#,
    );
    for (dir, hint) in [
        (
            bat,
            r#"hint: wire it to what it powers, as ["bat.pos", "<part>.VCC"]"#,
        ),
        (
            ground,
            r#"hint: take `u.GND` off the supply it is on, and wire it, as ["u.GND", "<part>.GND"]"#,
        ),
    ] {
        let lint = orbe(dir.path(), &["check", "scene.jsonc"]);
        assert!(lint.stdout.contains(hint), "{hint}: {}", lint.stdout);
    }
}

/// An HC-SR04 fed from the Nano's 5 V through `feed`, its parts and wires, on the ultrasonic
/// Block's firmware, with `test` as its test.
fn ultrasonic(feed: (&str, &str), test: &str) -> TempDir {
    let (parts, wires) = feed;
    let dir = nano(
        true,
        &format!(r#", "us": {{ "type": "hc-sr04" }}{parts}"#),
        &format!(
            r#"["nano.D9", "us.TRIG"], ["nano.D10", "us.ECHO"], ["nano.D10", "r.a"], ["r.b", "nano.GND"], ["us.GND", "nano.GND"], {wires}"#
        ),
    );
    let hex = common::repo().join("blocks/nano-ultrasonic/build/ultrasonic.ino.hex");
    fs::copy(hex, dir.path().join("build/button.ino.hex")).unwrap();
    fs::write(dir.path().join("tests/a.test"), test).unwrap();
    dir
}

const PULL_DOWN: &str = r#", "r": { "type": "resistor-axial", "resistance": "100k" }"#;

/// An open button leaks enough to lift a module that draws nothing, and not enough to run it. The
/// module is off until the press, measures while it is held, and is off again after it.
#[test]
fn a_module_behind_an_open_button_starts_on_the_press() {
    let dir = ultrasonic(
        (
            &format!(r#"{PULL_DOWN}, "k": {{ "type": "tactile-switch-6mm" }}"#),
            r#"["nano.5V", "k.a"], ["k.b", "us.VCC"]"#,
        ),
        "open\nstep 300ms\nexpect @us.VCC < 0.1V\nexpect serial contains \"Out of range\"\npress @k\nstep 600ms\nexpect @us.VCC > 4.5V\nexpect serial contains \"Distance: 99\"\nrelease @k\nstep 300ms\nexpect @us.VCC < 0.1V\nexpect no diagnostics\n",
    );
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
}

/// A module that starts on its own supply keeps no load on it while off. So the edge of a P
/// transistor that switches it never pulls its supply under ground, and a diode in the feed drops
/// nothing before the module starts.
#[test]
fn a_module_behind_a_transistor_or_a_diode_starts_as_it_did() {
    let switched = "open\nstep 300ms\npress @k\nstep 600ms\nexpect serial contains \"Distance: 99\"\nrelease @k\nstep 300ms\n";
    let high_side = |transistor: &str, [from, gate, to]: [&str; 3]| {
        (
            format!(
                r#"{PULL_DOWN}, "q": {{ "type": "{transistor}" }}, "k": {{ "type": "tactile-switch-6mm" }}, "rg": {{ "type": "resistor-axial", "resistance": "1k" }}, "up": {{ "type": "resistor-axial", "resistance": "10k" }}"#
            ),
            format!(
                r#"["nano.5V", "q.{from}"], ["q.{to}", "us.VCC"], ["nano.5V", "up.a"], ["up.b", "q.{gate}"], ["q.{gate}", "rg.a"], ["rg.b", "k.a"], ["k.b", "nano.GND"]"#
            ),
        )
    };
    for (transistor, pins) in [
        ("pnp-2n3906-to92", ["emitter", "base", "collector"]),
        ("pmos-fdn340p-sot23", ["S", "G", "D"]),
    ] {
        let (parts, wires) = high_side(transistor, pins);
        let run = orbe(ultrasonic((&parts, &wires), switched).path(), &["test"]);
        assert_eq!(run.code, 0, "{transistor}: {}{}", run.stdout, run.stderr);
        assert!(!run.stdout.contains("supply_reversed"), "{}", run.stdout);
    }
    let diode = (
        &*format!(r#"{PULL_DOWN}, "d": {{ "type": "diode-1n4007" }}"#),
        r#"["nano.5V", "d.anode"], ["d.cathode", "us.VCC"]"#,
    );
    let measures = "open\nstep 300ms\nexpect serial contains \"Distance: 99\"\n";
    let run = orbe(ultrasonic(diode, measures).path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
}

/// Each switch-off dips a module's supply under its ground for a moment, and a signal pin with a
/// pull-up to that supply goes with it. A module switched often is as sound as one switched once.
#[test]
fn a_module_switched_often_is_quiet() {
    for (transistor, [from, gate, to]) in [
        ("pnp-2n3906-to92", ["emitter", "base", "collector"]),
        ("pmos-irf9540n-to220", ["source", "gate", "drain"]),
    ] {
        let dir = bench(
            &r#""v1": { "type": "./supply", "voltage": 5 }, "u": { "type": "ds18b20" }, "pull": { "type": "resistor-axial", "resistance": "4.7k" }, "q": { "type": "{transistor}" }, "k": { "type": "tactile-switch-6mm" }, "rg": { "type": "resistor-axial", "resistance": "1k" }, "up": { "type": "resistor-axial", "resistance": "10k" }"#
                .replace("{transistor}", transistor),
            &format!(
                r#"["v1.pos", "q.{from}"], ["q.{to}", "u.VDD"], ["v1.neg", "u.GND"], ["u.VDD", "pull.a"], ["pull.b", "u.DQ"], ["v1.pos", "up.a"], ["up.b", "q.{gate}"], ["q.{gate}", "rg.a"], ["rg.b", "k.a"], ["k.b", "v1.neg"]"#
            ),
            "v1.neg",
            &[],
        );
        for times in [1, 2, 3, 20] {
            let presses = "press @k\nstep 10ms\nrelease @k\nstep 10ms\n".repeat(times);
            let test = format!("open\nstep 10ms\n{presses}expect @v1.neg < 1V\n");
            fs::write(dir.path().join("tests/a.test"), test).unwrap();
            assert_eq!(problems(&dir), [""; 0], "{transistor}, {times} times");
        }
    }
}

/// A transistor that switches a sensor's ground dips its supply too. The leakage of the
/// microcontroller on the signal pin holds that pin a millivolt past the supply, which is no fault.
#[test]
fn a_switched_ground_is_quiet_with_its_signals_on_a_microcontroller() {
    for (module, wires) in [
        (
            r#""u": { "type": "ds18b20" }, "pull": { "type": "resistor-axial", "resistance": "4.7k" }"#,
            r#"["nano.5V", "u.VDD"], ["u.VDD", "pull.a"], ["pull.b", "u.DQ"], ["u.DQ", "nano.D4"]"#,
        ),
        (
            r#""u": { "type": "lcd1602-i2c" }"#,
            r#"["nano.5V", "u.VCC"], ["u.SDA", "nano.A4"], ["u.SCL", "nano.A5"]"#,
        ),
    ] {
        for (transistor, [from, gate, to]) in [
            ("npn-2n2222-to92", ["emitter", "base", "collector"]),
            ("nmos-irlz44n-to220", ["source", "gate", "drain"]),
        ] {
            let dir = nano(
                true,
                &format!(
                    r#", {module}, "q": {{ "type": "{transistor}" }}, "k": {{ "type": "tactile-switch-6mm" }}, "rg": {{ "type": "resistor-axial", "resistance": "1k" }}, "down": {{ "type": "resistor-axial", "resistance": "10k" }}"#
                ),
                &format!(
                    r#"{wires}, ["u.GND", "q.{to}"], ["q.{from}", "nano.GND"], ["nano.GND", "down.a"], ["down.b", "q.{gate}"], ["q.{gate}", "rg.a"], ["rg.b", "k.a"], ["k.b", "nano.5V"]"#
                ),
            );
            let presses = "press @k\nstep 10ms\nrelease @k\nstep 10ms\n".repeat(2);
            let test = format!("open\nstep 10ms\n{presses}expect @nano.GND < 1V\n");
            fs::write(dir.path().join("tests/a.test"), test).unwrap();
            assert_eq!(problems(&dir), [""; 0], "{transistor}: {module}");
        }
    }
}

/// A relay whose closed contact feeds its own coil stops the engine at the start, and the test
/// still names the wire a sensor lacks, first.
#[test]
fn a_run_that_cannot_start_names_the_wire_left_out() {
    let dir = bench(
        r#""v1": { "type": "./supply", "voltage": 5 }, "k": { "type": "relay-srd-05vdc-sl-c" }, "us": { "type": "hc-sr04" }"#,
        r#"["v1.pos", "k.COM"], ["k.NC", "k.coil_a"], ["k.coil_b", "v1.neg"], ["v1.pos", "us.VCC"]"#,
        "v1.neg",
        &[],
    );
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    let named = (run.stdout)
        .find("warning[scene.unconnected]: `us` has no wire on GND")
        .unwrap_or_else(|| panic!("{}", run.stdout));
    let error = run.stdout.find("error[chip.unsettled]").unwrap();
    assert!(named < error, "{}", run.stdout);
    assert!(
        run.stdout
            .contains("hint: fix the warnings above, then run `open` again"),
        "{}",
        run.stdout
    );
    assert!(!run.stdout.contains("report this"), "{}", run.stdout);
}

/// A shift register on a supply that is backwards from 1 ms to 2 ms, with its data pin at 12 V
/// from 5 ms on.
#[test]
fn a_reversal_that_ended_hides_no_later_fault() {
    let dir = bench(
        r#""v1": { "type": "./rev" }, "s": { "type": "./late" }, "u": { "type": "hc595-dip16" }"#,
        r#"["v1.pos", "u.VCC"], ["v1.neg", "u.GND"], ["s.pos", "u.SER"], ["s.neg", "v1.neg"], ["u.SRCLK", "v1.neg"], ["u.RCLK", "v1.neg"], ["u.OE", "v1.neg"], ["u.SRCLR", "v1.pos"]"#,
        "v1.neg",
        &[
            ("rev", &steps(5.0, &[(1, -1.0), (2, 5.0)])),
            ("late", &steps(0.0, &[(5, 12.0)])),
        ],
    );
    let found = problems(&dir);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found
            .iter()
            .any(|line| line.starts_with("rating.voltage: u.SER reaches 12 V")),
        "{found:?}"
    );
}

const TWO_CHIPS: &str = r#"{ "format": 1,
    "parts": { "sr": { "type": "hc595-dip16" }, "op": { "type": "lm358-dip8" }, "q": { "type": "nmos-irlz44n-to220" }, "l": { "type": "relay-srd-05vdc-sl-c" } },
    "wires": [["VCC1", "sr.VCC"], ["GND", "sr.GND"], ["GND", "sr.SER"], ["GND", "sr.SRCLK"], ["GND", "sr.RCLK"], ["GND", "sr.OE"], ["GND", "sr.SRCLR"],
        ["VCC2", "op.VCC"], ["GND", "op.GND"], ["GND", "op.IN1_P"], ["op.IN1_N", "op.OUT1"], ["GND", "op.IN2_P"], ["op.IN2_N", "op.OUT2"],
        ["COIL", "l.coil_a"], ["l.coil_b", "q.drain"], ["q.source", "GND"], ["GATE", "q.gate"]],
    "pins": { "VCC1": [1], "VCC2": [2], "GND": [3], "COIL": [4], "GATE": [5] } }"#;

/// One supply of a module is backwards. Its other chip at 40 V and the kick of its coil with no
/// diode are faults of their own, and so is 12 V on a board's pin beside a reversed VIN.
#[test]
fn a_reversed_supply_hides_no_fault_it_did_not_cause() {
    let module = bench(
        r#""v1": { "type": "./supply", "voltage": 5 }, "v2": { "type": "./supply", "voltage": 40 }, "v3": { "type": "./supply", "voltage": 5 }, "g": { "type": "./gate" }, "u": { "type": "./two" }"#,
        r#"["v1.neg", "u.VCC1"], ["v1.pos", "u.GND"], ["v2.pos", "u.VCC2"], ["v2.neg", "u.GND"], ["v3.pos", "u.COIL"], ["v3.neg", "u.GND"], ["g.pos", "u.GATE"], ["g.neg", "u.GND"]"#,
        "v1.pos",
        &[("two", TWO_CHIPS), ("gate", &steps(5.0, &[(5, 0.0)]))],
    );
    let found = problems(&module);
    for want in [
        "rating.supply_reversed: u.VCC1 supply is reversed",
        "rating.voltage: u.VCC2 reaches 40 V",
        "rating.voltage: u.q.drain reaches",
    ] {
        assert!(
            found.iter().any(|line| line.starts_with(want)),
            "{want}: {found:?}"
        );
    }
    let board = nano(
        true,
        r#", "bat": { "type": "barrel-jack-dc21", "voltage": 9 }, "jack": { "type": "barrel-jack-dc21", "voltage": 12 }"#,
        r#"["bat.center", "nano.GND"], ["bat.sleeve", "nano.VIN"], ["jack.center", "nano.D2"], ["jack.sleeve", "nano.GND"]"#,
    );
    let found = problems(&board);
    for want in [
        "rating.supply_reversed: nano.VIN supply is reversed",
        "rating.voltage: nano.D2 reaches 12 V",
    ] {
        assert!(
            found.iter().any(|line| line.starts_with(want)),
            "{want}: {found:?}"
        );
    }
}

/// The reversal names the module's own pin the maker swapped, once, and no warning names a signal
/// pin. The module's own diode then loads the supply, so what feeds it may be named as overloaded.
#[test]
fn a_reversed_module_is_named_once_on_the_pin_the_maker_wired() {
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
    ] {
        let found = problems(&dir);
        let (overloads, reversed): (Vec<_>, Vec<_>) = found
            .iter()
            .partition(|p| p.starts_with("rating.current: ") || p.starts_with("rating.power: "));
        assert_eq!(reversed.len(), 1, "{pin}: {found:?}");
        assert!(
            reversed[0].starts_with(&format!("rating.supply_reversed: {pin} supply is reversed")),
            "{pin}: {found:?}"
        );
        assert!(
            overloads.iter().all(|p| !p.contains(": u.")),
            "{pin}: {found:?}"
        );
    }
}

/// A module wired backwards overloads what feeds it. `open`, the `FAIL` list and the verdict each
/// name the reversal first, as the cause, and the overloads after it.
#[test]
fn a_reversed_module_leads_the_overloads_it_causes() {
    let oled = r#", "u": { "type": "oled-ssd1306-128x64" }"#;
    let swapped = |board: &str| {
        format!(
            r#"["{board}.5V", "u.GND"], ["{board}.GND", "u.VCC"], ["{board}.A4", "u.SDA"], ["{board}.A5", "u.SCL"]"#
        )
    };
    let led = r#""led1": { "type": "led-5mm" },"#;
    let uno = block(
        "uno-button-led",
        &[
            (led, &format!("{led} {},", &oled[2..])),
            (
                r#""wires": ["#,
                &format!(r#""wires": [{},"#, swapped("uno")),
            ),
        ],
    );
    let s3 = |supply: &str| {
        block(
            "devkitc-oled-sh1106",
            &[
                (
                    r#"["bb.j2", "bb.h29","#,
                    &format!(r#"["{supply}", "bb.h30","#),
                ),
                (r#"["bb.j1", "bb.h30","#, r#"["bb.j1", "bb.h29","#),
            ],
        )
    };
    for (dir, board, pin) in [
        (nano(true, oled, &swapped("nano")), "nano", "u.VCC"),
        (uno, "uno", "u.VCC"),
        (s3("board.5V"), "board", "oled.VCC"),
        (s3("board.3V3"), "board", "oled.VCC"),
    ] {
        let test = format!("open\nstep 20ms\nexpect @{board}.GND < 1V\n");
        fs::write(dir.path().join("tests/a.test"), test).unwrap();
        let run = orbe(dir.path(), &["test", "-v"]);
        assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
        let after = |start: &str, line: &str| -> Vec<String> {
            (run.stdout
                .lines()
                .skip_while(|text| !text.starts_with(start)))
            .skip(1)
            .take_while(|text| text.starts_with("  "))
            .filter_map(|text| text.trim().strip_prefix(line))
            .map(|text| text.trim().to_string())
            .collect()
        };
        for list in [
            after("tests/a.test:1> open", "warning["),
            after("FAIL tests/a.test", "warning["),
            after("Build scene.jsonc", "problem      warning["),
        ] {
            let want = format!("rating.supply_reversed] {pin} supply is reversed");
            assert!(list[0].starts_with(&want), "{board}: {}", run.stdout);
            let overload = list[1..].iter().any(|l| l.starts_with("rating.current] "));
            assert!(overload, "{board}: {}", run.stdout);
        }
    }
}

/// `orbe get` lists a reversed module before the overloads it causes, as `open` does.
#[cfg(target_os = "linux")]
#[test]
fn get_names_a_reversed_module_before_the_overloads_it_causes() {
    let dir = nano(
        true,
        r#", "u": { "type": "oled-ssd1306-128x64" }"#,
        r#"["nano.5V", "u.GND"], ["nano.GND", "u.VCC"], ["nano.A4", "u.SDA"], ["nano.A5", "u.SCL"]"#,
    );
    let runtime = crate::harness::Runtime::new();
    runtime.orbe(dir.path(), &["open"]).ok();
    runtime.orbe(dir.path(), &["step", "20ms"]).ok();
    let got = runtime.orbe(dir.path(), &["get", "--json"]).ok().json();
    let listed: Vec<&str> = (got["data"]["diagnostics"].as_array().unwrap().iter())
        .map(|d| d["code"].as_str().unwrap())
        .collect();
    assert_eq!(listed[0], "rating.supply_reversed", "{listed:?}");
    assert!(listed.contains(&"rating.current"), "{listed:?}");
}

/// With the board on USB too, the battery's own pin leads the verdict.
#[test]
fn a_battery_wired_backwards_is_named_first() {
    let dir = nano(
        true,
        r#", "bat": { "type": "battery-9v" }"#,
        r#"["bat.neg", "nano.VIN"], ["bat.pos", "nano.GND"]"#,
    );
    let found = problems(&dir);
    let want = "rating.supply_reversed: nano.VIN ";
    assert!(found[0].starts_with(want), "{found:#?}");
}

/// A USB port holds 1 A and lets its 5 V sag, and the verdict says what to do.
#[test]
fn an_overloaded_usb_port_says_how_to_feed_the_load() {
    let dir = nano(
        true,
        r#", "r": { "type": "resistor-axial", "resistance": "2.2" }"#,
        r#"["nano.5V", "r.a"], ["r.b", "nano.GND"]"#,
    );
    let found = problems(&dir);
    let port = (found.iter())
        .find(|line| line.starts_with("rating.current: usb.host.i peaks at 1 A, over its 500 mA"))
        .unwrap_or_else(|| panic!("{found:#?}"));
    let advice = "; the supply cannot give this circuit enough. If the wiring is right, power the heavy loads from a supply of their own and join the grounds";
    assert!(port.ends_with(advice), "{port}");
}

/// At 650 mA the port still holds its voltage. 9 V on an Uno's 5V pushes current back into it.
#[test]
fn a_usb_port_says_what_the_current_over_its_rating_does() {
    let load = nano(
        true,
        r#", "r": { "type": "resistor-axial", "resistance": "7.5" }"#,
        r#"["nano.5V", "r.a"], ["r.b", "nano.GND"]"#,
    );
    let jack = uno(
        true,
        r#", "jack": { "type": "barrel-jack-dc21", "voltage": 9 }"#,
        r#"["jack.center", "nano.5V"], ["jack.sleeve", "nano.GND"]"#,
    );
    for (dir, advice) in [
        (
            load,
            "; this port still holds its voltage, but others may switch off",
        ),
        (
            jack,
            "; another supply pushes this current back into the port. Use one supply at a time",
        ),
    ] {
        let found = problems(&dir);
        let port = (found.iter())
            .find(|line| line.starts_with("rating.current: usb.host.i"))
            .unwrap_or_else(|| panic!("{found:#?}"));
        assert!(port.ends_with(advice), "{port}");
    }
}

/// A supply on an Uno's 3V3 with nothing on its 5V puts the 3.3 V regulator's output over its
/// input, past the LP2985 sheet's 0.3 V. The verdict names the pin the maker wired.
#[test]
fn a_supply_into_an_unos_3v3_pin_is_a_problem_on_that_pin() {
    for (supply, plus, minus) in [
        (
            r#""type": "barrel-jack-dc21", "voltage": 5"#,
            "center",
            "sleeve",
        ),
        (r#""type": "battery-aa-4x""#, "pos", "neg"),
    ] {
        let dir = uno(
            false,
            &format!(r#", "bat": {{ {supply} }}"#),
            &format!(r#"["bat.{plus}", "nano.3V3"], ["bat.{minus}", "nano.GND"]"#),
        );
        let found = problems(&dir);
        assert!(
            (found.iter()).any(|line| {
                line.starts_with("rating.voltage: uno.3V3 ") && line.contains(" over uno.5V")
            }),
            "{found:#?}"
        );
    }
}

/// An op-amp's unused half with its inputs open is said, and the circuit still runs.
#[test]
fn an_open_op_amp_half_is_a_problem_and_not_a_stop() {
    let dir = nano(
        true,
        r#", "u": { "type": "lm358-dip8" }"#,
        r#"["nano.5V", "u.VCC"], ["u.GND", "nano.GND"], ["nano.D3", "u.IN1_P"], ["u.OUT1", "u.IN1_N"]"#,
    );
    let found = problems(&dir);
    assert!(!found.is_empty());
    for line in found {
        assert!(line.contains("u.IN2_"), "{line}");
    }
}

/// A sound build has no problem, however its power comes in.
#[test]
fn a_sound_build_is_quiet_however_it_is_powered() {
    let jack = r#", "jack": { "type": "barrel-jack-dc21", "voltage": 9 }"#;
    let sonar = r#", "u": { "type": "hc-sr04" }"#;
    let echo = r#"["nano.D9", "u.TRIG"], ["nano.D10", "u.ECHO"]"#;
    let tmp = r#", "u": { "type": "tmp36" }"#;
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
            "a Nano on the tap of two packs whose far end feeds a coil",
            nano(
                false,
                r#", "a": { "type": "battery-aa-4x" }, "b": { "type": "battery-aa-4x" }, "coil": { "type": "inductor-0805", "inductance": "10u", "series_resistance": "120" }"#,
                r#"["a.neg", "nano.GND"], ["a.pos", "b.neg"], ["a.pos", "nano.VIN"], ["b.pos", "coil.1"], ["coil.2", "nano.GND"]"#,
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
        (
            "a sensor whose ground returns through a 100 ohm shunt",
            nano(
                true,
                &format!(r#"{tmp}, "r": {{ "type": "resistor-axial", "resistance": "100" }}"#),
                r#"["nano.5V", "u.VS"], ["u.GND", "r.a"], ["r.b", "nano.GND"], ["nano.A0", "u.VOUT"]"#,
            ),
        ),
        (
            "a sensor on its own supply behind a 100 ohm shunt",
            nano(
                true,
                &format!(
                    r#"{tmp}, "r": {{ "type": "resistor-axial", "resistance": "100" }}, "jack": {{ "type": "barrel-jack-dc21", "voltage": 5 }}"#
                ),
                r#"["jack.center", "u.VS"], ["u.GND", "jack.sleeve"], ["jack.sleeve", "r.a"], ["r.b", "nano.GND"], ["nano.A0", "u.VOUT"]"#,
            ),
        ),
        (
            "a sensor powered from a pin through 10 ohm",
            nano(
                true,
                &format!(r#"{tmp}, "r": {{ "type": "resistor-axial", "resistance": "10" }}"#),
                r#"["nano.D7", "r.a"], ["r.b", "u.VS"], ["u.GND", "nano.GND"], ["nano.A0", "u.VOUT"]"#,
            ),
        ),
        (
            "a sensor powered from a pin through a diode",
            nano(
                true,
                &format!(r#"{tmp}, "d": {{ "type": "diode-1n4007" }}"#),
                r#"["nano.D7", "d.anode"], ["d.cathode", "u.VS"], ["u.GND", "nano.GND"], ["nano.A0", "u.VOUT"]"#,
            ),
        ),
        (
            "a sensor whose ground a pin switches through 22 ohm",
            nano(
                true,
                &format!(r#"{tmp}, "r": {{ "type": "resistor-axial", "resistance": "22" }}"#),
                r#"["nano.5V", "u.VS"], ["u.GND", "r.a"], ["r.b", "nano.D7"], ["nano.A0", "u.VOUT"]"#,
            ),
        ),
        (
            "a sensor whose ground an op-amp holds at half the supply",
            bench(
                r#""v1": { "type": "./supply", "voltage": 9 }, "op": { "type": "lm358-dip8" }, "ra": { "type": "resistor-axial", "resistance": "10k" }, "rb": { "type": "resistor-axial", "resistance": "10k" }, "rl": { "type": "resistor-axial", "resistance": "100k" }, "u": { "type": "tmp36" }"#,
                r#"["v1.pos", "op.VCC"], ["v1.neg", "op.GND"], ["v1.pos", "ra.a"], ["ra.b", "rb.a"], ["rb.b", "v1.neg"], ["ra.b", "op.IN1_P"], ["op.OUT1", "op.IN1_N"], ["op.IN2_P", "v1.neg"], ["op.OUT2", "op.IN2_N"], ["v1.pos", "u.VS"], ["u.GND", "op.OUT1"], ["u.VOUT", "rl.a"], ["rl.b", "op.OUT1"]"#,
                "v1.neg",
                &[],
            ),
        ),
        (
            "a regulator whose ground two resistors raise",
            bench(
                r#""v1": { "type": "./supply", "voltage": 12 }, "reg": { "type": "lm7805-to220" }, "r1": { "type": "resistor-axial", "resistance": "470" }, "r2": { "type": "resistor-axial", "resistance": "220" }, "rl": { "type": "resistor-axial", "resistance": "1k" }"#,
                r#"["v1.pos", "reg.IN"], ["reg.OUT", "r1.a"], ["r1.b", "reg.GND"], ["reg.GND", "r2.a"], ["r2.b", "v1.neg"], ["reg.OUT", "rl.a"], ["rl.b", "v1.neg"]"#,
                "v1.neg",
                &[],
            ),
        ),
        (
            "a pack of two cells with its centre tap unused",
            bench(
                r#""pack": { "type": "./pack" }, "reg": { "type": "lm7805-to220" }, "u": { "type": "tmp36" }, "rl": { "type": "resistor-axial", "resistance": "100k" }"#,
                r#"["pack.pos", "reg.IN"], ["pack.neg", "reg.GND"], ["reg.OUT", "u.VS"], ["pack.neg", "u.GND"], ["u.VOUT", "rl.a"], ["rl.b", "pack.neg"]"#,
                "pack.neg",
                &[(
                    "pack",
                    r#"{ "format": 1, "parts": { "c1": { "type": "battery-aa-4x-cell" }, "c2": { "type": "battery-aa-4x-cell" } }, "wires": [["neg", "c1.neg"], ["c1.pos", "mid"], ["mid", "c2.neg"], ["c2.pos", "pos"]], "pins": { "pos": [1], "mid": [2], "neg": [3] } }"#,
                )],
            ),
        ),
    ];
    for (what, dir) in cases {
        let found = problems(&dir);
        assert!(found.is_empty(), "{what}: {found:?}");
        let doubts: Vec<String> = seen(&dir)
            .into_iter()
            .filter(|fact| fact.contains("orbe finds no") || fact.contains("has no wire on"))
            .collect();
        assert!(doubts.is_empty(), "{what}: {doubts:?}");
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
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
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
            "accepted     scene.unconnected on u.VCC in the scene. Seen: `u` has no wire on VCC. Reason given: It is off for this test.\n"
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
    let lint = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert!(
        lint.stdout
            .contains("warning[scene.unconnected]: `r` has no wire on b"),
        "{}",
        lint.stdout
    );
}

/// Two USB cables on one 5V, in one board or in two joined there, are refused before a run, as
/// no solve shares a load between them. What runs nothing still reads the scene. One cable runs,
/// and so does a battery beside it, whose resistance does.
#[test]
fn two_usb_cables_on_one_5v_are_refused_by_name() {
    const CABLE: &str = r#""usb2": { "type": "usb-cable-micro-b" }"#;
    const BOARD: &str = r#"{ "type": "esp32s3-devkitc-1", "app": "build/button.ino.bin", "partitions": "build/button.ino.partitions.bin" }"#;
    let said = "error[scene.two_supplies]: `usb` and `usb2` both power `board.5V`\n";
    let hint = "  hint: orbe runs with one of them, so remove the other\n";
    let cases = [
        (String::new(), "", "", None),
        (
            format!(", {CABLE}"),
            r#", "usb2": { "mate": "board.j4" }"#,
            "",
            Some(said),
        ),
        (
            format!(r#", "board2": {BOARD}, {CABLE}"#),
            r#", "board2": { "at": [0, 80, 0] }, "usb2": { "mate": "board2.j2" }"#,
            r#"["board2.5V", "board.5V"], ["board2.GND", "board.GND"]"#,
            Some(said),
        ),
        (
            r#", "bat": { "type": "battery-aa-4x" }"#.to_string(),
            "",
            r#"["bat.pos", "board.5V"], ["bat.neg", "board.GND"]"#,
            None,
        ),
    ];
    let dir = block("devkitc-button-led", &[]);
    fs::write(dir.path().join("tests/a.test"), "open\nstep 1ms\n").unwrap();
    for (parts, layout, wires, refused) in cases {
        let scene = format!(
            r#"{{ "format": 4, "parts": {{ "board": {BOARD}, "usb": {{ "type": "usb-cable-micro-b" }}{parts} }}, "nets": {{ "GND": "board.GND" }}, "layout": {{ "board": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "board.j2" }}{layout} }}, "wires": [{wires}] }}"#
        );
        fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
        let check = orbe(dir.path(), &["check", "scene.jsonc"]);
        let test = orbe(dir.path(), &["test", "-v"]);
        if let Some(said) = refused {
            assert_eq!((check.code, test.code), (1, 1));
            let whole = format!("{said}{hint}");
            assert!(check.stdout.contains(&whole), "{}", check.stdout);
            assert!(test.stdout.contains(said), "{}", test.stdout);
            for args in [
                &["check", "--nets"][..],
                &["sheet"],
                &["draw", "--out", "a.png"],
            ] {
                let read = orbe(dir.path(), args);
                assert_eq!(read.code, 0, "{args:?}: {}{}", read.stdout, read.stderr);
            }
        } else {
            assert_eq!(check.code, 0, "{}", check.stdout);
            assert!(test.stdout.contains("t=1ms (from 0s)"), "{}", test.stdout);
        }
    }

    // Two supplies inside one part each go by their own name.
    let supply = |name: &str| {
        format!(
            r#""{name}": {{ "kind": "voltage_source", "pins": {{ "p": "pos", "n": "neg" }}, "voltage": {{ "kind": "steps", "initial": {}, "events": [] }} }}"#,
            r#"{ "value": 5.0, "unit": "V", "source": "user" }"#
        )
    };
    let pair = format!(
        r#"{{ "format": 1, "pins": {{ "pos": [1], "neg": [2] }}, "model": {{ {}, {} }} }}"#,
        supply("main"),
        supply("spare")
    );
    let files = [("pair", pair.as_str())];
    let dir = bench(r#""a": { "type": "./pair" }"#, "", "a.neg", &files);
    let check = orbe(dir.path(), &["check", "scene.jsonc"]);
    let both = "error[scene.two_supplies]: `a.main` and `a.spare` both power `a.pos`\n";
    assert!(check.stdout.contains(both), "{}", check.stdout);
}
