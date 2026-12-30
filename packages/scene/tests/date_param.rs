//! A param whose `unit` is `date`: the clock module's `time` in a scene.

use std::fs;

use orbe_scene::{Files, card, param_sentence};
use serde_json::Value;

use crate::common;

/// The scene's netlist with the module's settings `params`, or each finding's message and hint.
fn read(params: &str) -> Result<Value, Vec<String>> {
    let dir = tempfile::tempdir().unwrap();
    for id in ["ds3231-module", "battery-aa-4x"] {
        common::install_part(id, &dir.path().join("parts").join(id));
    }
    let scene = format!(
        r#"{{ "format": 4,
          "parts": {{ "bat": {{ "type": "battery-aa-4x" }}, "clock": {{ "type": "ds3231-module"{params} }} }},
          "wires": [["bat.pos", "clock.VCC"], ["bat.neg", "clock.GND"]], "ground": "bat.neg" }}"#
    );
    let path = dir.path().join("scene.jsonc");
    fs::write(&path, scene).unwrap();
    orbe_scene::read(&Files::disk(), &path)
        .map(|netlist| serde_json::from_str(&netlist.json).unwrap())
        .map_err(|found| {
            (found.iter())
                .map(|one| format!("{} {}", one.message, one.hint))
                .collect()
        })
}

fn clock(netlist: &Value) -> &Value {
    let parts = netlist["parts"].as_array().unwrap();
    parts.iter().find(|part| part["kind"] == "ds3231").unwrap()
}

#[test]
fn a_date_reaches_the_chip_as_seconds_and_none_leaves_it_new() {
    let set = read(r#", "time": "2026-03-14T09:26:00""#).unwrap();
    assert_eq!(clock(&set)["time"]["value"], 1_773_480_360);
    assert_eq!(clock(&set)["time"]["unit"], "s");
    assert_eq!(clock(&set)["eeprom"], true);
    let new = read("").unwrap();
    assert!(clock(&new)["time"].is_null(), "{new}");
}

#[test]
fn a_time_that_is_no_date_of_the_chip_is_refused_with_the_way_to_write_it() {
    for bad in [
        r#""2026-03-14T09:26:00Z""#,
        r#""2026-02-29T00:00:00""#,
        r#""1999-12-31T23:59:59""#,
        r#""2100-01-01T00:00:00""#,
        r#""09:26""#,
        "1773480360",
        r#"{ "value": 1773480360, "unit": "s", "source": "user" }"#,
    ] {
        let found = read(&format!(r#", "time": {bad}"#)).unwrap_err();
        assert_eq!(found.len(), 1, "{bad}: {found:?}");
        assert!(
            found[0].contains("is not a date and time from 2000 to 2099")
                && found[0].contains(r#"such as "2026-03-14T09:26:00", with no `Z`"#),
            "{bad}: {found:?}"
        );
    }
}

#[test]
fn a_card_says_how_to_write_a_date() {
    let card = card(&common::repo().join("parts"), "ds3231-module").unwrap();
    let time = card
        .params
        .iter()
        .find(|param| param.name == "time")
        .unwrap();
    assert_eq!(
        param_sentence(time),
        "a date and a time of day, such as `2026-03-14T09:26:00`, not set by default"
    );
}
