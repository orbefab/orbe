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
            ["nano.A0", "ir.S"],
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
        .filter(|s| s.starts_with("@remote."))
        .collect();
    assert_eq!(
        switches.len(),
        21,
        "remote must expose all 21 keys: {switches:?}"
    );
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
    run(&mut live, "step 150ms");
    let (r1, _) = viewer::answer(
        &mut live,
        r#"{"id": 1, "cmd": "press", "ref": "@remote.k1"}"#,
    );
    assert!(r1.ok(), "{}", r1.text());
    run(&mut live, "step 25ms");
    let (r2, _) = viewer::answer(
        &mut live,
        r#"{"id": 2, "cmd": "release", "ref": "@remote.k1"}"#,
    );
    assert!(r2.ok(), "{}", r2.text());
    run(&mut live, "step 100ms");
    run(&mut live, "expect serial contains \"color=red\"");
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
            ["nano.A0", "ir.S"],
        ],
    });
    let mut live = open_scene(
        scene,
        vec![("build/remote-lamp.ino.hex".into(), remote_lamp_hex())],
    );
    run(&mut live, "step 150ms");

    // The remote is no switch itself, and the hint names a key of it.
    for line in ["press @remote", "release @remote"] {
        let reply = live.run(&Command::parse(line, Path::new(".")).unwrap().unwrap());
        assert!(!reply.ok(), "{line}: {}", reply.text());
        assert!(
            reply
                .text()
                .contains("press one of its keys, such as `@remote."),
            "{line}: {}",
            reply.text()
        );
    }

    // Hold `plus` across several `step` boundaries: level steps 3 -> 4 -> 5 via NEC repeats.
    run(&mut live, "press @remote.plus");
    run(&mut live, "step 90ms");
    run(&mut live, "step 110ms");
    run(&mut live, "step 110ms");
    run(&mut live, "release @remote.plus");
    run(&mut live, "step 50ms");
    run(&mut live, "expect serial contains \"level=4\"");
    run(&mut live, "expect serial contains \"level=5\"");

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
    run(&mut live, "expect serial contains \"color=red\"");
    run(&mut live, "expect serial contains \"color=green\"");
    run(&mut live, "expect no diagnostics");
}

#[test]
fn two_receivers_both_receive_and_unwired_gnd_produces_no_false_damage() {
    // Two KY-022 receivers sharing one remote in the room.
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
            ["n1.A0", "ir1.S"],
            ["n1.5V", "ir2.VCC"],
            ["n1.GND", "ir2.GND"],
        ],
    });
    let mut live = open_scene(
        scene,
        vec![("build/remote-lamp.ino.hex".into(), remote_lamp_hex())],
    );
    run(&mut live, "step 150ms");
    // Both receivers rest high (~5 V) when idle.
    let s1 = run(&mut live, "get @ir1.S").json()["data"]["value"]["v"]
        .as_f64()
        .unwrap();
    let s2 = run(&mut live, "get @ir2.S").json()["data"]["value"]["v"]
        .as_f64()
        .unwrap();
    assert!(
        s1 > 4.5 && s2 > 4.5,
        "idle S must rest high: s1={s1}, s2={s2}"
    );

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
    run(&mut live, "expect serial contains \"color=cyan\"");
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
            ["nano.A0", "ir.S"],
        ],
    });
    let mut live = open_scene(
        no_gnd,
        vec![("build/remote-lamp.ino.hex".into(), remote_lamp_hex())],
    );
    run(&mut live, "step 150ms");
    run(&mut live, "press @remote.k1");
    run(&mut live, "step 40ms");
    run(&mut live, "release @remote.k1");
    run(&mut live, "step 100ms");
    run(&mut live, "expect serial not contains \"color=red\"");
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

