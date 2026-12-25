//! The DevKitC-1 catalog board, placed with the esp32s3-hello app and partition table.
//! The chip's ROM is the part's default file. The reader's `rom` and `firmware` match
//! `packages/engine/tests/circuits/esp32s3-hello/netlist.json`.

use crate::common;

use std::fs;

use serde_json::Value;

#[test]
fn the_devkit_reader_matches_the_hello_rom_and_firmware() {
    let project = common::project("esp32s3-devkitc");
    let netlist = orbe_scene::read(
        &orbe_scene::Files::disk(),
        &project.path().join("scene.jsonc"),
    )
    .unwrap_or_else(|found| panic!("{found:#?}"));
    let read: Value = serde_json::from_str(&netlist.json).unwrap();
    let example: Value = serde_json::from_str(
        &fs::read_to_string(
            common::repo().join("packages/engine/tests/circuits/esp32s3-hello/netlist.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let chips: Vec<&Value> = read["parts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|part| part["kind"] == "esp32s3")
        .collect();
    assert_eq!(chips.len(), 1, "{chips:?}");
    let expected = example["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["kind"] == "esp32s3")
        .unwrap();
    assert_eq!(chips[0]["rom"], expected["rom"]);
    assert_eq!(chips[0]["firmware"], expected["firmware"]);
}

/// The bridge's serial source drives the chip's U0RXD, GPIO44, and nothing drives GPIO43,
/// U0TXD. A crossed pair would leave the serial source on GPIO43.
#[test]
fn the_devkit_bridge_drives_u0rxd() {
    let project = common::project("esp32s3-devkitc");
    let netlist = orbe_scene::read(
        &orbe_scene::Files::disk(),
        &project.path().join("scene.jsonc"),
    )
    .unwrap_or_else(|found| panic!("{found:#?}"));
    let read: Value = serde_json::from_str(&netlist.json).unwrap();
    let parts = read["parts"].as_array().unwrap();
    let chip = parts.iter().find(|part| part["kind"] == "esp32s3").unwrap();
    let rx = chip["pins"]["GPIO44"].as_str().unwrap();
    let tx = chip["pins"]["GPIO43"].as_str().unwrap();
    let serial: Vec<&Value> = parts
        .iter()
        .filter(|part| part["kind"] == "voltage_source" && part.to_string().contains("\"serial\""))
        .collect();
    assert_eq!(serial.len(), 1, "{serial:?}");
    assert_eq!(serial[0]["pins"]["p"], rx, "{serial:?}");
    assert_ne!(rx, tx);
}

/// The DevKitC-1 project with `scene` as its scene, and the `usb_host` its chip reads: `None`
/// when the chip keeps its host, and `Some(false)` when the scene finds none.
fn usb_host(scene: &str, parts: &[(&str, &str)]) -> Option<bool> {
    let project = common::project("esp32s3-devkitc");
    fs::write(project.path().join("scene.jsonc"), scene).unwrap();
    for (id, text) in parts {
        let folder = project.path().join("parts").join(id);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("part.jsonc"), text).unwrap();
    }
    let netlist = orbe_scene::read(
        &orbe_scene::Files::disk(),
        &project.path().join("scene.jsonc"),
    )
    .unwrap_or_else(|found| panic!("{found:#?}"));
    let read: Value = serde_json::from_str(&netlist.json).unwrap();
    let chip = read["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["kind"] == "esp32s3")
        .unwrap()
        .clone();
    chip.get("usb_host").map(|host| host.as_bool().unwrap())
}

/// A DevKitC-1 with `usb` in `socket` and `wires` added.
fn devkit(usb: &str, socket: &str, wires: &str) -> String {
    format!(
        r#"{{
  "format": 4,
  "parts": {{
    "board": {{ "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" }},
    "usb": {{ "type": "{usb}" }}
  }},
  "wires": [{wires}],
  "ground": "board.GND",
  "layout": {{ "board": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "board.{socket}" }} }}
}}"#
    )
}

