//! `accepted_warnings` on a composite part names one warning code and one child pin, with a
//! reason. A wildcard and a leaf part are refused.

use std::collections::BTreeMap;

use orbe_scene::Diagnostic;

fn findings(text: &str) -> Vec<Diagnostic> {
    let mut files = BTreeMap::new();
    files.insert("part.jsonc".to_string(), text.as_bytes().to_vec());
    orbe_scene::part_findings("sample", &files)
}

#[test]
fn accepted_warnings_rejects_wildcards_and_leaf_parts() {
    // Wildcard in code or pin is rejected.
    let composite = |code: &str, pin: &str| {
        format!(
            r#"{{
  "format": 7,
  "part": "board",
  "version": "0.1.0",
  "title": "Board",
  "summary": "Composite test part.",
  "tags": ["test"],
  "license": "MIT OR Apache-2.0",
  "docs": {{}},
  "real": {{ "generic": true, "maker": null, "number": null, "datasheet": "test" }},
  "pins": {{ "VCC": [1], "GND": [2] }},
  "accepted_warnings": [
    {{ "code": "{code}", "pin": "{pin}", "why": "By board design." }}
  ],
  "parts": {{ "r1": {{ "type": "resistor-axial", "resistance": "1k" }} }},
  "wires": [["VCC", "r1.a"], ["GND", "r1.b"]]
}}"#
        )
    };
    let wild_code = findings(&composite("rating.*", "r1.a"));
    assert!(
        wild_code
            .iter()
            .any(|d| d.message.contains("not a single warning code")),
        "{wild_code:#?}"
    );
    let wild_pin = findings(&composite("rating.supply_low", "r1.*"));
    assert!(
        wild_pin.iter().any(|d| d.message.contains("wildcard")),
        "{wild_pin:#?}"
    );

    // Leaf part cannot declare accepted_warnings.
    let leaf = r#"{
  "format": 7,
  "part": "leaf",
  "version": "0.1.0",
  "title": "Leaf",
  "summary": "Leaf test part.",
  "tags": ["test"],
  "license": "MIT OR Apache-2.0",
  "docs": {},
  "real": { "generic": true, "maker": null, "number": null, "datasheet": "test" },
  "pins": { "a": [1], "b": [2] },
  "accepted_warnings": [
    { "code": "rating.supply_low", "pin": "u.VCC", "why": "Not allowed on a leaf." }
  ],
  "model": { "kind": "resistor", "resistance": { "value": 1000, "unit": "ohm", "source": "user" } }
}"#;
    let leaf_found = findings(leaf);
    assert!(
        leaf_found
            .iter()
            .any(|d| d.message.contains("composite part")),
        "{leaf_found:#?}"
    );
}
