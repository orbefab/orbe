//! A circuit that shares nothing with the scene's ground has a ground of its own, and one a
//! signal reaches does not.

use crate::common;

use std::fs;

use orbe_scene::Files;

const TWO: &str = r#"{ "format": 4, "parts": { "a": { "type": "nano-board", "firmware": "build/button.ino.hex" }, "ca": { "type": "usb-cable-mini-b" }, "b": { "type": "nano-board", "firmware": "build/button.ino.hex" }, "cb": { "type": "usb-cable-mini-b" } }, "layout": { "a": { "at": [0, 0, 0] }, "ca": { "mate": "a.usb" }, "b": { "at": [80, 0, 0] }, "cb": { "mate": "b.usb" } }, "wires": [WIRES] }"#;

fn read(wires: &str) -> orbe_scene::Netlist {
    let dir = common::project("nano-button");
    let scene = dir.path().join("scene.jsonc");
    fs::write(&scene, TWO.replace("WIRES", wires)).unwrap();
    orbe_scene::read(&Files::disk(), &scene).unwrap_or_else(|found| panic!("{found:?}"))
}

#[test]
fn a_circuit_apart_has_its_own_ground_and_one_with_a_signal_does_not() {
    let apart = read("");
    let own = apart.own_grounds.iter().map(|own| own.name.as_str());
    let own: Vec<&str> = own.collect();
    assert_eq!(own, ["b__GND"]);
    assert!(apart.floating().is_empty(), "{:?}", apart.floating());
    let wired = read(r#"["a.GND", "b.GND"]"#);
    assert!(wired.own_grounds.is_empty());
    let signal = read(r#"["a.D13", "b.D2"]"#);
    assert!(signal.own_grounds.is_empty());
    assert!(signal.nets.iter().any(|net| net == "b__GND"));
}
