//! Live sensor inputs: Gate 1 part validation, Gate 2 scene initial values, multi-body
//! `check_live`, composite `Through` live forwarding, the `c` prefix, and part card text.

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use orbe_scene::{Code, Diagnostic, Files, Literal, param_sentence};

fn part_findings(text: &str) -> Vec<Diagnostic> {
    let mut files = BTreeMap::new();
    files.insert("part.jsonc".to_string(), text.as_bytes().to_vec());
    orbe_scene::part_findings("sensor", &files)
}

const TEST_LIVE_LEAF: &str = r#"{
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

const TEST_LIVE_MULTIBODY: &str = r#"{
  "format": 8,
  "part": "test-sensor-mb",
  "version": "0.1.0",
  "title": "Test multi-body live sensor",
  "license": "MIT",
  "pins": { "VCC": [1], "GND": [2], "OUT0": [3], "OUT1": [4], "IN": [5] },
  "params": {
    "distance": { "unit": "m", "min": 0.02, "max": 4, "step": 0.01, "default": "50cm", "sets": "/u1/distance", "live": true },
    "motion": { "bool": true, "default": false, "sets": "/u1/motion", "live": true }
  },
  "model": {
    "u1": {
      "kind": "test_live",
      "pins": { "VCC": "VCC", "GND": "GND", "OUT0": "OUT0", "OUT1": "OUT1", "IN": "IN" },
      "distance": { "value": 0.5, "unit": "m", "source": "user" },
      "motion": { "value": 0, "unit": "1", "source": "user" }
    },
    "r_pull": {
      "kind": "resistor",
      "pins": { "a": "OUT0", "b": "GND" },
      "resistance": { "value": 10000, "unit": "ohm", "source": "user" },
      "ratings": { "power": null }
    }
  }
}"#;

const TEST_LIVE_COMPOSITE: &str = r#"{
  "format": 8,
  "part": "test-sensor-module",
  "version": "0.1.0",
  "title": "Test live sensor module",
  "license": "MIT",
  "pins": {
    "VCC": "u1.VCC",
    "GND": "u1.GND",
    "OUT0": "u1.OUT0",
    "OUT1": "u1.OUT1",
    "IN": "u1.IN"
  },
  "params": {
    "distance": { "default": "50cm" },
    "motion": { "default": false }
  },
  "parts": {
    "u1": {
      "type": "./leaf.jsonc",
      "distance": { "param": "distance" },
      "motion": { "param": "motion" }
    }
  }
}"#;

const SUPPLY_PART: &str = r#"{
  "format": 1,
  "pins": { "pos": [1], "neg": [2] },
  "model": {
    "kind": "voltage_source",
    "voltage": { "value": 5, "unit": "V", "source": "user" },
    "pins": { "p": "pos", "n": "neg" }
  }
}"#;

