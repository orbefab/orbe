//! End-to-end live sensor inputs through `orbe-session`: single-body, multi-body, and composite
//! `Through` parts backed by the test-only `test_live` device (`distance` in `m` with `min`/`max`/
//! `step`, and `motion` as `bool`). Covers `orbe open`, `orbe get`, `orbe set`, `.test`, viewer
//! `scene`/`frame` messages, and `viewer::answer`.

use std::path::{Path, PathBuf};

use orbe_session::viewer::{self, Feed};
use orbe_session::{Code, Command, Files, Live, reads};
use serde_json::json;

const SUPPLY_PART: &str = r#"{
  "format": 1,
  "pins": { "pos": [1], "neg": [2] },
  "model": {
    "kind": "voltage_source",
    "voltage": { "value": 5, "unit": "V", "source": "user" },
    "pins": { "p": "pos", "n": "neg" }
  }
}"#;

const RESISTOR_PART: &str = r#"{
  "format": 1,
  "pins": { "a": [1], "b": [2] },
  "model": {
    "kind": "resistor",
    "resistance": { "value": 10000, "unit": "ohm", "source": "user" },
    "ratings": { "power": null },
    "pins": { "a": "a", "b": "b" }
  }
}"#;

/// Declares `motion` BEFORE `distance` in `params` on purpose to verify that `reads` and viewer
/// `scene.params` sort by `Device::INPUTS` order (`distance`, `motion`).
const LEAF_SENSOR: &str = r#"{
  "format": 8,
  "part": "test-sensor",
  "version": "0.1.0",
  "title": "Test live sensor",
  "license": "MIT",
  "pins": { "VCC": [1], "GND": [2], "OUT0": [3], "OUT1": [4], "IN": [5] },
  "params": {
    "motion": { "bool": true, "default": false, "sets": "/motion", "live": true },
    "distance": { "unit": "m", "min": 0.02, "max": 4, "step": 0.01, "default": 0.5, "sets": "/distance", "live": true }
  },
  "model": {
    "kind": "test_live",
    "pins": { "VCC": "VCC", "GND": "GND", "OUT0": "OUT0", "OUT1": "OUT1", "IN": "IN" },
    "distance": { "value": 0.5, "unit": "m", "source": "user" },
    "motion": { "value": 0, "unit": "1", "source": "user" }
  }
}"#;

const MULTIBODY_SENSOR: &str = r#"{
  "format": 8,
  "part": "test-sensor-mb",
  "version": "0.1.0",
  "title": "Test multi-body sensor",
  "license": "MIT",
  "pins": { "VCC": [1], "GND": [2], "OUT0": [3], "OUT1": [4], "IN": [5] },
  "params": {
    "motion": { "bool": true, "default": false, "sets": "/u1/motion", "live": true },
    "distance": { "unit": "m", "min": 0.02, "max": 4, "step": 0.01, "default": "50cm", "sets": "/u1/distance", "live": true }
  },
  "model": {
    "u1": {
      "kind": "test_live",
      "pins": { "VCC": "VCC", "GND": "GND", "OUT0": "OUT0", "OUT1": "OUT1", "IN": "IN" },
      "distance": { "value": 0.5, "unit": "m", "source": "user" },
      "motion": { "value": 0, "unit": "1", "source": "user" }
    },
    "r0": {
      "kind": "resistor",
      "pins": { "a": "OUT0", "b": "GND" },
      "resistance": { "value": 10000, "unit": "ohm", "source": "user" },
      "ratings": { "power": null }
    }
  }
}"#;

const COMPOSITE_SENSOR: &str = r#"{
  "format": 8,
  "part": "test-sensor-mod",
  "version": "0.1.0",
  "title": "Test composite sensor module",
  "license": "MIT",
  "pins": {
    "VCC": "u1.VCC",
    "GND": "u1.GND",
    "OUT0": "u1.OUT0",
    "OUT1": "u1.OUT1",
    "IN": "u1.IN"
  },
  "params": {
    "motion": { "default": false },
    "distance": { "default": "50cm" }
  },
  "parts": {
    "u1": {
      "type": "./leaf.jsonc",
      "distance": { "param": "distance" },
      "motion": { "param": "motion" }
    }
  }
}"#;

