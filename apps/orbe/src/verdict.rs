//! The build verdict `orbe test` ends with, one per scene its tests opened, and the test record
//! `orbe sheet` opens with. Each warning the tests saw is filed by its group: a problem, an
//! accepted or expected warning, one to check on the bench, or an orbe limit. The verdict
//! names what judged it, by version and content hash, so anyone can run it again.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use orbe_scene::{Files, Rank, Text};
use orbe_session::Diagnostic;
use orbe_session::test::Report;
use orbe_session::verdict::{self as judge, Accept, Kind, Seen};
use serde_json::{Value, json};

use crate::project_file;
use crate::tested::Started;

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
pub(crate) struct Judged {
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
    /// Each program a part of the scene runs, by that part's name. One in a catalog part's own
    /// folder is not built here.
    pub(crate) programs: Vec<(String, PathBuf)>,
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
fn from_folder(folder: &Path, path: &str) -> String {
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
    pub(crate) fn key(&self) -> String {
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
    let mut programs = Vec::new();
    let mut firmware: Vec<(String, Vec<u8>)> = orbe_scene::read_paths(&Files::disk(), scene)
        .file_paths
        .iter()
        .map(|found| {
            let from = folder.join(&found.file);
            let path = from.parent().unwrap_or(folder).join(&found.path);
            let bytes = orbe_scene::read_file(&path).unwrap_or_default();
            if !found.file.starts_with("parts/") || found.path.contains("..") {
                let part = found.site.rsplit_once('.').map_or("", |(part, _)| part);
                programs.push((part.to_string(), path));
            }
            (format!("{}:{}", found.site, found.path), bytes)
        })
        .collect();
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
    let parts_read = parts_read(&from_here);
    let mut catalog_parts = BTreeSet::new();
    let mut part_folders = Vec::new();
    for part in &parts_read {
        if let Some(id) = &part.in_parts {
            catalog_parts.insert(id.clone());
            let hash = project_file::copy_hash(&folder.join(&part.dir)).unwrap_or_default();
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
        programs,
    })
}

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
                && project_file::copy_hash(&root.join("parts").join(id))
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
/// path from the project folder. `None` outside a project.
pub(crate) fn record_path(root: &Path, scene: &Path) -> PathBuf {
    let full = fs::canonicalize(scene).unwrap_or_else(|_| scene.to_path_buf());
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let rel = full.strip_prefix(&root).unwrap_or(&full);
    let name = rel.to_string_lossy().replace(['/', '\\'], "_");
    root.join(".orbe")
        .join("verdict")
        .join(format!("{name}.json"))
}

/// One warning as the verdict files it, with the test that saw it first.
struct Filed<'r> {
    kind: Kind,
    diagnostic: &'r Diagnostic,
    file: String,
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
/// Each one is kept in the scene's project, for `orbe sheet` and the live page.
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
            if !keys.contains(&key) {
                keys.push(key);
                filed.push(Filed {
                    kind,
                    diagnostic: d,
                    file: report.file.display().to_string(),
                });
            }
        }
    }
    // A missing wire can cause every other line of its kind, so it comes first, and then a supply
    // wired backwards. Of two reversed pins the lower one is nearer that supply.
    let rank = |f: &Filed<'_>| match f.diagnostic.code.as_str() {
        "scene.unconnected" => (0, 0.0),
        "rating.supply_reversed" => {
            let volts = f.diagnostic.json["data"]["voltage"].as_f64();
            (1, volts.unwrap_or(0.0))
        }
        _ => (2, 0.0),
    };
    filed.sort_by(|a, b| {
        let ((first, low), (second, high)) = (rank(a), rank(b));
        ((a.kind, first).cmp(&(b.kind, second))).then(low.total_cmp(&high))
    });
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
    let ended = |r: &&Report| {
        (r.refused.is_some() || r.failure().is_some())
            && !r.stopped()
            && r.seen.iter().any(|s| s.scene == scene)
    };
    let timed_out = reports
        .iter()
        .filter(ended)
        .filter(|r| r.timed_out())
        .count();
    let failed = reports.iter().filter(ended).count() - timed_out;
    let mut driven = BTreeSet::new();
    let mut read = BTreeSet::new();
    let mut inputs: Vec<&str> = Vec::new();
    let mut outputs: Vec<&str> = Vec::new();
    for (_, seen) in &mine {
        // A test that stopped early does drive what its later lines name.
        driven.extend(
            seen.driven
                .iter()
                .chain(&seen.not_reached)
                .map(String::as_str),
        );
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
    // Each run starts the board again, so what counts is the longest one.
    let longest = runs.iter().map(|seen| seen.ran_ps).max().unwrap_or(0);
    let longest = orbe_session::time_text(longest);
    for board in &not_started {
        let ran = match runs.len() {
            1 => format!("the {longest} simulated"),
            n => format!("any of {n} runs, the longest {longest} simulated"),
        };
        lines.push(format!(
            "  not checked  {board} never started its sketch in {ran}"
        ));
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
    if let Some(judged) = &judged {
        lines.push(format!("  {}", judged.line(&pinned)));
    }
    let of = |kind: Kind| -> Vec<Value> {
        (filed.iter().filter(|f| f.kind == kind))
            .map(Filed::json)
            .collect()
    };
    let record = json!({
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
    let verdict = Verdict { lines, record };
    if !root.as_os_str().is_empty() {
        let path = record_path(&root, Path::new(scene));
        // How the run went is for the page alone, so what `orbe test` prints leaves it out.
        let mut record = verdict.record.clone();
        let programs = judged.as_ref().map_or(&[][..], |judged| &judged.programs);
        record["run"] = started.run(&root, scene, reports, programs, &read_record(&path)["run"]);
        record["run"]["never_checked"] = json!(unread_names);
        let text = serde_json::to_string_pretty(&record).unwrap_or_default();
        if write_kept(&root, &path, &text).is_ok() {
            started.ended(&root);
        }
    }
    verdict
}

/// The record at `path`, null when there is none of this shape.
fn read_record(path: &Path) -> Value {
    (fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .filter(|record: &Value| record["format"] == FORMAT)
        .unwrap_or_default()
}

/// Makes the folder `dir` in the project's `.orbe/`. A `.gitignore` keeps `.orbe/` out of the
/// project's history.
pub(crate) fn own_folder(root: &Path, dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let ignore = root.join(".orbe/.gitignore");
    if !ignore.exists() {
        fs::write(&ignore, "*\n")?;
    }
    Ok(())
}

/// Writes `text` to `path` in the project's `.orbe/`, whole, since two runs may write at once.
pub(crate) fn write_kept(root: &Path, path: &Path, text: &str) -> std::io::Result<()> {
    own_folder(root, path.parent().unwrap_or(root))?;
    write_whole(path, format!("{text}\n").as_bytes())
}

/// Writes `bytes` to `path` whole. A link there is replaced, not followed.
pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let whole = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&whole, bytes)?;
    fs::rename(&whole, path)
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

/// The last test record on `scene` with the tests it ran, or what to say instead: no project,
/// no record, or a stale one.
fn fresh(scene: &Path) -> Result<(Value, Vec<String>), String> {
    let project = project(scene, &BTreeSet::new())
        .map_err(|unread| format!("No test record, since {}.", unread.message))?;
    let Some(Project { root, .. }) = project else {
        return Err(
            "No test record, since `orbe test` keeps one only in a project with `orbe.jsonc`."
                .to_string(),
        );
    };
    let (record, now) = kept(&root, scene);
    if record.is_null() {
        return Err("No test record yet. Run `orbe test` for the build verdict.".to_string());
    }
    if now.is_none_or(|now| record["key"] != now.key().as_str()) {
        return Err(
            "The last test record is stale, since the scene, its parts, its firmware, its tests or orbe changed after it. Run `orbe test` for the build verdict.".to_string(),
        );
    }
    let names = (record["tests"].as_array().into_iter().flatten())
        .filter_map(|name| name.as_str().map(str::to_string))
        .collect();
    Ok((record, names))
}

/// The last test record on `scene`, null when there is none, and what the scene, its parts, its
/// firmware and the tests it ran hold now, `None` when the scene does not read.
pub(crate) fn kept(root: &Path, scene: &Path) -> (Value, Option<Judged>) {
    let record = read_record(&record_path(root, scene));
    let tests: Vec<(String, PathBuf)> = record["tests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|name| (name.to_string(), root.join(name)))
        .collect();
    let now = judged(scene, &tests);
    (record, now)
}

#[cfg(test)]
mod tests {
    use orbe_scene::Rank;

    use super::marked;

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