#[test]
fn ir_receiver_signal_over_supply_warns_and_right_wirings_stay_quiet() {
    // 1. 3.3 V supply with 10k pull-up from S to 5 V lifts S (~4.39 V) past VCC + 0.3 V (3.6 V):
    //    must warn `rating.voltage` on the receiver's S pin.
    let over_supply = json!({
        "format": 4,
        "parts": {
            "nano": { "type": "nano-board", "firmware": "build/remote-lamp.ino.hex" },
            "usb": { "type": "usb-cable-mini-b" },
            "ir": { "type": "ir-receiver-ky022" },
            "r": { "type": "resistor-axial", "resistance": "10k" },
        },
        "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" } },
        "wires": [
            ["nano.3V3", "ir.VCC"],
            ["nano.GND", "ir.GND"],
            ["nano.A0", "ir.S"],
            ["r.a", "nano.5V"],
            ["r.b", "ir.S"],
        ],
    });
    let mut live = open_scene(
        over_supply,
        vec![("build/remote-lamp.ino.hex".into(), remote_lamp_hex())],
    );
    run(&mut live, "step 120ms");
    let diags = run(&mut live, "snapshot").json()["data"]["diagnostics"]
        .as_array()
        .unwrap()
        .clone();
    assert!(
        diags.iter().any(|d| d["code"] == "rating.voltage"
            && d["refs"]
                .as_array()
                .is_some_and(|r| r.iter().any(|x| x.as_str() == Some("ir.S")))),
        "3.3 V supply with 10k pull-up to 5 V must warn rating.voltage on ir.S, got {diags:?}"
    );

    // 2. S and VCC swapped (5 V on S, signal pin on VCC): must warn `rating.voltage` on ir.S.
    let swapped = json!({
        "format": 4,
        "parts": {
            "nano": { "type": "nano-board", "firmware": "build/remote-lamp.ino.hex" },
            "usb": { "type": "usb-cable-mini-b" },
            "ir": { "type": "ir-receiver-ky022" },
        },
        "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" } },
        "wires": [
            ["nano.5V", "ir.S"],
            ["nano.GND", "ir.GND"],
            ["nano.A0", "ir.VCC"],
        ],
    });
    let mut live = open_scene(
        swapped,
        vec![("build/remote-lamp.ino.hex".into(), remote_lamp_hex())],
    );
    run(&mut live, "step 120ms");
    let diags = run(&mut live, "snapshot").json()["data"]["diagnostics"]
        .as_array()
        .unwrap()
        .clone();
    assert!(
        diags.iter().any(|d| d["code"] == "rating.voltage"
            && d["refs"]
                .as_array()
                .is_some_and(|r| r.iter().any(|x| x.as_str() == Some("ir.S")))),
        "S and VCC swapped must warn rating.voltage on ir.S, got {diags:?}"
    );

    // 3. Right wirings stay quiet: 5 V on Nano and Uno.
    for (board, cable) in [
        ("nano-board", "usb-cable-mini-b"),
        ("uno-board", "usb-cable-b"),
    ] {
        let ok_scene = json!({
            "format": 4,
            "parts": {
                "b": { "type": board, "firmware": "build/remote-lamp.ino.hex" },
                "usb": { "type": cable },
                "ir": { "type": "ir-receiver-ky022" },
                "remote": { "type": "ir-remote-21" },
            },
            "layout": { "b": { "at": [0, 0, 0] }, "usb": { "mate": "b.usb" } },
            "wires": [
                ["b.5V", "ir.VCC"],
                ["b.GND", "ir.GND"],
                ["b.A0", "ir.S"],
            ],
        });
        let mut live = open_scene(
            ok_scene,
            vec![("build/remote-lamp.ino.hex".into(), remote_lamp_hex())],
        );
        run(&mut live, "step 150ms");
        run(&mut live, "press @remote.k1");
        run(&mut live, "step 30ms");
        run(&mut live, "release @remote.k1");
        run(&mut live, "step 100ms");
        run(&mut live, "expect no diagnostics");
    }

    // 4. Right wirings stay quiet: 3.3 V on ESP32 and ESP32-S3.
    let esp32_dir = repo().join("blocks/esp32-button-led/build");
    let esp32_scene = json!({
        "format": 4,
        "parts": {
            "b": {
                "type": "esp32-devkitc-v4",
                "bootloader": "bootloader.bin",
                "partitions": "partitions.bin",
                "app": "app.bin",
            },
            "usb": { "type": "usb-cable-micro-b" },
            "ir": { "type": "ir-receiver-ky022" },
            "remote": { "type": "ir-remote-21" },
        },
        "layout": { "b": { "at": [0, 0, 0] }, "usb": { "mate": "b.j1" } },
        "wires": [
            ["b.3V3", "ir.VCC"],
            ["b.GND", "ir.GND"],
            ["b.GPIO4", "ir.S"],
        ],
    });
    let mut live = open_scene(
        esp32_scene,
        vec![
            (
                "bootloader.bin".into(),
                std::fs::read(esp32_dir.join("button.ino.bootloader.bin")).unwrap(),
            ),
            (
                "partitions.bin".into(),
                std::fs::read(esp32_dir.join("button.ino.partitions.bin")).unwrap(),
            ),
            (
                "app.bin".into(),
                std::fs::read(esp32_dir.join("button.ino.bin")).unwrap(),
            ),
        ],
    );
    run(&mut live, "step 250ms");
    run(&mut live, "press @remote.k1");
    run(&mut live, "step 30ms");
    run(&mut live, "release @remote.k1");
    run(&mut live, "step 100ms");
    run(&mut live, "expect no diagnostics");

    let s3_dir = repo().join("blocks/devkitc-button-led/build");
    let s3_scene = json!({
        "format": 4,
        "parts": {
            "b": {
                "type": "esp32s3-devkitc-1",
                "partitions": "partitions.bin",
                "app": "app.bin",
            },
            "usb": { "type": "usb-cable-micro-b" },
            "ir": { "type": "ir-receiver-ky022" },
            "remote": { "type": "ir-remote-21" },
        },
        "layout": { "b": { "at": [0, 0, 0] }, "usb": { "mate": "b.j2" } },
        "wires": [
            ["b.3V3", "ir.VCC"],
            ["b.GND", "ir.GND"],
            ["b.GPIO5", "ir.S"],
        ],
    });
    let mut live = open_scene(
        s3_scene,
        vec![
            (
                "partitions.bin".into(),
                std::fs::read(s3_dir.join("button.ino.partitions.bin")).unwrap(),
            ),
            (
                "app.bin".into(),
                std::fs::read(s3_dir.join("button.ino.bin")).unwrap(),
            ),
        ],
    );
    run(&mut live, "step 250ms");
    run(&mut live, "press @remote.k1");
    run(&mut live, "step 30ms");
    run(&mut live, "release @remote.k1");
    run(&mut live, "step 100ms");
    run(&mut live, "expect no diagnostics");

    // 5. Supply switched off by a pin (VCC held at 0 V by an output pin or switch, S on A0): quiet.
    let switched_off = json!({
        "format": 4,
        "parts": {
            "nano": { "type": "nano-board", "firmware": "build/remote-lamp.ino.hex" },
            "usb": { "type": "usb-cable-mini-b" },
            "ir": { "type": "ir-receiver-ky022" },
            "sw": { "type": "slide-switch-ss12d00", "position": "1" },
        },
        "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" } },
        "wires": [
            ["nano.GND", "sw.1"],
            ["nano.5V", "sw.3"],
            ["sw.2", "ir.VCC"],
            ["nano.GND", "ir.GND"],
            ["nano.A0", "ir.S"],
        ],
    });
    let mut live = open_scene(
        switched_off,
        vec![("build/remote-lamp.ino.hex".into(), remote_lamp_hex())],
    );
    run(&mut live, "step 150ms");
    run(&mut live, "expect no diagnostics");

    // Supply driven directly by a digital pin held LOW (e.g. D2 in INPUT/LOW or D4 driven LOW).
    // Here D5 starts high via PWM, then we also verify an output pin driven LOW: `nano.D5` with
    // `k0` off isn't reachable if IR is off, so use a bare 2-instruction AVR sketch that drives D4
    // (PD4) OUTPUT LOW (DDRD = 0x10; PORTD = 0x00; rjmp .).
    let pin_off_hex = concat!(":0A00000000E10AB900E00BB9FFCFE0\n", ":00000001FF\n",)
        .as_bytes()
        .to_vec();
    let pin_switched = json!({
        "format": 4,
        "parts": {
            "nano": { "type": "nano-board", "firmware": "build/pin-off.hex" },
            "usb": { "type": "usb-cable-mini-b" },
            "ir": { "type": "ir-receiver-ky022" },
        },
        "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" } },
        "wires": [
            ["nano.D4", "ir.VCC"],
            ["nano.GND", "ir.GND"],
            ["nano.A0", "ir.S"],
        ],
    });
    let mut live = open_scene(
        pin_switched,
        vec![("build/pin-off.hex".into(), pin_off_hex)],
    );
    run(&mut live, "step 150ms");
    run(&mut live, "expect no diagnostics");
}
