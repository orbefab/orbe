//! Builds a registry from a folder that holds `registry.jsonc`, `parts/<id>/` and
//! `blocks/<id>/`: an index, one record per item version, every file once by its SHA-256, and
//! the JSON Schemas of both records and index. `docs/registry.md` is the contract a client
//! reads it by.

pub mod budget;
mod installed;
mod item;
mod own_part;
pub use own_part::{OwnPartProblem, own_part_problem};
pub mod pattern;
mod publish;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use orbe_scene::{Diagnostic, Folder, Missing, Version};
use schemars::generate::SchemaSettings;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub use installed::{UNBUILT_DIR, place_part, place_part_with};
pub use item::{
    BlockItem, Dependency, File, Format, Head, Index, Item, Kind, PartItem, Row, file_url,
};
pub use publish::{publish, read_built, read_output, unbumped};

/// The contract's version, which every index and record carries.
pub const FORMAT: u32 = 1;
/// The address of the index.
pub const INDEX: &str = "index";
pub const ITEM_SCHEMA: &str = "item.schema.json";
pub const INDEX_SCHEMA: &str = "index.schema.json";
/// The file at the root of a registry's source that names the registry.
pub const MANIFEST: &str = "registry.jsonc";
/// A file over this many bytes is named in the build's warnings.
pub const LARGE: u64 = 1_000_000;
/// Ids no item takes in any registry: the index's address, and the names Windows keeps for
/// devices, which no folder there can have.
pub const RESERVED: [&str; 25] = [
    "index", "con", "prn", "aux", "nul", "com0", "com1", "com2", "com3", "com4", "com5", "com6",
    "com7", "com8", "com9", "lpt0", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8",
    "lpt9",
];

#[derive(Debug, PartialEq)]
pub enum Error {
    /// The source holds something a registry cannot: a part that does not read, a Block whose
    /// parts are missing, two items with one name.
    Invalid(String),
    /// A part file or a Block scene the reader `orbe check` uses would refuse, with those findings.
    Check(Vec<Diagnostic>),
    /// The output folder already holds files.
    NotEmpty(PathBuf),
    /// A file could not be read or written.
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(message) | Error::Io(message) => f.write_str(message),
            Error::Check(found) => f.write_str(&Diagnostic::list(found)),
            Error::NotEmpty(out) => write!(
                f,
                "{} is not empty, and a registry is written into an empty folder",
                out.display()
            ),
        }
    }
}

impl Error {
    /// What to try next. Empty when the message is the whole failure.
    pub fn hint(&self) -> &'static str {
        match self {
            Error::Invalid(message) if message.contains(" has no registry.jsonc,") => {
                "write registry.jsonc in that folder"
            }
            Error::Invalid(message) if message.starts_with("no folder at ") => {
                "name the folder that holds registry.jsonc, parts/ and blocks/"
            }
            Error::Invalid(_) => {
                "fix the part or Block it names. docs/registry.md says what a registry holds"
            }
            Error::NotEmpty(_) => "name a new folder, or empty this one first",
            Error::Check(_) | Error::Io(_) => "",
        }
    }
}

fn io_error(path: &Path, error: io::Error) -> Error {
    Error::Io(format!("{}: {error}", path.display()))
}

/// A registry, before it is written.
pub struct Registry {
    /// The items built from the source, by name and version.
    pub items: Vec<Item>,
    /// Every file of the registry by its `/`-separated path from the registry's root.
    pub output: BTreeMap<String, Vec<u8>>,
    pub report: Report,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    pub parts: usize,
    pub blocks: usize,
    /// Files the built records list, once per record that lists them.
    pub listed: usize,
    /// Files stored under `files/`, once per distinct content.
    pub stored: usize,
    /// Every file the registry holds: index, schemas, records and stored files.
    pub files: usize,
    pub bytes: u64,
    pub missing: Gaps,
    /// Files a publisher may not mean to publish.
    pub notices: Vec<Notice>,
}

impl Report {
    /// One sentence per kind of item that lacks something, then one per notice.
    pub fn warnings(&self) -> Vec<String> {
        let mut lines = self.missing.warnings();
        lines.extend(self.notices.iter().map(Notice::to_string));
        lines
    }
}

/// What the items lack, counted. A part or a Block shows a missing field as absent.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Gaps {
    pub parts: Missing,
    pub blocks: BlockGaps,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BlockGaps {
    pub blocks: usize,
    pub description: usize,
    pub categories: usize,
}

impl Gaps {
    /// One sentence per kind of item that lacks something.
    pub fn warnings(&self) -> Vec<String> {
        let p = &self.parts;
        let b = &self.blocks;
        let mut lines = Vec::new();
        if [p.description, p.categories, p.docs, p.datasheet_url, p.buy] != [0; 5] {
            lines.push(p.to_string());
        }
        if [b.description, b.categories] != [0; 2] {
            lines.push(format!(
                "{} Blocks: {} lack a description, {} lack categories",
                b.blocks, b.description, b.categories
            ));
        }
        lines
    }
}

/// A file the build publishes that its author may not mean to.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Notice {
    /// The item, as `<id>@<version>`.
    pub item: String,
    pub path: String,
    pub bytes: u64,
    pub why: Why,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Why {
    /// A segment of its path starts with a dot.
    Hidden,
    /// It is over [`LARGE`] bytes.
    Large,
}

