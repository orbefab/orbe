//! What a session says of a MOSFET's gate that nothing drives, on a Nano whose sketch never touches
//! `D9`. Each listing holds at the time it prints, as `snapshot` and the verdict do then.

use std::path::{Path, PathBuf};
use std::time::Duration;

use orbe_session::{Command, Files, Live, Reply, test};
use serde_json::Value;

/// `rjmp .-2`, with no pin made an output.
const IDLE: &str = ":02000000FFCF30\n:00000001FF\n";
const MS: u64 = 1_000_000_000;

/// A load of 1 kohm on the drain, and a button that puts 110 ohm beside it.
const SCENE: &str = r#"{
  "format": 4,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/idle.hex" },
    "usb": { "type": "usb-cable-mini-b" },
    "q1": { "type": "nmos-irlz44n-to220" },
    "light": { "type": "resistor-axial", "resistance": "1k" },
    "heavy": { "type": "resistor-axial", "resistance": "110" },
    "btn1": { "type": "tactile-switch-6mm", "bounce": null }
  },
  "layout": {
    "nano": { "at": [0, 0, 0] },
    "usb": { "mate": "nano.usb" },
    "q1": { "at": [60, 0, 0] },
    "light": { "at": [90, 0, 0] },
    "heavy": { "at": [120, 0, 0] },
    "btn1": { "at": [150, 0, 0] }
  },
  "ground": "nano.GND",
  "wires": [
    ["nano.D9", "q1.gate"],
    ["nano.GND", "q1.source"],
    ["nano.5V", "light.a"],
    ["light.b", "q1.drain"],
    ["nano.5V", "btn1.a"],
    ["btn1.b", "heavy.a"],
    ["heavy.b", "q1.drain"]
  ]
}"#;

/// Two gates, each on a button to 5 V, with a load that makes a floating gate a problem.
const TWO: &str = r#"{
  "format": 4,
  "parts": {
    "v1": { "type": "barrel-jack-dc21", "voltage": 5 },
    "sw1": { "type": "tactile-switch-6mm", "bounce": null },
    "sw2": { "type": "tactile-switch-6mm", "bounce": null },
    "q1": { "type": "nmos-irlz44n-to220" },
    "q2": { "type": "nmos-irlz44n-to220" },
    "r1": { "type": "resistor-axial", "resistance": "100" },
    "r2": { "type": "resistor-axial", "resistance": "100" }
  },
  "layout": {
    "v1": { "at": [0, 0, 0] },
    "sw1": { "at": [30, 0, 0] },
    "q1": { "at": [60, 0, 0] },
    "r1": { "at": [90, 0, 0] },
    "sw2": { "at": [30, 40, 0] },
    "q2": { "at": [60, 40, 0] },
    "r2": { "at": [90, 40, 0] }
  },
  "ground": "v1.sleeve",
  "wires": [
    ["v1.center", "sw1.a"],
    ["sw1.b", "q1.gate"],
    ["v1.center", "r1.a"],
    ["r1.b", "q1.drain"],
    ["q1.source", "v1.sleeve"],
    ["v1.center", "sw2.a"],
    ["sw2.b", "q2.gate"],
    ["v1.center", "r2.a"],
    ["r2.b", "q2.drain"],
    ["q2.source", "v1.sleeve"]
  ]
}"#;

fn files() -> Files {
    files_of(SCENE)
}

/// A project with `scene`, and the catalog.
pub(crate) fn files_of(scene: &str) -> Files {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let catalog: Vec<(String, Vec<u8>)> = (orbe_scene::folders_in(&root.join("parts")).into_iter())
        .flat_map(|(id, folder)| {
            (folder.into_iter()).map(move |(path, bytes)| (format!("{id}/{path}"), bytes))
        })
        .collect();
    Files::memory([
        (
            PathBuf::from("proj/block.jsonc"),
            std::fs::read(root.join("blocks/nano-button-led/block.jsonc")).unwrap(),
        ),
        (PathBuf::from("proj/scene.jsonc"), scene.as_bytes().to_vec()),
        (
            PathBuf::from("proj/build/idle.hex"),
            IDLE.as_bytes().to_vec(),
        ),
        (
            PathBuf::from("proj/build/mpu6050.ino.hex"),
            std::fs::read(root.join("blocks/nano-mpu6050/build/mpu6050.ino.hex")).unwrap(),
        ),
        (
            PathBuf::from("proj/build/rainbow.ino.hex"),
            std::fs::read(root.join("blocks/nano-neopixel-stick/build/rainbow.ino.hex")).unwrap(),
        ),
    ])
    .with_catalog(catalog)
}

