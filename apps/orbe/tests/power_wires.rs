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

/// What orbe reads from the wiring alone may be wrong, so it fails no test. `orbe lint` warns,
/// `orbe check` does not, and the verdict states it.
#[test]
fn a_doubtful_supply_or_ground_is_a_seen_line_and_a_lint() {
    let bmp = r#", "u": { "type": "gy-bmp280" }"#;
    let i2c = r#"["nano.A4", "u.SDA"], ["nano.A5", "u.SCL"]"#;
    let cases = [
        // The rail both modules share has no wire to the board.
        (
            block(
                "nano-relay-led",
                &[(r##"["bb.W20", "bb.Y20", { "color": "#d12b2b" }],"##, "")],
            ),
            "orbe finds no supply within 1 kohm of `relay.VCC`",
        ),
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
        // The board on USB and the motor on its battery share a gate and no ground.
        (
            block(
                "nano-dc-motor-mosfet",
                &[(r##"["bb.j12", "bb.Z13", { "color": "#161616" }],"##, "")],
            ),
            "`nano.D9` is wired to a circuit that `bat` powers, and orbe finds no wire that joins their grounds",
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
        // A pin on the plus lead of a second supply, whose minus lead reaches no ground of its own.
        (
            nano(
                true,
                r#", "bat": { "type": "barrel-jack-dc21", "voltage": 5 }, "r": { "type": "resistor-axial", "resistance": "330" }, "led": { "type": "led-5mm" }"#,
                r#"["nano.D2", "r.a"], ["r.b", "led.anode"], ["led.cathode", "bat.sleeve"], ["bat.center", "r.a"]"#,
            ),
            "`nano.D2` is wired to a circuit that `bat` powers, and orbe finds no wire that joins their grounds",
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
        let lint = orbe(dir.path(), &["lint", "scene.jsonc"]);
        assert!(
            lint.stdout
                .contains(&format!("warning[scene.unconnected]: {want}\n")),
            "{want}: {}",
            lint.stdout
        );
        let check = orbe(dir.path(), &["check", "scene.jsonc"]);
        assert!(!check.stdout.contains("scene.unconnected"), "{want}");
    }
}

/// A ring with no ground wire sets off many warnings, and the wire left out leads the verdict.
#[test]
fn a_missing_wire_leads_the_problems_it_causes() {
    let ground = r##"["bb.Z29", "ring.GND", { "color": "#161616" }],"##;
    let dir = block("nano-neopixel-ring", &[(ground, "")]);
    let found = problems(&dir);
    assert!(found.len() > 5, "{found:#?}");
    assert_eq!(found[0], "scene.unconnected: `ring` has no wire on GND");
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
        let lint = orbe(dir.path(), &["lint", "scene.jsonc"]);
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

/// `module`, its supply on `vcc` and its ground on `gnd`, fed `volts` through a transistor in the
/// wire `feed` names. A press of `k` for 60 ms turns the transistor on. `more` adds parts and
/// wires, with `HI` and `LO` for the two nets the switched feed leaves.
fn switched(
    feed: &str,
    volts: f64,
    module: &str,
    [vcc, gnd]: [&str; 2],
    more: [&str; 2],
) -> TempDir {
    let high = |ty: &str, [from, gate, to]: [&str; 3]| {
        (
            format!(r#""q": {{ "type": "{ty}" }}"#),
            format!(
                r#"["s.pos", "q.{from}"], ["s.pos", "up.a"], ["up.b", "q.{gate}"], ["rg.a", "q.{gate}"], ["s.neg", "k.a"]"#
            ),
            [format!("q.{to}"), "s.neg".to_string()],
        )
    };
    let low = |ty: &str, [from, gate, to]: [&str; 3]| {
        (
            format!(r#""q": {{ "type": "{ty}" }}"#),
            format!(
                r#"["s.neg", "q.{from}"], ["s.neg", "up.a"], ["up.b", "q.{gate}"], ["rg.a", "q.{gate}"], ["s.pos", "k.a"]"#
            ),
            ["s.pos".to_string(), format!("q.{to}")],
        )
    };
    let (part, wires, [hi, lo]) = match feed {
        "PNP" => high("pnp-2n3906-to92", ["emitter", "base", "collector"]),
        "P-MOSFET" => high("pmos-fdn340p-sot23", ["S", "G", "D"]),
        "NPN in the ground wire" => low("npn-2n2222-to92", ["emitter", "base", "collector"]),
        "N-MOSFET in the ground wire" => low("nmos-irlz44n-to220", ["source", "gate", "drain"]),
        _ => panic!("no feed {feed}"),
    };
    let [parts, extra] = more.map(|text| text.replace("HI", &hi).replace("LO", &lo));
    let dir = bench(
        &format!(
            r#""s": {{ "type": "./supply", "voltage": {volts} }}, {part}, "k": {{ "type": "tactile-switch-6mm" }}, "rg": {{ "type": "resistor-axial", "resistance": "1k" }}, "up": {{ "type": "resistor-axial", "resistance": "10k" }}, "m": {{ "type": "{module}" }}{parts}"#
        ),
        &format!(r#"{wires}, ["rg.b", "k.b"], ["{hi}", "m.{vcc}"], ["{lo}", "m.{gnd}"]{extra}"#),
        "s.neg",
        &[],
    );
    let test = "open\nstep 50ms\npress @k\nstep 60ms\nrelease @k\nstep 60ms\nexpect @s.neg < 1V\n";
    fs::write(dir.path().join("tests/a.test"), test).unwrap();
    dir
}

const FEEDS: [&str; 4] = [
    "PNP",
    "P-MOSFET",
    "NPN in the ground wire",
    "N-MOSFET in the ground wire",
];

/// As a transistor switches a module's supply, its own capacitances push the module's floating
/// rail under its ground by a nanocoulomb or so. No supply is reversed. A capacitor on the gate
/// makes that last milliseconds, and a pin with a pull-up goes under the ground with the rail.
#[test]
fn a_transistor_that_switches_a_supply_does_not_reverse_it() {
    let slow = r#", "c": { "type": "capacitor-ceramic-disc", "capacitance": "100n" }"#;
    let on_gate = r#", ["c.a", "q.gate"], ["c.b", "s.neg"]"#;
    let mut cases: Vec<(String, TempDir)> = Vec::new();
    for feed in FEEDS {
        for (module, pins) in [("dht22", ["VDD", "GND"]), ("hc-sr501", ["VCC", "GND"])] {
            let dir = switched(feed, 5.0, module, pins, ["", ""]);
            cases.push((format!("{module}, {feed}"), dir));
        }
    }
    for (module, pins, [part, wires]) in [
        ("dht22", ["VDD", "GND"], ["", ""]),
        ("hc-sr501", ["VCC", "GND"], ["", ""]),
        (
            "ds18b20",
            ["VDD", "GND"],
            [
                r#", "rp": { "type": "resistor-axial", "resistance": "4.7k" }"#,
                r#", ["rp.a", "s.pos"], ["rp.b", "m.DQ"]"#,
            ],
        ),
    ] {
        let more = [format!("{slow}{part}"), format!("{on_gate}{wires}")];
        let more = [more[0].as_str(), more[1].as_str()];
        let dir = switched("N-MOSFET in the ground wire", 5.0, module, pins, more);
        cases.push((format!("{module}, a capacitor on the gate"), dir));
    }
    // A capacitor on the rail holds the charge from step to step.
    let rail = [
        r#", "c": { "type": "capacitor-ceramic-disc", "capacitance": "10p" }"#,
        r#", ["HI", "c.a"], ["LO", "c.b"]"#,
    ];
    let dir = switched("P-MOSFET", 5.0, "dht22", ["VDD", "GND"], rail);
    cases.push(("dht22, a capacitor on the rail".into(), dir));
    for (name, dir) in cases {
        let found = problems(&dir);
        assert!(found.is_empty(), "{name}: {found:?}");
    }
}

/// The same feeds with the module's two wires swapped, from a coin cell to 12 V, and with the
/// kick of a coil that has no diode beside a module wired right.
#[test]
fn a_reversed_module_or_a_coil_behind_a_transistor_is_a_problem() {
    let reversed = |name: String, dir: TempDir| {
        let found = problems(&dir);
        assert!(
            (found.iter()).any(|line| line.starts_with("rating.supply_reversed: m.V")),
            "{name}: {found:?}"
        );
    };
    for feed in FEEDS {
        for volts in [3.0, 5.0, 12.0] {
            for (module, swapped) in [("dht22", ["GND", "VDD"]), ("hc-sr501", ["GND", "VCC"])] {
                let dir = switched(feed, volts, module, swapped, ["", ""]);
                reversed(format!("{module} swapped, {volts} V, {feed}"), dir);
            }
        }
        let coil = [
            r#", "l": { "type": "relay-srd-05vdc-sl-c" }"#,
            r#", ["HI", "l.coil_a"], ["LO", "l.coil_b"]"#,
        ];
        let dir = switched(feed, 5.0, "dht22", ["VDD", "GND"], coil);
        reversed(format!("a coil, {feed}"), dir);
    }
}

/// A MOSFET in a DHT22's supply that its own gate charge keeps on, or that only the dip shuts off,
/// carries a real reversal to the module. The supply turns round for 1 ms, or a relay's coil with
/// no diode pulls it under ground as the button opens.
#[test]
fn a_mosfet_its_gate_charge_keeps_on_hides_no_reversal() {
    let turns = |volts: f64| steps(volts, &[(3, -volts), (4, volts)]);
    let kick = "open\nstep 5ms\npress @k\nstep 30ms\nrelease @k\nstep 5ms\nexpect @s.neg < 1V\n";
    let button =
        r#", "k": { "type": "tactile-switch-6mm" }, "l": { "type": "relay-srd-05vdc-sl-c" }"#;
    let coil = r#"["s.pos", "k.a"], ["k.b", "l.coil_a"], ["l.coil_b", "s.neg"], ["l.coil_a", "q.drain"], ["l.coil_a", "g.b"], ["q.source", "m.VDD"], ["m.GND", "s.neg"]"#;
    for (name, supply, transistor, gate, wires, more, test) in [
        (
            "P-channel reverse protection",
            turns(5.0),
            "pmos-irf9540n-to220",
            "10k",
            r#"["s.pos", "q.drain"], ["q.source", "m.VDD"], ["g.b", "s.neg"], ["m.GND", "s.neg"]"#,
            "",
            None,
        ),
        (
            "N-channel in the ground wire",
            turns(5.0),
            "nmos-irlz44n-to220",
            "100k",
            r#"["s.neg", "q.source"], ["q.drain", "m.GND"], ["g.b", "s.pos"], ["m.VDD", "s.pos"]"#,
            "",
            None,
        ),
        (
            "only the dip shuts it off",
            turns(3.0),
            "nmos-irf520-to220",
            "10k",
            r#"["s.pos", "q.drain"], ["q.source", "m.VDD"], ["g.b", "s.pos"], ["m.GND", "s.neg"]"#,
            "",
            None,
        ),
        (
            "a relay's kick",
            steps(5.0, &[]),
            "nmos-irlz44n-to220",
            "10k",
            coil,
            button,
            Some(kick),
        ),
    ] {
        let dir = bench(
            &format!(
                r#""s": {{ "type": "./turns" }}, "q": {{ "type": "{transistor}" }}, "g": {{ "type": "resistor-axial", "resistance": "{gate}" }}, "m": {{ "type": "dht22" }}, "load": {{ "type": "resistor-axial", "resistance": "10k" }}{more}"#
            ),
            &format!(r#"{wires}, ["q.gate", "g.a"], ["m.VDD", "load.a"], ["m.GND", "load.b"]"#),
            "s.neg",
            &[("turns", &supply)],
        );
        if let Some(test) = test {
            fs::write(dir.path().join("tests/a.test"), test).unwrap();
        }
        let found = problems(&dir);
        assert!(
            (found.iter()).any(|line| line.starts_with("rating.supply_reversed: m.VDD")),
            "{name}: {found:?}"
        );
    }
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
    let lint = orbe(dir.path(), &["lint", "scene.jsonc"]);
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
            for command in ["lint", "facts", "sheet", "draw", "nets"] {
                let mut args = vec![command, "scene.jsonc"];
                if command == "draw" {
                    args.extend(["--out", "a.png"]);
                }
                let read = orbe(dir.path(), &args);
                assert_eq!(read.code, 0, "{command}: {}{}", read.stdout, read.stderr);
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
