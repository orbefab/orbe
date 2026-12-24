//! A composite part's joint that follows a child's param, as `"by": "x.position"`, and moves a
//! child's node, as `"node": "sw/cap"`: what the viewer gets, and what the reader refuses.

use std::path::Path;

use orbe_scene::Files;
use serde_json::{Value, json};

const SUPPLY: &str = r#"{
  "format": 1,
  "pins": { "pos": [1], "neg": [2] },
  "model": {
    "kind": "voltage_source",
    "voltage": { "value": 5, "unit": "V", "source": "user" },
    "pins": { "p": "pos", "n": "neg" }
  }
}"#;

const POT: &str = r#"{
  "format": 8,
  "pins": { "a": [1], "wiper": [2], "b": [3] },
  "params": {
    "position": { "unit": "1", "default": 0.5, "min_exclusive": 0, "max_exclusive": 1, "sets": "/position", "live": true }
  },
  "model": {
    "kind": "potentiometer",
    "resistance": { "value": 10000, "unit": "ohm", "source": "user" }
  }
}"#;

const SWITCH: &str = r#"{
  "format": 8,
  "pins": { "a": [1], "b": [2] },
  "params": { "bounce": { "unit": "s", "default": null, "sets": "/bounce/window" } },
  "model": {
    "kind": "switch",
    "on_resistance": { "value": 0.1, "unit": "ohm", "source": "user" },
    "off_resistance": { "value": 1e8, "unit": "ohm", "source": "user" },
    "initial": "open",
    "events": [],
    "bounce": null
  }
}"#;

const SCENE: &str = r#"{
  "format": 1,
  "parts": {
    "vcc": { "type": "./supply.jsonc" },
    "joy": { "type": "./stick.jsonc", "x": 0.9 }
  },
  "wires": [["vcc.pos", "joy.VCC"], ["vcc.neg", "joy.GND"]],
  "ground": "vcc.neg"
}"#;

/// A stick module whose `joints` are `joints`, in part format `format`.
fn stick(format: u32, joints: &str) -> String {
    format!(
        r#"{{
  "format": {format},
  "params": {{ "x": {{ "default": 0.5 }} }},
  "parts": {{
    "x": {{ "type": "./pot.jsonc", "position": {{ "param": "x" }} }},
    "sw": {{ "type": "./switch.jsonc" }}
  }},
  "wires": [["GND", "x.a"], ["VCC", "x.b"], ["OUT", "x.wiper"], ["OUT", "sw.a"], ["GND", "sw.b"]],
  "pins": {{ "GND": [1], "VCC": [2], "OUT": [3] }},
  "joints": {joints}
}}"#
    )
}

fn files(stick: &str) -> Files {
    Files::memory([
        ("scene.jsonc", SCENE.as_bytes().to_vec()),
        ("supply.jsonc", SUPPLY.as_bytes().to_vec()),
        ("pot.jsonc", POT.as_bytes().to_vec()),
        ("switch.jsonc", SWITCH.as_bytes().to_vec()),
        ("stick.jsonc", stick.as_bytes().to_vec()),
    ])
}

fn messages(stick: &str) -> Vec<String> {
    match orbe_scene::view(&files(stick), Path::new("scene.jsonc")) {
        Ok(_) => panic!("expected the reader to refuse the stick"),
        Err(found) => found.into_iter().map(|d| d.message).collect(),
    }
}

const TILT: &str = r#"{
  "tilt_x": { "node": "sw/cap", "turn": [0, 1, 0], "range": { "value": 46, "unit": "deg", "source": "user" }, "by": "x.position" }
}"#;

#[test]
fn a_joint_follows_a_childs_param_with_its_bounds_and_names_the_childs_node() {
    let view = orbe_scene::view(&files(&stick(8, TILT)), Path::new("scene.jsonc"))
        .unwrap_or_else(|found| panic!("{found:#?}"));
    let view = serde_json::to_value(&view).unwrap();
    let (_, part) = view["parts"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, part)| !part["joints"].as_object().unwrap().is_empty())
        .expect("a part with joints");
    assert_eq!(
        part["joints"],
        json!({
            "tilt_x": {
                "node": "sw/cap",
                "turn": [0.0, 1.0, 0.0],
                "range": 46.0,
                "by": { "param": "x.position", "min": 0.0, "max": 1.0 }
            }
        })
    );
    let joy = view["instances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "joy")
        .unwrap();
    let x: &Value = joy["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "x")
        .unwrap();
    assert_eq!(
        x["params"],
        json!({ "position": 0.9 }),
        "the value the viewer poses it at"
    );
}

#[test]
fn a_joint_follows_only_a_bounded_param_of_a_child_the_part_holds() {
    let joints = r#"{
      "a": { "node": "lid/cap", "turn": [0, 1, 0], "range": { "value": 46, "unit": "deg", "source": "user" }, "by": "y.position" },
      "b": { "node": "sw/cap", "turn": [0, 1, 0], "range": { "value": 46, "unit": "deg", "source": "user" }, "by": "x.angle" },
      "c": { "node": "sw/cap", "turn": [0, 1, 0], "range": { "value": 46, "unit": "deg", "source": "user" }, "by": "sw.bounce" },
      "d": { "node": "sw/cap/top", "turn": [0, 1, 0], "range": { "value": 46, "unit": "deg", "source": "user" } }
    }"#;
    let found = messages(&stick(8, joints));
    for want in [
        "joint `a` names `y`, which is not one of this part's `parts`",
        "joint `a` names `lid`, which is not one of this part's `parts`",
        "joint `b` follows `x.angle`, and `x` is a pot.jsonc with no param `angle`",
        "joint `c` follows `sw.bounce`, which is not a bounded number",
        "joint `d` names a node of a child one level down, as \"<child>/<node>\"",
    ] {
        assert!(found.iter().any(|m| m == want), "{want}\n{found:#?}");
    }
}