#[test]
fn gate1_refuses_bad_bounds_step_bool_defaults_and_live_targets() {
    let text = r#"{
      "format": 8,
      "part": "bad-sensor",
      "version": "0.1.0",
      "title": "Bad sensor",
      "license": "MIT",
      "pins": { "VCC": [1], "GND": [2], "OUT0": [3], "OUT1": [4], "IN": [5] },
      "params": {
        "clash": { "unit": "m", "min": 0.1, "min_exclusive": 0.1, "max": 2, "max_exclusive": 2, "default": 1, "sets": "/u1/distance" },
        "inverted": { "unit": "m", "min": 4, "max": 1, "default": 2, "sets": "/u1/distance" },
        "flat_live": { "unit": "m", "min": 1, "max": 1, "default": 1, "sets": "/u1/distance", "live": true },
        "zero_step": { "unit": "m", "min": 0.02, "max": 4, "step": 0, "default": 0.5, "sets": "/u1/distance" },
        "off_step_default": { "unit": "m", "min": 0.02, "max": 4, "step": 0.01, "default": 0.025, "sets": "/u1/distance", "live": true },
        "null_live": { "unit": "m", "min": 0.02, "max": 4, "default": null, "sets": "/u1/distance", "live": true },
        "bad_bool_key": { "bool": false, "default": "yes", "sets": "/u1/motion", "live": true },
        "bad_live_field": { "unit": "m", "min": 0.02, "max": 4, "default": 0.5, "sets": "/u1/bogus", "live": true },
        "non_live_body": { "unit": "ohm", "min": 1, "max": 1000, "default": 100, "sets": "/r1/resistance", "live": true }
      },
      "model": {
        "u1": {
          "kind": "test_live",
          "pins": { "VCC": "VCC", "GND": "GND", "OUT0": "OUT0", "OUT1": "OUT1", "IN": "IN" },
          "distance": { "value": 0.5, "unit": "m", "source": "user" },
          "motion": { "value": 0, "unit": "1", "source": "user" }
        },
        "r1": {
          "kind": "resistor",
          "pins": { "a": "OUT0", "b": "GND" },
          "resistance": { "value": 100, "unit": "ohm", "source": "user" }
        }
      }
    }"#;
    let found = part_findings(text);
    let messages: Vec<&str> = found.iter().map(|d| d.message.as_str()).collect();
    for needle in [
        "param `clash` cannot set both `min` and `min_exclusive`",
        "param `clash` cannot set both `max` and `max_exclusive`",
        "param `inverted`: lower bound 4 must be less than upper bound 1",
        "param `flat_live`: lower bound 1 must be less than upper bound 1",
        "param `zero_step`: `step` must be greater than 0",
        "param `off_step_default` default: 0.025 is not a step of 0.01 m from 0.02 m",
        "param `null_live`: a live param cannot have \"default\": null",
        "param `bad_bool_key`: `bool` must be true",
        "param `bad_bool_key` default: expected true or false, found a string",
        "param `bad_live_field`: the engine changes only `/u1/distance`, `/u1/motion`, `/u1/angle` of a `test_live` while a session runs",
        "param `non_live_body`: the engine changes no field of a `resistor` while a session runs",
    ] {
        assert!(
            messages.iter().any(|m| m.contains(needle)),
            "missing `{needle}` in {messages:#?}"
        );
    }
}

