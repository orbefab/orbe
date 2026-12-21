//! The build verdict `orbe test` ends with, one per scene its tests opened, and the test record
//! `orbe sheet` opens with. Each warning the tests saw is filed by its group: a problem, an
//! accepted or expected warning, one to check on the bench, or an orbe limit. The verdict
//! names what judged it, by version and content hash, so anyone can run it again.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use orbe_scene::Files;
use orbe_session::Diagnostic;
use orbe_session::test::Report;
use orbe_session::verdict::{self as judge, Accept, Kind, Seen};
use serde_json::{Value, json};

use crate::project_file;

/// The shape of a test record. A record of another shape reads as none. Format 2 added `bench`
/// and `near`, which `orbe sheet` lists.
const FORMAT: u64 = 2;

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
    /// Each part of the project's own the scene read, as `./<folder>`.
    project_parts: Vec<String>,
    /// The hash of every file in the folders of the catalog parts the scene read, so a file
    /// added beside a `part.jsonc` makes the record stale, as it names the part edited.
    part_folders: String,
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

    fn line(&self, catalogs: &[String], pinned: &[(String, String)]) -> String {
        let catalog = match (catalogs.is_empty(), pinned_hash(pinned)) {
            (true, _) => String::new(),
            (false, None) => format!(", catalog {}", catalogs.join(" and ")),
            (false, Some(hash)) => format!(", catalog {} {}", catalogs.join(" and "), short(&hash)),
        };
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
    let mut firmware: Vec<(String, Vec<u8>)> = orbe_scene::read_paths(&Files::disk(), scene)
        .file_paths
        .iter()
        .map(|found| {
            let from = folder.join(&found.file);
            let path = from.parent().unwrap_or(folder).join(&found.path);
            let bytes = orbe_scene::read_file(&path).unwrap_or_default();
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
    // A catalog part's copy sits at `parts/<id>/part.jsonc`, and a part of the project's own in
    // a folder of its own.
    let mut catalog_parts = BTreeSet::new();
    let mut project_parts = BTreeSet::new();
    let mut part_folders = Vec::new();
    for (path, _) in rest {
        let mut segments = path.rsplit('/');
        let (Some("part.jsonc"), Some(id)) = (segments.next(), segments.next()) else {
            continue;
        };
        if segments.next() == Some("parts") {
            catalog_parts.insert(id.to_string());
            let dir = folder.join(path);
            let dir = dir.parent().unwrap_or(folder);
            let hash = project_file::copy_hash(dir).unwrap_or_default();
            part_folders.push((id.to_string(), hash));
        } else {
            project_parts.insert(format!("./{id}"));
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
        project_parts: project_parts.into_iter().collect(),
        part_folders,
    })
}

/// The project above `scene`, with its catalogs, each catalog part in `used` whose copy in
/// `parts/` differs from the one `orbe.jsonc` says was published, as `id version`, and each
/// part in `used` that `orbe.jsonc` pins, as `(id, version)`.
type Found = (PathBuf, Vec<String>, Vec<String>, Vec<(String, String)>);

fn project(scene: &Path, used: &BTreeSet<String>) -> Option<Found> {
    let folder = scene
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let root = project_file::root_above(folder)?;
    let file = project_file::read(&root).ok()??;
    let edited = file
        .parts
        .iter()
        .filter(|(id, entry)| {
            used.contains(id.as_str())
                && project_file::copy_hash(&root.join("parts").join(id))
                    .is_ok_and(|hash| hash != entry.hash)
        })
        .map(|(id, entry)| format!("{id} {}", entry.version))
        .collect();
    let pinned = (file.parts.iter())
        .filter(|(id, _)| used.contains(id.as_str()))
        .map(|(id, entry)| (id.clone(), entry.version.clone()))
        .collect();
    Some((root, file.catalogs, edited, pinned))
}

/// `file` by its path from the project folder `root`, so a record names it the same from any
/// folder. Outside a project, as given.
fn from_root(root: &Path, file: &Path) -> String {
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
fn record_path(root: &Path, scene: &Path) -> PathBuf {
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

/// `a`, `a or b`, or `a, b or c`.
fn either(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

/// The verdict on each scene the reports opened, in the order they first opened them.
pub(crate) fn verdicts(reports: &[Report]) -> Vec<Verdict> {
    let mut scenes: Vec<&str> = Vec::new();
    for seen in reports.iter().flat_map(|r| &r.seen) {
        if !scenes.contains(&seen.scene.as_str()) {
            scenes.push(&seen.scene);
        }
    }
    scenes
        .into_iter()
        .map(|scene| verdict(scene, reports))
        .collect()
}

fn verdict(scene: &str, reports: &[Report]) -> Verdict {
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
    let mut keys: Vec<(Kind, String, String, &str)> = Vec::new();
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
            let key = (kind, d.code.clone(), d.json["refs"].to_string(), source);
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
    filed.sort_by_key(|f| f.kind);
    let mut accepts: Vec<&Accept> = Vec::new();
    for (_, seen) in &mine {
        for accept in &seen.accepts {
            if !accepts.contains(&accept) {
                accepts.push(accept);
            }
        }
    }
    let raised = |accept: &Accept| {
        filed.iter().any(|f| {
            f.diagnostic.code == accept.warning
                && f.diagnostic
                    .accepted()
                    .is_some_and(|by| by["name"] == accept.name.as_str())
        })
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
    for (report, seen) in &mine {
        driven.extend(report.exercised.driven.iter().cloned());
        read.extend(report.exercised.read.iter().cloned());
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
    let unread: Vec<&str> = outputs.into_iter().filter(|o| !read.contains(*o)).collect();
    let path = Path::new(scene);
    let mut files: Vec<PathBuf> = mine.iter().map(|(r, _)| r.file.clone()).collect();
    files.dedup();
    let root = project(path, &BTreeSet::new())
        .map(|(root, ..)| root)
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
    let (root, catalogs, edited, pinned) = project(path, &used).unwrap_or_default();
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
    if count(Kind::NotChecked) > 0 || !stopped.is_empty() {
        counts.push("not fully checked".to_string());
    }
    if !edited.is_empty() {
        counts.push(plural(edited.len(), "edited part", "edited parts"));
    }
    let clean = counts.is_empty();
    let mut lines = vec![format!(
        "Build {scene}: {}",
        if clean {
            "clean".to_string()
        } else {
            counts.join(", ")
        }
    )];
    for f in filed.iter().filter(|f| f.kind == Kind::Problem) {
        lines.push(format!("  problem      {}", warning_line(f)));
    }
    for accept in &accepts {
        let by = match &accept.part {
            Some(part) => format!("by the design of {part}"),
            None => "in the scene".to_string(),
        };
        let seen = if raised(accept) {
            ""
        } else {
            ", raised by no test"
        };
        lines.push(format!(
            "  accepted     {} {by}{seen}. {}",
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
    for file in &stopped {
        lines.push(format!(
            "  not checked  {file} stopped at something orbe cannot run"
        ));
    }
    let mut exercise = Vec::new();
    if !undriven.is_empty() {
        exercise.push(format!("no test drove {}", either(&undriven)));
    }
    if !unread.is_empty() {
        exercise.push(format!("no `expect` read {}", either(&unread)));
    }
    if !exercise.is_empty() {
        lines.push(format!("  exercise     {}.", exercise.join(", and ")));
    }
    for part in &edited {
        lines.push(format!(
            "  edited       {part}, changed since it was published"
        ));
    }
    if let Some(judged) = &judged {
        if !judged.project_parts.is_empty() {
            lines.push(format!(
                "  project      {}",
                judged.project_parts.join(", ")
            ));
        }
        lines.push(format!("  {}", judged.line(&catalogs, &pinned)));
    }
    let record = json!({
        "format": FORMAT,
        "orbe": crate::VERSION,
        "scene": scene,
        "key": judged.as_ref().map(Judged::key),
        "tests": tests.iter().map(|(name, _)| name).collect::<Vec<_>>(),
        "catalog": {
            "names": catalogs,
            "parts": (pinned.iter())
                .map(|(id, version)| (id.clone(), Value::from(version.as_str())))
                .collect::<serde_json::Map<String, Value>>(),
            "hash": pinned_hash(&pinned),
        },
        "failed": failed,
        "timed_out": timed_out,
        "clean": clean,
        "lines": lines,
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
        let _ = write_record(&root, &path, &verdict.record);
    }
    verdict
}

/// Writes `record` to `path`, with a `.gitignore` that keeps `.orbe/` out of the project's
/// history.
fn write_record(root: &Path, path: &Path, record: &Value) -> std::io::Result<()> {
    let folder = root.join(".orbe");
    fs::create_dir_all(path.parent().unwrap_or(&folder))?;
    let ignore = folder.join(".gitignore");
    if !ignore.exists() {
        fs::write(&ignore, "*\n")?;
    }
    let text = serde_json::to_string_pretty(record).unwrap_or_default();
    fs::write(path, format!("{text}\n"))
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

/// The last test record on `scene` while it is still fresh, `None` otherwise.
pub(crate) fn last_record(scene: &Path) -> Option<Value> {
    fresh(scene).ok().map(|(record, _)| record)
}

/// The last test record on `scene` with the tests it ran, or what to say instead: no project,
/// no record, or a stale one.
fn fresh(scene: &Path) -> Result<(Value, Vec<String>), String> {
    let Some((root, ..)) = project(scene, &BTreeSet::new()) else {
        return Err(
            "No test record, since the scene is in no project with `orbe.jsonc`. Run `orbe test` for its verdict.".to_string(),
        );
    };
    let path = record_path(&root, scene);
    let record: Option<Value> = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .filter(|record: &Value| record["format"] == FORMAT);
    let Some(record) = record else {
        return Err("No test record yet. Run `orbe test` for the build verdict.".to_string());
    };
    let tests: Vec<(String, PathBuf)> = record["tests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|name| (name.to_string(), root.join(name)))
        .collect();
    let now = judged(scene, &tests).map(|judged| judged.key());
    if now.is_none() || record["key"].as_str() != now.as_deref() {
        return Err(
            "The last test record is stale, since the scene, its parts, its firmware, its tests or orbe changed after it. Run `orbe test` for the build verdict.".to_string(),
        );
    }
    let names = tests.into_iter().map(|(name, _)| name).collect();
    Ok((record, names))
}
