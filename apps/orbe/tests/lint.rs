//! The warnings `orbe check` prints on a scene that reads, which never fail it.

use crate::common;
#[cfg(target_os = "linux")]
use crate::harness;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn orbe(dir: &Path, args: &[&str]) -> Run {
    let output = Command::new(env!("CARGO_BIN_EXE_orbe"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    let run = Run {
        code: output.status.code().unwrap(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    };
    if args[0] == "check" {
        for line in run.stdout.lines().chain(run.stderr.lines()) {
            assert_eq!(engine_name(line), None, "an engine name in\n{line}");
        }
    }
    run
}

/// The first name in a warning or error line that is the engine's and not the scene's, such as
/// `nano__5V` for `nano.5V`. A net's own name has the `__` and prints after `#net.`, as in
/// `orbe check --nets`.
fn engine_name(line: &str) -> Option<&str> {
    if !line.contains("warning[") && !line.contains("error[") {
        return None;
    }
    line.split(|c: char| !(c.is_ascii_alphanumeric() || "_.#".contains(c)))
        .find(|word| !word.starts_with("#net.") && word.trim_matches('_').contains("__"))
}

fn json(run: &Run) -> Value {
    serde_json::from_str(&run.stdout).unwrap()
}

/// Each warning line's line number and code, as `orbe check` prints them.
fn warned(stdout: &str) -> Vec<(usize, String)> {
    stdout
        .lines()
        .filter_map(|l| {
            let (place, rest) = l.split_once(": warning[")?;
            let line = place.split(':').nth(1)?.parse().ok()?;
            Some((line, rest.split(']').next()?.to_string()))
        })
        .collect()
}

/// The 1-based line of the scene that holds `text`.
fn line_of(scene: &str, text: &str) -> usize {
    scene
        .lines()
        .position(|l| l.contains(text))
        .unwrap_or_else(|| panic!("the scene has no `{text}`"))
        + 1
}

/// A project with every catalog part and the button firmware, and `scene` as its scene.
fn project(scene: &str) -> tempfile::TempDir {
    let dir = common::project("nano-button");
    fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
    dir
}

fn lines_warned(run: &Run, code: &str) -> Vec<usize> {
    warned(&run.stdout)
        .into_iter()
        .filter(|(_, c)| c == code)
        .map(|(line, _)| line)
        .collect()
}

fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.insert(path.clone(), fs::read(&path).unwrap());
        }
    }
    found
}

#[test]
fn lint_warns_on_the_nano_block_exits_zero_and_writes_nothing() {
    let repo = common::repo();
    let block = repo.join("blocks/nano-button-led");
    let before = files(&block);
    let run = orbe(&repo, &["check", "blocks/nano-button-led/scene.jsonc"]);
    assert_eq!(files(&block), before, "lint wrote nothing");
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("warning["), "{}", run.stdout);

    let envelope = json(&orbe(
        &repo,
        &["check", "blocks/nano-button-led/scene.jsonc", "--json"],
    ));
    assert_eq!(envelope["ok"], true);
    let found = envelope["data"]["diagnostics"].as_array().unwrap();
    assert!(found.is_empty(), "{found:?}");
}

/// Each Block names its ground and leaves AREF open, so lint is quiet. The breadboard's empty
/// holes warn of nothing.
#[test]
fn lint_on_the_uno_block_warns_only_as_the_nano_block_does() {
    let repo = common::repo();
    for block in common::block_ids() {
        let run = orbe(&repo, &["check", &format!("blocks/{block}/scene.jsonc")]);
        assert_eq!(run.code, 0, "{block}: {}{}", run.stdout, run.stderr);
        assert!(!run.stdout.contains("warning["), "{block}: {}", run.stdout);
    }
}

