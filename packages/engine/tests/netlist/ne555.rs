use orbe_engine::netlist::{self, Netlist};

use orbe_engine::diagnostic::Diagnostic;

/// One NE555 with every field, and `edit` applied to its JSON object.
fn chip(edit: impl FnOnce(&mut serde_json::Value)) -> Result<Netlist, Vec<Diagnostic>> {
    let value = |v: f64, unit: &str| serde_json::json!({ "value": v, "unit": unit });
    let mut part = serde_json::json!({
        "name": "u1",
        "kind": "ne555",
        "pins": {
            "gnd": "gnd", "trig": "thr", "out": "out", "reset": "vcc",
            "cont": "cont", "thres": "thr", "disch": "dis", "vcc": "vcc"
        },
        "ladder_resistance": value(5000.0, "ohm"),
        "reset_threshold": value(0.7, "V"),
        "discharge": {
            "on_resistance": value(18.75, "ohm"),
            "off_resistance": value(2.5e8, "ohm")
        },
        "supply_resistance": value(1875.0, "ohm"),
        "output": {
            "high_drop": value(0.9, "V"),
            "high_resistance": value(8.0, "ohm"),
            "low_drop": value(0.0, "V"),
            "low_resistance": value(16.0, "ohm")
        }
    });
    edit(&mut part);
    let document = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "op": {} },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "thr", "out", "cont", "dis"],
        "parts": [part]
    });
    netlist::parse(&serde_json::to_vec(&document).unwrap())
}

fn errors(edit: impl FnOnce(&mut serde_json::Value)) -> Vec<String> {
    chip(edit)
        .unwrap_err()
        .iter()
        .map(|d| serde_json::to_string(d).unwrap())
        .collect()
}

#[test]
fn a_negative_drop_is_non_negative_and_a_zero_resistance_is_positive() {
    let found = errors(|part| {
        part["output"]["low_drop"]["value"] = (-0.1).into();
        part["discharge"]["off_resistance"]["value"] = 0.0.into();
    });
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found.iter().any(|d| d.contains(
            r##""message":"#u1 output.low_drop is -0.1; it must not be negative","data":{"field":"output.low_drop","rule":"non_negative","value":-0.1}"##
        )),
        "{found:?}"
    );
    assert!(
        found.iter().any(|d| d.contains(
            r#""data":{"field":"discharge.off_resistance","rule":"positive","value":0.0}"#
        )),
        "{found:?}"
    );
}

#[test]
fn reset_threshold_must_be_positive_volts() {
    let found = errors(|part| {
        part["reset_threshold"]["value"] = 0.0.into();
        part["ladder_resistance"]["unit"] = "kohm".into();
    });
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found
            .iter()
            .any(|d| d.contains(r#""field":"reset_threshold","rule":"positive""#))
    );
    assert!(
        found
            .iter()
            .any(|d| d.contains(r#""expected":"ohm","field":"ladder_resistance","found":"kohm""#))
    );
}
