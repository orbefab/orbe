//! Two circuits that share nothing each have their own ground, and one signal between two with no
//! ground wire is a problem.

use crate::live;

use std::fs;

use live::{orbe, project};
use serde_json::{Value, json};
use tempfile::TempDir;

/// Nanos `a` and `b`, each on its own USB cable, with `parts` and `wires`, and `test` as the test.
fn two(parts: &str, wires: &str, test: &str) -> TempDir {
    let dir = project(test);
    let scene = format!(
        r#"{{ "format": 4, "parts": {{
          "a": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }}, "usb_a": {{ "type": "usb-cable-mini-b" }},
          "b": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }}, "usb_b": {{ "type": "usb-cable-mini-b" }}{parts} }},
        "layout": {{ "a": {{ "at": [0, 0, 0] }}, "usb_a": {{ "mate": "a.usb" }}, "b": {{ "at": [80, 0, 0] }}, "usb_b": {{ "mate": "b.usb" }} }},
        "wires": [{wires}] }}"#
    );
    fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
    dir
}

const BATTERY: &str = r#", "bat": { "type": "battery-aa-4x" }"#;
const RELAY: &str = r#", "k": { "type": "relay-module-1ch" }, "bat": { "type": "battery-aa-4x" }, "m": { "type": "dc-motor-rf300fa" }"#;
const COIL: &str = r#"["a.D2", "k.IN"], ["a.5V", "k.VCC"], ["a.GND", "k.GND"]"#;

#[test]
fn two_boards_with_no_wire_between_them_run_each_on_its_own_ground() {
    let test = "open\nstep 20ms\nexpect @a.5V > 4.5V\nexpect @b.5V > 4.5V\nexpect @b.GND < 1mV\n";
    let dir = two("", "", test);
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("ground"), "{}", run.stdout);
    let check = orbe(dir.path(), &["check"]).stdout;
    assert!(check.contains(", grounds GND and b__GND\n"), "{check}");
    let nets = orbe(dir.path(), &["check", "--nets", "a.GND", "b.GND"]).stdout;
    let line = |name: &str| (nets.lines().find(|line| line.starts_with(name))).unwrap_or_default();
    assert!(line("GND: ").contains(" a.GND "), "{nets}");
    assert!(!line("GND: ").contains(" b."), "{nets}");
    assert!(line("b__GND: ").contains(" b.GND "), "{nets}");
    let sheet = orbe(dir.path(), &["sheet", "--only", "wiring"]).stdout;
    assert!(
        sheet.contains("  ground: a.GND, usb_a.GND\n  separate ground, which no wire joins to another: b.GND, usb_b.GND\n"),
        "{sheet}"
    );
}

/// The JSON says which ground each net and each supply reads against.
#[test]
fn json_says_which_ground_each_net_reads_against() {
    let dir = two("", "", "open\n");
    let data = |args: &[&str]| -> Value {
        let run = orbe(dir.path(), args);
        serde_json::from_str::<Value>(&run.stdout).unwrap()["data"].take()
    };
    let nets = data(&[
        "check", "--json", "--nets", "a.5V", "b.5V", "a.GND", "b.GND",
    ]);
    assert_eq!(nets["own_grounds"], json!(["b__GND"]));
    let mut told = Vec::new();
    for net in nets["nets"].as_array().unwrap() {
        let board = net["pins"][0].as_str().unwrap().split('.').next().unwrap();
        told.push((board, net["ground"].as_str().unwrap()));
    }
    told.sort_unstable();
    let want = [("a", "GND"), ("a", "GND"), ("b", "b__GND"), ("b", "b__GND")];
    assert_eq!(told, want);
    let power = &data(&["sheet", "--only", "power", "--json"])["power"];
    assert_eq!(power["own_grounds"], json!(["b__GND"]));
    for (supply, ground) in [("usb_a", "GND"), ("usb_b", "b__GND")] {
        let mut all = power["supplies"].as_array().unwrap().iter();
        let found = all.find(|row| row["refs"] == json!([supply])).unwrap();
        assert_eq!(found["feeds"][0]["ground"], ground, "{power}");
    }

    // One ground needs no word.
    let one = two("", r#"["a.GND", "b.GND"]"#, "open\n");
    for args in [
        ["check", "--nets", "--json"],
        ["sheet", "--only=power", "--json"],
    ] {
        let text = orbe(one.path(), &args).stdout;
        assert!(!text.contains("own_grounds"), "{text}");
    }
}

/// A battery and its load closed inside one part of the scene's own read against its minus side.
#[test]
fn a_circuit_inside_one_part_reads_against_its_own_ground() {
    let dir = two(
        r#", "gad": { "type": "./gad/part.jsonc" }"#,
        r#"["a.GND", "b.GND"]"#,
        "open\nstep 20ms\nexpect @gad.OUT > 5.9V\nexpect @gad.OUT < 6.1V\nexpect @gad.LOW < 1mV\n",
    );
    fs::create_dir(dir.path().join("gad")).unwrap();
    let part = r#"{ "format": 1,
      "parts": { "b": { "type": "battery-aa-4x" }, "r": { "type": "resistor-axial", "resistance": "300" } },
      "wires": [["b.pos", "r.a"], ["r.b", "b.neg"], ["OUT", "r.a"], ["LOW", "b.neg"]],
      "pins": { "OUT": [1], "LOW": [2] } }"#;
    fs::write(dir.path().join("gad/part.jsonc"), part).unwrap();
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
}