/// A pin a part lists in `open` is left out of `net.floating` when no scene wire reaches it.
/// A wire from A6 to an open pin still warns, and so does a wire from A6 to a hole, and a wire
/// that joins A6 and A7.
#[test]
fn a_board_net_with_no_scene_wire_is_quiet_and_a_wire_to_it_still_warns() {
    let nano = r#""type": "nano-board", "firmware": "build/button.ino.hex""#;
    let bare = project(&format!(
        "{{ \"format\": 1, \"parts\": {{ \"nano\": {{ {nano} }} }}, \"nets\": {{ \"GND\": \"nano.GND\" }} }}\n"
    ));
    let run = orbe(bare.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("net.floating"), "{}", run.stdout);

    let uno = project(
        "{ \"format\": 1, \"parts\": { \"uno\": { \"type\": \"uno-board\", \"firmware\": \"build/button.ino.hex\" } }, \"nets\": { \"GND\": \"uno.GND\" } }\n",
    );
    let run = orbe(uno.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("net.floating"), "{}", run.stdout);

    let wired = project(&format!(
        "{{ \"format\": 1, \"parts\": {{ \"nano\": {{ {nano} }}, \"r\": {{ \"type\": \"resistor-axial\", \"resistance\": \"10k\" }} }}, \"nets\": {{ \"GND\": \"nano.GND\" }}, \"wires\": [[\"nano.A6\", \"r.a\"]] }}\n"
    ));
    let run = orbe(wired.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("warning[net.floating]: #net.nano__A6 has no DC path to ground"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("warning[net.floating]: #net.r__b has no DC path to ground"),
        "{}",
        run.stdout
    );
    // A test fails on a floating net, so the count holds it.
    assert!(
        run.stdout.contains("\n3 build problems; "),
        "{}",
        run.stdout
    );

    let holed = project(&format!(
        "{{ \"format\": 1, \"parts\": {{ \"bb\": {{ \"type\": \"breadboard-400\" }}, \"nano\": {{ {nano} }} }}, \"nets\": {{ \"GND\": \"nano.GND\" }}, \"layout\": {{ \"bb\": {{ \"at\": [0, 0, 0] }} }}, \"wires\": [[\"nano.A6\", \"bb.a1\"]] }}\n"
    ));
    let run = orbe(holed.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("warning[net.floating]: #net.nano__A6 has no DC path to ground"),
        "{}",
        run.stdout
    );

    let shared = project(
        "{ \"format\": 1, \"parts\": { \"nano\": { \"type\": \"nano-board\", \"firmware\": \"build/button.ino.hex\" }, \"uno\": { \"type\": \"uno-board\", \"firmware\": \"build/button.ino.hex\" } }, \"nets\": { \"GND\": \"nano.GND\" }, \"wires\": [[\"nano.GND\", \"uno.GND\"], [\"nano.A6\", \"nano.A7\"]] }\n",
    );
    let run = orbe(shared.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("warning[net.floating]: #net.nano__A6"),
        "{}",
        run.stdout
    );

    let apart = project(
        "{ \"format\": 1, \"parts\": { \"nano\": { \"type\": \"nano-board\", \"firmware\": \"build/button.ino.hex\" }, \"uno\": { \"type\": \"uno-board\", \"firmware\": \"build/button.ino.hex\" } }, \"nets\": { \"GND\": \"nano.GND\" }, \"wires\": [[\"nano.GND\", \"uno.GND\"]] }\n",
    );
    let run = orbe(apart.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("net.floating"), "{}", run.stdout);
}

/// Relay contacts left unwired are quiet on both the module and the bare relay, while wiring a
/// contact to a floating load still warns `net.floating`.
#[test]
fn unwired_relay_contacts_are_quiet_and_a_floating_load_still_warns() {
    let nano = r#""type": "nano-board", "firmware": "build/button.ino.hex""#;
    let module = project(&format!(
        "{{ \"format\": 1, \"parts\": {{ \"nano\": {{ {nano} }}, \"relay\": {{ \"type\": \"relay-module-1ch\" }} }}, \"wires\": [[\"nano.D2\", \"relay.IN\"], [\"nano.5V\", \"relay.VCC\"], [\"nano.GND\", \"relay.GND\"]] }}\n"
    ));
    let run = orbe(module.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("net.floating"), "{}", run.stdout);

    let bare = project(&format!(
        "{{ \"format\": 1, \"parts\": {{ \"nano\": {{ {nano} }}, \"k\": {{ \"type\": \"relay-srd-05vdc-sl-c\" }} }}, \"wires\": [[\"nano.5V\", \"k.coil_a\"], [\"nano.GND\", \"k.coil_b\"]] }}\n"
    ));
    let run = orbe(bare.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("net.floating"), "{}", run.stdout);

    let floating_load = project(&format!(
        "{{ \"format\": 1, \"parts\": {{ \"nano\": {{ {nano} }}, \"relay\": {{ \"type\": \"relay-module-1ch\" }}, \"r\": {{ \"type\": \"resistor-axial\", \"resistance\": \"1k\" }} }}, \"wires\": [[\"nano.D2\", \"relay.IN\"], [\"nano.5V\", \"relay.VCC\"], [\"nano.GND\", \"relay.GND\"], [\"relay.COM\", \"r.a\"]] }}\n"
    ));
    let run = orbe(floating_load.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("warning[net.floating]: #net.relay__COM has no DC path to ground"),
        "{}",
        run.stdout
    );
}

/// A battery and the load a relay switches share no ground with the board, and work. A battery
/// with one lead loose, and a servo on its own battery with its signal on the board, do not.
#[test]
fn a_circuit_on_its_own_battery_is_quiet_until_it_shares_a_signal() {
    let nano = r#""nano": { "type": "nano-board", "firmware": "build/button.ino.hex" }, "bat": { "type": "battery-aa-4x" }"#;
    let relay = r#""k": { "type": "relay-module-1ch" }, "r": { "type": "resistor-axial", "resistance": "220" }"#;
    let coil = r#"["nano.D2", "k.IN"], ["nano.5V", "k.VCC"], ["nano.GND", "k.GND"], ["bat.pos", "k.COM"], ["k.NO", "r.a"]"#;
    let servo = r#""s": { "type": "servo-sg90" }"#;
    let power = r#"["nano.D9", "s.SIGNAL"], ["bat.pos", "s.VCC"], ["bat.neg", "s.GND"]"#;
    for (parts, wires, floats) in [
        (relay, format!(r#"{coil}, ["r.b", "bat.neg"]"#), false),
        (relay, coil.to_string(), true),
        (servo, power.to_string(), true),
        (servo, format!(r#"{power}, ["bat.neg", "nano.GND"]"#), false),
    ] {
        let dir = project(&format!(
            r#"{{ "format": 1, "parts": {{ {nano}, {parts} }}, "nets": {{ "GND": "nano.GND" }}, "wires": [{wires}] }}"#
        ));
        let run = orbe(dir.path(), &["check", "scene.jsonc"]);
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
        assert_eq!(
            run.stdout.contains("warning[net.floating]"),
            floats,
            "{wires}: {}",
            run.stdout
        );
    }
}

/// The ground net is named `GND` when `nets` leaves that name free. A scene net that already
/// has `GND` keeps the flattened name. AREF stays quiet either way.
#[test]
fn the_ground_net_is_gnd_unless_a_scene_net_has_that_name() {
    let nano = r#""type": "nano-board", "firmware": "build/button.ino.hex""#;
    let plain = project(&format!(
        "{{ \"format\": 1, \"parts\": {{ \"nano\": {{ {nano} }} }} }}\n"
    ));
    let run = orbe(plain.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains(", ground GND\n"), "{}", run.stdout);
    let run = orbe(plain.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("net.floating"), "{}", run.stdout);

    let taken = project(&format!(
        "{{ \"format\": 1, \"parts\": {{ \"nano\": {{ {nano} }} }}, \"nets\": {{ \"GND\": \"nano.D13\" }} }}\n"
    ));
    let run = orbe(taken.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains(", ground nano__GND\n"),
        "{}",
        run.stdout
    );

    let named = project(&format!(
        "{{ \"format\": 1, \"parts\": {{ \"nano\": {{ {nano} }} }}, \"nets\": {{ \"VGND\": \"nano.GND\" }} }}\n"
    ));
    let run = orbe(named.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains(", ground VGND\n"), "{}", run.stdout);
}

/// A ground pin that is a hole or a lead does not lend the net its leaf name. `bb.a5`, `r1.b`
/// and `bb.X1` all leave the net `GND` while that name is free.
#[test]
fn a_ground_pointed_at_a_hole_or_a_lead_is_named_gnd() {
    let nano = r#""type": "nano-board", "firmware": "build/button.ino.hex""#;
    let scenes = [
        format!(
            r#"{{ "format": 1, "parts": {{ "bb": {{ "type": "breadboard-400" }}, "nano": {{ {nano} }} }}, "wires": [["nano.GND", "bb.a5"]], "ground": "bb.a5" }}"#
        ),
        format!(
            r#"{{ "format": 1, "parts": {{ "nano": {{ {nano} }}, "r1": {{ "type": "resistor-axial", "resistance": "10k" }} }}, "wires": [["nano.GND", "r1.b"]], "ground": "r1.b" }}"#
        ),
        format!(
            r#"{{ "format": 1, "parts": {{ "bb": {{ "type": "breadboard-400" }}, "nano": {{ {nano} }} }}, "wires": [["nano.GND", "bb.X1"]], "ground": "bb.X1" }}"#
        ),
    ];
    for scene in scenes {
        let dir = project(&scene);
        let run = orbe(dir.path(), &["check", "scene.jsonc"]);
        assert_eq!(run.code, 0, "{}{}\n{scene}", run.stdout, run.stderr);
        assert!(
            run.stdout.contains(", ground GND\n"),
            "{scene}\n{}",
            run.stdout
        );
    }
}

/// A part whose `at` puts a leg in a breadboard hole, with no `on`, warns that the leg joins nothing.
/// One off the board, one above the holes, one seated, and one over a board that has no `at`
/// stay quiet.
#[test]
fn a_part_drawn_over_a_hole_warns_until_it_is_seated() {
    let nano = r#""type": "nano-board", "firmware": "build/button.ino.hex""#;
    let resistor = r#""type": "resistor-axial", "resistance": "10k""#;
    let scene = format!(
        r#"{{ "format": 1, "parts": {{ "bb": {{ "type": "breadboard-400" }}, "nano": {{ {nano} }}, "r1": {{ {resistor} }}, "r_far": {{ {resistor} }}, "r_high": {{ {resistor} }}, "r_on": {{ {resistor} }} }}, "nets": {{ "GND": "nano.GND" }}, "layout": {{ "bb": {{ "at": [0, 0, 0] }}, "nano": {{ "at": [200, 0, 0] }}, "r1": {{ "at": [-31.75, -13.97, 8.5] }}, "r_far": {{ "at": [200, 0, 8.5] }}, "r_high": {{ "at": [-31.75, -13.97, 100] }}, "r_on": {{ "on": {{ "a": "bb.a10" }} }} }} }}"#
    );
    let dir = project(&scene);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains(
            "warning[scene.unplaced]: `r1.a` is drawn in `bb.a1` and joins nothing there"
        ),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("hint: seat it with \"on\", as \"r1\": { \"on\": { \"a\": \"bb.a1\" } }"),
        "{}",
        run.stdout
    );
    let drawn: Vec<_> = run
        .stdout
        .lines()
        .filter(|line| line.contains("is drawn in"))
        .collect();
    assert_eq!(drawn.len(), 1, "{}", run.stdout);
    assert!(
        drawn[0].ends_with(
            "warning[scene.unplaced]: `r1.a` is drawn in `bb.a1` and joins nothing there"
        ),
        "{}",
        run.stdout
    );
    let envelope = json(&orbe(dir.path(), &["check", "scene.jsonc", "--json"]));
    let codes: Vec<&str> = envelope["data"]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["message"].as_str().unwrap().contains("drawn in"))
        .map(|d| d["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["scene.unplaced"]);

    let loose = project(&format!(
        r#"{{ "format": 1, "parts": {{ "bb": {{ "type": "breadboard-400" }}, "nano": {{ {nano} }}, "r1": {{ {resistor} }} }}, "nets": {{ "GND": "nano.GND" }}, "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "r1": {{ "at": [-31.75, -13.97, 8.5] }} }} }}"#
    ));
    let run = orbe(loose.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("drawn in"), "{}", run.stdout);
}

/// A non-zero `rotate` is part of the hint. Without it, seating `a` on `a5` puts `b` in `a9`.
#[test]
fn an_unseated_leg_hint_keeps_a_nonzero_rotate() {
    let nano = r#""type": "nano-board", "firmware": "build/button.ino.hex""#;
    let resistor = r#""type": "resistor-axial", "resistance": "10k""#;
    let scene = format!(
        r#"{{ "format": 1, "parts": {{ "bb": {{ "type": "breadboard-400" }}, "nano": {{ {nano} }}, "r1": {{ {resistor} }} }}, "nets": {{ "GND": "nano.GND" }}, "layout": {{ "bb": {{ "at": [0, 0, 0] }}, "nano": {{ "at": [200, 0, 0] }}, "r1": {{ "at": [-31.75, -13.97, 8.5], "rotate": [0, 0, 180] }} }} }}"#
    );
    let dir = project(&scene);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let hint = "hint: seat it with \"on\", as \"r1\": { \"on\": { \"a\": \"bb.a5\" }, \"rotate\": [0, 0, 180] }";
    assert!(run.stdout.contains(hint), "{}", run.stdout);

    let seated = format!(
        r#"{{ "format": 1, "parts": {{ "bb": {{ "type": "breadboard-400" }}, "nano": {{ {nano} }}, "r1": {{ {resistor} }} }}, "nets": {{ "GND": "nano.GND" }}, "layout": {{ "bb": {{ "at": [0, 0, 0] }}, "nano": {{ "at": [200, 0, 0] }}, "r1": {{ "on": {{ "a": "bb.a5" }}, "rotate": [0, 0, 180] }} }} }}"#
    );
    let dir = project(&seated);
    let run = orbe(dir.path(), &["check", "--nets", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let row = |pin: &str| {
        run.stdout
            .lines()
            .find(|line| line.split_whitespace().any(|word| word == pin))
            .unwrap_or_else(|| panic!("no net holds {pin}\n{}", run.stdout))
    };
    assert!(row("r1.a").contains("bb.a5"), "{}", run.stdout);
    assert!(row("r1.b").contains("bb.a1"), "{}", run.stdout);
    assert!(!row("r1.b").contains("bb.a9"), "{}", run.stdout);

    let flat = format!(
        r#"{{ "format": 1, "parts": {{ "bb": {{ "type": "breadboard-400" }}, "nano": {{ {nano} }}, "r1": {{ {resistor} }} }}, "nets": {{ "GND": "nano.GND" }}, "layout": {{ "bb": {{ "at": [0, 0, 0] }}, "nano": {{ "at": [200, 0, 0] }}, "r1": {{ "at": [-31.75, -13.97, 8.5], "rotate": [0, 0, 0] }} }} }}"#
    );
    let dir = project(&flat);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("hint: seat it with \"on\", as \"r1\": { \"on\": { \"a\": \"bb.a1\" } }"),
        "{}",
        run.stdout
    );
    assert!(!run.stdout.contains("rotate"), "{}", run.stdout);
}

/// A leg already on the hole's net is not unseated. The part's other leg, lined up with
/// another hole, still is. Both legs on their holes' nets stay quiet.
#[test]
fn a_leg_already_on_the_holes_net_is_not_an_unseated_leg() {
    let nano = r#""type": "nano-board", "firmware": "build/button.ino.hex""#;
    let resistor = r#""type": "resistor-axial", "resistance": "10k""#;
    let scene = format!(
        r#"{{ "format": 1, "parts": {{ "bb": {{ "type": "breadboard-400" }}, "nano": {{ {nano} }}, "r1": {{ {resistor} }} }}, "nets": {{ "GND": "nano.GND" }}, "wires": [["r1.a", "bb.a1", {{ "kind": "contact" }}]], "layout": {{ "bb": {{ "at": [0, 0, 0] }}, "nano": {{ "at": [200, 0, 0] }}, "r1": {{ "at": [-31.75, -13.97, 8.5] }} }} }}"#
    );
    let dir = project(&scene);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains(
            "warning[scene.unplaced]: `r1.b` is drawn in `bb.a5` and joins nothing there"
        ),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains(
            "hint: join it with a contact wire, as [\"r1.b\", \"bb.a5\", { \"kind\": \"contact\" }]"
        ),
        "{}",
        run.stdout
    );
    assert!(!run.stdout.contains("\"on\""), "{}", run.stdout);

    let joined = format!(
        r#"{{ "format": 1, "parts": {{ "bb": {{ "type": "breadboard-400" }}, "nano": {{ {nano} }}, "r1": {{ {resistor} }} }}, "nets": {{ "GND": "nano.GND" }}, "wires": [["r1.a", "bb.a1", {{ "kind": "contact" }}], ["r1.b", "bb.a5", {{ "kind": "contact" }}]], "layout": {{ "bb": {{ "at": [0, 0, 0] }}, "nano": {{ "at": [200, 0, 0] }}, "r1": {{ "at": [-31.75, -13.97, 8.5] }} }} }}"#
    );
    let dir = project(&joined);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);

    let seated = format!(
        r#"{{ "format": 1, "parts": {{ "bb": {{ "type": "breadboard-400" }}, "nano": {{ {nano} }}, "r1": {{ {resistor} }} }}, "nets": {{ "GND": "nano.GND" }}, "wires": [["r1.a", "bb.a1", {{ "kind": "contact" }}]], "layout": {{ "bb": {{ "at": [0, 0, 0] }}, "nano": {{ "at": [200, 0, 0] }}, "r1": {{ "on": {{ "b": "bb.a5" }} }} }} }}"#
    );
    let dir = project(&seated);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_ne!(
        run.code, 0,
        "seating b into a5 also claims a1\n{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("scene.layout") && run.stdout.contains("bb.a1"),
        "{}",
        run.stdout
    );

    let both = format!(
        r#"{{ "format": 1, "parts": {{ "bb": {{ "type": "breadboard-400" }}, "nano": {{ {nano} }}, "r1": {{ {resistor} }} }}, "nets": {{ "GND": "nano.GND" }}, "wires": [["r1.a", "bb.a1", {{ "kind": "contact" }}], ["r1.b", "bb.a5", {{ "kind": "contact" }}]], "layout": {{ "bb": {{ "at": [0, 0, 0] }}, "nano": {{ "at": [200, 0, 0] }}, "r1": {{ "at": [-31.75, -13.97, 8.5] }} }} }}"#
    );
    let dir = project(&both);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        !run.stdout.contains("joins nothing there"),
        "{}",
        run.stdout
    );
    assert!(!run.stdout.contains("drawn in"), "{}", run.stdout);

    let elsewhere = format!(
        r#"{{ "format": 1, "parts": {{ "bb": {{ "type": "breadboard-400" }}, "nano": {{ {nano} }}, "r1": {{ {resistor} }} }}, "nets": {{ "GND": "nano.GND" }}, "wires": [["r1.a", "bb.a30", {{ "kind": "contact" }}]], "layout": {{ "bb": {{ "at": [0, 0, 0] }}, "nano": {{ "at": [200, 0, 0] }}, "r1": {{ "at": [-31.75, -13.97, 8.5] }} }} }}"#
    );
    let dir = project(&elsewhere);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("`r1.a` is drawn in `bb.a1` and joins nothing there"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("hint: seat it with \"on\", as \"r1\": { \"on\": { \"a\": \"bb.a1\" } }"),
        "{}",
        run.stdout
    );
}

/// The contact wire in the first hint for a leg drawn in a hole it does not join.
fn drawn_contact(stdout: &str) -> Option<String> {
    let mut want = false;
    for line in stdout.lines() {
        if want {
            let hint = line.trim().strip_prefix("hint:").unwrap().trim();
            let wire = hint
                .strip_prefix("join it with a contact wire, as ")
                .unwrap_or_else(|| {
                    panic!("a drawn leg's hint seats a held hole: {hint}\n{stdout}")
                });
            return Some(wire.to_string());
        }
        want = line.contains("joins nothing there");
    }
    None
}

/// A hole a jumper or another part already holds is not where the hint seats the leg. The hint
/// is a contact wire to a free hole in that strip, and each hint in turn leaves a scene that
/// `check` accepts.
#[test]
fn a_held_hole_hints_a_free_hole_and_following_the_hints_checks() {
    let nano = serde_json::json!({
        "type": "nano-board",
        "firmware": "build/button.ino.hex"
    });
    let resistor = serde_json::json!({ "type": "resistor-axial", "resistance": "10k" });
    let drawn = serde_json::json!({ "at": [-31.75, -13.97, 8.5] });
    let mut base = serde_json::json!({
        "format": 1,
        "parts": {
            "bb": { "type": "breadboard-400" },
            "nano": nano,
            "r1": resistor.clone()
        },
        "nets": { "GND": "nano.GND" },
        "layout": {
            "bb": { "at": [0, 0, 0] },
            "nano": { "at": [200, 0, 0] },
            "r1": drawn
        }
    });
    let contact =
        |leg: &str, hole: &str| format!("[\"{leg}\", \"{hole}\", {{ \"kind\": \"contact\" }}]");
    let jumper_a5 = serde_json::json!(["bb.a5", "nano.D2"]);
    let jumper_a1 = serde_json::json!(["bb.a1", "nano.D2"]);
    let seated = base.clone();
    base["wires"] = serde_json::json!([["r1.a", "bb.a1", { "kind": "contact" }], jumper_a5]);
    let held_by_jumper_at_the_other_leg = base.clone();
    base["wires"] = serde_json::json!([jumper_a1]);
    let held_by_a_jumper = base;
    let mut held_by_a_leg = seated;
    held_by_a_leg["parts"]["r2"] = resistor;
    held_by_a_leg["layout"]["r2"] = serde_json::json!({ "on": { "a": "bb.a1" } });
    let cases = [
        (
            held_by_jumper_at_the_other_leg,
            "`r1.b` is drawn in `bb.a5` and joins nothing there",
            contact("r1.b", "bb.b5"),
            vec![contact("r1.b", "bb.b5")],
        ),
        (
            held_by_a_jumper,
            "`r1.a` is drawn in `bb.a1` and joins nothing there",
            contact("r1.a", "bb.b1"),
            vec![contact("r1.a", "bb.b1"), contact("r1.b", "bb.a5")],
        ),
        (
            held_by_a_leg,
            "`r1.a` is drawn in `bb.a1` and joins nothing there",
            contact("r1.a", "bb.b1"),
            vec![contact("r1.a", "bb.b1"), contact("r1.b", "bb.b5")],
        ),
    ];
    for (mut scene, warning, hint, wires) in cases {
        let dir = project(&serde_json::to_string(&scene).unwrap());
        let run = orbe(dir.path(), &["check", "scene.jsonc"]);
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
        assert!(
            run.stdout
                .contains(&format!("warning[scene.unplaced]: {warning}")),
            "{}",
            run.stdout
        );
        assert!(
            run.stdout
                .contains(&format!("hint: join it with a contact wire, as {hint}")),
            "{}",
            run.stdout
        );
        let mut applied = Vec::new();
        for _ in 0..8 {
            let run = orbe(dir.path(), &["check", "scene.jsonc"]);
            assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
            let Some(wire) = drawn_contact(&run.stdout) else {
                break;
            };
            applied.push(wire.clone());
            let wires = scene
                .as_object_mut()
                .unwrap()
                .entry("wires")
                .or_insert_with(|| serde_json::json!([]));
            wires
                .as_array_mut()
                .unwrap()
                .push(serde_json::from_str(&wire).unwrap());
            fs::write(
                dir.path().join("scene.jsonc"),
                serde_json::to_string(&scene).unwrap(),
            )
            .unwrap();
        }
        assert_eq!(applied, wires, "{}", warning);
        let run = orbe(dir.path(), &["check", "scene.jsonc"]);
        assert!(
            !run.stdout.contains("joins nothing there"),
            "{}",
            run.stdout
        );
        let run = orbe(dir.path(), &["check", "scene.jsonc"]);
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    }
}

/// A part whose legs are further below the holes than the board is thick is not drawn in them.
#[test]
fn a_part_below_the_board_is_not_an_unseated_leg() {
    let nano = r#""type": "nano-board", "firmware": "build/button.ino.hex""#;
    let scene = format!(
        r#"{{ "format": 1, "parts": {{ "bb": {{ "type": "breadboard-400" }}, "nano": {{ {nano} }}, "r1": {{ "type": "resistor-axial", "resistance": "10k" }} }}, "nets": {{ "GND": "nano.GND" }}, "layout": {{ "bb": {{ "at": [0, 0, 0] }}, "nano": {{ "at": [200, 0, 0] }}, "r1": {{ "at": [-31.75, -13.97, -30] }} }} }}"#
    );
    let dir = project(&scene);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("drawn in"), "{}", run.stdout);
    assert!(
        !run.stdout.contains("joins nothing there"),
        "{}",
        run.stdout
    );
}

/// A hole that only seats an open pin, with nothing else in its strip, does not reach the net.
/// Another part in that strip does.
#[test]
fn a_hole_that_only_seats_an_open_pin_is_quiet_and_another_part_in_the_strip_warns() {
    let nano = r#""type": "nano-board", "firmware": "build/button.ino.hex""#;
    let seated = project(&format!(
        "{{ \"format\": 4, \"parts\": {{ \"bb\": {{ \"type\": \"breadboard-400\" }}, \"nano\": {{ {nano} }}, \"usb\": {{ \"type\": \"usb-cable-mini-b\" }} }}, \"nets\": {{ \"GND\": \"nano.GND\" }}, \"layout\": {{ \"bb\": {{ \"at\": [0, 0, 0] }}, \"nano\": {{ \"on\": {{ \"D13\": \"bb.d1\" }} }}, \"usb\": {{ \"mate\": \"nano.usb\" }} }} }}\n"
    ));
    let run = orbe(seated.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("warning["), "{}", run.stdout);

    let shared = project(&format!(
        "{{ \"format\": 4, \"parts\": {{ \"bb\": {{ \"type\": \"breadboard-400\" }}, \"nano\": {{ {nano} }}, \"usb\": {{ \"type\": \"usb-cable-mini-b\" }}, \"r\": {{ \"type\": \"resistor-axial\", \"resistance\": \"10k\" }} }}, \"nets\": {{ \"GND\": \"nano.GND\" }}, \"layout\": {{ \"bb\": {{ \"at\": [0, 0, 0] }}, \"nano\": {{ \"on\": {{ \"D13\": \"bb.d1\" }} }}, \"usb\": {{ \"mate\": \"nano.usb\" }}, \"r\": {{ \"on\": {{ \"a\": \"bb.b10\" }}, \"rotate\": [0, 0, -90] }} }} }}\n"
    ));
    let run = orbe(shared.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("warning[net.floating]: #net.nano__A6 has no DC path to ground"),
        "{}",
        run.stdout
    );
}

/// A homemade board that holds a USB source and an ATmega, and leaves `AVCC` open, still warns.
/// Listing `SPARE` in `open` quiets SPARE only.
#[test]
fn an_open_avcc_inside_a_board_warns_and_a_listed_pin_does_not() {
    let dir = project(
        "{ \"format\": 1, \"parts\": { \"board\": { \"type\": \"./home.jsonc\", \"firmware\": \"build/button.ino.hex\" } }, \"nets\": { \"GND\": \"board.GND\" } }\n",
    );
    fs::write(dir.path().join("home.jsonc"), home_part(false)).unwrap();
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("warning[net.floating]:") && run.stdout.contains("AVCC"),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("SPARE"), "{}", run.stdout);

    fs::write(dir.path().join("home.jsonc"), home_part(true)).unwrap();
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("warning[net.floating]:") && run.stdout.contains("AVCC"),
        "{}",
        run.stdout
    );
    assert!(
        !run.stdout.contains("SPARE"),
        "SPARE is listed in open: {}",
        run.stdout
    );
}

