//! `partText` on a part's record says what `orbe part` prints for its params and ratings, which is
//! what the site's part page shows.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use orbe_scene::{Folder, cards};
use orbe_wasm::part_lines;
use serde_json::{Value, json};

fn folder(dir: &Path, prefix: &str, files: &mut Folder) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if path.is_dir() {
            folder(&path, &format!("{prefix}{name}/"), files);
        } else {
            files.insert(format!("{prefix}{name}"), fs::read(&path).unwrap());
        }
    }
}

/// The text `partText` gives for the catalog part `id`, from its card's params and ratings,
/// which a record carries as they are.
fn lines(id: &str) -> Value {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../parts")
        .join(id);
    let mut files = Folder::new();
    folder(&dir, "", &mut files);
    let built = cards(&BTreeMap::from([(id.to_string(), files)])).unwrap();
    let card = built.iter().find(|card| card.name == id).unwrap();
    let record = json!({ "params": card.params, "ratings": card.ratings });
    serde_json::from_str(&part_lines(&record.to_string()).unwrap()).unwrap()
}

#[test]
fn a_bool_a_range_and_a_live_param_read_as_orbe_part_prints_them() {
    let hc_sr501 = lines("hc-sr501");
    assert_eq!(
        hc_sr501["params"],
        json!([
            "true or false, false by default, and `set` changes it while a session runs",
            "true or false, true by default",
            "a value in s from 5 to 300 s, 5 s by default",
            "a value in s from 0 to 60 s, 60 s by default",
        ])
    );
    assert_eq!(
        lines("hc-sr04")["params"],
        json!([
            "a value in m from 0 to 10 m, step 0.01 m, 1 m by default, and `set` changes it while a session runs"
        ])
    );
}

#[test]
fn a_rating_says_how_the_sheet_means_it() {
    let led = lines("led-5mm");
    assert_eq!(
        led["ratings"][0],
        ", mean with a 1 ms time constant, peak 160 mA"
    );
    // The sheet gives no pulse rating for power, so its time constant is an estimate.
    assert_eq!(
        led["ratings"][1],
        ", mean with a 10.2 ms est. time constant"
    );
    assert_eq!(
        lines("thermistor-ntc-10k")["ratings"][0],
        ", mean with a 15 s time constant (characterized load)"
    );
}

#[test]
fn a_rating_with_a_typical_value_gives_it_first() {
    let ratings = lines("hc-sr501")["ratings"].clone();
    assert!(
        ratings
            .as_array()
            .unwrap()
            .contains(&json!(", typical 4.5 V est.")),
        "{ratings}"
    );
}

#[test]
fn a_record_from_before_bool_and_ranges_still_reads() {
    let record = json!({
        "params": [{ "name": "resistance", "unit": "ohm", "required": true, "above": 0, "example": 220 }],
        "ratings": [{ "name": "power", "value": 0.25, "unit": "W" }],
        "notSimulated": [],
    });
    let text: Value = serde_json::from_str(&part_lines(&record.to_string()).unwrap()).unwrap();
    assert_eq!(
        text,
        json!({ "params": ["a value in ohm above 0, required, example 220 ohm"], "ratings": [""] })
    );
}

#[test]
fn a_null_default_reads_as_not_set_by_default() {
    assert_eq!(
        lines("tactile-switch-6mm")["params"][0],
        "a value in s, not set by default"
    );
    let record = json!({
        "params": [
            { "name": "initial", "unit": "V", "default": null },
            { "name": "resistance", "unit": "ohm", "required": true, "above": 0, "example": 220 },
        ],
        "ratings": [],
    });
    let text: Value = serde_json::from_str(&part_lines(&record.to_string()).unwrap()).unwrap();
    assert_eq!(
        text["params"],
        json!([
            "a value in V, not set by default",
            "a value in ohm above 0, required, example 220 ohm",
        ])
    );
}

#[test]
fn a_record_whose_params_do_not_read_is_refused() {
    let error = part_lines(r#"{"params": 3, "ratings": []}"#).unwrap_err();
    assert!(error.starts_with("params: "), "{error}");
}
