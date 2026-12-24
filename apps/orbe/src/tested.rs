//! What a live page shows of the last `orbe test` run. A run marks the record of each scene it
//! opens as unfinished before its first line and writes the verdict over the mark at its end, so
//! a run that never got there leaves no result. The record keeps what the run rests on by
//! content, and [`look`] compares that with what the files hold now. The verdict in
//! [`crate::verdict`] stays the one judge.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use orbe_scene::Files;
use orbe_session::test::{self, Located, Report};
use orbe_session::viewer::{TestedFinding, TestedMessage, TestedPart, TestedState};
use serde_json::{Value, json};

use crate::project_file;
use crate::verdict::{self, Stale};

/// The time now, in seconds since 1970.
#[expect(
    clippy::disallowed_methods,
    reason = "a page says how long ago a test ran, and no result reads it"
)]
fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// This orbe: its version and the size and time of its program file, since two builds of one
/// version may judge apart. The same version installed again counts as another orbe, which
/// costs one more test and never keeps a result that no longer holds.
fn this_orbe() -> String {
    // On Linux the link leads to the program that runs, even after an update replaced it.
    let program = if cfg!(target_os = "linux") {
        Ok(PathBuf::from("/proc/self/exe"))
    } else {
        std::env::current_exe()
    };
    let file = program.and_then(fs::metadata).ok().map(|meta| {
        let built = meta.modified().ok();
        let built = built.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
        (meta.len(), built.map_or(0, |at| at.as_nanos()))
    });
    match file {
        Some((bytes, built)) => format!("{} {bytes} {built}", crate::VERSION),
        None => crate::VERSION.to_string(),
    }
}

/// The folder that holds `scene`.
fn folder_of(scene: &Path) -> &Path {
    scene
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// Each folder beside a scene that holds a sketch's source: `firmware/`, and any `<name>/` with
/// a `<name>.ino` in it. `None` when the folder does not list.
fn sketch_folders(folder: &Path) -> Option<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).ok()? {
        let path = entry.ok()?.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name == "firmware" || path.join(format!("{name}.ino")).is_file() {
            found.push(path);
        }
    }
    found.sort();
    Some(found)
}

/// The folder the compiler writes to. An image in it counts when the scene names it, as its
/// firmware, and the rest is made from the source.
const BUILT: &str = "build";

/// Every file under `path`, each by its path below `name`, with a link read as what it leads
/// to. `inside` holds the real folders above, so a link back to one ends there.
fn walk(
    path: &Path,
    name: &str,
    inside: &mut Vec<PathBuf>,
    each: &mut dyn FnMut(String, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let is_folder = match fs::metadata(path) {
        Ok(meta) => meta.is_dir(),
        // A link that leads nowhere holds nothing to read.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if !is_folder {
        return each(name.to_string(), path);
    }
    let real = path.canonicalize()?;
    if inside.contains(&real) {
        return Ok(());
    }
    inside.push(real);
    let mut entries: Vec<PathBuf> = fs::read_dir(path)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<_>>()?;
    entries.sort();
    for entry in entries {
        let last = entry.file_name().unwrap_or_default().to_string_lossy();
        if last != BUILT || !entry.is_dir() {
            walk(&entry, &format!("{name}/{last}"), inside, each)?;
        }
    }
    inside.pop();
    Ok(())
}

/// The hash of every file in the scene's [`sketch_folders`]. A built image is a file the scene
/// reads, and this is the source it was built from, so an edit not built yet shows too. `None`
/// when one does not read, so nothing tells whether it changed.
fn sketch_hash(folder: &Path) -> Option<String> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for path in sketch_folders(folder)? {
        let name = path.file_name()?.to_string_lossy().into_owned();
        walk(&path, &name, &mut Vec::new(), &mut |name, file| {
            files.push((name, orbe_scene::read_file(file)?));
            Ok(())
        })
        .ok()?;
    }
    Some(orbe_scene::hash_files(
        files
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
    ))
}

