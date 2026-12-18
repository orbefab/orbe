//! The registry a release serves: every record the site already stores, plus the items of the
//! release's own tree that it does not store yet. A stored record at `id@version` never changes,
//! and its index row keeps the `orbe` it was published with. A new row names the lowest orbe
//! that reads the record and every record it depends on, all the way down. Each row takes
//! `listed` from the tree when the tree has that name.
//!
//! A record's own orbe comes from what its part file or scene uses: its `format`, its key
//! paths with names of the writer's choosing taken out, each under the `kind` of the object
//! that holds it, its kinds, units and other word values, the engine fields its params and
//! choices set, and the unit or prefix after each number written as text. Each of those is
//! read by the oldest orbe a stored record using it names, and one no stored record uses is
//! read only from this release on.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use orbe_scene::Version;
use serde_json::Value;

use crate::item::{Index, Item, Kind};
use crate::{Error, INDEX, INDEX_SCHEMA, ITEM_SCHEMA, Registry, Report, json, read_item};
use crate::{declared, validate_index};

/// The files the site serves once release `version` publishes `tree` onto `stored`, the
/// registry the site stores from earlier releases. `None` starts the catalog again from `tree`.
pub fn publish(
    stored: Option<&Registry>,
    tree: &Registry,
    version: &str,
) -> Result<BTreeMap<String, Vec<u8>>, Error> {
    let Some(release) = Version::parse(version) else {
        return Err(Error::Invalid(format!(
            "`{version}` is not an orbe version. A release is three numbers, such as 0.13.0"
        )));
    };
    let tree_index = index_of(tree)?;
    let listed: BTreeMap<String, bool> = tree_index
        .items
        .iter()
        .map(|row| (row.name.clone(), row.listed))
        .collect();

    let mut output = BTreeMap::new();
    let mut rows = Vec::new();
    // What each feature needs, from the stored records that use it.
    let mut floor: BTreeMap<String, Version> = BTreeMap::new();
    // The `orbe` of each row, by name and version, once it is known.
    let mut orbe: BTreeMap<(String, String), Version> = BTreeMap::new();
    if let Some(stored) = stored {
        output.extend(
            stored
                .output
                .iter()
                .map(|(path, bytes)| (path.clone(), bytes.clone())),
        );
        let items: BTreeMap<(String, String), &Item> =
            stored.items.iter().map(|item| (key(item), item)).collect();
        for mut row in index_of(stored)?.items {
            let at = (row.name.clone(), row.version.clone());
            let Some(needs) = row.orbe.as_deref().and_then(Version::parse) else {
                return Err(Error::Invalid(format!(
                    "the stored row for {}@{} names no orbe",
                    row.name, row.version
                )));
            };
            if let Some(item) = items.get(&at) {
                for feature in features(item, stored) {
                    let have = floor.entry(feature).or_insert(needs);
                    if needs < *have {
                        *have = needs;
                    }
                }
            }
            if let Some(&now) = listed.get(&row.name) {
                row.listed = now;
            }
            orbe.insert(at, needs);
            rows.push(row);
        }
    }

    let mut fresh: Vec<(&Item, Version)> = Vec::new();
    for kind in [Kind::Part, Kind::Block] {
        for item in tree.items.iter().filter(|item| item.kind() == kind) {
            if orbe.contains_key(&key(item)) {
                continue;
            }
            let record_name = format!("{}.json", item.address());
            let Some(record) = tree.output.get(&record_name) else {
                return Err(Error::Invalid(format!(
                    "the tree has no record for {}",
                    item.address()
                )));
            };
            for file in &item.head().files {
                let Some(bytes) = tree.output.get(&file.url) else {
                    return Err(Error::Invalid(format!(
                        "{} is missing {}",
                        item.address(),
                        file.url
                    )));
                };
                output
                    .entry(file.url.clone())
                    .or_insert_with(|| bytes.clone());
            }
            output.insert(record_name, record.clone());
            rows.push(item.row(
                record,
                listed.get(&item.head().name).copied().unwrap_or(true),
            ));
            fresh.push((item, own_orbe(item, tree, &floor, release)));
        }
    }
    // A new record needs what every record it depends on needs, all the way down. A stored
    // record's row already names that, and a new record's own comes first.
    for (item, own) in &fresh {
        orbe.insert(key(item), *own);
    }
    let deps = |item: &Item| -> Vec<(String, String)> {
        item.head()
            .registry_dependencies
            .iter()
            .filter(|dep| dep.registry.is_none())
            .map(|dep| (dep.id.clone(), dep.version.to_string()))
            .collect()
    };
    let by_key: BTreeMap<(String, String), &Item> =
        fresh.iter().map(|(item, _)| (key(item), *item)).collect();
    let mut needs: BTreeMap<(String, String), Version> = BTreeMap::new();
    for (item, own) in &fresh {
        let mut best = *own;
        let mut stack = deps(item);
        let mut reached: BTreeSet<(String, String)> = BTreeSet::from([key(item)]);
        while let Some(dep) = stack.pop() {
            if !reached.insert(dep.clone()) {
                continue;
            }
            if let Some(&version) = orbe.get(&dep)
                && version > best
            {
                best = version;
            }
            if let Some(child) = by_key.get(&dep) {
                stack.extend(deps(child));
            }
        }
        needs.insert(key(item), best);
    }
    for row in &mut rows {
        if let Some(version) = needs.get(&(row.name.clone(), row.version.clone())) {
            row.orbe = Some(version.to_string());
        }
    }
    rows.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| Version::parse(&a.version).cmp(&Version::parse(&b.version)))
    });
    for name in [ITEM_SCHEMA, INDEX_SCHEMA] {
        if let Some(bytes) = tree.output.get(name) {
            output.insert(name.to_string(), bytes.clone());
        }
    }
    let index = Index {
        schema: tree_index.schema,
        format: tree_index.format,
        name: tree_index.name,
        homepage: tree_index.homepage,
        items: rows,
    };
    validate_index(&index).map_err(Error::Invalid)?;
    output.insert(format!("{INDEX}.json"), json(&index));
    Ok(output)
}

