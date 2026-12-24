//! What a live page shows of the last `orbe test` run. A run marks the record of each scene it
//! opens as unfinished before its first line and writes the verdict over the mark at its end, so
//! a run that never got there leaves no result. The record keeps what the run rests on by
//! content, and [`look`] compares that with what the files hold now. The verdict in
//! [`crate::verdict`] stays the one judge.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::thread::{self, JoinHandle};

use orbe_scene::Files;
use orbe_session::test::{self, Located, Report};
use orbe_session::viewer::{
    TestedFinding, TestedMessage, TestedOutcome, TestedPart, TestedState, TestedTest,
};
use serde_json::{Value, json};

use crate::project_file;
use crate::sources::{self, Doubts, Image, Scan, Stamp, Unknown};
use crate::verdict::{self, Stale};

/// The time now, in seconds since 1970.
#[expect(
    clippy::disallowed_methods,
    reason = "a page says how long ago a test ran, and no result reads it"
)]
fn now_s() -> u64 {
    (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH))
        .map_or(0, |now| now.as_secs())
}

/// The size and the time of the program file at `path`.
fn program(path: &Path) -> Option<(u64, u128)> {
    let meta = fs::metadata(path).ok()?;
    let built = meta.modified().ok();
    let built = built.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
    Some((meta.len(), built.map_or(0, |at| at.as_nanos())))
}

/// The program that runs: where its file is, and the size and the time of it.
struct Running {
    path: Option<PathBuf>,
    file: Option<(u64, u128)>,
}

/// The program as it was when this was first asked. A session asks as it starts, before anyone
/// can replace the file.
pub(crate) fn note_running() {
    running();
}

fn running() -> &'static Running {
    static RUNNING: OnceLock<Running> = OnceLock::new();
    RUNNING.get_or_init(|| {
        let path = std::env::current_exe().ok();
        // On Linux the link leads to the program that runs, even after an update replaced it.
        let file = if cfg!(target_os = "linux") {
            program(Path::new("/proc/self/exe"))
        } else {
            path.as_deref().and_then(program)
        };
        Running { path, file }
    })
}

/// Whether another orbe took the place of the one that runs, or its file is gone.
fn replaced() -> bool {
    let running = running();
    running.file.is_none() || running.path.as_deref().and_then(program) != running.file
}