impl fmt::Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Notice {
            item, path, bytes, ..
        } = self;
        match self.why {
            Why::Hidden => write!(
                f,
                "{item} publishes the hidden file `{path}`, since a file in an item's folder is published unless it is build output"
            ),
            Why::Large => write!(f, "{item} publishes `{path}`, {bytes} bytes, over 1 MB"),
        }
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} parts and {} Blocks: {} records list {} files. {} files are stored by hash. {} files, {} bytes in all",
            self.parts,
            self.blocks,
            self.parts + self.blocks,
            self.listed,
            self.stored,
            self.files,
            self.bytes
        )
    }
}

/// `registry.jsonc`: which registry the source builds, and which parts search leaves out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    #[allow(dead_code, reason = "parsing it checks the format")]
    format: Format,
    name: String,
    #[serde(default)]
    homepage: Option<String>,
    /// Part ids search and the parts list leave out. Absent offers every part.
    #[serde(default)]
    unlisted: Vec<String>,
    /// Part and Block ids only a build with the preview gate open publishes.
    #[serde(default)]
    unlaunched: Vec<String>,
    /// What is wrong with a published version, by `<id>@<version>`.
    #[serde(default)]
    notices: Notices,
}

/// What is wrong with a published version, by `<id>@<version>`, as `registry.jsonc` holds it.
pub type Notices = BTreeMap<String, String>;

/// The notices `src`'s `registry.jsonc` gives.
pub fn notices(src: &Path) -> Result<Notices, Error> {
    Ok(manifest(src)?.notices)
}

/// Gives each index row its notice, and takes it from a row `notices` does not name. Each name
/// no row has comes back, since a notice nobody sees is a mistake at a release. A working tree
/// holds only the newest version, so there it is not.
pub fn set_notices(index: &mut Index, notices: &Notices) -> Vec<String> {
    let mut left: BTreeSet<&String> = notices.keys().collect();
    for row in &mut index.items {
        let at = item::address(&row.name, &row.version);
        left.remove(&at);
        row.notice = notices.get(&at).cloned();
    }
    left.into_iter().cloned().collect()
}

fn manifest(src: &Path) -> Result<Manifest, Error> {
    let path = src.join(MANIFEST);
    if fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(linked(&path));
    }
    let text = match orbe_scene::read_file(&path).and_then(|bytes| {
        String::from_utf8(bytes).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "stream did not contain valid UTF-8",
            )
        })
    }) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(Error::Invalid(format!(
                "{} has no {MANIFEST}, which names the registry: {{ \"format\": 1, \"name\": \"@<id>\" }}",
                src.display()
            )));
        }
        Err(error) => return Err(io_error(&path, error)),
    };
    let manifest: Manifest =
        jsonc_parser::parse_to_serde_value(&text, &jsonc_parser::ParseOptions::default())
            .map_err(|error| Error::Invalid(format!("{}: {error}", path.display())))?;
    if !orbe_scene::is_registry_name(&manifest.name) {
        return Err(Error::Invalid(format!(
            "{} names `{}`, and a registry's name is `@` and an id, such as `@acme`",
            path.display(),
            manifest.name
        )));
    }
    for (at, text) in &manifest.notices {
        let named = at
            .split_once('@')
            .is_some_and(|(id, version)| is_item_id(id) && Version::parse(version).is_some());
        if !named || text.trim().is_empty() {
            return Err(Error::Invalid(format!(
                "{} gives a notice for `{at}`, and a notice is a sentence for one version, such as \"lamp@1.2.0\": \"1.2.0 rates the current at 2 A. The sheet says 0.2 A.\"",
                path.display()
            )));
        }
    }
    if let Some(homepage) = &manifest.homepage
        && !homepage.starts_with("https://")
    {
        return Err(Error::Invalid(format!(
            "{} gives the homepage `{homepage}`, and a homepage is an https:// URL",
            path.display()
        )));
    }
    Ok(manifest)
}

/// The part ids in `manifest.unlisted`. An id that is not a part in `parts` is an error that names it.
fn unlisted(
    manifest: &Manifest,
    parts: &BTreeMap<String, Folder>,
) -> Result<BTreeSet<String>, Error> {
    let hidden: BTreeSet<String> = manifest.unlisted.iter().cloned().collect();
    if let Some(id) = hidden.iter().find(|id| !parts.contains_key(id.as_str())) {
        return Err(Error::Invalid(format!(
            "{MANIFEST} names `{id}` in unlisted, and no part has that id"
        )));
    }
    Ok(hidden)
}

/// Takes the ids in `manifest.unlaunched` out of `parts`, `blocks` and `hidden`, unless the preview
/// gate is open. An id that names no part and no Block is an error that names it.
fn leave_out_unlaunched(
    manifest: &Manifest,
    parts: &mut BTreeMap<String, Folder>,
    blocks: &mut BTreeMap<String, Folder>,
    hidden: &mut BTreeSet<String>,
) -> Result<(), Error> {
    for id in &manifest.unlaunched {
        if !parts.contains_key(id) && !blocks.contains_key(id) {
            return Err(Error::Invalid(format!(
                "{MANIFEST} names `{id}` in unlaunched, and no part or Block has that id"
            )));
        }
    }
    if !own_part::open() {
        for id in &manifest.unlaunched {
            parts.remove(id);
            blocks.remove(id);
            hidden.remove(id);
        }
    }
    Ok(())
}

