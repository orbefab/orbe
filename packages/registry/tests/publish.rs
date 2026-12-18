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

/// A part file named `name` at `version`, with `pins`, `params` and `model` as written.
fn part(name: &str, version: &str, pins: &str, params: &str, model: &str) -> String {
    format!(
        r#"{{ "format": 1, "part": "{name}", "version": "{version}", "title": "{name}", "license": "MIT", "pins": {pins}, "params": {params}, "model": {model} }}"#
    )
}

const TWO_PINS: &str = r#"{ "pos": [1], "neg": [2] }"#;

const ESR: &str =
    r#"{ "value": 1.0, "unit": "ohm", "source": { "estimate": { "note": "a guess" } } }"#;

const REVERSE: &str =
    r#"{ "value": 5.0, "unit": "V", "source": { "estimate": { "note": "a guess" } } }"#;

/// A source whose model is `extra` on top of a 5 V voltage source.
fn source_model(extra: &str) -> String {
    format!(
        r#"{{ "kind": "voltage_source", "pins": {{ "p": "pos", "n": "neg" }}, "voltage": {{ "value": 5.0, "unit": "V", "source": {{ "estimate": {{ "note": "a guess" }} }} }}{extra} }}"#
    )
}

/// A capacitor with an ESR, a reverse voltage rating and a param that sets its ESR.
fn esr_cap() -> String {
    part(
        "cap",
        "1.0.0",
        TWO_PINS,
        r#"{ "esr": { "unit": "ohm", "default": "1", "min_exclusive": 0, "sets": "/series_resistance" } }"#,
        &format!(
            r#"{{ "kind": "capacitor", "pins": {{ "a": "pos", "b": "neg" }}, "capacitance": {{ "value": 1e-6, "unit": "F", "source": {{ "estimate": {{ "note": "a guess" }} }} }}, "initial": {{ "value": 0.0, "unit": "V", "source": {{ "estimate": {{ "note": "a guess" }} }} }}, "series_resistance": {ESR}, "ratings": {{ "reverse_voltage": {REVERSE} }} }}"#
        ),
    )
}

