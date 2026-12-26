//! `orbe add`, `orbe search`, `orbe part` and `orbe blocks`. They read the registry at
//! `https://orbefab.com/orbe/r/{name}.json`. `ORBE_REGISTRY` replaces that template, which
//! is how a test points at a registry built from the same tree. `{name}` is replaced with
//! `index` and with nothing else. Every other URL is resolved against the document that holds it.
//! An `https` URL is fetched by running `curl`. A `file` URL is read from disk. Records and
//! files that do not depend on each other are fetched together, by at most 8 `curl` runs that
//! each take one URL after another over the connection they keep. A file is fetched only after
//! its path and `url` have been checked. A record and a file are cached by their SHA-256 and
//! checked against the hash and size named for them.
//! The index is fetched on every command. A URL is fetched once in one command, or once more
//! when a run of several URLs gave up on it or gave wrong bytes for it.
//!
//! The copy written into the project is the copy orbe reads. The part reader runs on each
//! fetched part before anything is written, and a part this binary cannot read is not written.
//! Nothing here compares a written copy with the registry again. `check`, `open`, `test` and
//! `show` do not use this module. A request to the official registry carries the facts
//! [`count`] adds.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;

use orbe_registry::budget::{self, Size};
use orbe_registry::{Index, Item, Kind, OwnPartProblem, Row};
use orbe_scene::{
    BlockCard, Card, CardFile, Code, Diagnostic, PlugPart, Rank, Rating, Text, Version,
    breadboard_line, is_id, shell_word,
};
use serde_json::{Value, json};

use crate::count::{self, Cmd};
use crate::{diff, part, project_file, sources};

pub mod updates;

use orbe_session::{EXIT_FAILED as FAILED, EXIT_IO as IO, EXIT_USAGE as USAGE};
const NETWORK: &str = "check the network and run the command again";
const BLOCKED: &str = "a proxy or sandbox may be blocking the registry; check, open and test work offline once parts are installed";
const MISSING: &str = "the registry has no file there; check ORBE_REGISTRY if it is set";
const MISMATCH: &str = "the file does not match its record";
const TEMPLATE: &str = "https://orbefab.com/orbe/r/{name}.json";
/// A response larger than this is refused before it is kept. The largest part file is well under it.
const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// The most bytes one command fetches or reads from the cache. [`budget`] says why.
const BUDGET: u64 = budget::MOST_BYTES;
const REDIRECTS: usize = 3;
/// What `orbe add` prints when a fetched part is newer than this binary reads.
const UPDATE: &str = orbe_scene::UPDATE;
/// How many registry URLs are fetched at once. An `https` URL is fetched by running `curl`.
const FETCH_LIMIT: usize = 8;
/// The bytes a request weighs as much as, when URLs are shared out between `curl` runs.
const A_REQUEST: u64 = 16 * 1024;
/// How many seconds a `curl` run of several URLs waits for a byte before it gives up, and the
/// URL it waited for is asked for alone, with the whole of its time.
const QUIET_SECONDS: u32 = 10;
/// Set once a connection `curl` kept may have been at fault. From then on a run takes one URL,
/// and so each URL has a connection of its own.
static NO_SHARING: AtomicBool = AtomicBool::new(false);
/// Set once a URL asked for alone ran out of time and no byte of it came. The command, which
/// then fails, asks for nothing more, so it does not wait as long again for each URL left.
static NO_ANSWER: AtomicBool = AtomicBool::new(false);

pub struct Done {
    pub text: Text,
    pub json: Value,
}

#[derive(Clone, Debug)]
pub struct Fail {
    pub code: &'static str,
    pub message: String,
    pub hint: String,
    pub exit: u8,
}

pub enum Outcome {
    Done(Done),
    Fail(Fail),
}

/// Bytes fetched once and shared by every path that lists them.
type Bytes = Arc<[u8]>;

struct Client {
    index_url: String,
    /// Record and file bytes by their SHA-256, so one blob used twice is downloaded once and
    /// held once. A record is checked against its index row, and a file against its record.
    files: BTreeMap<String, Bytes>,
    /// The bytes of every blob in `files`, which [`BUDGET`] bounds.
    fetched: u64,
    /// The bytes, files and folders of every folder this command read, counted once per
    /// path, which [`budget`] bounds.
    laid_out: Size,
    /// A response by the URL that was requested, and by the URL a redirect landed on.
    /// The stored URL is the one the fetch landed on, so a later read still names it.
    pages: BTreeMap<String, Got>,
    /// A URL this command already failed to fetch, so it is not fetched again.
    failed: BTreeMap<String, Fail>,
    /// How many seconds one fetch may take.
    seconds: u32,
}

struct Node {
    files: BTreeMap<String, Bytes>,
    /// Dependency ids, at the version the record names. The bytes live in `Forest::nodes`.
    uses: Vec<(String, Version)>,
}

/// One node per id and version. A named part is written at its highest version, and a board
/// that uses an older one keeps that older copy in its own folder.
struct Forest {
    nodes: BTreeMap<String, BTreeMap<String, Node>>,
}

/// `orbe add`. With `diff`, it prints what it would write and writes nothing.
pub fn add(dir: Option<&Path>, ids: &[String], diff: bool) -> Outcome {
    let specs = match check_ids(ids) {
        Ok(specs) => specs,
        Err(fail) => return Outcome::Fail(fail),
    };
    if let Some(dir) = dir
        && !dir.is_dir()
    {
        return Outcome::Fail(fail(
            "not_a_project",
            format!("`{}` is not a folder", dir.display()),
            "",
            FAILED,
        ));
    }
    count::command(Cmd::Add);
    let mut client = Client::new();
    let index = match client.index() {
        Ok(index) => index,
        Err(fail) => return Outcome::Fail(fail),
    };
    let catalog = Catalog::new(&index);
    match install(&mut client, &catalog, dir, &specs, diff) {
        Ok(done) => Outcome::Done(done),
        Err(fail) => Outcome::Fail(fail),
    }
}

/// A project's folder and its `orbe.jsonc`, as a command that writes into it found them.
pub(crate) struct Opened {
    /// The project's folder, with every link resolved: the nearest folder at or above where
    /// the command ran, or `-C`, that holds `orbe.jsonc`, else that folder itself.
    pub(crate) root: PathBuf,
    /// `root` as a command run from here names it, `None` when it is the current folder. A
    /// folder `-C` named keeps the user's spelling.
    pub(crate) at: Option<PathBuf>,
    /// `None` when the folder holds no `orbe.jsonc` yet.
    pub(crate) project: Option<project_file::Project>,
}

/// Finds the project a command writes into from `dir`, `-C`'s folder, or the current one.
pub(crate) fn open_project(dir: Option<&Path>) -> Result<Opened, Fail> {
    open_at(dir, true)
}

/// The folder `dir` names as a project of its own, whatever holds `orbe.jsonc` above it. A
/// Block brings its own scene, so the folder it installs into is its own project.
fn open_folder(dir: Option<&Path>) -> Result<Opened, Fail> {
    open_at(dir, false)
}

fn open_at(dir: Option<&Path>, above: bool) -> Result<Opened, Fail> {
    let named = dir.unwrap_or(Path::new("."));
    // The folder the user named, with a symlink followed and `..` resolved. A link inside
    // that folder is still refused. Hints keep the path the user typed.
    let start = named.canonicalize().map_err(|error| io_at(named, error))?;
    let root = above
        .then(|| project_file::root_above(&start))
        .flatten()
        .unwrap_or_else(|| start.clone());
    let at = if root == start {
        dir.map(Path::to_path_buf)
    } else {
        let cwd = orbe_session::test::cwd().map_err(|error| io_at(Path::new("."), error))?;
        let shown = orbe_session::test::shown(&root, &cwd);
        (!shown.as_os_str().is_empty()).then_some(shown)
    };
    let project = read_project(&root)?;
    Ok(Opened { root, at, project })
}

fn read_project(root: &Path) -> Result<Option<project_file::Project>, Fail> {
    project_file::read(root)
        .map_err(|unread| fail("project_file", unread.message, unread.hint, FAILED))
}

pub fn show_part(id: &str, more: part::More) -> Outcome {
    match updates::local_card(id, more) {
        Ok(Some(done)) => return Outcome::Done(done),
        Ok(None) => {}
        Err(fail) => return Outcome::Fail(fail),
    }
    if let Some(fail) = one_id(id, "part") {
        return Outcome::Fail(fail);
    }
    count::command(Cmd::Part);
    let mut client = Client::new();
    let index = match client.index() {
        Ok(index) => index,
        Err(fail) => return Outcome::Fail(fail),
    };
    match part_card(&mut client, &Catalog::new(&index), id, more) {
        Ok(done) => Outcome::Done(done),
        Err(fail) => Outcome::Fail(fail),
    }
}

/// `orbe part <block> --files`: what a person reads of a Block, with nothing written.
pub fn block_files(id: &str) -> Outcome {
    if let Some(fail) = one_id(id, "part") {
        return Outcome::Fail(fail);
    }
    count::command(Cmd::Part);
    let mut client = Client::new();
    let index = match client.index() {
        Ok(index) => index,
        Err(fail) => return Outcome::Fail(fail),
    };
    match read_block(&mut client, &Catalog::new(&index), id) {
        Ok(done) => Outcome::Done(done),
        Err(fail) => Outcome::Fail(fail),
    }
}

/// Whether [`block_files`] prints the file at `path`. Built firmware, a saved screen, a licence
/// and the Block's own record are listed by name.
fn is_read(path: &str) -> bool {
    let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
    ["jsonc", "ino", "h", "cpp", "c", "test", "md"].contains(&extension) && path != "block.jsonc"
}

fn read_block(client: &mut Client, catalog: &Catalog, id: &str) -> Result<Done, Fail> {
    let row = catalog.chosen(id, None)?;
    if row.kind != Kind::Block {
        return Err(fail(
            "usage",
            format!("`{id}` is a part, and `--files` prints the files of a Block"),
            format!("orbe part {id}"),
            USAGE,
        ));
    }
    let (url, item) = client.record(row)?;
    let Item::Block(block) = item else {
        return Err(registry(
            &url,
            "is a part, and the index row says a Block",
            "",
        ));
    };
    require_same(&url, &block.head.name, &block.head.version, row)?;
    let files = client.folder(&url, &block.head, is_read)?;
    let mut text = format!("{} {}\n", row.name, row.version);
    let mut shown = serde_json::Map::new();
    for (path, bytes) in &files {
        let whole = String::from_utf8_lossy(bytes);
        text.push_str(&format!("\n=== {path} ===\n{}\n", whole.trim_end()));
        shown.insert(path.clone(), json!(whole));
    }
    let others: Vec<&str> = (block.head.files.iter().map(|file| file.path.as_str()))
        .filter(|path| !is_read(path))
        .collect();
    text.push_str(&format!(
        "\nnot printed: {}\nnothing was written. `orbe add {id}` in an empty folder writes them all\n",
        others.join(", ")
    ));
    let data = json!({
        "block": row.name,
        "version": row.version,
        "files": shown,
        "not_printed": others,
    });
    Ok(Done {
        text: text.into(),
        json: json!({ "ok": true, "data": data }),
    })
}

pub fn search(words: &[String]) -> Outcome {
    count::command(Cmd::Search);
    let mut client = Client::new();
    let index = match client.index() {
        Ok(index) => index,
        Err(fail) => return Outcome::Fail(fail),
    };
    match search_index(&Catalog::new(&index), words) {
        Ok(done) => Outcome::Done(done),
        Err(fail) => Outcome::Fail(fail),
    }
}

pub fn blocks() -> Outcome {
    count::command(Cmd::Blocks);
    let mut client = Client::new();
    let index = match client.index() {
        Ok(index) => index,
        Err(fail) => return Outcome::Fail(fail),
    };
    let catalog = Catalog::new(&index);
    let mut listed: Vec<&Row> = catalog
        .best
        .values()
        .filter(|row| row.kind == Kind::Block)
        .copied()
        .collect();
    listed.sort_by(|a, b| a.name.cmp(&b.name));
    let text_rows: Vec<(String, String, Option<String>)> = listed
        .iter()
        .map(|row| (row.name.clone(), row.title.clone(), row.description.clone()))
        .collect();
    let json_rows: Vec<Value> = listed.iter().map(|row| row_json(row)).collect();
    let unreadable = Unreadable::new(
        catalog
            .newer
            .values()
            .filter(|row| row.kind == Kind::Block)
            .count(),
        ("Block", "Blocks"),
        !listed.is_empty(),
    );
    let text = unreadable.text(part::blocks_text(&text_rows));
    let mut data = json!({ "blocks": json_rows });
    unreadable.add_json(&mut data);
    Outcome::Done(Done {
        text: text.into(),
        json: json!({ "ok": true, "data": data }),
    })
}

/// A part or Block id `orbe add` names, and the version `<id>@<version>` pins.
pub(crate) type Spec = (String, Option<Version>);

fn check_ids(ids: &[String]) -> Result<Vec<Spec>, Fail> {
    if ids.is_empty() {
        return Err(fail(
            "usage",
            "name a part or a Block".into(),
            "orbe add led-5mm",
            USAGE,
        ));
    }
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in ids {
        let spec = parse_add_arg(raw)?;
        if !seen.insert(spec.0.clone()) {
            return Err(fail(
                "usage",
                format!("`{}` is named twice", spec.0),
                "",
                USAGE,
            ));
        }
        out.push(spec);
    }
    Ok(out)
}

/// An id, or `<id>@<version>`, which pins a part's version. `@scope/id` is a usage error: this
/// orbe reads `@orbefab` only.
fn parse_add_arg(raw: &str) -> Result<Spec, Fail> {
    if let Some(id) = orbe_scene::registry_ref(raw) {
        return Err(registry_arg(raw, id, "add"));
    }
    let (id, version) = match raw.split_once('@') {
        Some((id, version)) => {
            let Some(version) = Version::parse(version) else {
                return Err(fail(
                    "usage",
                    format!("`{raw}` names the version `{version}`, which is not three numbers"),
                    format!("such as `{id}@0.3.4`, or `{id}` for the newest"),
                    USAGE,
                ));
            };
            (id, Some(version))
        }
        None => (raw, None),
    };
    if !is_id(id) {
        return Err(fail(
            "usage",
            format!("`{id}` is not a part id"),
            "an id is kebab case, such as `led-5mm`",
            USAGE,
        ));
    }
    Ok((id.to_string(), version))
}

/// `@<registry>/<id>` on the command line: this orbe reads `@orbefab` only, by bare id. The
/// hint runs `command` on that id, or, for a form with none to read, says to name one. A name
/// outside `@orbefab` may be a part of the user's own, so the hint says how to name that too.
fn registry_arg(raw: &str, id: Option<&str>, command: &str) -> Fail {
    let hint = match id {
        Some(id) if raw.starts_with("@orbefab/") => format!("orbe {command} {id}"),
        Some(id) if command == "part" => {
            format!("orbe part {id}, or orbe part ./{id} for a part of your own")
        }
        Some(id) => format!(
            "orbe {command} {id}. a part of your own needs no add, and a scene names its folder, as \"type\": \"./{id}\""
        ),
        None => "name the part by its id".to_string(),
    };
    fail("usage", orbe_scene::REGISTRY_ONLY.into(), hint, USAGE)
}

fn one_id(raw: &str, command: &str) -> Option<Fail> {
    if let Some(id) = orbe_scene::registry_ref(raw) {
        return Some(registry_arg(raw, id, command));
    }
    if let Some((id, _)) = raw.split_once('@') {
        return Some(fail(
            "usage",
            format!("`{raw}` names a version, and `orbe {command}` shows the latest"),
            id,
            USAGE,
        ));
    }
    // A word that is not an id can still name one part, such as `1n4007` for `diode-1n4007`.
    // An unknown word is `unknown_part`, with the near names.
    None
}

