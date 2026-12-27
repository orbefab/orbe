//! The registry a release serves: every record the site already stores, plus the items of the
//! release's own tree that it does not store yet. A stored record at `id@version` never changes,
//! and its index row keeps the `orbe` it was published with. A new row names the release that
//! publishes it, or the newest `orbe` a record it depends on names if that is newer. Each row
//! takes `listed` from the tree when the tree has that name, and its notice from the tree's
//! `registry.jsonc`, the one thing a release says of a version already served.
//!
//! A new record never names an older orbe than it needs, since no orbe older than the release
//! has seen it. An orbe one release behind is then told to update for every part and Block the
//! newer release first publishes, even one it could read.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use orbe_scene::Version;

use crate::item::{Index, Item, Kind};
use crate::validate_index;
use crate::{
    Error, INDEX, INDEX_SCHEMA, ITEM_SCHEMA, Notices, Registry, Report, json, read_item,
    set_notices,
};

/// The files the site serves once release `version` publishes `tree` onto `stored`, the
/// registry the site stores from earlier releases. `None` starts the catalog again from `tree`.
/// `notices` are the ones the release's `registry.jsonc` gives, and each names a version served.
pub fn publish(
    stored: Option<&Registry>,
    tree: &Registry,
    version: &str,
    notices: &Notices,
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
    // The `orbe` of each row, by name and version, once it is known.
    let mut orbe: BTreeMap<(String, String), Version> = BTreeMap::new();
    if let Some(stored) = stored {
        output.extend(
            stored
                .output
                .iter()
                .map(|(path, bytes)| (path.clone(), bytes.clone())),
        );
        for mut row in index_of(stored)?.items {
            let at = (row.name.clone(), row.version.clone());
            let Some(needs) = row.orbe.as_deref().and_then(Version::parse) else {
                return Err(Error::Invalid(format!(
                    "the stored row for {}@{} names no orbe",
                    row.name, row.version
                )));
            };
            if let Some(&now) = listed.get(&row.name) {
                row.listed = now;
            }
            orbe.insert(at, needs);
            rows.push(row);
        }
    }

    let mut fresh: Vec<&Item> = Vec::new();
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
            fresh.push(item);
        }
    }
    // A new record needs the release, or what a stored record it depends on needs if that is
    // newer. A stored row already names what its own dependencies need, and a new record a new
    // one depends on needs the release.
    let mut needs: BTreeMap<(String, String), Version> = BTreeMap::new();
    for item in &fresh {
        let best = item
            .head()
            .registry_dependencies
            .iter()
            .filter(|dep| dep.registry.is_none())
            .filter_map(|dep| orbe.get(&(dep.id.clone(), dep.version.to_string())))
            .fold(release, |best, &dep| best.max(dep));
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
    let mut index = Index {
        schema: tree_index.schema,
        format: tree_index.format,
        name: tree_index.name,
        homepage: tree_index.homepage,
        items: rows,
    };
    if let Some(at) = set_notices(&mut index, notices).first() {
        return Err(Error::Invalid(format!(
            "registry.jsonc gives a notice for `{at}`, and this catalog serves no such version"
        )));
    }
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

/// A registry `orbe-registry`'s tool or [`publish`] wrote into `dir`.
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
