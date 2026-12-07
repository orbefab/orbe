//! Each ESP32-S3 a scene writes has a MAC of its own. The chip's `mac` param sets it, and left
//! unset the scene derives it from the chip's dotted path in the scene. Two chips with one MAC
//! stop with `netlist.duplicate_mac`, and a MAC that is no station's is refused at the param.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use orbe_engine::blob::Sha256;
use orbe_scene::{Code, Diagnostic, Files, card, param_sentence};
use serde_json::Value;

/// Two DevKitC-1 boards, `a` and `b`, each with `a_extra` and `b_extra` written after its
/// partitions.
fn two_boards(a_extra: &str, b_extra: &str) -> String {
    format!(
        r#"{{
  "format": 4,
  "parts": {{
    "a": {{ "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin"{a_extra} }},
    "usb_a": {{ "type": "usb-cable-micro-b" }},
    "b": {{ "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin"{b_extra} }},
    "usb_b": {{ "type": "usb-cable-micro-b" }}
  }},
  "wires": [["a.GND", "b.GND"]],
  "ground": "a.GND",
  "layout": {{
    "a": {{ "at": [0, 0, 0] }}, "usb_a": {{ "mate": "a.j2" }},
    "b": {{ "at": [60, 0, 0] }}, "usb_b": {{ "mate": "b.j2" }}
  }}
}}"#
    )
}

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
    let found = macs(&two_boards("", "")).unwrap_or_else(|found| panic!("{found:#?}"));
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

#[test]
fn a_mac_param_is_written_as_given_and_the_other_board_keeps_its_own() {
    let found = macs(&two_boards(r#", "mac": "7C:DF:A1:00:12:34""#, ""))
        .unwrap_or_else(|found| panic!("{found:#?}"));
    assert_eq!(found["a__mod__u1"], "7c:df:a1:00:12:34");
    assert_eq!(found["b__mod__u1"], derived("b.mod.u1"));
}

#[test]
fn two_boards_given_one_mac_stop_with_netlist_duplicate_mac() {
    let same = r#", "mac": "02:12:34:56:78:9a""#;
    let found = macs(&two_boards(same, same)).unwrap_err();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, Code::Engine("netlist.duplicate_mac"));
    assert_eq!(
        found[0].message,
        "`b.mac` has the MAC 02:12:34:56:78:9a, and so has `a.mod.u1`; each ESP32-S3 needs its own"
    );
    assert_eq!(found[0].line, 6, "{found:#?}");
}

#[test]
fn a_group_address_or_a_malformed_mac_is_refused_at_the_param() {
    for (written, message) in [
        (
            "03:12:34:56:78:9a",
            "`a.mac`: `03:12:34:56:78:9a` is a group address, and a station's MAC is unicast",
        ),
        ("02:12:34", "`a.mac`: `02:12:34` is not a MAC"),
        (
            "02:12:34:56:78:9g",
            "`a.mac`: `02:12:34:56:78:9g` is not a MAC",
        ),
    ] {
        let found = macs(&two_boards(&format!(r#", "mac": "{written}""#), "")).unwrap_err();
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].code, Code::Param, "{found:#?}");
        assert_eq!(found[0].message, message);
    }
}

/// The chip's card, and each board's that passes the param on, say what a scene writes.
#[test]
fn the_card_says_the_mac_is_derived_unless_the_scene_sets_one() {
    let parts = common::repo().join("parts");
    for id in [
        "esp32s3-qfn56",
        "esp32s3-wroom-1-n16r8",
        "esp32s3-devkitc-1",
    ] {
        let found = card(Path::new(&parts), id).unwrap();
        let mac = found
            .params
            .iter()
            .find(|param| param.name == "mac")
            .unwrap();
        let json = serde_json::to_value(mac).unwrap();
        assert_eq!(json["mac"], true, "{id}");
        assert!(json["default"].is_null(), "{id}");
        assert_eq!(
            param_sentence(mac),
            "a MAC, six pairs of hex digits joined by `:`, by default derived from the chip's place in the scene",
            "{id}"
        );
    }
}
