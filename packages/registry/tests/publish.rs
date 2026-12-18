//! A release publishes its tree onto the records the site stores. A stored record keeps its
//! bytes and its `orbe`, and a new one names the lowest orbe that reads what it uses.

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use common::{put, record};
use orbe_registry::{Registry, build, publish, read_output, unbumped};
use serde_json::Value;

/// A part that uses what `lamp` uses, with another param name.
const TWIN: &str = r#"{
  "format": 1,
  "part": "twin",
  "version": "1.0.0",
  "title": "Twin",
  "license": "MIT",
  "pins": { "a": [1], "b": [2] },
  "params": { "r": { "unit": "ohm", "default": "470", "min_exclusive": 0, "sets": "/resistance" } },
  "model": { "kind": "resistor", "ratings": { "power": null } }
}
"#;

/// A part whose model kind no stored record uses.
const GLOW: &str = r#"{
  "format": 1,
  "part": "glow",
  "version": "1.0.0",
  "title": "Glow",
  "license": "MIT",
  "pins": { "pos": [1], "neg": [2] },
  "params": { "voltage": { "unit": "V", "default": "5", "sets": "/voltage" } },
  "model": { "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" } }
}
"#;

fn source(manifest: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "registry.jsonc", manifest);
    for (path, text) in files {
        put(dir.path(), path, text);
    }
    dir
}

fn built(dir: &Path) -> Registry {
    build(dir).unwrap()
}

/// What the site stores after the first release, `0.13.0`, publishes `third_party()`.
fn first() -> Registry {
    let src = common::third_party();
    read_output(publish(None, &built(src.path()), "0.13.0").unwrap()).unwrap()
}

fn rows(output: &BTreeMap<String, Vec<u8>>) -> Vec<Value> {
    let index: Value = serde_json::from_slice(&output["index.json"]).unwrap();
    index["items"].as_array().unwrap().clone()
}

fn row(output: &BTreeMap<String, Vec<u8>>, name: &str, version: &str) -> Value {
    rows(output)
        .into_iter()
        .find(|row| row["name"] == name && row["version"] == version)
        .unwrap_or_else(|| panic!("no row {name}@{version}"))
}

#[test]
fn a_fresh_catalog_names_the_release_on_every_row() {
    let stored = first();
    for row in rows(&stored.output) {
        assert_eq!(row["orbe"], "0.13.0", "{row}");
    }
    assert!(stored.output.contains_key("item.schema.json"));
    assert!(stored.output.contains_key("index.schema.json"));
}

#[test]
fn a_stored_record_keeps_its_bytes_and_its_orbe() {
    let stored = first();
    let kept = stored.output["lamp@1.2.0.json"].clone();
    // The record is written another way now, as when the renderer changes.
    let src = common::third_party();
    let mut tree = built(src.path());
    tree.output
        .insert("lamp@1.2.0.json".into(), b"{ \"changed\": true }".to_vec());
    let merged = publish(Some(&stored), &tree, "0.14.0").unwrap();
    assert_eq!(merged["lamp@1.2.0.json"], kept);
    assert_eq!(row(&merged, "lamp", "1.2.0")["orbe"], "0.13.0");
    assert_eq!(row(&merged, "lamp-demo", "0.1.0")["orbe"], "0.13.0");
}

#[test]
fn a_new_record_needs_the_oldest_orbe_that_reads_what_it_uses() {
    let stored = first();
    let src = source(
        common::MANIFEST,
        &[
            ("parts/twin/part.jsonc", TWIN),
            ("parts/glow/part.jsonc", GLOW),
        ],
    );
    let merged = publish(Some(&stored), &built(src.path()), "0.14.0").unwrap();
    assert_eq!(row(&merged, "twin", "1.0.0")["orbe"], "0.13.0");
    assert_eq!(row(&merged, "glow", "1.0.0")["orbe"], "0.14.0");
    assert_eq!(record(&merged, "glow@1.0.0")["title"], "Glow");
    // An item the tree no longer has stays served.
    assert_eq!(row(&merged, "lamp", "1.2.0")["orbe"], "0.13.0");
    assert!(merged.contains_key("lamp-demo@0.1.0.json"));
}

#[test]
fn a_new_format_or_key_needs_the_release() {
    let stored = first();
    for (what, edit) in [
        ("format", TWIN.replace("\"format\": 1", "\"format\": 2")),
        (
            "key",
            TWIN.replace("\"power\": null", "\"power\": null, \"voltage\": null"),
        ),
    ] {
        let src = source(common::MANIFEST, &[("parts/twin/part.jsonc", &edit)]);
        let merged = publish(Some(&stored), &built(src.path()), "0.14.0").unwrap();
        assert_eq!(row(&merged, "twin", "1.0.0")["orbe"], "0.14.0", "{what}");
    }
}