const SCENE: &str = r#"{
  "format": 1,
  "parts": {
    "vcc": { "type": "./supply.jsonc" },
    "r0": { "type": "./resistor.jsonc" },
    "r1": { "type": "./resistor.jsonc" },
    "sensor": { "type": "./leaf.jsonc", "distance": "50cm", "motion": false },
    "mb": { "type": "./mb.jsonc", "distance": "50cm", "motion": false },
    "wrap": { "type": "./wrap.jsonc", "distance": "50cm", "motion": false }
  },
  "wires": [
    ["vcc.pos", "sensor.VCC"], ["vcc.neg", "sensor.GND"], ["vcc.neg", "sensor.IN"],
    ["sensor.OUT0", "r0.a"], ["r0.b", "vcc.neg"],
    ["vcc.pos", "mb.VCC"], ["vcc.neg", "mb.GND"], ["vcc.neg", "mb.IN"],
    ["vcc.pos", "wrap.VCC"], ["vcc.neg", "wrap.GND"], ["vcc.neg", "wrap.IN"],
    ["wrap.OUT0", "r1.a"], ["r1.b", "vcc.neg"]
  ],
  "ground": "vcc.neg"
}"#;

fn files() -> Files {
    Files::memory([
        ("scene.jsonc".to_string(), SCENE.as_bytes().to_vec()),
        ("supply.jsonc".to_string(), SUPPLY_PART.as_bytes().to_vec()),
        (
            "resistor.jsonc".to_string(),
            RESISTOR_PART.as_bytes().to_vec(),
        ),
        ("leaf.jsonc".to_string(), LEAF_SENSOR.as_bytes().to_vec()),
        ("mb.jsonc".to_string(), MULTIBODY_SENSOR.as_bytes().to_vec()),
        (
            "wrap.jsonc".to_string(),
            COMPOSITE_SENSOR.as_bytes().to_vec(),
        ),
    ])
}

fn command(line: &str) -> Command {
    Command::parse(line, Path::new("")).unwrap().unwrap()
}

fn opened() -> Live {
    let mut live = Live::new("sensor-test", files());
    let reply = live.run(&Command::Open(PathBuf::from("scene.jsonc")));
    assert!(reply.ok(), "{}", reply.text());
    live
}

fn ok(live: &mut Live, line: &str) -> String {
    let reply = live.run(&command(line));
    assert!(reply.ok(), "{line}: {}", reply.text());
    reply.text()
}

