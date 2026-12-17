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
        json!({ "ref": "@sensor.motion", "kind": "param", "value": false })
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
        json!({ "ref": "@sensor.motion", "value": true, "landed_ms": 7.0 })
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
    assert_eq!(
        ok(&mut live, "get @sensor.distance"),
        "sensor.distance 4 m"
    );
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
fn gate3_refuses_out_of_range_off_step_and_bad_syntax_with_codes() {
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

    let (code, msg) = refused(&mut live, "set @sensor.distance 0.025");
    assert_eq!(code, Code::Value);
    assert!(
        msg.contains("moves in steps of 0.01 m from 0.02 m"),
        "{msg}"
    );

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

    // Viewer off-step refusal returns `value` code.
    let (reply, msg) = viewer::answer(
        &mut live,
        r#"{"id": 3, "cmd": "set", "ref": "@wrap.distance", "value": 2.005}"#,
    );
    assert!(!reply.ok());
    assert_eq!(msg["reply"]["error"]["code"], "value");
}

#[test]
fn dot_test_runner_steers_sensor_live_inputs_end_to_end() {
    let script = "\
open scene.jsonc
step 1ms
expect @sensor.OUT0 < 1V
set @sensor.distance 150cm
set @sensor.motion true
step 1ms
expect @sensor.OUT0 > 4V
set @sensor.motion false
step 1ms
expect @sensor.OUT0 < 1V
";
    let report = orbe_session::test::run(files(), Path::new("sensor.test"), script, Path::new(""));
    assert!(
        report.failure().is_none(),
        "{:?}",
        report.failure().map(|f| &f.text)
    );
}

/// A project with the joystick's axis pot as its own part in format 7, before format 8 read
/// a prefix on a unit of 1.
fn format_7_pot() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let parts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../parts/joystick-ky023-pot");
    let text = std::fs::read_to_string(parts.join("part.jsonc"))
        .unwrap()
        .replacen("\"format\": 14,", "\"format\": 7,", 1)
        .replace("\"estimate\":", "\"closed_form\":");
    std::fs::create_dir_all(dir.path().join("pot")).unwrap();
    std::fs::write(dir.path().join("pot/part.jsonc"), text).unwrap();
    std::fs::write(
        dir.path().join("scene.jsonc"),
        r#"{ "format": 4, "parts": { "joy": { "type": "./pot" } }, "nets": { "GND": "joy.a" }, "ground": "joy.a" }"#,
    )
    .unwrap();
    dir
}

#[test]
fn centi_prefix_is_refused_before_format_8_and_accepted_on_format_8() {
    let project = format_7_pot();
    let root = project.path();
    let scene = root.join("scene.jsonc");

    // `orbe set @joy.position 90c` on a part before format 8 is refused, while a plain number
    // still works.
    let mut live = Live::new("joystick-centi", Files::disk());
    let open = live.run(&Command::Open(scene.clone()));
    assert!(open.ok(), "{}", open.text());

    let refused = live.run(&command("set @joy.position 90c"));
    let err = refused.error.as_ref().unwrap_or_else(|| {
        panic!(
            "expected `90c` on a format 7 pot to fail: {}",
            refused.text()
        )
    });
    assert_eq!(err.code, Code::Usage);
    assert!(
        err.message.contains("`c` is not a prefix or unit of 1"),
        "{}",
        err.message
    );

    // Viewer `set` with `"90c"` is refused the same way.
    let (v_reply, v_msg) = viewer::answer(
        &mut live,
        r#"{"id": 1, "cmd": "set", "ref": "@joy.position", "value": "90c"}"#,
    );
    assert!(!v_reply.ok(), "viewer set `90c` on a format 7 pot must fail");
    assert_eq!(v_msg["reply"]["error"]["code"], "usage");
    assert!(
        v_msg["reply"]["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("`c` is not a prefix or unit of 1"),
        "{v_msg}"
    );

    // A plain value still succeeds.
    assert!(live.run(&command("set @joy.position 0.9")).ok());

    // `.test` runner refuses `set @joy.position 90c` too.
    let report = orbe_session::test::run(
        Files::disk(),
        &root.join("tests/centi.test"),
        "open scene.jsonc\nset @joy.position 90c\n",
        root,
    );
    let failure = report
        .failure()
        .expect("expected `.test` to refuse `90c` on a format 7 pot");
    let test_err = failure
        .reply
        .error
        .as_ref()
        .expect("failed `.test` line carries an error");
    assert_eq!(test_err.code, Code::Usage);
    assert!(
        test_err
            .message
            .contains("`c` is not a prefix or unit of 1"),
        "{}",
        failure.reply.text()
    );

    // Format-8 sensor still accepts `cm` via `set`, viewer `set`, and `.test`.
    let mut sensor = opened();
    assert_eq!(
        ok(&mut sensor, "set @sensor.distance 150cm"),
        "set sensor.distance to 1.5 m at t=0.000000001ms; reads show it after t=0.000000001ms"
    );
    let (v_ok, _) = viewer::answer(
        &mut sensor,
        r#"{"id": 2, "cmd": "set", "ref": "@sensor.distance", "value": "200cm"}"#,
    );
    assert!(v_ok.ok(), "{}", v_ok.text());
}
