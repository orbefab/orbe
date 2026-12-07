//! One card per part and one per Block. The registry's records are built from cards of any
//! folder of parts and Blocks. `orbe part` and `orbe search` read the registry, not these.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::catalog;
use crate::model::passed;
use crate::nesting::nesting_problem;
use crate::project::{BLOCK, hash_files, hex};
use crate::reuse::{self, Reuse};
use crate::syntax::Node;

/// A folder's files, each by its `/`-separated path from the folder.
pub type Folder = BTreeMap<String, Vec<u8>>;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Card {
    pub name: String,
    pub title: String,
    pub version: String,
    pub license: String,
    pub hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub categories: Option<Vec<String>>,
    pub real: Real,
    pub pins: Vec<Pin>,
    pub params: Vec<Param>,
    pub ratings: Vec<Rating>,
    pub not_simulated: Vec<NotSimulated>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs: Option<Vec<Doc>>,
    pub files: Vec<CardFile>,
    pub uses: BTreeMap<String, String>,
    pub used_by: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buy: Option<Vec<Buy>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lit: Option<Threshold>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dim: Option<Threshold>,
    #[serde(default, skip_serializing_if = "skip_false")]
    pub pressable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holes: Option<Holes>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Real {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    pub maker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    pub number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    pub datasheet: Option<String>,
    #[serde(default, skip_serializing_if = "skip_false")]
    pub generic: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Pin {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<u64>"))]
    pub leads: Option<Vec<u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<String>"))]
    pub refs: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Param {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    pub unit: Option<String>,
    #[serde(default, rename = "bool", skip_serializing_if = "skip_false")]
    pub is_bool: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Literal"))]
    pub min: Option<Literal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Literal"))]
    pub max: Option<Literal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Literal"))]
    pub above: Option<Literal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Literal"))]
    pub below: Option<Literal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Literal"))]
    pub step: Option<Literal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<Choice>"))]
    pub choices: Option<Vec<Choice>>,
    #[serde(default, skip_serializing_if = "skip_false")]
    pub required: bool,
    /// `Some(None)` is a param that is not set by default, written `"default": null`. Absent
    /// when the param has no default.
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "schema", schemars(with = "Option<Literal>"))]
    pub default: Option<Option<Literal>>,
    /// A value a scene could set, on a required param. Absent when the param has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Literal"))]
    pub example: Option<Literal>,
    /// `set` changes it while a session runs, as a person turns a potentiometer's knob. Absent
    /// when false.
    #[serde(default, skip_serializing_if = "skip_false")]
    pub live: bool,
}

/// A param bound or default. A number keeps the digits the part file wrote, and the
/// param's `unit` stays beside it. A name is a choice.
#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    Number(String),
    Name(String),
    Bool(bool),
}

impl Literal {
    fn sentence(&self, unit: Option<&str>) -> String {
        match self {
            Literal::Number(raw) => match unit {
                Some("1") | None => raw.clone(),
                Some(unit) => format!("{raw} {unit}"),
            },
            Literal::Name(name) => format!("\"{name}\""),
            Literal::Bool(value) => value.to_string(),
        }
    }
}

impl<'de> Deserialize<'de> for Literal {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Literal, D::Error> {
        let value = Value::deserialize(deserializer)?;
        match value {
            Value::Number(number) => Ok(Literal::Number(number.to_string())),
            Value::String(name) => Ok(Literal::Name(name)),
            Value::Bool(value) => Ok(Literal::Bool(value)),
            _ => Err(serde::de::Error::custom(
                "a number, a boolean or a choice name",
            )),
        }
    }
}

impl Serialize for Literal {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Literal::Number(raw) => {
                let value: Value = serde_json::from_str(raw).map_err(serde::ser::Error::custom)?;
                value.serialize(serializer)
            }
            Literal::Name(name) => serializer.serialize_str(name),
            Literal::Bool(value) => serializer.serialize_bool(*value),
        }
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for Literal {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Literal".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "A number as the part file wrote it, a boolean, or the name of a choice.",
            "type": ["number", "string", "boolean"]
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Choice {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    pub number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    pub tint: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Rating {
    pub name: String,
    pub value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Value"))]
    pub source: Option<Value>,
    /// How the datasheet means it, `"peak"` or `{ "sustained": { "average", "tau" } }`, when
    /// the part says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Value"))]
    pub basis: Option<Value>,
    /// True when the sheet states no absolute maximum and this value is the largest load the
    /// sheet characterizes.
    #[serde(default, skip_serializing_if = "skip_false")]
    pub characterized: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct NotSimulated {
    pub what: String,
    pub why: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<String>"))]
    pub pins: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Doc {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    pub url: Option<String>,
}

/// A file in a part's or a Block's folder, with the licence it carries.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CardFile {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
    pub license: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Buy {
    pub seller: String,
    pub url: String,
    pub checked: String,
}

/// A board's holes, such as a breadboard's: how deep each is, and the holes each strip joins.
/// Each hole is also one of the card's pins.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Holes {
    pub depth: f64,
    pub strips: Vec<Vec<String>>,
}

/// A light threshold: `lit` or `dim` while `of` is above `above`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Threshold {
    pub of: String,
    pub above: f64,
    pub unit: String,
}

/// A Block's card: its `block.jsonc`, and the catalog parts its scene runs.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BlockCard {
    pub name: String,
    pub version: String,
    /// The folder hash over the Block's published files, as `sha256:<hex>`.
    pub hash: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub categories: Option<Vec<String>>,
    pub board: String,
    pub license: String,
    /// Every catalog part the scene reaches, by id, at the version the Block runs. A part a
    /// board is built from is one of them.
    pub parts: BTreeMap<String, String>,
    pub files: Vec<CardFile>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Missing {
    pub parts: usize,
    pub description: usize,
    pub categories: usize,
    pub docs: usize,
    pub datasheet_url: usize,
    pub buy: usize,
}

impl fmt::Display for Missing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} parts: {} lack a description, {} lack categories, {} lack a datasheet, {} lack a datasheet url, {} lack buy",
            self.parts, self.description, self.categories, self.docs, self.datasheet_url, self.buy
        )
    }
}