fn home_part(open_spare: bool) -> String {
    let open = if open_spare {
        "\n  \"open\": [\"SPARE\"],"
    } else {
        ""
    };
    format!(
        r#"{{
  "format": 1,
  "params": {{ "firmware": {{}} }},
  "ground": "usb.GND",
  "parts": {{
    "usb": {{ "type": "usb-micro-b" }},
    "mcu": {{ "type": "atmega328p-dip28", "firmware": {{ "param": "firmware" }} }},
    "hi": {{ "type": "resistor-axial", "resistance": "10k" }},
    "lo": {{ "type": "resistor-axial", "resistance": "10k" }},
    "cap": {{ "type": "capacitor-ceramic-disc", "capacitance": "100nF" }}
  }},
  "wires": [
    ["cap.b", "usb.GND"],
    ["usb.VBUS", "mcu.VCC"],
    ["usb.GND", "mcu.GND"],
    ["usb.VBUS", "hi.a"],
    ["hi.b", "mcu.PC0"],
    ["mcu.PC0", "lo.a"],
    ["lo.b", "usb.GND"]
  ],
  "pins": {{ "GND": "usb.GND", "SPARE": "cap.a" }},{open}
}}
"#
    )
}

/// `orbe open` reports the same `net.floating` nets lint does: an open `AVCC` warns, a bare
/// Nano's A6 does not, and a wire to A6 warns.
#[cfg(target_os = "linux")]
#[test]
fn open_reports_the_same_floating_nets_lint_does() {
    let runtime = harness::Runtime::new();
    let nano = r#""type": "nano-board", "firmware": "build/button.ino.hex""#;

    let bare = project(&format!(
        "{{ \"format\": 1, \"parts\": {{ \"nano\": {{ {nano} }} }}, \"nets\": {{ \"GND\": \"nano.GND\" }} }}\n"
    ));
    let text = opened(&runtime, bare.path());
    assert!(!text.contains("net.floating"), "{text}");

    let wired = project(&format!(
        "{{ \"format\": 1, \"parts\": {{ \"nano\": {{ {nano} }}, \"r\": {{ \"type\": \"resistor-axial\", \"resistance\": \"10k\" }} }}, \"nets\": {{ \"GND\": \"nano.GND\" }}, \"wires\": [[\"nano.A6\", \"r.a\"]] }}\n"
    ));
    let text = opened(&runtime, wired.path());
    assert!(
        text.contains("warning[net.floating]") && text.contains("nano.A6"),
        "{text}"
    );

    let seated = project(&format!(
        "{{ \"format\": 1, \"parts\": {{ \"bb\": {{ \"type\": \"breadboard-400\" }}, \"nano\": {{ {nano} }} }}, \"nets\": {{ \"GND\": \"nano.GND\" }}, \"layout\": {{ \"bb\": {{ \"at\": [0, 0, 0] }}, \"nano\": {{ \"on\": {{ \"D13\": \"bb.d1\" }} }} }} }}\n"
    ));
    let text = opened(&runtime, seated.path());
    assert!(!text.contains("net.floating"), "{text}");

    let board = project(
        "{ \"format\": 1, \"parts\": { \"board\": { \"type\": \"./home.jsonc\", \"firmware\": \"build/button.ino.hex\" } }, \"nets\": { \"GND\": \"board.GND\" } }\n",
    );
    fs::write(board.path().join("home.jsonc"), home_part(true)).unwrap();
    let text = opened(&runtime, board.path());
    assert!(
        text.contains("warning[net.floating]") && text.contains("AVCC"),
        "{text}"
    );
    assert!(!text.contains("SPARE"), "{text}");
}

#[cfg(target_os = "linux")]
fn opened(runtime: &harness::Runtime, dir: &Path) -> String {
    let run = runtime.orbe(dir, &["open", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let closed = runtime.orbe(dir, &["close"]);
    assert_eq!(closed.code, 0, "{}{}", closed.stdout, closed.stderr);
    run.stdout
}

/// A board runs its chip from its own supply, so one alone, blinking its L LED, is a whole
/// circuit. A resistor alone does nothing.
#[test]
fn a_board_alone_is_not_unconnected_and_a_resistor_alone_is() {
    for (part, ground, unconnected) in [
        (
            r#""type": "uno-board", "firmware": "build/blink.hex""#,
            "",
            false,
        ),
        (
            r#""type": "nano-board", "firmware": "build/blink.hex""#,
            "",
            false,
        ),
        (
            r#""type": "resistor-axial", "resistance": "10k""#,
            r#", "ground": "alone.a""#,
            true,
        ),
    ] {
        let dir = project(&format!(
            "{{ \"format\": 1, \"parts\": {{ \"alone\": {{ {part} }} }}{ground} }}\n"
        ));
        fs::copy(
            common::repo().join("packages/engine/tests/firmware/sketch/blink.hex"),
            dir.path().join("build/blink.hex"),
        )
        .unwrap();
        let run = orbe(dir.path(), &["check", "scene.jsonc"]);
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
        assert_eq!(
            !lines_warned(&run, "scene.unconnected").is_empty(),
            unconnected,
            "{part}: {}",
            run.stdout
        );
    }
}

#[test]
fn a_scene_that_does_not_read_prints_no_warning() {
    let dir = project("{ \"format\": 1, \"parts\": { \"led1\": { \"type\": \"led-5mm\" } } }\n");
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 1);
    assert!(!run.stdout.contains("warning["), "{}", run.stdout);
    let missing = orbe(dir.path(), &["check", "nope.jsonc"]);
    assert_eq!(missing.code, 3);
    assert_eq!(
        missing.stderr,
        "error[io_error]: no scene file at nope.jsonc\n  hint: write the scene, or name its path\n"
    );
}

#[test]
fn each_rule_warns_where_the_scene_goes_wrong() {
    let scene = r#"{
  "format": 4,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "usb": { "type": "usb-cable-mini-b" },
    "led1": { "type": "led-5mm" },
    "led2": { "type": "led-5mm" },
    "hdr": { "type": "pin-header-2x3" },
    "r9": { "type": "resistor-axial", "resistance": "10k" },
    "r8": { "type": "resistor-axial", "resistance": "10k" },
  },
  "nets": { "GND": "nano.GND" },
  "wires": [
    ["nano.D13", "led1.anode"],
    ["led1.cathode", "nano.GND"],
    ["nano.D2", "r9.a"],
    ["r9.b", "nano.GND"],
    ["hdr.1", "nano.D3"],
    ["nano.D4", "r8.a"],
  ],
  "layout": {
    "nano": { "at": [0, 0, 0], "rotate": [0, 0, 270] },
    "usb": { "mate": "nano.usb" },
    "led1": { "at": [40, 0, 0], "rotate": [-180, 0, 540] },
    "hdr": { "at": [80, 0, 0] },
    "r9": { "at": [120, 0, 0], "rotate": [0, 0, 90] },
    "r8": { "at": [160, 0, 0] },
  },
}
"#;
    let dir = project(scene);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let at = |text: &str| line_of(scene, text);
    let want = [
        (at("\"led1\": { \"type\""), "scene.led_no_resistor"),
        (at("\"led2\""), "scene.unplaced"),
        (at("\"led2\""), "scene.unconnected"),
        (at("\"led2\""), "net.floating"),
        (at("\"led2\""), "net.floating"),
        (at("\"r8\": { \"type\""), "scene.unconnected"),
    ];
    let want: Vec<(usize, String)> = want.into_iter().map(|(l, c)| (l, c.into())).collect();
    assert_eq!(warned(&run.stdout), want, "{}", run.stdout);
    for line in [
        "warning[scene.unconnected]: nothing is wired to `led2`",
        "warning[scene.unconnected]: `r8` has no wire on b",
        "warning[scene.unplaced]: `led2` has no position",
        "warning[scene.led_no_resistor]: nothing limits the current through `led1`: it joins `GND` and `nano.D13` with no resistor in series",
    ] {
        assert!(run.stdout.contains(line), "no `{line}` in\n{}", run.stdout);
    }
}