/// Installs `specs` from `dir`, `-C`'s folder or the current one. Parts go into the project
/// that folder is in. A Block goes into that folder itself, which becomes a project of its own.
fn install(
    client: &mut Client,
    catalog: &Catalog,
    dir: Option<&Path>,
    specs: &[Spec],
    diff: bool,
) -> Result<Done, Fail> {
    let mut chosen = Vec::new();
    for (id, version) in specs {
        chosen.push(catalog.chosen(id, *version)?);
    }
    let blocks: Vec<&&Row> = chosen
        .iter()
        .filter(|row| row.kind == Kind::Block)
        .collect();
    if let Some(block) = blocks.first()
        && chosen.len() != 1
    {
        return Err(fail(
            "usage",
            format!(
                "`{}` is a Block, and `orbe add` installs a Block on its own",
                block.name
            ),
            command(dir, std::slice::from_ref(&block.name)),
            USAGE,
        ));
    }
    let block = chosen.len() == 1 && chosen[0].kind == Kind::Block;
    let opened = if block {
        open_folder(dir)?
    } else {
        open_project(dir)?
    };
    clear_staging(&opened.root)?;
    let opened = &opened;
    let root = opened.root.as_path();
    let dir = opened.at.as_deref();
    if block {
        if specs[0].1.is_some() {
            return Err(fail(
                "usage",
                format!(
                    "`{}` is a Block, and `orbe add` installs a Block at its newest version",
                    chosen[0].name
                ),
                command(dir, std::slice::from_ref(&chosen[0].name)),
                USAGE,
            ));
        }
        return install_block(client, catalog, opened, chosen[0], diff);
    }
    // A part already there at the version asked for is reported, and nothing is written for
    // it. One `orbe.jsonc` does not list, such as one an older orbe wrote, is recorded when its
    // files are a published version's. One there at another version stops the command.
    let mut there = Vec::new();
    let mut other = Vec::new();
    let mut unlisted = Vec::new();
    let mut other_version = Vec::new();
    let mut notices: Vec<Notice> = Vec::new();
    let mut taken_on: Vec<TakenOn> = Vec::new();
    let mut wanted = Vec::new();
    for (row, (id, pinned)) in chosen.iter().zip(specs) {
        // Only a folder can be the copy asked for. A file or a link there is in the way.
        let folder =
            fs::symlink_metadata(root.join("parts").join(id)).is_ok_and(|meta| meta.is_dir());
        let Some(line) = already(root, id) else {
            wanted.push((id.clone(), *pinned));
            continue;
        };
        if !folder {
            other.push(line);
            continue;
        }
        let listed = opened
            .project
            .as_ref()
            .and_then(|project| project.parts.get(id));
        let copy = root.join("parts").join(id);
        let have = match listed {
            Some(entry) => Some(entry.version.clone()),
            None => read_version(&copy),
        };
        let same = have.as_ref() == Some(&row.version);
        if listed.is_none()
            && let Some(have) = &have
            && let Some(hash) = published_copy(client, catalog, root, id, have)?
        {
            if same || pinned.is_none() {
                notices.extend(catalog.notices_on_copy(id, have, &copy));
                taken_on.push(TakenOn {
                    id: id.clone(),
                    version: have.clone(),
                    hash,
                });
            } else {
                other.push(format!(
                    "parts/{id} is {id} {have} as published, not {}, and {} does not list it",
                    row.version,
                    project_file::NAME
                ));
                other_version.push((id.clone(), row.version.clone()));
            }
        } else if same && listed.is_some() {
            notices.extend(catalog.notices_on_copy(id, &row.version, &copy));
            there.push(format!(
                "parts/{id} is already {id} {}, {}",
                row.version,
                if pinned.is_some() {
                    "the version asked for"
                } else {
                    "the newest"
                }
            ));
        } else {
            if listed.is_none() {
                unlisted.push(id.clone());
            }
            other.push(line);
        }
    }
    if !other.is_empty() {
        let pinned = specs.iter().any(|(_, version)| version.is_some());
        let mut failed = part_exists(dir, &spec_names(specs), &other);
        if !unlisted.is_empty() {
            failed.message = format!(
                "{}\n{} is not in {}, and its files are no version this registry has. nothing was written",
                failed.message,
                unlisted.join(", "),
                project_file::NAME
            );
            failed.hint = format!(
                "keep it as a part of your own with `orbe part copy {} <new-name>`, or replace it with the newest version with `orbe update --force {}`",
                unlisted[0],
                unlisted.join(" ")
            );
        } else if !other_version.is_empty() {
            let bare: Vec<String> = other_version.iter().map(|(id, _)| id.clone()).collect();
            let asked: Vec<String> = (other_version.iter())
                .map(|(id, version)| format!("{id}@{version}"))
                .collect();
            let folders: Vec<String> = bare.iter().map(|id| format!("parts/{id}")).collect();
            failed.message.push_str(". nothing was written");
            failed.hint = format!(
                "`{}` records it as it is. to have the version asked for, remove {} and run `{}`",
                command(dir, &bare),
                name_list(&folders),
                command(dir, &asked)
            );
        } else if !pinned {
            failed.hint = format!(
                "{}, or run `orbe update` for its newest version",
                failed.hint
            );
        }
        return Err(failed);
    }
    if wanted.is_empty() {
        let mut lines = there.clone();
        if taken_on.is_empty() {
            lines.extend(notices.iter().map(Notice::line));
            lines.push("nothing was written".into());
            let data = with_notices(json!({ "wrote": [], "already": there }), &notices);
            return Ok(Done {
                text: ended(lines, &notices),
                json: json!({ "ok": true, "data": data }),
            });
        }
        let (versions, hashes) = TakenOn::records(&taken_on);
        lines.extend(taken_on.iter().map(|part| part.line(catalog, diff)));
        lines.extend(notices.iter().map(Notice::line));
        if diff {
            lines.push(format!(
                "nothing was written; run `{}` to write it",
                add_again(dir, specs)
            ));
        } else {
            lines.push(record(catalog, opened, None, &versions, &hashes)?);
        }
        let data = with_notices(
            json!({ "wrote": [], "already": there, "recorded": versions }),
            &notices,
        );
        return Ok(Done {
            text: ended(lines, &notices),
            json: json!({ "ok": true, "data": data }),
        });
    }
    let wanted_rows: Vec<&Row> = chosen
        .iter()
        .zip(specs)
        .filter(|(_, (id, _))| wanted.iter().any(|(want, _)| want == id))
        .map(|(row, _)| *row)
        .collect();
    let records = client.row_blobs(&wanted_rows);
    client.prefetch(&records);
    client.prefetch_level(catalog, &wanted_rows);
    let mut forest = Forest {
        nodes: BTreeMap::new(),
    };
    let mut versions = BTreeMap::new();
    for (id, pinned) in &wanted {
        let mut room = orbe_scene::MOST_INSIDE + 1;
        let version = fetch_part(
            client,
            catalog,
            id,
            *pinned,
            &mut Vec::new(),
            &mut room,
            &mut forest,
        )?;
        versions.insert(id.clone(), version);
    }
    let write_ids: Vec<String> = wanted.iter().map(|(id, _)| id.clone()).collect();
    refuse_unreadable(&forest)?;
    refuse_large(&client.index_url, &forest, &versions, Size::default())?;
    refuse_nesting(&client.index_url, root, &forest, &versions, &[], &write_ids)?;
    let hashes = copy_hashes(&write_ids, &versions, &forest)?;
    let mut lines = there.clone();
    lines.extend(taken_on.iter().map(|part| part.line(catalog, diff)));
    lines.extend(notices.iter().map(Notice::line));
    // What is wrong with each part to write, said beside it.
    let mut written = |id: &str, lines: &mut Vec<String>| {
        let version = &versions[id];
        let on = catalog.notices(id, version, &inner_fetched(id, version, &forest));
        lines.extend(on.iter().map(Notice::line));
        notices.extend(on);
    };
    if diff {
        for id in &write_ids {
            let files = layout(id, &versions[id], &forest)?;
            lines.push(format!("parts/{id}: new, {} {}", id, versions[id]));
            lines.extend(new_files(&format!("parts/{id}/"), &files));
            written(id, &mut lines);
        }
        lines.push(record_line(opened, &versions));
        lines.push(format!(
            "nothing was written; run `{}` to write it",
            add_again(dir, specs)
        ));
        let data = with_notices(
            json!({ "wrote": [], "would_write": write_ids, "already": there }),
            &notices,
        );
        return Ok(Done {
            text: ended(lines, &notices),
            json: json!({ "ok": true, "data": data }),
        });
    }
    place_all(root, dir, &write_ids, &versions, &forest)?;
    let (mut recorded, mut recorded_hashes) = TakenOn::records(&taken_on);
    let taken_versions = recorded.clone();
    recorded.extend(versions.clone());
    recorded_hashes.extend(hashes);
    let wrote_file = record(catalog, opened, None, &recorded, &recorded_hashes)?;
    let wrote: Vec<Value> = write_ids
        .iter()
        .map(|id| json!({ "id": id, "version": versions[id], "path": format!("parts/{id}") }))
        .collect();
    for (id, pinned) in &wanted {
        lines.push(format!("wrote parts/{id} {}", versions[id]));
        written(id, &mut lines);
        if pinned.is_none()
            && let Some(note) = newer_note(catalog.index, id, &versions[id])
        {
            lines.push(note);
        }
    }
    lines.push(wrote_file);
    let data = with_notices(
        json!({ "wrote": wrote, "already": there, "recorded": taken_versions, "project_file": project_file::NAME }),
        &notices,
    );
    Ok(Done {
        text: ended(lines, &notices),
        json: json!({ "ok": true, "data": data }),
    })
}

/// A copy in `parts/` that `orbe.jsonc` does not list and whose files are a published
/// version's, which `orbe add` records in place of writing it again.
struct TakenOn {
    id: String,
    version: String,
    hash: String,
}

impl TakenOn {
    /// The versions and the hashes [`record`] takes.
    fn records(parts: &[TakenOn]) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
        let by = |value: fn(&TakenOn) -> &String| {
            parts
                .iter()
                .map(|part| (part.id.clone(), value(part).clone()))
                .collect()
        };
        (by(|part| &part.version), by(|part| &part.hash))
    }

    fn line(&self, catalog: &Catalog, diff: bool) -> String {
        let TakenOn { id, version, .. } = self;
        let records = if diff { "would record" } else { "now records" };
        let mut line = format!(
            "parts/{id} is {id} {version} as published, and {} {records} it",
            project_file::NAME
        );
        if let Some(row) = catalog.best.get(id)
            && Version::parse(&row.version) > Version::parse(version)
        {
            line.push_str(&format!(
                "; {} is newer, and `orbe update {id}` writes it",
                row.version
            ));
        }
        line
    }
}

/// The hash of the copy at `parts/<id>/` when its files are those of `id` at `version` as this
/// registry serves it. `None` when they differ, or it serves no such version to this orbe.
fn published_copy(
    client: &mut Client,
    catalog: &Catalog,
    root: &Path,
    id: &str,
    version: &str,
) -> Result<Option<String>, Fail> {
    let served = catalog
        .rows
        .get(id)
        .and_then(|versions| versions.get(version));
    let Some(row) = served.filter(|row| readable(row)) else {
        return Ok(None);
    };
    let mut forest = Forest {
        nodes: BTreeMap::new(),
    };
    let mut room = orbe_scene::MOST_INSIDE + 1;
    let found = fetch_part(
        client,
        catalog,
        id,
        Version::parse(&row.version),
        &mut Vec::new(),
        &mut room,
        &mut forest,
    )?;
    let versions = BTreeMap::from([(id.to_string(), found)]);
    refuse_unreadable(&forest)?;
    refuse_large(&client.index_url, &forest, &versions, Size::default())?;
    let published = copy_hashes(&[id.to_string()], &versions, &forest)?.remove(id);
    let folder = root.join("parts").join(id);
    let have = project_file::copy_hash(&folder).map_err(|error| io_at(&folder, error))?;
    Ok(published.filter(|hash| *hash == have))
}

/// The `orbe add` that writes `specs`, each as it was named.
fn add_again(dir: Option<&Path>, specs: &[Spec]) -> String {
    command(dir, &spec_names(specs))
}

/// Each of `specs` as it was named, `<id>@<version>` when it pins one.
fn spec_names(specs: &[Spec]) -> Vec<String> {
    specs
        .iter()
        .map(|(id, version)| match version {
            Some(version) => format!("{id}@{version}"),
            None => id.clone(),
        })
        .collect()
}

/// One line per file a write adds below `prefix`.
fn new_files(prefix: &str, files: &[(String, Bytes)]) -> Vec<String> {
    files
        .iter()
        .map(|(rel, bytes)| format!("  new {prefix}{rel}, {}", diff::size(bytes.len())))
        .collect()
}

/// The hash each part's copy will have, from the files [`layout`] places, nested copies
/// included.
fn copy_hashes(
    ids: &[String],
    versions: &BTreeMap<String, String>,
    forest: &Forest,
) -> Result<BTreeMap<String, String>, Fail> {
    let mut out = BTreeMap::new();
    for id in ids {
        let files = layout(id, &versions[id], forest)?;
        let hash =
            orbe_scene::hash_files(files.iter().map(|(rel, bytes)| (rel.as_str(), &bytes[..])));
        out.insert(id.clone(), hash);
    }
    Ok(out)
}

/// What `--diff` says a write does to `orbe.jsonc`.
fn record_line(opened: &Opened, versions: &BTreeMap<String, String>) -> String {
    let parts: Vec<String> = versions
        .iter()
        .map(|(id, version)| format!("{id} {version}"))
        .collect();
    let verb = if opened.project.is_some() {
        "would record"
    } else {
        "would write orbe.jsonc, recording"
    };
    format!("{} {}", verb_at(opened, verb), name_list(&parts))
}

fn verb_at(opened: &Opened, verb: &str) -> String {
    match &opened.at {
        Some(at) if opened.project.is_some() => {
            format!("{verb} in {}", at.join(project_file::NAME).display())
        }
        _ => verb.to_string(),
    }
}

/// Records each part written, at its version and hash, in `orbe.jsonc`, written in the
/// project's folder when it holds none yet. The line says so.
fn record(
    catalog: &Catalog,
    opened: &Opened,
    block: Option<&Row>,
    versions: &BTreeMap<String, String>,
    hashes: &BTreeMap<String, String>,
) -> Result<String, Fail> {
    let mut project = opened.project.clone().unwrap_or_default();
    for (id, version) in versions {
        let Some(hash) = hashes.get(id) else {
            continue;
        };
        project.parts.insert(
            id.clone(),
            project_file::Entry {
                version: version.clone(),
                hash: hash.clone(),
            },
        );
    }
    project.orbe = Some(oldest_orbe(catalog, &project, block));
    let shown = match &opened.at {
        Some(at) => at.join(project_file::NAME).display().to_string(),
        None => project_file::NAME.to_string(),
    };
    project_file::write(&opened.root, &project).map_err(|error| {
        fail(
            "io_error",
            format!(
                "the parts were written, and {shown} was not: {error}. it does not list them, so `orbe outdated` and `orbe update` skip them"
            ),
            "",
            IO,
        )
    })?;
    Ok(format!("wrote {shown}"))
}

fn install_block(
    client: &mut Client,
    catalog: &Catalog,
    opened: &Opened,
    row: &Row,
    diff: bool,
) -> Result<Done, Fail> {
    let root = opened.root.as_path();
    let dir = opened.at.as_deref();
    let mut records = Vec::new();
    if let Some(blob) = client.blob_for_row(row) {
        records.push(blob);
    }
    client.prefetch(&records);
    let (url, item) = client.record(row)?;
    let Item::Block(block) = item else {
        return Err(registry(
            &url,
            "is a part, and the index row says a Block",
            "",
        ));
    };
    require_same(&url, &block.head.name, &block.head.version, row)?;
    let block_row = [row];
    client.prefetch_level(catalog, &block_row);
    let files = client.folder(&url, &block.head, |_| true)?;
    let scene = files
        .get("scene.jsonc")
        .ok_or_else(|| registry(&url, "has no scene.jsonc", ""))?;
    if let Some(first) = orbe_scene::scene_file_findings("scene.jsonc", scene).first() {
        return Err(unread_at(first));
    }
    match orbe_registry::own_part_problem(&block.head.name, &files) {
        Ok(()) => {}
        Err(OwnPartProblem::Refused(detail)) => return Err(registry(&url, &detail, "")),
        Err(OwnPartProblem::Unread { folder, finding }) => {
            return Err(unread(&format!("{folder}/part.jsonc"), &finding));
        }
    }
    let mut forest = Forest {
        nodes: BTreeMap::new(),
    };
    let mut versions = BTreeMap::new();
    let mut stack = Vec::new();
    if block.head.registry_dependencies.len() > orbe_scene::MOST_INSIDE {
        return Err(registry(&url, &orbe_scene::too_many(&block.head.name), ""));
    }
    let mut room = orbe_scene::MOST_INSIDE + 1;
    let dep_rows: Vec<&Row> = block
        .head
        .registry_dependencies
        .iter()
        .filter_map(|dep| {
            if dep.registry.is_some() {
                None
            } else {
                catalog.at(&dep.id, dep.version).ok()
            }
        })
        .collect();
    client.prefetch_level(catalog, &dep_rows);
    for dep in &block.head.registry_dependencies {
        if dep.registry.is_some() {
            return Err(scoped_dep(&url, dep));
        }
        let version = fetch_part(
            client,
            catalog,
            &dep.id,
            Some(dep.version),
            &mut stack,
            &mut room,
            &mut forest,
        )?;
        if let Some(have) = versions.get(&dep.id)
            && have != &version
        {
            return Err(registry(
                &url,
                &format!("`{}` is required at `{have}` and at `{version}`", dep.id),
                "",
            ));
        }
        versions.insert(dep.id.clone(), version);
    }
    let part_ids = orbe_scene::catalog_part_ids(&String::from_utf8_lossy(scene));
    for id in &part_ids {
        if !versions.contains_key(id) {
            return Err(registry(
                &url,
                &format!("names `{id}` in its scene, and its record does not depend on `{id}`"),
                "",
            ));
        }
    }
    let owned: Vec<(String, Bytes)> = files
        .iter()
        .filter(|(path, _)| *path != "block.jsonc")
        .map(|(path, bytes)| (path.clone(), bytes.clone()))
        .collect();
    let kept = block_conflicts(root, dir, &block.head.name, &owned)?;
    let existing = existing_parts(root, &part_ids);
    if !existing.is_empty() {
        return Err(part_exists(
            dir,
            std::slice::from_ref(&block.head.name),
            &existing,
        ));
    }
    let placed: BTreeMap<String, String> = part_ids
        .iter()
        .map(|id| (id.clone(), versions[id].clone()))
        .collect();
    refuse_unreadable(&forest)?;
    let block_size = Size::of_folder(
        owned
            .iter()
            .filter(|(path, _)| !kept.contains(path))
            .map(|(path, bytes)| (path.as_str(), bytes.len() as u64)),
    );
    refuse_large(&client.index_url, &forest, &placed, block_size)?;
    refuse_nesting(&client.index_url, root, &forest, &placed, &owned, &[])?;
    let hashes = copy_hashes(&part_ids, &versions, &forest)?;
    // What is wrong with the Block comes first, then what is wrong with each part it installs.
    let mut notices = catalog.notices(&row.name, &row.version, &Inner::new());
    for id in &part_ids {
        let inner = inner_fetched(id, &versions[id], &forest);
        notices.extend(catalog.notices(id, &versions[id], &inner));
    }
    if diff {
        let mut lines = Vec::new();
        for (rel, bytes) in &owned {
            if kept.contains(rel) {
                lines.push(format!(
                    "{} is already there with the Block's bytes",
                    shown(dir, rel)
                ));
            } else {
                lines.push(format!(
                    "new {}, {}",
                    shown(dir, rel),
                    diff::size(bytes.len())
                ));
            }
        }
        for id in &part_ids {
            let files = layout(id, &versions[id], &forest)?;
            lines.push(format!("parts/{id}: new, {} {}", id, versions[id]));
            lines.extend(new_files(&format!("parts/{id}/"), &files));
        }
        lines.extend(notices.iter().map(Notice::line));
        lines.push(record_line(opened, &placed));
        lines.push(format!(
            "nothing was written; run `{}` to write it",
            command(dir, std::slice::from_ref(&block.head.name))
        ));
        let data = with_notices(
            json!({ "block": block.head.name, "wrote": [], "would_write": part_ids }),
            &notices,
        );
        return Ok(Done {
            text: ended(lines, &notices),
            json: json!({ "ok": true, "data": data }),
        });
    }
    place_all(root, dir, &part_ids, &versions, &forest)?;
    let wrote_files = match write_block_files(root, &owned, &kept) {
        Ok(wrote) => wrote,
        Err(mut failed) => {
            let mut names = failed.written;
            names.extend(part_ids.iter().map(|id| format!("parts/{id}")));
            if !names.is_empty() {
                failed.error.message = format!(
                    "{}. remove {} and run `{}`",
                    failed.error.message,
                    name_list(&names),
                    command(dir, std::slice::from_ref(&block.head.name))
                );
            }
            return Err(failed.error);
        }
    };
    let mut lines = Vec::new();
    let mut written = Vec::new();
    let mut kept_paths = Vec::new();
    for file in &wrote_files {
        let verb = if file.wrote { "wrote" } else { "kept" };
        lines.push(format!("{verb} {}", file.path));
        if file.wrote {
            written.push(file.path.clone());
        } else {
            kept_paths.push(file.path.clone());
        }
    }
    let mut wrote = Vec::new();
    for id in &part_ids {
        let version = &versions[id];
        lines.push(format!("wrote parts/{id} {version}"));
        wrote.push(json!({ "id": id, "version": version, "path": format!("parts/{id}") }));
    }
    lines.extend(notices.iter().map(Notice::line));
    lines.push(record(catalog, opened, Some(row), &placed, &hashes)?);
    let next = next_command(dir);
    lines.push(format!("installed the Block `{}`. {next}", block.head.name));
    let data = with_notices(
        json!({
            "block": block.head.name,
            "files": { "written": written, "kept": kept_paths },
            "wrote": wrote,
            "next": next,
        }),
        &notices,
    );
    Ok(Done {
        text: ended(lines, &notices),
        json: json!({ "ok": true, "data": data }),
    })
}

