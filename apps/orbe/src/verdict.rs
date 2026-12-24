//! The build verdict `orbe test` ends with, one per scene its tests opened, and the test record
//! `orbe sheet` opens with. Each warning the tests saw is filed by its group: a problem, an
//! accepted or expected warning, one to check on the bench, or an orbe limit. The verdict
//! names what judged it, by version and content hash, so anyone can run it again.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use orbe_scene::{Files, Rank, Text};
use orbe_session::Diagnostic;
use orbe_session::test::Report;
use orbe_session::verdict::{self as judge, Accept, Kind, Seen};
use serde_json::{Value, json};

use crate::project_file;
use crate::sources::{self, Doubts, Image, ImageFile, Memory, Scan};
use crate::tested::{Ended, Started};

/// The shape of a test record. A record of another shape reads as none. Format 2 added `bench`
/// and `near`, which `orbe sheet` lists. Format 3 gives every fact of the lines as a field.
const FORMAT: u64 = 3;

/// One scene's verdict, as lines to print and the record to keep.
pub(crate) struct Verdict {
    pub(crate) lines: Vec<String>,
    pub(crate) record: Value,
}

/// What a verdict was judged on: the orbe version and the hashes of the scene, the part files
/// it read and the firmware, with the tests that ran.
#[derive(Clone, Debug, PartialEq)]
struct Judged {
    scene: String,
    parts: String,
    firmware: Option<String>,
    tests: Vec<(String, String)>,
    /// Each catalog part whose copy in `parts/` the scene read, by id.
    catalog_parts: BTreeSet<String>,
    /// Each part the scene read, with its values counted.
    parts_read: Vec<PartRead>,
    /// The hash of every file in the folders of the catalog parts the scene read, so a file
    /// added beside a `part.jsonc` makes the record stale, as it names the part edited.
    part_folders: String,
    /// All the scene's files give a run, as [`orbe_scene::Netlist::read_hash`] says.
    read: String,
    /// The hash of the scene's file, of `orbe.jsonc` and of the part files, each apart, so a
    /// page names what changed.
    apart: BTreeMap<&'static str, String>,
    /// Each file and part folder it was read from, for a page to watch.
    files: Vec<PathBuf>,
    /// The images the scene itself names. One a part names is not built from a sketch here.
    images: Vec<Image>,
}

/// One part the scene read, with the parts inside its folder.
#[derive(Clone, Debug, PartialEq)]
struct PartRead {
    /// Its folder, by its path from the scene's, such as `custom/load`.
    dir: String,
    /// Its id when it sits in the project's `parts/`, where `orbe add` puts a catalog part.
    in_parts: Option<String>,
    /// How many of their values give a source, and how many of those an estimate.
    values: usize,
    estimates: usize,
    /// Whether one of them has an engine `model`, whose values need a source. A module that only
    /// joins catalog parts has none.
    modelled: bool,
}

/// How many values the part file `text` gives with a source, how many of those rest on an
/// estimate, and whether it has an engine `model`.
fn sourced(text: &str) -> (usize, usize, bool) {
    fn count(value: &Value, found: &mut (usize, usize)) {
        match value {
            Value::Object(map) => {
                if let Some(source) = map.get("source") {
                    found.0 += 1;
                    found.1 += usize::from(orbe_scene::is_estimate(Some(source)));
                }
                map.values().for_each(|inner| count(inner, found));
            }
            Value::Array(list) => list.iter().for_each(|inner| count(inner, found)),
            _ => {}
        }
    }
    let mut found = (0, 0);
    let mut modelled = false;
    if let Ok(file) = jsonc_parser::parse_to_serde_value::<Value>(text, &Default::default()) {
        count(&file, &mut found);
        modelled = file.get("model").is_some();
    }
    (found.0, found.1, modelled)
}

/// `path` from `folder`, a scene's folder. The reader names a file outside it by its whole path.
pub(crate) fn from_folder(folder: &Path, path: &str) -> String {
    let whole = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if !Path::new(path).is_absolute() {
        return path.to_string();
    }
    let folder = whole(if folder.as_os_str().is_empty() {
        Path::new(".")
    } else {
        folder
    });
    let path = whole(Path::new(path));
    let shared = (folder.components().zip(path.components()))
        .take_while(|(a, b)| a == b)
        .count();
    let up = (folder.components().skip(shared)).map(|_| "..".to_string());
    let down = (path.components().skip(shared)).map(|c| c.as_os_str().to_string_lossy().into());
    up.chain(down).collect::<Vec<String>>().join("/")
}

/// The id of the part in `dir` when that is `parts/<id>` in the scene's folder or one above it.
fn id_in_parts(dir: &str) -> Option<&str> {
    dir.trim_start_matches("../")
        .strip_prefix("parts/")
        .filter(|id| !id.contains('/'))
}

/// Each part of `files`, a scene's part files by their paths from its folder. A part file inside
/// another part's folder counts with the outermost, as a module's own copies of what it uses do.
fn parts_read(files: &[(String, String)]) -> Vec<PartRead> {
    let dir = |path: &str| path.strip_suffix("/part.jsonc").map(str::to_string);
    let dirs: BTreeSet<String> = files.iter().filter_map(|(path, _)| dir(path)).collect();
    let mut parts: Vec<PartRead> = Vec::new();
    for (path, text) in files {
        let Some(own) = dir(path) else {
            continue;
        };
        let outer = (own.match_indices('/').map(|(end, _)| &own[..end]))
            .find(|up| dirs.contains(*up))
            .unwrap_or(&own);
        let (values, estimates, modelled) = sourced(text);
        match parts.iter_mut().find(|part| part.dir == outer) {
            Some(part) => {
                part.values += values;
                part.estimates += estimates;
                part.modelled |= modelled;
            }
            None => parts.push(PartRead {
                dir: outer.to_string(),
                in_parts: id_in_parts(outer).map(str::to_string),
                values,
                estimates,
                modelled,
            }),
        }
    }
    parts
}

/// A part a scene reads that is not from a catalog.
struct ProjectPart {
    /// `./soil`, by its path from the scene's folder, or `parts/soil` for one in `parts/` that
    /// `orbe.jsonc` does not record.
    path: String,
    values: usize,
    estimates: usize,
    modelled: bool,
}

impl ProjectPart {
    /// `./soil, 4 of its 9 values are estimates`.
    fn text(&self) -> String {
        let Self {
            path,
            values,
            estimates,
            modelled,
        } = self;
        match (values, estimates) {
            (0, _) if !modelled => format!("{path}, with no engine model of its own"),
            (0, _) => format!("{path}, no value in it gives a source"),
            (_, 0) => format!("{path}, none of its {values} values is an estimate"),
            (1, _) => format!("{path}, its one value is an estimate"),
            (_, 1) => format!("{path}, 1 of its {values} values is an estimate"),
            _ => format!("{path}, {estimates} of its {values} values are estimates"),
        }
    }
}