/// A warning about a maker's wiring names the pins as the scene does. Every other `orbe check` in
/// this file is held to the same by [`orbe`].
#[test]
fn a_led_across_the_supply_is_named_by_the_scenes_pins() {
    let scene = r#"{
  "format": 1,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "usb": { "type": "usb-cable-mini-b" },
    "led1": { "type": "led-5mm" },
  },
  "nets": { "GND": "nano.GND" },
  "wires": [["nano.5V", "led1.anode"], ["led1.cathode", "nano.GND"]],
  "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" }, "led1": { "at": [40, 0, 0] } },
}
"#;
    let dir = project(scene);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    let line = (run.stdout.lines())
        .find(|line| line.contains("warning[scene.led_no_resistor]"))
        .unwrap_or_else(|| panic!("no warning about the LED in\n{}", run.stdout));
    assert!(line.contains("it joins `GND` and `nano.5V`"), "{line}");
    assert_eq!(
        engine_name("warning[x]: joins `GND` and `nano__5V`"),
        Some("nano__5V")
    );
    assert_eq!(
        engine_name("warning[x]: #net.nano__AREF has no DC path"),
        None
    );
}

#[test]
fn a_part_with_few_nets_warns_of_an_open_one_counted_by_net_not_by_pin() {
    let scene = r#"{
  "format": 1,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "half": { "type": "./four-legs.jsonc" },
    "whole": { "type": "./four-legs.jsonc" },
    "btn": { "type": "tactile-switch-6mm" },
  },
  "nets": { "GND": "nano.GND" },
  "wires": [
    ["nano.D2", "half.a1"],
    ["nano.D3", "half.a2"],
    ["nano.D4", "whole.a1"],
    ["whole.b2", "nano.GND"],
    ["nano.D5", "btn.a"],
  ],
}
"#;
    let dir = project(scene);
    fs::write(
        dir.path().join("four-legs.jsonc"),
        r#"{
  "format": 1,
  "parts": { "sw": { "type": "tactile-switch-6mm" } },
  "pins": { "a1": "sw.a", "a2": "sw.a", "b1": "sw.b", "b2": "sw.b" },
}
"#,
    )
    .unwrap();
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        lines_warned(&run, "scene.unconnected"),
        [line_of(scene, "\"half\""), line_of(scene, "\"btn\"")],
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("warning[scene.unconnected]: `half` has no wire on b1\n"),
        "{}",
        run.stdout
    );
}

#[test]
fn a_part_that_only_joins_wires_has_no_model_warning_and_each_hint_checks() {
    let scene = r#"{
  "format": 1,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "hdr": { "type": "pin-header-2x3" },
    "row": { "type": "pin-header-1x15" },
    "r": { "type": "resistor-axial", "resistance": "220" },
    "led": { "type": "led-5mm" },
    "jump": { "type": "./jumper.jsonc" },
    "spare": { "type": "./jumper.jsonc" },
  },
  "nets": { "GND": "nano.GND" },
  "wires": [
    ["nano.D13", "r.a"],
    ["r.b", "hdr.1"],
    ["hdr.2", "row.1"],
    ["row.2", "jump.a"],
    ["jump.b", "led.anode"],
    ["hdr.1", "hdr.2"],
    ["row.1", "row.2"],
    ["led.cathode", "nano.GND"],
  ],
}
"#;
    let dir = project(scene);
    let jumper =
        "{ \"format\": 1, \"pins\": { \"a\": [1], \"b\": [2] }, \"wires\": [[\"a\", \"b\"]] }\n";
    fs::write(dir.path().join("jumper.jsonc"), jumper).unwrap();
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        lines_warned(&run, "scene.no_model"),
        [line_of(scene, "\"jump\""), line_of(scene, "\"spare\"")],
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains(
        "use a part with a model if `jump` should act in the circuit, or add \"joins_only\": true to its part file, ./jumper.jsonc, if it only joins wires\n"
    ), "{}", run.stdout);
    assert!(
        run.stdout
            .contains("add \"not_simulated\": \"<why>\" to `spare` to keep it for drawing only\n"),
        "{}",
        run.stdout
    );

    let joins = jumper.replace("\"format\": 1,", "\"format\": 1, \"joins_only\": true,");
    fs::write(dir.path().join("jumper.jsonc"), joins).unwrap();
    let marked = scene.replace(
        "\"spare\": { \"type\": \"./jumper.jsonc\" }",
        "\"spare\": { \"type\": \"./jumper.jsonc\", \"not_simulated\": \"a spare\" }",
    );
    fs::write(dir.path().join("scene.jsonc"), &marked).unwrap();
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        lines_warned(&run, "scene.no_model"),
        [0; 0],
        "{}",
        run.stdout
    );
}

#[test]
fn an_led_fed_through_a_resistor_or_a_pot_stays_quiet_when_a_chip_pin_reads_its_node() {
    let scene = r#"{
  "format": 1,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "from_5v": { "type": "led-5mm" },
    "r_5v": { "type": "resistor-axial", "resistance": "220" },
    "from_pin": { "type": "led-5mm" },
    "r_pin": { "type": "resistor-axial", "resistance": "220" },
    "from_pot": { "type": "led-5mm" },
    "pot": { "type": "potentiometer-wh148", "resistance": "10k" },
    "bare": { "type": "led-5mm" },
    "pulled": { "type": "led-5mm" },
    "r_down": { "type": "resistor-axial", "resistance": "10k" },
  },
  "nets": { "GND": "nano.GND" },
  "wires": [
    ["nano.5V", "r_5v.a"],
    ["r_5v.b", "from_5v.anode"],
    ["from_5v.anode", "nano.A0"],
    ["from_5v.cathode", "nano.GND"],
    ["nano.D12", "r_pin.a"],
    ["r_pin.b", "from_pin.anode"],
    ["from_pin.anode", "nano.A1"],
    ["from_pin.cathode", "nano.GND"],
    ["nano.5V", "pot.a"],
    ["pot.b", "nano.GND"],
    ["pot.wiper", "from_pot.anode"],
    ["pot.wiper", "nano.A2"],
    ["from_pot.cathode", "nano.GND"],
    ["nano.D11", "bare.anode"],
    ["bare.cathode", "nano.GND"],
    ["nano.D10", "pulled.anode"],
    ["nano.D10", "r_down.a"],
    ["r_down.b", "nano.GND"],
    ["pulled.cathode", "nano.GND"],
  ],
}
"#;
    let dir = project(scene);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        lines_warned(&run, "scene.led_no_resistor"),
        [line_of(scene, "\"bare\""), line_of(scene, "\"pulled\"")],
        "{}",
        run.stdout
    );
}

#[test]
fn an_led_on_a_transistor_switch_warns_with_no_collector_resistor() {
    let scene = r#"{
  "format": 1,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "held_on": { "type": "led-5mm" },
    "q1": { "type": "npn-2n2222-to92" },
    "rb1": { "type": "resistor-axial", "resistance": "10k" },
    "on_pin": { "type": "led-5mm" },
    "q2": { "type": "npn-2n2222-to92" },
    "rb2": { "type": "resistor-axial", "resistance": "10k" },
    "limited": { "type": "led-5mm" },
    "rc3": { "type": "resistor-axial", "resistance": "220" },
    "q3": { "type": "npn-2n2222-to92" },
    "rb3": { "type": "resistor-axial", "resistance": "10k" },
  },
  "nets": { "GND": "nano.GND" },
  "wires": [
    ["nano.5V", "held_on.anode"],
    ["held_on.cathode", "q1.collector"],
    ["q1.emitter", "nano.GND"],
    ["nano.5V", "rb1.a"],
    ["rb1.b", "q1.base"],
    ["nano.5V", "on_pin.anode"],
    ["on_pin.cathode", "q2.collector"],
    ["q2.emitter", "nano.GND"],
    ["nano.D13", "rb2.a"],
    ["rb2.b", "q2.base"],
    ["nano.5V", "rc3.a"],
    ["rc3.b", "limited.anode"],
    ["limited.cathode", "q3.collector"],
    ["q3.emitter", "nano.GND"],
    ["nano.D12", "rb3.a"],
    ["rb3.b", "q3.base"],
  ],
}
"#;
    let dir = project(scene);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        lines_warned(&run, "scene.led_no_resistor"),
        [line_of(scene, "\"held_on\""), line_of(scene, "\"on_pin\"")],
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains(
        "nothing limits the current through `held_on`: it joins `GND` and `nano.5V` with no resistor in series"
    ), "{}", run.stdout);
}

/// Two LEDs with one leg in common, as the segments and digits of a display have. The path of one
/// does not run backward through the other, so a resistor in the shared leg limits both. With no
/// resistor each names its own pins alone.
#[test]
fn a_resistor_in_the_leg_two_leds_share_limits_both() {
    let scene = r#"{
  "format": 1,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "digit1": { "type": "led-5mm" },
    "digit2": { "type": "led-5mm" },
    "r_segment": { "type": "resistor-axial", "resistance": "220" },
    "row1": { "type": "led-5mm" },
    "row2": { "type": "led-5mm" },
    "r_common": { "type": "resistor-axial", "resistance": "220" },
    "bare1": { "type": "led-5mm" },
    "bare2": { "type": "led-5mm" },
    "d1": { "type": "diode-1n4007" },
    "behind": { "type": "led-5mm" },
  },
  "nets": { "GND": "nano.GND" },
  "wires": [
    ["nano.D2", "r_segment.a"],
    ["r_segment.b", "digit1.anode"],
    ["r_segment.b", "digit2.anode"],
    ["digit1.cathode", "nano.D3"],
    ["digit2.cathode", "nano.D4"],
    ["nano.D5", "row1.anode"],
    ["nano.D6", "row2.anode"],
    ["row1.cathode", "r_common.a"],
    ["row2.cathode", "r_common.a"],
    ["r_common.b", "nano.GND"],
    ["nano.D7", "bare1.anode"],
    ["nano.D8", "bare2.anode"],
    ["bare1.cathode", "nano.D9"],
    ["bare2.cathode", "nano.D9"],
    ["nano.5V", "d1.anode"],
    ["d1.cathode", "behind.anode"],
    ["behind.cathode", "nano.GND"],
  ],
}
"#;
    let dir = project(scene);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let bare = ["\"bare1\":", "\"bare2\":", "\"behind\":"].map(|led| line_of(scene, led));
    assert_eq!(
        lines_warned(&run, "scene.led_no_resistor"),
        bare,
        "{}",
        run.stdout
    );
    for (led, pin) in [("bare1", "D7"), ("bare2", "D8")] {
        assert!(
            run.stdout.contains(&format!(
                "through `{led}`: it joins `nano.{pin}` and `nano.D9` with no resistor in series"
            )),
            "{}",
            run.stdout
        );
    }
}

#[test]
fn a_resistor_beside_an_led_limits_nothing_and_one_in_series_on_either_side_does() {
    let scene = r#"{
  "format": 1,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "btn1": { "type": "tactile-switch-6mm" },
    "beside": { "type": "led-5mm" },
    "r_beside": { "type": "resistor-axial", "resistance": "1k" },
    "above": { "type": "led-5mm" },
    "r_above": { "type": "resistor-axial", "resistance": "220" },
    "below": { "type": "led-5mm" },
    "r_below": { "type": "resistor-axial", "resistance": "220" },
  },
  "wires": [
    ["nano.5V", "btn1.a"],
    ["btn1.b", "beside.anode"],
    ["beside.cathode", "nano.GND"],
    ["btn1.b", "r_beside.a"],
    ["r_beside.b", "nano.GND"],
    ["nano.D12", "r_above.a"],
    ["r_above.b", "above.anode"],
    ["above.cathode", "nano.GND"],
    ["nano.D11", "below.anode"],
    ["below.cathode", "r_below.a"],
    ["r_below.b", "nano.GND"],
  ],
}
"#;
    let dir = project(scene);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        lines_warned(&run, "scene.led_no_resistor"),
        [line_of(scene, "\"beside\":")],
        "{}",
        run.stdout
    );
}