fn part_card(
    client: &mut Client,
    catalog: &Catalog,
    id: &str,
    more: part::More,
) -> Result<Done, Fail> {
    let rows = &catalog.best;
    let row = if let Some(row) = rows.get(id) {
        *row
    } else if let Some(fail) = needs_newer(catalog.index, id, "") {
        return Err(fail);
    } else {
        let names = listed_names(rows);
        let matches = segments(id, &names);
        if matches.len() == 1 {
            *rows.get(&matches[0]).expect("the match is a row")
        } else if let Some(fail) = matches
            .is_empty()
            .then(|| needs_newer_segment(catalog, id))
            .flatten()
        {
            return Err(fail);
        } else {
            return Err(unknown(id, rows, true));
        }
    };
    let (url, item) = client.record(row)?;
    match item {
        Item::Part(part) => {
            require_same(&url, &part.head.name, &part.head.version, row)?;
            let inner = inner_recorded(client, catalog, &part.head.registry_dependencies)?;
            let notices = catalog.notices(&row.name, &row.version, &inner);
            let file = model_file(&row.name);
            let glb = (part.head.files.iter())
                .find(|one| one.path == file)
                .cloned();
            // The card needs the model for one line only, so it comes without it when the
            // model does not arrive.
            let glb = (glb.map(|file| {
                let from = resolve(&url, &file.url)?;
                client.checked_soon(&from, &file.sha256, file.bytes, "its record")
            }))
            .transpose();
            let glb = match &glb {
                Ok(bytes) => Ok(bytes.as_ref().map(|bytes| &bytes[..])),
                Err(fail) => Err(fail.message.as_str()),
            };
            let (model, model_json) = part::model(&row.name, glb);
            let mut card = card_of(*part)?;
            let breadboard = breadboard(client, catalog, &card)?;
            let facts = part_reads(client, catalog, &card.name)?;
            card.values = facts.values.clone();
            card.margin = facts.margin.clone();
            let read = facts
                .reads
                .as_ref()
                .map(orbe_session::read_line)
                .unwrap_or_default();
            let mut data = card_json(&card, &facts, breadboard.as_deref(), more);
            data["model"] = model_json;
            if let Some(reads) = facts.reads.as_ref() {
                attach_reads(&mut data, reads);
            }
            let text = part::text(
                &card,
                &model,
                breadboard.as_deref(),
                &read,
                &facts.child_ratings,
                &facts.child_notes,
                more,
            );
            Ok(Done {
                text: after_notices(&notices, &text),
                json: json!({ "ok": true, "data": with_notices(data, &notices) }),
            })
        }
        Item::Block(block) => {
            require_same(&url, &block.head.name, &block.head.version, row)?;
            let inner = inner_recorded(client, catalog, &block.head.registry_dependencies)?;
            let notices = catalog.notices(&row.name, &row.version, &inner);
            let card = block_card_of(*block)?;
            let data = serde_json::to_value(&card).expect("a card serializes");
            Ok(Done {
                text: after_notices(&notices, &part::block_text(&card)),
                json: json!({ "ok": true, "data": with_notices(data, &notices) }),
            })
        }
    }
}

/// A card's text with each notice above it.
fn after_notices(notices: &[Notice], text: &str) -> Text {
    let mut out = ended(notices.iter().map(Notice::line).collect(), notices);
    out.push_str(text);
    out
}

/// Marks each object in `value` whose `source` is an estimate with `"estimate": true`, a
/// rating's time constant and peak too, and drops every `source` unless `sources`.
fn mark_estimates(value: &mut serde_json::Value, sources: bool) {
    match value {
        serde_json::Value::Object(map) => {
            if orbe_scene::is_estimate(map.get("source")) {
                map.insert("estimate".into(), json!(true));
            }
            if !sources {
                map.remove("source");
            }
            map.values_mut()
                .for_each(|inner| mark_estimates(inner, sources));
        }
        serde_json::Value::Array(list) => list
            .iter_mut()
            .for_each(|inner| mark_estimates(inner, sources)),
        _ => {}
    }
}

/// The `--json` card: what the text card says, with each value's `est.` as `"estimate": true`.
/// Sources and the inner notes' text come only with `--sources` and `--notes`. File hashes
/// never come, since the text card prints none. A breadboard's holes are ranges, as the text
/// gives them, not one pin each.
fn card_json(
    card: &Card,
    facts: &PartFacts,
    breadboard: Option<&str>,
    more: part::More,
) -> serde_json::Value {
    let mut data = serde_json::to_value(card).expect("a card serializes");
    let rated = |list: &[Rating]| -> serde_json::Value {
        list.iter()
            .map(|rating| {
                let mut one = serde_json::to_value(rating).expect("a rating serializes");
                mark_estimates(&mut one, more.sources);
                one
            })
            .collect()
    };
    data["ratings"] = rated(&card.ratings);
    if !card.values.is_empty() {
        data["values"] = card
            .values
            .iter()
            .map(|value| {
                let mut one = json!({
                    "name": value.name,
                    "value": value.value,
                    "unit": value.unit,
                });
                if orbe_scene::is_estimate(value.source.as_ref()) {
                    one["estimate"] = json!(true);
                }
                if more.sources {
                    one["source"] = json!(value.source);
                }
                one
            })
            .collect();
    }
    if !facts.child_ratings.is_empty() && card.ratings.is_empty() {
        data["child_ratings"] = facts
            .child_ratings
            .iter()
            .map(|(id, ratings)| json!({ "id": id, "ratings": rated(ratings) }))
            .collect();
    }
    if !facts.child_notes.is_empty() {
        data["child_notes"] = facts
            .child_notes
            .iter()
            .map(|child| {
                let notes: Vec<serde_json::Value> = child
                    .notes
                    .iter()
                    .map(|gap| {
                        let mut one = serde_json::to_value(gap).expect("a note serializes");
                        if !more.notes {
                            one.as_object_mut().expect("an object").remove("why");
                        }
                        one
                    })
                    .collect();
                json!({ "refs": child.refs, "id": child.id, "not_simulated": notes })
            })
            .collect();
    }
    if let Some(holes) = &card.holes {
        let hole = |name: &str| holes.strips.iter().flatten().any(|h| h == name);
        let pins: Vec<&orbe_scene::Pin> = card.pins.iter().filter(|pin| !hole(&pin.name)).collect();
        data["pins"] = serde_json::to_value(pins).expect("pins serialize");
        data["holes"] = json!({
            "depth": holes.depth,
            "holes": orbe_scene::holes_text(
                card.pins.iter().map(|p| p.name.as_str()).filter(|n| hole(n))
            ),
            "strips": holes
                .strips
                .iter()
                .map(|strip| orbe_scene::strip_text(strip, ""))
                .collect::<Vec<_>>(),
        });
        // What each strip adds to the edge check, with its basis, as the text always gives it.
        if let Some(wiring) = &holes.wiring {
            let mut one = serde_json::to_value(wiring).expect("a value serializes");
            mark_estimates(&mut one, true);
            data["holes"]["wiring"] = one;
        }
    }
    if let Some(line) = breadboard {
        data["breadboard"] = json!(line);
    }
    let object = data.as_object_mut().expect("a card is an object");
    object.remove("files");
    object.remove("hash");
    data
}

/// The read line, the ratings of this part's direct dependencies, and the notes of the parts
/// inside it.
struct PartFacts {
    reads: Option<orbe_session::Reads>,
    /// The part's own engine values, from its `part.jsonc`.
    values: Vec<orbe_scene::CardValue>,
    /// The part's own `margin` entries, from its `part.jsonc`.
    margin: Vec<orbe_scene::Margin>,
    /// One entry per direct dependency that states a rating with a number. A part id used
    /// many times is one entry. A rating with no number is left off, and so is a child that
    /// then has none. `orbe part` on that child still prints an unrated line.
    child_ratings: Vec<(String, Vec<Rating>)>,
    /// One entry per part inside this one, at any depth, with a `not_simulated` note this
    /// part's own notes do not already give. See `notes_from_children`.
    child_notes: Vec<part::ChildNotes>,
}

/// The refs `orbe get` accepts on `id`, from the same segments `resolve` accepts.
/// The part and the parts it uses are fetched, placed in the scene a registry build uses,
/// and read. `reads` is absent when the record is not a part card. `child_ratings` and
/// `child_notes` come from those same cards: each direct dependency's own ratings and each
/// inner part's own notes, not a field of the record.
fn part_reads(client: &mut Client, catalog: &Catalog, id: &str) -> Result<PartFacts, Fail> {
    let folders = part_folders(client, catalog, id)?;
    facts_from(id, &folders, "registry")
}

/// The name of the 3D model of part `id` in its folder.
fn model_file(id: &str) -> String {
    format!("{id}.glb")
}

/// `id`'s folder and the folder of every part inside it, fetched from the registry, each
/// without its 3D model.
fn part_folders(
    client: &mut Client,
    catalog: &Catalog,
    id: &str,
) -> Result<BTreeMap<String, orbe_scene::Folder>, Fail> {
    let did_not_read = |detail: &str| {
        fail(
            "registry",
            format!("`{id}` did not read: {detail}"),
            "",
            FAILED,
        )
    };
    let mut folders = BTreeMap::new();
    // Each part with how many levels down from `id` it was first reached. The fetch stops
    // where the walk `cards` runs would refuse, so a deep or wide registry is not fetched.
    let mut queue = vec![(id.to_string(), 0usize)];
    let mut seen = BTreeSet::new();
    let rows = &catalog.best;
    client.prefetch_folders(catalog, id);
    while let Some((next, depth)) = queue.pop() {
        if !seen.insert(next.clone()) {
            continue;
        }
        let Some(row) = rows.get(&next).copied() else {
            continue;
        };
        if row.kind != Kind::Part {
            continue;
        }
        if depth > orbe_scene::DEEPEST {
            return Err(did_not_read(&orbe_scene::too_deep(id)));
        }
        if folders.len() > orbe_scene::MOST_INSIDE {
            return Err(did_not_read(&orbe_scene::too_many(id)));
        }
        let (url, item) = client.record(row)?;
        let Item::Part(part) = item else {
            continue;
        };
        // A read draws nothing, so it does without the 3D model, a part's largest file.
        let model = model_file(&next);
        let folder = client.folder(&url, &part.head, |path| path != model)?;
        if let Some(bytes) = folder.get("part.jsonc") {
            let text = String::from_utf8_lossy(bytes);
            queue.extend(
                orbe_scene::catalog_part_ids(&text)
                    .into_iter()
                    .map(|child| (child, depth + 1)),
            );
        }
        for dep in &part.head.registry_dependencies {
            queue.push((dep.id.clone(), depth + 1));
        }
        let folder: orbe_scene::Folder = folder
            .into_iter()
            .map(|(path, bytes)| (path, bytes.to_vec()))
            .collect();
        folders.insert(next, folder);
    }
    Ok(folders)
}

/// The facts of `id`'s card from its folder and those of the parts inside it. `code` names a
/// part that does not read, such as `registry` for one fetched.
fn facts_from(
    id: &str,
    folders: &BTreeMap<String, orbe_scene::Folder>,
    code: &'static str,
) -> Result<PartFacts, Fail> {
    let did_not_read =
        |detail: &str| fail(code, format!("`{id}` did not read: {detail}"), "", FAILED);
    let cards = orbe_scene::cards(folders).map_err(|detail| did_not_read(&detail))?;
    let Some(card) = cards.iter().find(|card| card.name == id) else {
        return Ok(PartFacts {
            reads: None,
            values: Vec::new(),
            margin: Vec::new(),
            child_ratings: Vec::new(),
            child_notes: Vec::new(),
        });
    };
    let child_ratings = ratings_from_children(card, &cards);
    let child_notes = notes_from_children(card, folders, &cards);
    let files = orbe_registry::place_part(folders, &cards, card)
        .map_err(|problem| did_not_read(&problem))?;
    // A chip's firmware is a file the user builds, so a part placed alone reads without it.
    let net = match orbe_scene::read_unbuilt(&files, Path::new("scene.jsonc")) {
        Ok(Ok(net)) => net,
        Ok(Err(unbuilt)) => unbuilt.netlist,
        Err(found) => {
            let text = Diagnostic::list(&found);
            return Err(fail(
                code,
                format!("`{id}` did not read:\n{text}"),
                "",
                FAILED,
            ));
        }
    };
    let reports = orbe_session::model_reports(&net.json, &net.blobs);
    let reads = orbe_session::reads(&net.refs, "r1", &|engine| {
        reports.get(engine).cloned().unwrap_or_default()
    });
    Ok(PartFacts {
        reads: Some(reads),
        values: card.values.clone(),
        margin: card.margin.clone(),
        child_ratings,
        child_notes,
    })
}

/// Ratings with a number on each direct dependency, the part id once, in id order.
fn ratings_from_children(parent: &Card, cards: &[Card]) -> Vec<(String, Vec<Rating>)> {
    parent
        .uses
        .keys()
        .filter_map(|id| {
            let child = cards.iter().find(|card| &card.name == id)?;
            let ratings: Vec<Rating> = child
                .ratings
                .iter()
                .filter(|rating| rating.value.is_some())
                .cloned()
                .collect();
            (!ratings.is_empty()).then_some((id.clone(), ratings))
        })
        .collect()
}

/// The `not_simulated` notes of each part inside this one at any depth, in id order: the part
/// id once with the ref paths that place it, such as `mod.u1` for a chip inside a module. A
/// part placed only as `not_simulated` adds none, and neither do the parts inside it, since
/// the part leaves them out. A note is left off only when the part's own notes give it in
/// the same words.
fn notes_from_children(
    parent: &Card,
    folders: &BTreeMap<String, orbe_scene::Folder>,
    cards: &[Card],
) -> Vec<part::ChildNotes> {
    let mut placed = BTreeMap::new();
    place_children(&parent.name, "", folders, &mut BTreeMap::new(), &mut placed);
    placed
        .into_iter()
        .filter_map(|(id, refs)| {
            let child = cards.iter().find(|card| card.name == id)?;
            let notes: Vec<_> = child
                .not_simulated
                .iter()
                .filter(|gap| {
                    !parent
                        .not_simulated
                        .iter()
                        .any(|own| own.what == gap.what && own.why == gap.why)
                })
                .cloned()
                .collect();
            (!notes.is_empty()).then_some(part::ChildNotes { refs, id, notes })
        })
        .collect()
}

/// Adds each simulated child of part `id`, and the children inside it, to `placed` under its
/// type, at its ref path below `path`. `orbe_scene::cards` has refused a part that reaches
/// itself or holds too many, so the walk ends. `read` keeps each part's children, read once.
fn place_children(
    id: &str,
    path: &str,
    folders: &BTreeMap<String, orbe_scene::Folder>,
    read: &mut BTreeMap<String, Vec<(String, String, bool)>>,
    placed: &mut BTreeMap<String, Vec<String>>,
) {
    let Some(bytes) = folders.get(id).and_then(|folder| folder.get("part.jsonc")) else {
        return;
    };
    let children = read
        .entry(id.to_string())
        .or_insert_with(|| orbe_scene::part_children(&String::from_utf8_lossy(bytes)))
        .clone();
    for (name, ty, dropped) in children {
        if dropped {
            continue;
        }
        let at = if path.is_empty() {
            name
        } else {
            format!("{path}.{name}")
        };
        placed.entry(ty.clone()).or_default().push(at.clone());
        place_children(&ty, &at, folders, read, placed);
    }
}