/// Reads `src`, which holds `registry.jsonc` and `parts/<id>/` and `blocks/<id>/` folders, into
/// a registry. Only folders there are items. Every published file in an item's folder is one of
/// its files. Build output is left out, and so are `model.py` and `asset.json`. The error is a
/// sentence that says what does not read, or the findings `orbe check` would print for an
/// installed copy of a part or a Block.
pub fn build(src: &Path) -> Result<Registry, Error> {
    match fs::metadata(src) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(Error::Invalid(format!("no folder at {}", src.display()))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(Error::Invalid(format!("no folder at {}", src.display())));
        }
        Err(error) => return Err(io_error(src, error)),
    }
    let manifest = manifest(src)?;
    let mut parts = folders(src, "parts")?;
    let mut blocks = folders(src, "blocks")?;
    let mut hidden = unlisted(&manifest, &parts)?;
    leave_out_unlaunched(&manifest, &mut parts, &mut blocks, &mut hidden)?;
    for (id, files) in &blocks {
        match own_part_problem(id, files) {
            Ok(()) => {}
            Err(OwnPartProblem::Refused(detail)) => {
                return Err(Error::Invalid(format!("blocks/{id} {detail}")));
            }
            Err(OwnPartProblem::Unread { finding, .. }) => {
                return Err(Error::Check(vec![*finding]));
            }
        }
    }
    if parts.is_empty() && blocks.is_empty() {
        return Err(Error::Invalid(format!(
            "{} holds no part in parts/ and no Block in blocks/",
            src.display()
        )));
    }
    if let Some(id) = parts.keys().find(|id| blocks.contains_key(*id)) {
        return Err(Error::Invalid(format!(
            "`{id}` is both a part and a Block, and one name names one item"
        )));
    }
    // The reader `orbe check` starts with. A file it refuses is not also compiled.
    let refused = reader_findings(&parts, &blocks);
    if !refused.is_empty() {
        return Err(Error::Check(refused));
    }
    let cards = orbe_scene::cards(&parts).map_err(Error::Invalid)?;
    let mut block_cards = Vec::new();
    for (id, files) in &blocks {
        block_cards.push(orbe_scene::block_card(id, files, &cards).map_err(Error::Invalid)?);
    }
    // The rest of `orbe check`: load the folders and compile, once per part and once per Block.
    match installed::refusal(&parts, &blocks, &cards) {
        Some(installed::Refusal::Outside(lines)) => return Err(Error::Invalid(lines.join("\n"))),
        Some(installed::Refusal::Check(found)) => return Err(Error::Check(found)),
        Some(installed::Refusal::Layout(line)) => return Err(Error::Invalid(line)),
        None => {}
    }
    let gaps = Gaps {
        parts: orbe_scene::missing_fields(&cards),
        blocks: BlockGaps {
            blocks: block_cards.len(),
            description: block_cards
                .iter()
                .filter(|b| b.description.is_none())
                .count(),
            categories: block_cards
                .iter()
                .filter(|b| b.categories.is_none())
                .count(),
        },
    };
    let mut items: Vec<Item> = cards.into_iter().map(Item::from).collect();
    items.extend(block_cards.into_iter().map(Item::from));
    for item in &items {
        validate_item(item)
            .map_err(|detail| Error::Invalid(format!("{} {detail}", item.address())))?;
    }
    items.sort_by(|a, b| a.head().name.cmp(&b.head().name));

    let mut output = BTreeMap::new();
    let mut rows = Vec::new();
    let mut listed = 0;
    let mut notices = Vec::new();
    for item in &items {
        let record = json(item);
        let show = !hidden.contains(&item.head().name);
        rows.push(item.row(&record, show));
        output.insert(format!("{}.json", item.address()), record);
        let name = &item.head().name;
        let folder = parts.get(name).or(blocks.get(name));
        for file in &item.head().files {
            listed += 1;
            notices.extend(notice(item, file));
            let bytes = folder.and_then(|folder| folder.get(&file.path));
            output.insert(
                file.url.clone(),
                bytes.expect("a card lists its folder's files").clone(),
            );
        }
    }
    rows.sort_by_key(|row| (row.name.clone(), Version::parse(&row.version)));
    for item in &items {
        let Some(folder) = parts
            .get(&item.head().name)
            .or(blocks.get(&item.head().name))
        else {
            continue;
        };
        validate_record(&item.head().files, Some(folder), &item.head().hash)
            .map_err(Error::Invalid)?;
    }
    let mut index = Index {
        schema: INDEX_SCHEMA.to_string(),
        format: Format,
        name: manifest.name,
        homepage: manifest.homepage,
        items: rows,
    };
    set_notices(&mut index, &manifest.notices);
    validate_index(&index).map_err(Error::Invalid)?;
    output.insert(format!("{INDEX}.json"), json(&index));
    output.insert(ITEM_SCHEMA.to_string(), json(&schema::<Item>()));
    output.insert(INDEX_SCHEMA.to_string(), json(&schema::<Index>()));
    let stored = output
        .keys()
        .filter(|path| path.starts_with("files/"))
        .count();
    let report = Report {
        parts: parts.len(),
        blocks: blocks.len(),
        listed,
        stored,
        files: output.len(),
        bytes: output.values().map(|bytes| bytes.len() as u64).sum(),
        missing: gaps,
        notices,
    };
    Ok(Registry {
        items,
        output,
        report,
    })
}

/// Findings the part-file reader and the scene reader report, in the order `orbe check` prints.
fn reader_findings(
    parts: &BTreeMap<String, Folder>,
    blocks: &BTreeMap<String, Folder>,
) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for (id, files) in parts {
        found.extend(orbe_scene::part_findings(id, files));
    }
    for (id, files) in blocks {
        found.extend(orbe_scene::block_findings(id, files));
    }
    found.sort_by(|a, b| {
        (&a.file, a.line, a.column, a.code, &a.message)
            .cmp(&(&b.file, b.line, b.column, b.code, &b.message))
    });
    found.dedup();
    found
}

