//! A release publishes its tree onto the records the site stores. A stored record keeps its
//! bytes and its `orbe`, and a new one needs the release, or what a record it uses needs if
//! that is newer.

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use common::{put, record};
use orbe_registry::{Notices, Registry, build, publish, read_output, unbumped};
use serde_json::Value;

/// A part that uses only keys, kinds and units `lamp` uses, with another param name.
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

/// A part with a model kind of its own.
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
    read_output(publish(None, &built(src.path()), "0.13.0", &Notices::new()).unwrap()).unwrap()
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

/// Makes the stored `lamp` row name `orbe`, newer than the release, as a hand fix to the store
/// might.
fn lamp_needs(stored: &mut Registry, orbe: &str) {
    let mut index: Value = serde_json::from_slice(&stored.output["index.json"]).unwrap();
    for row in index["items"].as_array_mut().unwrap() {
        if row["name"] == "lamp" {
            row["orbe"] = orbe.into();
        }
    }
    stored
        .output
        .insert("index.json".into(), serde_json::to_vec(&index).unwrap());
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
    let merged = publish(Some(&stored), &tree, "0.14.0", &Notices::new()).unwrap();
    assert_eq!(merged["lamp@1.2.0.json"], kept);
    assert_eq!(row(&merged, "lamp", "1.2.0")["orbe"], "0.13.0");
    assert_eq!(row(&merged, "lamp-demo", "0.1.0")["orbe"], "0.13.0");
}

#[test]
fn a_new_or_raised_record_needs_the_release() {
    let stored = first();
    let src = common::third_party();
    put(
        src.path(),
        "parts/lamp/part.jsonc",
        &common::LAMP
            .replace("\"version\": \"1.2.0\"", "\"version\": \"1.3.0\"")
            .replace("\"title\": \"Lamp\"", "\"title\": \"Brighter lamp\""),
    );
    put(src.path(), "parts/glow/part.jsonc", GLOW);
    let merged = publish(Some(&stored), &built(src.path()), "0.14.0", &Notices::new()).unwrap();
    assert_eq!(row(&merged, "lamp", "1.3.0")["orbe"], "0.14.0");
    assert_eq!(row(&merged, "glow", "1.0.0")["orbe"], "0.14.0");
    assert_eq!(record(&merged, "glow@1.0.0")["title"], "Glow");
    assert_eq!(record(&merged, "lamp@1.3.0")["title"], "Brighter lamp");
    // The version the release raised from stays served as published.
    assert_eq!(row(&merged, "lamp", "1.2.0")["orbe"], "0.13.0");
    assert_eq!(record(&merged, "lamp@1.2.0")["title"], "Lamp");
}

/// A new record needs the release even when an older orbe reads every key, kind and unit it
/// uses. Publishing does not guess from what a record holds.
#[test]
fn a_record_an_older_orbe_could_read_still_needs_the_release() {
    let stored = first();
    let src = source(
        common::MANIFEST,
        &[
            ("parts/twin/part.jsonc", TWIN),
            (
                "parts/lamp-copy/part.jsonc",
                &common::LAMP.replace("\"part\": \"lamp\"", "\"part\": \"lamp-copy\""),
            ),
        ],
    );
    let merged = publish(Some(&stored), &built(src.path()), "0.14.0", &Notices::new()).unwrap();
    assert_eq!(row(&merged, "twin", "1.0.0")["orbe"], "0.14.0");
    assert_eq!(row(&merged, "lamp-copy", "1.2.0")["orbe"], "0.14.0");
    // An item the tree no longer has stays served.
    assert_eq!(row(&merged, "lamp", "1.2.0")["orbe"], "0.13.0");
    assert!(merged.contains_key("lamp-demo@0.1.0.json"));
}

#[test]
fn a_part_needs_the_orbe_every_part_inside_it_needs() {
    let mut stored = first();
    lamp_needs(&mut stored, "0.20.0");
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
    let merged = publish(Some(&stored), &built(src.path()), "0.14.0", &Notices::new()).unwrap();
    assert_eq!(row(&merged, "glow", "1.0.0")["orbe"], "0.14.0");
    assert_eq!(row(&merged, "a-pair", "0.1.0")["orbe"], "0.14.0");
    assert_eq!(row(&merged, "a-box", "0.1.0")["orbe"], "0.14.0");
    assert_eq!(row(&merged, "a-lamp", "0.1.0")["orbe"], "0.20.0");
    assert_eq!(row(&merged, "lamp", "1.2.0")["orbe"], "0.20.0");
}