#[test]
fn set_get_and_device_response_for_leaf_multibody_and_composite() {
    let mut live = opened();
    ok(&mut live, "step 1ms");

    // Initial readings: 50cm -> 0.5 m, motion -> false, OUT0 -> low.
    assert_eq!(
        ok(&mut live, "get @sensor.distance"),
        "sensor.distance 0.5 m"
    );
    assert_eq!(ok(&mut live, "get @sensor.motion"), "sensor.motion false");
    assert_eq!(
        live.run(&command("get @sensor.motion")).json()["data"],
        json!({ "refs": ["sensor.motion"], "kind": "param", "value": false })
    );
    ok(&mut live, "expect @sensor.OUT0 < 1V");
    ok(&mut live, "expect @mb.OUT0 < 1V");
    ok(&mut live, "expect @wrap.OUT0 < 1V");

    // Stepping with no set leaves inputs untouched (inputs move only when set).
    ok(&mut live, "step 5ms");
    assert_eq!(
        ok(&mut live, "get @sensor.distance"),
        "sensor.distance 0.5 m"
    );
    assert_eq!(ok(&mut live, "get @sensor.motion"), "sensor.motion false");
    ok(&mut live, "expect @sensor.OUT0 < 1V");

    // Set distance with `cm` prefix and inclusive endpoints; TestLiveDevice drives OUT0 high only
    // when distance >= 1.0 m AND motion == true.
    assert_eq!(
        ok(&mut live, "set @sensor.distance 150cm"),
        "set sensor.distance to 1.5 m at t=6ms; reads show it after t=6ms"
    );
    ok(&mut live, "step 1ms");
    assert_eq!(
        ok(&mut live, "get @sensor.distance"),
        "sensor.distance 1.5 m"
    );
    ok(&mut live, "expect @sensor.OUT0 < 1V");

    let motion_reply = live.run(&command("set @sensor.motion true"));
    assert!(motion_reply.ok(), "{}", motion_reply.text());
    assert_eq!(
        motion_reply.text(),
        "set sensor.motion to true at t=7ms; reads show it after t=7ms"
    );
    assert_eq!(
        motion_reply.json()["data"],
        json!({ "refs": ["sensor.motion"], "value": true, "landed_ms": 7.0 })
    );
    ok(&mut live, "step 1ms");
    assert_eq!(ok(&mut live, "get @sensor.motion"), "sensor.motion true");
    ok(&mut live, "expect @sensor.OUT0 > 4V");

    // Inclusive min and max endpoints are both accepted.
    ok(&mut live, "set @sensor.distance 0.02");
    ok(&mut live, "step 1ms");
    assert_eq!(
        ok(&mut live, "get @sensor.distance"),
        "sensor.distance 0.02 m"
    );
    ok(&mut live, "expect @sensor.OUT0 < 1V");
    ok(&mut live, "set @sensor.distance 4m");
    ok(&mut live, "step 1ms");
    assert_eq!(ok(&mut live, "get @sensor.distance"), "sensor.distance 4 m");
    ok(&mut live, "expect @sensor.OUT0 > 4V");

    // Multi-body part and composite wrapper respond identically.
    ok(&mut live, "set @mb.distance 200cm");
    ok(&mut live, "set @mb.motion true");
    ok(&mut live, "set @wrap.distance 200cm");
    ok(&mut live, "set @wrap.motion true");
    ok(&mut live, "step 1ms");
    assert_eq!(ok(&mut live, "get @mb.distance"), "mb.distance 2 m");
    assert_eq!(ok(&mut live, "get @mb.motion"), "mb.motion true");
    ok(&mut live, "expect @mb.OUT0 > 4V");
    assert_eq!(ok(&mut live, "get @wrap.distance"), "wrap.distance 2 m");
    assert_eq!(ok(&mut live, "get @wrap.motion"), "wrap.motion true");
    ok(&mut live, "expect @wrap.OUT0 > 4V");
}

#[test]
fn gate3_refuses_out_of_range_and_bad_syntax_with_codes() {
    let mut live = opened();
    let refused = |live: &mut Live, line: &str| {
        let reply = live.run(&command(line));
        let error = reply
            .error
            .as_ref()
            .unwrap_or_else(|| panic!("{line} was accepted: {}", reply.text()));
        (error.code.clone(), error.message.clone())
    };

    let (code, msg) = refused(&mut live, "set @sensor.distance 1cm");
    assert_eq!(code, Code::Value);
    assert!(msg.contains("at least 0.02 m and at most 4 m"), "{msg}");

    let (code, msg) = refused(&mut live, "set @sensor.distance 5m");
    assert_eq!(code, Code::Value);
    assert!(msg.contains("at least 0.02 m and at most 4 m"), "{msg}");

    // Its `step` of 1 cm is the slider's, so a value between two of them is taken.
    ok(&mut live, "set @sensor.distance 0.025");

    let (code, _) = refused(&mut live, "set @sensor.distance far");
    assert_eq!(code, Code::Usage);

    let (code, msg) = refused(&mut live, "set @sensor.motion 1");
    assert_eq!(code, Code::Usage);
    assert!(msg.contains("takes true or false"), "{msg}");

    let (code, msg) = refused(&mut live, "set @sensor.motion yes");
    assert_eq!(code, Code::Usage);
    assert!(msg.contains("takes true or false"), "{msg}");
}