/// The motor's battery reads against its own minus side, and a pack stacked on another against the
/// lower one's.
#[test]
fn a_battery_behind_a_relay_reads_against_its_own_minus_side() {
    let one = r#"["bat.pos", "k.COM"], ["k.NO", "m.+"], ["m.-", "bat.neg"]"#;
    for (parts, wires, expects) in [
        (
            String::new(),
            one,
            "expect @bat.pos > 5.5V\nexpect @bat.neg < 1mV\n",
        ),
        (
            r#", "low": { "type": "battery-aa-4x" }"#.to_string(),
            r#"["bat.pos", "k.COM"], ["k.NO", "m.+"], ["m.-", "low.neg"], ["bat.neg", "low.pos"]"#,
            "expect @bat.pos > 11V\nexpect @low.neg < 1mV\n",
        ),
    ] {
        let test = format!("open\nstep 20ms\n{expects}");
        let wires = format!(r#"["a.GND", "b.GND"], {COIL}, {wires}"#);
        let dir = two(&format!("{RELAY}{parts}"), &wires, &test);
        let run = orbe(dir.path(), &["test"]);
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
        assert!(!run.stdout.contains("no DC path"), "{}", run.stdout);
    }
}

#[test]
fn one_signal_between_two_circuits_with_no_ground_wire_is_a_problem() {
    let servo = format!(r#"{BATTERY}, "s": {{ "type": "servo-sg90" }}"#);
    let power = r#"["bat.pos", "s.VCC"], ["bat.neg", "s.GND"], ["a.GND", "b.GND"]"#;
    let lamp =
        r#", "r": { "type": "resistor-axial", "resistance": "220" }, "l": { "type": "led-5mm" }"#;
    let resistor = r#", "r": { "type": "resistor-axial", "resistance": "1k" }"#;
    for (parts, wires, goes, join) in [
        (
            "",
            r#"["a.D13", "b.D2"]"#.to_string(),
            "`a.D13` goes to `b`",
            "b.GND",
        ),
        // A light on the same signal, on one board, joins nothing more.
        (
            lamp,
            r#"["a.D13", "b.D2"], ["a.D13", "r.a"], ["r.b", "l.anode"], ["l.cathode", "a.GND"]"#
                .to_string(),
            "`a.D13` goes to `b`",
            "b.GND",
        ),
        (
            resistor,
            r#"["a.D13", "r.a"], ["r.b", "b.D2"]"#.to_string(),
            "`a.D13` goes to `b`",
            "b.GND",
        ),
        (
            &servo,
            format!(r#"["a.D9", "s.SIGNAL"], {power}"#),
            "`a.D9` goes to `s`",
            "s.GND",
        ),
    ] {
        let dir = two(parts, &wires, "open\nstep 5ms\nexpect @a.GND < 1V\n");
        let run = orbe(dir.path(), &["test"]);
        let want = format!(
            "{goes}, which has its own power, and no wire joins their grounds, so the signal cannot arrive"
        );
        assert_ne!(run.code, 0, "{wires}: {}", run.stdout);
        assert!(run.stdout.contains(&want), "{wires}: {}", run.stdout);
        let hint = format!(r#"join their grounds, as ["a.GND", "{join}"]"#);
        let check = orbe(dir.path(), &["check"]).stdout;
        assert!(check.contains(&hint), "{wires}: {check}");
    }
}

/// With a third circuit in the scene, the hint names the two the signal is between, and the line it
/// gives settles the problem.
#[test]
fn the_hint_names_the_two_circuits_of_the_signal() {
    let third = r#", "c": { "type": "nano-board", "firmware": "build/button.ino.hex" }, "usb_c": { "type": "usb-cable-mini-b" }"#;
    let resistor = r#", "r": { "type": "resistor-axial", "resistance": "1k" }"#;
    let build = |parts: &str, wires: &str| {
        let dir = two(
            &format!("{third}{parts}"),
            wires,
            "open\nstep 5ms\nexpect @a.GND < 1V\n",
        );
        let path = dir.path().join("scene.jsonc");
        let scene = fs::read_to_string(&path).unwrap();
        let layout = r#""layout": { "c": { "at": [160, 0, 0] }, "usb_c": { "mate": "c.usb" },"#;
        fs::write(&path, scene.replacen(r#""layout": {"#, layout, 1)).unwrap();
        dir
    };
    for (parts, wires, says) in [
        (
            "",
            r#"["b.D13", "c.D2"]"#,
            "`b.D13` goes to `c`, which has its own power",
        ),
        (
            resistor,
            r#"["c.D13", "r.a"], ["r.b", "b.5V"]"#,
            "`c.D13` goes to a circuit that `usb_b` powers",
        ),
        (
            "",
            r#"["b.A4", "c.A4"], ["b.A5", "c.A5"]"#,
            "is wired to a circuit that `usb_c` powers",
        ),
    ] {
        let check = orbe(build(parts, wires).path(), &["check"]).stdout;
        assert!(check.contains(says), "{wires}: {check}");
        let hint = check
            .lines()
            .find(|line| line.contains("join their grounds"))
            .unwrap();
        assert!(!hint.contains("a.GND") && !hint.contains("usb_a"), "{hint}");
        let lines: Vec<&str> = (hint.split(" as ").skip(1))
            .map(|rest| &rest[..=rest.find(']').unwrap()])
            .collect();
        assert_eq!(lines.len(), 2, "{hint}");
        for part in ["usb_b.GND", "usb_c.GND", "contact"] {
            assert!(lines[1].contains(part), "{hint}");
        }
        for line in lines {
            let dir = build(parts, &format!("{wires}, {line}"));
            let check = orbe(dir.path(), &["check"]).stdout;
            assert!(!check.contains("join their grounds"), "{line}: {check}");
            assert_eq!(orbe(dir.path(), &["test"]).code, 0, "{line}");
        }
    }
}

/// Each of these works on a bench, or the wiring alone does not prove that it cannot.
#[test]
fn a_build_that_may_work_gets_no_lone_signal_problem() {
    let relay = r#"["bat.pos", "k.COM"], ["k.NO", "m.+"], ["m.-", "bat.neg"], ["a.GND", "b.GND"]"#;
    let light = r#", "bat": { "type": "battery-aa-4x" }, "r1": { "type": "resistor-axial", "resistance": "220" }, "led": { "type": "led-5mm" }, "r2": { "type": "resistor-axial", "resistance": "10k" }, "ldr": { "type": "ldr-5mm" }"#;
    let bleed = r#", "r": { "type": "resistor-axial", "resistance": "10M" }"#;
    for (parts, wires) in [
        ("", r#"["a.D13", "b.D2"], ["a.GND", "b.GND"]"#.to_string()),
        // The shared supply brings the current back.
        ("", r#"["a.D13", "b.D2"], ["a.5V", "b.5V"]"#.to_string()),
        ("", r#"["a.A4", "b.A4"], ["a.A5", "b.A5"]"#.to_string()),
        (
            bleed,
            r#"["a.D13", "b.D2"], ["a.GND", "r.a"], ["r.b", "b.GND"]"#.to_string(),
        ),
        (RELAY, format!("{COIL}, {relay}")),
        // A light and a light sensor, an optocoupler made of parts.
        (
            light,
            r#"["a.GND", "b.GND"], ["a.D9", "r1.a"], ["r1.b", "led.anode"], ["led.cathode", "a.GND"], ["bat.pos", "r2.a"], ["r2.b", "ldr.a"], ["ldr.b", "bat.neg"]"#
                .to_string(),
        ),
        // A battery with one lead in use.
        (BATTERY, r#"["a.GND", "b.GND"], ["bat.neg", "a.GND"]"#.to_string()),
        (BATTERY, r#"["a.GND", "b.GND"], ["bat.pos", "a.A0"]"#.to_string()),
    ] {
        let dir = two(parts, &wires, "open\nstep 1ms\nexpect @a.GND < 1V\n");
        let check = orbe(dir.path(), &["check"]);
        assert_eq!(check.code, 0, "{wires}: {}{}", check.stdout, check.stderr);
        assert!(!check.stdout.contains("cannot arrive"), "{wires}: {}", check.stdout);
    }
}

/// Two cables in one computer join the grounds, which orbe cannot see, so the hint gives the line
/// that says it. With it there is one ground, and `b` reads what `a` sends.
#[test]
fn two_cables_in_one_computer_carry_a_lone_signal() {
    let signal = r#"["a.D13", "b.D2"]"#;
    let joined = r#"["usb_a.GND", "usb_b.GND", { "kind": "contact" }]"#;
    let check = orbe(two("", signal, "open\n").path(), &["check"]).stdout;
    let hint = format!(
        r#"hint: join their grounds, as ["a.GND", "b.GND"], or, if both USB cables are in one computer, join the cables, as {joined}"#
    );
    assert!(check.contains(&hint), "{check}");

    // Each board copies its D2 to its D13.
    let parts = r#", "btn": { "type": "tactile-switch-6mm" }, "r": { "type": "resistor-axial", "resistance": "10k" }"#;
    let button = r#"["a.5V", "btn.a"], ["btn.b", "a.D2"], ["a.D2", "r.a"], ["r.b", "a.GND"]"#;
    let test = "open\nstep 100ms\nexpect @b.D13 < 1V\npress @btn\nstep 100ms\nexpect @b.D13 > 4V\n";
    let dir = two(parts, &format!("{signal}, {button}, {joined}"), test);
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let check = orbe(dir.path(), &["check"]).stdout;
    assert!(check.contains(", ground GND\n"), "{check}");
    assert!(!check.contains("scene.unconnected"), "{check}");
}