/// Every part folder in `dir`, by id.
pub fn catalog_cards(dir: &Path) -> Vec<Card> {
    cards(&folders_in(dir)).expect("the parts folder parses")
}

/// Part folders in `dir`, each file by its `/`-separated path. Build output is left out.
pub fn folders_in(dir: &Path) -> BTreeMap<String, Folder> {
    let mut folders = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return folders;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.join("part.jsonc").is_file() {
            continue;
        }
        let Ok(paths) = crate::published::published_paths(&path) else {
            continue;
        };
        let mut files = Folder::new();
        for file in paths {
            let Ok(rel) = file.strip_prefix(&path) else {
                continue;
            };
            let rel = rel
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            if let Ok(bytes) = std::fs::read(&file) {
                files.insert(rel, bytes);
            }
        }
        folders.insert(entry.file_name().to_string_lossy().into_owned(), files);
    }
    folders
}

/// One card per part folder, by id. The error names the first part that does not read, that
/// uses a part and version the folders lack, or that does not nest as [`nesting_problem`] lets
/// a part nest.
pub fn cards(parts: &BTreeMap<String, Folder>) -> Result<Vec<Card>, String> {
    let mut trees: BTreeMap<&str, Node> = BTreeMap::new();
    for (id, files) in parts {
        let tree = catalog::jsonc(id, files, "part.jsonc")?;
        catalog::part_version(id, &tree)?;
        if text(&tree, "license").is_none() {
            return Err(format!(
                "`{id}` part.jsonc has no `license`, and a published part names the SPDX licence its files carry"
            ));
        }
        if let Some(named) = tree.get("part").and_then(Node::str)
            && named != id
        {
            return Err(format!(
                "`{id}` part.jsonc names `{named}`, and `part` is the folder's name"
            ));
        }
        trees.insert(id, tree);
    }
    let mut used_by: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (id, tree) in &trees {
        for prop in tree.get("uses").and_then(Node::props).unwrap_or_default() {
            let version = prop.value.str().unwrap_or("");
            let found = trees.get(prop.key.as_str()).and_then(|t| t.get("version"));
            if found.and_then(Node::str) != Some(version) {
                return Err(format!(
                    "`{id}` uses `{}@{version}`, which these parts lack",
                    prop.key
                ));
            }
            used_by
                .entry(prop.key.as_str())
                .or_default()
                .push(id.to_string());
        }
    }
    nesting_problem(
        trees.keys().copied(),
        |id| inner_parts(&trees[id], &trees),
        |id| id.to_string(),
    )?;
    let tree_of = |want: &str| trees.get(want);
    let mut rated = BTreeMap::new();
    parts
        .iter()
        .map(|(id, files)| {
            let used = used_by.get(id.as_str()).cloned().unwrap_or_default();
            let ratings = ratings(id, &tree_of, &mut rated);
            build(id, &trees[id.as_str()], files, used, ratings, &tree_of)
        })
        .collect()
}

/// The parts among `trees` that `tree` holds: each it places, once per place, then each other
/// one it `uses`, since a part's folder holds a copy of every part it uses.
fn inner_parts<'a>(tree: &'a Node, trees: &BTreeMap<&'a str, Node>) -> Vec<&'a str> {
    let mut found: Vec<&'a str> = tree
        .get("parts")
        .and_then(Node::props)
        .unwrap_or_default()
        .iter()
        .filter_map(|inst| inst.value.get("type").and_then(Node::str))
        .filter_map(|ty| trees.get_key_value(ty).map(|(id, _)| *id))
        .collect();
    for prop in tree.get("uses").and_then(Node::props).unwrap_or_default() {
        if let Some((id, _)) = trees.get_key_value(prop.key.as_str())
            && !found.contains(id)
        {
            found.push(id);
        }
    }
    found
}

/// The card of the Block `id`, whose folder holds `files`, read against the cards [`cards`]
/// returned for the registry it is published with. The error says what in the Block does not
/// read.
pub fn block_card(id: &str, files: &Folder, parts: &[Card]) -> Result<BlockCard, String> {
    let block = catalog::jsonc(id, files, BLOCK)?;
    let known = [
        "format", "block", "version", "title", "summary", "board", "tags", "license",
    ];
    for prop in block.props().unwrap_or_default() {
        if !known.contains(&prop.key.as_str()) {
            return Err(format!(
                "`{id}` {BLOCK} has `{}`, and a Block file holds only {}",
                prop.key,
                quoted(&known.map(str::to_string))
            ));
        }
    }
    if block.get("format").and_then(Node::number) != Some(1.0) {
        return Err(format!("`{id}` {BLOCK} needs `\"format\": 1`"));
    }
    let named = block.get("block").and_then(Node::str);
    if named != Some(id) {
        return Err(format!(
            "`{id}` {BLOCK} names `{}`, and `block` is the folder's name",
            named.unwrap_or("")
        ));
    }
    let version = block
        .get("version")
        .and_then(Node::str)
        .filter(|version| crate::Version::parse(version).is_some())
        .ok_or_else(|| {
            format!("`{id}` {BLOCK} has no version of the form `0.1.0`: three numbers, with no sign and no leading zero")
        })?
        .to_string();
    let need =
        |key: &str| text(&block, key).ok_or_else(|| format!("`{id}` {BLOCK} has no `{key}`"));
    let title = need("title")?;
    let board = need("board")?;
    let license = need("license")?;
    let scene = catalog::jsonc(id, files, "scene.jsonc")?;
    let mut reached = BTreeMap::new();
    let mut pending: Vec<String> = Vec::new();
    for inst in scene.get("parts").and_then(Node::props).unwrap_or_default() {
        let Some(ty) = inst.value.get("type").and_then(Node::str) else {
            continue;
        };
        if ty.starts_with("./") || ty.starts_with("../") {
            continue;
        }
        if ty.starts_with('@') {
            return Err(format!(
                "`{id}` scene.jsonc names `{ty}`, and a Block runs the parts of the registry it is published with"
            ));
        }
        pending.push(ty.to_string());
    }
    while let Some(want) = pending.pop() {
        if reached.contains_key(&want) {
            continue;
        }
        let card = parts
            .iter()
            .find(|card| card.name == want)
            .ok_or_else(|| format!("`{id}` uses the part `{want}`, which this registry lacks"))?;
        pending.extend(card.uses.keys().cloned());
        reached.insert(want, card.version.clone());
    }
    if !reached.contains_key(&board) {
        return Err(format!(
            "`{id}` {BLOCK} names the board `{board}`, which its scene does not use"
        ));
    }
    Ok(BlockCard {
        name: id.to_string(),
        version,
        hash: hash_files(
            files
                .iter()
                .map(|(path, bytes)| (path.as_str(), bytes.as_slice())),
        ),
        title,
        description: text(&block, "summary"),
        categories: list(&block, "tags"),
        board,
        files: card_files(id, &license, files)?,
        license,
        parts: reached,
    })
}