/// One line for each item in `tree` that `stored` already holds at the same version with other
/// files or other dependencies. The site keeps serving the stored bytes at that version, so a
/// changed item reaches nobody until its version is raised.
pub fn unbumped(stored: &Registry, tree: &Registry) -> Vec<String> {
    let served: BTreeMap<(String, String), &Item> =
        stored.items.iter().map(|item| (key(item), item)).collect();
    let mut lines = Vec::new();
    for item in &tree.items {
        let head = item.head();
        let Some(published) = served.get(&key(item)) else {
            continue;
        };
        let was = published.head();
        let mut changed = Vec::new();
        if was.hash != head.hash {
            changed.push("files");
        }
        if was.registry_dependencies != head.registry_dependencies {
            changed.push("dependencies");
        }
        if changed.is_empty() {
            continue;
        }
        let (folder, file) = match item.kind() {
            Kind::Part => ("parts", "part.jsonc"),
            Kind::Block => ("blocks", "block.jsonc"),
        };
        lines.push(format!(
            "`{}` {} has other {} than the published record at that version, and the site keeps serving the published one. raise the version in {folder}/{}/{file}",
            head.name,
            head.version,
            changed.join(" and "),
            head.name,
        ));
    }
    lines
}

fn key(item: &Item) -> (String, String) {
    (item.head().name.clone(), item.head().version.clone())
}

fn index_of(registry: &Registry) -> Result<Index, Error> {
    let Some(bytes) = registry.output.get(&format!("{INDEX}.json")) else {
        return Err(Error::Invalid("a registry has no index.json".into()));
    };
    serde_json::from_slice(bytes)
        .map_err(|error| Error::Invalid(format!("a registry's index does not parse: {error}")))
}

/// The orbe `item` needs by itself: the newest that any of its features needs. A feature no
/// stored record uses needs `release`. So does a Block that ships a file outside
/// [`crate::BLOCK_FILES`], such as a folder of its own part, or whose scene does not parse.
fn own_orbe(
    item: &Item,
    registry: &Registry,
    floor: &BTreeMap<String, Version>,
    release: Version,
) -> Version {
    if item.kind() == Kind::Block
        && item
            .head()
            .files
            .iter()
            .any(|file| !crate::is_block_file(&file.path))
    {
        return release;
    }
    let found = features(item, registry);
    if found.is_empty() {
        return release;
    }
    found
        .iter()
        .map(|feature| floor.get(feature).copied().unwrap_or(release))
        .max()
        .unwrap_or(release)
}

/// What `item`'s part file or scene uses, each as one string: its `format`, each key path with
/// a name of the writer's choosing as `*`, and each `kind`, `unit` or other word value at its
/// path that is one of a fixed set. Empty when the file is missing or does not parse. A word
/// this takes for one of a fixed set when it is the writer's own only asks for a newer orbe
/// than the record needs.
fn features(item: &Item, registry: &Registry) -> BTreeSet<String> {
    let path = match item.kind() {
        Kind::Part => "part.jsonc",
        Kind::Block => "scene.jsonc",
    };
    let mut out = BTreeSet::new();
    let Some(file) = item.head().files.iter().find(|file| file.path == path) else {
        return out;
    };
    let Some(value) = registry
        .output
        .get(&file.url)
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .and_then(declared)
    else {
        return out;
    };
    walk_file(&value, path, &mut out);
    out
}