#[test]
fn a_part_needs_the_orbe_every_part_inside_it_needs() {
    let stored = first();
    // Both sort before glow, so the release lists each before the part it is built from.
    let src = source(
        common::MANIFEST,
        &[
            ("parts/lamp/part.jsonc", common::LAMP),
            ("parts/glow/part.jsonc", GLOW),
            (
                "parts/a-pair/part.jsonc",
                r#"{ "format": 1, "part": "a-pair", "version": "0.1.0", "title": "A pair", "license": "MIT", "uses": { "glow": "1.0.0" }, "parts": { "g": { "type": "glow" } } }"#,
            ),
            (
                "parts/a-box/part.jsonc",
                r#"{ "format": 1, "part": "a-box", "version": "0.1.0", "title": "A box", "license": "MIT", "uses": { "a-pair": "0.1.0" }, "parts": { "inner": { "type": "a-pair" } } }"#,
            ),
            (
                "parts/a-lamp/part.jsonc",
                r#"{ "format": 1, "part": "a-lamp", "version": "0.1.0", "title": "A lamp", "license": "MIT", "uses": { "lamp": "1.2.0" }, "parts": { "inner": { "type": "lamp" } } }"#,
            ),
        ],
    );
    let merged = publish(Some(&stored), &built(src.path()), "0.14.0").unwrap();
    assert_eq!(row(&merged, "glow", "1.0.0")["orbe"], "0.14.0");
    assert_eq!(row(&merged, "a-pair", "0.1.0")["orbe"], "0.14.0");
    assert_eq!(row(&merged, "a-box", "0.1.0")["orbe"], "0.14.0");
    // A composite of a stored part uses `parts`, which no stored part does, so it needs the
    // release too.
    assert_eq!(row(&merged, "a-lamp", "0.1.0")["orbe"], "0.14.0");
}

#[test]
fn a_row_takes_listed_from_the_tree() {
    let stored = first();
    let src = common::third_party();
    put(
        src.path(),
        "registry.jsonc",
        r#"{ "format": 1, "name": "@acme", "unlisted": ["lamp"] }"#,
    );
    let merged = publish(Some(&stored), &built(src.path()), "0.14.0").unwrap();
    assert_eq!(row(&merged, "lamp", "1.2.0")["listed"], Value::Bool(false));
    assert!(row(&merged, "lamp-demo", "0.1.0").get("listed").is_none());
}

#[test]
fn a_release_that_is_not_three_numbers_is_refused() {
    let src = common::third_party();
    let error = publish(None, &built(src.path()), "next").unwrap_err();
    assert!(
        error.to_string().contains("`next` is not an orbe version"),
        "{error}"
    );
}

#[test]
fn a_changed_item_at_a_stored_version_is_named() {
    let stored = first();
    let same = common::third_party();
    assert!(unbumped(&stored, &built(same.path())).is_empty());

    let edited = common::third_party();
    put(
        edited.path(),
        "parts/lamp/part.jsonc",
        &common::LAMP.replace("\"title\": \"Lamp\"", "\"title\": \"Brighter lamp\""),
    );
    let lines = unbumped(&stored, &built(edited.path()));
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with("`lamp` 1.2.0 has other files than the published record"),
        "{lines:?}"
    );
    assert!(
        lines[0].contains("raise the version in parts/lamp/part.jsonc"),
        "{lines:?}"
    );

    // A raised part version changes the Block's parts, so the Block needs a new version too.
    let raised = common::third_party();
    put(
        raised.path(),
        "parts/lamp/part.jsonc",
        &common::LAMP
            .replace("\"version\": \"1.2.0\"", "\"version\": \"1.3.0\"")
            .replace("\"title\": \"Lamp\"", "\"title\": \"Brighter lamp\""),
    );
    let lines = unbumped(&stored, &built(raised.path()));
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with("`lamp-demo` 0.1.0 has other dependencies than the published record"),
        "{lines:?}"
    );
    assert!(
        lines[0].contains("blocks/lamp-demo/block.jsonc"),
        "{lines:?}"
    );
}

/// A record that carries a control character in its text, or a Block that lists a file a Block
/// does not ship, such as a folder of its own part, does not read, so the site never serves it.
#[cfg(not(feature = "preview"))]
#[test]
fn a_built_record_a_client_would_refuse_is_not_published() {
    use orbe_registry::{Error, read_built};

    type Edit = fn(&mut Value);
    let cases: [(&str, Edit, &str); 3] = [
        (
            "lamp@1.2.0",
            |record| {
                record["title"] = "Lamp\u{1b}[2J".into();
            },
            "holds a control character in `title`",
        ),
        (
            "lamp-demo@0.1.0",
            |record| {
                let mut file = record["files"][0].clone();
                file["path"] = ".mcp.json".into();
                record["files"].as_array_mut().unwrap().push(file);
            },
            "lists `.mcp.json`, and a Block ships only",
        ),
        (
            "lamp-demo@0.1.0",
            |record| {
                let mut file = record["files"][0].clone();
                file["path"] = "case/case.glb".into();
                record["files"].as_array_mut().unwrap().push(file);
            },
            "lists `case/case.glb`, and a Block ships only",
        ),
    ];
    for (address, edit, says) in cases {
        let src = common::third_party();
        let out = src.path().join("out");
        build(src.path()).unwrap().write(&out).unwrap();
        let path = out.join(format!("{address}.json"));
        let mut record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        edit(&mut record);
        std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        let message = match read_built(&out) {
            Err(Error::Invalid(message)) => message,
            Err(other) => panic!("{address}: {other}"),
            Ok(_) => panic!("{address}: read"),
        };
        assert!(
            message.starts_with(&format!("{address}.json {says}")),
            "{message}"
        );
    }
}