pub fn card(parts: &Path, name: &str) -> Option<Card> {
    catalog_cards(parts)
        .into_iter()
        .find(|card| card.name == name)
}

/// The Blocks in `blocks`, read against the parts in `parts`, by id.
pub fn builtin_blocks(parts: &Path, blocks: &Path) -> Vec<BlockCard> {
    let cards_of = catalog_cards(parts);
    let mut found: Vec<BlockCard> = crate::blocks::ids(blocks)
        .into_iter()
        .map(|id| {
            let files = crate::blocks::folder(blocks, &id).expect("a block has files");
            block_card(&id, &files, &cards_of).expect("a block reads")
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// The Block `id` in `blocks`, read against the parts in `parts`.
pub fn builtin_block(parts: &Path, blocks: &Path, id: &str) -> Option<BlockCard> {
    let files = crate::blocks::folder(blocks, id)?;
    let cards_of = catalog_cards(parts);
    Some(block_card(id, &files, &cards_of).expect("a block reads"))
}

/// Parts whose id, title, maker, number, summary or tags contain every word.
/// An exact id comes first. Then every word is a whole word of the id, the title or a tag.
/// Then the rest. Ids break ties.
pub fn search(parts: &Path, query: &str) -> Vec<Card> {
    let Some((words, joined)) = query_words(query) else {
        return Vec::new();
    };
    let mut found: Vec<(u8, Card)> = catalog_cards(parts)
        .into_iter()
        .filter_map(|card| rank(&card, &words, &joined).map(|rank| (rank, card)))
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.name.cmp(&b.1.name)));
    found.into_iter().map(|(_, card)| card).collect()
}

/// Blocks whose id, title, summary or tags contain every word, in the same order as [`search`].
pub fn search_blocks(parts: &Path, blocks: &Path, query: &str) -> Vec<BlockCard> {
    let Some((words, joined)) = query_words(query) else {
        return Vec::new();
    };
    let mut found: Vec<(u8, BlockCard)> = builtin_blocks(parts, blocks)
        .into_iter()
        .filter_map(|card| rank_block(&card, &words, &joined).map(|rank| (rank, card)))
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.name.cmp(&b.1.name)));
    found.into_iter().map(|(_, card)| card).collect()
}

fn query_words(query: &str) -> Option<(Vec<String>, String)> {
    let words: Vec<String> = query
        .split_whitespace()
        .map(|word| word.to_lowercase())
        .collect();
    if words.is_empty() {
        return None;
    }
    let joined = words.join(" ");
    Some((words, joined))
}

/// Part and Block ids close to `name`, best first. The id itself is not one of them.
pub fn near_names(name: &str, parts: &Path, blocks: &Path) -> Vec<String> {
    let want = name.to_lowercase();
    let mut scored: Vec<(f64, String)> = listed_ids(parts, blocks)
        .into_iter()
        .filter(|id| id != name)
        .map(|id| (strsim::jaro_winkler(&want, &id.to_lowercase()), id))
        .filter(|(score, _)| *score >= 0.8)
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.truncate(8);
    scored.into_iter().map(|(_, id)| id).collect()
}