/// The `orbe` release 0.14.0 gives `name`@`version` of `after`, published onto release 0.13.0 of
/// `before`.
fn orbe_after(
    before: &[(&str, String)],
    after: &[(&str, String)],
    name: &str,
    version: &str,
) -> String {
    let files = |list: &[(&str, String)]| -> Vec<(String, String)> {
        list.iter()
            .map(|(id, text)| (format!("parts/{id}/part.jsonc"), text.clone()))
            .collect()
    };
    let build_of = |list: &[(&str, String)]| {
        let files = files(list);
        let refs: Vec<(&str, &str)> = files
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        let src = source(common::MANIFEST, &refs);
        built(src.path())
    };
    let stored = read_output(publish(None, &build_of(before), "0.13.0").unwrap()).unwrap();
    let merged = publish(Some(&stored), &build_of(after), "0.14.0").unwrap();
    row(&merged, name, version)["orbe"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A model key one kind has does not make it one every kind has. A voltage source that gains
/// the ESR a stored capacitor has needs the release, and so does one engine part of a model
/// with several.
#[test]
fn a_model_key_is_new_on_a_kind_that_never_had_it() {
    let src =
        |version: &str, extra: &str| part("src", version, TWO_PINS, "{}", &source_model(extra));
    let esr = format!(r#", "series_resistance": {ESR}"#);
    let before = [("cap", esr_cap()), ("src", src("1.0.0", ""))];
    let after = [("cap", esr_cap()), ("src", src("1.1.0", &esr))];
    assert_eq!(orbe_after(&before, &after, "src", "1.1.0"), "0.14.0");

    // A model with a capacitor and a source: the source body gains the capacitor body's ESR.
    let pair = |version: &str, extra: &str| {
        let cap = esr_cap();
        let cap: serde_json::Value = serde_json::from_str(&cap).unwrap();
        part(
            "pair",
            version,
            r#"{ "pos": [1], "neg": [2], "pos2": [3], "neg2": [4] }"#,
            "{}",
            &format!(
                r#"{{ "one": {}, "two": {} }}"#,
                cap["model"],
                source_model(extra)
                    .replace("\"pos\"", "\"pos2\"")
                    .replace("\"neg\"", "\"neg2\""),
            ),
        )
    };
    let before = [("pair", pair("1.0.0", ""))];
    let after = [("pair", pair("1.1.0", &esr))];
    assert_eq!(orbe_after(&before, &after, "pair", "1.1.0"), "0.14.0");
}

/// A rating one kind has is new on a kind that never had it.
#[test]
fn a_rating_is_new_on_a_kind_that_never_had_it() {
    let diode = |version: &str, ratings: &str| {
        part(
            "diode",
            version,
            TWO_PINS,
            "{}",
            &format!(
                r#"{{ "kind": "diode", "pins": {{ "anode": "pos", "cathode": "neg" }}, "saturation_current": {{ "value": 1e-12, "unit": "A", "source": {{ "estimate": {{ "note": "a guess" }} }} }}, "emission_coefficient": {{ "value": 1.8, "unit": "1", "source": {{ "estimate": {{ "note": "a guess" }} }} }}, "series_resistance": {ESR}{ratings} }}"#
            ),
        )
    };
    let reverse = format!(
        r#", "ratings": {{ "current": null, "power": null, "reverse_voltage": {REVERSE} }}"#
    );
    let current = r#", "ratings": { "current": null, "power": null }"#;
    let before = [("cap", esr_cap()), ("diode", diode("1.0.0", current))];
    let after = [("cap", esr_cap()), ("diode", diode("1.1.0", &reverse))];
    assert_eq!(orbe_after(&before, &after, "diode", "1.1.0"), "0.14.0");
}

/// A param that sets an engine field no stored record of that kind sets needs the release,
/// even when a part of another kind sets a field of that name.
#[test]
fn a_param_that_sets_a_new_field_needs_the_release() {
    let src = |version: &str, params: &str, extra: &str| {
        part("src", version, TWO_PINS, params, &source_model(extra))
    };
    let volts = r#"{ "volts": { "unit": "V", "default": "5", "sets": "/voltage" } }"#;
    let both = r#"{ "volts": { "unit": "V", "default": "5", "sets": "/voltage" }, "esr": { "unit": "ohm", "default": "1", "min_exclusive": 0, "sets": "/series_resistance" } }"#;
    let esr = format!(r#", "series_resistance": {ESR}"#);
    // The stored source already has the ESR key, so only the param's target is new.
    let before = [("cap", esr_cap()), ("src", src("1.0.0", volts, &esr))];
    let after = [("cap", esr_cap()), ("src", src("1.1.0", both, &esr))];
    assert_eq!(orbe_after(&before, &after, "src", "1.1.0"), "0.14.0");
    // The same params on an unchanged kind read in the stored release.
    let after = [
        ("cap", esr_cap()),
        ("src", src("1.0.0", volts, &esr)),
        (
            "twin",
            src("1.0.0", volts, &esr).replace("\"src\"", "\"twin\""),
        ),
    ];
    assert_eq!(orbe_after(&before, &after, "twin", "1.0.0"), "0.13.0");
}

/// A value written with a unit prefix no stored record uses, such as `c`, needs the release.
#[test]
fn a_new_unit_prefix_needs_the_release() {
    let res = |version: &str, default: &str| {
        part(
            "res",
            version,
            r#"{ "a": [1], "b": [2] }"#,
            &format!(
                r#"{{ "r": {{ "unit": "ohm", "default": "{default}", "min_exclusive": 0, "sets": "/resistance" }} }}"#
            ),
            r#"{ "kind": "resistor", "ratings": { "power": null } }"#,
        )
    };
    let before = [("res", res("1.0.0", "10k"))];
    assert_eq!(
        orbe_after(&before, &[("res", res("1.1.0", "10cohm"))], "res", "1.1.0"),
        "0.14.0"
    );
    assert_eq!(
        orbe_after(&before, &[("res", res("1.1.0", "47k"))], "res", "1.1.0"),
        "0.13.0"
    );
}