impl Judged {
    fn key(&self) -> String {
        let tests: Vec<String> = self
            .tests
            .iter()
            .map(|(file, hash)| format!("{file} {hash}"))
            .collect();
        let text = format!(
            "{}\n{}\n{}\n{}\n{}\n{}",
            crate::VERSION,
            self.scene,
            self.parts,
            self.part_folders,
            self.firmware.as_deref().unwrap_or("none"),
            tests.join("\n"),
        );
        orbe_scene::hash_files(std::iter::once(("key", text.as_bytes())))
    }

    fn line(&self, pinned: &[(String, String)]) -> String {
        let catalog = pinned_hash(pinned)
            .map(|hash| format!(", catalog {} {}", orbe_scene::REGISTRY, short(&hash)))
            .unwrap_or_default();
        format!(
            "orbe {}{catalog}, scene {}, parts {}, firmware {}",
            crate::VERSION,
            short(&self.scene),
            short(&self.parts),
            self.firmware.as_deref().map_or("none", short),
        )
    }
}

/// The hash of the catalog parts a scene read, each `id version` as `orbe.jsonc` pins it, so
/// the verdict names the catalog records it judged. `None` when it pins none of them.
fn pinned_hash(pinned: &[(String, String)]) -> Option<String> {
    (!pinned.is_empty()).then(|| {
        orbe_scene::hash_files(
            pinned
                .iter()
                .map(|(id, version)| (id.as_str(), version.as_bytes())),
        )
    })
}

/// The first 8 hex digits of a `sha256:` hash.
fn short(hash: &str) -> &str {
    let hex = hash.strip_prefix("sha256:").unwrap_or(hash);
    &hex[..hex.len().min(8)]
}

/// The hashes of what `scene` reads now, and the tests in `tests`, each by its name in the
/// record and its path from here. `None` when it no longer reads.
fn judged(scene: &Path, tests: &[(String, PathBuf)]) -> Option<Judged> {
    let netlist = match orbe_scene::read_unbuilt(&Files::disk(), scene).ok()? {
        Ok(netlist) => netlist,
        Err(unbuilt) => unbuilt.netlist,
    };
    let (first, rest) = netlist.sources.split_first()?;
    let hash = |files: &[(String, String)]| {
        orbe_scene::hash_files(
            files
                .iter()
                .map(|(path, text)| (path.as_str(), text.as_bytes())),
        )
    };
    // Each file a file param reads, such as a sketch's image, and each blob, whose name is
    // its own SHA-256.
    let folder = scene.parent().unwrap_or(Path::new(""));
    let mut read_from: Vec<PathBuf> = Vec::new();
    let file_paths = orbe_scene::read_paths(&Files::disk(), scene).file_paths;
    let mut firmware: Vec<(String, Vec<u8>)> = (file_paths.iter())
        .map(|found| {
            let from = folder.join(&found.file);
            let path = from.parent().unwrap_or(folder).join(&found.path);
            let bytes = orbe_scene::read_file(&path).unwrap_or_default();
            read_from.push(path);
            (format!("{}:{}", found.site, found.path), bytes)
        })
        .collect();
    let images = sources::images(
        (file_paths.iter().zip(&read_from).zip(&firmware))
            .filter(|((found, _), _)| Path::new(&found.file).file_name() == scene.file_name())
            .map(|((found, path), (_, bytes))| ImageFile {
                site: &found.site,
                shown: &found.path,
                path,
                bytes,
            }),
    );
    firmware.extend(
        netlist
            .blobs
            .iter()
            .map(|(name, _)| (name.to_string(), name.to_string().into_bytes())),
    );
    let firmware = (!firmware.is_empty()).then(|| {
        orbe_scene::hash_files(
            firmware
                .iter()
                .map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
        )
    });
    let from_here: Vec<(String, String)> = (rest.iter())
        .map(|(path, text)| (from_folder(folder, path), text.clone()))
        .collect();
    read_from.extend(from_here.iter().map(|(path, _)| folder.join(path)));
    let parts_read = parts_read(&from_here);
    // A part's model sits beside its file, and the reader places legs by it.
    read_from.extend(parts_read.iter().map(|part| folder.join(&part.dir)));
    let mut catalog_parts = BTreeSet::new();
    let mut part_folders = Vec::new();
    for part in &parts_read {
        if let Some(id) = &part.in_parts {
            catalog_parts.insert(id.clone());
            let hash = project_file::part_hash(&folder.join(&part.dir)).unwrap_or_default();
            part_folders.push((id.clone(), hash));
        }
    }
    let tests = tests
        .iter()
        .map(|(name, file)| {
            let bytes = orbe_scene::read_file(file).unwrap_or_default();
            (
                name.clone(),
                orbe_scene::hash_files(std::iter::once(("test", bytes.as_slice()))),
            )
        })
        .collect();
    part_folders.sort();
    let part_folders = orbe_scene::hash_files(
        part_folders
            .iter()
            .map(|(id, hash)| (id.as_str(), hash.as_bytes())),
    );
    Some(Judged {
        scene: hash(std::slice::from_ref(first)),
        parts: hash(rest),
        firmware,
        tests,
        catalog_parts,
        parts_read,
        part_folders,
        read: netlist.read_hash(),
        apart: apart(&netlist.sources),
        files: read_from,
        images,
    })
}

/// The hash of the files in `sources` that go by each name a page gives them. A project's
/// `orbe.jsonc` comes before the scene's own file.
fn apart(sources: &[(String, String)]) -> BTreeMap<&'static str, String> {
    let mut files: BTreeMap<&'static str, Vec<(&str, &[u8])>> = BTreeMap::new();
    for (path, text) in sources {
        let name = match path.as_str() {
            project_file::NAME => project_file::NAME,
            _ if !files.contains_key(SCENE) => SCENE,
            _ => A_PART,
        };
        (files.entry(name).or_default()).push((path, text.as_bytes()));
    }
    (files.into_iter())
        .map(|(name, files)| (name, orbe_scene::hash_files(files.into_iter())))
        .collect()
}

/// What a page calls the scene's file, a file of a part and the tests when they changed.
const SCENE: &str = "the scene";
const A_PART: &str = "a part";
const TESTS: &str = "the tests";