/// What a result rests on beside what the scene's reader reads: the sketch's source, and each
/// test of the scene with its hash, by its name in the record.
#[derive(Clone, Debug, PartialEq)]
struct Beside {
    sketch: Option<String>,
    tests: BTreeMap<String, String>,
    /// Each file a test compares a screen with.
    compared: Vec<PathBuf>,
    /// Every test read, so a change to one shows.
    all_read: bool,
}

impl Beside {
    /// As the files are now. The tests are those `orbe test` runs in the folder of `scene` that
    /// open it, or that may, and each of `also`, by its path from the project's folder `root`.
    fn now(scene: &Path, root: &Path, also: &[String]) -> Beside {
        let folder = folder_of(scene);
        let mut beside = Beside {
            sketch: sketch_hash(folder),
            tests: BTreeMap::new(),
            compared: Vec::new(),
            all_read: true,
        };
        let listed = Files::disk().list_inside(&folder.join("tests"), folder);
        for path in listed.ok().flatten().unwrap_or_default() {
            if path.extension().is_some_and(|ext| ext == "test") && !path.is_dir() {
                beside.add(verdict::from_root(root, &path), &path, scene, false);
            }
        }
        for name in also {
            if !beside.tests.contains_key(name) {
                beside.add(name.clone(), &root.join(name), scene, true);
            }
        }
        beside
    }

    /// Adds the test `name` at `path` when it opens `scene`, when nothing tells that it does
    /// not, or when it was `asked` for. Its hash is over its text and each file it compares a
    /// screen with.
    fn add(&mut self, name: String, path: &Path, scene: &Path, asked: bool) {
        let files = Files::disk();
        let folder = folder_of(scene);
        let Ok(Some(text)) = files.read_to_string_inside(path, folder) else {
            self.all_read = false;
            return;
        };
        let named = test::named(&files, &text, folder);
        let opens = (named.scenes.iter()).any(|opened| opened.file_name() == scene.file_name());
        if !(opens || asked || named.unsure) {
            return;
        }
        let mut hashed = vec![("test".to_string(), text.into_bytes())];
        for file in named.files {
            let bytes = files.read_inside(&file, folder).ok().flatten();
            let shown = file.strip_prefix(folder).unwrap_or(&file);
            hashed.push((shown.display().to_string(), bytes.unwrap_or_default()));
            self.compared.push(file);
        }
        let hash = orbe_scene::hash_files(
            (hashed.iter()).map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
        );
        self.tests.insert(name, hash);
    }
}

/// The scenes a run is about to open, each by its real path, with what lay beside it before the
/// first test ran.
#[derive(Clone, Debug, Default)]
pub(crate) struct Started {
    scenes: BTreeMap<PathBuf, (PathBuf, Beside)>,
}

/// Marks the record of each scene `files` open as unfinished, and notes what the run rests on.
/// A scene outside a project keeps no record, so it gets no mark.
pub(crate) fn start(files: &[Located]) -> Started {
    orbe_scene::as_command(|| {
        let mut opened: BTreeMap<PathBuf, (PathBuf, Vec<String>)> = BTreeMap::new();
        for located in files {
            let Ok(Some(text)) = located.read(&Files::disk()) else {
                continue;
            };
            for scene in test::named(&Files::disk(), &text, &located.root).scenes {
                let Ok(real) = scene.canonicalize() else {
                    continue;
                };
                let Some(root) = project_file::root_above(folder_of(&real)) else {
                    continue;
                };
                let name = verdict::from_root(&root, &located.root.join(&located.rel));
                (opened.entry(real).or_insert((root, Vec::new())).1).push(name);
            }
        }
        let scenes = (opened.into_iter())
            .map(|(real, (root, names))| {
                let beside = Beside::now(&real, &root, &names);
                (real, (root, beside))
            })
            .collect();
        let started = Started { scenes };
        started.unfinished();
        started
    })
}

impl Started {
    /// Writes each scene's record as one of a run that did not finish.
    pub(crate) fn unfinished(&self) {
        for (scene, (root, _)) in &self.scenes {
            verdict::keep(root, scene, &verdict::unfinished(now_s(), &[]));
        }
    }