/// This orbe: its version and the size and time of its program file, since two builds of one
/// version may judge apart. The same version installed again counts as another orbe, which
/// costs one more test and never keeps a result that no longer holds.
fn this_orbe() -> String {
    match running().file {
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

/// Each test of a scene with its hash, by its name in the record.
#[derive(Clone, Debug, PartialEq)]
struct Beside {
    tests: BTreeMap<String, String>,
    /// What each of them checks, as [`about`] reads it, for one that says so.
    about: BTreeMap<String, String>,
    /// Each file a test compares a screen with, and each scene one opens, there or not.
    named: Vec<PathBuf>,
    /// Every test read, so a change to one shows.
    all_read: bool,
}

impl Beside {
    /// As the files are now. The tests are those `orbe test` runs in the folder of `scene`, and
    /// each of `also`, by its path from the project's folder `root`. One whose scenes are all
    /// there, and all others, is left out.
    fn now(scene: &Path, root: &Path, also: &[String]) -> Beside {
        let folder = folder_of(scene);
        let mut beside = Beside {
            tests: BTreeMap::new(),
            about: BTreeMap::new(),
            named: Vec::new(),
            all_read: true,
        };
        let files = Files::disk();
        let listed = files.list_inside(&folder.join("tests"), folder);
        for path in listed.ok().flatten().unwrap_or_default() {
            // `orbe test` runs what is a file, and refuses a link that leads out by its name. An
            // editor's lock is a link that leads nowhere.
            let runs = || {
                let kind = files.reach_inside(&path, folder);
                matches!(kind, Ok(Some((orbe_scene::Kind::File, _)) | None))
            };
            if path.extension().is_some_and(|ext| ext == "test") && runs() {
                beside.add(verdict::from_root(root, &path), &path, scene);
            }
        }
        for name in also {
            if !beside.tests.contains_key(name) {
                beside.add(name.clone(), &root.join(name), scene);
            }
        }
        beside
    }

    /// Adds the test `name` at `path`, unless it is one of other scenes. Its hash is over its text
    /// and each file it compares a screen with.
    fn add(&mut self, name: String, path: &Path, scene: &Path) {
        let files = Files::disk();
        let folder = folder_of(scene);
        let Ok(Some(text)) = files.read_to_string_inside(path, folder) else {
            self.all_read = false;
            return;
        };
        let named = test::named(&files, &text, folder);
        self.named.extend(named.scenes.iter().cloned());
        let real = scene.canonicalize().ok();
        let other = |opened: &PathBuf| opened.canonicalize().is_ok_and(|at| Some(at) != real);
        if !named.scenes.is_empty() && named.scenes.iter().all(other) {
            return;
        }
        if let Some(about) = about(&text) {
            self.about.insert(name.clone(), about);
        }
        let mut hashed = vec![("test".to_string(), text.into_bytes())];
        for file in named.files {
            let bytes = files.read_inside(&file, folder).ok().flatten();
            let shown = file.strip_prefix(folder).unwrap_or(&file);
            hashed.push((shown.display().to_string(), bytes.unwrap_or_default()));
            self.named.push(file);
        }
        let hash = orbe_scene::hash_files(
            (hashed.iter()).map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
        );
        self.tests.insert(name, hash);
    }
}

/// The most characters of a test's comment a page shows.
const MOST_ABOUT: usize = 200;

/// What the test `text` checks: its first comment line, with the lines after it when its sentence
/// runs on. A full stop inside brackets ends no sentence.
fn about(text: &str) -> Option<String> {
    let comment = |line: &'_ str| -> Option<String> {
        let said = line.trim_start().strip_prefix('#')?;
        Some(said.trim_start_matches('#').trim().to_string())
    };
    let mut said = String::new();
    let lines = (text.lines().map(comment))
        .skip_while(|line| line.as_ref().is_none_or(String::is_empty))
        .map_while(|line| line.filter(|line| !line.is_empty()));
    for line in lines {
        if !said.is_empty() {
            said.push(' ');
        }
        said.push_str(&line);
        let mut depth = 0;
        let mut chars = said.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                '.' | '!' | '?'
                    if depth <= 0 && chars.peek().is_none_or(|(_, next)| *next == ' ') =>
                {
                    said.truncate(at + 1);
                    return Some(said);
                }
                _ => {}
            }
        }
        if let Some((end, _)) = said.char_indices().nth(MOST_ABOUT) {
            let end = said[..end].rfind(' ').unwrap_or(end);
            said.truncate(end);
            said.push('…');
            return Some(said);
        }
    }
    (!said.is_empty()).then_some(said)
}

/// The scenes a run is about to open, each by its real path.
#[derive(Clone, Debug, Default)]
pub(crate) struct Started {
    scenes: BTreeMap<PathBuf, Before>,
}

/// What lay beside a scene before the first test ran, and the project's folder.
#[derive(Clone, Debug)]
struct Before {
    root: PathBuf,
    beside: Beside,
    /// The sources of the scene, unless they do not read.
    sources: Option<Scan>,
}

/// Reads the sources of `scene` on a thread of its own, since a folder may hold thousands.
fn read_beside(scene: &Path) -> JoinHandle<Option<Scan>> {
    let folder = folder_of(scene).to_path_buf();
    thread::spawn(move || Scan::of(&folder, None).ok())
}

/// What a run leaves of a scene beside its verdict.
pub(crate) struct Ended {
    /// The part of the record that says what the run rested on.
    pub(crate) run: Value,
    /// Each image that is older than its sketch.
    pub(crate) older: Vec<String>,
}

