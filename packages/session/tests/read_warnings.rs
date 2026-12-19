//! The warnings the reader gives before a run that a test judges, such as `scene.shorted` and
//! `scene.led_no_resistor`, are part of what a session saw: `open` and `snapshot` list them,
//! `expect warning` finds them, and `close` counts them, all from one list.

use std::fs;
use std::path::{Path, PathBuf};

use orbe_session::{Command, Data, Files, Live, Reply};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn catalog(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut parts = Vec::new();
    for entry in fs::read_dir(root.join("parts")).unwrap() {
        let entry = entry.unwrap();
        if !entry.path().join("part.jsonc").is_file() {
            continue;
        }
        let id = entry.file_name().into_string().unwrap();
        for file in fs::read_dir(entry.path()).unwrap() {
            let file = file.unwrap();
            if file.path().is_file() {
                let name = file.file_name().into_string().unwrap();
                parts.push((format!("{id}/{name}"), fs::read(file.path()).unwrap()));
            }
        }
    }
    parts
}

/// A Nano with an LED across 5V and GND with no resistor, its current and power accepted,
/// and a 3-pin header plugged in along one breadboard strip.
fn session() -> Live {
    let root = repo();
    let block = root.join("blocks/nano-button-led");
    let scene = r#"{
  "format": 4,
  "parts": {
    "bb": { "type": "breadboard-400" },
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "usb": { "type": "usb-cable-mini-b", "accept": [{ "warning": "rating.current", "pin": "host.i", "why": "x" }] },
    "led3": { "type": "led-5mm", "accept": [
      { "warning": "rating.current", "pin": "i", "why": "x" },
      { "warning": "rating.power", "pin": "p", "why": "x" }
    ] },
    "hdr": { "type": "pin-header-1x3" }
  },
  "layout": {
    "bb": { "at": [0, 0, 0] },
    "nano": { "on": { "D13": "bb.d1" } },
    "usb": { "mate": "nano.usb" },
    "hdr": { "on": { "1": "bb.a18" }, "rotate": [0, 0, 90] }
  },
  "nets": { "GND": "nano.GND" },
  "wires": [["bb.a14", "bb.X14"], ["bb.d18", "bb.X17"], ["nano.5V", "led3.anode"], ["led3.cathode", "nano.GND"]]
}"#;
    let files = Files::memory([
        ("block.jsonc", fs::read(block.join("block.jsonc")).unwrap()),
        ("scene.jsonc", scene.as_bytes().to_vec()),
        (
            "build/button.ino.hex",
            fs::read(block.join("build/button.ino.hex")).unwrap(),
        ),
    ])
    .with_catalog(catalog(&root));
    Live::new("t", files)
}

fn run(live: &mut Live, line: &str) -> Reply {
    let command = Command::parse(line, Path::new("")).unwrap().unwrap();
    live.run(&command)
}

/// The codes of the warnings a reply lists that nothing accepted.
fn problems(reply: &Reply) -> Vec<String> {
    let diagnostics = match &reply.data {
        Data::Opened { diagnostics, .. } => diagnostics,
        Data::Snapshot(snapshot) => &snapshot.diagnostics,
        other => panic!("{other:?}"),
    };
    diagnostics
        .iter()
        .filter(|d| d.accepted().is_none())
        .map(|d| d.code.clone())
        .collect()
}

#[test]
fn expect_warning_finds_a_warning_the_reader_gave() {
    let mut live = session();
    for line in [
        "open",
        "step 10ms",
        "expect warning scene.led_no_resistor @led3",
        "expect warning scene.shorted @hdr",
    ] {
        let reply = run(&mut live, line);
        assert!(reply.ok(), "{line}: {}", reply.text());
    }
    let reply = run(&mut live, "expect warning scene.shorted @led3");
    assert!(!reply.ok(), "{}", reply.text());
}

#[test]
fn open_snapshot_and_close_agree_on_what_the_session_saw() {
    let mut live = session();
    let opened = run(&mut live, "open");
    assert!(opened.ok(), "{}", opened.text());
    let mut seen = problems(&opened);
    seen.sort();
    assert_eq!(seen, ["scene.led_no_resistor", "scene.shorted"]);
    assert!(run(&mut live, "step 10ms").ok());
    let snapshot = run(&mut live, "snapshot");
    let mut shown = problems(&snapshot);
    shown.sort();
    assert_eq!(shown, seen);
    let closed = run(&mut live, "close");
    let Data::Closed { saw, .. } = &closed.data else {
        panic!("{}", closed.text());
    };
    assert!(saw.starts_with("2 problems,"), "{saw}");
}