#[test]
fn a_joint_springs_back_only_to_the_middle_of_a_param_s_range() {
    let joint = |rest: &str| {
        format!(
            r#"{{ "tilt": {{ "node": "sw/cap", "turn": [0, 1, 0], "range": {{ "value": 46, "unit": "deg", "source": "user" }}, "spring": true{rest} }} }}"#
        )
    };
    let view = orbe_scene::view(
        &files(&stick(14, &joint(r#", "by": "x.position""#))),
        Path::new("scene.jsonc"),
    )
    .unwrap_or_else(|found| panic!("{found:#?}"));
    let view = serde_json::to_value(&view).unwrap();
    let sprung = |part: &Value| part["joints"]["tilt"]["spring"] == json!(true);
    assert!(view["parts"].as_object().unwrap().values().any(sprung));
}

#[test]
fn a_joint_no_hand_moves_does_not_spring_back() {
    let joint = |way: &str, rest: &str| {
        let (axis, unit) = if way == "turn" {
            ("[0, 1, 0]", "deg")
        } else {
            ("[0, 0, 1]", "m")
        };
        format!(
            r#"{{ "tilt": {{ "node": "sw/cap", "{way}": {axis}, "range": {{ "value": 0.001, "unit": "{unit}", "source": "user" }}{rest} }} }}"#
        )
    };
    let read = |joints: &str, pot: &str| -> Vec<String> {
        let files = Files::memory([
            ("scene.jsonc", SCENE.as_bytes().to_vec()),
            ("supply.jsonc", SUPPLY.as_bytes().to_vec()),
            ("pot.jsonc", pot.as_bytes().to_vec()),
            ("switch.jsonc", SWITCH.as_bytes().to_vec()),
            ("stick.jsonc", stick(14, joints).into_bytes()),
        ]);
        match orbe_scene::view(&files, Path::new("scene.jsonc")) {
            Ok(_) => Vec::new(),
            Err(found) => found.into_iter().map(|d| d.message).collect(),
        }
    };
    let want = "joint `tilt` springs back when a hand lets go, so it turns between two ends by a live param";
    let fixed = POT.replace(r#", "live": true"#, "");
    for (way, rest, pot) in [
        ("turn", r#", "spring": true"#, POT),
        (
            "turn",
            r#", "by": "x.position", "continuous": true, "spring": true"#,
            POT,
        ),
        ("slide", r#", "by": "x.position", "spring": true"#, POT),
        ("turn", r#", "by": "x.position", "spring": true"#, &fixed),
    ] {
        assert_eq!(read(&joint(way, rest), pot), [want], "{way}{rest}");
    }
    // A joint may say it has no spring, whatever moves it.
    for rest in [
        r#", "spring": false"#,
        r#", "by": "x.position", "continuous": true, "spring": false"#,
    ] {
        assert_eq!(read(&joint("turn", rest), POT), [""; 0], "{rest}");
    }
}

#[test]
fn a_continuous_joint_follows_a_childs_param_with_no_bounds() {
    let joints = r#"{
      "spin": { "node": "sw/cap", "turn": [0, 0, 1], "range": { "value": 18, "unit": "deg", "source": "user" }, "by": "sw.bounce", "continuous": true }
    }"#;
    let view = orbe_scene::view(&files(&stick(8, joints)), Path::new("scene.jsonc"))
        .unwrap_or_else(|found| panic!("{found:#?}"));
    let view = serde_json::to_value(&view).unwrap();
    let (_, part) = view["parts"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, part)| !part["joints"].as_object().unwrap().is_empty())
        .expect("a part with joints");
    assert_eq!(
        part["joints"]["spin"],
        json!({
            "node": "sw/cap",
            "turn": [0.0, 0.0, 1.0],
            "range": 18.0,
            "by": { "param": "sw.bounce", "min": 0.0, "max": 0.0 },
            "continuous": true
        })
    );
}

#[test]
fn a_continuous_joint_follows_a_param_the_part_hands_to_a_child() {
    let joints = r#"{
      "spin": { "node": "sw/cap", "turn": [0, 0, 1], "range": { "value": 18, "unit": "deg", "source": "user" }, "by": "x", "continuous": true }
    }"#;
    let view = orbe_scene::view(&files(&stick(11, joints)), Path::new("scene.jsonc"))
        .unwrap_or_else(|found| panic!("{found:#?}"));
    let view = serde_json::to_value(&view).unwrap();
    let (_, part) = view["parts"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, part)| !part["joints"].as_object().unwrap().is_empty())
        .expect("a part with joints");
    assert_eq!(
        part["joints"]["spin"],
        json!({
            "node": "sw/cap",
            "turn": [0.0, 0.0, 1.0],
            "range": 18.0,
            "by": { "param": "x", "min": 0.0, "max": 0.0 },
            "continuous": true
        })
    );
}

#[test]
fn a_joint_with_ends_does_not_follow_a_param_the_part_hands_to_a_child() {
    let joints = r#"{
      "tilt": { "node": "sw/cap", "turn": [0, 1, 0], "range": { "value": 46, "unit": "deg", "source": "user" }, "by": "x" }
    }"#;
    let found = messages(&stick(11, joints));
    let want = "joint `tilt` follows param `x`, which is not a bounded number";
    assert!(found.iter().any(|m| m == want), "{want}\n{found:#?}");
}