#[test]
fn reads_and_viewer_scene_order_by_device_inputs_and_deduplicate_composites() {
    let netlist = orbe_scene::read(&files(), Path::new("scene.jsonc")).unwrap();
    let reports = orbe_session::model_reports(&netlist.json, &netlist.blobs);
    let sensor_reads = reads(&netlist.refs, "sensor", &|e| {
        reports.get(e).cloned().unwrap_or_default()
    });
    assert_eq!(&sensor_reads.segments[..2], ["distance", "motion"]);
    let wrap_reads = reads(&netlist.refs, "wrap", &|e| {
        reports.get(e).cloned().unwrap_or_default()
    });
    assert_eq!(&wrap_reads.segments[..2], ["distance", "motion"]);

    let mut live = opened();
    let scene = live.scene().expect("scene message");
    assert_eq!(
        scene["params"],
        json!([
            { "ref": "@mb.distance", "unit": "m", "min": 0.02, "max": 4.0, "step": 0.01, "start": 0.5 },
            { "ref": "@mb.motion", "unit": "", "bool": true, "start": 0.0 },
            { "ref": "@sensor.distance", "unit": "m", "min": 0.02, "max": 4.0, "step": 0.01, "start": 0.5 },
            { "ref": "@sensor.motion", "unit": "", "bool": true, "start": 0.0 },
            { "ref": "@wrap.distance", "unit": "m", "min": 0.02, "max": 4.0, "step": 0.01, "start": 0.5 },
            { "ref": "@wrap.motion", "unit": "", "bool": true, "start": 0.0 },
        ])
    );

    let mut feed = Feed::default();
    let frame = &feed.now(&live, None)[0];
    assert_eq!(frame["params"], json!([0.5, 0.0, 0.5, 0.0, 0.5, 0.0]));

    // Viewer sets numeric and bool params via JSON commands and sees them immediately in frames.
    let (reply, msg) = viewer::answer(
        &mut live,
        r#"{"id": 1, "cmd": "set", "ref": "@wrap.distance", "value": 2.0}"#,
    );
    assert!(reply.ok(), "{}", reply.text());
    assert_eq!(msg["reply"]["ok"], true);
    let (reply, msg) = viewer::answer(
        &mut live,
        r#"{"id": 2, "cmd": "set", "ref": "@wrap.motion", "value": true}"#,
    );
    assert!(reply.ok(), "{}", reply.text());
    assert_eq!(msg["reply"]["ok"], true);

    let frame = &feed.now(&live, None)[0];
    assert_eq!(frame["params"], json!([0.5, 0.0, 0.5, 0.0, 2.0, 1.0]));

    // A value between two of the slider's steps is taken, and one out of range is refused.
    let (reply, _) = viewer::answer(
        &mut live,
        r#"{"id": 3, "cmd": "set", "ref": "@wrap.distance", "value": 2.005}"#,
    );
    assert!(reply.ok(), "{}", reply.text());
    let (reply, msg) = viewer::answer(
        &mut live,
        r#"{"id": 4, "cmd": "set", "ref": "@wrap.distance", "value": 5}"#,
    );
    assert!(!reply.ok());
    assert_eq!(msg["reply"]["error"]["code"], "value");
}

/// The catalog's tilt and reed switches follow a set, never a press, and a press says so.
#[test]
fn a_switch_that_senses_something_is_set_and_not_pressed() {
    let parts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../parts");
    let local = |id: &str| std::fs::read(parts.join(id).join("part.jsonc")).unwrap();
    let scene = r#"{
      "format": 1,
      "parts": {
        "vcc": { "type": "./supply.jsonc" },
        "r0": { "type": "./resistor.jsonc" },
        "r1": { "type": "./resistor.jsonc" },
        "reed": { "type": "./reed.jsonc" },
        "tilt": { "type": "./tilt.jsonc" }
      },
      "wires": [
        ["vcc.pos", "r0.a"], ["r0.b", "reed.a"], ["reed.b", "vcc.neg"],
        ["vcc.pos", "r1.a"], ["r1.b", "tilt.a"], ["tilt.b", "vcc.neg"]
      ],
      "ground": "vcc.neg"
    }"#;
    let files = Files::memory([
        ("scene.jsonc".to_string(), scene.as_bytes().to_vec()),
        ("supply.jsonc".to_string(), SUPPLY_PART.as_bytes().to_vec()),
        (
            "resistor.jsonc".to_string(),
            RESISTOR_PART.as_bytes().to_vec(),
        ),
        ("reed.jsonc".to_string(), local("reed-switch-14mm")),
        ("tilt.jsonc".to_string(), local("tilt-switch-sw520d")),
    ]);
    let mut live = Live::new("sensed-switches", files);
    let reply = live.run(&Command::Open(PathBuf::from("scene.jsonc")));
    assert!(reply.ok(), "{}", reply.text());

    ok(&mut live, "expect @reed.a > 4.9V");
    ok(&mut live, "expect @tilt.a < 0.1V");
    ok(&mut live, "set @reed.magnet true");
    ok(&mut live, "set @tilt.upright false");
    ok(&mut live, "step 20ms");
    ok(&mut live, "expect @reed.a < 0.1V");
    ok(&mut live, "expect @tilt.a > 4.9V");

    let refused = live.run(&command("press @reed"));
    assert_eq!(
        refused.error.as_ref().map(|e| e.code.clone()),
        Some(Code::WrongSetting)
    );
    let text = refused.text();
    assert!(text.contains("set @reed.magnet"), "{text}");
}