/// The project above a scene, and what its `orbe.jsonc` says of the parts the scene read.
#[derive(Default)]
struct Project {
    root: PathBuf,
    /// Each part whose copy in `parts/` differs from the one published, with its version.
    edited: Vec<(String, String)>,
    /// Each part `orbe.jsonc` pins, with its version.
    pinned: Vec<(String, String)>,
}

/// The project above `scene`, with what it says of the parts in `used`. `None` outside one, and
/// an error when its `orbe.jsonc` does not read.
fn project(scene: &Path, used: &BTreeSet<String>) -> Result<Option<Project>, project_file::Unread> {
    let folder = scene
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // The folders above it are the real ones, as the scene's reader finds the project.
    let folder = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let Some(root) = project_file::root_above(&folder) else {
        return Ok(None);
    };
    let Some(file) = project_file::read(&root)? else {
        return Ok(None);
    };
    let pinned: Vec<(String, String)> = (file.parts.iter())
        .filter(|(id, _)| used.contains(id.as_str()))
        .map(|(id, entry)| (id.clone(), entry.version.clone()))
        .collect();
    let edited = (file.parts.iter())
        .filter(|(id, entry)| {
            used.contains(id.as_str())
                && project_file::part_hash(&root.join("parts").join(id))
                    .is_ok_and(|hash| hash != entry.hash)
        })
        .map(|(id, entry)| (id.clone(), entry.version.clone()))
        .collect();
    Ok(Some(Project {
        root,
        edited,
        pinned,
    }))
}

/// `file` by its path from the project folder `root`, so a record names it the same from any
/// folder. Outside a project, as given.
pub(crate) fn from_root(root: &Path, file: &Path) -> String {
    if root.as_os_str().is_empty() {
        return file.display().to_string();
    }
    let full = fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    full.strip_prefix(&root)
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| file.display().to_string())
}

/// Where the test record of `scene` lives, in the project's `.orbe/verdict/`, by the scene's
/// path from the project folder. Each `/` in it is written `%2F`, and each `%` as `%25`, so two
/// scenes never share a record.
fn record_path(root: &Path, scene: &Path) -> PathBuf {
    let full = fs::canonicalize(scene).unwrap_or_else(|_| scene.to_path_buf());
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let rel = full.strip_prefix(&root).unwrap_or(&full);
    let name = (rel.to_string_lossy())
        .replace('%', "%25")
        .replace(['/', '\\'], "%2F");
    root.join(".orbe")
        .join("verdict")
        .join(format!("{name}.json"))
}

/// Where a project keeps what it knows of the sources of `scene`, by the same name as the record.
fn memory_path(root: &Path, scene: &Path) -> PathBuf {
    let record = record_path(root, scene);
    let name = record.file_name().unwrap_or_default();
    root.join(".orbe").join("sketch").join(name)
}

/// What the project in `root` knows of the sources of `scene`.
pub(crate) fn memory(root: &Path, scene: &Path) -> Memory {
    Memory::from_json(&fs::read(memory_path(root, scene)).unwrap_or_default())
}

/// Keeps `memory` for the next command. Without it only dates tell of an image.
pub(crate) fn remember(root: &Path, scene: &Path, memory: &Memory) {
    let _ = write_whole(root, &memory_path(root, scene), &memory.to_json());
}

/// Notes that a Block just written to the project in `root` ships the images of its `scene` with
/// the sources beside it, so the first edit already tells that they are not built.
pub(crate) fn shipped(root: &Path, scene: &Path) {
    let scan = Scan::of(scene.parent().unwrap_or(root), None);
    if let (Ok(scan), Some(judged)) = (scan, judged(scene, &[])) {
        let mut memory = memory(root, scene);
        memory.ran(&scan, &judged.images, &Doubts::default());
        remember(root, scene, &memory);
    }
}

/// One warning as the verdict files it, with the test that saw it first and each one that did.
struct Filed<'r> {
    kind: Kind,
    diagnostic: &'r Diagnostic,
    file: String,
    seen_by: Vec<&'r Path>,
}

/// A warning's line: its code, message and the test that saw it.
fn warning_line(filed: &Filed<'_>) -> String {
    let d = filed.diagnostic;
    let severity = d.json["severity"].as_str().unwrap_or("warning");
    format!("{severity}[{}] {} ({})", d.code, d.message(), filed.file)
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl Filed<'_> {
    /// The warning as fields: its code, its rule or the feature orbe does not model, its refs,
    /// its message and the test that saw it.
    fn json(&self) -> Value {
        let d = self.diagnostic;
        let mut value = json!({
            "code": d.code,
            "refs": d.json["refs"],
            "message": d.message(),
            "test": self.file,
        });
        for key in ["rule", "feature"] {
            if d.json["data"][key].is_string() {
                value[key] = d.json["data"][key].clone();
            }
        }
        value
    }
}

/// `led1 never checked`, with the count of those past the third.
fn never_checked(unread: &[String]) -> String {
    const NAMED: usize = 3;
    let mut names: Vec<String> = unread.iter().take(NAMED).cloned().collect();
    if unread.len() > NAMED {
        names.push(format!("{} more", unread.len() - NAMED));
    }
    format!("{} never checked", judge::listed(&names, "and"))
}

/// The verdict on each scene the reports opened, in the order they first opened them.
/// `started` is what the run rested on before its first test.
pub(crate) fn verdicts(reports: &[Report], started: &Started) -> Vec<Verdict> {
    let mut scenes: Vec<&str> = Vec::new();
    for seen in reports.iter().flat_map(|r| &r.seen) {
        if !scenes.contains(&seen.scene.as_str()) {
            scenes.push(&seen.scene);
        }
    }
    scenes
        .into_iter()
        .map(|scene| verdict(scene, reports, started))
        .collect()
}