/// Part and Block ids that have `word` as one whole segment, such as `1n4007` in `diode-1n4007`.
pub fn ids_with_segment(word: &str, parts: &Path, blocks: &Path) -> Vec<String> {
    let want = word.to_lowercase();
    let mut ids: Vec<String> = listed_ids(parts, blocks)
        .into_iter()
        .filter(|id| words_of(id).iter().any(|segment| segment == &want))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

fn listed_ids(parts: &Path, blocks: &Path) -> Vec<String> {
    let mut ids = Vec::new();
    if let Ok(entries) = std::fs::read_dir(parts) {
        for entry in entries.flatten() {
            if entry.path().join("part.jsonc").is_file() {
                ids.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    ids.extend(crate::blocks::ids(blocks));
    ids
}

pub fn missing_fields(cards: &[Card]) -> Missing {
    let lack = |keep: fn(&Card) -> bool| cards.iter().filter(|card| keep(card)).count();
    Missing {
        parts: cards.len(),
        description: lack(|card| card.description.is_none()),
        categories: lack(|card| card.categories.is_none()),
        docs: lack(|card| card.docs.is_none()),
        datasheet_url: lack(|card| {
            card.docs
                .as_ref()
                .is_none_or(|docs| docs.iter().all(|doc| doc.url.is_none()))
        }),
        buy: lack(|card| card.buy.is_none()),
    }
}

pub fn si_amount(value: f64, unit: &str) -> String {
    let (scale, prefix) = [
        (1e6, "M"),
        (1e3, "k"),
        (1.0, ""),
        (1e-3, "m"),
        (1e-6, "u"),
        (1e-9, "n"),
    ]
    .into_iter()
    .find(|(scale, _)| value.abs() >= *scale)
    .unwrap_or((1e-12, "p"));
    let scaled = format!("{:.6}", value / scale);
    let scaled = scaled.trim_end_matches('0').trim_end_matches('.');
    format!("{scaled} {prefix}{unit}")
}

pub fn param_sentence(param: &Param) -> String {
    let takes = if let Some(choices) = &param.choices {
        let names: Vec<String> = choices.iter().map(|choice| choice.name.clone()).collect();
        format!("one of {}", quoted(&names))
    } else if let Some(ext) = &param.file {
        if ext.is_empty() {
            "the path of a file".to_string()
        } else {
            format!("the path of a `.{ext}` file")
        }
    } else if param.is_bool {
        "true or false".to_string()
    } else {
        let mut text = match param.unit.as_deref() {
            Some("1") | None => "a number".to_string(),
            Some(unit) => format!("a value in {unit}"),
        };
        match (&param.min, &param.max) {
            (Some(min), Some(max)) => {
                text.push_str(&format!(
                    " from {} to {}",
                    min.sentence(None),
                    max.sentence(param.unit.as_deref())
                ));
            }
            (Some(min), None) => {
                text.push_str(&format!(
                    " at least {}",
                    min.sentence(param.unit.as_deref())
                ));
            }
            (None, Some(max)) => {
                text.push_str(&format!(" at most {}", max.sentence(param.unit.as_deref())));
            }
            (None, None) => {}
        }
        if let Some(above) = &param.above {
            let joint = if param.min.is_some() || param.max.is_some() {
                " and"
            } else {
                ""
            };
            text.push_str(&format!("{joint} above {}", above.sentence(None)));
        }
        if let Some(below) = &param.below {
            let joint = if param.min.is_some() || param.max.is_some() || param.above.is_some() {
                " and"
            } else {
                ""
            };
            text.push_str(&format!("{joint} below {}", below.sentence(None)));
        }
        if let Some(step) = &param.step {
            text.push_str(&format!(", step {}", step.sentence(param.unit.as_deref())));
        }
        text
    };
    let mut text = if param.required {
        format!("{takes}, required")
    } else if param.default.as_ref().is_some_and(Option::is_none) {
        format!("{takes}, not set by default")
    } else if let Some(Some(value)) = &param.default {
        format!(
            "{takes}, {} by default",
            value.sentence(param.unit.as_deref())
        )
    } else {
        takes
    };
    if let Some(phrase) = example_phrase(param) {
        text.push_str(&format!(", example {phrase}"));
    }
    if param.live {
        text.push_str(", and `set` changes it while a session runs");
    }
    text
}

/// What `orbe part` prints after a rating's value: how the datasheet means it, such as `, peak`
/// or `, mean with a 54.5 ms time constant, peak 5.5 A`, then ` (characterized load)` when the
/// sheet states no absolute maximum. Empty when it says neither.
pub fn rating_note(rating: &Rating) -> String {
    let basis = rating.basis.as_ref().map(basis_text).unwrap_or_default();
    let note = if rating.characterized {
        " (characterized load)"
    } else {
        ""
    };
    format!("{basis}{note}")
}

/// `, peak`, `, mean with a 54.5 ms time constant`, or that and `, peak 5.5 A`, from a
/// rating's `basis`.
fn basis_text(basis: &Value) -> String {
    if basis.as_str() == Some("peak") {
        return ", peak".into();
    }
    let sustained = &basis["sustained"];
    let average = match sustained["average"].as_str() {
        Some("rms") => "RMS",
        Some("mean") => "mean",
        _ => return String::new(),
    };
    let Some(seconds) = sustained["tau"]["value"].as_f64() else {
        return String::new();
    };
    let peak = &sustained["peak"];
    let peak = match (peak["value"].as_f64(), peak["unit"].as_str()) {
        (Some(value), Some(unit)) => format!(", peak {}", si_amount(value, unit)),
        _ => String::new(),
    };
    format!(
        ", {average} with a {} time constant{peak}",
        si_amount(seconds, "s")
    )
}

/// How `orbe part` prints an example: a number in its SI prefix, a boolean, or a choice or file
/// name.
fn example_phrase(param: &Param) -> Option<String> {
    let example = param.example.as_ref()?;
    Some(match example {
        Literal::Number(raw) => match param.unit.as_deref() {
            Some(unit) if unit != "1" => match raw.parse::<f64>() {
                Ok(value) if value.is_finite() => si_amount(value, unit),
                _ => format!("{raw} {unit}"),
            },
            _ => raw.clone(),
        },
        Literal::Name(name) => name.clone(),
        Literal::Bool(value) => value.to_string(),
    })
}

fn rank(card: &Card, words: &[String], joined: &str) -> Option<u8> {
    rank_fields(
        &card.name,
        &card.title,
        &[
            card.real.maker.as_deref().unwrap_or(""),
            card.real.number.as_deref().unwrap_or(""),
            card.description.as_deref().unwrap_or(""),
        ],
        card.categories.as_deref(),
        words,
        joined,
    )
}

fn rank_block(card: &BlockCard, words: &[String], joined: &str) -> Option<u8> {
    rank_fields(
        &card.name,
        &card.title,
        &[card.description.as_deref().unwrap_or("")],
        card.categories.as_deref(),
        words,
        joined,
    )
}

fn rank_fields(
    name: &str,
    title: &str,
    extras: &[&str],
    categories: Option<&[String]>,
    words: &[String],
    joined: &str,
) -> Option<u8> {
    let cats = categories.unwrap_or(&[]);
    let mut fields: Vec<&str> = Vec::with_capacity(2 + extras.len() + cats.len());
    fields.push(name);
    fields.push(title);
    fields.extend_from_slice(extras);
    for category in cats {
        fields.push(category);
    }
    let haystack = fields.join("\n").to_lowercase();
    let title_words = words_of(title);
    let name_words = words_of(name);
    let mut norm_tokens: Vec<String> = Vec::new();
    for field in &fields {
        norm_tokens.extend(hyphen_tokens(field));
    }
    norm_tokens.push(compact(name));
    // extras is [maker, number, description] on parts or [description] on Blocks.
    for extra in extras.iter().take(extras.len().saturating_sub(1)) {
        norm_tokens.push(compact(extra));
    }
    for category in cats {
        norm_tokens.push(compact(category));
        norm_tokens.extend(words_of(category));
    }
    norm_tokens.extend(name_words.iter().cloned());
    norm_tokens.extend(title_words.iter().cloned());
    norm_tokens.extend(pairs_of(&title_words));
    norm_tokens.extend(pairs_of(&name_words));
    let matches = words.iter().all(|word| {
        if haystack.contains(word) {
            return true;
        }
        let c = compact(word);
        !c.is_empty() && norm_tokens.iter().any(|tok| tok.starts_with(&c))
    });
    if !matches {
        return None;
    }
    let cid = compact(name);
    let cjoined = compact(joined);
    if name.eq_ignore_ascii_case(joined)
        || words.iter().any(|word| name.eq_ignore_ascii_case(word))
        || (!cjoined.is_empty() && cid == cjoined)
        || words.iter().any(|word| {
            let c = compact(word);
            !c.is_empty() && c == cid
        })
    {
        return Some(0);
    }
    let mut whole = name_words.clone();
    whole.extend(title_words.iter().cloned());
    for category in cats {
        whole.extend(words_of(category));
        whole.push(compact(category));
    }
    whole.extend(pairs_of(&title_words));
    whole.extend(pairs_of(&name_words));
    if words.iter().all(|word| {
        if whole.iter().any(|have| have == word) {
            return true;
        }
        let c = compact(word);
        !c.is_empty() && whole.iter().any(|have| have == &c)
    }) {
        return Some(1);
    }
    Some(2)
}

fn words_of(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| word.to_lowercase())
        .collect()
}

fn compact(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn hyphen_tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        .filter(|tok| tok.contains('-') || tok.contains('_'))
        .map(compact)
        .filter(|tok| !tok.is_empty())
        .collect()
}

fn pairs_of(words: &[String]) -> Vec<String> {
    words
        .windows(2)
        .map(|pair| format!("{}{}", pair[0], pair[1]))
        .collect()
}

fn build<'a>(
    id: &str,
    tree: &'a Node,
    files: &Folder,
    used_by: Vec<String>,
    ratings: Vec<Rating>,
    tree_of: &dyn Fn(&str) -> Option<&'a Node>,
) -> Result<Card, String> {
    let license = text(tree, "license").unwrap_or_default();
    Ok(Card {
        name: id.to_string(),
        title: text(tree, "title").unwrap_or_default(),
        version: text(tree, "version").unwrap_or_default(),
        hash: hash_files(
            files
                .iter()
                .map(|(path, bytes)| (path.as_str(), bytes.as_slice())),
        ),
        description: text(tree, "summary"),
        categories: list(tree, "tags"),
        real: real(tree),
        pins: pins(tree),
        params: tree
            .get("params")
            .and_then(Node::props)
            .unwrap_or_default()
            .iter()
            .filter_map(|prop| param(tree, &prop.key, tree_of))
            .collect(),
        ratings,
        not_simulated: gaps(tree),
        docs: docs(tree),
        files: card_files(id, &license, files)?,
        license,
        uses: uses(tree),
        used_by,
        buy: buy_links(tree),
        lit: threshold(tree, "lit"),
        dim: threshold(tree, "dim"),
        pressable: tree.get("controls").and_then(|c| c.get("press")).is_some(),
        holes: holes(tree),
    })
}

fn text(tree: &Node, key: &str) -> Option<String> {
    let value = tree.get(key).and_then(Node::str)?;
    (!value.trim().is_empty()).then(|| value.to_string())
}

fn list(tree: &Node, key: &str) -> Option<Vec<String>> {
    let items: Vec<String> = tree
        .get(key)?
        .items()?
        .iter()
        .filter_map(Node::str)
        .filter(|item| !item.trim().is_empty())
        .map(str::to_string)
        .collect();
    (!items.is_empty()).then_some(items)
}

fn real(tree: &Node) -> Real {
    let real = tree.get("real");
    let text = |key: &str| {
        real.and_then(|node| node.get(key))
            .and_then(Node::str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
    };
    Real {
        maker: text("maker"),
        number: text("number"),
        datasheet: text("datasheet"),
        generic: real
            .and_then(|node| node.get("generic"))
            .and_then(|node| node.to_value().as_bool())
            .unwrap_or(false),
    }
}

fn pins(tree: &Node) -> Vec<Pin> {
    tree.get("pins")
        .and_then(Node::props)
        .unwrap_or_default()
        .iter()
        .map(|prop| {
            let value = &prop.value;
            if let Some(items) = value.items() {
                if !items.is_empty() && items.iter().all(|item| item.number().is_some()) {
                    return Pin {
                        name: prop.key.clone(),
                        leads: Some(
                            items
                                .iter()
                                .filter_map(|item| item.number().map(|n| n as u64))
                                .collect(),
                        ),
                        refs: None,
                    };
                }
                if !items.is_empty() && items.iter().all(|item| item.str().is_some()) {
                    return Pin {
                        name: prop.key.clone(),
                        leads: None,
                        refs: Some(
                            items
                                .iter()
                                .filter_map(Node::str)
                                .map(str::to_string)
                                .collect(),
                        ),
                    };
                }
            }
            if let Some(refer) = value.str() {
                return Pin {
                    name: prop.key.clone(),
                    leads: None,
                    refs: Some(vec![refer.to_string()]),
                };
            }
            Pin {
                name: prop.key.clone(),
                leads: None,
                refs: None,
            }
        })
        .collect()
}

enum OwnDefault {
    Required,
    Unset,
    Value(Literal),
    Inherit,
}

/// The param `name` of the part `tree`. [`cards`] checks first that no part reaches itself.
fn param<'t>(
    tree: &'t Node,
    name: &str,
    tree_of: &dyn Fn(&str) -> Option<&'t Node>,
) -> Option<Param> {
    let decl = tree.get("params")?.get(name)?;
    let unit = decl.get("unit").and_then(Node::str);
    let explicit = decl
        .get("required")
        .is_some_and(|node| node.to_value().as_bool() != Some(false));
    let own = if explicit {
        OwnDefault::Required
    } else {
        match decl.get("default") {
            Some(node) if node.is_null() => OwnDefault::Unset,
            Some(node) => OwnDefault::Value(literal(node)),
            None => OwnDefault::Inherit,
        }
    };
    if let Some(choices) = decl.get("choices").and_then(Node::props) {
        let mut param = Param {
            name: name.to_string(),
            unit: None,
            is_bool: false,
            min: None,
            max: None,
            above: None,
            below: None,
            step: None,
            file: None,
            choices: Some(
                choices
                    .iter()
                    .map(|choice| Choice {
                        name: choice.key.clone(),
                        number: choice
                            .value
                            .get("real")
                            .and_then(|real| real.get("number"))
                            .and_then(Node::str)
                            .map(str::to_string),
                        tint: choice
                            .value
                            .get("tint")
                            .and_then(Node::str)
                            .map(str::to_string),
                    })
                    .collect(),
            ),
            required: false,
            default: None,
            example: example_of(decl),
            live: false,
        };
        apply_default(&mut param, own);
        return Some(param);
    }
    if decl.get("file").is_some() {
        let mut param = Param {
            name: name.to_string(),
            unit: None,
            is_bool: false,
            min: None,
            max: None,
            above: None,
            below: None,
            step: None,
            file: Some(
                decl.get("file")
                    .and_then(Node::str)
                    .unwrap_or("")
                    .to_string(),
            ),
            choices: None,
            required: false,
            default: None,
            example: example_of(decl),
            live: false,
        };
        apply_default(&mut param, own);
        return Some(param);
    }
    if decl
        .get("bool")
        .is_some_and(|node| node.bool() == Some(true))
    {
        let mut param = Param {
            name: name.to_string(),
            unit: None,
            is_bool: true,
            min: None,
            max: None,
            above: None,
            below: None,
            step: None,
            file: None,
            choices: None,
            required: false,
            default: None,
            example: example_of(decl),
            live: decl
                .get("live")
                .is_some_and(|live| live.bool() == Some(true)),
        };
        apply_default(&mut param, own);
        return Some(param);
    }
    if let Some(unit) = unit {
        let mut param = Param {
            name: name.to_string(),
            unit: Some(unit.to_string()),
            is_bool: false,
            min: decl.get("min").and_then(literal_or_none),
            max: decl.get("max").and_then(literal_or_none),
            above: decl.get("min_exclusive").and_then(literal_or_none),
            below: decl.get("max_exclusive").and_then(literal_or_none),
            step: decl.get("step").and_then(literal_or_none),
            file: None,
            choices: None,
            required: false,
            default: None,
            example: example_of(decl),
            live: decl
                .get("live")
                .is_some_and(|live| live.to_value().as_bool() == Some(true)),
        };
        apply_default(&mut param, own);
        return Some(param);
    }
    let child = tree.get("parts")?.props()?.iter().find_map(|inst| {
        let key = inst
            .value
            .props()?
            .iter()
            .find(|prop| passed(&prop.value) == Some(name))?;
        Some((inst.value.get("type")?.str()?, key.key.clone()))
    })?;
    let mut inner = param(tree_of(child.0)?, &child.1, tree_of)?;
    inner.name = name.to_string();
    if !matches!(own, OwnDefault::Inherit) {
        apply_default(&mut inner, own);
    }
    Some(inner)
}

fn apply_default(param: &mut Param, own: OwnDefault) {
    match own {
        OwnDefault::Unset => {
            param.required = false;
            param.default = Some(None);
            param.example = None;
        }
        OwnDefault::Value(value) => {
            param.required = false;
            param.default = Some(Some(value));
            param.example = None;
        }
        OwnDefault::Required | OwnDefault::Inherit => {
            param.required = true;
            param.default = None;
        }
    }
}

fn example_of(decl: &Node) -> Option<Literal> {
    decl.get("example").and_then(literal_or_none)
}

fn literal(node: &Node) -> Literal {
    literal_or_none(node).unwrap_or_else(|| Literal::Name(node.to_value().to_string()))
}

fn literal_or_none(node: &Node) -> Option<Literal> {
    if let Some(raw) = node.raw_number() {
        return Some(Literal::Number(raw.to_string()));
    }
    if let Some(value) = node.bool() {
        return Some(Literal::Bool(value));
    }
    node.str().map(|text| Literal::Name(text.to_string()))
}

/// The ratings of the part `id`, its own or else the ones its children share. Each part's are
/// worked out once and kept in `rated`, however many parts hold it.
fn ratings<'a>(
    id: &str,
    tree_of: &dyn Fn(&str) -> Option<&'a Node>,
    rated: &mut BTreeMap<String, Vec<Rating>>,
) -> Vec<Rating> {
    if let Some(found) = rated.get(id) {
        return found.clone();
    }
    let Some(tree) = tree_of(id) else {
        return Vec::new();
    };
    let found = shared_ratings(tree, tree_of, rated);
    rated.insert(id.to_string(), found.clone());
    found
}

fn shared_ratings<'a>(
    tree: &'a Node,
    tree_of: &dyn Fn(&str) -> Option<&'a Node>,
    rated: &mut BTreeMap<String, Vec<Rating>>,
) -> Vec<Rating> {
    let own = own_ratings(tree);
    if !own.is_empty() || tree.get("model").is_some() {
        return own;
    }
    let Some(parts) = tree.get("parts").and_then(Node::props) else {
        return Vec::new();
    };
    let mut found: Option<Vec<Rating>> = None;
    for inst in parts {
        let Some(ty) = inst.value.get("type").and_then(Node::str) else {
            continue;
        };
        let child_ratings = ratings(ty, tree_of, rated);
        if !child_ratings.iter().any(|r| r.value.is_some()) {
            continue;
        }
        if let Some(prev) = &found {
            if prev != &child_ratings {
                return Vec::new();
            }
            continue;
        }
        found = Some(child_ratings);
    }
    found.unwrap_or_default()
}