fn notice(item: &Item, file: &File) -> Vec<Notice> {
    let at = |why| Notice {
        item: item.address(),
        path: file.path.clone(),
        bytes: file.bytes,
        why,
    };
    let mut found = Vec::new();
    if file.path.split('/').any(|segment| segment.starts_with('.')) {
        found.push(at(Why::Hidden));
    }
    if file.bytes > LARGE {
        found.push(at(Why::Large));
    }
    found
}

/// Whether `out` is a folder already. One that holds anything is [`Error::NotEmpty`], since
/// [`Registry::write`] never mixes a registry with files of an earlier one. A caller asks before
/// [`build`], which takes seconds.
pub fn out_exists(out: &Path) -> Result<bool, Error> {
    match fs::read_dir(out) {
        Ok(mut entries) => match entries.next() {
            Some(_) => Err(Error::NotEmpty(out.to_path_buf())),
            None => Ok(true),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error(out, error)),
    }
}

impl Registry {
    /// Writes every file into `out`, which must be missing or empty, so a registry never mixes
    /// with files of an earlier one. The files go into a sibling folder first, which becomes
    /// `out` once all are written, so a failed write leaves no partial registry to serve.
    pub fn write(&self, out: &Path) -> Result<(), Error> {
        let exists = out_exists(out)?;
        let out = std::path::absolute(out).map_err(|e| io_error(out, e))?;
        let (Some(parent), Some(name)) = (out.parent(), out.file_name()) else {
            return Err(Error::Io(format!("{} names no folder", out.display())));
        };
        fs::create_dir_all(parent).map_err(|e| io_error(parent, e))?;
        let stage = parent.join(format!(
            ".{}.partial-{}",
            name.to_string_lossy(),
            std::process::id()
        ));
        fs::create_dir(&stage).map_err(|e| io_error(&stage, e))?;
        let written = self.write_into(&stage).and_then(|()| {
            if exists {
                fs::remove_dir(&out).map_err(|e| io_error(&out, e))?;
            }
            fs::rename(&stage, &out).map_err(|e| io_error(&out, e))
        });
        if written.is_err() {
            let _ = fs::remove_dir_all(&stage);
        }
        written
    }

    fn write_into(&self, dir: &Path) -> Result<(), Error> {
        for (rel, bytes) in &self.output {
            let path = dir.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| io_error(parent, e))?;
            }
            fs::write(&path, bytes).map_err(|e| io_error(&path, e))?;
        }
        Ok(())
    }
}

/// The JSON Schema of `T` as the registry serves it.
pub fn schema<T: schemars::JsonSchema>() -> schemars::Schema {
    SchemaSettings::draft2020_12()
        .for_serialize()
        .into_generator()
        .into_root_schema_for::<T>()
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn json<T: Serialize>(value: &T) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(value).expect("a record serializes");
    bytes.push(b'\n');
    bytes
}

/// Whether Windows keeps `stem` for a device, so no file or folder there can be named it, with
/// or without an extension.
fn is_device(stem: &str) -> bool {
    let stem = stem.to_ascii_lowercase();
    RESERVED[1..].contains(&stem.as_str())
}

/// Two paths of one set that a disk that ignores case holds at one name, as two files one case
/// apart are, or a file and a folder, or two folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaseClash<'a> {
    /// The path seen first, and the name in it that clashes, a folder with a trailing `/` or
    /// the path itself.
    pub first: (&'a str, &'a str),
    /// The path that clashes with it, and its name.
    pub second: (&'a str, &'a str),
}

impl CaseClash<'_> {
    /// The two paths, each after `prefix`, and why they clash.
    pub fn describe(&self, prefix: &str) -> String {
        let ((first, a), (second, b)) = (self.first, self.second);
        if first == second {
            return format!("`{prefix}{first}` twice");
        }
        if first.to_lowercase() == second.to_lowercase() {
            return format!(
                "`{prefix}{first}` and `{prefix}{second}`, which are one file on a disk that ignores case"
            );
        }
        if a.trim_end_matches('/') == b.trim_end_matches('/') {
            let (file, folder) = if a.ends_with('/') {
                (second, first)
            } else {
                (first, second)
            };
            return format!(
                "`{prefix}{file}` as a file and `{prefix}{folder}` inside it as a folder"
            );
        }
        let what = |name: &str| {
            if name.ends_with('/') {
                format!("the folder `{name}`")
            } else {
                format!("the file `{name}`")
            }
        };
        format!(
            "`{prefix}{first}` and `{prefix}{second}`, and a disk that ignores case holds {} and {} at one name",
            what(a),
            what(b)
        )
    }
}

/// The first [`CaseClash`] among `paths`, each a file's path with `/` between names. Every
/// file and every folder above one is compared by its case-folded name, so writing the set
/// cannot stop part way on any disk. A file listed twice clashes with itself, since one of the
/// two writes would find the other there.
pub fn case_clash<'a>(paths: impl IntoIterator<Item = &'a str>) -> Option<CaseClash<'a>> {
    let mut folded: BTreeMap<String, (&str, &str)> = BTreeMap::new();
    for path in paths {
        let folders = path.match_indices('/').map(|(at, _)| &path[..=at]);
        for name in folders.chain([path]) {
            let key = name.trim_end_matches('/').to_lowercase();
            match folded.get(&key) {
                Some(&(by, seen)) if seen != name || name == path => {
                    return Some(CaseClash {
                        first: (by, seen),
                        second: (path, name),
                    });
                }
                Some(_) => {}
                None => {
                    folded.insert(key, (path, name));
                }
            }
        }
    }
    None
}