fn verdict(scene: &str, reports: &[Report], started: &Started) -> Verdict {
    let mine: Vec<(&Report, &Seen)> = reports
        .iter()
        .flat_map(|r| {
            r.seen
                .iter()
                .filter(|s| s.scene == scene)
                .map(move |s| (r, s))
        })
        .collect();
    let mut filed: Vec<Filed<'_>> = Vec::new();
    let mut keys: Vec<(Kind, String, String, String, &str)> = Vec::new();
    for (report, seen) in &mine {
        for d in &seen.warnings {
            let kind = judge::kind(d);
            // A margin warning is about the scene pin, so chips that share one, such as the
            // LOAD pins of a chain on its CS, give one line.
            let source = if d.group() == Some(orbe_session::Group::Margin) {
                ""
            } else {
                d.source.as_str()
            };
            let key = (
                kind,
                d.code.clone(),
                d.about().to_string(),
                d.json["refs"].to_string(),
                source,
            );
            if let Some(at) = keys.iter().position(|known| *known == key) {
                filed[at].seen_by.push(&report.file);
            } else {
                keys.push(key);
                filed.push(Filed {
                    kind,
                    diagnostic: d,
                    file: report.file.display().to_string(),
                    seen_by: vec![&report.file],
                });
            }
        }
    }
    // A missing wire can cause every other line of its kind, so it comes first.
    filed.sort_by_key(|f| (f.kind, f.diagnostic.code != "scene.unconnected"));
    let mut accepts: Vec<&Accept> = Vec::new();
    for (_, seen) in &mine {
        for accept in &seen.accepts {
            if !accepts.contains(&accept) {
                accepts.push(accept);
            }
        }
    }
    // What an accept covered, in the order the tests saw it.
    let raised = |accept: &Accept| -> Vec<&Filed<'_>> {
        filed
            .iter()
            .filter(|f| {
                f.diagnostic.code == accept.warning
                    && f.diagnostic.rule() == accept.rule.as_deref()
                    && f.diagnostic
                        .accepted()
                        .is_some_and(|by| by["name"] == accept.name.as_str())
            })
            .collect()
    };
    let stopped: Vec<String> = reports
        .iter()
        .filter(|r| r.stopped() && r.scene() == Some(scene))
        .map(|r| r.file.display().to_string())
        .collect();
    // A test that failed or timed out before its end says nothing of the build past that line,
    // so the verdict never reads clean beside it.
    let cut_short = |r: &&Report| {
        (r.refused.is_some() || r.failure().is_some())
            && !r.stopped()
            && r.seen.iter().any(|s| s.scene == scene)
    };
    let timed_out = reports
        .iter()
        .filter(cut_short)
        .filter(|r| r.timed_out())
        .count();
    let failed = reports.iter().filter(cut_short).count() - timed_out;
    let mut driven = BTreeSet::new();
    let mut read = BTreeSet::new();
    let mut inputs: Vec<&str> = Vec::new();
    let mut outputs: Vec<&str> = Vec::new();
    for (_, seen) in &mine {
        driven.extend(seen.driven.iter().map(String::as_str));
        read.extend(seen.read.iter().map(String::as_str));
        for input in &seen.inputs {
            if !inputs.contains(&input.as_str()) {
                inputs.push(input);
            }
        }
        for output in &seen.outputs {
            if !outputs.contains(&output.as_str()) {
                outputs.push(output);
            }
        }
    }
    let undriven: Vec<&str> = inputs
        .into_iter()
        .filter(|i| !driven.contains(*i))
        .collect();
    let path = Path::new(scene);
    let mut files: Vec<PathBuf> = mine.iter().map(|(r, _)| r.file.clone()).collect();
    files.dedup();
    let root = (project(path, &BTreeSet::new()).ok().flatten())
        .map(|project| project.root)
        .unwrap_or_default();
    let tests: Vec<(String, PathBuf)> = files
        .into_iter()
        .map(|file| (from_root(&root, &file), file))
        .collect();
    let judged = judged(path, &tests);
    let used = judged
        .as_ref()
        .map(|j| j.catalog_parts.clone())
        .unwrap_or_default();
    // The scene did not open over a project file that does not read, so one here was changed
    // while the tests ran, or lies beside a Block, whose scene does not read it.
    let (found, project_unread) = match project(path, &used) {
        Ok(found) => (found.unwrap_or_default(), None),
        Err(unread) => (Project::default(), Some(unread.message)),
    };
    let Project {
        root,
        edited,
        pinned,
    } = found;
    // A part in `parts/` that the project's `orbe.jsonc` does not record came from no catalog.
    // With no `orbe.jsonc`, nothing says where one came from.
    let recorded =
        |id: &String| root.as_os_str().is_empty() || pinned.iter().any(|(pinned, _)| pinned == id);
    // A light on a module the project made is an output. One on a catalog module is not.
    let ours = |id: &String| {
        (judged.as_ref()).is_some_and(|j| !j.catalog_parts.contains(id) || !recorded(id))
    };
    for (light, module) in mine.iter().flat_map(|(_, seen)| &seen.module_lights) {
        if ours(module) && !outputs.contains(&light.as_str()) {
            outputs.push(light);
        }
    }
    let unread: Vec<&str> = (outputs.iter().copied())
        .filter(|output| !read.contains(output))
        .collect();
    let unread_names = judge::unread_names(&unread, &outputs);
    let mut project_parts: Vec<ProjectPart> = (judged.iter().flat_map(|j| &j.parts_read))
        .filter(|part| !part.in_parts.as_ref().is_some_and(recorded))
        .map(|part| ProjectPart {
            path: match &part.in_parts {
                Some(id) => format!("parts/{id}"),
                None if part.dir.starts_with("../") => part.dir.clone(),
                None => format!("./{}", part.dir),
            },
            values: part.values,
            estimates: part.estimates,
            modelled: part.modelled,
        })
        .collect();
    project_parts.sort_by(|a, b| a.path.cmp(&b.path));
    let runs: Vec<&Seen> = mine.iter().map(|(_, seen)| *seen).collect();
    let facts = judge::facts(&runs);
    let ran_ps: u64 = runs.iter().map(|seen| seen.ran_ps).sum();
    let ran = match tests.len() {
        1 => format!("{} simulated", orbe_session::time_text(ran_ps)),
        n => format!("{} simulated in {n} tests", orbe_session::time_text(ran_ps)),
    };
    // A board whose sketch some test ran was checked there.
    let not_started: Vec<&String> = (runs.first().iter())
        .flat_map(|first| &first.not_started)
        .filter(|board| runs.iter().all(|seen| seen.not_started.contains(board)))
        .collect();
    let count = |kind: Kind| filed.iter().filter(|f| f.kind == kind).count();
    let scene_accepts = accepts.iter().filter(|a| a.part.is_none()).count();
    let mut counts = Vec::new();
    if count(Kind::Problem) > 0 {
        counts.push(plural(count(Kind::Problem), "problem", "problems"));
    }
    if failed > 0 {
        counts.push(plural(failed, "failed test", "failed tests"));
    }
    if timed_out > 0 {
        counts.push(plural(timed_out, "timed out test", "timed out tests"));
    }
    if scene_accepts > 0 {
        counts.push(format!("{scene_accepts} accepted in the scene"));
    }
    if count(Kind::Expected) > 0 {
        counts.push(format!("{} expected", count(Kind::Expected)));
    }
    if count(Kind::Bench) > 0 {
        counts.push(format!("{} to check on the bench", count(Kind::Bench)));
    }
    let fully_checked =
        count(Kind::NotChecked) == 0 && stopped.is_empty() && not_started.is_empty();
    if !fully_checked {
        counts.push("not fully checked".to_string());
    }
    if !edited.is_empty() {
        counts.push(plural(edited.len(), "edited part", "edited parts"));
    }
    if project_unread.is_some() {
        counts.push(format!("{} not read", project_file::NAME));
    }
    let clean = counts.is_empty() && unread.is_empty();
    if !unread.is_empty() {
        if counts.is_empty() {
            counts.push("no problems found".to_string());
        }
        counts.push(never_checked(&unread_names));
    }
    if clean {
        counts.push("clean".to_string());
    }
    counts.push(ran);
    let mut lines = vec![format!("Build {scene}: {}", counts.join(", "))];
    for f in filed.iter().filter(|f| f.kind == Kind::Problem) {
        lines.push(format!("  problem      {}", warning_line(f)));
    }
    for accept in &accepts {
        let by = match &accept.part {
            Some(part) => format!("by the design of {part}"),
            None => "in the scene".to_string(),
        };
        let seen = match raised(accept).as_slice() {
            [] => ", raised by no test".to_string(),
            [first, rest @ ..] => {
                let more = match rest.len() {
                    0 => String::new(),
                    n => format!(", and {n} more"),
                };
                format!(". Seen: {}{more}", first.diagnostic.message())
            }
        };
        lines.push(format!(
            "  accepted     {} {by}{seen}. Reason given: {}",
            accept.text(),
            accept.why
        ));
    }
    for f in filed.iter().filter(|f| f.kind == Kind::Expected) {
        lines.push(format!("  expected     {}", warning_line(f)));
    }
    for f in filed.iter().filter(|f| f.kind == Kind::Bench) {
        lines.push(format!("  bench        {}", warning_line(f)));
    }
    // A reading near a limit stays clean. One inside a board, which no scene pin reaches,
    // stays off the bench list.
    let mut near: Vec<&orbe_session::NearRead> = Vec::new();
    for (_, seen) in &mine {
        for read in seen.near.iter().filter(|read| !read.inside()) {
            if !near.iter().any(|n| n.same(read)) {
                near.push(read);
            }
        }
    }
    for read in &near {
        lines.push(format!(
            "  {}",
            read.text().replacen("near ", "near         ", 1)
        ));
    }
    for f in filed.iter().filter(|f| f.kind == Kind::NotChecked) {
        lines.push(format!("  not checked  {}", warning_line(f)));
    }
    // What the runs simplified goes on the sheet, and the verdict says only how much.
    let mut simplified: Vec<&String> = Vec::new();
    for (_, seen) in &mine {
        for note in &seen.not_checked {
            if !simplified.contains(&note) {
                simplified.push(note);
            }
        }
    }
    if let Some(line) = orbe_session::not_checked_line(simplified.len()) {
        lines.push(format!("  {line}"));
    }
    // What the page lists of what orbe could not check, one sentence each.
    let mut not_checked: Vec<String> = (filed.iter())
        .filter(|f| f.kind == Kind::NotChecked)
        .map(|f| f.diagnostic.message().to_string())
        .collect();
    // Each run starts the board again, so what counts is the longest one.
    let longest = runs.iter().map(|seen| seen.ran_ps).max().unwrap_or(0);
    let longest = orbe_session::time_text(longest);
    for board in &not_started {
        let ran = match runs.len() {
            1 => format!("the {longest} simulated"),
            n => format!("any of {n} runs, the longest {longest} simulated"),
        };
        let line = format!("{board} never started its sketch in {ran}");
        lines.push(format!("  not checked  {line}"));
        not_checked.push(line);
    }
    for file in &stopped {
        lines.push(format!(
            "  not checked  {file} stopped at something orbe cannot run"
        ));
    }
    for fact in &facts {
        lines.push(format!("  seen         {}", fact.message));
    }
    let mut exercise = Vec::new();
    if !undriven.is_empty() {
        exercise.push(format!("no test drove {}", judge::listed(&undriven, "or")));
    }
    if !unread.is_empty() {
        exercise.push(format!(
            "no `expect` read {}",
            judge::listed(&unread_names, "or")
        ));
    }
    if !exercise.is_empty() {
        lines.push(format!("  exercise     {}.", exercise.join(", and ")));
    }
    for (id, version) in &edited {
        lines.push(format!(
            "  edited       {id} {version}, changed since it was published"
        ));
    }
    if let Some(message) = &project_unread {
        lines.push(format!("  edited       not known, since {message}"));
    }
    for part in &project_parts {
        lines.push(format!("  project      {}", part.text()));
    }
    let ended = (!root.as_os_str().is_empty()).then(|| {
        let ran: Vec<String> = (reports.iter())
            .map(|report| from_root(&root, &report.file))
            .collect();
        let images = judged.as_ref().map_or(&[][..], |judged| &judged.images);
        let read = judged.as_ref().map(|judged| judged.read.as_str());
        let reads: Vec<&str> = runs.iter().map(|seen| seen.read_hash.as_str()).collect();
        started.ended(path, &ran, images, read, &reads)
    });
    let unbuilt = ended.as_ref().map_or(&[][..], |ended| &ended.older);
    if !unbuilt.is_empty() {
        lines.push(format!(
            "  not built    the sketch changed after {} was built. {}, then run `orbe test`",
            crate::tested::images_text(unbuilt),
            crate::tested::build_text(unbuilt)
        ));
    }
    if let Some(judged) = &judged {
        lines.push(format!("  {}", judged.line(&pinned)));
    }
    let of = |kind: Kind| -> Vec<Value> {
        (filed.iter().filter(|f| f.kind == kind))
            .map(Filed::json)
            .collect()
    };
    let mut record = json!({
        "format": FORMAT,
        "orbe": crate::VERSION,
        "scene": scene,
        "key": judged.as_ref().map(Judged::key),
        "tests": tests.iter().map(|(name, _)| name).collect::<Vec<_>>(),
        "catalog": {
            "names": if pinned.is_empty() { vec![] } else { vec![orbe_scene::REGISTRY] },
            "parts": (pinned.iter())
                .map(|(id, version)| (id.clone(), Value::from(version.as_str())))
                .collect::<serde_json::Map<String, Value>>(),
            "hash": pinned_hash(&pinned),
        },
        "failed": failed,
        "timed_out": timed_out,
        "clean": clean,
        "fully_checked": fully_checked,
        "ran_ms": orbe_session::ms_value(ran_ps),
        "hashes": {
            "scene": judged.as_ref().map(|j| &j.scene),
            "parts": judged.as_ref().map(|j| &j.parts),
            "firmware": judged.as_ref().and_then(|j| j.firmware.as_ref()),
        },
        "lines": lines,
        "problems": of(Kind::Problem),
        "expected": of(Kind::Expected),
        // What orbe does not model that the runs met. `not_checked` lists what they simplified.
        "limits": of(Kind::NotChecked),
        "accepted": accepts
            .iter()
            .map(|accept| json!({
                "code": accept.warning,
                "rule": accept.rule,
                "refs": [accept.name],
                "why": accept.why,
                "by": if accept.part.is_some() { "part" } else { "scene" },
                "part": accept.part,
                "up_to": accept.up_to,
                "seen": raised(accept).iter().map(|f| f.json()).collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>(),
        "stopped": stopped,
        "not_started": not_started,
        "undriven": undriven,
        "unread": unread,
        "facts": facts,
        "project_unread": project_unread,
        "edited": edited
            .iter()
            .map(|(id, version)| json!({ "part": id, "version": version }))
            .collect::<Vec<_>>(),
        "project_parts": project_parts
            .iter()
            .map(|part| json!({
                "part": part.path,
                "values": part.values,
                "estimates": part.estimates,
            }))
            .collect::<Vec<_>>(),
        // Every margin warning, a test's expected one too, since the real part may differ.
        "bench": filed
            .iter()
            .filter(|f| {
                f.kind == Kind::Bench
                    || (f.kind == Kind::Expected
                        && f.diagnostic.group() == Some(orbe_session::Group::Margin))
            })
            .map(|f| json!({
                "code": f.diagnostic.code,
                "message": f.diagnostic.message(),
                "refs": f.diagnostic.json["refs"],
                "margin": f.diagnostic.margin(),
                "test": f.file,
            }))
            .collect::<Vec<_>>(),
        "near": near.iter().map(|read| read.json.clone()).collect::<Vec<_>>(),
        "not_checked": simplified,
    });
    if !unbuilt.is_empty() {
        record["unbuilt"] = json!(unbuilt);
    }
    let verdict = Verdict { lines, record };
    if let Some(Ended { mut run, .. }) = ended {
        let problems: Vec<&Filed<'_>> = filed.iter().filter(|f| f.kind == Kind::Problem).collect();
        let mut results = results(&root, scene, reports, started, &problems);
        for result in &mut results {
            result["about"] = run["about"][result["file"].as_str().unwrap_or_default()].clone();
        }
        run["results"] = json!(results);
        run["never_checked"] = json!(unread_names);
        run["not_checked"] = json!(not_checked);
        run["part_folders"] = json!(judged.as_ref().map(|judged| &judged.part_folders));
        run["apart"] = json!(judged.as_ref().map(|judged| &judged.apart));
        // The printed record is of the build alone, so when and on what it ran stays in the file.
        let mut record = verdict.record.clone();
        if run["held"] != true {
            record["key"] = Value::Null;
        }
        for (kept, accept) in
            (record["accepted"].as_array_mut().into_iter().flatten()).zip(&accepts)
        {
            kept["text"] = json!(accept.text());
        }
        record["run"] = run;
        keep(&root, path, &record);
    }
    verdict
}

/// How the test `name` of the project ended, for a page: its outcome, and the line and the reason
/// when a line of it did not pass, or why it was refused.
pub(crate) fn result(name: &str, report: &Report) -> Value {
    let Some(line) = report.failure() else {
        let refused = report.refused.as_ref().and_then(|r| r.error.as_ref());
        return match refused {
            Some(error) => json!({ "file": name, "outcome": "failed", "reason": error.message }),
            None => json!({ "file": name, "outcome": "passed" }),
        };
    };
    let outcome = if report.timed_out() {
        "timed_out"
    } else if report.stopped() {
        "stopped"
    } else {
        "failed"
    };
    let reason = match (line.reply.check(), &line.reply.error) {
        // The line says what it expected, so what is left to say is what it read, and when.
        (Some(check), _) => {
            let at = orbe_session::time_text(line.reply.t_ps);
            Some(format!("At {at}: {}", check.actual.as_str()))
        }
        (None, error) => error.as_ref().map(|error| error.message.clone()),
    };
    json!({
        "file": name,
        "outcome": outcome,
        "line": line.number,
        "command": line.text,
        "reason": reason,
    })
}

/// How each test of `scene` in the run ended, the ones that did not pass first. Each of
/// `problems` is listed once, by its place, under the first test that saw it.
fn results(
    root: &Path,
    scene: &str,
    reports: &[Report],
    started: &Started,
    problems: &[&Filed<'_>],
) -> Vec<Value> {
    let mut results: Vec<(&Report, Value)> = Vec::new();
    for report in reports {
        let name = from_root(root, &report.file);
        let opened = report.seen.iter().any(|seen| seen.scene == scene);
        // One that failed before it opened a scene is one of this scene's when it may open it.
        if !opened && (report.passed() || !started.counts(Path::new(scene), &name)) {
            continue;
        }
        let mut result = result(&name, report);
        let saw = |problem: &&Filed<'_>| problem.seen_by.contains(&report.file.as_path());
        if result["outcome"] == "passed" && problems.iter().any(saw) {
            result["outcome"] = json!("problem");
        }
        results.push((report, result));
    }
    let rank = |result: &Value| match result["outcome"].as_str() {
        Some("failed") => 0,
        Some("problem") => 1,
        Some("timed_out") => 2,
        Some("stopped") => 3,
        _ => 4,
    };
    results.sort_by_key(|(_, result)| rank(result));
    // The test each problem is listed under.
    let mut under: Vec<Option<String>> = vec![None; problems.len()];
    for (report, result) in &mut results {
        let mut own = Vec::new();
        let mut other = None;
        for (at, problem) in problems.iter().enumerate() {
            if !problem.seen_by.contains(&report.file.as_path()) {
                continue;
            }
            if let Some(name) = &under[at] {
                other.get_or_insert_with(|| name.clone());
            } else {
                under[at] = result["file"].as_str().map(str::to_string);
                own.push(at);
            }
        }
        // `expect no diagnostics` reads the problems, which the list has already.
        let reads_them = (report.failure().and_then(|line| line.reply.check()))
            .is_some_and(|check| check.expected == "no diagnostics");
        let listed = !own.is_empty() || other.is_some();
        let said = |at: &usize| result["reason"] == problems[*at].diagnostic.message();
        if (reads_them && listed) || own.iter().any(said) {
            result["reason"] = Value::Null;
        }
        if own.is_empty()
            && result["reason"].is_null()
            && let Some(name) = other
        {
            result["reason"] = json!(format!("It found a problem listed under {name}."));
        }
        result["problems"] = json!(own);
    }
    results.into_iter().map(|(_, result)| result).collect()
}

/// The record of a run that has no verdict on its scene. `run` says when it began, or how each
/// test ended when it ended before it opened the scene.
pub(crate) fn unfinished(run: Value) -> Value {
    json!({ "format": FORMAT, "key": null, "unfinished": true, "run": run })
}

/// What the files of `scene` give a run now, as [`orbe_scene::Netlist::read_hash`] says, `None`
/// when it does not read, and each file it was read from.
pub(crate) fn read_now(scene: &Path) -> (Option<String>, Vec<PathBuf>) {
    let judged = orbe_scene::as_command(|| judged(scene, &[]));
    judged.map_or((None, Vec::new()), |now| (Some(now.read), now.files))
}

/// Keeps `record` as the test record of `scene`. When it cannot be written, the one before goes,
/// since it tells of an earlier run.
pub(crate) fn keep(root: &Path, scene: &Path, record: &Value) {
    let path = record_path(root, scene);
    let text = serde_json::to_string_pretty(record).unwrap_or_default();
    if write_whole(root, &path, &text).is_err() {
        let _ = fs::remove_file(&path);
    }
}

/// Writes `text` to `path` whole, through a file beside it, so two runs at once and a reader
/// never mix two of them. A `.gitignore` keeps `.orbe/` out of the project's history.
fn write_whole(root: &Path, path: &Path, text: &str) -> std::io::Result<()> {
    let folder = root.join(".orbe");
    fs::create_dir_all(path.parent().unwrap_or(&folder))?;
    let ignore = folder.join(".gitignore");
    if !ignore.exists() {
        fs::write(&ignore, "*\n")?;
    }
    let written = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&written, format!("{text}\n"))?;
    fs::rename(&written, path).inspect_err(|_| {
        let _ = fs::remove_file(&written);
    })
}

/// What `orbe sheet` opens with: the last verdict on `scene` and the run it came from, or why
/// there is none to show.
pub(crate) fn last(scene: &Path) -> Vec<String> {
    let (record, names) = match fresh(scene) {
        Ok(found) => found,
        Err(why) => return vec![why],
    };
    let mut lines: Vec<String> = record["lines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    lines.insert(
        1,
        format!("  from the last `orbe test` run, of {}", names.join(", ")),
    );
    lines
}

/// `line`, one of [`last`]'s, as text that says whether it is a warning. The label [`verdict`]
/// starts a line with tells, and nothing a scene names comes before it.
pub(crate) fn marked(line: &str) -> Text {
    let labels = [
        ("problem ", Rank::Problem),
        ("bench ", Rank::Margin),
        ("not checked ", Rank::Limit),
        ("accepted ", Rank::Accepted),
        ("expected ", Rank::Accepted),
    ];
    let said = line.strip_prefix("  ").unwrap_or_default();
    match labels.iter().find(|(label, _)| said.starts_with(label)) {
        Some((_, rank)) => Text::finding(*rank, line, line),
        None => line.to_string().into(),
    }
}

/// The last test record on `scene` while it is still fresh, `None` otherwise.
pub(crate) fn last_record(scene: &Path) -> Option<Value> {
    fresh(scene).ok().map(|(record, _)| record)
}

/// Why a scene has no test record that still holds.
pub(crate) enum Stale {
    /// It is in no project, or `orbe.jsonc` does not read and no record is there.
    NoProject(String),
    /// No test ran on it, or one of another orbe whose record this one does not read.
    Never,
    /// Something the record is compared with does not read, by its message.
    Unread(String),
    /// The last run did not reach its end. It has when it began.
    Unfinished(Option<u64>),
    /// Every test of it failed before it opened the scene, and nothing changed since. It has the
    /// record.
    Unopened(Value),
    /// When the run ended, and what changed after it. Nothing is listed when it changed while
    /// the tests ran. Last comes each image older than its sketch now.
    Changed(Option<u64>, Vec<&'static str>, Vec<String>),
    /// When the run ended, and each image it ran that is older than its sketch.
    Unbuilt(Option<u64>, Vec<String>),
    /// When the run ended. The scene's folder holds too many files to look for its sources.
    TooMany(Option<u64>),
}

impl Stale {
    /// When the run ended or began.
    pub(crate) fn at_s(&self) -> Option<u64> {
        match self {
            Stale::NoProject(_) | Stale::Never | Stale::Unread(_) => None,
            Stale::Unopened(record) => record["run"]["at_s"].as_u64(),
            Stale::Unfinished(at_s)
            | Stale::Changed(at_s, ..)
            | Stale::Unbuilt(at_s, _)
            | Stale::TooMany(at_s) => *at_s,
        }
    }

    /// What `orbe sheet` says in place of the verdict.
    fn text(&self) -> String {
        match self {
            Stale::NoProject(why) => format!("No test record, since {why}."),
            Stale::Unread(why) => format!("No test record, since {why}."),
            Stale::Never => "No test record yet. Run `orbe test` for the build verdict.".into(),
            Stale::Unopened(_) => "The last `orbe test` run ended before it opened the scene. Run `orbe test` for the build verdict.".into(),
            Stale::Unfinished(_) => "The last `orbe test` run has not finished, or stopped before its end. Run `orbe test` for the build verdict.".into(),
            Stale::Unbuilt(_, images) => format!("The last `orbe test` ran {}, and the sketch changed after that was built. {}, then run `orbe test` for the build verdict.", crate::tested::images_text(images), crate::tested::build_text(images)),
            Stale::TooMany(_) => format!("Nothing tells whether the last test record still holds, since {}.", crate::tested::too_many_text()),
            Stale::Changed(..) => "The last test record is stale, since the scene, its parts, its firmware, its tests or orbe changed after it. Run `orbe test` for the build verdict.".into(),
        }
    }
}

/// The last test record on a scene, compared with what its files hold now.
pub(crate) struct Kept {
    /// The record and the tests it ran, or why there is none that holds.
    pub(crate) result: Result<(Value, Vec<String>), Stale>,
    /// What the scene's files hold now, as [`orbe_scene::Netlist::read_hash`] says, when there
    /// is a record to compare with them.
    pub(crate) read: Option<String>,
    /// Each file and folder that was read, or would be once it is there.
    pub(crate) watched: Vec<PathBuf>,
    /// `watched` has all of them. Not so when the scene does not read, since the file that breaks
    /// it may be one no list names.
    pub(crate) sure: bool,
}

/// The last test record on `scene` with the tests it ran, or what to say instead.
fn fresh(scene: &Path) -> Result<(Value, Vec<String>), String> {
    kept(scene).result.map_err(|stale| stale.text())
}

/// The last test record on `scene` and whether it still holds.
pub(crate) fn kept(scene: &Path) -> Kept {
    let mut kept = Kept {
        result: Err(Stale::Never),
        read: None,
        watched: Vec::new(),
        sure: true,
    };
    let (root, unread) = match project(scene, &BTreeSet::new()) {
        Ok(Some(project)) => (project.root, None),
        Ok(None) => {
            let real = scene.canonicalize().unwrap_or_else(|_| scene.to_path_buf());
            let folders = real.ancestors().skip(1);
            kept.watched = folders
                .map(|folder| folder.join(project_file::NAME))
                .collect();
            kept.result = Err(Stale::NoProject(
                "`orbe test` keeps one only in a project with `orbe.jsonc`".to_string(),
            ));
            return kept;
        }
        Err(unread) => {
            let folder = scene.canonicalize().unwrap_or_else(|_| scene.to_path_buf());
            let root = folder.parent().and_then(project_file::root_above);
            (root.unwrap_or_default(), Some(unread.message))
        }
    };
    let path = record_path(&root, scene);
    kept.watched = vec![root.join(project_file::NAME), path.clone()];
    let record: Option<Value> = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .filter(|record: &Value| record["format"] == FORMAT);
    if let Some(message) = unread {
        kept.result = Err(match record {
            Some(_) => Stale::Unread(message),
            None => Stale::NoProject(message),
        });
        return kept;
    }
    let Some(record) = record else {
        return kept;
    };
    let run = &record["run"];
    let at_s = run["at_s"].as_u64();
    if record["unfinished"] == true {
        if run["results"].is_null() {
            kept.result = Err(Stale::Unfinished(at_s));
            return kept;
        }
        let mut changed = Vec::new();
        let (read, files) = read_now(scene);
        kept.sure = read.is_some();
        kept.watched.extend(files);
        if run["read"] != json!(read) {
            changed.push(SCENE);
        }
        if !crate::tested::same_tests(scene, &root, run, &mut kept.watched) {
            changed.push(TESTS);
        }
        if !crate::tested::by_this_orbe(run) {
            changed.push("orbe");
        }
        kept.result = Err(match changed.as_slice() {
            [] => Stale::Unopened(record),
            _ => Stale::Changed(at_s, changed, Vec::new()),
        });
        return kept;
    }
    if !crate::tested::by_this_orbe(run) {
        kept.result = Err(Stale::Changed(at_s, vec!["orbe"], Vec::new()));
        return kept;
    }
    let tests: Vec<(String, PathBuf)> = record["tests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|name| (name.to_string(), root.join(name)))
        .collect();
    let Some(now) = judged(scene, &tests) else {
        kept.result = Err(Stale::Unread("the scene does not read".to_string()));
        kept.sure = false;
        return kept;
    };
    kept.watched.extend(now.files.iter().cloned());
    let mut changed = Vec::new();
    let moved = |name: &str| run["apart"][name] != json!(now.apart.get(name));
    if moved(SCENE) {
        changed.push(SCENE);
    }
    if moved(A_PART) || run["part_folders"] != now.part_folders.as_str() {
        changed.push(A_PART);
    }
    if record["hashes"]["firmware"] != json!(now.firmware) {
        changed.push("the firmware");
    }
    // The netlist places a part by its model, whose file no name above stands for.
    if changed.is_empty() && run["read"] != now.read.as_str() {
        changed.push(A_PART);
    }
    let Some((sketch, doubts)) =
        crate::tested::sketch_now(scene, &root, &now.images, &mut kept.watched)
    else {
        kept.result = Err(Stale::TooMany(at_s));
        return kept;
    };
    if sketch.is_none() || run["sketch"] != json!(sketch) {
        changed.push("the sketch");
    }
    if !crate::tested::same_tests(scene, &root, run, &mut kept.watched) {
        changed.push(TESTS);
    }
    if moved(project_file::NAME) {
        changed.push(project_file::NAME);
    }
    if changed.is_empty() && run["doubts"] != json!(doubts) {
        // The same bytes, written again: by a build, or by a save of the sketch.
        let built = doubts == Doubts::default();
        changed.push(if built { "the firmware" } else { "the sketch" });
    }
    // The key covers it all once more, and is absent when a file changed during the run.
    let holds = changed.is_empty()
        && run["held"] == true
        && record["key"].as_str() == Some(now.key().as_str());
    kept.read = Some(now.read);
    kept.result = if !holds {
        Err(Stale::Changed(at_s, changed, doubts.older))
    } else if !doubts.older.is_empty() {
        Err(Stale::Unbuilt(at_s, doubts.older))
    } else {
        Ok((record, tests.into_iter().map(|(name, _)| name).collect()))
    };
    kept
}

#[cfg(test)]
mod tests {
    use orbe_scene::Rank;

    use super::{Path, marked, record_path};

    #[test]
    fn no_two_scenes_share_a_record() {
        let names = ["a/b.jsonc", "a_b.jsonc", "a%2Fb.jsonc", "a%b.jsonc"];
        let paths = names.map(|name| record_path(Path::new("/p"), &Path::new("/p").join(name)));
        let apart: std::collections::BTreeSet<_> = paths.iter().collect();
        assert_eq!(apart.len(), names.len(), "{paths:?}");
        let plain = record_path(Path::new("/p"), Path::new("/p/scene.jsonc"));
        assert_eq!(plain, Path::new("/p/.orbe/verdict/scene.jsonc.json"));
    }

    /// A verdict line is a warning by the label it starts with, not by words a name put in it.
    #[test]
    fn a_verdict_line_is_a_warning_by_its_label() {
        let rank = |line: &str| marked(line).found().first().map(|found| found.rank);
        for (line, want) in [
            ("  problem      warning[a] led1", Some(Rank::Problem)),
            (
                "  accepted     a on led1 in the scene",
                Some(Rank::Accepted),
            ),
            (
                "  expected     warning[a] led1 (a.test)",
                Some(Rank::Accepted),
            ),
            (
                "  bench        warning[a] led1 (a.test)",
                Some(Rank::Margin),
            ),
            ("  not checked  warning[a] nano", Some(Rank::Limit)),
            ("Build problem x.jsonc: 1 problem", None),
            ("  3 things not checked in this scene", None),
            ("  seen         problem warning[fake]", None),
        ] {
            assert_eq!(rank(line), want, "{line}");
        }
    }
}