fn run(live: &mut Live, line: &str) -> Reply {
    let command = Command::parse(line, Path::new("proj")).unwrap().unwrap();
    let reply = live.run(&command);
    assert!(reply.ok(), "{line}: {}", reply.text());
    reply
}

/// The rule and the milliseconds of a gate's warning.
fn gate(warning: &Value) -> Option<(String, f64)> {
    let data = &warning["data"];
    (warning["code"] == "net.undriven").then(|| {
        let rule = data["rule"].as_str().unwrap().to_string();
        (rule, data["over_ms"].as_f64().unwrap())
    })
}

/// The gates `reply` lists as new.
fn listed(reply: &Reply) -> Vec<(String, f64)> {
    let warnings = reply.warnings();
    warnings.iter().filter_map(|d| gate(&d.json)).collect()
}

/// The gates `snapshot` lists.
fn shown(live: &mut Live) -> Vec<(String, f64)> {
    let snapshot = run(live, "snapshot").json();
    let found = snapshot["data"]["diagnostics"].as_array().unwrap();
    found.iter().filter_map(gate).collect()
}

fn one(rule: &str, ms: f64) -> Vec<(String, f64)> {
    vec![(rule.to_string(), ms)]
}

#[test]
fn a_step_lists_an_undriven_gate_as_it_stands_when_the_step_ends() {
    let mut live = Live::new("t", files());
    run(&mut live, "open");
    assert_eq!(
        listed(&run(&mut live, "step 10ms")),
        one("gate_light_load", 10.0)
    );
    assert_eq!(shown(&mut live), one("gate_light_load", 10.0));
    // It goes on, which the step need not say again and the snapshot does.
    assert_eq!(listed(&run(&mut live, "step 7ms")), []);
    assert_eq!(shown(&mut live), one("gate_light_load", 17.0));
    // The load it now switches makes it a problem.
    run(&mut live, "press @btn1");
    assert_eq!(listed(&run(&mut live, "step 3ms")), one("gate", 20.0));
    assert_eq!(shown(&mut live), one("gate", 20.0));
}

#[test]
fn a_pause_lists_an_undriven_gate_as_it_stands_then() {
    let mut live = Live::new("t", files());
    run(&mut live, "open");
    run(&mut live, "play");
    run(&mut live, "press @btn1");
    for _ in 0..3 {
        assert!(live.tick(Duration::from_millis(16)).is_some());
    }
    let paused = run(&mut live, "pause");
    let ms = paused.t_ps as f64 / MS as f64;
    assert_eq!(ms, 48.0);
    assert_eq!(listed(&paused), one("gate", ms));
    assert_eq!(shown(&mut live), one("gate", ms));
}

/// What a test prints of the warnings before a line that failed is what its verdict says.
#[test]
fn a_test_says_of_an_undriven_gate_what_its_verdict_does() {
    let lines = "open\nstep 10ms\npress @btn1\nstep 20ms\nexpect @nano.GND > 1V\n";
    let file = Path::new("proj/tests/t.test");
    let report = test::run(files(), file, lines, Path::new("proj"));
    assert_eq!(report.failure().map(|line| line.number), Some(5));
    let problems = report.problems();
    let [problem] = &problems[..] else {
        panic!("{problems:?}");
    };
    assert_eq!(gate(&problem.json), Some(("gate".to_string(), 30.0)));
    assert_eq!(report.warnings(), [problem.text().as_str()]);
}

/// Two gates that float for different times read apart, each with its own time, and so does the
/// same gate in the test's next scene.
#[test]
fn a_test_gives_each_undriven_gate_its_own_time() {
    let lines = "open\nstep 10ms\npress @sw1\nstep 40ms\npress @sw2\nstep 10ms\n\
                 open\nstep 20ms\npress @sw1\npress @sw2\nstep 10ms\nexpect @v1.center > 99V\n";
    let file = Path::new("proj/tests/t.test");
    let report = test::run(files_of(TWO), file, lines, Path::new("proj"));
    let warnings = report.warnings();
    let [first, second, both] = &warnings[..] else {
        panic!("{warnings:#?}");
    };
    assert!(
        first.contains("q1.gate") && first.contains("10ms"),
        "{first}"
    );
    assert!(
        second.contains("q2.gate") && second.contains("50ms"),
        "{second}"
    );
    assert!(
        both.contains("q1.gate, and likewise q2.gate,") && both.contains("20ms"),
        "{both}"
    );
}