#[test]
fn gate2_validates_scene_initial_values_and_forwards_composite_live_params() {
    let valid_scene = r#"{
      "format": 1,
      "parts": {
        "vcc": { "type": "./supply.jsonc" },
        "leaf": { "type": "./leaf.jsonc", "distance": "50cm", "motion": true },
        "mb": { "type": "./mb.jsonc", "distance": "0.02", "motion": false },
        "wrap": { "type": "./wrap.jsonc", "distance": "4m", "motion": true }
      },
      "wires": [
        ["vcc.pos", "leaf.VCC"], ["vcc.neg", "leaf.GND"], ["vcc.neg", "leaf.IN"],
        ["vcc.pos", "mb.VCC"], ["vcc.neg", "mb.GND"], ["vcc.neg", "mb.IN"],
        ["vcc.pos", "wrap.VCC"], ["vcc.neg", "wrap.GND"], ["vcc.neg", "wrap.IN"]
      ],
      "ground": "vcc.neg"
    }"#;
    let files = Files::memory([
        ("scene.jsonc", valid_scene.as_bytes().to_vec()),
        ("supply.jsonc", SUPPLY_PART.as_bytes().to_vec()),
        ("leaf.jsonc", TEST_LIVE_LEAF.as_bytes().to_vec()),
        ("mb.jsonc", TEST_LIVE_MULTIBODY.as_bytes().to_vec()),
        ("wrap.jsonc", TEST_LIVE_COMPOSITE.as_bytes().to_vec()),
    ]);
    let netlist = orbe_scene::read(&files, Path::new("scene.jsonc"))
        .unwrap_or_else(|errs| panic!("expected valid scene, got {errs:#?}"));

    // Multi-body live params map to their named engine body and Device::INPUTS indices.
    let mb = &netlist.refs.parts["mb"];
    assert_eq!(mb.params["distance"].engine.as_deref(), Some("mb__u1"));
    assert_eq!(mb.params["distance"].field.as_deref(), Some("distance"));
    assert_eq!(mb.params["distance"].input_index, Some(0));
    assert_eq!(mb.params["distance"].min, Some(0.02));
    assert_eq!(mb.params["distance"].max, Some(4.0));
    assert_eq!(mb.params["distance"].step, Some(0.01));
    assert_eq!(mb.params["motion"].engine.as_deref(), Some("mb__u1"));
    assert_eq!(mb.params["motion"].field.as_deref(), Some("motion"));
    assert_eq!(mb.params["motion"].input_index, Some(1));
    assert!(mb.params["motion"].is_bool);

    // Composite `Through` params forward live metadata onto the outer composite part.
    let wrap = &netlist.refs.parts["wrap"];
    assert_eq!(wrap.params["distance"].engine.as_deref(), Some("wrap__u1"));
    assert_eq!(wrap.params["distance"].field.as_deref(), Some("distance"));
    assert_eq!(wrap.params["distance"].input_index, Some(0));
    assert!(wrap.params["distance"].live);
    assert_eq!(wrap.params["motion"].engine.as_deref(), Some("wrap__u1"));
    assert_eq!(wrap.params["motion"].field.as_deref(), Some("motion"));
    assert_eq!(wrap.params["motion"].input_index, Some(1));
    assert!(wrap.params["motion"].is_bool);

    // Gate 2 refusals: out of range, off step, non-bool.
    let bad_scene = r#"{
      "format": 1,
      "parts": {
        "vcc": { "type": "./supply.jsonc" },
        "a": { "type": "./leaf.jsonc", "distance": "1cm", "motion": "yes" },
        "b": { "type": "./leaf.jsonc", "distance": "0.025", "motion": false }
      },
      "wires": [
        ["vcc.pos", "a.VCC"], ["vcc.neg", "a.GND"], ["vcc.neg", "a.IN"],
        ["vcc.pos", "b.VCC"], ["vcc.neg", "b.GND"], ["vcc.neg", "b.IN"]
      ],
      "ground": "vcc.neg"
    }"#;
    let bad_files = Files::memory([
        ("scene.jsonc", bad_scene.as_bytes().to_vec()),
        ("supply.jsonc", SUPPLY_PART.as_bytes().to_vec()),
        ("leaf.jsonc", TEST_LIVE_LEAF.as_bytes().to_vec()),
    ]);
    let errs = match orbe_scene::read(&bad_files, Path::new("scene.jsonc")) {
        Ok(_) => panic!("expected bad scene to fail"),
        Err(errs) => errs,
    };
    let messages: Vec<&str> = errs.iter().map(|d| d.message.as_str()).collect();
    assert!(
        messages.iter().any(|m| m.contains(
            "`a.distance`: 1cm is out of range; it must be at least 0.02 m and at most 4 m"
        )),
        "{messages:#?}"
    );
    assert!(
        messages
            .iter()
            .any(|m| m.contains("`a.motion`: expected true or false, found a string")),
        "{messages:#?}"
    );
    assert!(
        messages
            .iter()
            .any(|m| m.contains("`b.distance`: 0.025 is not a step of 0.01 m from 0.02 m")),
        "{messages:#?}"
    );
}