fn own_ratings(tree: &Node) -> Vec<Rating> {
    let Some(model) = tree.get("model") else {
        return Vec::new();
    };
    if model.get("kind").is_some() || model.get("ratings").is_some() {
        return model_ratings(model);
    }
    let bodies: Vec<(&str, Vec<Rating>)> = model
        .props()
        .unwrap_or_default()
        .iter()
        .map(|prop| (prop.key.as_str(), model_ratings(&prop.value)))
        .filter(|(_, list)| !list.is_empty())
        .collect();
    let Some((_, first)) = bodies.first() else {
        return Vec::new();
    };
    if bodies.iter().all(|(_, list)| list == first) {
        return first.clone();
    }
    bodies
        .into_iter()
        .flat_map(|(body, list)| {
            list.into_iter().map(move |mut rating| {
                rating.name = format!("{body}.{}", rating.name);
                rating
            })
        })
        .collect()
}

fn model_ratings(model: &Node) -> Vec<Rating> {
    model
        .get("ratings")
        .and_then(Node::props)
        .unwrap_or_default()
        .iter()
        .flat_map(|prop| {
            if prop.value.get("min").is_some() || prop.value.get("max").is_some() {
                return ["min", "max"]
                    .into_iter()
                    .filter_map(|end| {
                        prop.value
                            .get(end)
                            .and_then(|node| rating_value(format!("{}.{}", prop.key, end), node))
                    })
                    .collect::<Vec<_>>();
            }
            rating_value(prop.key.clone(), &prop.value)
                .into_iter()
                .collect()
        })
        .collect()
}

