//! Each ESP32-S3 a scene writes has a MAC of its own, which the scene derives from the chip's
//! dotted path in the scene.

use crate::common;

use std::collections::BTreeMap;
use std::fs;

use orbe_engine::blob::Sha256;
use orbe_scene::{Diagnostic, Files};
use serde_json::Value;

/// Two DevKitC-1 boards, `a` and `b`.
const TWO_BOARDS: &str = r#"{
  "format": 4,
  "parts": {
    "a": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
    "usb_a": { "type": "usb-cable-micro-b" },
    "b": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
    "usb_b": { "type": "usb-cable-micro-b" }
  },
  "wires": [["a.GND", "b.GND"]],
  "ground": "a.GND",
  "layout": {
    "a": { "at": [0, 0, 0] }, "usb_a": { "mate": "a.j2" },
    "b": { "at": [60, 0, 0] }, "usb_b": { "mate": "b.j2" }
  }
}"#;

/// The `mac` the scene writes for each `esp32s3`, by engine name, or the scene's findings.
fn macs(scene: &str) -> Result<BTreeMap<String, String>, Vec<Diagnostic>> {
    let project = common::project("esp32s3-devkitc");
    fs::write(project.path().join("scene.jsonc"), scene).unwrap();
    let netlist = orbe_scene::read(&Files::disk(), &project.path().join("scene.jsonc"))?;
    let read: Value = serde_json::from_str(&netlist.json).unwrap();
    Ok(read["parts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|part| part["kind"] == "esp32s3")
        .map(|part| {
            let name = part["name"].as_str().unwrap().to_string();
            let mac = part["mac"].as_str().expect("every esp32s3 has a mac");
            (name, mac.to_string())
        })
        .collect())
}

/// The first 6 bytes of the SHA-256 of `path`, bit 0 of the first cleared and bit 1 set.
fn derived(path: &str) -> String {
    let digest = Sha256::of(path.as_bytes());
    let mut mac = digest.bytes()[..6].to_vec();
    mac[0] = mac[0] & !1 | 2;
    let pairs: Vec<String> = mac.iter().map(|byte| format!("{byte:02x}")).collect();
    pairs.join(":")
}

#[test]
fn two_boards_get_two_locally_administered_macs_from_their_paths() {
    let found = macs(TWO_BOARDS).unwrap_or_else(|found| panic!("{found:#?}"));
    let a = &found["a__mod__u1"];
    let b = &found["b__mod__u1"];
    assert_ne!(a, b);
    assert_eq!(*a, derived("a.mod.u1"));
    assert_eq!(*b, derived("b.mod.u1"));
    // Pinned, since a run's frames carry the MAC and a new derivation moves every run hash.
    assert_eq!(a, "da:aa:f5:ed:7f:a0");
    assert_eq!(b, "ca:f4:00:05:fe:39");
    for mac in [a, b] {
        let first = u8::from_str_radix(&mac[..2], 16).unwrap();
        assert_eq!(
            first & 0b11,
            0b10,
            "{mac} is unicast and locally administered"
        );
    }
}