/// A part whose own connector is a micro-B socket, its DM and DP traced to a module's IO19 and
/// IO20, as on a USB stick built round the S3.
const STICK: &str = r#"{
  "format": 10, "part": "test-usb-stick", "version": "0.1.0", "title": "S3 on a micro-B socket", "license": "MIT OR Apache-2.0",
  "summary": "An ESP32-S3 module whose USB reaches the part's own micro-B socket.",
  "tags": ["usb"],
  "uses": { "esp32s3-wroom-1-n16r8": "0.2.7" },
  "params": { "app": {}, "partitions": {} },
  "pins": { "VBUS": [1], "DM": [2], "DP": [3], "ID": [4], "GND": [5] },
  "parts": {
    "mod": { "type": "esp32s3-wroom-1-n16r8", "app": { "param": "app" }, "partitions": { "param": "partitions" } },
  },
  "wires": [
    ["DM", "mod.IO19", { "kind": "trace" }],
    ["DP", "mod.IO20", { "kind": "trace" }],
    ["GND", "mod.GND", { "kind": "trace" }],
  ],
  "mate": { "kind": "usb-micro-b", "as": "socket", "at": [0, 0, 1.55], "rotate": [0, -90, 0] },
}"#;

/// The stick and a cable, with `layout` placing the two.
fn stick(layout: &str) -> String {
    format!(
        r#"{{
  "format": 4,
  "parts": {{
    "stick": {{ "type": "test-usb-stick", "app": "app.bin", "partitions": "partitions.bin" }},
    "usb": {{ "type": "usb-cable-micro-b" }}
  }},
  "ground": "stick.GND",
  "layout": {{ {layout} }}
}}"#
    )
}

/// A micro-B plug that holds no host port, such as one on a charger's lead.
const BARE_PLUG: &str = r#"{
  "format": 10, "part": "test-bare-plug", "version": "0.1.0", "title": "Bare micro-B plug", "license": "MIT OR Apache-2.0",
  "summary": "A micro-B plug with no host behind it.",
  "tags": ["usb"],
  "pins": { "VBUS": [1], "DM": [2], "DP": [3], "ID": [4], "GND": [5] },
  "mate": { "kind": "usb-micro-b", "as": "plug", "at": [0, 0, 11.65], "rotate": [0, 90, 0] },
}"#;

#[test]
fn a_cable_in_j4_is_the_s3_s_usb_host_and_one_in_j2_is_not() {
    assert_eq!(usb_host(&devkit("usb-cable-micro-b", "j4", ""), &[]), None);
    assert_eq!(
        usb_host(&devkit("usb-cable-micro-b", "j2", ""), &[]),
        Some(false)
    );
}

/// A socket mated into a placed cable has the cable's host as much as a cable mated into the
/// socket does.
#[test]
fn a_socket_mated_into_a_cable_has_its_host() {
    let parts = [("test-usb-stick", STICK)];
    let plugged = r#""stick": { "at": [0, 0, 0] }, "usb": { "mate": "stick" }"#;
    assert_eq!(usb_host(&stick(plugged), &parts), None);
    let reversed = r#""usb": { "at": [40, 0, 0] }, "stick": { "mate": "usb" }"#;
    assert_eq!(usb_host(&stick(reversed), &parts), None);
    let apart = r#""usb": { "at": [40, 0, 0] }, "stick": { "at": [0, 0, 0] }"#;
    assert_eq!(usb_host(&stick(apart), &parts), Some(false));
}

/// A plug with no host port behind it brings the S3 no host.
#[test]
fn a_plug_with_no_host_in_j4_brings_no_host() {
    let scene = devkit("test-bare-plug", "j4", "");
    assert_eq!(
        usb_host(&scene, &[("test-bare-plug", BARE_PLUG)]),
        Some(false)
    );
}

/// GPIO19 and GPIO20 on one net carry no USB, so even a cable in J4 is no host the chip can
/// reach.
#[test]
fn d_minus_shorted_to_d_plus_has_no_host() {
    let scene = devkit(
        "usb-cable-micro-b",
        "j4",
        r#"["board.GPIO19", "board.GPIO20"]"#,
    );
    assert_eq!(usb_host(&scene, &[]), Some(false));
}