/// Why `path`, a file's `/`-separated path in its item's folder, is not one a registry can
/// serve to every platform. `None` when it is.
pub fn path_problem(path: &str) -> Option<&'static str> {
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Some("an empty, `.` or `..` segment");
        }
        if segment
            .chars()
            .any(|c| is_control(c) || r#"\:*?"<>|"#.contains(c))
        {
            return Some("a backslash, a control character or one of :*?\"<>|");
        }
        if segment.ends_with(['.', ' ']) {
            return Some("a name that ends in a dot or a space");
        }
        if segment.len() > 255 {
            return Some("a name longer than the 255 bytes a disk holds");
        }
        // Windows drops the spaces before the first dot too, so `con .txt` is the device.
        if is_device(
            segment
                .split('.')
                .next()
                .unwrap_or(segment)
                .trim_end_matches(' '),
        ) {
            return Some("a name Windows keeps for a device");
        }
    }
    None
}

/// The files a Block ships, for a message that names them.
pub const BLOCK_FILES: &str = "block.jsonc, scene.jsonc, README.md, firmware/NOTICE, firmware/LICENSE-<name>, the sketch's .ino, .h, .c and .cpp files in firmware/<sketch>/, its .hex and .bin images in build/, and .test and .screen files in tests/";

/// Whether `path` is a file a Block ships: [`BLOCK_FILES`]. Every name in it starts with a
/// letter, a digit or `_`, and holds only those, `-` and `.`. `orbe add` writes every file of
/// a Block but `block.jsonc` into the project, so a Block can write nothing else there.
pub fn is_block_file(path: &str) -> bool {
    let names: Vec<&str> = path.split('/').collect();
    if !names.iter().all(|name| is_plain_name(name)) {
        return false;
    }
    let ends = |name: &str, extensions: &[&str]| {
        name.rsplit_once('.')
            .is_some_and(|(stem, extension)| !stem.is_empty() && extensions.contains(&extension))
    };
    match names.as_slice() {
        ["block.jsonc" | "scene.jsonc" | "README.md"] | ["firmware", "NOTICE"] => true,
        ["firmware", name] => name.len() > "LICENSE-".len() && name.starts_with("LICENSE-"),
        ["firmware", _, name] => ends(name, &["ino", "h", "c", "cpp"]),
        ["build", name] => ends(name, &["hex", "bin"]),
        ["tests", name] => ends(name, &["test", "screen"]),
        _ => false,
    }
}

fn is_plain_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
}

/// Whether `c` is a control character, a format character or a line or paragraph separator:
/// Unicode's categories Cc, Cf, Zl and Zp. A terminal runs an escape sequence from the first,
/// and the others reorder or hide text, as a right-to-left override does, so source shown in
/// an editor reads differently from what a compiler reads.
pub fn is_control(c: char) -> bool {
    use unicode_general_category::{GeneralCategory, get_general_category};
    matches!(
        get_general_category(c),
        GeneralCategory::Control
            | GeneralCategory::Format
            | GeneralCategory::LineSeparator
            | GeneralCategory::ParagraphSeparator
    )
}

/// The first [`is_control`] character in `text` other than a newline or a tab. Text a
/// registry serves holds none, so no terminal or editor that shows it runs an escape sequence
/// from it or shows it reordered.
pub fn control_char(text: &str) -> Option<char> {
    text.chars()
        .find(|&c| is_control(c) && !matches!(c, '\n' | '\t'))
}

/// `text` with each [`is_control`] character but a newline and a tab written as its escape,
/// such as `\u{1b}`. Every message that quotes text a registry served goes through it, and
/// so does everything `orbe add`, `part`, `search` and `blocks` print, so none carries one,
/// whatever check that text has or has not passed.
pub fn shown(text: &str) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if is_control(c) && !matches!(c, '\n' | '\t') {
            let _ = write!(out, "{}", c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// Where in `value` a string or a key holds a [`control_char`], such as
/// `` `notSimulated[0].text` ``. `None` when nothing does. What it names holds only clean keys.
fn control_at(value: &Value, at: &str) -> Option<String> {
    match value {
        Value::String(text) => control_char(text).map(|_| format!("`{at}`")),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .find_map(|(i, item)| control_at(item, &format!("{at}[{i}]"))),
        Value::Object(fields) => fields.iter().find_map(|(key, item)| {
            if control_char(key).is_some() {
                return Some(if at.is_empty() {
                    "a key".to_string()
                } else {
                    format!("a key of `{at}`")
                });
            }
            let path = if at.is_empty() {
                key.clone()
            } else {
                format!("{at}.{key}")
            };
            control_at(item, &path)
        }),
        _ => None,
    }
}

fn control_problem(value: &Value) -> Result<(), String> {
    match control_at(value, "") {
        Some(at) => Err(format!(
            "holds a control character in {at}, and registry text holds none but newline and tab"
        )),
        None => Ok(()),
    }
}

/// Reads `bytes` as JSON once, with [`strict_value`], refuses any control character
/// [`control_char`] names in it, then builds `T` from that same value. The bytes are never
/// read a second time, so what the check passed is what orbe reads, field by field.
fn parse_clean<T: serde::de::DeserializeOwned>(bytes: &[u8], what: &str) -> Result<T, String> {
    let value = strict_value(bytes).map_err(|error| format!("is not {what}: {error}"))?;
    control_problem(&value)?;
    serde_json::from_value(value)
        .map_err(|error| format!("is not {what}: {}", shown(&error.to_string())))
}

/// The JSON value in `bytes`, refusing a key written twice in one object. Keys are compared
/// after their escapes are read, so `"a"` and `"\u0061"` are one key. Each object's keys are
/// looked up in its own map, so the check takes time in step with the file. The error is
/// [`shown`].
pub fn strict_value(bytes: &[u8]) -> Result<Value, String> {
    use serde::de::DeserializeSeed;
    let mut reader = serde_json::Deserializer::from_slice(bytes);
    let value = StrictValue
        .deserialize(&mut reader)
        .and_then(|value| reader.end().map(|()| value))
        .map_err(|error| shown(&error.to_string()))?;
    Ok(value)
}

/// Reads one JSON value as `serde_json::Value` does, but refuses a key written twice.
struct StrictValue;

impl<'de> serde::de::DeserializeSeed<'de> for StrictValue {
    type Value = Value;

    fn deserialize<D: serde::Deserializer<'de>>(self, reader: D) -> Result<Value, D::Error> {
        reader.deserialize_any(self)
    }
}

impl<'de> serde::de::Visitor<'de> for StrictValue {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_string()))
    }

    fn visit_string<E>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut items: A) -> Result<Value, A::Error> {
        let mut list = Vec::new();
        while let Some(item) = items.next_element_seed(StrictValue)? {
            list.push(item);
        }
        Ok(Value::Array(list))
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut fields: A) -> Result<Value, A::Error> {
        let mut object = serde_json::Map::new();
        while let Some(key) = fields.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(serde::de::Error::custom(format!(
                    "`{}` is listed twice",
                    shown(&key)
                )));
            }
            let value = fields.next_value_seed(StrictValue)?;
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }
}