/// The module's indicator: 1 kohm from VCC to the LED, and a diode from VCC to the LED's
/// cathode beside the coil. The resistor is in series. The same LED with no resistor warns.
#[test]
fn a_diode_back_to_the_supply_does_not_hide_a_resistor_in_series_with_the_led() {
    let scene = r#"{
  "format": 1,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "series": { "type": "led-5mm" },
    "rled": { "type": "resistor-axial", "resistance": "1k" },
    "d1": { "type": "diode-1n4007" },
    "k1": { "type": "relay-srd-05vdc-sl-c" },
    "q1": { "type": "npn-2n2222-to92" },
    "rb1": { "type": "resistor-axial", "resistance": "1k" },
    "bare": { "type": "led-5mm" },
    "d2": { "type": "diode-1n4007" },
    "k2": { "type": "relay-srd-05vdc-sl-c" },
    "q2": { "type": "npn-2n2222-to92" },
    "rb2": { "type": "resistor-axial", "resistance": "1k" },
  },
  "nets": { "GND": "nano.GND" },
  "wires": [
    ["nano.5V", "rled.a"],
    ["rled.b", "series.anode"],
    ["series.cathode", "q1.collector"],
    ["d1.cathode", "nano.5V"],
    ["d1.anode", "q1.collector"],
    ["k1.coil_a", "nano.5V"],
    ["k1.coil_b", "q1.collector"],
    ["q1.emitter", "nano.GND"],
    ["nano.D13", "rb1.a"],
    ["rb1.b", "q1.base"],
    ["nano.5V", "bare.anode"],
    ["bare.cathode", "q2.collector"],
    ["d2.cathode", "nano.5V"],
    ["d2.anode", "q2.collector"],
    ["k2.coil_a", "nano.5V"],
    ["k2.coil_b", "q2.collector"],
    ["q2.emitter", "nano.GND"],
    ["nano.D12", "rb2.a"],
    ["rb2.b", "q2.base"],
  ],
}
"#;
    let dir = project(scene);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        lines_warned(&run, "scene.led_no_resistor"),
        [line_of(scene, "\"bare\":")],
        "{}",
        run.stdout
    );
}

/// The contact conducts like a switch. The shipped Block keeps 220 ohm in series and stays
/// quiet. That Block with the resistor removed, and a bare SRD from 5 V on COM into an LED
/// through NO or through NC, warn.
#[test]
fn a_relay_contact_into_an_led_warns_without_a_series_resistor() {
    let repo = common::repo();
    let shipped = orbe(&repo, &["check", "blocks/nano-relay-led/scene.jsonc"]);
    assert_eq!(shipped.code, 0, "{}{}", shipped.stdout, shipped.stderr);
    assert!(!shipped.stdout.contains("warning["), "{}", shipped.stdout);

    let scene = fs::read_to_string(repo.join("blocks/nano-relay-led/scene.jsonc")).unwrap();
    let dropped = scene
        .lines()
        .filter(|line| !line.contains("\"r1\":"))
        // NO's jumper moves from r1's strip to the LED anode's.
        .map(|line| line.replace("[\"relay.NO\", \"bb.j17\"],", "[\"relay.NO\", \"bb.j21\"],"))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("build/relay.ino.hex", "build/button.ino.hex");
    assert!(
        !dropped.contains("r1") && dropped.contains("[\"relay.NO\", \"bb.j21\"]"),
        "{dropped}"
    );
    let dir = project(&dropped);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        lines_warned(&run, "scene.led_no_resistor"),
        [line_of(&dropped, "\"led1\":")],
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains(
            "nothing limits the current through `led1`: it joins `GND` and `nano.5V` with no resistor in series"
        ),
        "{}",
        run.stdout
    );

    for (supply, load) in [("COM", "NO"), ("COM", "NC"), ("NO", "COM")] {
        let bare = format!(
            r#"{{
  "format": 1,
  "parts": {{
    "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }},
    "k": {{ "type": "relay-srd-05vdc-sl-c" }},
    "led1": {{ "type": "led-5mm" }}
  }},
  "nets": {{ "GND": "nano.GND" }},
  "wires": [
    ["nano.5V", "k.{supply}"],
    ["k.{load}", "led1.anode"],
    ["led1.cathode", "nano.GND"],
    ["nano.5V", "k.coil_a"],
    ["k.coil_b", "nano.GND"]
  ],
  "layout": {{
    "nano": {{ "at": [0, 0, 0] }},
    "k": {{ "at": [40, 0, 0] }},
    "led1": {{ "at": [80, 0, 0] }}
  }}
}}
"#
        );
        let dir = project(&bare);
        let run = orbe(dir.path(), &["check", "scene.jsonc"]);
        assert_eq!(
            run.code, 0,
            "{supply}->{load}: {}{}",
            run.stdout, run.stderr
        );
        assert_eq!(
            lines_warned(&run, "scene.led_no_resistor"),
            [line_of(&bare, "\"led1\":")],
            "{supply}->{load}: {}",
            run.stdout
        );
        assert!(
            run.stdout.contains(
                "nothing limits the current through `led1`: it joins `GND` and `nano.5V` with no resistor in series"
            ),
            "{supply}->{load}: {}",
            run.stdout
        );
    }
}

/// 5 V on NO, the LED on NC, COM left open. The coil is tied so its nets are not the
/// question. The two throws never conduct through COM, so the LED is not across the
/// supply and lint stays quiet.
#[test]
fn an_led_on_the_other_relay_contact_from_the_supply_stays_quiet() {
    let scene = r#"{
  "format": 4,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "usb": { "type": "usb-cable-mini-b" },
    "k": { "type": "relay-srd-05vdc-sl-c" },
    "led1": { "type": "led-5mm" }
  },
  "nets": { "GND": "nano.GND" },
  "wires": [
    ["nano.5V", "k.NO"],
    ["k.NC", "led1.anode"],
    ["led1.cathode", "nano.GND"],
    ["nano.5V", "k.coil_a"],
    ["k.coil_b", "nano.GND"]
  ],
  "layout": {
    "nano": { "at": [0, 0, 0] },
    "usb": { "mate": "nano.usb" },
    "k": { "at": [40, 0, 0] },
    "led1": { "at": [80, 0, 0] }
  }
}
"#;
    let dir = project(scene);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("warning["), "{}", run.stdout);
}