/// `reads` on a part card's JSON: the ref strings, and the bare ref's note when it has one.
fn attach_reads(data: &mut Value, reads: &orbe_session::Reads) {
    let refs = orbe_session::read_refs(reads);
    if refs.is_empty() {
        return;
    }
    let Some(object) = data.as_object_mut() else {
        return;
    };
    let mut field = json!({ "refs": refs });
    if let Some(note) = &reads.state {
        field["note"] = json!(note);
    }
    object.insert("reads".to_string(), field);
}

fn breadboard(client: &mut Client, catalog: &Catalog, card: &Card) -> Result<Option<String>, Fail> {
    let mut plugs = BTreeMap::new();
    let mut want = vec![card.name.clone()];
    want.extend(card.uses.keys().cloned());
    want.push("breadboard-400".into());
    want.push("breadboard-830".into());
    let best = &catalog.best;
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    for id in &want {
        let Some(row) = best.get(id).copied() else {
            continue;
        };
        if row.kind != Kind::Part {
            continue;
        }
        if seen.insert((row.name.clone(), row.version.clone())) {
            rows.push(row);
        }
    }
    let records = client.row_blobs(&rows);
    client.prefetch(&records);
    let mut files = Vec::new();
    for row in &rows {
        let Some((record_url, item)) = client.item_from_cache(row) else {
            continue;
        };
        let anchors = format!("{}.anchors.json", row.name);
        // A bad path or url is not fetched here. `plug` reports it.
        if check_files(&record_url, &item.head().files).is_ok() {
            files.extend(file_blobs(&record_url, &item.head().files, |path| {
                path == "part.jsonc" || path == anchors
            }));
        }
    }
    client.prefetch(&files);
    for id in want {
        if let Some(plug) = client.plug(catalog, &id)? {
            plugs.insert(id, plug);
        }
    }
    Ok(breadboard_line(&card.name, &|id| plugs.get(id).cloned()))
}

fn search_index(catalog: &Catalog, words: &[String]) -> Result<Done, Fail> {
    let rows = &catalog.best;
    if words.is_empty() {
        let mut parts = Vec::new();
        let mut blocks = Vec::new();
        for row in rows.values() {
            if !row.listed {
                continue;
            }
            match row.kind {
                Kind::Part => parts.push((
                    row.name.clone(),
                    row.categories
                        .as_ref()
                        .and_then(|list| list.first().cloned()),
                    row.title.clone(),
                )),
                Kind::Block => blocks.push((row.name.clone(), row.title.clone())),
            }
        }
        let unreadable = Unreadable::new(
            catalog.newer.values().filter(|row| row.listed).count(),
            ("part or Block", "parts and Blocks"),
            !parts.is_empty() || !blocks.is_empty(),
        );
        let groups = part::catalog_groups(&parts, &blocks);
        let json_groups: Vec<Value> = groups
            .iter()
            .map(|(category, items)| {
                json!({
                    "category": category,
                    "items": items.iter().map(|(id, title)| json!({ "id": id, "title": title })).collect::<Vec<_>>(),
                })
            })
            .collect();
        let text = unreadable.text(part::catalog_text(&groups));
        let mut data = json!({ "groups": json_groups });
        unreadable.add_json(&mut data);
        return Ok(Done {
            text: text.into(),
            json: json!({ "ok": true, "data": data }),
        });
    }
    let lowered: Vec<String> = words.iter().map(|word| word.to_lowercase()).collect();
    let joined = lowered.join(" ");
    let mut ranked: Vec<(u8, &Row)> = rows
        .values()
        .filter_map(|row| rank_row(row, &lowered, &joined).map(|rank| (rank, *row)))
        .collect();
    ranked.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.name.cmp(&b.1.name))
            .then(a.1.kind.cmp(&b.1.kind))
    });
    let parts: Vec<&Row> = ranked
        .iter()
        .filter(|(_, row)| row.kind == Kind::Part)
        .map(|(_, row)| *row)
        .collect();
    let blocks: Vec<&Row> = ranked
        .iter()
        .filter(|(_, row)| row.kind == Kind::Block)
        .map(|(_, row)| *row)
        .collect();
    let pairs = |rows: &[&Row]| -> Vec<(String, String)> {
        rows.iter()
            .map(|row| (row.name.clone(), row.title.clone()))
            .collect()
    };
    // Each hit's id, title and kind. `orbe part <id>` gives the rest.
    let hit = |row: &&Row| {
        json!({
            "id": row.name,
            "title": row.title,
            "kind": match row.kind {
                Kind::Part => "part",
                Kind::Block => "block",
            },
        })
    };
    let unreadable = Unreadable::new(
        catalog
            .newer
            .values()
            .filter(|row| rank_row(row, &lowered, &joined).is_some())
            .count(),
        ("part or Block that matches", "parts and Blocks that match"),
        !ranked.is_empty(),
    );
    let text = unreadable.text(part::search_text(&pairs(&parts), &pairs(&blocks), words));
    let mut data = json!({
        "parts": parts.iter().map(hit).collect::<Vec<_>>(),
        "blocks": blocks.iter().map(hit).collect::<Vec<_>>(),
    });
    if parts.is_empty() && blocks.is_empty() {
        data["hint"] = json!(part::MAKE_ONE);
    }
    unreadable.add_json(&mut data);
    Ok(Done {
        text: text.into(),
        json: json!({ "ok": true, "data": data }),
    })
}

fn rank_row(row: &Row, words: &[String], joined: &str) -> Option<u8> {
    if !row.listed {
        return None;
    }
    let maker = row.maker.as_deref().unwrap_or("");
    let number = row.number.as_deref().unwrap_or("");
    let description = row.description.as_deref().unwrap_or("");
    let cats = row.categories.as_deref().unwrap_or(&[]);
    let mut fields: Vec<&str> = Vec::with_capacity(5 + cats.len());
    fields.extend_from_slice(&[&row.name, &row.title, maker, number, description]);
    for category in cats {
        fields.push(category);
    }
    let haystack = fields.join("\n").to_lowercase();
    let title_words = words_of(&row.title);
    let name_words = words_of(&row.name);
    let mut norm_tokens: Vec<String> = Vec::new();
    for field in &fields {
        norm_tokens.extend(hyphen_tokens(field));
    }
    norm_tokens.push(compact(&row.name));
    norm_tokens.push(compact(maker));
    norm_tokens.push(compact(number));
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
    let cid = compact(&row.name);
    let cjoined = compact(joined);
    if row.name.eq_ignore_ascii_case(joined)
        || words.iter().any(|word| row.name.eq_ignore_ascii_case(word))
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
        Some(1)
    } else {
        Some(2)
    }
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

fn row_json(row: &Row) -> Value {
    let mut value = json!({
        "id": row.name,
        "version": row.version,
        "title": row.title,
        "type": match row.kind {
            Kind::Part => "part",
            Kind::Block => "block",
        },
    });
    let object = value.as_object_mut().expect("a row is an object");
    if let Some(description) = &row.description {
        object.insert("description".into(), json!(description));
    }
    if let Some(categories) = &row.categories {
        object.insert("categories".into(), json!(categories));
    }
    if let Some(maker) = &row.maker {
        object.insert("maker".into(), json!(maker));
    }
    if let Some(number) = &row.number {
        object.insert("number".into(), json!(number));
    }
    value
}

fn listed_names(rows: &BTreeMap<String, &Row>) -> Vec<String> {
    rows.iter()
        .filter(|(_, row)| row.listed)
        .map(|(name, _)| name.clone())
        .collect()
}

fn unknown(id: &str, rows: &BTreeMap<String, &Row>, list: bool) -> Fail {
    let names = listed_names(rows);
    let matches = segments(id, &names);
    // `orbe part` lists every close id, and every id a word is a segment of when several match.
    // `orbe add` names the one closest id, the same suggestion a typo in a scene gets.
    let near = if list && matches.len() > 1 {
        matches
    } else if list {
        near_names(id, &names)
    } else {
        closest(id, &names).into_iter().collect()
    };
    let hint = if near.is_empty() {
        "the registry has no Block or part with that id; `orbe search <word>` finds one by a word of its title".to_string()
    } else {
        let listed = near
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("did you mean {listed}?")
    };
    fail(
        "unknown_part",
        format!("no Block or part named `{id}`"),
        hint,
        FAILED,
    )
}

fn segments(word: &str, ids: &[String]) -> Vec<String> {
    let want = word.to_lowercase();
    let mut found: Vec<String> = ids
        .iter()
        .filter(|id| words_of(id).iter().any(|segment| segment == &want))
        .cloned()
        .collect();
    found.sort();
    found.dedup();
    found
}

/// The id closest to `name`, when one is close enough to be a likely typo.
fn closest(name: &str, ids: &[String]) -> Option<String> {
    near_names(name, ids).into_iter().next()
}

/// The ids close enough to `name` to be a likely typo, closest first, at most eight.
fn near_names(name: &str, ids: &[String]) -> Vec<String> {
    let want = name.to_lowercase();
    let mut scored: Vec<(f64, String)> = ids
        .iter()
        .filter(|id| id.as_str() != name)
        .map(|id| (strsim::jaro_winkler(&want, &id.to_lowercase()), id.clone()))
        .filter(|(score, _)| *score >= 0.8)
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.truncate(8);
    scored.into_iter().map(|(_, id)| id).collect()
}

/// What the index says is wrong with a version a command names. The text and the `--json` of
/// every command print it from here.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Notice {
    id: String,
    version: String,
    /// The part or Block that holds it, for a part inside one.
    inside: Option<String>,
    text: String,
}

impl Notice {
    fn line(&self) -> String {
        let Notice {
            id, version, text, ..
        } = self;
        match &self.inside {
            Some(holder) => format!("notice on {id} {version}, inside {holder}: {text}"),
            None => format!("notice on {id} {version}: {text}"),
        }
    }

    fn json(&self) -> Value {
        json!({ "id": self.id, "version": self.version, "inside": self.inside, "notice": self.text })
    }
}

/// `data` with `notices`, the same ones the text prints.
fn with_notices(mut data: Value, notices: &[Notice]) -> Value {
    data["notices"] = notices.iter().map(Notice::json).collect();
    data
}

/// The parts inside a part, at any depth, each with its version.
type Inner = BTreeSet<(String, String)>;

/// The parts inside `id` at `version`, as `forest` fetched them.
fn inner_fetched(id: &str, version: &str, forest: &Forest) -> Inner {
    let mut inner = Inner::new();
    let mut queue = vec![(id.to_string(), version.to_string())];
    while let Some((id, version)) = queue.pop() {
        let node = (forest.nodes.get(&id)).and_then(|versions| versions.get(&version));
        for (dep, version) in node.iter().flat_map(|node| &node.uses) {
            let dep = (dep.clone(), version.to_string());
            if inner.insert(dep.clone()) {
                queue.push(dep);
            }
        }
    }
    inner
}

/// The parts inside the copy in `folder`, whose `parts/` holds each with its version. None when
/// the folder does not read, which whatever hashes or shows it says.
fn inner_copied(folder: &Path) -> Inner {
    let files = project_file::copy_files(folder).unwrap_or_default();
    files
        .iter()
        .filter_map(|(rel, bytes)| {
            let (above, id) = rel.strip_suffix("/part.jsonc")?.rsplit_once('/')?;
            let nested = above == "parts" || above.ends_with("/parts");
            let version = nested.then(|| version_in(bytes)).flatten()?;
            Some((id.to_string(), version))
        })
        .collect()
}

/// The parts `deps` name and the parts inside those, as their records name them. It reads no
/// record when the index holds no notice, since only a notice needs them.
fn inner_recorded(
    client: &mut Client,
    catalog: &Catalog,
    deps: &[orbe_registry::Dependency],
) -> Result<Inner, Fail> {
    let mut inner = Inner::new();
    if catalog.index.items.iter().all(|row| row.notice.is_none()) {
        return Ok(inner);
    }
    let mut queue: Vec<(String, Version)> =
        deps.iter().map(|d| (d.id.clone(), d.version)).collect();
    // The records of each level go together, and the walk below finds them in hand.
    let mut level: Vec<&Row> = (deps.iter())
        .filter_map(|dep| catalog.at(&dep.id, dep.version).ok())
        .collect();
    client.prefetch(&client.row_blobs(&level));
    let mut seen = BTreeSet::new();
    while !level.is_empty() {
        level = client.prefetch_below(
            &level,
            |_, _| false,
            |dep| {
                let new = seen.len() <= orbe_scene::MOST_INSIDE
                    && seen.insert((dep.id.clone(), dep.version));
                catalog.at(&dep.id, dep.version).ok().filter(|_| new)
            },
        );
    }
    while let Some((id, version)) = queue.pop() {
        if inner.len() > orbe_scene::MOST_INSIDE || !inner.insert((id.clone(), version.to_string()))
        {
            continue;
        }
        let row = catalog.at(&id, version)?;
        if let (_, Item::Part(part)) = client.record(row)? {
            let deps = part.head.registry_dependencies.iter();
            queue.extend(deps.map(|dep| (dep.id.clone(), dep.version)));
        }
    }
    Ok(inner)
}

/// The oldest orbe that reads `project`: the newest `orbe` among what the file says already,
/// the index rows of its parts and `block`, the Block just installed. This orbe when none
/// says, as with a registry built from a working tree.
fn oldest_orbe(catalog: &Catalog, project: &project_file::Project, block: Option<&Row>) -> Version {
    let rows = project
        .parts
        .iter()
        .filter_map(|(id, entry)| catalog.rows.get(id.as_str())?.get(entry.version.as_str()));
    rows.copied()
        .chain(block)
        .filter_map(|row| row.orbe.as_deref().and_then(Version::parse))
        .chain(project.orbe)
        .max()
        .unwrap_or_else(orbe_scene::this_orbe)
}

/// A row with no `orbe` is one every orbe may try. A row that names a newer orbe is skipped.
fn readable(row: &Row) -> bool {
    match &row.orbe {
        None => true,
        Some(orbe) => Version::parse(orbe).is_some_and(|need| need <= orbe_scene::this_orbe()),
    }
}

/// The index, checked once when it is fetched, with its rows found by id, so a lookup does
/// not walk every row.
struct Catalog<'a> {
    index: &'a Index,
    /// The newest version of each item this orbe can read.
    best: BTreeMap<String, &'a Row>,
    /// The newest version of each item every version of which needs a newer orbe.
    newer: BTreeMap<&'a str, &'a Row>,
    /// Every row, by id and version.
    rows: BTreeMap<&'a str, BTreeMap<&'a str, &'a Row>>,
}

impl<'a> Catalog<'a> {
    /// The notice on `id` at `version`, then one for each part in `inner`, the parts inside it.
    fn notices(&self, id: &str, version: &str, inner: &Inner) -> Vec<Notice> {
        let on = |part: &str, version: &str, inside: Option<&str>| {
            let text = self.rows.get(part)?.get(version)?.notice.clone()?;
            Some(Notice {
                id: part.to_string(),
                version: version.to_string(),
                inside: inside.map(str::to_string),
                text,
            })
        };
        let inside = inner
            .iter()
            .filter_map(|(part, version)| on(part, version, Some(id)));
        on(id, version, None).into_iter().chain(inside).collect()
    }

    /// [`Catalog::notices`] on the copy of `id` in `folder`.
    fn notices_on_copy(&self, id: &str, version: &str, folder: &Path) -> Vec<Notice> {
        self.notices(id, version, &inner_copied(folder))
    }

    /// `index` has passed `orbe_registry::validate_index`, as [`Client::index`] checks.
    fn new(index: &'a Index) -> Catalog<'a> {
        let mut best: BTreeMap<String, &Row> = BTreeMap::new();
        let mut rows: BTreeMap<&str, BTreeMap<&str, &Row>> = BTreeMap::new();
        for row in &index.items {
            rows.entry(&row.name).or_default().insert(&row.version, row);
            if !readable(row) {
                continue;
            }
            let version = Version::parse(&row.version).expect("validate_index checked the version");
            let newer = best.get(&row.name).is_none_or(|have| {
                version > Version::parse(&have.version).expect("validate_index checked the version")
            });
            if newer {
                best.insert(row.name.clone(), row);
            }
        }
        let newer = rows
            .iter()
            .filter(|(name, _)| !best.contains_key(**name))
            .filter_map(|(name, versions)| {
                let newest = versions
                    .values()
                    .max_by_key(|row| Version::parse(&row.version))?;
                Some((*name, *newest))
            })
            .collect();
        Catalog {
            index,
            best,
            newer,
            rows,
        }
    }

    /// The row `orbe add` writes for `id`: the one at `version` when it pins one, else the
    /// newest this orbe reads.
    fn chosen(&self, id: &str, version: Option<Version>) -> Result<&'a Row, Fail> {
        let Some(version) = version else {
            return match self.best.get(id) {
                Some(row) => Ok(row),
                None => Err(needs_newer(self.index, id, ". nothing was written")
                    .unwrap_or_else(|| unknown(id, &self.best, false))),
            };
        };
        let text = version.to_string();
        let Some(versions) = self.rows.get(id) else {
            return Err(unknown(id, &self.best, false));
        };
        let Some(row) = versions.get(text.as_str()).copied() else {
            let mut have: Vec<&str> = versions.keys().copied().collect();
            have.sort_by_key(|version| Version::parse(version));
            return Err(fail(
                "unknown_version",
                format!("the registry has no `{id}` {text}. nothing was written"),
                format!("its versions: {}", have.join(", ")),
                FAILED,
            ));
        };
        if !readable(row) {
            return Err(fail(
                "part_format",
                format!("`{id}` {text} needs a newer orbe. nothing was written"),
                UPDATE,
                FAILED,
            ));
        }
        Ok(row)
    }