/// The index in `bytes`. The error is the detail after the index URL.
pub fn read_index(bytes: &[u8]) -> Result<Index, String> {
    parse_clean(bytes, "a registry index")
}

/// The record in `bytes`, when [`validate_item`] accepts it. The error is the detail after the
/// record URL.
pub fn read_item(bytes: &[u8]) -> Result<Item, String> {
    let item: Item = parse_clean(bytes, "a registry record")?;
    head_problem(&item)?;
    block_files_problem(&item)?;
    Ok(item)
}

/// Why a client would refuse `item`: a text field holds a control character, its name is not an
/// id, its hash is not a folder hash, or a Block lists a file a Block does not ship. The
/// sentence is the detail after the record URL.
pub fn validate_item(item: &Item) -> Result<(), String> {
    control_problem(&serde_json::to_value(item).expect("a record serializes"))?;
    head_problem(item)?;
    block_files_problem(item)
}

/// Whether `name` is an item's id: [`orbe_scene::is_id`] and none of [`RESERVED`].
fn is_item_id(name: &str) -> bool {
    orbe_scene::is_id(name) && !RESERVED.contains(&name)
}

/// Whether `text` is a SHA-256 in lowercase hex.
fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn head_problem(item: &Item) -> Result<(), String> {
    let head = item.head();
    // Bounded before any step taken once per file or per dependency.
    if head.files.len() as u64 > budget::MOST_FILES {
        return Err(format!(
            "lists {} files, and a record lists at most {}",
            head.files.len(),
            budget::MOST_FILES
        ));
    }
    if head.registry_dependencies.len() > orbe_scene::MOST_INSIDE {
        return Err(format!(
            "names {} dependencies, and a record names at most {}",
            head.registry_dependencies.len(),
            orbe_scene::MOST_INSIDE
        ));
    }
    if !is_item_id(&head.name) {
        return Err(format!(
            "is named `{}`, which is not an id: kebab case, starting with a letter, at most 64 characters",
            head.name
        ));
    }
    if !head.hash.strip_prefix("sha256:").is_some_and(is_sha256) {
        return Err(format!(
            "has the hash `{}`, and a folder hash is `sha256:` and 64 lowercase hex digits",
            head.hash
        ));
    }
    Ok(())
}

fn block_files_problem(item: &Item) -> Result<(), String> {
    let Item::Block(block) = item else {
        return Ok(());
    };
    let open = own_part::open();
    let paths: Vec<&str> = block.head.files.iter().map(|f| f.path.as_str()).collect();
    if let Some(file) = block
        .head
        .files
        .iter()
        .find(|file| !own_part::ships(&file.path, open))
    {
        return Err(format!(
            "lists `{}`, and a {}",
            file.path,
            own_part::rule(&file.path, &paths, open)
        ));
    }
    match own_part::loose(&paths) {
        Some(path) => Err(format!(
            "lists `{path}`, whose folder holds no part.jsonc, and a Block ships only {}",
            own_part::shipped(open)
        )),
        None => Ok(()),
    }
}

/// A binary kind: its extensions, and whether bytes start as it does.
type BinaryKind = (&'static [&'static str], fn(&[u8]) -> bool);

/// The binary files a registry serves, each by the extensions it takes, in any case, and the
/// bytes it starts with: a 3D model, an image, a chip's ROM, and an ESP32 firmware image or
/// partition table.
const BINARY: [BinaryKind; 7] = [
    (&["glb"], |bytes| bytes.starts_with(b"glTF")),
    (&["elf"], |bytes| bytes.starts_with(b"\x7fELF")),
    (&["png"], |bytes| bytes.starts_with(b"\x89PNG\r\n\x1a\n")),
    (&["jpg", "jpeg"], |bytes| bytes.starts_with(b"\xff\xd8\xff")),
    (&["gif"], |bytes| {
        bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")
    }),
    (&["webp"], |bytes| {
        bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")
    }),
    (&["bin"], |bytes| {
        bytes.starts_with(&[0xe9]) || bytes.starts_with(&[0xaa, 0x50])
    }),
];