    /// Writes the record of each scene no test of the ended run opened, with why.
    pub(crate) fn unopened(&self, reports: &[Report]) {
        let opened: BTreeSet<PathBuf> = (reports.iter().flat_map(|report| &report.seen))
            .filter_map(|seen| Path::new(&seen.scene).canonicalize().ok())
            .collect();
        for (scene, (root, beside)) in &self.scenes {
            if opened.contains(scene) {
                continue;
            }
            let failed: Vec<String> = (reports.iter())
                .filter(|report| !report.passed())
                .filter(|report| {
                    (beside.tests).contains_key(&verdict::from_root(root, &report.file))
                })
                .map(|report| verdict::failed_at(root, report))
                .collect();
            verdict::keep(root, scene, &verdict::unfinished(now_s(), &failed));
        }
    }

    /// What the record of `scene` keeps of the run beside its verdict. `ran` names the tests
    /// that opened it, `read` is what its files hold now, and `reads` what each run of it got
    /// from them, as [`orbe_scene::Netlist::read_hash`] gives both. `held` says nothing it rests
    /// on changed while the tests ran.
    pub(crate) fn ended(
        &self,
        scene: &Path,
        ran: &[String],
        read: Option<&str>,
        reads: &[&str],
    ) -> Value {
        let real = scene.canonicalize().ok();
        let started = real.and_then(|real| Some((self.scenes.get(&real)?, real)));
        let Some(((root, before), real)) = started else {
            return json!({ "at_s": now_s(), "held": false });
        };
        let names: Vec<String> = before.tests.keys().cloned().collect();
        let after = orbe_scene::as_command(|| Beside::now(&real, root, &names));
        let held = before == &after
            && after.sketch.is_some()
            && after.all_read
            && read.is_some_and(|read| reads.iter().all(|each| *each == read));
        let left: Vec<&String> = (names.iter()).filter(|name| !ran.contains(name)).collect();
        json!({
            "at_s": now_s(),
            "orbe": this_orbe(),
            "read": read,
            "sketch": after.sketch,
            "tests": after.tests,
            "not_run": left,
            "held": held,
        })
    }
}

/// Whether this orbe wrote `run`, the part of a record [`Started::ended`] gave. Another one may
/// judge apart, and may count what a result rests on in another way.
pub(crate) fn by_this_orbe(run: &Value) -> bool {
    run["orbe"] == this_orbe().as_str()
}

/// What changed since `run`, the part of a record [`Started::ended`] wrote, beside what the
/// scene's reader reads. `watched` gets each file it read that no folder of the scene holds.
pub(crate) fn changed_beside(
    scene: &Path,
    root: &Path,
    run: &Value,
    watched: &mut Vec<PathBuf>,
) -> Vec<&'static str> {
    let names: Vec<String> = (run["tests"].as_object().into_iter())
        .flat_map(|tests| tests.keys().cloned())
        .collect();
    let now = Beside::now(scene, root, &names);
    watched.extend(names.iter().map(|name| root.join(name)));
    watched.extend(now.compared);
    let mut changed = Vec::new();
    if now.sketch.is_none() || run["sketch"] != json!(now.sketch) {
        changed.push("the sketch");
    }
    if !now.all_read || run["tests"] != json!(now.tests) {
        changed.push("the tests");
    }
    changed
}

/// What a page is to show, and what to watch for the next change.
pub(crate) struct Look {
    pub(crate) message: TestedMessage,
    pub(crate) watched: Watched,
    /// Every file it rests on is in `watched`. Not so when the scene does not read, since the
    /// file that breaks it may be one no list names.
    pub(crate) sure: bool,
}

/// The files and folders a result rests on.
pub(crate) struct Watched {
    /// The folder of the scene, whose sketches count, and any that comes.
    folder: PathBuf,
    paths: BTreeSet<PathBuf>,
}

/// The size, the times and the place of each watched file, which move when one is written. They
/// say only when to read the files again, and never what a result is.
pub(crate) type Signature = Vec<(PathBuf, Option<[i64; 7]>)>;