/// Twenty-four relays with their contacts tied to limited LEDs lint in polynomial time,
/// finishing well under a second even in a debug build.
#[test]
#[expect(clippy::disallowed_methods, reason = "the clock is the measurement")]
fn lint_stays_fast_with_twenty_four_relays() {
    let mut parts = vec![
        r#"    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" }"#.to_string(),
        r#"    "usb": { "type": "usb-cable-mini-b" }"#.to_string(),
    ];
    let mut wires = Vec::new();
    let mut layout = vec![
        r#"    "nano": { "at": [0, 0, 0] }"#.to_string(),
        r#"    "usb": { "mate": "nano.usb" }"#.to_string(),
    ];
    for i in 0..24 {
        let x = 40 * (i + 1);
        parts.push(format!(
            r#"    "k{i}": {{ "type": "relay-srd-05vdc-sl-c" }}"#
        ));
        parts.push(format!(
            r#"    "r{i}": {{ "type": "resistor-axial", "resistance": "220" }}"#
        ));
        parts.push(format!(r#"    "led{i}": {{ "type": "led-5mm" }}"#));
        wires.push(format!(r#"    ["nano.5V", "k{i}.coil_a"]"#));
        wires.push(format!(r#"    ["k{i}.coil_b", "nano.GND"]"#));
        wires.push(format!(r#"    ["nano.5V", "k{i}.COM"]"#));
        wires.push(format!(r#"    ["k{i}.NO", "r{i}.a"]"#));
        wires.push(format!(r#"    ["k{i}.NC", "r{i}.a"]"#));
        wires.push(format!(r#"    ["r{i}.b", "led{i}.anode"]"#));
        wires.push(format!(r#"    ["led{i}.cathode", "nano.GND"]"#));
        layout.push(format!(r#"    "k{i}": {{ "at": [{x}, 0, 0] }}"#));
        layout.push(format!(r#"    "r{i}": {{ "at": [{x}, 30, 0] }}"#));
        layout.push(format!(r#"    "led{i}": {{ "at": [{x}, 60, 0] }}"#));
    }
    let scene = format!(
        "{{\n  \"format\": 4,\n  \"parts\": {{\n{}\n  }},\n  \"nets\": {{ \"GND\": \"nano.GND\" }},\n  \"wires\": [\n{}\n  ],\n  \"layout\": {{\n{}\n  }}\n}}\n",
        parts.join(",\n"),
        wires.join(",\n"),
        layout.join(",\n"),
    );
    let dir = project(&scene);
    let start = std::time::Instant::now();
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    let elapsed = start.elapsed();
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("warning["), "{}", run.stdout);
    assert!(
        elapsed < std::time::Duration::from_secs(2),
        "24 relays took {elapsed:?}"
    );
}

/// A resistor plugged in along a column has both legs in one strip, which shorts it. Across the
/// strips it does not. The breadboard's hundreds of empty holes warn of nothing either way. The
/// jumpers use a free hole of each strip: along the row `r1.b` is `a34`, and along the column it
/// is `e30`.
#[test]
fn two_pins_of_a_part_in_one_breadboard_strip_warn_shorted() {
    for (rotate, shorted) in [("90", true), ("0", false)] {
        let scene = format!(
            r#"{{
  "format": 4,
  "parts": {{
    "bb": {{ "type": "breadboard-830" }},
    "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "r1": {{ "type": "resistor-axial", "resistance": "220" }},
  }},
  "nets": {{ "GND": "nano.GND" }},
  "layout": {{
    "bb": {{ "at": [0, 0, 0] }},
    "nano": {{ "on": {{ "D13": "bb.d1" }} }},
    "usb": {{ "mate": "nano.usb" }},
    "r1": {{ "on": {{ "a": "bb.a30" }}, "rotate": [0, 0, {rotate}] }},
  }},
  "wires": [["bb.c1", "bb.d30"], ["bb.e34", "bb.c14"], ["bb.b30", "bb.j40"], ["bb.b34", "bb.j41"]],
}}
"#
        );
        let dir = project(&scene);
        let run = orbe(dir.path(), &["check", "scene.jsonc"]);
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
        let codes: Vec<String> = warned(&run.stdout).into_iter().map(|(_, c)| c).collect();
        let want: &[&str] = if shorted {
            &["scene.shorted", "scene.covered_hole", "scene.covered_hole"]
        } else {
            &[]
        };
        assert_eq!(codes, want, "rotate {rotate}: {}", run.stdout);
        if shorted {
            assert!(
                run.stdout.contains(
                    "warning[scene.shorted]: `r1.a` and `r1.b` sit in one strip, bb.a30 to bb.e30, so the strip shorts them"
                ) && run.stdout.contains("\"rotate\": [0, 0, 0], and every leg lands in a hole"),
                "{}",
                run.stdout
            );
            assert_eq!(
                lines_warned(&run, "scene.shorted"),
                [line_of(&scene, "\"r1\":")]
            );
        }
    }
}

/// A DHT22 seated at `bb.c20` covers `bb.b21` with its body, so a jumper `["bb.j9", "bb.b21"]`
/// cannot reach that hole on a real breadboard. Moving the jumper to the clear hole `bb.e21`
/// silences the warning. A seated part's lead under the DHT22's body warns too.
#[test]
fn a_wire_or_lead_in_a_covered_breadboard_hole_warns() {
    let scene_with = |wire_end: &str, extra_part: &str, extra_layout: &str| {
        format!(
            r##"{{
  "format": 4,
  "parts": {{
    "bb": {{ "type": "breadboard-830" }},
    "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "dht": {{ "type": "dht22" }},
    "rpull": {{ "type": "resistor-axial", "resistance": "5.1k" }}{extra_part}
  }},
  "layout": {{
    "bb": {{ "at": [0, 0, 0] }},
    "nano": {{ "on": {{ "D13": "bb.d1" }} }},
    "usb": {{ "mate": "nano.usb" }},
    "dht": {{ "on": {{ "VDD": "bb.c20" }} }},
    "rpull": {{ "on": {{ "a": "bb.a21" }}, "rotate": [0, 0, -90] }}{extra_layout}
  }},
  "nets": {{ "GND": "nano.GND" }},
  "wires": [
    ["bb.a12", "bb.W11", {{ "color": "#d12b2b" }}],
    ["bb.a14", "bb.X13", {{ "color": "#161616" }}],
    ["bb.a20", "bb.W19", {{ "color": "#d12b2b" }}],
    ["bb.j9", "{wire_end}"],
    ["bb.a23", "bb.X23", {{ "color": "#161616" }}]
  ]
}}
"##
        )
    };

    let covered = scene_with("bb.b21", "", "");
    let dir = project(&covered);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        lines_warned(&run, "scene.covered_hole"),
        [line_of(&covered, "bb.b21")],
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains(
            "warning[scene.covered_hole]: wire end `bb.b21` sits under `dht`'s body, so a jumper cannot reach that hole"
        ),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains(
            "hint: move the wire end from `bb.b21` to a clear hole in the same strip: bb.e21"
        ),
        "{}",
        run.stdout
    );

    let clear = scene_with("bb.e21", "", "");
    let dir = project(&clear);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("warning["), "{}", run.stdout);

    // A seated part whose lead sits in a hole covered by the DHT22's body warns too.
    let under_lead = scene_with(
        "bb.e21",
        r#",
    "r2": { "type": "resistor-axial", "resistance": "10k" }"#,
        r#",
    "r2": { "on": { "a": "bb.d23" } }"#,
    );
    let dir = project(&under_lead);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        lines_warned(&run, "scene.covered_hole"),
        [line_of(&under_lead, "\"r2\": { \"type\"")],
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains(
            "warning[scene.covered_hole]: `r2.a` sits in `bb.d23`, which `dht`'s body covers"
        ),
        "{}",
        run.stdout
    );
    let hint = "hint: move `r2` so `r2.a` sits in `bb.e23`, a clear hole in the same strip, or move `dht` so it does not cover `bb.d23`";
    assert!(run.stdout.contains(hint), "{}", run.stdout);
}

/// Two resistors in one row lie over each other's legs. The hint names the nearest hole each may
/// move to, and with one of them there nothing warns.
#[test]
fn a_covered_leg_is_told_of_a_clear_hole() {
    let scene = |hole: &str, other: &str| {
        format!(
            r#"{{
  "format": 4,
  "parts": {{
    "bb": {{ "type": "breadboard-400" }},
    "bat": {{ "type": "battery-9v" }},
    "r1": {{ "type": "resistor-axial", "resistance": "330" }},
    "r2": {{ "type": "resistor-axial", "resistance": "10k" }}
  }},
  "layout": {{
    "bb": {{ "at": [0, 0, 0] }},
    "bat": {{ "at": [-100, 0, 0] }},
    "r1": {{ "on": {{ "a": "{hole}" }} }},
    "r2": {{ "on": {{ "a": "bb.f20" }} }}
  }},
  "ground": "bat.neg",
  "wires": [
    ["bat.pos", "bb.j22"], ["bat.neg", "bb.j26"], ["bat.pos", "bb.{other}20"], ["bat.neg", "bb.{other}24"]
  ]
}}
"#
        )
    };
    let hint = |hole: &str, other: &str| {
        let dir = project(&scene(hole, other));
        orbe(dir.path(), &["check", "scene.jsonc"]).stdout
    };
    let text = hint("bb.f22", "j");
    let to = "hint: move `r1` so `r1.a` sits in `bb.g22`, a clear hole in the same strip, or move `r2` so it does not cover `bb.f22`";
    assert!(text.contains(to), "{text}");
    let text = hint("bb.g22", "j");
    assert!(!text.contains("warning["), "{text}");
}

/// A DevKitC-1 placed with `at: [-80, 0, 0]` sits half inside an 830-tie breadboard at the
/// origin, and two parts placed with overlapping `at` positions collide too. Moving them clear
/// removes the warning.
#[test]
fn overlapping_placed_parts_warn_until_moved_apart() {
    let dir = project("");
    fs::copy(
        common::repo().join("blocks/devkitc-button-led/build/button.ino.bin"),
        dir.path().join("build/button.ino.bin"),
    )
    .unwrap();
    fs::copy(
        common::repo().join("blocks/devkitc-button-led/build/button.ino.partitions.bin"),
        dir.path().join("build/button.ino.partitions.bin"),
    )
    .unwrap();

    let devkit = |board_x: i32| {
        format!(
            r#"{{
  "format": 4,
  "parts": {{
    "bb": {{ "type": "breadboard-830" }},
    "board": {{
      "type": "esp32s3-devkitc-1",
      "app": "build/button.ino.bin",
      "partitions": "build/button.ino.partitions.bin"
    }},
    "usb": {{ "type": "usb-cable-micro-b" }},
    "btn1": {{ "type": "tactile-switch-6mm" }}
  }},
  "layout": {{
    "bb": {{ "at": [0, 0, 0] }},
    "board": {{ "at": [{board_x}, 0, 0] }},
    "usb": {{ "mate": "board.j2" }},
    "btn1": {{ "on": {{ "a": "bb.f20" }}, "rotate": [0, 0, 90] }}
  }},
  "ground": "board.GND",
  "wires": [
    ["board.GPIO4", "bb.j20"],
    ["board.GND", "bb.j18"]
  ]
}}
"#
        )
    };

    let bad = devkit(-80);
    fs::write(dir.path().join("scene.jsonc"), &bad).unwrap();
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        lines_warned(&run, "scene.overlap"),
        [line_of(&bad, "\"board\": {")],
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("warning[scene.overlap]: `bb` and `board` overlap in space"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains(
            "hint: move `bb` or `board` in \"layout\" by at least 15.3 mm along X so their bodies do not overlap"
        ),
        "{}",
        run.stdout
    );

    fs::write(dir.path().join("scene.jsonc"), devkit(-100)).unwrap();
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("warning["), "{}", run.stdout);

    // Two parts placed with `at` overlapping each other warn; touching edges within tolerance do not.
    let two_at = |x2: f64| {
        format!(
            r#"{{
  "format": 4,
  "parts": {{
    "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "btn1": {{ "type": "tactile-switch-6mm" }},
    "btn2": {{ "type": "tactile-switch-6mm" }}
  }},
  "layout": {{
    "nano": {{ "at": [0, 0, 0] }},
    "usb": {{ "mate": "nano.usb" }},
    "btn1": {{ "at": [40, 0, 0] }},
    "btn2": {{ "at": [{x2}, 0, 0] }}
  }},
  "nets": {{ "GND": "nano.GND" }},
  "wires": [
    ["nano.D2", "btn1.a"],
    ["btn1.b", "nano.GND"],
    ["nano.D3", "btn2.a"],
    ["btn2.b", "nano.GND"]
  ]
}}
"#
        )
    };

    let colliding = two_at(43.0);
    fs::write(dir.path().join("scene.jsonc"), &colliding).unwrap();
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        lines_warned(&run, "scene.overlap"),
        [line_of(&colliding, "\"btn2\": { \"type\"")],
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("warning[scene.overlap]: `btn1` and `btn2` overlap in space"),
        "{}",
        run.stdout
    );

    // Touching edges (6 mm wide switches 6 mm apart) stay clean.
    fs::write(dir.path().join("scene.jsonc"), two_at(46.0)).unwrap();
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("warning["), "{}", run.stdout);
}

/// What runs through a breadboard warns, and the scene still checks: a part's inner wire with no
/// kind, which is drawn as a jumper that hangs from the header's leg under the board, a part
/// inside a seated one that lies on its back in the board, and a jumper on a pot held over the board. The
/// `parts` skill's own example, whose wires are traces, is quiet.
#[test]
fn what_goes_through_a_breadboard_warns() {
    let skill = fs::read_to_string(common::repo().join("apps/orbe/skills/parts.md")).unwrap();
    let (_, part) = skill.split_once("```jsonc probe/part.jsonc\n").unwrap();
    let (traced, _) = part.split_once("```").unwrap();
    let dir = project(
        r#"{
  "format": 4,
  "parts": {
    "bb": { "type": "breadboard-400" },
    "probe": { "type": "./probe" },
    "pot": { "type": "potentiometer-wh148", "resistance": "10k" }
  },
  "layout": {
    "bb": { "at": [0, 0, 0] },
    "probe": { "on": { "VCC": "bb.c10" } },
    "pot": { "at": [20, 60, 14] }
  },
  "ground": "probe.GND",
  "wires": [["bb.a10", "pot.a"], ["bb.a12", "pot.b"]]
}
"#,
    );
    fs::create_dir(dir.path().join("probe")).unwrap();
    let part = dir.path().join("probe/part.jsonc");
    let scene = dir.path().join("scene.jsonc");
    let through = || -> Vec<String> {
        let run = orbe(dir.path(), &["check", "scene.jsonc"]);
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
        let lines: Vec<&str> = run.stdout.lines().collect();
        (lines.windows(2))
            .filter(|two| two[0].contains("warning[scene.overlap]"))
            .map(|two| two.join("\n"))
            .collect()
    };

    fs::write(&part, traced).unwrap();
    assert!(through().is_empty(), "{:?}", through());

    let loose = traced.replace(r#", { "kind": "trace" }"#, "");
    assert_ne!(loose, traced);
    fs::write(&part, &loose).unwrap();
    let line = line_of(&loose, r#"["hdr.1", "sense.b"]"#);
    let said = through();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with(&format!("probe/part.jsonc:{line}:"))
            && said[0].ends_with(
                "warning[scene.overlap]: 3 wires go through the breadboard `bb`, such as the wire from `probe.hdr.1` to `probe.sense.b`\n  hint: a wire inside a part is a trace on its circuit board, so give each its kind, as [\"hdr.1\", \"sense.b\", { \"kind\": \"trace\" }]"
            ),
        "{said:?}"
    );

    let sunk = traced.replace("[0, 6, 6]", r#"[0, 6, 0], "rotate": [180, 0, 0]"#);
    assert_ne!(sunk, traced);
    fs::write(&part, &sunk).unwrap();
    let said = through();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains(
            "]: `probe.sense` goes through the breadboard `bb`\n  hint: raise `sense` by at least "
        ) && said[0].ends_with(" mm in the \"layout\" of `probe`"),
        "{said:?}"
    );

    fs::write(&part, traced).unwrap();
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(&scene, text.replace("[20, 60, 14]", "[20, 0, 14]")).unwrap();
    let said = through();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].ends_with(
            "]: 2 wires go through the breadboard `bb`, such as the wire from `bb.a10` to `pot.a`\n  hint: seat `pot` with \"on\", or place it clear of `bb`"
        ),
        "{said:?}"
    );
}

/// Tight valid placements stay clean: an LED next to its resistor, adjacent-row resistors, an IC
/// straddling the channel, a module seated on headers, a rotated breadboard, and the good
/// breadboard fixture.
#[test]
fn tight_valid_placements_and_good_fixtures_stay_clean() {
    let tight = r#"{
  "format": 4,
  "parts": {
    "bb": { "type": "breadboard-830" },
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "usb": { "type": "usb-cable-mini-b" },
    "u1": { "type": "hc595-dip16" },
    "r1": { "type": "resistor-axial", "resistance": "220" },
    "r2": { "type": "resistor-axial", "resistance": "220" },
    "led1": { "type": "led-5mm" },
    "oled": { "type": "oled-ssd1306-128x64" }
  },
  "layout": {
    "bb": { "at": [10, 20, 0], "rotate": [0, 0, 90] },
    "nano": { "on": { "D13": "bb.d1" } },
    "usb": { "mate": "nano.usb" },
    "u1": { "on": { "QB": "bb.e18" } },
    "r1": { "on": { "a": "bb.a30" } },
    "r2": { "on": { "a": "bb.b30" } },
    "led1": { "on": { "anode": "bb.c34" } },
    "oled": { "on": { "GND": "bb.a40" } }
  },
  "nets": { "GND": "nano.GND" },
  "wires": [
    ["bb.a12", "bb.W11"],
    ["bb.a14", "bb.X13"],
    ["bb.X15", "bb.Z15"],
    ["bb.i18", "bb.W19"],
    ["bb.a25", "bb.X25"],
    ["bb.i24", "bb.W23"],
    ["bb.i21", "bb.X21"],
    ["bb.i2", "bb.i20"],
    ["bb.i1", "bb.i23"],
    ["bb.i5", "bb.i22"],
    ["bb.c1", "bb.d30"],
    ["bb.d35", "bb.X35"],
    ["bb.b14", "bb.b40"],
    ["bb.b12", "bb.b41"],
    ["bb.b9", "bb.b42"],
    ["bb.b8", "bb.b43"]
  ]
}
"#;
    let dir = project(tight);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("warning["), "{}", run.stdout);

    // Every good fixture that lays out parts on a breadboard stays clean.
    let fixture = common::overlaid(
        &common::repo().join("packages/scene/tests/good/ldr_and_trimmer_on_a_breadboard"),
    );
    let run = orbe(fixture.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        !run.stdout.contains("scene.covered_hole") && !run.stdout.contains("scene.overlap"),
        "{}",
        run.stdout
    );
}

/// The unconnected warnings `orbe check` prints, one message each.
fn unconnected_messages(run: &Run) -> Vec<String> {
    run.stdout
        .lines()
        .filter_map(|line| line.split_once("warning[scene.unconnected]: "))
        .map(|(_, message)| message.to_string())
        .collect()
}

/// A lead seated in a breadboard strip that holds nothing else joins nothing, as a pin with no
/// wire does. A resistor with one lead in the strip of the Nano's D13 and the other alone in a
/// power rail warns on that lead, and one with both leads alone warns that nothing is wired to
/// it. Two resistors that share a strip, with a wire into each other end, stay quiet.
#[test]
fn a_lead_alone_in_a_breadboard_strip_warns_unconnected() {
    let alone = project(
        r#"{ "format": 4, "parts": { "bb": { "type": "breadboard-400" }, "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" }, "usb": { "type": "usb-cable-mini-b" }, "r1": { "type": "resistor-axial", "resistance": "10k" }, "r2": { "type": "resistor-axial", "resistance": "10k" } }, "nets": { "GND": "nano.GND" }, "layout": { "bb": { "at": [0, 0, 0] }, "nano": { "on": { "D13": "bb.d1" } }, "usb": { "mate": "nano.usb" }, "r1": { "on": { "a": "bb.a1" }, "rotate": [0, 0, -90] }, "r2": { "on": { "a": "bb.a20" } } } }
"#,
    );
    let run = orbe(alone.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        unconnected_messages(&run),
        ["`r1` has no wire on b", "nothing is wired to `r2`"],
        "{}",
        run.stdout
    );

    let shared = project(
        r#"{ "format": 4, "parts": { "bb": { "type": "breadboard-400" }, "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" }, "usb": { "type": "usb-cable-mini-b" }, "r2": { "type": "resistor-axial", "resistance": "10k" }, "r3": { "type": "resistor-axial", "resistance": "10k" } }, "nets": { "GND": "nano.GND" }, "wires": [["nano.D13", "bb.e20"], ["nano.GND", "bb.e28"]], "layout": { "bb": { "at": [0, 0, 0] }, "nano": { "on": { "D13": "bb.d1" } }, "usb": { "mate": "nano.usb" }, "r2": { "on": { "a": "bb.a20" } }, "r3": { "on": { "a": "bb.b24" } } } }
"#,
    );
    let run = orbe(shared.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(unconnected_messages(&run).is_empty(), "{}", run.stdout);
}

/// A sensor or a chip with many pins warns on a supply or ground pin with no wire, and on a
/// ground pin whose wire leads nowhere but back through its own outputs. Its other open pins stay
/// quiet, and so does a chip whose ground a board's GPIO holds, and a Nano's own `VIN` on USB.
#[test]
fn a_chip_with_no_power_wire_warns_unconnected() {
    let sonar = |wires: &str| {
        format!(
            r#"{{ "format": 4, "parts": {{ "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }}, "usb": {{ "type": "usb-cable-mini-b" }}, "u": {{ "type": "hc-sr04" }} }}, "nets": {{ "GND": "nano.GND" }}, "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }}, "wires": [["nano.D9", "u.TRIG"], ["nano.D10", "u.ECHO"]{wires}] }}
"#
        )
    };
    let shift = |wires: &str| {
        format!(
            r#"{{ "format": 4, "parts": {{ "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }}, "usb": {{ "type": "usb-cable-mini-b" }}, "u": {{ "type": "hc595-dip16" }}, "hdr": {{ "type": "pin-header-2x3" }}, "r": {{ "type": "resistor-axial", "resistance": "220" }}, "led": {{ "type": "led-5mm" }} }}, "nets": {{ "GND": "nano.GND" }}, "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }}, "wires": [["nano.5V", "u.VCC"], ["nano.D8", "u.SER"], ["nano.D9", "u.SRCLK"], ["nano.D10", "u.RCLK"], ["nano.GND", "u.OE"], ["nano.5V", "u.SRCLR"], ["u.QA", "r.a"], ["r.b", "led.anode"], ["led.cathode", "nano.GND"]{wires}] }}
"#
        )
    };
    let power = r#", ["nano.5V", "u.VCC"]"#;
    let ground = r#", ["nano.GND", "u.GND"]"#;
    for (scene, want) in [
        (sonar(ground), vec!["`u` has no wire on VCC"]),
        (sonar(power), vec!["`u` has no wire on GND"]),
        (sonar(&format!("{power}{ground}")), vec![]),
        (sonar(&format!(r#"{power}, ["nano.D7", "u.GND"]"#)), vec![]),
        (shift(""), vec!["`u` has no wire on GND"]),
        (
            shift(r#", ["u.GND", "hdr.1"]"#),
            vec!["`u.GND` is wired, and that wire does not reach ground"],
        ),
        (shift(r#", ["u.GND", "nano.GND"]"#), vec![]),
    ] {
        let dir = project(&scene);
        let run = orbe(dir.path(), &["check", "scene.jsonc"]);
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
        let mut found = unconnected_messages(&run);
        found.retain(|message| message != "nothing is wired to `hdr`");
        assert_eq!(found, want, "{scene}{}", run.stdout);
    }
}

/// Two boards with no firmware built yet share one hint, so `check` prints it once, after the
/// last error that gives it.
#[test]
fn lint_prints_a_hint_two_missing_firmwares_share_once() {
    let dir = project(
        r#"{ "format": 4, "parts": { "bb": { "type": "breadboard-830" }, "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" }, "nano2": { "type": "nano-board", "firmware": "build/button.ino.hex" }, "usb": { "type": "usb-cable-mini-b" }, "usb2": { "type": "usb-cable-mini-b" } }, "nets": { "GND": "nano.GND" }, "wires": [["nano.GND", "nano2.GND"]], "layout": { "bb": { "at": [0, 0, 0] }, "nano": { "on": { "D13": "bb.d1" } }, "nano2": { "on": { "D13": "bb.d30" } }, "usb": { "mate": "nano.usb" }, "usb2": { "mate": "nano2.usb" } } }
"#,
    );
    fs::remove_file(dir.path().join("build/button.ino.hex")).unwrap();
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        run.stdout.matches("error[firmware_missing]").count(),
        2,
        "{}",
        run.stdout
    );
    assert_eq!(
        run.stdout
            .matches("hint: build it as `orbe skills get arduino` shows")
            .count(),
        1,
        "{}",
        run.stdout
    );
}

/// With the firmware not built yet, `check` still reads the wiring. It prints the missing file
/// with the skill that builds the board, warns of a lead alone in a strip, and says which rules
/// wait for the chip. `--nets` prints the nets after the same error. Both exit 1.
#[test]
fn lint_and_nets_read_the_wiring_while_the_firmware_is_missing() {
    let dir = project(
        r#"{ "format": 4, "parts": { "bb": { "type": "breadboard-400" }, "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" }, "usb": { "type": "usb-cable-mini-b" }, "r1": { "type": "resistor-axial", "resistance": "10k" } }, "nets": { "GND": "nano.GND" }, "layout": { "bb": { "at": [0, 0, 0] }, "nano": { "on": { "D13": "bb.d1" } }, "usb": { "mate": "nano.usb" }, "r1": { "on": { "a": "bb.a1" }, "rotate": [0, 0, -90] } } }
"#,
    );
    fs::remove_file(dir.path().join("build/button.ino.hex")).unwrap();
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains(
            "error[firmware_missing]: `nano.firmware`: no file at `build/button.ino.hex`\n  hint: build it as `orbe skills get arduino` shows"
        ),
        "{}",
        run.stdout
    );
    assert_eq!(
        unconnected_messages(&run),
        ["`r1` has no wire on b"],
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains(
            "`net.floating`, `scene.led_no_resistor` and `scene.no_supply` read the chips, so they wait for the firmware\n1 error and 1 warning in scene.jsonc\n"
        ),
        "{}",
        run.stdout
    );
    let linted = orbe(dir.path(), &["check", "scene.jsonc", "--json"]);
    assert_eq!(linted.code, 1, "{}{}", linted.stdout, linted.stderr);
    let envelope = json(&linted);
    assert_eq!(envelope["error"]["code"], "firmware_missing", "{envelope}");
    assert_eq!(envelope["data"]["diagnostics"].as_array().unwrap().len(), 2);
    assert_eq!(
        envelope["data"]["skipped"],
        serde_json::json!(["net.floating", "scene.led_no_resistor", "scene.no_supply"])
    );

    let nets = orbe(dir.path(), &["check", "--nets", "scene.jsonc"]);
    assert_eq!(nets.code, 1, "{}{}", nets.stdout, nets.stderr);
    assert!(
        nets.stdout.contains("error[firmware_missing]"),
        "{}",
        nets.stdout
    );
    assert!(
        nets.stdout
            .lines()
            .any(|line| line.starts_with("nano__D13: ") && line.contains("r1.a")),
        "{}",
        nets.stdout
    );
    assert!(!nets.stdout.contains("(floating)"), "{}", nets.stdout);
}

/// A GLB of one JSON chunk.
fn glb(json: &str) -> Vec<u8> {
    let mut bytes = b"glTF\x02\x00\x00\x00".to_vec();
    let length = u32::try_from(json.len()).unwrap();
    bytes.extend((20 + length).to_le_bytes());
    bytes.extend(length.to_le_bytes());
    bytes.extend(b"JSON");
    bytes.extend(json.as_bytes());
    bytes
}

/// A part of the project's own whose files do not agree reads, and then draws nothing, joins no
/// hole or names a source nobody can open. `orbe check` says which file and which lead.
#[test]
fn a_part_whose_files_do_not_agree_is_named() {
    let dir = common::project("nano-button");
    let scene = dir.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(&scene, text.replace("\"led-5mm\"", "\"./mine\"")).unwrap();
    let mine = dir.path().join("mine");
    fs::create_dir(&mine).unwrap();
    let from = dir.path().join("parts/led-5mm");
    let part = fs::read_to_string(from.join("part.jsonc"))
        .unwrap()
        .replace("\"part\": \"led-5mm\"", "\"part\": \"mine\"");
    let model = fs::read(from.join("led-5mm.glb")).unwrap();
    let anchors = fs::read_to_string(from.join("led-5mm.anchors.json")).unwrap();
    let write = |part: &str, model: Option<&[u8]>, anchors: Option<&str>| {
        let put = |name: &str, bytes: Option<&[u8]>| {
            let path = mine.join(name);
            match bytes {
                Some(bytes) => fs::write(path, bytes).unwrap(),
                None => drop(fs::remove_file(path)),
            }
        };
        put("part.jsonc", Some(part.as_bytes()));
        put("mine.glb", model);
        put("mine.anchors.json", anchors.map(str::as_bytes));
    };
    let said = || -> Vec<String> {
        let run = orbe(dir.path(), &["check"]);
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
        (run.stdout.lines())
            .filter_map(|line| {
                let (place, said) = line.split_once(" warning[scene.part_file]: ")?;
                assert!(place.starts_with("mine/part.jsonc:"), "{line}");
                Some(said.to_string())
            })
            .collect()
    };

    write(&part, Some(&model), Some(&anchors));
    assert_eq!(said(), Vec::<String>::new());

    write(&part, None, Some(&anchors));
    assert_eq!(
        said(),
        ["mine.glb is not beside this file, so the part is not drawn"]
    );
    write(&part, Some(b"<html>"), Some(&anchors));
    assert_eq!(said(), ["mine.glb cannot be drawn: not a GLB"]);
    let turn = r#""rotation": [-0.7071068, 0, 0, 0.7071068]"#;
    for (json, why) in [
        (
            format!(r#"{{ "scenes": [{{ "nodes": [0, 1] }}], "nodes": [{{ {turn} }}, {{}}] }}"#),
            "the GLB has 2 root nodes, and the viewer takes one",
        ),
        (
            r#"{ "scenes": [{ "nodes": [0] }], "nodes": [{ "children": [] }] }"#.to_string(),
            "the GLB's root must carry exactly glTF's -90 degree turn about X",
        ),
        (
            format!(r#"{{ "scenes": [{{ "nodes": [0] }}], "nodes": [{{ {turn}, "mesh": 0 }}] }}"#),
            "the GLB's root node has a mesh, and the viewer draws only the root's children",
        ),
    ] {
        write(&part, Some(&glb(&json)), Some(&anchors));
        assert_eq!(said(), [format!("mine.glb cannot be drawn: {why}")]);
    }
    // The same turn with the other sign, as some exporters write it.
    let negated = r#"{ "scenes": [{ "nodes": [0] }], "nodes": [{ "rotation": [0.7071068, 0, 0, -0.7071068] }] }"#;
    write(&part, Some(&glb(negated)), Some(&anchors));
    assert_eq!(said(), Vec::<String>::new());

    write(&part, Some(&model), None);
    assert_eq!(
        said(),
        ["mine.anchors.json is not beside this file, so no pin has a place"]
    );
    write(&part, Some(&model), Some("[]"));
    assert_eq!(
        said(),
        ["mine.anchors.json is not JSON with a list of `anchors`, so no pin has a place"]
    );
    let moved = anchors.replace("\"lead\": 2", "\"lead\": 5");
    write(&part, Some(&model), Some(&moved));
    let mut found = said();
    found.sort();
    assert_eq!(
        found,
        [
            "`cathode` is lead 2, and mine.anchors.json has no anchor for it",
            "mine.anchors.json places lead 5, which no pin is on",
        ]
    );

    let odd = r#"{ "anchors": [
        { "lead": 1, "at": "nope", "axis": [0, 0, -5], "kind": "banana" },
        { "lead": 2, "at": [1.27, 0, -3], "axis": [0, 0, -1], "kind": "leg" },
        { "lead": 2, "at": [0, 0, -3], "axis": [0.707, 0, -0.707], "kind": "pad" }
    ] }"#;
    write(&part, Some(&model), Some(odd));
    assert_eq!(
        said(),
        [
            "in mine.anchors.json, lead 1's `at` is not three numbers",
            "in mine.anchors.json, lead 1's `axis` is not three numbers of length 1",
            "in mine.anchors.json, lead 1's `kind` is \"banana\", which orbe does not know",
            "mine.anchors.json places lead 2 twice",
        ]
    );

    let sheet = "Kingbright WP7113ID, Spec No DSAF0012, Rev V.14A";
    let unlisted = part.replacen(&format!("\"{sheet}\":"), "\"another sheet\":", 1);
    write(&unlisted, Some(&model), Some(&anchors));
    assert_eq!(
        said(),
        [format!(
            "this names the sheet \"{sheet}\", which `docs` does not list"
        )]
    );
}

/// A module whose pins all name pins of the parts inside it needs no 3D model, so none is asked
/// for. One that is there is read as any other.
#[test]
fn a_modules_own_model_is_checked_when_it_is_there() {
    let dir = common::project("nano-button");
    let module = dir.path().join("mod");
    fs::create_dir(&module).unwrap();
    fs::write(
        module.join("part.jsonc"),
        r#"{ "format": 14, "part": "mod", "version": "0.1.0", "title": "Module", "license": "MIT",
            "pins": { "anode": "led.anode", "cathode": "led.cathode" }, "parts": { "led": { "type": "led-5mm" } } }"#,
    )
    .unwrap();
    let scene = dir.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(&scene, text.replace("\"led-5mm\"", "\"./mod\"")).unwrap();
    let said = || -> Vec<String> {
        let run = orbe(dir.path(), &["check"]);
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
        (run.stdout.lines())
            .filter_map(|line| Some(line.split_once("warning[scene.part_file]: ")?.1.to_string()))
            .collect()
    };
    assert_eq!(said(), Vec::<String>::new());
    fs::write(module.join("mod.glb"), "NOT A GLB").unwrap();
    assert_eq!(said(), ["mod.glb cannot be drawn: not a GLB"]);
    let sound = dir.path().join("parts/led-5mm/led-5mm.glb");
    fs::copy(sound, module.join("mod.glb")).unwrap();
    assert_eq!(said(), Vec::<String>::new());
}

/// The warnings of a Nano with `r1` from `bb.d25` to `bb.d29` on one breadboard and `wires`, each
/// with its hint. A screw terminal beside the board takes wires of its own.
fn warnings_with(wires: &str) -> Vec<String> {
    let scene = format!(
        r#"{{
  "format": 4,
  "parts": {{
    "bb": {{ "type": "breadboard-400" }},
    "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "r1": {{ "type": "resistor-axial", "resistance": "220" }},
    "term": {{ "type": "screw-terminal-3p-5mm" }},
  }},
  "layout": {{
    "bb": {{ "at": [0, 0, 0] }},
    "nano": {{ "on": {{ "D13": "bb.d1" }} }},
    "usb": {{ "mate": "nano.usb" }},
    "r1": {{ "on": {{ "a": "bb.d25" }} }},
    "term": {{ "at": [80, 0, 0] }},
  }},
  "wires": [["bb.a14", "term.1"], ["bb.a29", "term.2"], ["bb.b29", "term.3"], {wires}],
}}
"#
    );
    warnings_in(&scene)
}

/// Each warning of `scene` with its hint.
fn warnings_in(scene: &str) -> Vec<String> {
    let dir = project(scene);
    let run = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    (run.stdout.split("scene.jsonc:").skip(1))
        .filter_map(|found| Some(found.split_once("warning[")?.1))
        .map(|found| found.lines().take(2).collect::<Vec<_>>().join("\n"))
        .collect()
}

/// A wire that names a leg runs to another hole of its strip on the bench, as the leg fills its
/// own. A contact, and an end on a screw terminal, need no hole.
#[test]
fn a_wire_to_a_leg_that_fills_its_hole_warns_with_the_free_holes() {
    assert_eq!(
        warnings_with(r#"["bb.c1", "r1.a"]"#),
        [
            "scene.covered_hole]: the wire from `bb.c1` to `r1.a` ends in bb.d25, which `r1.a` already holds\n  hint: a hole holds one lead. free holes in this strip: bb.a25, bb.b25, bb.c25, bb.e25"
        ]
    );
    let none: [&str; 0] = [];
    assert_eq!(warnings_with(r#"["bb.c1", "bb.c25"]"#), none);
    assert_eq!(
        warnings_with(r#"["bb.c1", "r1.a", { "kind": "contact" }]"#),
        none
    );
}

/// A wire between two ends one strip joins does nothing, and many are one warning. A second way
/// round through the other wires is no such wire.
#[test]
fn a_wire_the_breadboard_already_joins_warns_once() {
    assert_eq!(
        warnings_with(r#"["bb.c1", "bb.c25"], ["bb.e25", "r1.a"], ["bb.b1", "bb.b25"]"#),
        [
            "scene.idle_wire]: the wire from `bb.e25` to `r1.a` joins what the breadboard already joins\n  hint: leave it out"
        ]
    );
    assert_eq!(
        warnings_with(
            r#"["bb.c1", "bb.c25"], ["bb.a25", "bb.e25"], ["bb.f20", "bb.j20"], ["bb.f21", "bb.j21"], ["bb.f22", "bb.j22"]"#
        ),
        [
            "scene.idle_wire]: 4 wires join what the breadboard already joins, such as the wire from `bb.a25` to `bb.e25`, the wire from `bb.f20` to `bb.j20` and the wire from `bb.f21` to `bb.j21`\n  hint: leave them out"
        ]
    );
}

/// The ESP32-S3-DevKitC-1's antenna reaches 6.2 mm past its board and is 18 mm wide, so it ends
/// over row g, 8.89 mm from the board's middle, as over row c (DXF_ESP32-S3-DevKitC-1_V1.1_20220429).
#[test]
fn a_wire_under_the_edge_of_a_board_warns_as_one_further_in_does() {
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    let block = dir.path().join("blocks/devkitc-button-led");
    common::copy_dir(&common::repo().join("blocks/devkitc-button-led"), &block);
    let scene = fs::read_to_string(block.join("scene.jsonc")).unwrap();
    let wires = r#""wires": [["bb.c23", "bb.c27"], ["bb.c24", "bb.c26"], ["bb.g23", "bb.g27"], ["bb.g24", "bb.g26"], ["bb.h23", "bb.h27"],"#;
    fs::remove_file(block.join("scene.jsonc")).unwrap();
    fs::write(
        block.join("scene.jsonc"),
        scene.replace(r#""wires": ["#, wires),
    )
    .unwrap();
    let run = orbe(&block, &["check", "scene.jsonc"]);
    let covered: Vec<&str> = (run.stdout.split("wire end `").skip(1))
        .map(|found| found.split('`').next().unwrap())
        .collect();
    assert_eq!(
        covered,
        ["bb.c23", "bb.c24", "bb.g23", "bb.g24"],
        "{}",
        run.stdout
    );
}

/// A Nano on a `board`, its USB cable, and `parts` seated by `layout`, joined by `wires`.
fn nano_scene(board: &str, parts: &str, layout: &str, wires: &str) -> String {
    format!(
        r#"{{ "format": 4,
  "parts": {{ "bb": {{ "type": "{board}" }}, "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }}, "usb": {{ "type": "usb-cable-mini-b" }}, {parts} }},
  "layout": {{ "bb": {{ "at": [0, 0, 0] }}, "nano": {{ "on": {{ "D13": "bb.d1" }} }}, "usb": {{ "mate": "nano.usb" }}, {layout} }},
  "wires": [{wires}] }}"#
    )
}

/// An RGB LED's rim passes the hole beside its leg by 0.06 mm, and a potentiometer's round can
/// leaves the holes at the corners of its box clear by 2.8 mm.
#[test]
fn a_wire_beside_a_round_part_is_quiet() {
    let rgb = nano_scene(
        "breadboard-400",
        r#""rgb": { "type": "led-5mm-rgb-cc" }, "r1": { "type": "resistor-axial", "resistance": "220" }, "r2": { "type": "resistor-axial", "resistance": "220" }, "r3": { "type": "resistor-axial", "resistance": "220" }"#,
        r#""rgb": { "on": { "R": "bb.c21" } }, "r1": { "on": { "a": "bb.g17" } }, "r2": { "on": { "a": "bb.h19" } }, "r3": { "on": { "a": "bb.i20" } }"#,
        r#"["bb.a14", "bb.X14"], ["bb.b22", "bb.X22"], ["bb.e21", "bb.f21"], ["bb.d23", "bb.f23"], ["bb.e24", "bb.f24"], ["bb.j4", "bb.j17"], ["bb.j5", "bb.j19"], ["bb.j6", "bb.j20"]"#,
    );
    let pot = nano_scene(
        "breadboard-400",
        r#""pot": { "type": "potentiometer-wh148", "resistance": "10k" }"#,
        r#""pot": { "on": { "a": "bb.c20" } }"#,
        r#"["bb.a14", "bb.X14"], ["bb.a12", "bb.W11"], ["bb.a20", "bb.X20"], ["bb.a24", "bb.W25"], ["bb.a22", "bb.a4"], ["bb.g19", "bb.j3"], ["bb.g25", "bb.i3"]"#,
    );
    for scene in [rgb, pot] {
        assert_eq!(warnings_in(&scene), Vec::<String>::new(), "{scene}");
    }
}

/// A servo's plug goes on the top pins of a header seated in the board. A module's own header
/// gives no such pins.
#[test]
fn a_plug_on_a_seated_pin_header_is_quiet() {
    let with = |signal: &str| {
        warnings_in(&nano_scene(
            "breadboard-400",
            r#""h": { "type": "pin-header-1x3" }, "servo": { "type": "servo-sg90" }"#,
            r#""h": { "on": { "1": "bb.g25" } }, "servo": { "at": [80, 60, 0] }"#,
            &format!(
                r#"["bb.a14", "bb.X14"], ["bb.j25", "bb.Z25"], ["bb.j26", "bb.Y26"], ["bb.j4", "bb.j27"], ["bb.Z3", "bb.X3"], ["bb.Y3", "bb.a12"], ["h.1", "servo.GND"], ["h.2", "servo.VCC"], ["{signal}", "servo.SIGNAL"]"#
            ),
        ))
    };
    assert_eq!(with("h.3"), Vec::<String>::new());
    let own = with("nano.D9");
    assert!(
        own.iter()
            .any(|said| said.contains("which `nano.D9` already holds")),
        "{own:?}"
    );
}

/// Some full-size boards cut their rails in the middle, and a wire in each bridges the gap.
#[test]
fn a_wire_along_one_power_rail_is_quiet() {
    let scene = nano_scene(
        "breadboard-830",
        r#""btn1": { "type": "tactile-switch-6mm" }, "r2": { "type": "resistor-axial", "resistance": "10k" }, "r1": { "type": "resistor-axial", "resistance": "220" }, "led1": { "type": "led-5mm" }"#,
        r#""btn1": { "on": { "a": "bb.f22" }, "rotate": [0, 0, 90] }, "r2": { "on": { "a": "bb.b22" }, "rotate": [0, 0, -90] }, "r1": { "on": { "a": "bb.d25" } }, "led1": { "on": { "anode": "bb.c29" } }"#,
        r#"["bb.a12", "bb.W11"], ["bb.a14", "bb.X13"], ["bb.a20", "bb.W19"], ["bb.j11", "bb.j22"], ["bb.c1", "bb.c25"], ["bb.a30", "bb.X37"], ["bb.W31", "bb.W33"], ["bb.X31", "bb.X33"]"#,
    );
    assert_eq!(warnings_in(&scene), Vec::<String>::new());

    // A leg in the rail needs no wire to it, on either half.
    let leg = scene.replace(r#"["bb.X31", "bb.X33"]"#, r#"["bb.X31", "r2.b"]"#);
    let leg = leg.replace(
        r#""a": "bb.b22" }, "rotate": [0, 0, -90]"#,
        r#""b": "bb.X22" }, "rotate": [0, 0, -90]"#,
    );
    assert!(
        warnings_in(&leg).iter().any(|said| said
            .contains("the wire from `bb.X31` to `r2.b` joins what the breadboard already joins")),
        "{:?}",
        warnings_in(&leg)
    );
}

/// The button's straight body reaches 0.46 mm over b25 and c25, so no hint sends a wire there.
#[test]
fn a_hint_offers_no_hole_under_the_rim_of_a_body() {
    let scene = nano_scene(
        "breadboard-400",
        r#""btn": { "type": "tactile-switch-6mm" }"#,
        r#""btn": { "on": { "a": "bb.d25" }, "rotate": [0, 0, 90] }"#,
        r#"["bb.a12", "btn.a"]"#,
    );
    let said = warnings_in(&scene);
    assert!(
        said.iter()
            .any(|said| said.ends_with("free holes in this strip: bb.e25")),
        "{said:?}"
    );
}
