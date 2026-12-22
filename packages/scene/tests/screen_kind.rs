//! No part file may name an engine kind that only orbe's own tests use.
//! A part file may name a screen kind only when the part reader lists it, or in a build with
//! the preview gate open. `ili9341` and `gc9a01` stay in the engine for its own tests.

mod common;

use std::collections::BTreeMap;
use std::fs;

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

/// The screen kinds the engine draws that no launched part may name.
const UNLAUNCHED: [&str; 2] = ["ili9341", "gc9a01"];

#[cfg(not(feature = "preview"))]
#[test]
fn a_part_that_names_an_unlaunched_screen_is_refused() {
    for kind in UNLAUNCHED {
        let found = findings("panel", &panel(kind));
        assert_eq!(found.len(), 1, "{kind}: {found:#?}");
        assert_eq!(found[0].code, Code::EngineModel);
        assert_eq!(
            found[0].message,
            format!("the engine model `{kind}` is not in this orbe yet")
        );
        assert_eq!(found[0].hint, "a part in this orbe cannot name it");
    }
}

#[cfg(feature = "preview")]
#[test]
fn with_the_preview_gate_open_a_part_names_each_unlaunched_screen() {
    for kind in UNLAUNCHED {
        let found = findings("panel", &panel(kind));
        assert!(
            found.iter().all(|d| d.code != Code::EngineModel),
            "{kind}: {found:#?}"
        );
    }
}

#[test]
fn a_part_that_names_st7789_still_reads() {
    let text = fs::read_to_string(common::repo().join("parts/st7789-tft/part.jsonc")).unwrap();
    assert_eq!(findings("st7789-tft", &text), []);
}

#[test]
fn a_part_that_names_sh1106_reads() {
    let text =
        fs::read_to_string(common::repo().join("parts/sh1106-oled-132x64/part.jsonc")).unwrap();
    assert_eq!(findings("sh1106-oled-132x64", &text), []);
}