fn rating_value(name: String, node: &Node) -> Option<Rating> {
    if node.is_null() {
        return Some(Rating {
            name,
            value: None,
            unit: None,
            source: None,
            basis: None,
            characterized: false,
        });
    }
    let value_node = node.get("value")?;
    let value = if value_node.is_null() {
        None
    } else {
        Some(value_node.number()?)
    };
    let unit = node.get("unit").and_then(Node::str).map(str::to_string);
    if value.is_some() && unit.is_none() {
        return None;
    }
    let characterized = node
        .get("characterized")
        .and_then(|n| n.to_value().as_bool())
        .unwrap_or(false);
    Some(Rating {
        name,
        value,
        unit,
        source: node.get("source").map(Node::to_value),
        basis: node.get("basis").map(Node::to_value),
        characterized,
    })
}

fn gaps(tree: &Node) -> Vec<NotSimulated> {
    let mut out: Vec<NotSimulated> = tree
        .get("not_simulated")
        .and_then(Node::items)
        .unwrap_or_default()
        .iter()
        .filter_map(|item| {
            let pins: Vec<String> = item
                .get("pins")
                .and_then(Node::items)
                .unwrap_or_default()
                .iter()
                .filter_map(Node::str)
                .map(str::to_string)
                .collect();
            Some(NotSimulated {
                what: item.get("what")?.str()?.to_string(),
                why: item.get("why")?.str()?.to_string(),
                pins: (!pins.is_empty()).then_some(pins),
            })
        })
        .collect();
    for item in tree
        .get("accepted_warnings")
        .and_then(Node::items)
        .unwrap_or_default()
    {
        if let (Some(code), Some(pin), Some(why)) = (
            item.get("code").and_then(Node::str),
            item.get("pin").and_then(Node::str),
            item.get("why").and_then(Node::str),
        ) {
            out.push(NotSimulated {
                what: format!("accepted {code} on {pin}"),
                why: why.to_string(),
                pins: None,
            });
        }
    }
    out
}