#[test]
fn card_and_param_sentence_show_range_step_unit_and_bool() {
    let mut parts: BTreeMap<String, BTreeMap<String, Vec<u8>>> = BTreeMap::new();
    let imu = r#"{
      "format": 8,
      "part": "test-imu",
      "version": "0.1.0",
      "title": "Test IMU",
      "license": "MIT",
      "pins": { "VCC": [1], "GND": [2], "OUT0": [3], "OUT1": [4], "IN": [5] },
      "params": {
        "distance": { "unit": "m", "min": 0.02, "max": 4, "step": 0.01, "default": 0.5, "sets": "/distance", "live": true },
        "motion": { "bool": true, "default": false, "sets": "/motion", "live": true },
        "accel_z": { "unit": "g", "min": -16, "max": 16, "step": 0.01, "default": 1, "sets": "/distance" },
        "gyro_z": { "unit": "deg/s", "min": -250, "max": 250, "step": 0.5, "default": 0, "sets": "/motion" }
      },
      "model": {
        "kind": "test_live",
        "pins": { "VCC": "VCC", "GND": "GND", "OUT0": "OUT0", "OUT1": "OUT1", "IN": "IN" },
        "distance": { "value": 0.5, "unit": "m", "source": "user" },
        "motion": { "value": 0, "unit": "1", "source": "user" }
      }
    }"#;
    parts.insert(
        "test-imu".into(),
        BTreeMap::from([("part.jsonc".into(), imu.as_bytes().to_vec())]),
    );
    let cards = orbe_scene::cards(&parts).expect("cards built");
    let c = cards
        .iter()
        .find(|c| c.name == "test-imu")
        .expect("card built");

    let dist = c.params.iter().find(|p| p.name == "distance").unwrap();
    assert_eq!(dist.unit.as_deref(), Some("m"));
    assert_eq!(dist.min, Some(Literal::Number("0.02".into())));
    assert_eq!(dist.max, Some(Literal::Number("4".into())));
    assert_eq!(dist.step, Some(Literal::Number("0.01".into())));
    assert!(dist.live);
    assert_eq!(
        param_sentence(dist),
        "a value in m from 0.02 to 4 m, step 0.01 m, 0.5 m by default, and `set` changes it while a session runs"
    );

    let motion = c.params.iter().find(|p| p.name == "motion").unwrap();
    assert!(motion.is_bool);
    assert_eq!(motion.default, Some(Some(Literal::Bool(false))));
    assert!(motion.live);
    assert_eq!(
        param_sentence(motion),
        "true or false, false by default, and `set` changes it while a session runs"
    );

    let accel = c.params.iter().find(|p| p.name == "accel_z").unwrap();
    assert_eq!(
        param_sentence(accel),
        "a value in g from -16 to 16 g, step 0.01 g, 1 g by default"
    );

    let gyro = c.params.iter().find(|p| p.name == "gyro_z").unwrap();
    assert_eq!(
        param_sentence(gyro),
        "a value in deg/s from -250 to 250 deg/s, step 0.5 deg/s, 0 deg/s by default"
    );
}

/// The `c` prefix reads on every part, whatever its `format` says, since a format names the
/// file's shape only.
#[test]
fn the_c_prefix_reads_on_a_part_of_any_format() {
    let pot = r#"{
      "format": 1,
      "part": "pot",
      "version": "0.1.0",
      "title": "Pot",
      "license": "MIT",
      "pins": { "a": [1], "wiper": [2], "b": [3] },
      "params": {
        "resistance": { "unit": "ohm", "default": 10000, "min_exclusive": 0, "sets": "/resistance" },
        "position": { "unit": "1", "default": 0.5, "min_exclusive": 0, "max_exclusive": 1, "sets": "/position", "live": true }
      },
      "model": {
        "kind": "potentiometer",
        "pins": { "a": "a", "wiper": "wiper", "b": "b" },
        "resistance": { "value": 10000, "unit": "ohm", "source": "user" },
        "position": { "value": 0.5, "unit": "1", "source": "user" }
      }
    }"#;
    let scene = r#"{
      "format": 1,
      "parts": {
        "vcc": { "type": "./supply.jsonc" },
        "pot": { "type": "./pot.jsonc", "resistance": "1000000cohm", "position": "50c" },
        "sensor": { "type": "./leaf.jsonc", "distance": "50cm" }
      },
      "wires": [
        ["vcc.pos", "pot.a"], ["vcc.neg", "pot.b"],
        ["vcc.pos", "sensor.VCC"], ["vcc.neg", "sensor.GND"], ["vcc.neg", "sensor.IN"]
      ],
      "ground": "vcc.neg"
    }"#;
    let files = Files::memory([
        ("scene.jsonc", scene.as_bytes().to_vec()),
        ("supply.jsonc", SUPPLY_PART.as_bytes().to_vec()),
        ("pot.jsonc", pot.as_bytes().to_vec()),
        ("leaf.jsonc", TEST_LIVE_LEAF.as_bytes().to_vec()),
    ]);
    if let Err(errs) = orbe_scene::read(&files, Path::new("scene.jsonc")) {
        panic!("the `c` prefix on a format 1 part was refused: {errs:#?}");
    }
    if let Err(errs) = orbe_scene::scene_parts(&files, Path::new("scene.jsonc")) {
        panic!("scene_parts refused the `c` prefix on a format 1 part: {errs:#?}");
    }
}