/// Each soil sensor in dry and in wet soil, both ends included, with the reading its card gives.
/// The capacitive one climbs for about 1 s after power-on, and the resistive one goes dry through
/// its 10 kohm feed, which asks little of the supply.
#[test]
fn the_soil_sensors_take_dry_and_wet_and_settle_as_the_real_ones() {
    let parts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../parts");
    let mut files = vec![(
        "scene.jsonc".to_string(),
        br#"{
          "format": 1,
          "parts": {
            "vcc": { "type": "./supply.jsonc" },
            "cap": { "type": "soil-moisture-capacitive", "moisture": 0 },
            "res": { "type": "soil-moisture-resistive", "moisture": 0.6 }
          },
          "wires": [
            ["vcc.pos", "cap.VCC"], ["cap.GND", "vcc.neg"],
            ["vcc.pos", "res.VCC"], ["res.GND", "vcc.neg"]
          ],
          "ground": "vcc.neg"
        }"#
        .to_vec(),
    )];
    files.push(("supply.jsonc".to_string(), SUPPLY_PART.as_bytes().to_vec()));
    for id in [
        "capacitor-0603",
        "diode-cd1206",
        "led-0603",
        "lm393-soic8",
        "resistor-0603",
        "soil-moisture-capacitive",
        "soil-moisture-capacitive-timer",
        "soil-moisture-resistive",
        "soil-moisture-resistive-probe",
        "trimmer-3362p",
        "xc6206-sot23",
    ] {
        let bytes = std::fs::read(parts.join(id).join("part.jsonc")).unwrap();
        files.push((format!("parts/{id}/part.jsonc"), bytes));
    }
    let mut live = Live::new("soil-sensors", Files::memory(files));
    let reply = live.run(&Command::Open(PathBuf::from("scene.jsonc")));
    assert!(reply.ok(), "{}", reply.text());

    ok(&mut live, "step 100ms");
    ok(&mut live, "expect @cap.AOUT < 1.2V");
    ok(&mut live, "step 1100ms");
    ok(&mut live, "expect @cap.AOUT > 2.7V");
    ok(&mut live, "expect @cap.AOUT < 2.9V");
    for (moisture, cap, res) in [("1", 1.3, 1.3), ("0", 2.75, 5.0)] {
        ok(&mut live, &format!("set @cap.moisture {moisture}"));
        ok(&mut live, &format!("set @res.moisture {moisture}"));
        if moisture == "0" {
            // The feed fills the board's 100 nF in about 1 ms, never at once.
            ok(&mut live, "step 200us");
            ok(&mut live, "expect @res.AO < 3V");
        }
        ok(&mut live, "step 6s");
        for (pin, volts) in [("cap.AOUT", cap), ("res.AO", res)] {
            ok(&mut live, &format!("expect @{pin} > {}V", volts - 0.06));
            ok(&mut live, &format!("expect @{pin} < {}V", volts + 0.06));
        }
    }
    ok(&mut live, "expect no diagnostics");
}