fn buy_links(tree: &Node) -> Option<Vec<Buy>> {
    let items = tree.get("buy")?.items()?;
    let links: Vec<Buy> = items
        .iter()
        .filter_map(|item| {
            Some(Buy {
                seller: item.get("seller")?.str()?.to_string(),
                url: item.get("url")?.str()?.to_string(),
                checked: item.get("checked")?.str()?.to_string(),
            })
        })
        .collect();
    (!links.is_empty()).then_some(links)
}

fn docs(tree: &Node) -> Option<Vec<Doc>> {
    let props = tree.get("docs").and_then(Node::props)?;
    let docs: Vec<Doc> = props
        .iter()
        .map(|prop| Doc {
            name: prop.key.clone(),
            url: prop.value.str().map(str::to_string),
        })
        .collect();
    (!docs.is_empty()).then_some(docs)
}

/// Each file by path, with its licence: what the folder's REUSE.toml says of it, as REUSE 3.3
/// weighs that against the file's own SPDX line, or else that line, or else the item's.
fn card_files(id: &str, license: &str, files: &Folder) -> Result<Vec<CardFile>, String> {
    let reuse = match files.get(reuse::FILE) {
        Some(bytes) => {
            let text = std::str::from_utf8(bytes)
                .map_err(|_| format!("`{id}` {} is not UTF-8", reuse::FILE))?;
            Reuse::parse(text).map_err(|error| format!("`{id}` {error}"))?
        }
        None => Reuse::default(),
    };
    Ok(files
        .iter()
        .map(|(path, bytes)| CardFile {
            path: path.clone(),
            sha256: hex(&Sha256::digest(bytes)),
            bytes: bytes.len() as u64,
            license: file_license(&reuse, license, path, bytes),
        })
        .collect())
}

