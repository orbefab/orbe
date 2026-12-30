//! End-to-end session, viewer and bench-honesty checks for the KY-022 IR receiver
//! (`ir-receiver-ky022`) and 21-key NEC remote (`ir-remote-21`).

use std::path::{Path, PathBuf};

use orbe_session::viewer;
use orbe_session::{Command, Files, Live};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn catalog() -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            if path.is_dir() {
                walk(&path, &format!("{prefix}{name}/"), out);
            } else {
                out.push((format!("{prefix}{name}"), std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut files = Vec::new();
    walk(&repo().join("parts"), "", &mut files);
    files
}

fn open_scene(scene: Value, extra: Vec<(String, Vec<u8>)>) -> Live {
    let block = json!({
        "format": 1,
        "block": "test",
        "version": "0.0.0",
        "title": "test",
        "board": "nano-board",
        "license": "MIT OR Apache-2.0"
    });
    let mut entries = vec![
        ("block.jsonc".to_string(), block.to_string().into_bytes()),
        ("scene.jsonc".to_string(), scene.to_string().into_bytes()),
    ];
    entries.extend(extra);
    let files = Files::memory(entries).with_catalog(catalog());
    let mut live = Live::new("t", files);
    let reply = live.run(&Command::Open(PathBuf::from("scene.jsonc")));
    assert!(reply.ok(), "{}", reply.text());
    live
}

fn run(live: &mut Live, line: &str) -> orbe_session::Reply {
    let reply = live.run(&Command::parse(line, Path::new(".")).unwrap().unwrap());
    assert!(reply.ok(), "{line}: {}", reply.text());
    reply
}

fn remote_lamp_hex() -> Vec<u8> {
    std::fs::read(repo().join("blocks/nano-remote-lamp/build/remote-lamp.ino.hex")).unwrap()
}

fn serial_text(live: &mut Live) -> String {
    run(live, "serial").json()["data"]["text"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

#[test]
fn ir_remote_exposes_all_21_keys_with_printed_labels_and_accepts_viewer_clicks() {
    let scene = json!({
        "format": 4,
        "parts": {
            "nano": { "type": "nano-board", "firmware": "build/remote-lamp.ino.hex" },
            "usb": { "type": "usb-cable-mini-b" },
            "ir": { "type": "ir-receiver-ky022" },
            "remote": { "type": "ir-remote-21" },
        },
        "layout": {
            "nano": { "at": [0, 0, 0] },
            "usb": { "mate": "nano.usb" },
            "remote": { "at": [70, 0, 0] },
        },
        "wires": [
            ["nano.5V", "ir.VCC"],
            ["nano.GND", "ir.GND"],
            ["nano.D10", "ir.S"],
        ],
    });
    let mut live = open_scene(
        scene,
        vec![("build/remote-lamp.ino.hex".into(), remote_lamp_hex())],
    );
    let scene_msg = live.scene().unwrap();
    let switches: Vec<&str> = scene_msg["channels"]["switches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(switches.len(), 21, "remote must expose all 21 keys: {switches:?}");
    for key in [
        "@remote.ch_minus",
        "@remote.ch",
        "@remote.ch_plus",
        "@remote.prev",
        "@remote.next",
        "@remote.play",
        "@remote.minus",
        "@remote.plus",
        "@remote.eq",
        "@remote.k0",
        "@remote.k100",
        "@remote.k200",
        "@remote.k1",
        "@remote.k2",
        "@remote.k3",
        "@remote.k4",
        "@remote.k5",
        "@remote.k6",
        "@remote.k7",
        "@remote.k8",
        "@remote.k9",
    ] {
        assert!(switches.contains(&key), "missing key {key}");
    }

    // Verify printed labels are forwarded on built instances for the viewer.
    let instances = scene_msg["built"]["instances"].as_array().unwrap();
    let label_of = |path: &str| {
        instances
            .iter()
            .find(|i| i["path"] == path)
            .and_then(|i| i["label"].as_str())
    };
    assert_eq!(label_of("remote.ch_minus"), Some("CH-"));
    assert_eq!(label_of("remote.play"), Some(">||"));
    assert_eq!(label_of("remote.plus"), Some("+"));
    assert_eq!(label_of("remote.k5"), Some("5"));

    // Drive viewer click commands (short press released mid-frame) and verify decode.
    run(&mut live, "step 110ms");
    let (r1, _) = viewer::answer(&mut live, r#"{"id": 1, "cmd": "press", "ref": "@remote.k1"}"#);
    assert!(r1.ok(), "{}", r1.text());
    run(&mut live, "step 25ms");
    let (r2, _) = viewer::answer(
        &mut live,
        r#"{"id": 2, "cmd": "release", "ref": "@remote.k1"}"#,
    );
    assert!(r2.ok(), "{}", r2.text());
    run(&mut live, "step 100ms");
    assert!(
        serial_text(&mut live).contains("color=red"),
        "expected red after short press released mid-frame: {}",
        serial_text(&mut live)
    );
    run(&mut live, "expect no diagnostics");
}

#[test]
fn hold_across_step_boundary_and_quick_double_press_work_through_cli() {
    let scene = json!({
        "format": 4,
        "parts": {
            "nano": { "type": "nano-board", "firmware": "build/remote-lamp.ino.hex" },
            "usb": { "type": "usb-cable-mini-b" },
            "ir": { "type": "ir-receiver-ky022" },
            "remote": { "type": "ir-remote-21" },
        },
        "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" } },
        "wires": [
            ["nano.5V", "ir.VCC"],
            ["nano.GND", "ir.GND"],
            ["nano.D10", "ir.S"],
        ],
    });
    let mut live = open_scene(
        scene,
        vec![("build/remote-lamp.ino.hex".into(), remote_lamp_hex())],
    );
    run(&mut live, "step 110ms");

    // Hold `plus` across several `step` boundaries: level steps 3 -> 4 -> 5 via NEC repeats.
    run(&mut live, "press @remote.plus");
    run(&mut live, "step 90ms");
    run(&mut live, "step 110ms");
    run(&mut live, "step 110ms");
    run(&mut live, "release @remote.plus");
    run(&mut live, "step 50ms");
    let out = serial_text(&mut live);
    assert!(
        out.contains("level=4") && out.contains("level=5"),
        "holding plus across step boundaries must advance via repeats: {out}"
    );

    // Quick double press: press k1, release mid-frame (20 ms), press k2 right away (5 ms later).
    // Remote finishes k1's 108 ms word then immediately emits k2's full frame.
    run(&mut live, "press @remote.k1");
    run(&mut live, "step 20ms");
    run(&mut live, "release @remote.k1");
    run(&mut live, "step 5ms");
    run(&mut live, "press @remote.k2");
    run(&mut live, "step 20ms");
    run(&mut live, "release @remote.k2");
    run(&mut live, "step 220ms");
    let out = serial_text(&mut live);
    assert!(
        out.contains("color=red") && out.contains("color=green"),
        "quick double press must send both full frames: {out}"
    );
    run(&mut live, "expect no diagnostics");
}

#[test]
fn two_receivers_both_receive_and_unwired_gnd_produces_no_false_damage() {
    // Two independent Nanos + two KY-022 receivers sharing one remote in the room.
    let scene = json!({
        "format": 4,
        "parts": {
            "n1": { "type": "nano-board", "firmware": "build/remote-lamp.ino.hex" },
            "u1": { "type": "usb-cable-mini-b" },
            "ir1": { "type": "ir-receiver-ky022" },
            "ir2": { "type": "ir-receiver-ky022" },
            "remote": { "type": "ir-remote-21" },
        },
        "layout": { "n1": { "at": [0, 0, 0] }, "u1": { "mate": "n1.usb" } },
        "wires": [
            ["n1.5V", "ir1.VCC"],
            ["n1.GND", "ir1.GND"],
            ["n1.D10", "ir1.S"],
            ["n1.5V", "ir2.VCC"],
            ["n1.GND", "ir2.GND"],
        ],
    });
    let mut live = open_scene(
        scene,
        vec![("build/remote-lamp.ino.hex".into(), remote_lamp_hex())],
    );
    run(&mut live, "step 110ms");
    // Both receivers rest high (~5 V) when idle.
    let s1 = run(&mut live, "get @ir1.S").json()["data"]["value"]["v"]
        .as_f64()
        .unwrap();
    let s2 = run(&mut live, "get @ir2.S").json()["data"]["value"]["v"]
        .as_f64()
        .unwrap();
    assert!(s1 > 4.5 && s2 > 4.5, "idle S must rest high: s1={s1}, s2={s2}");

    // During the 9 ms leader mark, both receivers pull S low simultaneously.
    run(&mut live, "press @remote.k5");
    run(&mut live, "step 3ms");
    let s1_low = run(&mut live, "get @ir1.S").json()["data"]["value"]["v"]
        .as_f64()
        .unwrap();
    let s2_low = run(&mut live, "get @ir2.S").json()["data"]["value"]["v"]
        .as_f64()
        .unwrap();
    assert!(
        s1_low < 0.5 && s2_low < 0.5,
        "both receivers must pull low during IR mark: s1={s1_low}, s2={s2_low}"
    );
    run(&mut live, "release @remote.k5");
    run(&mut live, "step 120ms");
    assert!(serial_text(&mut live).contains("color=cyan"));
    run(&mut live, "expect no diagnostics");

    // Missing GND on KY-022: receiver does not work, and produces no false rating damage warning.
    let no_gnd = json!({
        "format": 4,
        "parts": {
            "nano": { "type": "nano-board", "firmware": "build/remote-lamp.ino.hex" },
            "usb": { "type": "usb-cable-mini-b" },
            "ir": { "type": "ir-receiver-ky022" },
            "remote": { "type": "ir-remote-21" },
        },
        "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" } },
        "wires": [
            ["nano.5V", "ir.VCC"],
            ["nano.D10", "ir.S"],
        ],
    });
    let mut live = open_scene(
        no_gnd,
        vec![("build/remote-lamp.ino.hex".into(), remote_lamp_hex())],
    );
    run(&mut live, "step 110ms");
    run(&mut live, "press @remote.k1");
    run(&mut live, "step 40ms");
    run(&mut live, "release @remote.k1");
    run(&mut live, "step 100ms");
    assert!(
        !serial_text(&mut live).contains("color=red"),
        "ungrounded receiver must not decode IR"
    );
    let diags = run(&mut live, "snapshot").json()["data"]["diagnostics"]
        .as_array()
        .unwrap()
        .clone();
    let false_damage: Vec<_> = diags
        .iter()
        .filter(|d| {
            d["code"]
                .as_str()
                .is_some_and(|c| c.starts_with("rating.voltage") || c.starts_with("rating.current"))
        })
        .collect();
    assert!(
        false_damage.is_empty(),
        "missing GND on KY-022 must not emit false damage warnings: {false_damage:?}"
    );
}