/// Whether the file at `path`, with `bytes`, is binary: its bytes are not UTF-8, they start
/// as a [`BINARY`] kind does, and its name takes that kind's extension. The content decides,
/// and the name must agree, so a file orbe or an editor can read as text is always checked as
/// text, and a file named as text is never passed as binary.
pub fn is_binary(path: &str, bytes: &[u8]) -> bool {
    let extension = path
        .rsplit_once('/')
        .map_or(path, |(_, name)| name)
        .rsplit_once('.')
        .map_or(String::new(), |(_, extension)| {
            extension.to_ascii_lowercase()
        });
    std::str::from_utf8(bytes).is_err()
        && BINARY
            .iter()
            .any(|(extensions, starts)| extensions.contains(&extension.as_str()) && starts(bytes))
}

/// The value a part file or a scene declares, `None` when it does not parse.
pub(crate) fn declared(text: &str) -> Option<Value> {
    jsonc_parser::parse_to_serde_value(text, &jsonc_parser::ParseOptions::default())
        .ok()
        .flatten()
}

/// Why the file at `path`, with `bytes`, is not text a registry serves. Every file but an
/// [`is_binary`] one is text a terminal or an editor may show, so it is UTF-8 with no
/// [`control_char`] but a carriage return before a newline, as an Intel HEX image ends its
/// lines. A licence, a `LICENSE` or `LICENSE-<name>` in any case, bare or `.txt`, may also
/// hold a form feed, since the LGPL and GCC licence texts break their pages with one. A
/// `.json` or `.jsonc` file reads as orbe reads a part file, with each key once in its object,
/// and escapes no control character. A `.toml` file parses and escapes none. `None` for a file
/// that is all of that, and for a binary file.
pub fn text_problem(path: &str, bytes: &[u8]) -> Option<String> {
    if is_binary(path, bytes) {
        return None;
    }
    let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
    let stem = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    let extension = name
        .rsplit_once('.')
        .map_or(String::new(), |(_, extension)| {
            extension.to_ascii_lowercase()
        });
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Some("is not UTF-8 text".to_string());
    };
    let lines = text.replace("\r\n", "\n");
    let licence = stem == "license" || stem.starts_with("license-");
    if licence && matches!(extension.as_str(), "" | "txt") {
        if control_char(&lines.replace('\u{c}', "")).is_some() {
            return Some(
                "holds a control character, and a licence holds none but newline, tab and form feed"
                    .to_string(),
            );
        }
        return None;
    }
    if control_char(&lines).is_some() {
        return Some(
            "holds a control character, and registry text holds none but newline and tab"
                .to_string(),
        );
    }
    match extension.as_str() {
        // A file that does not read is refused here, since its escapes were never read.
        "jsonc" | "json" => match orbe_scene::read_value(text) {
            Ok(value) => control_problem(&value).err(),
            Err(error) => Some(format!("is not JSON orbe reads: {}", shown(&error))),
        },
        "toml" => match toml::from_str::<toml::Value>(text) {
            Ok(value) => toml_control_problem(&value).err(),
            Err(error) => Some(format!("is not TOML: {}", shown(&error.to_string()))),
        },
        _ => None,
    }
}

/// [`control_problem`] on a TOML value: every string and key in it.
fn toml_control_problem(value: &toml::Value) -> Result<(), String> {
    let clean = |text: &str| control_char(text).is_none();
    let found = match value {
        toml::Value::String(text) => !clean(text),
        toml::Value::Array(items) => {
            return items.iter().try_for_each(toml_control_problem);
        }
        toml::Value::Table(table) => {
            for (key, item) in table {
                if !clean(key) {
                    return Err(
                        "holds a control character in a key, and registry text holds none but newline and tab"
                            .to_string(),
                    );
                }
                toml_control_problem(item)?;
            }
            false
        }
        _ => false,
    };
    if found {
        return Err(
            "holds a control character in a string, and registry text holds none but newline and tab"
                .to_string(),
        );
    }
    Ok(())
}

/// The item folders in `src/<kind>/`, by id, each with every published file below it.
/// Build output is left out. A missing `src/<kind>/` holds none.
fn folders(src: &Path, kind: &str) -> Result<BTreeMap<String, Folder>, Error> {
    folders_in(src, kind, own_part::open())
}

/// [`folders`], in a build that takes a Block's own part folder only if `open`.
fn folders_in(src: &Path, kind: &str, open: bool) -> Result<BTreeMap<String, Folder>, Error> {
    let dir = src.join(kind);
    let mut found = BTreeMap::new();
    if fs::symlink_metadata(&dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(linked(&dir));
    }
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(found),
        Err(error) => return Err(io_error(&dir, error)),
    };
    for entry in entries {
        let entry = entry.map_err(|e| io_error(&dir, e))?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|e| io_error(&path, e))?;
        if file_type.is_symlink() {
            return Err(linked(&path));
        }
        if !file_type.is_dir() {
            continue;
        }
        let id = utf8(&path, entry.file_name())?;
        if RESERVED.contains(&id.as_str()) {
            return Err(Error::Invalid(format!(
                "{kind}/{id}: `{id}` is reserved in every registry, for the index or by Windows, so no item takes it"
            )));
        }
        if !orbe_scene::is_id(&id) {
            return Err(Error::Invalid(format!(
                "{kind}/{id} is not an id: kebab case, starting with a letter, at most 64 characters"
            )));
        }
        let mut files = Folder::new();
        walk(&path, "", &mut files)?;
        if let Some(clash) = case_clash(files.keys().map(String::as_str)) {
            return Err(Error::Invalid(format!(
                "{kind}/{id} holds {}",
                clash.describe("")
            )));
        }
        let paths: Vec<&str> = files.keys().map(String::as_str).collect();
        for rel in files.keys() {
            if let Some(problem) = path_problem(rel) {
                return Err(Error::Invalid(format!(
                    "{kind}/{id}/{rel} has {problem}, so not every platform can hold it"
                )));
            }
            if kind == "blocks" && !own_part::ships(rel, open) {
                return Err(Error::Invalid(format!(
                    "{kind}/{id}/{rel} is not a file a Block ships. A {}",
                    own_part::rule(rel, &paths, open)
                )));
            }
            if let Some(problem) = text_problem(rel, &files[rel]) {
                return Err(Error::Invalid(format!("{kind}/{id}/{rel} {problem}")));
            }
        }
        if kind == "blocks" {
            if let Some(rel) = own_part::loose(&paths) {
                return Err(Error::Invalid(format!(
                    "{kind}/{id}/{rel} is in a folder with no part.jsonc. A Block ships only {}",
                    own_part::shipped(open)
                )));
            }
            if let Some(rel) = own_part::left_out(&path, &paths) {
                return Err(Error::Invalid(format!(
                    "{kind}/{id}/{rel} is not a file a Block ships. A {}",
                    own_part::HOLDS
                )));
            }
        }
        found.insert(id, files);
    }
    Ok(found)
}