    /// The row of `id` at `version`.
    fn at(&self, id: &str, version: Version) -> Result<&'a Row, Fail> {
        let text = version.to_string();
        self.rows
            .get(id)
            .and_then(|versions| versions.get(text.as_str()))
            .copied()
            .ok_or_else(|| registry(&index_url(), &format!("has no `{id}@{text}`"), ""))
    }
}

/// The installed version is not the newest row. The newer one needs a newer orbe.
fn newer_note(index: &Index, id: &str, installed: &str) -> Option<String> {
    let installed = Version::parse(installed)?;
    let newer = index
        .items
        .iter()
        .filter(|row| row.name == id)
        .any(|row| Version::parse(&row.version).is_some_and(|version| version > installed));
    newer.then(|| format!("`{id}` has a newer version. {UPDATE}"))
}

/// Every version of `id` needs a newer orbe. `None` when the index has no such id. `ending`
/// follows the message, such as ". nothing was written" for `orbe add`.
fn needs_newer(index: &Index, id: &str, ending: &str) -> Option<Fail> {
    let mut versions: Vec<&Row> = index.items.iter().filter(|row| row.name == id).collect();
    if versions.is_empty() {
        return None;
    }
    versions.sort_by_key(|row| Version::parse(&row.version));
    let row = versions.last().copied()?;
    Some(fail(
        "part_format",
        format!("`{id}` {} needs a newer orbe{ending}", row.version),
        UPDATE,
        FAILED,
    ))
}

/// The items a listing leaves out because each needs a newer orbe, said in text and JSON. `what`
/// names one and several, such as ("Block", "Blocks"), and `more` says they are beside the ones
/// listed.
struct Unreadable {
    count: usize,
    what: (&'static str, &'static str),
    more: bool,
}

impl Unreadable {
    fn new(count: usize, what: (&'static str, &'static str), more: bool) -> Unreadable {
        Unreadable { count, what, more }
    }

    /// `listed`, the listing's own text, then the line on what it leaves out. A listing with
    /// nothing in it says only that line.
    fn text(&self, listed: String) -> String {
        if self.count == 0 {
            return listed;
        }
        let mut text = if self.more { listed } else { String::new() };
        let more = if self.more { " more" } else { "" };
        let (what, verb) = if self.count == 1 {
            (self.what.0, "needs")
        } else {
            (self.what.1, "need")
        };
        text.push_str(&format!(
            "{}{more} {what} {verb} a newer orbe\n  hint: {UPDATE}\n",
            self.count
        ));
        text
    }

    fn add_json(&self, data: &mut Value) {
        if self.count == 0 {
            return;
        }
        data["needs_newer_orbe"] = json!({ "count": self.count, "hint": UPDATE });
    }
}

/// The id or ids among the items only a newer orbe reads that `word` names a segment of, as
/// `orbe part` finds a part by a segment of its id.
fn needs_newer_segment(catalog: &Catalog, word: &str) -> Option<Fail> {
    let names: Vec<String> = catalog
        .newer
        .values()
        .filter(|row| row.listed)
        .map(|row| row.name.clone())
        .collect();
    match segments(word, &names).as_slice() {
        [] => None,
        [one] => needs_newer(catalog.index, one, ""),
        many => Some(fail(
            "part_format",
            format!(
                "`{word}` matches {} parts and Blocks that need a newer orbe: {}",
                many.len(),
                many.join(", ")
            ),
            UPDATE,
            FAILED,
        )),
    }
}

fn fetch_part(
    client: &mut Client,
    catalog: &Catalog,
    id: &str,
    version: Option<Version>,
    stack: &mut Vec<String>,
    room: &mut usize,
    forest: &mut Forest,
) -> Result<String, Fail> {
    if stack.iter().any(|seen| seen == id) {
        return Err(registry(
            &client.index_url,
            &format!("`{id}` depends on itself through {}", stack.join(", ")),
            "",
        ));
    }
    if stack.len() > orbe_scene::DEEPEST {
        return Err(registry(
            &client.index_url,
            &orbe_scene::too_deep(&stack[0]),
            "",
        ));
    }
    let row = match version {
        Some(version) => catalog.at(id, version)?,
        None => catalog
            .best
            .get(id)
            .copied()
            .ok_or_else(|| unknown(id, &catalog.best, false))?,
    };
    if row.kind != Kind::Part {
        return Err(registry(
            &client.index_url,
            &format!("`{id}` is a Block, and a part depends on it"),
            "",
        ));
    }
    let stored = row.version.clone();
    if forest
        .nodes
        .get(id)
        .is_some_and(|versions| versions.contains_key(&stored))
    {
        return Ok(stored);
    }
    // Each part a top part holds is fetched once. One that holds more than a part may is
    // refused before the rest are fetched.
    let outer = stack.first().map_or(id, String::as_str);
    if *room == 0 {
        return Err(registry(
            &client.index_url,
            &orbe_scene::too_many(outer),
            "",
        ));
    }
    *room -= 1;
    let (url, item) = client.record(row)?;
    let Item::Part(part) = item else {
        return Err(registry(
            &url,
            "is a Block, and the index row says a part",
            "",
        ));
    };
    require_same(&url, &part.head.name, &part.head.version, row)?;
    if part.head.registry_dependencies.len() > orbe_scene::MOST_INSIDE {
        return Err(registry(&url, &orbe_scene::too_many(id), ""));
    }
    let files = client.folder(&url, &part.head, |_| true)?;
    let mut uses = Vec::new();
    for dep in &part.head.registry_dependencies {
        if dep.registry.is_some() {
            return Err(scoped_dep(&url, dep));
        }
        uses.push((dep.id.clone(), dep.version));
    }
    forest.nodes.entry(id.to_string()).or_default().insert(
        stored.clone(),
        Node {
            files,
            uses: uses.clone(),
        },
    );
    stack.push(id.to_string());
    let child_rows: Vec<&Row> = uses
        .iter()
        .filter_map(|(dep, version)| catalog.at(dep, *version).ok())
        .collect();
    client.prefetch_level(catalog, &child_rows);
    for (dep, version) in uses {
        fetch_part(client, catalog, &dep, Some(version), stack, room, forest)?;
    }
    stack.pop();
    Ok(stored)
}

fn require_same(url: &str, name: &str, version: &str, row: &Row) -> Result<(), Fail> {
    if name == row.name && version == row.version {
        Ok(())
    } else {
        Err(registry(
            url,
            &format!(
                "is `{name}` `{version}`, and its index row is `{}` `{}`",
                row.name, row.version
            ),
            "",
        ))
    }
}

fn scoped_dep(url: &str, dep: &orbe_registry::Dependency) -> Fail {
    registry(
        url,
        &format!("depends on `{dep}`, and {}", orbe_scene::REGISTRY_ONLY),
        "",
    )
}

fn card_of(part: orbe_registry::PartItem) -> Result<Card, Fail> {
    let orbe_registry::PartItem {
        head,
        real,
        pins,
        params,
        ratings,
        not_simulated,
        docs,
        buy,
        lit,
        dim,
        pressable,
        holes,
    } = part;
    let uses = bare_uses(&head)?;
    let files = card_files(&head.files);
    Ok(Card {
        name: head.name,
        title: head.title,
        version: head.version,
        license: head.license,
        hash: head.hash,
        description: head.description,
        categories: head.categories,
        real,
        pins,
        params,
        values: Vec::new(),
        margin: Vec::new(),
        ratings,
        not_simulated,
        docs,
        files,
        uses,
        used_by: Vec::new(),
        buy,
        lit,
        dim,
        pressable,
        holes,
    })
}

fn block_card_of(block: orbe_registry::BlockItem) -> Result<BlockCard, Fail> {
    let parts = bare_uses(&block.head)?;
    let files = card_files(&block.head.files);
    Ok(BlockCard {
        name: block.head.name,
        version: block.head.version,
        hash: block.head.hash,
        title: block.head.title,
        description: block.head.description,
        categories: block.head.categories,
        board: block.board,
        license: block.head.license,
        parts,
        files,
    })
}

fn bare_uses(head: &orbe_registry::Head) -> Result<BTreeMap<String, String>, Fail> {
    let mut uses = BTreeMap::new();
    for dep in &head.registry_dependencies {
        if dep.registry.is_some() {
            return Err(scoped_dep(&head.name, dep));
        }
        uses.insert(dep.id.clone(), dep.version.to_string());
    }
    Ok(uses)
}

fn card_files(files: &[orbe_registry::File]) -> Vec<CardFile> {
    files
        .iter()
        .map(|file| CardFile {
            path: file.path.clone(),
            sha256: file.sha256.clone(),
            bytes: file.bytes,
            license: file.license.clone(),
        })
        .collect()
}

fn existing_parts(root: &Path, ids: &[String]) -> Vec<String> {
    ids.iter().filter_map(|id| already(root, id)).collect()
}

fn already(root: &Path, id: &str) -> Option<String> {
    let path = root.join("parts").join(id);
    let meta = fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink() {
        return Some(format!("parts/{id} is already a link, not a folder"));
    }
    if !meta.is_dir() {
        return Some(format!("parts/{id} is already a file, not a folder"));
    }
    match read_version(&path) {
        Some(version) => Some(format!("parts/{id} is already {id} {version}")),
        None => Some(format!("parts/{id} is already there")),
    }
}

fn read_version(dir: &Path) -> Option<String> {
    version_in(&orbe_scene::read_file(&dir.join("part.jsonc")).ok()?)
}

/// The version a part file gives.
fn version_in(bytes: &[u8]) -> Option<String> {
    let value = jsonc_value(bytes)?;
    let version = value.get("version")?.as_str()?;
    Version::parse(version).map(|version| version.to_string())
}

fn part_exists(dir: Option<&Path>, ids: &[String], lines: &[String]) -> Fail {
    let pronoun = if lines.len() == 1 { "it" } else { "them" };
    fail(
        "part_exists",
        lines.join("\n"),
        format!("remove {pronoun} and run `{}`", command(dir, ids)),
        FAILED,
    )
}

enum Seen {
    Missing,
    Match,
    Differ,
    Link(String),
    Blocked,
}

/// Scene first, so a project that already has one hears `scene_exists` whatever else differs.
fn block_conflicts(
    root: &Path,
    dir: Option<&Path>,
    id: &str,
    files: &[(String, Bytes)],
) -> Result<BTreeSet<String>, Fail> {
    let mut ordered: Vec<&(String, Bytes)> = files
        .iter()
        .filter(|file| file.0 == "scene.jsonc")
        .collect();
    ordered.extend(files.iter().filter(|file| file.0 != "scene.jsonc"));
    let mut kept = BTreeSet::new();
    for (rel, bytes) in ordered {
        match seen(root, rel, bytes).map_err(|error| io_at(&root.join(rel), error))? {
            Seen::Match => {
                kept.insert(rel.clone());
            }
            Seen::Missing => {}
            Seen::Link(at) => return Err(is_a_link(dir, id, &at)),
            Seen::Differ | Seen::Blocked => return Err(in_the_way(dir, id, rel)),
        }
    }
    Ok(kept)
}

fn seen(root: &Path, rel: &str, bytes: &[u8]) -> io::Result<Seen> {
    let mut cur = root.to_path_buf();
    let segments: Vec<&str> = rel.split('/').collect();
    for (index, segment) in segments.iter().enumerate() {
        cur.push(segment);
        let meta = match fs::symlink_metadata(&cur) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Seen::Missing),
            Err(error) => return Err(error),
        };
        if meta.file_type().is_symlink() {
            return Ok(Seen::Link(rel_of(&segments[..=index])));
        }
        let last = index + 1 == segments.len();
        if last {
            if !meta.is_file() {
                return Ok(Seen::Blocked);
            }
            let got = orbe_scene::read_file(&cur)?;
            return Ok(if got == bytes {
                Seen::Match
            } else {
                Seen::Differ
            });
        } else if !meta.is_dir() {
            return Ok(Seen::Blocked);
        }
    }
    Ok(Seen::Missing)
}

fn rel_of(segments: &[&str]) -> String {
    segments.join("/")
}

fn in_the_way(dir: Option<&Path>, id: &str, rel: &str) -> Fail {
    let fresh = format!(
        "mkdir {} && {}",
        shell_word(id),
        command(Some(Path::new(id)), &[id.to_string()])
    );
    let path = shown(dir, rel);
    if rel == "scene.jsonc" {
        fail(
            "scene_exists",
            format!(
                "{path} already holds a scene, and the Block `{id}` brings its own. orbe does not merge scenes. nothing was written"
            ),
            format!("install it into an empty folder: `{fresh}`"),
            FAILED,
        )
    } else {
        fail(
            "file_exists",
            format!("{path} is already there and is not the Block `{id}`'s. nothing was written"),
            format!(
                "move {path} out of the way and run `{}` again, or install into an empty folder: `{fresh}`",
                command(dir, &[id.to_string()])
            ),
            FAILED,
        )
    }
}

fn is_a_link(dir: Option<&Path>, id: &str, rel: &str) -> Fail {
    let path = shown(dir, rel);
    fail(
        "symlink",
        format!(
            "{path} is a link, and orbe add does not write through a link. nothing was written"
        ),
        format!(
            "remove the link {path}, then run `{}` again",
            command(dir, &[id.to_string()])
        ),
        FAILED,
    )
}

/// What is about to be written does not nest as parts may, read as `orbe check` will read it.
/// The project is laid out in memory over the folder on disk: each part in `tops` at
/// `parts/<id>/` with the copies nested in it, and `files` at the project's root, as a Block
/// writes them. [`orbe_scene::nesting`] then reads it from its scene, with each of `also`
/// placed too, as the scene reader reads a project: every `type` a scene or a part file names,
/// by id or by path, found in the placing part's own `parts/` or in the project's, whether
/// this command writes it or it is already there. The parts placed are counted across the
/// whole scene. Run after [`refuse_large`], so the layout is bounded.
fn refuse_nesting(
    index_url: &str,
    root: &Path,
    forest: &Forest,
    tops: &BTreeMap<String, String>,
    files: &[(String, Bytes)],
    also: &[String],
) -> Result<(), Fail> {
    let mut planned: Vec<(PathBuf, Bytes)> = files
        .iter()
        .map(|(rel, bytes)| (join_rel(root, rel), bytes.clone()))
        .collect();
    for (id, version) in tops {
        let dest = root.join("parts").join(id);
        for (rel, bytes) in layout(id, version, forest)? {
            planned.push((join_rel(&dest, &rel), bytes));
        }
    }
    let project = orbe_scene::Files::over_disk(planned);
    match orbe_scene::nesting(&project, &root.join("scene.jsonc"), also) {
        Some(problem) => Err(registry(index_url, &problem, "")),
        None => Ok(()),
    }
}

/// More than [`budget`] lets one command lay out would be written: each part in `tops` with
/// the copies of the parts it uses nested inside it, counted once per copy, and `block`, a
/// Block's own files.
fn refuse_large(
    index_url: &str,
    forest: &Forest,
    tops: &BTreeMap<String, String>,
    block: Size,
) -> Result<(), Fail> {
    let node = |(id, version): &(String, String)| {
        forest
            .nodes
            .get(id)
            .and_then(|versions| versions.get(version))
    };
    let size = budget::laid_out(
        tops.iter()
            .map(|(id, version)| (id.clone(), version.clone())),
        |key| {
            node(key).map_or_else(Size::default, |node| {
                Size::of_folder(
                    node.files
                        .iter()
                        .map(|(path, bytes)| (path.as_str(), bytes.len() as u64)),
                )
            })
        },
        |key| {
            node(key).map_or_else(Vec::new, |node| {
                node.uses
                    .iter()
                    .map(|(dep, version)| (dep.clone(), version.to_string()))
                    .collect()
            })
        },
        |(id, _)| id.clone(),
    )
    .map_err(|problem| registry(index_url, &problem, ""))?
    .plus(block);
    match size.problem("this install would write") {
        Some(problem) => Err(fail(
            "registry",
            format!("{problem}. nothing was written"),
            "",
            FAILED,
        )),
        None => Ok(()),
    }
}

/// A part this binary's reader refuses is not written, nor one with no `part.jsonc` to read,
/// nor one that ships a copy of a part, `parts/<id>/part.jsonc` at any depth, that the reader
/// refuses. A format newer than this binary reads asks for the install command. Any other
/// finding keeps that finding's own hint.
fn refuse_unreadable(forest: &Forest) -> Result<(), Fail> {
    for (id, versions) in &forest.nodes {
        for node in versions.values() {
            // `part_findings` finds nothing in a file that is not there.
            let Some(bytes) = node.files.get("part.jsonc") else {
                return Err(fail(
                    "registry",
                    format!(
                        "{id}: its record lists no part.jsonc, so this orbe cannot read the part. nothing was written"
                    ),
                    "",
                    FAILED,
                ));
            };
            let part = orbe_scene::Folder::from([("part.jsonc".to_string(), bytes.to_vec())]);
            let found = orbe_scene::part_findings(id, &part);
            if let Some(first) = found.first() {
                return Err(unread(id, first));
            }
            for (rel, bytes) in &node.files {
                if rel.starts_with("parts/") && rel.ends_with("/part.jsonc") {
                    let rel = format!("parts/{id}/{rel}");
                    let found = orbe_scene::part_file_findings(&rel, bytes);
                    if let Some(first) = found.first() {
                        return Err(unread_at(first));
                    }
                }
            }
        }
    }
    Ok(())
}

/// [`unread`] for a file the project will hold, named with the place of `finding` in it, as
/// `orbe check` names it once the file is written.
fn unread_at(finding: &Diagnostic) -> Fail {
    let at = format!("{}:{}:{}", finding.file, finding.line, finding.column);
    unread(&at, finding)
}