/// The features of a parsed part file or scene at `path`. A param's or a choice's `sets` points
/// into the model, so it is read against the model's kind, or the kind of the body it names.
fn walk_file(value: &Value, path: &str, out: &mut BTreeSet<String>) {
    let file = File {
        model: value.get("model"),
    };
    file.walk(value, path, out);
}

/// Objects whose keys are names the writer picks, such as pins and params, by the key that
/// holds them.
const NAMES: &[&str] = &[
    "pins", "parts", "layout", "docs", "uses", "params", "readings", "joints", "facts", "choices",
    "sets", "nets", "controls", "mounts", "keepouts", "aps", "hosts", "routes", "retained",
];

/// Keys of a part instance that are not one of its params.
const INSTANCE: &[&str] = &["type", "not_simulated"];

/// Keys whose value is any JSON the writer picks, such as a route's reply.
const OPAQUE: &[&str] = &["json", "body"];

/// Keys whose word value names something in the file or the catalog, or is the writer's own,
/// rather than one of a fixed set.
const REFS: &[&str] = &[
    "type", "on", "mount", "mate", "ground", "by", "node", "default", "example", "file", "plug",
    "part", "block", "version", "title", "tags", "joint", "pins", "param", "what", "ssid",
    "password", "host", "time", "strips", "open",
];

/// What a file's walk needs from the file as a whole.
struct File<'a> {
    /// The part's `model`, which a `sets` pointer points into.
    model: Option<&'a Value>,
}

impl File<'_> {
    fn walk(&self, value: &Value, path: &str, out: &mut BTreeSet<String>) {
        let last = path.rsplit('.').next().unwrap_or(path);
        if OPAQUE.contains(&last) {
            out.insert(path.to_string());
            return;
        }
        match value {
            Value::Object(map) => {
                // A `model` with no `kind` holds engine parts by name.
                let named = NAMES.contains(&last) || (last == "model" && !map.contains_key("kind"));
                let instance = path.ends_with(".parts.*");
                // An object with a `kind`, such as a model or one engine part of it, takes its
                // keys from that kind, so each key is a feature of that kind alone.
                let path = match map.get("kind") {
                    Some(Value::String(kind)) if !instance => format!("{path}<{kind}>"),
                    _ => path.to_string(),
                };
                out.insert(path.clone());
                let pointers = last == "sets";
                let engine = map.get("kind").is_some_and(Value::is_string);
                for (key, child) in map {
                    if pointers {
                        out.insert(self.pointer(key));
                    }
                    if engine && key == "pins" && child.is_object() {
                        // An engine part's pins: each key is one of its kind's pins, and each
                        // value names a pin of the part, the writer's own.
                        out.insert(format!("{path}.pins"));
                        for pin in child.as_object().into_iter().flat_map(|pins| pins.keys()) {
                            out.insert(format!("{path}.pins.{pin}"));
                        }
                        continue;
                    }
                    let step = if named || (instance && !INSTANCE.contains(&key.as_str())) {
                        "*"
                    } else {
                        key.as_str()
                    };
                    self.walk(child, &format!("{path}.{step}"), out);
                }
            }
            Value::Array(items) => {
                out.insert(path.to_string());
                for child in items {
                    self.walk(child, &format!("{path}[]"), out);
                }
            }
            Value::String(text) => {
                out.insert(path.to_string());
                if let Some(unit) = quantity_unit(text) {
                    out.insert(format!("quantity={unit}"));
                }
                if last == "sets" && text.starts_with('/') {
                    out.insert(self.pointer(text));
                } else if matches!(last, "kind" | "unit")
                    || (is_word(text)
                        && last != "*"
                        && !REFS.contains(&last.trim_end_matches("[]")))
                {
                    out.insert(format!("{path}={text}"));
                }
            }
            Value::Number(number) if last == "format" => {
                out.insert(format!("{path}={number}"));
            }
            _ => {
                out.insert(path.to_string());
            }
        }
    }

    /// The engine field a `sets` pointer names, under the kind that has it: the model's, or
    /// that of the engine part its first step names. An index into a list is `#`.
    fn pointer(&self, pointer: &str) -> String {
        let steps: Vec<&str> = pointer.trim_start_matches('/').split('/').collect();
        let kind_of = |value: &Value| {
            value
                .get("kind")
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let (kind, rest) = match self.model {
            Some(model) if model.get("kind").is_some() => (kind_of(model), &steps[..]),
            Some(model) => match steps
                .first()
                .and_then(|body| model.get(*body))
                .and_then(kind_of)
            {
                Some(kind) => (Some(kind), &steps[1..]),
                None => (None, &steps[..]),
            },
            None => (None, &steps[..]),
        };
        let rest: Vec<&str> = rest
            .iter()
            .map(|step| {
                if !step.is_empty() && step.bytes().all(|b| b.is_ascii_digit()) {
                    "#"
                } else {
                    step
                }
            })
            .collect();
        format!("sets<{}>/{}", kind.unwrap_or_default(), rest.join("/"))
    }
}