/// A Block needs at least what each part it uses needs.
#[test]
fn a_block_needs_the_orbe_its_parts_need() {
    let stored = first();
    let src = common::third_party();
    put(
        src.path(),
        "parts/lamp/part.jsonc",
        &common::LAMP.replace("\"version\": \"1.2.0\"", "\"version\": \"1.3.0\""),
    );
    put(
        src.path(),
        "blocks/lamp-demo/block.jsonc",
        r#"{ "format": 1, "block": "lamp-demo", "version": "0.2.0", "title": "A lamp", "board": "lamp", "license": "MIT" }"#,
    );
    let merged = publish(Some(&stored), &built(src.path()), "0.14.0", &Notices::new()).unwrap();
    assert_eq!(row(&merged, "lamp-demo", "0.2.0")["orbe"], "0.14.0");
    assert_eq!(row(&merged, "lamp-demo", "0.1.0")["orbe"], "0.13.0");

    // A stored part that names a newer orbe raises the Block past the release.
    let mut stored = stored;
    lamp_needs(&mut stored, "0.20.0");
    let src = common::third_party();
    put(
        src.path(),
        "blocks/lamp-demo/block.jsonc",
        r#"{ "format": 1, "block": "lamp-demo", "version": "0.2.0", "title": "A lamp", "board": "lamp", "license": "MIT" }"#,
    );
    let merged = publish(Some(&stored), &built(src.path()), "0.14.0", &Notices::new()).unwrap();
    assert_eq!(row(&merged, "lamp-demo", "0.2.0")["orbe"], "0.20.0");
}

/// The tree a store came from, published onto that store, adds no file and changes no row.
#[test]
fn an_unchanged_tree_adds_nothing() {
    let stored = first();
    let src = common::third_party();
    let merged = publish(Some(&stored), &built(src.path()), "0.14.0", &Notices::new()).unwrap();
    assert_eq!(
        merged.keys().collect::<Vec<_>>(),
        stored.output.keys().collect::<Vec<_>>()
    );
    for (path, bytes) in &stored.output {
        if path != "index.json" {
            assert_eq!(&merged[path], bytes, "{path}");
        }
    }
    assert_eq!(rows(&merged), rows(&stored.output));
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
    let merged = publish(Some(&stored), &built(src.path()), "0.14.0", &Notices::new()).unwrap();
    assert_eq!(row(&merged, "lamp", "1.2.0")["listed"], Value::Bool(false));
    assert!(row(&merged, "lamp-demo", "0.1.0").get("listed").is_none());
}

#[test]
fn a_release_that_is_not_three_numbers_is_refused() {
    let src = common::third_party();
    let error = publish(None, &built(src.path()), "next", &Notices::new()).unwrap_err();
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

/// A release adds a notice to a version the site already serves, and leaves its record alone.
#[test]
fn a_notice_lands_on_the_row_of_the_version_it_names() {
    let stored = first();
    let src = common::third_party();
    let manifest = std::fs::read_to_string(src.path().join("registry.jsonc")).unwrap();
    let with = |notices: &str| {
        put(
            src.path(),
            "registry.jsonc",
            &manifest.replacen('{', &format!("{{ \"notices\": {{ {notices} }},"), 1),
        );
    };
    with("\"lamp@1.2.0\": \"1.2.0 rates the current at 2 A. The sheet says 0.2 A.\"");
    put(
        src.path(),
        "parts/lamp/part.jsonc",
        &common::LAMP.replace("\"version\": \"1.2.0\"", "\"version\": \"1.2.1\""),
    );
    let notices = orbe_registry::notices(src.path()).unwrap();
    let tree = built(src.path());
    let merged = publish(Some(&stored), &tree, "0.14.0", &notices).unwrap();
    assert_eq!(
        row(&merged, "lamp", "1.2.0")["notice"],
        "1.2.0 rates the current at 2 A. The sheet says 0.2 A."
    );
    assert!(row(&merged, "lamp", "1.2.1").get("notice").is_none());
    assert_eq!(merged["lamp@1.2.0.json"], stored.output["lamp@1.2.0.json"]);

    let unserved = Notices::from([("lamp@9.0.0".to_string(), "Wrong.".to_string())]);
    let error = publish(Some(&stored), &tree, "0.14.0", &unserved).unwrap_err();
    assert!(error.to_string().contains("`lamp@9.0.0`"), "{error}");
    for bad in ["\"lamp\": \"Wrong.\"", "\"lamp@1.2.0\": \" \""] {
        with(bad);
        let error = orbe_registry::notices(src.path()).unwrap_err();
        assert!(error.to_string().contains("a notice for `lamp"), "{error}");
    }
}