/// The part reader's `finding` in the part `what` names, which fails the whole command before
/// anything is written. A part format newer than this binary reads asks for an update.
fn unread(what: &str, finding: &Diagnostic) -> Fail {
    let newer = finding.code == Code::PartFormat
        && finding.message.contains("newer than this binary reads");
    let hint = if newer {
        UPDATE.to_string()
    } else {
        finding.hint.clone()
    };
    fail(
        finding.code.as_str(),
        format!("{what}: {}. nothing was written", finding.message),
        hint,
        FAILED,
    )
}

fn place_all(
    root: &Path,
    dir: Option<&Path>,
    ids: &[String],
    versions: &BTreeMap<String, String>,
    forest: &Forest,
) -> Result<(), Fail> {
    // Every part is laid out before any is written, so one that cannot be leaves no folder.
    let layouts = ids
        .iter()
        .map(|id| layout(id, &versions[id], forest))
        .collect::<Result<Vec<_>, _>>()?;
    let mut staged: Vec<PathBuf> = Vec::new();
    for (id, files) in ids.iter().zip(&layouts) {
        let stage = root.join("parts").join(format!(".add-{id}"));
        let written = files
            .iter()
            .try_for_each(|(rel, bytes)| write_new(&join_rel(&stage, rel), bytes));
        if let Err(error) = written {
            let _ = remove_path(&stage);
            for other in &staged {
                let _ = remove_path(other);
            }
            return Err(error);
        }
        staged.push(stage);
    }
    let mut committed = Vec::new();
    for (index, id) in ids.iter().enumerate() {
        let dest = root.join("parts").join(id);
        if let Err(error) = fs::rename(&staged[index], &dest) {
            for left in &staged[index..] {
                let _ = remove_path(left);
            }
            let message = if committed.is_empty() {
                io_at(&dest, error).message
            } else {
                format!(
                    "{}. remove {} and run `{}`",
                    io_at(&dest, error).message,
                    folder_list(&committed),
                    command(dir, ids)
                )
            };
            return Err(fail("io_error", message, "", IO));
        }
        committed.push(id.clone());
    }
    Ok(())
}

/// Each file `orbe add` writes for part `id` at `version`, by its path in the part's folder:
/// the part's own files, and a copy of each part it uses in `parts/<dep>/`. Run after
/// [`refuse_large`], which found the parts nest as parts may and the files fit. Two paths that
/// are one file or folder on a disk that ignores case, such as a part's own
/// `PARTS/led/part.jsonc` or its file `PARTS` beside the copy of `led` it uses in
/// `parts/led/`, are refused.
fn layout(id: &str, version: &str, forest: &Forest) -> Result<Vec<(String, Bytes)>, Fail> {
    fn walk(
        prefix: &str,
        id: &str,
        version: &str,
        forest: &Forest,
        out: &mut Vec<(String, Bytes)>,
    ) -> Result<(), Fail> {
        let Some(node) = forest
            .nodes
            .get(id)
            .and_then(|versions| versions.get(version))
        else {
            return Err(fail(
                "registry",
                format!("`{id}` was not fetched"),
                "",
                FAILED,
            ));
        };
        for (rel, bytes) in &node.files {
            out.push((format!("{prefix}{rel}"), bytes.clone()));
        }
        for (dep, dep_version) in &node.uses {
            let inner = format!("{prefix}parts/{dep}/");
            walk(&inner, dep, &dep_version.to_string(), forest, out)?;
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk("", id, version, forest, &mut out)?;
    if let Some(clash) = orbe_registry::case_clash(out.iter().map(|(rel, _)| rel.as_str())) {
        return Err(fail(
            "registry",
            format!(
                "`{id}` would lay out {}. nothing was written",
                clash.describe(&format!("parts/{id}/"))
            ),
            "",
            FAILED,
        ));
    }
    Ok(out)
}

struct BlockFile {
    path: String,
    wrote: bool,
}

struct BlockWrite {
    error: Fail,
    written: Vec<String>,
}

fn write_block_files(
    root: &Path,
    files: &[(String, Bytes)],
    kept: &BTreeSet<String>,
) -> Result<Vec<BlockFile>, BlockWrite> {
    let mut out = Vec::new();
    let mut written = Vec::new();
    let mut ordered: Vec<&(String, Bytes)> = files.iter().collect();
    // A program comes after its sketch and is dated as a build's, or it would read as a copy.
    ordered.sort_by_key(|(rel, _)| (rel != "scene.jsonc", rel.starts_with("build/")));
    for (rel, bytes) in ordered {
        let wrote = !kept.contains(rel);
        if wrote {
            if let Err(error) = write_new(&join_rel(root, rel), bytes) {
                return Err(BlockWrite { error, written });
            }
            let own = sources::Stamp::of(&join_rel(root, rel));
            if let Some(own) = own.filter(|_| rel.starts_with("build/")) {
                let file = OpenOptions::new().write(true).open(join_rel(root, rel));
                let _ = file.map(|file| file.set_modified(own.written + sources::BUILD));
            }
            written.push(rel.clone());
        }
        out.push(BlockFile {
            path: rel.clone(),
            wrote,
        });
    }
    Ok(out)
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), Fail> {
    if let Some(parent) = path.parent() {
        mkdir(parent)?;
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(fail(
                "symlink",
                format!(
                    "{} is a link, and orbe add does not write through a link. nothing was written",
                    path.display()
                ),
                "",
                FAILED,
            ));
        }
        Ok(_) => {
            return Err(fail(
                "io_error",
                format!("{} is already there", path.display()),
                "",
                IO,
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(io_at(path, error)),
    }
    let tmp = temp_beside(path);
    let result = (|| -> Result<(), Fail> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|error| io_at(path, error))?;
        file.write_all(bytes).map_err(|error| io_at(path, error))?;
        drop(file);
        fs::rename(&tmp, path).map_err(|error| io_at(path, error))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn temp_beside(path: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = format!(
        ".add-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(name),
        _ => PathBuf::from(name),
    }
}

fn mkdir(path: &Path) -> Result<(), Fail> {
    let mut cur = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {
                if cur.as_os_str().is_empty() {
                    cur.push(".");
                }
                continue;
            }
            Component::RootDir | Component::Prefix(_) => {
                cur.push(component);
                continue;
            }
            Component::ParentDir => {
                return Err(fail(
                    "io_error",
                    format!("{} leaves the project", path.display()),
                    "",
                    IO,
                ));
            }
            Component::Normal(segment) => cur.push(segment),
        }
        match fs::symlink_metadata(&cur) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(fail(
                    "symlink",
                    format!(
                        "{} is a link, and orbe add does not write through a link. nothing was written",
                        cur.display()
                    ),
                    "",
                    FAILED,
                ));
            }
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(fail(
                    "io_error",
                    format!("{} is not a folder", cur.display()),
                    "",
                    IO,
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&cur).map_err(|error| io_at(&cur, error))?;
            }
            Err(error) => return Err(io_at(&cur, error)),
        }
    }
    Ok(())
}

/// Removes what an `orbe add` that stopped part way left in `parts/`. A `parts` that is a link
/// is refused before anything is read or removed, since the folder it leads to may be outside
/// the project. `orbe add` writes nothing through a link anyway.
fn clear_staging(root: &Path) -> Result<(), Fail> {
    let parts = root.join("parts");
    match fs::symlink_metadata(&parts) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(fail(
                "symlink",
                format!(
                    "{} is a link, and orbe add does not write through a link. nothing was written",
                    parts.display()
                ),
                "",
                FAILED,
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_at(&parts, error)),
    }
    let entries = match fs::read_dir(&parts) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_at(&parts, error)),
    };
    for entry in entries {
        let entry = entry.map_err(|error| io_at(&parts, error))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with(".add-") {
            remove_path(&entry.path())?;
        }
    }
    Ok(())
}

fn remove_path(path: &Path) -> Result<(), Fail> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_at(path, error)),
    };
    let result = if meta.file_type().is_symlink() || meta.is_file() {
        fs::remove_file(path)
    } else {
        fs::remove_dir_all(path)
    };
    result.map_err(|error| io_at(path, error))
}

fn join_rel(root: &Path, rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for segment in rel.split('/') {
        path.push(segment);
    }
    path
}

fn folder_list(ids: &[String]) -> String {
    let names: Vec<String> = ids.iter().map(|id| format!("parts/{id}")).collect();
    if names.is_empty() {
        "the part folders".into()
    } else {
        name_list(&names)
    }
}

fn name_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        many => {
            let (last, rest) = many.split_last().expect("at least three");
            format!("{} and {last}", rest.join(", "))
        }
    }
}

fn command(dir: Option<&Path>, ids: &[String]) -> String {
    let mut text = match dir {
        Some(dir) if !dir.as_os_str().is_empty() => {
            let mut shown = dir.display().to_string();
            if shown.starts_with('-') {
                shown = format!("./{shown}");
            }
            format!("orbe add -C {}", shell_word(&shown))
        }
        _ => "orbe add".into(),
    };
    for id in ids {
        text.push(' ');
        text.push_str(&shell_word(id));
    }
    text
}

fn shown(dir: Option<&Path>, rel: &str) -> String {
    let path = match dir {
        Some(dir) if !dir.as_os_str().is_empty() => {
            let base = if dir.display().to_string().starts_with('-') {
                Path::new(".").join(dir)
            } else {
                dir.to_path_buf()
            };
            base.join(rel)
        }
        _ => PathBuf::from(rel),
    };
    shell_word(&path.display().to_string())
}

fn next_command(dir: Option<&Path>) -> String {
    let scene = shown(dir, "scene.jsonc");
    let tests = match dir {
        Some(dir) if !dir.as_os_str().is_empty() => {
            let mut shown = dir.display().to_string();
            if shown.starts_with('-') {
                shown = format!("./{shown}");
            }
            format!(" {}", shell_word(&shown))
        }
        _ => String::new(),
    };
    format!("run `orbe check {scene}` and `orbe test{tests}`")
}

/// `lines` as text, with each that says one of `notices` as a warning.
fn ended(lines: Vec<String>, notices: &[Notice]) -> Text {
    let said: Vec<String> = notices.iter().map(Notice::line).collect();
    let mut text = Text::default();
    for line in lines {
        if said.contains(&line) {
            text.push(&Text::finding(Rank::Problem, line.as_str(), line.as_str()));
        } else {
            text.push_str(&line);
        }
        text.push_str("\n");
    }
    text
}

fn io_at(path: &Path, error: io::Error) -> Fail {
    fail("io_error", format!("{}: {error}", path.display()), "", IO)
}

fn fail(code: &'static str, message: String, hint: impl Into<String>, exit: u8) -> Fail {
    Fail {
        code,
        message,
        hint: hint.into(),
        exit,
    }
}

fn registry(url: &str, detail: &str, hint: &str) -> Fail {
    fail("registry", format!("{url} {detail}"), hint, FAILED)
}

/// `url` would take this command past [`BUDGET`]: `what` is what it is, such as "is a file
/// that".
fn over_budget(url: &str, what: &str) -> Fail {
    registry(
        url,
        &format!(
            "{what} would take this command past {} MiB, and one command reads at most that from a registry",
            BUDGET / 1024 / 1024
        ),
        "",
    )
}

impl Client {
    fn new() -> Client {
        Client {
            index_url: String::new(),
            files: BTreeMap::new(),
            fetched: 0,
            laid_out: Size::default(),
            pages: BTreeMap::new(),
            failed: BTreeMap::new(),
            seconds: FETCH_SECONDS,
        }
    }

    fn index(&mut self) -> Result<Index, Fail> {
        let url = index_url();
        let got = self.fetch(&url, MAX_BYTES)?;
        self.index_url.clone_from(&got.url);
        let url = got.url;
        let index = orbe_registry::read_index(&got.bytes).map_err(|detail| {
            // A cut-off download does not parse. Text the registry wrote is not the network's.
            let hint = if detail.starts_with("is not ") {
                NETWORK
            } else {
                ""
            };
            registry(&url, &detail, hint)
        })?;
        // Checked once here, so no lookup checks it again.
        orbe_registry::validate_index(&index).map_err(|detail| registry(&url, &detail, ""))?;
        Ok(index)
    }

    fn record(&mut self, row: &Row) -> Result<(String, Item), Fail> {
        let url = resolve(&self.index_url, &row.url)?;
        let bytes = self.checked(&url, &row.sha256, row.bytes, "its index row")?;
        let item =
            orbe_registry::read_item(&bytes).map_err(|detail| registry(&url, &detail, ""))?;
        if item.kind() != row.kind {
            return Err(registry(
                &url,
                &format!(
                    "is a {}, and its index row says a {}",
                    item.kind(),
                    row.kind
                ),
                "",
            ));
        }
        Ok((url, item))
    }

    /// The files of a record that `wanted` takes, by path. A blob listed at many paths is held
    /// once. The record's sizes and files, path by path, count toward [`budget`] before anything
    /// is fetched. The record gives each file's hash, and the folder's is checked on a whole one.
    fn folder(
        &mut self,
        record_url: &str,
        head: &orbe_registry::Head,
        wanted: impl Fn(&str) -> bool,
    ) -> Result<BTreeMap<String, Bytes>, Fail> {
        check_files(record_url, &head.files)?;
        let listed = Size::of_folder(
            head.files
                .iter()
                .map(|file| (file.path.as_str(), file.bytes)),
        );
        self.laid_out = self.laid_out.plus(listed);
        if let Some(problem) = self
            .laid_out
            .problem("would bring this command's folders to")
        {
            return Err(registry(
                record_url,
                &format!("lists files that {problem}"),
                "",
            ));
        }
        self.prefetch(&file_blobs(record_url, &head.files, &wanted));
        let mut files = BTreeMap::new();
        for file in head.files.iter().filter(|file| wanted(&file.path)) {
            let url = resolve(record_url, &file.url)?;
            let bytes = self.checked(&url, &file.sha256, file.bytes, "its record")?;
            clean_text(&url, &file.path, &bytes)?;
            files.insert(file.path.clone(), bytes);
        }
        // `check_files` ran the rest of `validate_record` on these files.
        let have = orbe_scene::hash_files(
            files
                .iter()
                .map(|(path, bytes)| (path.as_str(), &bytes[..])),
        );
        if files.len() == head.files.len() && have != head.hash {
            return Err(registry(
                record_url,
                &format!("folder hash is {have}, and the record says {}", head.hash),
                MISMATCH,
            ));
        }
        Ok(files)
    }