fn file_license(reuse: &Reuse, item_license: &str, path: &str, bytes: &[u8]) -> String {
    reuse
        .license(path, spdx(bytes))
        .unwrap_or_else(|| item_license.to_string())
}

fn spdx(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    for line in text.lines().take(40) {
        let line = comment_text(line);
        let Some(rest) = line.strip_prefix("SPDX-License-Identifier:") else {
            continue;
        };
        let id = comment_text(rest);
        if !id.is_empty() {
            return Some(id.to_string());
        }
    }
    None
}

fn comment_text(line: &str) -> String {
    let line = line.trim();
    let line = line
        .trim_start_matches("<!--")
        .trim_start_matches("//")
        .trim_start_matches('#')
        .trim_start_matches("/*")
        .trim_start_matches('*')
        .trim();
    line.trim_end_matches("-->")
        .trim_end_matches("*/")
        .trim()
        .to_string()
}

fn uses(tree: &Node) -> BTreeMap<String, String> {
    tree.get("uses")
        .and_then(Node::props)
        .unwrap_or_default()
        .iter()
        .filter_map(|prop| Some((prop.key.clone(), prop.value.str()?.to_string())))
        .collect()
}

fn holes(tree: &Node) -> Option<Holes> {
    let holes = tree.get("holes")?;
    let strips = holes
        .get("strips")?
        .items()?
        .iter()
        .map(|strip| {
            strip
                .items()
                .unwrap_or_default()
                .iter()
                .filter_map(Node::str)
                .map(str::to_string)
                .collect()
        })
        .collect();
    Some(Holes {
        depth: holes.get("depth")?.number()?,
        strips,
    })
}

fn threshold(tree: &Node, name: &str) -> Option<Threshold> {
    let reading = tree
        .get("readings")
        .and_then(|readings| readings.get(name))?;
    let above = reading.get("above")?;
    Some(Threshold {
        of: reading.get("of")?.str()?.to_string(),
        above: above.get("value")?.number()?,
        unit: above.get("unit")?.str()?.to_string(),
    })
}

fn quoted(names: &[String]) -> String {
    names
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A present `"default"` reads as `Some`, so `null` stays `Some(None)` rather than reading as
/// absent.
fn null_default<'de, D>(deserializer: D) -> Result<Option<Option<Literal>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<Literal>::deserialize(deserializer).map(Some)
}

fn skip_false(value: &bool) -> bool {
    !*value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_spdx_line_overrides_the_part_license() {
        let bytes = b"// SPDX-License-Identifier: CC-BY-SA-4.0\n{}\n";
        let none = Reuse::default();
        assert_eq!(
            file_license(&none, "MIT OR Apache-2.0", "part.jsonc", bytes),
            "CC-BY-SA-4.0"
        );
        assert_eq!(
            spdx(b"/* SPDX-License-Identifier: MIT */\n"),
            Some("MIT".into())
        );
        assert_eq!(
            spdx(b"<!-- SPDX-License-Identifier: Apache-2.0 -->\n"),
            Some("Apache-2.0".into())
        );
        assert_eq!(
            file_license(
                &none,
                "MIT OR Apache-2.0",
                "part.jsonc",
                b"{\"license\": \"MIT OR Apache-2.0\"}\n"
            ),
            "MIT OR Apache-2.0"
        );
        assert_eq!(file_license(&none, "MIT", "a.glb", b"not utf8 \xff"), "MIT");
    }

    #[test]
    fn a_param_default_is_a_number_or_a_bare_choice_name() {
        let mut sources = crate::source::Sources::new(std::path::Path::new(""));
        let file = sources.add(
            std::path::Path::new("part.jsonc"),
            r#"{
                "params": {
                    "delay": { "unit": "s", "default": 0.001, "example": 1, "min_exclusive": 0, "max_exclusive": 1 },
                    "color": { "default": "red", "choices": { "red": {}, "green": {} } },
                    "initial": { "unit": "V", "default": null },
                    "resistance": { "unit": "ohm", "required": true, "min_exclusive": 0, "example": 220 },
                    "tint": { "required": true, "example": "red", "choices": { "red": {}, "green": {} } }
                }
            }"#
            .to_string(),
        );
        let tree =
            crate::syntax::parse(&sources, file, &mut crate::diagnostic::Findings::default())
                .expect("fixture parses");
        let none = |_name: &str| None;
        let delay = param(&tree, "delay", &none).unwrap();
        let json = serde_json::to_value(&delay).unwrap();
        assert_eq!(json["default"], serde_json::json!(0.001));
        assert_eq!(json["above"], serde_json::json!(0));
        assert_eq!(json["below"], serde_json::json!(1));
        assert_eq!(json["unit"], "s");
        assert_eq!(json["default"].to_string(), "0.001");
        assert!(json.get("example").is_none());
        assert_eq!(
            param_sentence(&delay),
            "a value in s above 0 and below 1, 0.001 s by default"
        );

        let resistance = param(&tree, "resistance", &none).unwrap();
        let json = serde_json::to_value(&resistance).unwrap();
        assert_eq!(json["example"], serde_json::json!(220));
        assert_eq!(
            param_sentence(&resistance),
            "a value in ohm above 0, required, example 220 ohm"
        );
        let tint = param(&tree, "tint", &none).unwrap();
        assert_eq!(
            param_sentence(&tint),
            "one of `red`, `green`, required, example red"
        );

        let color = param(&tree, "color", &none).unwrap();
        let json = serde_json::to_value(&color).unwrap();
        assert_eq!(json["default"], "red");
        assert_eq!(
            param_sentence(&color),
            "one of `red`, `green`, \"red\" by default"
        );

        let initial = param(&tree, "initial", &none).unwrap();
        let json = serde_json::to_value(&initial).unwrap();
        assert!(json["default"].is_null());
        assert_eq!(param_sentence(&initial), "a value in V, not set by default");
    }
}
