//! No part file may name an engine kind that only orbe's own tests use.
//! A part file may name a screen kind only when the part reader lists it, or in a build with
//! the preview gate open. `ili9341`, `gc9a01`, `h_bridge`, `cst9217`, `qmi8658`, `axp2101` and
//! `co5300` stay in the engine for its own tests.

use std::collections::BTreeMap;

use orbe_scene::{Code, Diagnostic};

fn findings(id: &str, text: &str) -> Vec<Diagnostic> {
    let mut files = BTreeMap::new();
    files.insert("part.jsonc".to_string(), text.as_bytes().to_vec());
    orbe_scene::part_findings(id, &files)
}

fn panel(kind: &str) -> String {
    format!(
        r#"{{
  "format": 12,
  "part": "panel",
  "version": "0.1.0",
  "title": "Panel",
  "license": "MIT",
  "pins": {{}},
  "model": {{ "kind": "{kind}" }},
  "readings": {{ "screen": {{ "of": "screen" }} }}
}}"#
    )
}

#[test]
fn a_part_that_names_a_replay_is_refused() {
    for kind in ["spi_replay", "pulses_replay"] {
        for model in [
            format!(r#"{{ "kind": "{kind}" }}"#),
            format!(r#"{{ "host": {{ "kind": "{kind}" }} }}"#),
        ] {
            let text = panel("x").replace(r#"{ "kind": "x" }"#, &model);
            let found = findings("panel", &text);
            let refused: Vec<_> = found
                .iter()
                .filter(|d| d.code == Code::EngineModel)
                .map(|d| (d.message.clone(), d.hint.as_str()))
                .collect();
            assert_eq!(
                refused,
                [(
                    format!(
                        "the engine model `{kind}` is for orbe's own tests, and a part file cannot name it"
                    ),
                    "give the part the engine model of what it is"
                )],
                "{found:#?}"
            );
        }
    }
}

/// A geared motor waits for the parts that use it.
#[test]
fn a_gear_ratio_is_refused_until_it_launches() {
    let motor =
        r#"{ "kind": "dc_motor", "gear_ratio": { "value": 48.0, "unit": "1", "source": "user" } }"#;
    let text = panel("x").replace(r#"{ "kind": "x" }"#, motor);
    let refused: Vec<_> = (findings("panel", &text).iter())
        .filter(|found| found.code == Code::EngineModel)
        .map(|found| found.message.clone())
        .collect();
    let want = "the engine model `dc_motor` has no key `gear_ratio` in this orbe yet";
    let want: &[&str] = if cfg!(feature = "preview") {
        &[]
    } else {
        &[want]
    };
    assert_eq!(refused, want);
}

/// A kind this orbe lacks is most often a typing slip, and else one a newer orbe has.
#[test]
fn a_kind_this_orbe_lacks_lists_the_kinds_there_are() {
    let found = findings("panel", &panel("ssd1307"));
    let unknown = (found.iter().find(|d| d.code == Code::EngineModel))
        .unwrap_or_else(|| panic!("{found:#?}"));
    let this = env!("CARGO_PKG_VERSION");
    assert_eq!(
        unknown.message,
        format!("orbe {this} has no engine model `ssd1307`")
    );
    let listed = unknown
        .hint
        .strip_prefix("the engine models there are, nearest first: ssd1306, ")
        .and_then(|rest| rest.strip_suffix(". a newer orbe may have it"))
        .unwrap_or_else(|| panic!("{}", unknown.hint));
    let listed: Vec<&str> = listed.split(", ").collect();
    assert!(listed.contains(&"resistor"), "{listed:?}");
    for kept in ["spi_replay", "pulses_replay"] {
        assert!(!listed.contains(&kept), "{listed:?}");
    }

    // A part that says which orbe it needs gets that version, when this one is older.
    let needs = |version: &str| {
        let text = panel("ssd1307").replace(
            "\"license\"",
            &format!("\"orbe\": \"{version}\", \"license\""),
        );
        findings("panel", &text).remove(0).hint
    };
    assert_eq!(needs("9.0.0"), "this part needs orbe 9.0.0. install it");
    assert!(needs(this).starts_with("the engine models there are"));
}

/// The engine kinds that no launched part may name.
const UNLAUNCHED: [&str; 7] = [
    "ili9341", "gc9a01", "h_bridge", "cst9217", "qmi8658", "axp2101", "co5300",
];

#[cfg(not(feature = "preview"))]
#[test]
fn a_part_that_names_an_unlaunched_kind_is_refused() {
    for kind in UNLAUNCHED {
        let mut found = findings("panel", &panel(kind));
        // The panel's `screen` reading is one more finding on a kind with no screen.
        found.retain(|found| found.code == Code::EngineModel);
        assert_eq!(found.len(), 1, "{kind}: {found:#?}");
        assert_eq!(
            found[0].message,
            format!("the engine model `{kind}` is not in this orbe yet")
        );
        assert_eq!(found[0].hint, "a part in this orbe cannot name it");
    }
}

#[cfg(feature = "preview")]
#[test]
fn with_the_preview_gate_open_a_part_names_each_unlaunched_kind() {
    for kind in UNLAUNCHED {
        let found = findings("panel", &panel(kind));
        assert!(
            found.iter().all(|d| d.code != Code::EngineModel),
            "{kind}: {found:#?}"
        );
    }
}