impl Watched {
    pub(crate) fn signature(&self) -> Signature {
        let mut found = Signature::new();
        let sketches = sketch_folders(&self.folder).unwrap_or_default();
        for path in self.paths.iter().chain(&sketches) {
            found.push((path.clone(), stamp(path)));
            // A folder that stops reading part way still differs from one that reads.
            let _ = walk(path, "", &mut Vec::new(), &mut |_, file| {
                found.push((file.to_path_buf(), stamp(file)));
                Ok(())
            });
        }
        found
    }
}

/// What the file system says of `path` now, `None` when it says nothing.
fn stamp(path: &Path) -> Option<[i64; 7]> {
    let meta = fs::metadata(path).ok()?;
    Some([
        meta.dev().cast_signed(),
        meta.ino().cast_signed(),
        meta.size().cast_signed(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
    ])
}

/// The test result of `scene` as its files are now, for a session that opened it when they gave
/// it `opened`, as [`orbe_session::Live::read_hash`] says.
pub(crate) fn look(scene: &Path, opened: &str) -> Look {
    let kept = verdict::kept(scene);
    let folder = folder_of(scene);
    let mut paths: BTreeSet<PathBuf> = kept.watched.into_iter().collect();
    paths.extend([scene.to_path_buf(), folder.join("tests")]);
    let mut sure = true;
    let message = match kept.result {
        Ok((record, _)) if kept.read.as_deref() == Some(opened) => found(&record),
        Ok((record, _)) => {
            let mut message = TestedMessage::new(TestedState::OutOfDate, "out of date");
            message.at_s = record["run"]["at_s"].as_u64();
            message.why = Some(
                "The scene's files changed since this page opened it. Run `orbe open` to load them."
                    .to_string(),
            );
            message
        }
        Err(stale) => {
            sure = !matches!(stale, Stale::Unread(_));
            without(&stale)
        }
    };
    Look {
        message,
        watched: Watched {
            folder: folder.to_path_buf(),
            paths,
        },
        sure,
    }
}

/// The message for a scene whose record tells nothing of it now.
fn without(stale: &Stale) -> TestedMessage {
    let (state, label, why, at_s) = match stale {
        Stale::NoProject(_) => (TestedState::NoProject, "not kept", None, None),
        Stale::Never => (TestedState::Untested, "not run yet", None, None),
        Stale::Unread(message) => (
            TestedState::OutOfDate,
            "out of date",
            Some(format!("Nothing tells whether it still holds: {message}.")),
            None,
        ),
        Stale::Unfinished(at_s, failed) if failed.is_empty() => (
            TestedState::OutOfDate,
            "not finished",
            Some("The last `orbe test` still runs, or stopped before its end.".to_string()),
            *at_s,
        ),
        Stale::Unfinished(at_s, _) => (
            TestedState::OutOfDate,
            "not tested",
            Some("The last `orbe test` ended before it opened the scene.".to_string()),
            *at_s,
        ),
        Stale::Changed(at_s, what) => (
            TestedState::OutOfDate,
            "out of date",
            Some(match what.as_slice() {
                [] => "Something it rests on changed while the test ran.".to_string(),
                what => format!("Changed since the last test: {}.", what.join(", ")),
            }),
            *at_s,
        ),
    };
    let mut message = TestedMessage::new(state, label);
    message.why = why;
    message.at_s = at_s;
    if let Stale::Unfinished(_, failed) = stale {
        message.failed.clone_from(failed);
    }
    message
}

/// The message for a record that still holds, in the words of its verdict.
fn found(record: &Value) -> TestedMessage {
    let run = &record["run"];
    let texts = |list: &Value| -> Vec<String> {
        (list.as_array().into_iter().flatten())
            .filter_map(|text| text.as_str().map(str::to_string))
            .collect()
    };
    let parts =
        |list: &Value| -> Vec<TestedPart> { texts(list).iter().map(|name| part(name)).collect() };
    let findings = |list: &Value| -> Vec<TestedFinding> {
        (list.as_array().into_iter().flatten())
            .map(|each| TestedFinding {
                code: each["code"].as_str().unwrap_or_default().to_string(),
                message: each["message"].as_str().unwrap_or_default().to_string(),
                refs: parts(&each["refs"]),
            })
            .collect()
    };
    let serious = texts(&run["serious"]);
    let never_checked = parts(&run["never_checked"]);
    let not_run = texts(&run["not_run"]);
    let fully_checked = record["fully_checked"] == true;
    let (state, label) = if !serious.is_empty() {
        (TestedState::Problems, serious.join(", "))
    } else if !never_checked.is_empty() {
        let tops: BTreeSet<&str> = (never_checked.iter())
            .map(|part| part.r#ref.split('.').next().unwrap_or(&part.r#ref))
            .collect();
        let label = match (never_checked.as_slice(), tops.first()) {
            ([one], _) if !one.name.contains(' ') => format!("{} never checked", one.name),
            (_, Some(top)) if tops.len() == 1 => {
                format!("{} never checked", top.trim_start_matches('@'))
            }
            _ => format!("{} parts never checked", tops.len()),
        };
        (TestedState::Unchecked, label)
    } else if !fully_checked {
        (TestedState::Unchecked, "not fully checked".to_string())
    } else if !not_run.is_empty() {
        let all = run["tests"].as_object().map_or(0, serde_json::Map::len);
        let ran = all.saturating_sub(not_run.len());
        (TestedState::Unchecked, format!("{ran} of {all} tests run"))
    } else if record["clean"] == true {
        (TestedState::Clean, "clean".to_string())
    } else {
        (TestedState::Noted, texts(&run["counts"]).join(", "))
    };
    let mut message = TestedMessage::new(state, label);
    message.at_s = run["at_s"].as_u64();
    message.problems = findings(&record["problems"]);
    message.failed = texts(&run["failed"]);
    message.never_checked = never_checked;
    message.not_run = not_run;
    message.not_checked = texts(&run["not_checked"]);
    message.bench = findings(&record["bench"]);
    message.not_driven = parts(&record["undriven"]);
    message
}

/// `name` as the verdict writes it, with its ref: `ring (10 of its 16 outputs)` is `@ring`.
fn part(name: &str) -> TestedPart {
    let path = name.split(' ').next().unwrap_or(name);
    TestedPart {
        r#ref: format!("@{path}"),
        name: name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each file beside the scene that a result rests on, changed alone, changes what is kept,
    /// and one it does not rest on changes nothing.
    #[test]
    fn what_lies_beside_a_scene_is_told_apart_file_by_file() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        let write = |name: &str, text: &str| {
            fs::create_dir_all(at(name).parent().unwrap()).unwrap();
            fs::write(at(name), text).unwrap();
        };
        write("scene.jsonc", "{}");
        write("firmware/fade/fade.ino", "a");
        write("button/button.ino", "a");
        write("button/build/button.map", "a");
        write("notes/plan.txt", "a");
        write("tests/a.test", "open\nexpect @oled shows glass.png\n");
        write("tests/b.test", "open other.jsonc\n");
        write("tests/c.test", "no such command\n");
        write("glass.png", "a");
        fs::write(outside.path().join("lib.h"), "a").unwrap();
        std::os::unix::fs::symlink(outside.path(), at("button/lib")).unwrap();
        std::os::unix::fs::symlink(at("button"), at("button/loop")).unwrap();
        let now = || Beside::now(&at("scene.jsonc"), dir.path(), &[]);
        let before = now();
        assert!(before.sketch.is_some() && before.all_read);
        let tests: Vec<&String> = before.tests.keys().collect();
        assert_eq!(tests, ["tests/a.test", "tests/c.test"]);
        for (name, counts) in [
            ("firmware/fade/fade.ino", true),
            ("button/button.ino", true),
            ("button/lib/lib.h", true),
            ("tests/a.test", true),
            ("tests/c.test", true),
            ("glass.png", true),
            ("tests/b.test", false),
            ("button/build/button.map", false),
            ("notes/plan.txt", false),
        ] {
            let text = fs::read_to_string(at(name)).unwrap();
            fs::write(at(name), format!("{text}#")).unwrap();
            assert_eq!(now() != before, counts, "{name}");
            fs::write(at(name), text).unwrap();
            assert_eq!(now(), before, "{name}");
        }
    }
}