    fn plug(&mut self, catalog: &Catalog, id: &str) -> Result<Option<PlugPart>, Fail> {
        let rows = &catalog.best;
        let Some(row) = rows.get(id).copied() else {
            return Ok(None);
        };
        if row.kind != Kind::Part {
            return Ok(None);
        }
        let (url, item) = self.record(row)?;
        let Item::Part(part) = item else {
            return Ok(None);
        };
        let Some(part_file) = part
            .head
            .files
            .iter()
            .find(|file| file.path == "part.jsonc")
        else {
            return Err(registry(&url, "has no part.jsonc", ""));
        };
        check_files(&url, &part.head.files)?;
        let part_url = resolve(&url, &part_file.url)?;
        let part_bytes =
            self.checked(&part_url, &part_file.sha256, part_file.bytes, "its record")?;
        clean_text(&part_url, &part_file.path, &part_bytes)?;
        let value =
            jsonc_value(&part_bytes).ok_or_else(|| registry(&part_url, "is not JSON", ""))?;
        let anchors_name = format!("{id}.anchors.json");
        let anchors = if let Some(file) = part
            .head
            .files
            .iter()
            .find(|file| file.path == anchors_name)
        {
            let anchors_url = resolve(&url, &file.url)?;
            let bytes = self.checked(&anchors_url, &file.sha256, file.bytes, "its record")?;
            clean_text(&anchors_url, &file.path, &bytes)?;
            jsonc_value(&bytes)
                .and_then(|value| value.get("anchors").and_then(Value::as_array).cloned())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Ok(Some(PlugPart { value, anchors }))
    }

    /// Fetches together the `blobs` this command does not already hold. A cached blob is used
    /// when its bytes hash to `sha` and its length is `size`. Records and files share that
    /// cache. A failure is kept, and the walk reports the first one in its own order.
    fn prefetch(&mut self, blobs: &[Blob]) {
        let mut pending = Vec::new();
        let mut shas = Vec::new();
        let mut seen_url = BTreeSet::new();
        let mut seen_sha = BTreeSet::new();
        let mut planned = self.fetched;
        for blob in blobs {
            if blob.size > MAX_BYTES {
                continue;
            }
            if self.cached_file(&blob.sha, blob.size).is_some() {
                continue;
            }
            if self.pages.contains_key(&blob.url) || self.failed.contains_key(&blob.url) {
                continue;
            }
            // A blob past the budget is left for the walk, which says so.
            if planned.saturating_add(blob.size) > BUDGET {
                continue;
            }
            if !seen_sha.insert(blob.sha.clone()) || !seen_url.insert(blob.url.clone()) {
                continue;
            }
            planned = planned.saturating_add(blob.size);
            pending.push((blob.url.clone(), blob.size));
            shas.push(blob.sha.clone());
        }
        let results = fetch_many(&pending, FETCH_SECONDS);
        for (index, result) in results.into_iter().enumerate() {
            let (url, size) = &pending[index];
            let sha = &shas[index];
            match result {
                Ok(got) if got.bytes.len() as u64 == *size && sha256(&got.bytes) == *sha => {
                    self.keep_file(sha, got.bytes);
                }
                // Left for the walk, which asks for it alone.
                Ok(_) => NO_SHARING.store(true, Ordering::Relaxed),
                Err(fail) => {
                    self.failed.insert(url.clone(), fail);
                }
            }
        }
    }

    /// The files of `rows`, and the records of the parts they depend on.
    fn prefetch_level(&mut self, catalog: &Catalog, rows: &[&Row]) {
        self.prefetch_below(
            rows,
            |_, _| true,
            |dep| catalog.at(&dep.id, dep.version).ok(),
        );
    }

    /// Fetches together the files of `rows` that `wanted` takes, and the record of each row
    /// `child` names for a part they depend on, and returns those rows. A row whose bytes are
    /// not already checked is skipped. The walk reports that row.
    fn prefetch_below<'a>(
        &mut self,
        rows: &[&Row],
        wanted: impl Fn(&Row, &str) -> bool,
        mut child: impl FnMut(&orbe_registry::Dependency) -> Option<&'a Row>,
    ) -> Vec<&'a Row> {
        let mut blobs = Vec::new();
        let mut children = Vec::new();
        for row in rows {
            let Some((record_url, item)) = self.item_from_cache(row) else {
                continue;
            };
            // Steps 5 and 6 run before any file of this record is fetched. A bad
            // path or url is left for the walk, which reports it.
            if check_files(&record_url, &item.head().files).is_ok() {
                let keep = |path: &str| wanted(row, path);
                blobs.extend(file_blobs(&record_url, &item.head().files, keep));
            }
            for dep in &item.head().registry_dependencies {
                if dep.registry.is_some() {
                    continue;
                }
                let Some(child) = child(dep) else {
                    continue;
                };
                if let Some(blob) = self.blob_for_row(child) {
                    blobs.push(blob);
                    children.push(child);
                }
            }
        }
        self.prefetch(&blobs);
        children
    }

    /// Fetches what [`part_folders`] reads of `id` a level of parts at a time, so its walk
    /// finds each in hand. It goes no further down, or wider, than that walk does.
    fn prefetch_folders(&mut self, catalog: &Catalog, id: &str) {
        let best = |name: &str| {
            let row = catalog.best.get(name).copied();
            row.filter(|row| row.kind == Kind::Part)
        };
        let mut level: Vec<&Row> = best(id).into_iter().collect();
        let mut seen = BTreeSet::from([id.to_string()]);
        self.prefetch(&self.row_blobs(&level));
        for _ in 0..=orbe_scene::DEEPEST {
            if level.is_empty() {
                break;
            }
            level = self.prefetch_below(
                &level,
                |row, path| path != model_file(&row.name),
                |dep| {
                    let new = seen.len() <= orbe_scene::MOST_INSIDE && seen.insert(dep.id.clone());
                    best(&dep.id).filter(|_| new)
                },
            );
        }
    }

    fn row_blobs(&self, rows: &[&Row]) -> Vec<Blob> {
        rows.iter()
            .filter_map(|row| self.blob_for_row(row))
            .collect()
    }

    fn blob_for_row(&self, row: &Row) -> Option<Blob> {
        Some(Blob {
            url: resolve(&self.index_url, &row.url).ok()?,
            sha: row.sha256.clone(),
            size: row.bytes,
        })
    }

    /// The record, when this command already holds bytes that match the row.
    fn item_from_cache(&mut self, row: &Row) -> Option<(String, Item)> {
        let url = resolve(&self.index_url, &row.url).ok()?;
        let bytes = self.cached_file(&row.sha256, row.bytes)?;
        let item = orbe_registry::read_item(&bytes).ok()?;
        if item.kind() != row.kind {
            return None;
        }
        let head = item.head();
        if head.name != row.name || head.version != row.version {
            return None;
        }
        Some((url, item))
    }

    fn store_page(&mut self, requested: &str, got: &Got) {
        self.pages.insert(got.url.clone(), got.clone());
        if got.url != requested {
            self.pages.insert(requested.to_string(), got.clone());
        }
    }

    /// [`Client::checked`] for a file the command can do without, given up on after
    /// [`EXTRA_SECONDS`].
    fn checked_soon(&mut self, url: &str, sha: &str, size: u64, says: &str) -> Result<Bytes, Fail> {
        self.seconds = EXTRA_SECONDS;
        let got = self.checked(url, sha, size, says);
        self.seconds = FETCH_SECONDS;
        got
    }

    fn checked(&mut self, url: &str, sha: &str, size: u64, says: &str) -> Result<Bytes, Fail> {
        if size > MAX_BYTES {
            return Err(registry(
                url,
                &format!("is {size} bytes, which is more than orbe reads"),
                MISMATCH,
            ));
        }
        if let Some(bytes) = self.cached_file(sha, size) {
            return Ok(bytes);
        }
        if self.fetched.saturating_add(size) > BUDGET {
            return Err(over_budget(url, "is a file that"));
        }
        let got = self.fetch(url, size)?;
        if got.bytes.len() as u64 != size {
            return Err(registry(
                &got.url,
                &format!("is {} bytes, and {says} {}", got.bytes.len(), size),
                MISMATCH,
            ));
        }
        let have = sha256(&got.bytes);
        if have != sha {
            return Err(registry(
                &got.url,
                &format!("SHA-256 is {have}, and {says} {sha}"),
                MISMATCH,
            ));
        }
        // The bytes now live in `files`, by their hash, so the page does not hold a second copy.
        self.pages.remove(url);
        self.pages.remove(&got.url);
        Ok(self.keep_file(sha, got.bytes))
    }

    /// A record or file this command already holds, or a cached copy whose bytes hash to `sha`.
    /// A copy read from the cache counts toward [`BUDGET`], as a fetched one does.
    fn cached_file(&mut self, sha: &str, size: u64) -> Option<Bytes> {
        if let Some(bytes) = self.files.get(sha) {
            if bytes.len() as u64 == size {
                return Some(bytes.clone());
            }
            return None;
        }
        if self.fetched.saturating_add(size) > BUDGET {
            return None;
        }
        let bytes = read_cache(sha, size)?;
        if sha256(&bytes) != sha || bytes.len() as u64 != size {
            return None;
        }
        Some(self.hold(sha, bytes))
    }

    fn keep_file(&mut self, sha: &str, bytes: Vec<u8>) -> Bytes {
        write_cache(sha, &bytes);
        self.hold(sha, bytes)
    }

    fn hold(&mut self, sha: &str, bytes: Vec<u8>) -> Bytes {
        let bytes: Bytes = bytes.into();
        self.fetched = self.fetched.saturating_add(bytes.len() as u64);
        self.files.insert(sha.to_string(), bytes.clone());
        bytes
    }

    fn fetch(&mut self, url: &str, size: u64) -> Result<Got, Fail> {
        if let Some(got) = self.pages.get(url) {
            return Ok(got.clone());
        }
        if let Some(fail) = self.failed.get(url) {
            return Err(fail.clone());
        }
        let mut got = fetch_many(&[(url.to_string(), size)], self.seconds);
        match got.pop().expect("a result for the request") {
            Ok(got) => {
                self.store_page(url, &got);
                Ok(got)
            }
            Err(fail) => {
                self.failed.insert(url.to_string(), fail.clone());
                Err(fail)
            }
        }
    }
}

struct Blob {
    url: String,
    sha: String,
    size: u64,
}

/// Step 6 of "Verify what you fetch": a text file holds no control character, so nothing
/// orbe prints from it, or a project shows, drives a terminal.
fn clean_text(url: &str, path: &str, bytes: &[u8]) -> Result<(), Fail> {
    match orbe_registry::text_problem(path, bytes) {
        Some(problem) => Err(registry(url, &format!("is `{path}`, which {problem}"), "")),
        None => Ok(()),
    }
}

/// Steps 5 and 6 of "Verify what you fetch". Nothing is fetched here.
fn check_files(record_url: &str, files: &[orbe_registry::File]) -> Result<(), Fail> {
    orbe_registry::validate_record(files, None, "")
        .map_err(|detail| registry(record_url, &detail, ""))
}

fn file_blobs(
    record_url: &str,
    files: &[orbe_registry::File],
    keep: impl Fn(&str) -> bool,
) -> Vec<Blob> {
    let mut blobs = Vec::new();
    for file in files {
        if !keep(&file.path) {
            continue;
        }
        let Ok(url) = resolve(record_url, &file.url) else {
            continue;
        };
        blobs.push(Blob {
            url,
            sha: file.sha256.clone(),
            size: file.bytes,
        });
    }
    blobs
}

/// How many seconds one fetch may take.
const FETCH_SECONDS: u32 = 60;

/// How many seconds the fetch of a file the command can do without may take.
const EXTRA_SECONDS: u32 = 10;

/// One `https` URL to fetch.
struct Ask<'a> {
    /// Where its result goes.
    index: usize,
    /// The URL a failure names.
    url: &'a str,
    /// The URL curl is given.
    request: String,
    /// The most bytes it may be.
    size: u64,
}

/// Fetches `requests`, URLs each with the most bytes it may be, and gives their results in
/// the same order.
fn fetch_many(requests: &[(String, u64)], seconds: u32) -> Vec<Result<Got, Fail>> {
    let mut results: Vec<Option<Result<Got, Fail>>> = requests.iter().map(|_| None).collect();
    let mut asks = Vec::new();
    for (index, (url, size)) in requests.iter().enumerate() {
        if url.starts_with("https://") {
            // A record URL contains `@`. Asking for `%40` skips the redirect a host inserts
            // before it serves the same file.
            let request = url.replace('@', "%40");
            asks.push(Ask {
                index,
                url,
                request,
                size: *size,
            });
        } else if url.starts_with("file:") {
            results[index] = Some(fetch_file(url, *size));
        } else {
            results[index] = Some(Err(registry(url, "is not an https URL", "")));
        }
    }
    for hop in 0..=REDIRECTS {
        // curl sends every `--header` on to each host a redirect names. So a request that
        // carries the count's headers follows no redirect itself, and orbe follows it one step
        // at a time. A step that leaves the official registry carries none of them.
        let mut groups: BTreeMap<Vec<String>, Vec<Ask>> = BTreeMap::new();
        for ask in asks.drain(..) {
            groups
                .entry(count::headers(&ask.request))
                .or_default()
                .push(ask);
        }
        for (facts, group) in groups {
            let follow = facts.is_empty().then_some(REDIRECTS - hop);
            for (ask, reply) in side_by_side(group, &facts, follow, seconds) {
                match reply {
                    Ok(Reply::Got(got)) => results[ask.index] = Some(Ok(got)),
                    Ok(Reply::Moved(request)) => asks.push(Ask { request, ..ask }),
                    Err(fail) => results[ask.index] = Some(Err(fail)),
                }
            }
        }
    }
    for ask in asks {
        results[ask.index] = Some(Err(too_many_redirects(ask.url)));
    }
    results
        .into_iter()
        .map(|result| result.expect("each request has a result"))
        .collect()
}

/// Shares `asks` between at most [`FETCH_LIMIT`] curl runs, about as much to each, and runs
/// them together.
fn side_by_side<'a>(
    mut asks: Vec<Ask<'a>>,
    facts: &[String],
    follow: Option<usize>,
    seconds: u32,
) -> Vec<(Ask<'a>, Result<Reply, Fail>)> {
    let width = asks.len().min(FETCH_LIMIT);
    let mut lanes: Vec<(u64, Vec<Ask>)> = (0..width).map(|_| (0, Vec::new())).collect();
    asks.sort_by_key(|ask| Reverse(ask.size));
    for ask in asks {
        let lane = lanes.iter_mut().min_by_key(|(load, _)| *load);
        let lane = lane.expect("a lane for each of the first asks");
        lane.0 = lane.0.saturating_add(ask.size.saturating_add(A_REQUEST));
        lane.1.push(ask);
    }
    thread::scope(|scope| {
        let runs: Vec<_> = lanes
            .into_iter()
            .map(|(_, lane)| {
                scope.spawn(move || {
                    let mut replies = Vec::with_capacity(lane.len());
                    let mut beside = width;
                    let mut alone = NO_SHARING.load(Ordering::Relaxed);
                    // Whether the last run left its next URL to be asked for again.
                    let mut again = false;
                    while replies.len() < lane.len() {
                        let at = replies.len();
                        if NO_ANSWER.load(Ordering::Relaxed) {
                            replies.push(Err(unreached(&lane[at])));
                            continue;
                        }
                        let to = if alone { at + 1 } else { lane.len() };
                        let asked = again;
                        again = curl(&lane[at..to], facts, follow, seconds, beside, &mut replies);
                        // It came over a connection of its own, so the kept one was at fault.
                        if asked && matches!(replies.get(at), Some(Ok(_))) {
                            NO_SHARING.store(true, Ordering::Relaxed);
                        }
                        alone |= again;
                        beside = 1;
                    }
                    lane.into_iter().zip(replies).collect::<Vec<_>>()
                })
            })
            .collect();
        runs.into_iter()
            .flat_map(|run| run.join().expect("a fetch does not panic"))
            .collect()
    })
}

fn fetch_file(url: &str, size: u64) -> Result<Got, Fail> {
    let path = file_path(url)?;
    if let Some(link) = link_below_index(&path) {
        return Err(registry(
            url,
            &format!(
                "is reached through the link {}, and orbe follows no link in a registry",
                link.display()
            ),
            "",
        ));
    }
    let meta =
        fs::symlink_metadata(&path).map_err(|_| registry(url, "could not be reached", NETWORK))?;
    if !meta.is_file() {
        return Err(registry(url, "is not a file", ""));
    }
    let too_large = |bytes: u64| {
        registry(
            url,
            &format!("is {bytes} bytes, and the fetch allows {size}"),
            MISMATCH,
        )
    };
    if meta.len() > size {
        return Err(too_large(meta.len()));
    }
    let bytes = orbe_scene::read_file(&path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => registry(url, "could not be reached", NETWORK),
        _ => registry(url, &format!("could not be read: {error}"), ""),
    })?;
    if bytes.len() as u64 > size {
        return Err(too_large(bytes.len() as u64));
    }
    Ok(Got {
        url: url.to_string(),
        bytes,
    })
}

/// The first link in `path` below the folder of the registry's index, a `file://` URL. A
/// registry on disk serves every file from that folder, and none through a link.
fn link_below_index(path: &Path) -> Option<PathBuf> {
    let index = file_path(&index_url()).ok()?;
    let rel = path.parent()?.strip_prefix(index.parent()?).ok()?;
    let mut at = index.parent()?.to_path_buf();
    for name in rel.components() {
        at.push(name);
        if fs::symlink_metadata(&at).ok()?.file_type().is_symlink() {
            return Some(at);
        }
    }
    None
}

enum Reply {
    Got(Got),
    /// A redirect to this URL, which curl did not follow.
    Moved(String),
}

fn unreached(ask: &Ask) -> Fail {
    registry(ask.url, "could not be reached", NETWORK)
}

/// One curl run for `asks`, one after another over the connection it keeps, adding a reply for
/// each to `replies`. With `follow`, curl follows up to that many redirects. Without it, a
/// redirect comes back as [`Reply::Moved`].
///
/// The bodies come on stdout, each followed by what curl says of that transfer between two
/// marks. So each is held to its size as it arrives, and none is written to disk. The run ends
/// at the first URL that fails, and curl's exit and stderr say why, as for a run of one URL:
/// `%{exitcode}` would say it for each transfer, and a curl before 7.75 has none.
///
/// A failure after the first URL may be the kept connection's and not the URL's, and a run of
/// several URLs waits only [`QUIET_SECONDS`] for a byte. In either case the URL gets no reply
/// here, and `true` says to ask for it again, alone.
fn curl(
    asks: &[Ask],
    headers: &[String],
    follow: Option<usize>,
    seconds: u32,
    beside: usize,
    replies: &mut Vec<Result<Reply, Fail>>,
) -> bool {
    // Never sent, so no response can hold it.
    let mark = format!("\u{1e}{:016x}", RandomState::new().build_hasher().finish());
    let write_out =
        format!("{mark}%{{response_code}}\n%{{url_effective}}\n%{{redirect_url}}{mark}");
    let agent = format!("orbe/{}", env!("CARGO_PKG_VERSION"));
    // A test server holds the first request of a connection until as many connections as this
    // have one. A release build sends no header a catalog host has no use for.
    let header = format!("X-Orbe-Parallel: {beside}");
    let name_wave = cfg!(debug_assertions) && beside > 1;
    let most = seconds.to_string();
    let mut command = Command::new("curl");
    command.args([
        "-q",
        "--silent",
        "--show-error",
        "--fail",
        // Stops at the first URL that fails, and so at the first write once orbe is gone.
        "--fail-early",
        // Asks for gzip or another encoding curl reads, and hands back the bytes decoded, so
        // a size bounds what orbe reads.
        "--compressed",
        // A URL names one file, whatever brackets or braces it holds.
        "--globoff",
        "--proto",
        "=https",
        "--connect-timeout",
        "10",
        "--max-time",
        &most,
        "--user-agent",
        &agent,
        "--write-out",
        &write_out,
    ]);
    if let Some(most) = follow {
        let most = most.to_string();
        command.args([
            "--location",
            "--proto-redir",
            "=https",
            "--max-redirs",
            &most,
        ]);
    }
    let shared = asks.len() > 1;
    if shared {
        let quiet = QUIET_SECONDS.to_string();
        command.args(["--speed-limit", "1", "--speed-time", &quiet]);
    }
    if name_wave {
        command.args(["--header", header.as_str()]);
    }
    for fact in headers {
        command.args(["--header", fact.as_str()]);
    }
    let mut child = match command
        .args(asks.iter().map(|ask| &ask.request))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            replies.extend(asks.iter().map(|ask| {
                Err(registry(
                    ask.url,
                    "could not be fetched, because curl is not on PATH",
                    "install curl; orbe reaches the catalog with it",
                ))
            }));
            return false;
        }
        // Such as more URLs than one command line holds here.
        Err(_) if shared => return true,
        Err(_) => {
            replies.push(Err(unreached(&asks[0])));
            return false;
        }
    };
    let mut stderr = child.stderr.take().expect("curl stderr is piped");
    let err_thread = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        buf
    });
    let mut held = Vec::new();
    let mut answers = Vec::new();
    let mut large = false;
    // Closed before the wait, so a curl with more to write stops.
    {
        let mut stdout = child.stdout.take().expect("curl stdout is piped");
        for ask in asks {
            match read_to(&mut stdout, &mut held, mark.as_bytes(), ask.size) {
                Upto::Mark(body) => {
                    match read_to(&mut stdout, &mut held, mark.as_bytes(), MAX_BYTES) {
                        Upto::Mark(told) => answers.push((body, told)),
                        _ => break,
                    }
                }
                Upto::Over => {
                    large = true;
                    let _ = child.kill();
                    break;
                }
                Upto::End => break,
            }
        }
    }
    let exit = child.wait().ok().and_then(|status| status.code());
    let err_bytes = err_thread.join().unwrap_or_default();
    // 28 is curl's exit for a transfer it stopped waiting for.
    let late = exit == Some(28);
    if late
        && !shared
        && seconds == FETCH_SECONDS
        && answers.iter().all(|(body, _)| body.is_empty())
    {
        NO_ANSWER.store(true, Ordering::Relaxed);
    }
    // curl went on from every transfer but the last, so those came whole. A run that failed
    // with nothing left unread failed at the last one curl spoke of.
    let failed = !large && held.is_empty() && exit.is_some_and(|code| code != 0);
    let whole = answers.len().saturating_sub(usize::from(failed));
    for (ask, (body, told)) in asks.iter().zip(answers).take(whole) {
        replies.push(Ok(reply(ask, body, &told, follow)));
    }
    let Some(ask) = asks.get(whole) else {
        return false;
    };
    if whole > 0 || shared && late {
        return true;
    }
    replies.push(Err(if large {
        let large = format!("is larger than {} bytes", ask.size);
        registry(ask.url, &large, MISMATCH)
    } else {
        curl_failed(ask.url, &String::from_utf8_lossy(&err_bytes))
    }));
    false
}