#[test]
fn gate1_refuses_step_that_does_not_divide_range() {
    let sensor = |param: &str, min: &str, max: &str, step: &str, default: &str| {
        format!(
            r#"{{
  "format": 8,
  "part": "step-sensor",
  "version": "0.1.0",
  "title": "Step sensor",
  "license": "MIT",
  "pins": {{ "VCC": [1], "GND": [2], "OUT0": [3], "OUT1": [4], "IN": [5] }},
  "params": {{
    "{param}": {{ "unit": "m", "min": {min}, "max": {max}, "step": {step}, "default": {default}, "sets": "/distance", "live": true }}
  }},
  "model": {{
    "kind": "test_live",
    "pins": {{ "VCC": "VCC", "GND": "GND", "OUT0": "OUT0", "OUT1": "OUT1", "IN": "IN" }},
    "distance": {{ "value": 0.5, "unit": "m", "source": "user" }},
    "motion": {{ "value": 0, "unit": "1", "source": "user" }}
  }}
}}"#
        )
    };

    for (param, step) in [
        ("indivisible", "0.3"),
        ("oversized", "2"),
        ("huge", "10000000000"),
    ] {
        let found = part_findings(&sensor(param, "0.1", "0.9", step, "0.1"));
        assert_eq!(found.len(), 1, "step {step}: {found:#?}");
        let diag = &found[0];
        assert_eq!(diag.code, Code::Param);
        assert!(
            diag.message.contains(&format!("param `{param}`"))
                && diag.message.contains("0.1")
                && diag.message.contains("0.9")
                && diag.message.contains(step),
            "expected refusal naming `{param}`, min 0.1, max 0.9, step {step}; got {}",
            diag.message
        );
    }

    let ok = part_findings(&sensor("distance", "0.02", "4", "0.01", "0.5"));
    assert!(ok.is_empty(), "0.02..4 step 0.01 must stay valid: {ok:#?}");

    // Every one of the 798 on-grid values of 0.02..4 step 0.01 (399 in m, 399 in cm) passes.
    let mut accepted = 0usize;
    for cm in 2..=400 {
        let meters = format!("{:.2}", f64::from(cm) / 100.0);
        let value_m = orbe_scene::parse_quantity(&meters, "m").unwrap();
        assert!(
            orbe_scene::on_step(value_m, 0.02, 0.01),
            "{meters}m off step"
        );
        accepted += 1;

        let centis = format!("{cm}cm");
        let value_cm = orbe_scene::parse_quantity(&centis, "m").unwrap();
        assert!(
            orbe_scene::on_step(value_cm, 0.02, 0.01),
            "{centis} off step"
        );
        accepted += 1;
    }
    assert_eq!(accepted, 798);
}
