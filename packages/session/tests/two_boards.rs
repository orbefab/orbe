//! Two Nanos on two USB cables, with no wire between their grounds or 10 Mohm. What rounding loses
//! of the current inside one board then moves all of it by microvolts, which the debug build's
//! check of a settled solve must not take for a wrong one.

use std::path::{Path, PathBuf};

use orbe_session::{Command, Files, Live};

fn runs(parts: &str, layout: &str, wires: &str, ms: u32) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scene = format!(
        r#"{{
      "format": 4,
      "parts": {{
        "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }},
        "usb": {{ "type": "usb-cable-mini-b" }},
        "nano2": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }},
        "usb2": {{ "type": "usb-cable-mini-b" }}{parts}
      }},
      "layout": {{
        "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }},
        "nano2": {{ "at": [140, 0, 0] }}, "usb2": {{ "mate": "nano2.usb" }}{layout}
      }},
      "ground": "nano.GND",
      "wires": [{wires}]
    }}"#
    );
    let block = |path: &str| std::fs::read(root.join("blocks/nano-button-led").join(path)).unwrap();
    let catalog: Vec<(String, Vec<u8>)> = (orbe_scene::folders_in(&root.join("parts")).into_iter())
        .flat_map(|(id, folder)| {
            (folder.into_iter()).map(move |(path, bytes)| (format!("{id}/{path}"), bytes))
        })
        .collect();
    let files = Files::memory([
        (PathBuf::from("proj/block.jsonc"), block("block.jsonc")),
        (PathBuf::from("proj/scene.jsonc"), scene.into_bytes()),
        (
            PathBuf::from("proj/build/button.ino.hex"),
            block("build/button.ino.hex"),
        ),
    ])
    .with_catalog(catalog);
    let mut live = Live::new("t", files);
    for line in ["open", &format!("step {ms}ms")] {
        let command = Command::parse(line, Path::new("proj")).unwrap().unwrap();
        let reply = live.run(&command);
        assert!(reply.ok(), "{line}: {}", reply.text());
    }
}

#[test]
fn two_nanos_joined_by_signal_wires_alone_run() {
    let wires = r#"["nano.D2", "nano2.D3"], ["nano.D3", "nano2.D2"]"#;
    runs("", "", wires, 10);
}

/// The second board switches its own pull-up through the first one's relay, and 10 Mohm joins the
/// grounds. A current inside it moves with it, not only its nets.
#[test]
fn two_nanos_a_relay_isolates_run() {
    let parts = r#",
        "relay": { "type": "relay-module-1ch" },
        "rpu": { "type": "resistor-axial", "resistance": "10k" },
        "rbleed": { "type": "resistor-axial", "resistance": "10M" }"#;
    let layout = r#",
        "relay": { "at": [60, 0, 0] },
        "rpu": { "at": [100, 0, 0] },
        "rbleed": { "at": [100, 20, 0] }"#;
    let wires = r#"["nano.5V", "relay.VCC"], ["nano.GND", "relay.GND"], ["nano.D2", "relay.IN"],
        ["nano2.5V", "rpu.a"], ["rpu.b", "nano2.D2"], ["nano2.D2", "relay.NO"],
        ["relay.COM", "nano2.GND"], ["nano2.GND", "rbleed.a"], ["rbleed.b", "nano.GND"]"#;
    runs(parts, layout, wires, 100);
}
