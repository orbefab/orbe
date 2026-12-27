//! What an `sd_card` takes in the netlist: its size, its image, its write time and `inserted`.

use orbe_engine::blob::{Blobs, Role, Sha256};
use orbe_engine::netlist;
use serde_json::{Value, json};

fn document(fields: Value) -> Vec<u8> {
    let volts = |value: f64| json!({ "value": value, "unit": "V" });
    let ohm = json!({ "value": 50.0, "unit": "ohm" });
    let mut card = json!({
        "name": "sd", "kind": "sd_card",
        "pins": { "VCC": "vcc", "GND": "gnd", "CS": "vcc", "SCLK": "gnd", "DI": "gnd", "DO": "do" },
        "output": { "high_drop": volts(0.0), "high_resistance": ohm,
                    "low_drop": volts(0.0), "low_resistance": ohm },
        "input_threshold": { "low": { "value": 0.25, "unit": "1" },
                             "high": { "value": 0.625, "unit": "1" } },
        "blocks": 1024,
    });
    let given = fields.as_object().unwrap().clone();
    card.as_object_mut().unwrap().extend(given);
    let doc = json!({
        "version": 1, "seed": 0,
        "analysis": { "transient": { "stop_ps": 1000, "max_step_ps": 1000, "grid_ps": 1000 } },
        "ground": "gnd", "nets": ["gnd", "vcc", "do"],
        "parts": [
            { "name": "v1", "kind": "voltage_source", "pins": { "p": "vcc", "n": "gnd" },
              "voltage": volts(3.3) },
            card
        ]
    });
    serde_json::to_vec(&doc).unwrap()
}

/// The code, and the field or the blob's part, of each refusal.
fn refused(fields: Value) -> Vec<(String, String)> {
    let Err(found) = netlist::parse(&document(fields)) else {
        return Vec::new();
    };
    let row = |d: &orbe_engine::diagnostic::Diagnostic| {
        let data = &serde_json::to_value(d).unwrap()["data"];
        let field = data["field"].as_str().unwrap_or_default().to_string();
        (d.code().to_string(), field)
    };
    found.iter().map(row).collect()
}

#[test]
fn each_field_has_its_bounds() {
    let ps = |value: f64| json!({ "write_time": { "value": value, "unit": "ps" } });
    for fields in [
        json!({}),
        json!({ "blocks": 67_108_864 }),
        ps(1.0),
        ps(5e11),
        json!({ "inserted": { "value": 0, "unit": "1" } }),
    ] {
        assert_eq!(refused(fields.clone()), [], "{fields}");
    }
    let image = |bytes: u64| json!({ "sha256": "0".repeat(64), "bytes": bytes });
    for (fields, field) in [
        (json!({ "blocks": 0 }), "blocks"),
        (json!({ "blocks": 1025 }), "blocks"),
        (json!({ "blocks": 67_109_888 }), "blocks"),
        (ps(0.0), "write_time"),
        (ps(1.5), "write_time"),
        (ps(5e11 + 1.0), "write_time"),
        (
            json!({ "inserted": { "value": 2, "unit": "1" } }),
            "inserted",
        ),
    ] {
        let expected = [("netlist.value".to_string(), field.to_string())];
        assert_eq!(refused(fields.clone()), expected, "{fields}");
    }
    let found = refused(json!({ "image": image(1024 * 512 + 1) }));
    assert!(
        found.contains(&("netlist.value".into(), "blocks".into())),
        "{found:?}"
    );
    assert!(
        found.iter().any(|(code, _)| code == "netlist.blob"),
        "{found:?}"
    );
}

/// The netlist and the run folder's manifest name the image a card came with.
#[test]
fn a_card_carries_its_image() {
    let bytes = b"first".to_vec();
    let sha256 = Sha256::of(&bytes);
    let mut blobs = Blobs::new();
    blobs.insert(sha256, bytes.into());
    let image = json!({ "image": { "sha256": sha256.to_string(), "bytes": 5 } });
    let document = document(image);
    assert_eq!(netlist::blob_names(&document), [sha256]);
    let netlist = netlist::parse_with(&document, &blobs).unwrap();
    let roles: Vec<Role> = netlist.blobs().map(|blob| blob.role).collect();
    assert_eq!(roles, [Role::Card]);
}