/// The unit or prefix after a number written as text, such as `k` in `10k` or `cohm` in
/// `10cohm`, which an older orbe may not read. `None` for text that is not a number and a short
/// unit, such as a title or `0x27`.
fn quantity_unit(text: &str) -> Option<&str> {
    let text = text.trim();
    let body = text.strip_prefix(['-', '+']).unwrap_or(text);
    let digits = body.len() - body.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 {
        return None;
    }
    let mut rest = &body[digits..];
    if let Some(fraction) = rest.strip_prefix('.') {
        rest = fraction.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    if let Some(exponent) = rest.strip_prefix(['e', 'E']) {
        let exponent = exponent.strip_prefix(['-', '+']).unwrap_or(exponent);
        let after = exponent.trim_start_matches(|c: char| c.is_ascii_digit());
        if after.len() < exponent.len() {
            rest = after;
        }
    }
    let unit = rest.trim_start();
    let fits = unit.chars().count() <= 8
        && unit
            .chars()
            .all(|c| c.is_alphabetic() || matches!(c, '/' | '%' | 'Ω' | 'µ' | 'μ'));
    fits.then_some(unit)
}

/// A short lowercase word such as `rgb`, `blob` or `datasheet`, which the reader may take as
/// one of a fixed set.
fn is_word(text: &str) -> bool {
    text.len() <= 32
        && text.starts_with(|c: char| c.is_ascii_lowercase())
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// A registry `orbe registry build` or [`publish`] wrote into `dir`.
pub fn read_built(dir: &Path) -> Result<Registry, Error> {
    let mut output = BTreeMap::new();
    read_tree(dir, dir, &mut output)?;
    if output.is_empty() {
        return Err(Error::Invalid(format!("{} holds no record", dir.display())));
    }
    read_output(output)
}

/// A registry from its files by path, as [`publish`] returns them.
pub fn read_output(output: BTreeMap<String, Vec<u8>>) -> Result<Registry, Error> {
    let mut items = Vec::new();
    for (path, bytes) in &output {
        if path.contains('/') || !path.ends_with(".json") || !path.contains('@') {
            continue;
        }
        let item = read_item(bytes).map_err(|detail| Error::Invalid(format!("{path} {detail}")))?;
        items.push(item);
    }
    if items.is_empty() {
        return Err(Error::Invalid("a registry holds no record".into()));
    }
    Ok(Registry {
        items,
        output,
        report: Report::default(),
    })
}

fn read_tree(root: &Path, dir: &Path, output: &mut BTreeMap<String, Vec<u8>>) -> Result<(), Error> {
    let entries = fs::read_dir(dir)
        .map_err(|error| Error::Io(format!("cannot read {}: {error}", dir.display())))?;
    for entry in entries {
        let entry =
            entry.map_err(|error| Error::Io(format!("cannot read {}: {error}", dir.display())))?;
        let path = entry.path();
        if path.is_dir() {
            read_tree(root, &path, output)?;
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map_err(|error| Error::Io(error.to_string()))?;
        let key = rel.to_string_lossy().replace('\\', "/");
        let bytes = orbe_scene::read_file(&path)
            .map_err(|error| Error::Io(format!("cannot read {}: {error}", path.display())))?;
        output.insert(key, bytes);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::walk_file;

    fn features(text: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        walk_file(&crate::declared(text).unwrap(), "part.jsonc", &mut out);
        out
    }

    /// Names the writer picks drop out, so two parts that differ only in their names use the
    /// same features, and a new word value is a feature of its own.
    #[test]
    fn names_drop_out_and_words_stay() {
        let one = features(
            r#"{ "format": 13, "pins": { "a": [1] }, "params": { "r": { "unit": "ohm", "sets": "/resistance" } }, "model": { "kind": "resistor", "pins": { "p": "a" } }, "title": "One" }"#,
        );
        let two = features(
            r#"{ "format": 13, "pins": { "x": [2] }, "params": { "q": { "unit": "ohm", "sets": "/resistance" } }, "model": { "kind": "resistor", "pins": { "p": "x" } }, "title": "Two" }"#,
        );
        assert_eq!(one, two);
        assert!(
            one.contains("part.jsonc.model<resistor>.kind=resistor"),
            "{one:#?}"
        );
        assert!(
            one.contains("part.jsonc.model<resistor>.pins.p"),
            "{one:#?}"
        );
        assert!(one.contains("sets<resistor>/resistance"), "{one:#?}");
        assert!(one.contains("part.jsonc.params.*.unit=ohm"), "{one:#?}");
        assert!(one.contains("part.jsonc.format=13"), "{one:#?}");
        let rgb = features(r#"{ "readings": { "color": { "of": "rgb" } } }"#);
        assert!(rgb.contains("part.jsonc.readings.*.of=rgb"), "{rgb:#?}");
    }

    /// A model with no `kind` holds engine parts by name, and a scene instance's params are
    /// names too.
    #[test]
    fn engine_parts_and_instance_params_drop_out() {
        let found = features(
            r#"{ "model": { "a": { "kind": "led" }, "b": { "kind": "led" } }, "parts": { "r1": { "type": "resistor-axial", "resistance": "220" } } }"#,
        );
        assert!(
            found.contains("part.jsonc.model.*<led>.kind=led"),
            "{found:#?}"
        );
        assert!(found.contains("part.jsonc.parts.*.type"), "{found:#?}");
        assert!(found.contains("part.jsonc.parts.*.*"), "{found:#?}");
        assert!(found.contains("quantity="), "{found:#?}");
    }

    /// A body's `sets` pointer is read against that body's kind, and a list index is `#`.
    #[test]
    fn a_pointer_takes_the_kind_it_points_into() {
        let found = features(
            r#"{ "params": { "r": { "sets": "/a/resistance" }, "f": { "sets": "/firmware/flash/0" } }, "choices": { "x": { "sets": { "/b/capacitance": 1 } } }, "model": { "a": { "kind": "resistor" }, "b": { "kind": "capacitor" } } }"#,
        );
        assert!(found.contains("sets<resistor>/resistance"), "{found:#?}");
        assert!(found.contains("sets<>/firmware/flash/#"), "{found:#?}");
        assert!(found.contains("sets<capacitor>/capacitance"), "{found:#?}");
    }

    /// An engine part's pins are its kind's pins, kept apart from the part's own pins, and the
    /// part pin each one sits on drops out.
    #[test]
    fn engine_pins_stay_and_part_pins_drop_out() {
        let one = features(
            r#"{ "pins": { "x": [1], "y": [2] }, "model": { "kind": "ws2812", "pins": { "DIN": "x", "VDD": "y" } } }"#,
        );
        let two = features(
            r#"{ "pins": { "x": [1], "y": [2] }, "model": { "kind": "ws2812", "pins": { "DIN": "x", "DOUT": "y" } } }"#,
        );
        assert!(
            one.contains("part.jsonc.model<ws2812>.pins.VDD"),
            "{one:#?}"
        );
        assert!(
            two.contains("part.jsonc.model<ws2812>.pins.DOUT"),
            "{two:#?}"
        );
        assert!(
            !one.contains("part.jsonc.model<ws2812>.pins.DOUT"),
            "{one:#?}"
        );
        assert!(one.contains("part.jsonc.pins.*"), "{one:#?}");
        assert!(
            !one.iter()
                .any(|feature| feature.contains("pins.*=") || feature.ends_with("=x")),
            "{one:#?}"
        );
    }

    /// The unit or prefix after a number written as text.
    #[test]
    fn a_quantity_keeps_its_unit() {
        use super::quantity_unit;
        assert_eq!(quantity_unit("10cohm"), Some("cohm"));
        assert_eq!(quantity_unit("4.7 kΩ"), Some("kΩ"));
        assert_eq!(quantity_unit("2.5e3"), Some(""));
        assert_eq!(quantity_unit("-1.5uA"), Some("uA"));
        assert_eq!(quantity_unit("45deg/s"), Some("deg/s"));
        assert_eq!(quantity_unit("0x27"), None);
        assert_eq!(quantity_unit("5 mm LED, red"), None);
        assert_eq!(quantity_unit("0.1.0"), None);
        assert_eq!(quantity_unit("led"), None);
    }
}