/// Each set of these six sensors on 5 V at its two ends, with the level its card gives.
#[test]
fn the_sensor_boards_answer_what_a_person_sets() {
    let parts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../parts");
    let boards = [
        ("water", "water-level-sensor"),
        ("touch", "touch-ttp223"),
        ("ir", "ir-obstacle-fc51"),
        ("flame", "flame-sensor-ky026"),
        ("sound", "sound-sensor-ky038"),
        ("gas", "gas-sensor-mq2"),
    ];
    let types: Vec<String> = boards
        .iter()
        .map(|(name, id)| format!(r#""{name}": {{ "type": "{id}" }}"#))
        .collect();
    let wires: Vec<String> = boards
        .iter()
        .map(|(name, _)| format!(r#"["vcc.pos", "{name}.VCC"], ["{name}.GND", "vcc.neg"]"#))
        .collect();
    let scene = format!(
        r#"{{ "format": 1, "parts": {{ "vcc": {{ "type": "./supply.jsonc" }}, {} }}, "wires": [{}], "ground": "vcc.neg" }}"#,
        types.join(", "),
        wires.join(", ")
    );
    let mut files = vec![
        ("scene.jsonc".to_string(), scene.into_bytes()),
        ("supply.jsonc".to_string(), SUPPLY_PART.as_bytes().to_vec()),
    ];
    let inner = [
        "capacitor-0603",
        "flame-sensor-ky026-eye",
        "gas-sensor-mq2-element",
        "ir-obstacle-fc51-eyes",
        "led-0603",
        "lm393-soic8",
        "npn-l8050-sot23",
        "resistor-0603",
        "sound-sensor-ky038-mic",
        "trimmer-3296w",
        "trimmer-3362p",
        "ttp223-sot23-6",
        "water-level-sensor-comb",
    ];
    for id in boards.iter().map(|(_, id)| *id).chain(inner) {
        let bytes = std::fs::read(parts.join(id).join("part.jsonc")).unwrap();
        files.push((format!("parts/{id}/part.jsonc"), bytes));
    }
    let mut live = Live::new("sensor-boards", Files::memory(files));
    let reply = live.run(&Command::Open(PathBuf::from("scene.jsonc")));
    assert!(reply.ok(), "{}", reply.text());

    // Dry, untouched, clear, dark, silent and in clean air.
    let rest = |live: &mut Live| {
        ok(live, "expect @water.S < 0.05V");
        ok(live, "expect @touch.SIG < 0.1V");
        ok(live, "expect @ir.OUT > 4.8V");
        ok(live, "expect @flame.AO > 4.9V");
        ok(live, "expect @flame.DO < 0.1V");
        ok(live, "expect @sound.DO < 0.1V");
        ok(live, "expect @sound.l2 off");
        ok(live, "expect @gas.AO > 0.95V");
        ok(live, "expect @gas.AO < 1.05V");
        ok(live, "expect @gas.DO > 4.8V");
    };
    ok(&mut live, "step 50ms");
    rest(&mut live);

    // A finger in the first half second does nothing yet.
    ok(&mut live, "set @touch.touched true");
    ok(&mut live, "step 300ms");
    ok(&mut live, "expect @touch.SIG < 0.1V");
    ok(&mut live, "set @touch.touched false");
    ok(&mut live, "step 3s");

    ok(&mut live, "set @water.water 1");
    ok(&mut live, "set @touch.touched true");
    ok(&mut live, "set @ir.obstacle true");
    ok(&mut live, "set @flame.flame 1");
    ok(&mut live, "set @gas.gas 1");
    ok(&mut live, "step 50ms");
    ok(&mut live, "expect @touch.SIG < 0.1V");
    ok(&mut live, "step 20ms");
    ok(&mut live, "expect @water.S > 3V");
    ok(&mut live, "expect @water.S < 3.2V");
    ok(&mut live, "expect @touch.SIG > 4.8V");
    ok(&mut live, "expect @ir.OUT < 0.3V");
    ok(&mut live, "expect @flame.AO < 1V");
    ok(&mut live, "expect @flame.DO > 4.8V");
    ok(&mut live, "expect @gas.AO > 3.9V");
    ok(&mut live, "expect @gas.AO < 4.1V");
    ok(&mut live, "expect @gas.DO < 0.3V");

    // DO pulses for as long as the sound lasts, which its LED shows as a dim light.
    ok(&mut live, "set @sound.loud true");
    ok(&mut live, "step 60ms");
    ok(&mut live, "expect @sound.l2 dim");
    ok(&mut live, "set @sound.loud false");
    for (name, key, zero) in [
        ("water", "water", "0"),
        ("touch", "touched", "false"),
        ("ir", "obstacle", "false"),
        ("flame", "flame", "0"),
        ("gas", "gas", "0"),
    ] {
        ok(&mut live, &format!("set @{name}.{key} {zero}"));
    }
    ok(&mut live, "step 100ms");
    rest(&mut live);
    ok(&mut live, "expect no diagnostics");
}