/// What `ask` came to, from its body and what curl wrote after it.
fn reply(ask: &Ask, body: Vec<u8>, told: &[u8], follow: Option<usize>) -> Reply {
    let told = String::from_utf8_lossy(told);
    let mut lines = told.splitn(3, '\n');
    let mut line = || lines.next().unwrap_or_default();
    let (code, effective, moved) = (line(), line(), line());
    if follow.is_none() && code.starts_with('3') && !moved.is_empty() {
        return Reply::Moved(moved.to_string());
    }
    let url = if effective.starts_with("https://") {
        effective
    } else {
        ask.url
    };
    Reply::Got(Got {
        url: url.to_string(),
        bytes: body,
    })
}

fn too_many_redirects(url: &str) -> Fail {
    registry(
        url,
        &format!("followed more than {REDIRECTS} redirects"),
        "",
    )
}

#[derive(Clone)]
struct Got {
    url: String,
    bytes: Vec<u8>,
}

/// What [`read_to`] comes to.
#[derive(Debug, PartialEq)]
enum Upto {
    /// The bytes before the mark.
    Mark(Vec<u8>),
    /// More bytes than were allowed before a mark.
    Over,
    /// The end, or a read that failed, before a mark.
    End,
}

/// The bytes of `reader` up to the next `mark`, at most `most` of them. `held` keeps what was
/// read past the mark, for the next call.
fn read_to(reader: &mut impl Read, held: &mut Vec<u8>, mark: &[u8], most: u64) -> Upto {
    let mut buf = [0u8; 8192];
    let mut from = 0;
    loop {
        let found = held[from..].windows(mark.len()).position(|at| at == mark);
        if let Some(at) = found.map(|at| from + at) {
            if at as u64 > most {
                return Upto::Over;
            }
            let after = held.split_off(at + mark.len());
            held.truncate(at);
            return Upto::Mark(std::mem::replace(held, after));
        }
        // A mark may have started in the bytes already searched.
        from = held.len().saturating_sub(mark.len() - 1);
        if held.len() as u64 >= most.saturating_add(mark.len() as u64) {
            return Upto::Over;
        }
        match reader.read(&mut buf) {
            Ok(0) => return Upto::End,
            Ok(read) => held.extend_from_slice(&buf[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Upto::End,
        }
    }
}

fn curl_failed(url: &str, stderr: &str) -> Fail {
    if let Some(code) = http_status(stderr) {
        let hint = match code {
            403 | 407 => BLOCKED,
            404 => MISSING,
            _ => "",
        };
        return registry(url, &format!("returned HTTP {code}"), hint);
    }
    if stderr.contains("redirects followed") {
        return too_many_redirects(url);
    }
    registry(url, "could not be reached", NETWORK)
}

fn http_status(stderr: &str) -> Option<u16> {
    let marker = "returned error: ";
    let rest = stderr.get(stderr.rfind(marker)? + marker.len()..)?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let code = digits.parse().ok()?;
    (100..600).contains(&code).then_some(code)
}

fn index_url() -> String {
    let template = std::env::var("ORBE_REGISTRY").unwrap_or_else(|_| TEMPLATE.to_string());
    template.replacen("{name}", "index", 1)
}

/// `rel`, a URL a registry document gives, resolved against `base`, the document's URL. A
/// registry names only URLs beside its own, so a `rel` with a scheme or a host is refused.
fn resolve(base: &str, rel: &str) -> Result<String, Fail> {
    if !is_beside(rel) {
        return Err(registry(
            base,
            &format!("names `{rel}`, and a registry's URLs are relative to its own"),
            "",
        ));
    }
    let (scheme, rest) = base
        .split_once("://")
        .ok_or_else(|| registry(base, "is not a URL", ""))?;
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index + 1..]),
        None => (rest, ""),
    };
    let origin = format!("{scheme}://{authority}");
    if rel.starts_with('/') {
        return Ok(format!("{origin}{rel}"));
    }
    let dir = match path.rfind('/') {
        Some(index) => &path[..index],
        None => "",
    };
    let mut parts: Vec<&str> = dir
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    for segment in rel.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    Ok(format!("{origin}/{}", parts.join("/")))
}

/// Whether `rel` is a URL that stays beside the one it is read against: no scheme, such as
/// `https:` or `file:`, no leading `/`, so no host or root, no backslash, which a browser reads
/// as `/`, and no `..` segment. Each segment is decoded once, as [`file_path`] decodes it, and
/// the decoded segment is checked, so a `%2e%2e` is a `..`, and a `%2f` or `%5c`, which would
/// make one segment two, is refused. A registry serves its records and files beside its index.
fn is_beside(rel: &str) -> bool {
    let first = rel.split(['/', '?', '#']).next().unwrap_or(rel);
    !first.contains(':')
        && !rel.starts_with('/')
        && !rel.contains('\\')
        && rel.split('/').all(|segment| {
            percent_decode(segment)
                .is_ok_and(|segment| segment != ".." && !segment.contains(['/', '\\']))
        })
}

fn file_path(url: &str) -> Result<PathBuf, Fail> {
    let Some(rest) = url.strip_prefix("file://") else {
        return Err(registry(url, "is not a file URL", ""));
    };
    let path = if let Some(stripped) = rest.strip_prefix("localhost") {
        stripped
    } else if rest.starts_with('/') {
        rest
    } else {
        return Err(registry(url, "is not a file URL", ""));
    };
    let decoded =
        percent_decode(path).map_err(|_| registry(url, "has a bad percent-encoding", ""))?;
    Ok(PathBuf::from(decoded))
}

fn percent_decode(text: &str) -> Result<String, ()> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 3 <= bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).map_err(|_| ())?;
            out.push(u8::from_str_radix(hex, 16).map_err(|_| ())?);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(out).map_err(|_| ())
}

/// The value orbe's own reader reads from `bytes`, the reader `clean_text` checked them with.
fn jsonc_value(bytes: &[u8]) -> Option<Value> {
    orbe_scene::read_value(std::str::from_utf8(bytes).ok()?).ok()
}

fn sha256(bytes: &[u8]) -> String {
    orbe_registry::sha256(bytes)
}

/// `$XDG_CACHE_HOME/orbe` when that is an absolute path. A relative path is ignored, as the
/// XDG spec says. Otherwise `~/Library/Caches/orbe` on macOS and `~/.cache/orbe` on Linux.
/// Records and files are stored by their SHA-256 under `files/`. A missing home, or a cache
/// that cannot be written, means the command fetches without a cache.
fn cache_dir() -> Option<PathBuf> {
    let nonempty = |key: &str| std::env::var_os(key).filter(|value| !value.is_empty());
    if let Some(dir) = nonempty("XDG_CACHE_HOME") {
        let path = PathBuf::from(dir);
        if path.is_absolute() {
            return Some(path.join("orbe"));
        }
    }
    let home = PathBuf::from(nonempty("HOME")?);
    if cfg!(target_os = "macos") {
        Some(home.join("Library").join("Caches").join("orbe"))
    } else {
        Some(home.join(".cache").join("orbe"))
    }
}

fn cache_path(sha: &str) -> Option<PathBuf> {
    if sha.len() != 64
        || !sha
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    Some(cache_dir()?.join("files").join(sha))
}

/// Cached bytes for `sha` when the file is a regular file of exactly `size` bytes.
/// A size above [`MAX_BYTES`] is a miss. The file is opened without following a symlink,
/// and nothing is read until the open handle is a regular file of that length.
fn read_cache(sha: &str, size: u64) -> Option<Vec<u8>> {
    if size > MAX_BYTES {
        return None;
    }
    let path = cache_path(sha)?;
    let file = open_cache(&path)?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() != size {
        return None;
    }
    let mut bytes = Vec::with_capacity(size as usize);
    io::Read::take(file, size).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 != size {
        return None;
    }
    Some(bytes)
}

/// Opens a cache path. On Unix the open does not follow a symlink, so a link planted at a
/// real hash's path is a miss rather than a read of whatever it points at.
#[cfg(unix)]
fn open_cache(path: &Path) -> Option<fs::File> {
    use rustix::fs::{Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::open(path, flags, Mode::empty()).ok()?;
    Some(fs::File::from(fd))
}

#[cfg(not(unix))]
fn open_cache(path: &Path) -> Option<fs::File> {
    fs::File::open(path).ok()
}

fn write_cache(sha: &str, bytes: &[u8]) {
    let Some(path) = cache_path(sha) else {
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let tmp = temp_beside(&path);
    let written = (|| -> io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(bytes)?;
        file.flush()?;
        drop(file);
        fs::rename(&tmp, &path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::{BLOCKED, MISSING, Upto, curl_failed, read_to, resolve};
    use std::io::Read;

    /// Hands out `bytes`, three at a time, so a mark arrives in pieces.
    struct Pieces<'a>(&'a [u8]);

    impl Read for Pieces<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let take = self.0.len().min(3).min(buf.len());
            buf[..take].copy_from_slice(&self.0[..take]);
            self.0 = &self.0[take..];
            Ok(take)
        }
    }

    #[test]
    fn a_body_is_held_to_its_size_as_it_arrives() {
        let mut out = Pieces(b"12345MARKsaidMARKrest");
        let mut held = Vec::new();
        let mut next = |most| read_to(&mut out, &mut held, b"MARK", most);
        assert_eq!(next(5), Upto::Mark(b"12345".to_vec()));
        assert_eq!(next(64), Upto::Mark(b"said".to_vec()));
        assert_eq!(next(64), Upto::End);
        let over = |bytes: &[u8]| read_to(&mut Pieces(bytes), &mut Vec::new(), b"MARK", 5);
        assert_eq!(over(b"123456MARK"), Upto::Over);
        // A body with no end is given up on a few bytes past its size.
        let mut endless = Pieces(&[b'x'; 1000]);
        let mut held = Vec::new();
        assert_eq!(read_to(&mut endless, &mut held, b"MARK", 5), Upto::Over);
        assert!(endless.0.len() > 980, "{} left unread", endless.0.len());
    }

    /// The note of each estimate in `value`, by the path to the value it marks.
    fn estimates(value: &serde_json::Value, path: &str, out: &mut Vec<(String, String)>) {
        match value {
            serde_json::Value::Object(map) => {
                if let Some(note) = map
                    .get("source")
                    .and_then(|source| source.get("estimate"))
                    .and_then(|estimate| estimate["note"].as_str())
                {
                    out.push((path.to_string(), note.to_string()));
                }
                for (key, inner) in map {
                    if key != "source" {
                        estimates(inner, &format!("{path}.{key}"), out);
                    }
                }
            }
            serde_json::Value::Array(list) => {
                for (index, inner) in list.iter().enumerate() {
                    estimates(inner, &format!("{path}.{index}"), out);
                }
            }
            _ => {}
        }
    }

    /// Every value a part file's `model` marks as an estimate reaches its card, and every
    /// estimate the card shows carries `est.` on the text card, with `--sources` or without,
    /// and `"estimate": true` in `--json`. An estimate outside `model` sits only where neither
    /// the card nor the site's part page shows a value, a joint's travel or a value of a part
    /// inside this one.
    #[test]
    fn every_estimate_in_every_part_is_marked_on_its_card() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../parts");
        let cards = orbe_scene::catalog_cards(&dir);
        assert!(cards.len() > 100, "{} cards", cards.len());
        let mut marked = 0;
        for card in &cards {
            let text = std::fs::read_to_string(dir.join(&card.name).join("part.jsonc")).unwrap();
            let file = jsonc_parser::parse_to_serde_value::<serde_json::Value>(
                &text,
                &jsonc_parser::ParseOptions::default(),
            )
            .unwrap();
            let mut in_file = Vec::new();
            estimates(&file, "", &mut in_file);
            let mut on_card = Vec::new();
            estimates(
                &serde_json::json!({
                    "values": card.values,
                    "ratings": card.ratings,
                    "holes": card.holes,
                }),
                "",
                &mut on_card,
            );
            // A model of identical bodies, such as a display's segments, shows their ratings
            // once.
            for (path, note) in &in_file {
                if path.starts_with(".model.")
                    || path.starts_with(".holes.")
                    || path == ".facts.bounce_time"
                {
                    assert!(
                        on_card.iter().any(|(_, shown)| shown == note),
                        "{}: {path} is an estimate the card does not show",
                        card.name
                    );
                } else {
                    assert!(
                        path.starts_with(".joints.") || path.starts_with(".parts."),
                        "{}: {path} is an estimate the card does not show",
                        card.name
                    );
                }
            }
            let facts = super::PartFacts {
                reads: None,
                values: Vec::new(),
                margin: Vec::new(),
                child_ratings: Vec::new(),
                child_notes: Vec::new(),
            };
            for more in [
                crate::part::More::default(),
                crate::part::More {
                    sources: true,
                    notes: false,
                },
            ] {
                let shown = crate::part::text(card, "", None, "", &[], &[], more);
                assert_eq!(
                    shown.matches(" est.").count(),
                    on_card.len(),
                    "{}: the text marks each of {on_card:?}\n{shown}",
                    card.name
                );
                let json = super::card_json(card, &facts, None, more).to_string();
                assert_eq!(
                    json.matches(r#""estimate":true"#).count(),
                    on_card.len(),
                    "{}: --json marks each of {on_card:?}\n{json}",
                    card.name
                );
            }
            let sourced = crate::part::text(
                card,
                "",
                None,
                "",
                &[],
                &[],
                crate::part::More {
                    sources: true,
                    notes: false,
                },
            );
            for (path, note) in &on_card {
                assert!(
                    sourced.contains(&format!("estimate: {note}")),
                    "{}: --sources gives no note for {path}\n{sourced}",
                    card.name
                );
            }
            marked += on_card.len();
        }
        assert!(marked > 100, "{marked} estimates");
    }

    #[test]
    fn an_http_error_hints_at_its_likely_cause() {
        for (code, hint) in [(403, BLOCKED), (407, BLOCKED), (404, MISSING), (503, "")] {
            let fail = curl_failed(
                "https://orbefab.com/orbe/r/index.json",
                &format!("curl: (22) The requested URL returned error: {code}\n"),
            );
            assert_eq!(fail.code, "registry");
            assert_eq!(
                fail.message,
                format!("https://orbefab.com/orbe/r/index.json returned HTTP {code}")
            );
            assert_eq!(fail.hint, hint, "{code}");
        }
    }

    #[test]
    fn a_file_url_resolves_against_the_record() {
        assert_eq!(
            resolve("http://h/r/led@1.json", "files/abc").unwrap(),
            "http://h/r/files/abc"
        );
    }

    #[test]
    fn a_record_url_resolves_against_the_index() {
        assert_eq!(
            resolve("http://h/r/index.json", "led@1.json").unwrap(),
            "http://h/r/led@1.json"
        );
    }

    #[test]
    fn a_url_with_a_scheme_or_a_host_is_refused() {
        for rel in [
            "https://other/x",
            "file:///etc/hosts?@1.0.0.json",
            "//other/x",
            "file:/etc/passwd",
            "FILE:/etc/passwd",
            "javascript:alert(1)",
            "data:,x",
            "/etc/passwd",
            "../x.json",
            "files/../../x",
            "files/%2e%2e/%2E%2E/x",
            "files\\..\\x",
            "files/..%2f..%2fetc%2fpasswd",
            "files/..%5c..%5cx",
            "files/a%2Fb",
        ] {
            let fail = resolve("http://h/r/index.json", rel).unwrap_err();
            assert_eq!(fail.code, "registry", "{rel}");
            assert!(fail.message.contains(rel), "{rel}: {}", fail.message);
        }
    }

    #[test]
    fn a_file_url_stays_in_its_directory() {
        assert_eq!(
            resolve("file:///tmp/reg/index.json", "led@1.json").unwrap(),
            "file:///tmp/reg/led@1.json"
        );
    }
}