fn walk(dir: &Path, prefix: &str, files: &mut Folder) -> Result<(), Error> {
    let entries = fs::read_dir(dir).map_err(|e| io_error(dir, e))?;
    for entry in entries {
        let entry = entry.map_err(|e| io_error(dir, e))?;
        let path = entry.path();
        let rel = format!("{prefix}{}", utf8(&path, entry.file_name())?);
        if !orbe_scene::is_published(&rel) {
            continue;
        }
        let kind = entry.file_type().map_err(|e| io_error(&path, e))?;
        if kind.is_symlink() {
            return Err(linked(&path));
        } else if kind.is_dir() {
            walk(&path, &format!("{rel}/"), files)?;
        } else {
            let bytes = orbe_scene::read_file(&path).map_err(|e| io_error(&path, e))?;
            files.insert(rel, bytes);
        }
    }
    Ok(())
}

fn utf8(path: &Path, name: std::ffi::OsString) -> Result<String, Error> {
    name.into_string()
        .map_err(|_| Error::Invalid(format!("{} is not a UTF-8 name", path.display())))
}

fn linked(path: &Path) -> Error {
    Error::Invalid(format!(
        "{} is a link, and a registry holds only folders and files",
        path.display()
    ))
}

/// Why an index is not one a client can install from. The sentence is the detail after the
/// index URL: `lists …`.
pub fn validate_index(index: &Index) -> Result<(), String> {
    if !orbe_scene::is_registry_name(&index.name) {
        return Err(format!(
            "names the registry `{}`, and a registry's name is `@` and an id",
            index.name
        ));
    }
    if let Some(homepage) = &index.homepage
        && !homepage.starts_with("https://")
    {
        return Err(format!(
            "gives the homepage `{homepage}`, which is not an https URL"
        ));
    }
    let mut seen = BTreeSet::new();
    for row in &index.items {
        if !is_item_id(&row.name) {
            return Err(format!(
                "lists `{}`, which is not an id: kebab case, starting with a letter, at most 64 characters",
                row.name
            ));
        }
        if !is_sha256(&row.sha256) {
            return Err(format!(
                "lists `{}` with the SHA-256 `{}`, which is not 64 lowercase hex digits",
                row.name, row.sha256
            ));
        }
        if !seen.insert((row.name.clone(), row.version.clone())) {
            return Err(format!("lists `{}@{}` twice", row.name, row.version));
        }
        let want = format!("{}@{}.json", row.name, row.version);
        if row.url != want {
            return Err(format!(
                "lists `{}` at `{}`, and the row's url is `{want}`",
                row.name, row.url
            ));
        }
        if Version::parse(&row.version).is_none() {
            return Err(format!(
                "lists `{}` at `{}`, which is not three numbers",
                row.name, row.version
            ));
        }
        if let Some(orbe) = &row.orbe
            && Version::parse(orbe).is_none()
        {
            return Err(format!(
                "lists `{}` at `{}` for orbe `{orbe}`, which is not three numbers",
                row.name, row.version
            ));
        }
    }
    Ok(())
}

/// Why a record's `files` are not ones a client can fetch. `folder`, when present, is the
/// bytes of those files, and `hash` is the record's folder hash. The sentence is the detail
/// after the record URL.
pub fn validate_record(
    files: &[File],
    folder: Option<&BTreeMap<String, Vec<u8>>>,
    hash: &str,
) -> Result<(), String> {
    let mut paths = BTreeSet::new();
    for file in files {
        if let Some(problem) = path_problem(&file.path) {
            return Err(format!("lists `{}`, which has {problem}", file.path));
        }
        if !paths.insert(file.path.clone()) {
            return Err(format!("lists `{}` twice", file.path));
        }
        // A hash that is not hex could put `..` in the file's URL.
        if !is_sha256(&file.sha256) {
            return Err(format!(
                "lists `{}` with the SHA-256 `{}`, which is not 64 lowercase hex digits",
                file.path, file.sha256
            ));
        }
        let want = file_url(&file.sha256);
        if file.url != want {
            return Err(format!(
                "lists `{}` at `{}`, and the file's url is `{want}`",
                file.path, file.url
            ));
        }
    }
    if let Some(clash) = case_clash(files.iter().map(|file| file.path.as_str())) {
        return Err(format!("lists {}", clash.describe("")));
    }
    if let Some(folder) = folder {
        let have = orbe_scene::hash_files(
            folder
                .iter()
                .map(|(path, bytes)| (path.as_str(), bytes.as_slice())),
        );
        if have != hash {
            return Err(format!("folder hash is {have}, and the record says {hash}"));
        }
    }
    Ok(())
}