/// Notes what the run of `files` rests on, and then marks the record of each scene they open as
/// unfinished. A test that opens none that is there counts for `scene.jsonc`. All of it is read
/// before the mark, so an edit after the mark always shows as one made during the run. A scene
/// outside a project keeps no record, so it gets no mark.
pub(crate) fn start(files: &[Located]) -> Started {
    orbe_scene::as_command(|| {
        let mut opened: BTreeMap<PathBuf, (PathBuf, Vec<String>)> = BTreeMap::new();
        for located in files {
            let Ok(Some(text)) = located.read(&Files::disk()) else {
                continue;
            };
            let mut scenes = test::named(&Files::disk(), &text, &located.root).scenes;
            if !scenes.iter().any(|scene| scene.exists()) {
                scenes.push(located.root.join("scene.jsonc"));
            }
            for scene in scenes {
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
        let reading: Vec<_> = (opened.into_iter())
            .map(|(real, (root, names))| (read_beside(&real), real, root, names))
            .collect();
        let scenes = (reading.into_iter())
            .map(|(sources, real, root, names)| {
                let beside = Beside::now(&real, &root, &names);
                let sources = sources.join().ok().flatten();
                let before = Before {
                    root,
                    beside,
                    sources,
                };
                (real, before)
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
        for (scene, before) in &self.scenes {
            verdict::keep(
                &before.root,
                scene,
                &verdict::unfinished(json!({ "at_s": now_s() })),
            );
        }
    }

    /// Writes the record of each scene no test of the ended run opened: how each of its tests
    /// failed, and what that rests on.
    pub(crate) fn unopened(&self, reports: &[Report]) {
        let opened: BTreeSet<PathBuf> = (reports.iter().flat_map(|report| &report.seen))
            .filter_map(|seen| Path::new(&seen.scene).canonicalize().ok())
            .collect();
        for (scene, before) in (self.scenes.iter()).filter(|(scene, _)| !opened.contains(*scene)) {
            let named = |report: &Report| verdict::from_root(&before.root, &report.file);
            let failed: Vec<Value> = (reports.iter().filter(|report| !report.passed()))
                .map(|report| (named(report), report))
                .filter(|(name, _)| before.beside.tests.contains_key(name))
                .map(|(name, report)| {
                    let mut result = verdict::result(&name, report);
                    result["about"] = json!(before.beside.about.get(&name));
                    result
                })
                .collect();
            if failed.is_empty() {
                continue;
            }
            let ran: Vec<String> = reports.iter().map(named).collect();
            let mut run = before.run(&before.beside, &ran);
            run["results"] = json!(failed);
            run["read"] = json!(verdict::read_now(scene).0);
            verdict::keep(&before.root, scene, &verdict::unfinished(run));
        }
    }

    /// Whether the run counts the test `name` among those of `scene`.
    pub(crate) fn counts(&self, scene: &Path, name: &str) -> bool {
        let real = scene.canonicalize().ok();
        (real.and_then(|real| self.scenes.get(&real)))
            .is_some_and(|before| before.beside.tests.contains_key(name))
    }

    /// What the record of `scene` keeps of the run beside its verdict. `ran` names every test
    /// of the run, `images` is what its parts run, `read` is what its files hold now, and
    /// `reads` what each run of it got from them, as [`orbe_scene::Netlist::read_hash`] gives
    /// both. `held` says nothing it rests on changed while the tests ran.
    pub(crate) fn ended(
        &self,
        scene: &Path,
        ran: &[String],
        images: &[Image],
        read: Option<&str>,
        reads: &[&str],
    ) -> Ended {
        let real = scene.canonicalize().ok();
        let Some((real, before)) = real.and_then(|real| self.scenes.get_key_value(&real)) else {
            let run = json!({ "at_s": now_s(), "held": false });
            let older = Vec::new();
            return Ended { run, older };
        };
        let names: Vec<String> = before.beside.tests.keys().cloned().collect();
        let after = orbe_scene::as_command(|| Beside::now(real, &before.root, &names));
        let scan = Scan::of(folder_of(real), before.sources.as_ref()).ok();
        let hash = |scan: &Option<Scan>| Some(scan.as_ref()?.hash(images));
        let sketch = hash(&scan);
        let held = sketch.is_some()
            && hash(&before.sources) == sketch
            && before.beside == after
            && after.all_read
            && read.is_some_and(|read| reads.iter().all(|each| *each == read));
        let mut doubts = Doubts::default();
        if let Some(scan) = scan.filter(|_| held) {
            let mut memory = verdict::memory(&before.root, real);
            doubts = memory.doubts(folder_of(real), &scan, images);
            let known = memory.clone();
            memory.ran(&scan, images, &doubts);
            if memory != known {
                verdict::remember(&before.root, real, &memory);
            }
        }
        let mut run = before.run(&after, ran);
        run["read"] = json!(read);
        run["sketch"] = json!(sketch);
        run["doubts"] = json!(doubts);
        run["held"] = json!(held);
        let older = doubts.older;
        Ended { run, older }
    }
}

impl Before {
    /// The part of a record that says when the run ended, by which orbe, the tests of the scene
    /// as `beside` has them, and which of them are not among `ran`.
    fn run(&self, beside: &Beside, ran: &[String]) -> Value {
        let left = self.beside.tests.keys().filter(|name| !ran.contains(name));
        json!({
            "at_s": now_s(),
            "orbe": this_orbe(),
            "tests": beside.tests,
            "about": beside.about,
            "not_run": left.collect::<Vec<_>>(),
        })
    }
}

/// Whether this orbe wrote `run`, the part of a record [`Started::ended`] gave. Another one may
/// judge apart, and may count what a result rests on in another way.
pub(crate) fn by_this_orbe(run: &Value) -> bool {
    run["orbe"] == this_orbe().as_str()
}

/// Whether the tests of `scene` are what `run`, the part of a record [`Started`] wrote, has.
/// `watched` gets each file it read that no folder of the scene holds.
pub(crate) fn same_tests(
    scene: &Path,
    root: &Path,
    run: &Value,
    watched: &mut Vec<PathBuf>,
) -> bool {
    let names: Vec<String> = (run["tests"].as_object().into_iter())
        .flat_map(|tests| tests.keys().cloned())
        .collect();
    let now = Beside::now(scene, root, &names);
    watched.extend(names.iter().map(|name| root.join(name)));
    watched.extend(now.named);
    now.all_read && run["tests"] == json!(now.tests)
}

/// The hash of the sources of the `images` of `scene`, `None` when one does not read, and which
/// of the images may not come from them. `watched` is as for [`same_tests`]. `None` when the
/// scene's folder holds too many files to look for its sources.
pub(crate) fn sketch_now(
    scene: &Path,
    root: &Path,
    images: &[Image],
    watched: &mut Vec<PathBuf>,
) -> Option<(Option<String>, Doubts)> {
    let scan = match Scan::of(folder_of(scene), None) {
        Err(Unknown::TooMany) => return None,
        Err(Unknown::Unread) => return Some((None, Doubts::default())),
        Ok(scan) => scan,
    };
    let doubts = verdict::memory(root, scene).doubts(folder_of(scene), &scan, images);
    let hash = scan.hash(images);
    watched.extend(scan.outside);
    Some((Some(hash), doubts))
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
    /// The folder of the scene, whose sources count, and any that comes.
    folder: PathBuf,
    paths: BTreeSet<PathBuf>,
}

/// The stamp of each watched file. They say only when to read the files again, and never what a
/// result is.
pub(crate) type Signature = Vec<(PathBuf, Option<Stamp>)>;

impl Watched {
    pub(crate) fn signature(&self) -> Signature {
        let mut found = sources::stamps(&self.folder);
        for path in &self.paths {
            stamp_below(path, &mut found);
        }
        found
    }
}

/// Adds the stamp of `path` and of all in it, when it is a folder. A folder that stops reading
/// part way still differs from one that reads.
fn stamp_below(path: &Path, found: &mut Signature) {
    found.push((path.to_path_buf(), sources::stamp(path)));
    for entry in fs::read_dir(path).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            stamp_below(&entry.path(), found);
        } else {
            found.push((entry.path(), sources::stamp(&entry.path())));
        }
    }
}

/// The test result of `scene` as its files are now, for a session that opened it when they gave
/// it `opened`, as [`orbe_session::Live::read_hash`] says.
pub(crate) fn look(scene: &Path, opened: &str) -> Look {
    let kept = verdict::kept(scene);
    let folder = folder_of(scene);
    let mut paths: BTreeSet<PathBuf> = kept.watched.into_iter().collect();
    paths.extend([scene.to_path_buf(), folder.join("tests")]);
    paths.extend(running().path.clone());
    let same = kept.read.as_deref().is_none_or(|read| read == opened);
    let mut message = match &kept.result {
        Ok(_) | Err(Stale::Changed(..) | Stale::Unbuilt(..)) if replaced() => out_of_date(
            "orbe itself changed after this page opened.",
            "Run `orbe close` and `orbe open` to start the new one, then `orbe test`.",
        ),
        Ok((record, _)) if same => found(record),
        Ok(_) => out_of_date(
            "The scene's files changed since this page opened it.",
            "Run `orbe open` to load them.",
        ),
        Err(stale) => without(stale, same),
    };
    message.at_s = match &kept.result {
        Ok((record, _)) => record["run"]["at_s"].as_u64(),
        Err(stale) => stale.at_s(),
    };
    Look {
        message,
        watched: Watched {
            folder: folder.to_path_buf(),
            paths,
        },
        sure: kept.sure,
    }
}

fn out_of_date(why: &str, next: &str) -> TestedMessage {
    let mut message = TestedMessage::new(TestedState::OutOfDate, "changed since the test");
    message.why = Some(why.to_string());
    message.next = Some(next.to_string());
    message
}

/// The message for a scene whose record tells nothing of it now. `same` says the page opened the
/// scene as its files are now, when a record says what they are.
fn without(stale: &Stale, same: bool) -> TestedMessage {
    let test = if same {
        "Run `orbe test`."
    } else {
        "Run `orbe open` to load the change, then `orbe test`."
    };
    match stale {
        Stale::NoProject(_) => TestedMessage::new(TestedState::NoProject, "not kept"),
        Stale::Never => {
            let mut message = TestedMessage::new(TestedState::Untested, "not tested yet");
            message.next = Some("Ask your agent to run `orbe test`.".to_string());
            message
        }
        Stale::Unread(why) => out_of_date(
            &format!("Nothing tells whether it still holds: {why}."),
            "Fix that, then run `orbe test`.",
        ),
        Stale::Unfinished(_) => {
            let mut message = out_of_date(
                "`orbe test` is running now, or was stopped before its end.",
                "If none is running, run `orbe test`.",
            );
            message.label = "test not finished".to_string();
            message
        }
        Stale::Unopened(record) => found(record),
        Stale::Changed(_, what, older) => out_of_date(
            &match what.as_slice() {
                [] => "Something it rests on changed while the test ran.".to_string(),
                what => format!("Changed since the last test: {}.", what.join(", ")),
            },
            &if older.is_empty() {
                test.to_string()
            } else {
                build_next(older)
            },
        ),
        Stale::Unbuilt(_, images) => out_of_date(
            &format!(
                "The sketch is newer than the program {}, which the last test ran.",
                images_text(images)
            ),
            &build_next(images),
        ),
        Stale::TooMany(_) => out_of_date(
            &format!(
                "Nothing tells whether the sketch changed: {}.",
                too_many_text()
            ),
            "Take away the link to the large folder, or give the scene a folder of its own. Then run `orbe test`.",
        ),
    }
}

/// `images` as a sentence names them.
pub(crate) fn images_text(images: &[String]) -> String {
    let named: Vec<String> = images.iter().map(|image| format!("`{image}`")).collect();
    let named: Vec<&str> = named.iter().map(String::as_str).collect();
    orbe_session::verdict::listed(&named, "and")
}

/// How to have `images` written again. PlatformIO leaves one that comes out the same as it was,
/// so nothing tells that it was built, unless it is gone before.
pub(crate) fn build_text(images: &[String]) -> String {
    let left = |image: &&String| Path::new(image).iter().any(|name| name == ".pio");
    let left: Vec<String> = images.iter().filter(left).cloned().collect();
    match left.as_slice() {
        [] => "Build the sketch".to_string(),
        left => format!("Delete {} and build the sketch again", images_text(left)),
    }
}

/// The next step after `images` are built. A build writes them again, so the page holds old ones.
fn build_next(images: &[String]) -> String {
    let build = build_text(images);
    format!("{build}, then run `orbe open` and `orbe test`.")
}

/// Why orbe did not look for the sources of a scene.
pub(crate) fn too_many_text() -> String {
    let most = sources::MOST_ENTRIES / 1000;
    format!("the scene's folder holds more than {most},000 files, with what its links lead to")
}

/// Each text of `list`.
fn texts(list: &Value) -> Vec<String> {
    (list.as_array().into_iter().flatten())
        .filter_map(|text| text.as_str().map(str::to_string))
        .collect()
}

fn parts(list: &Value) -> Vec<TestedPart> {
    texts(list).iter().map(|name| part(name)).collect()
}

/// Each warning of `list`, as the verdict keeps it.
fn findings(list: &Value) -> Vec<TestedFinding> {
    (list.as_array().into_iter().flatten())
        .map(|each| TestedFinding {
            code: each["code"].as_str().unwrap_or_default().to_string(),
            message: each["message"].as_str().unwrap_or_default().to_string(),
            refs: parts(&each["refs"]),
            why: None,
        })
        .collect()
}

/// The test `result` tells of, which [`verdict::result`] wrote, with those of `problems` it lists.
fn ran(result: &Value, problems: &[TestedFinding]) -> TestedTest {
    let text = |key: &str| result[key].as_str().map(str::to_string);
    let listed = (result["problems"].as_array().into_iter().flatten())
        .filter_map(|at| problems.get(usize::try_from(at.as_u64()?).ok()?).cloned());
    TestedTest {
        file: text("file").unwrap_or_default(),
        about: text("about"),
        outcome: match result["outcome"].as_str() {
            Some("passed") => TestedOutcome::Passed,
            Some("timed_out") => TestedOutcome::TimedOut,
            Some("stopped") => TestedOutcome::Stopped,
            _ => TestedOutcome::Failed,
        },
        line: result["line"].as_u64(),
        command: text("command"),
        reason: text("reason"),
        problems: listed.collect(),
    }
}

/// How the tests that ran read beside the project's name when one of them did not pass: by the
/// tests that failed, or by the `problems` when every line of every test passed.
fn failed_text(results: &[Value], problems: usize) -> Option<String> {
    let count = |outcome: &str| (results.iter().filter(|r| r["outcome"] == outcome)).count();
    let (failed, found, timed_out) = (count("failed"), count("problem"), count("timed_out"));
    let how = match (failed, timed_out) {
        (0, 0) if found == 0 => return None,
        (0, 0) if problems == 1 => return Some("1 problem".to_string()),
        (0, 0) => return Some(format!("{problems} problems")),
        (0, _) if found == 0 => "timed out",
        _ => "failed",
    };
    Some(match results.len() {
        1 => format!("1 test {how}"),
        all => format!("{} of {all} tests {how}", failed + found + timed_out),
    })
}

/// The message for a record that still holds.
fn found(record: &Value) -> TestedMessage {
    let run = &record["run"];
    let not_run = texts(&run["not_run"]);
    // What a test left out reads is not known.
    let never_checked = match not_run.as_slice() {
        [] => parts(&run["never_checked"]),
        _ => Vec::new(),
    };
    let results = run["results"].as_array().map_or(&[][..], Vec::as_slice);
    let problems = findings(&record["problems"]);
    let close = texts(&run["doubts"]["close"]);
    let (state, label) = if let Some(failed) = failed_text(results, problems.len()) {
        (TestedState::Problems, failed)
    } else if !not_run.is_empty() {
        let ran = results.len();
        let all = ran + not_run.len();
        (TestedState::Unchecked, format!("{ran} of {all} tests run"))
    } else if let Some(first) = never_checked.first() {
        let label = match (never_checked.len(), first.name.split_once(' ')) {
            (1, None) => format!("{} not checked", first.name),
            (1, Some((part, _))) => format!("part of {part} not checked"),
            (count, _) => format!("{count} parts not checked"),
        };
        (TestedState::Unchecked, label)
    } else if record["fully_checked"] != true {
        (TestedState::Unchecked, "not fully checked".to_string())
    } else if record["clean"] == true && close.is_empty() {
        (TestedState::Clean, "tested".to_string())
    } else {
        (TestedState::Noted, "tested, with notes".to_string())
    };
    let mut message = TestedMessage::new(state, label);
    message.tests = results.iter().map(|each| ran(each, &problems)).collect();
    message.tests.extend(not_run.into_iter().map(|file| {
        let about = run["about"][&file].as_str().map(str::to_string);
        TestedTest::not_run(file, about)
    }));
    message.never_checked = never_checked;
    message.not_checked = texts(&run["not_checked"]);
    message.bench = findings(&record["bench"]);
    // What a part accepts by its design is no choice of the maker's, and it leaves a build clean.
    message.accepted = (record["accepted"].as_array().into_iter().flatten())
        .filter(|each| each["by"] == "scene")
        .map(|each| TestedFinding {
            code: each["text"].as_str().unwrap_or_default().to_string(),
            message: match findings(&each["seen"]).as_slice() {
                [] => "Raised by no test.".to_string(),
                [first] => first.message.clone(),
                [first, rest @ ..] => format!("{}, and {} more", first.message, rest.len()),
            },
            refs: parts(&each["refs"]),
            why: each["why"].as_str().map(str::to_string),
        })
        .collect();
    if !close.is_empty() {
        message.why = Some(format!(
            "The sketch and the program {} are only seconds apart, so the test may have run an older sketch.",
            images_text(&close)
        ));
        message.next = Some(build_next(&close).replace("`orbe test`.", "`orbe test` to be sure."));
    } else if state == TestedState::Noted && message.bench.is_empty() && message.accepted.is_empty()
    {
        // The card has no list for the rest, such as a warning a test expects or an edited part.
        let line = record["lines"][0].as_str().unwrap_or_default();
        message.why = Some(format!("`orbe test` ended with: {line}."));
    }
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

    /// A build tool that leaves an image that comes out the same untouched never ends a sketch
    /// that reads not built, so the one next step takes the image away first.
    #[test]
    fn the_next_step_for_an_image_of_platformio_deletes_it() {
        let next = |images: &[&str]| {
            let images = images.iter().map(ToString::to_string).collect();
            without(&Stale::Unbuilt(None, images), true).next.unwrap()
        };
        assert_eq!(
            next(&["build/a.ino.hex"]),
            "Build the sketch, then run `orbe open` and `orbe test`."
        );
        assert_eq!(
            next(&["build/a.ino.hex", ".pio/build/uno/firmware.hex"]),
            "Delete `.pio/build/uno/firmware.hex` and build the sketch again, then run `orbe open` and `orbe test`."
        );
    }

    #[test]
    fn a_test_says_what_it_checks_by_the_first_sentence_of_its_first_comment() {
        for (text, says) in [
            ("open\nexpect @led1 lit\n", None),
            ("open # not a comment line\n#\n", None),
            ("# Lights the LED.\nopen\n", Some("Lights the LED.")),
            ("#\n## Lights the LED\n\n# later\n", Some("Lights the LED")),
            (
                "# Draws a frame,\n# and a circle. Then it stops.\nopen\n",
                Some("Draws a frame, and a circle."),
            ),
            (
                "# TMP36 (Rev. H): 0.75 V at 25 C.\n",
                Some("TMP36 (Rev. H): 0.75 V at 25 C."),
            ),
        ] {
            assert_eq!(about(text).as_deref(), says, "{text}");
        }
        let long = about(&format!("# {}\n", "word ".repeat(100))).unwrap();
        assert!(long.ends_with("word…") && long.chars().count() <= MOST_ABOUT);
    }

    #[test]
    fn the_word_counts_the_tests_that_did_not_pass() {
        let text = |outcomes: &[&str], problems| {
            let results: Vec<Value> = (outcomes.iter())
                .map(|outcome| json!({ "outcome": outcome }))
                .collect();
            failed_text(&results, problems)
        };
        assert_eq!(text(&["passed", "stopped"], 0), None);
        for (outcomes, problems, says) in [
            (&["failed"][..], 0, "1 test failed"),
            (&["timed_out"], 0, "1 test timed out"),
            (&["failed", "passed", "passed"], 0, "1 of 3 tests failed"),
            (&["timed_out", "passed"], 0, "1 of 2 tests timed out"),
            (&["failed", "problem", "passed"], 2, "2 of 3 tests failed"),
            (&["problem", "passed"], 1, "1 problem"),
            (&["problem", "problem"], 3, "3 problems"),
        ] {
            assert_eq!(text(outcomes, problems).as_deref(), Some(says));
        }
    }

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
        write("other.jsonc", "{}");
        write("tests/b.test", "open other.jsonc\n");
        write("tests/c.test", "no such command\n");
        write("tests/d.test", "open gone.jsonc\nopen other.jsonc\n");
        write("glass.png", "a");
        fs::write(outside.path().join("lib.h"), "a").unwrap();
        std::os::unix::fs::symlink(outside.path(), at("button/lib")).unwrap();
        std::os::unix::fs::symlink(at("button"), at("button/loop")).unwrap();
        // The lock an editor holds while a test is open in it.
        std::os::unix::fs::symlink("someone@here.1", at("tests/.#a.test")).unwrap();
        let hex = at("build/firmware.hex");
        let images = sources::images(std::iter::once(sources::ImageFile {
            site: "nano.firmware",
            shown: "build/firmware.hex",
            path: &hex,
            bytes: b"",
        }));
        let now = || {
            let beside = Beside::now(&at("scene.jsonc"), dir.path(), &[]);
            assert!(beside.all_read);
            let scan = Scan::of(dir.path(), None).unwrap();
            (scan.hash(&images), beside.tests)
        };
        let before = now();
        let tests: Vec<&String> = before.1.keys().collect();
        assert_eq!(tests, ["tests/a.test", "tests/c.test", "tests/d.test"]);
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
