//! The log of what orbe did in a project, kept only when a person asked for it. `orbe log on`
//! keeps it for one project, and `ORBE_LOG=1` for every one. Nothing here is ever sent.
//!
//! Each command passes through here once: [`begin`] writes its entry before it runs, [`said`]
//! takes every text on its way out of [`crate::out`], and [`end`] writes the answer. A killed
//! command so leaves an entry with no end. A session's process adds what a person does on its
//! page, one entry for each gesture.
//!
//! The log is the folder `.orbe/log/` of the project:
//!
//! - `on` is the project's switch.
//! - `entries/000001.json` is one entry. Each is a file of its own, whose number the file system
//!   gives to one process only, so commands that run at once never mix or lose one.
//! - `files/` holds each content once, named by its hash: the scenes, the part files, the tests
//!   and the sketch as they were, and each list of them that an entry names in `files`.
//!
//! A command that runs outside a project keeps its entry in orbe's config folder. The first
//! command in the project below takes it over.
//!
//! [`secrets`] says what is hidden before anything is written. No fault of the log changes what
//! a command prints or its exit code.

mod secrets;
mod show;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::{count, project_file, sources, verdict};
use secrets::Secrets;
pub(crate) use show::{log, switch};

/// Past this many bytes the oldest entries go. A long day with an agent takes some 10 MB, most
/// of it pictures, so this holds weeks, and a project folder still copies in a moment.
const MOST_BYTES: u64 = 100_000_000;

/// Past this many entries the oldest go too, since each command lists them.
const MOST_ENTRIES: usize = 10_000;

/// A log past its limit goes down to this share of it, so the next commands find room.
const KEEP: f64 = 0.9;

/// How often a command looks at the size, in entries. One that wrote much looks too.
const LOOK_EVERY: u64 = 16;
const MUCH: usize = 1_000_000;

/// The most bytes of files one entry keeps, and the most of one file. Past them it keeps the
/// name and the size.
const MOST_FILES: usize = 10_000_000;
const MOST_FILE: usize = 1_000_000;

/// How long ago a command outside a project may have run for the project to take it over.
const BEFORE: Duration = Duration::from_secs(24 * 60 * 60);

/// Whether `ORBE_LOG` keeps a log on this whole computer.
pub(crate) fn everywhere() -> bool {
    count::is_set(&|key| std::env::var_os(key), "ORBE_LOG")
}

/// A folder that holds a log.
#[derive(Clone, Debug, PartialEq)]
struct Folder {
    /// The log itself.
    dir: PathBuf,
    /// The folder it tells of: the project's, or where the command ran outside one.
    home: PathBuf,
    /// It is in the project, and not in orbe's config folder.
    own: bool,
}

/// The project `start` is in: the nearest folder above it with an `orbe.jsonc` or a log of its
/// own, else the nearest with a `scene.jsonc`.
fn project(start: &Path) -> Option<PathBuf> {
    let marked =
        |dir: &&Path| dir.join(project_file::NAME).is_file() || dir.join(".orbe/log").is_dir();
    let scene = |dir: &&Path| dir.join("scene.jsonc").is_file();
    let found = start.ancestors().find(marked);
    found
        .or_else(|| start.ancestors().find(scene))
        .map(Path::to_path_buf)
}

/// Whether the project's own switch is on. A checkout gives a file that others may read, so a
/// switch someone committed counts for nothing.
fn is_on(root: &Path) -> bool {
    let switch = fs::symlink_metadata(root.join(".orbe/log/on"));
    switch.is_ok_and(|meta| meta.is_file() && meta.mode() & 0o077 == 0)
}

impl Folder {
    fn of_project(root: PathBuf) -> Folder {
        Folder {
            dir: root.join(".orbe").join("log"),
            home: root,
            own: true,
        }
    }

    /// The log of `start`, a real path to a folder: its project's, or the one that waits in
    /// orbe's config folder for a project.
    fn of(start: &Path) -> Option<Folder> {
        match project(start) {
            Some(root) => Some(Folder::of_project(root)),
            None => Folder::waiting(start),
        }
    }

    /// The log in orbe's config folder that keeps what runs in `home` until it has a project.
    fn waiting(home: &Path) -> Option<Folder> {
        let config = count::config_folder(&|key| std::env::var_os(key))?;
        let name = home.file_name().unwrap_or_default().to_string_lossy();
        let hash = hash(home.as_os_str().as_encoded_bytes());
        Some(Folder {
            dir: config.join("log").join(format!("{name}-{hash}")),
            home: home.to_path_buf(),
            own: false,
        })
    }

    /// Whether a command here is kept.
    fn keeps(&self, everywhere: bool) -> bool {
        everywhere || (self.own && is_on(&self.home))
    }

    /// Makes the folders. Only their owner may open them.
    fn make(&self) -> io::Result<()> {
        let dirs = [self.dir.join("entries"), self.dir.join("files")];
        // Refused first, since a project from elsewhere may hold a link that leads out of it.
        let above = self.dir.parent().filter(|_| self.own);
        for dir in above
            .into_iter()
            .chain([self.dir.as_path(), &dirs[0], &dirs[1]])
        {
            if fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_symlink()) {
                let text = format!("{} is a link", dir.display());
                return Err(io::Error::other(text));
            }
        }
        if self.own && !dirs[0].is_dir() {
            verdict::own_folder(&self.home)?;
        }
        for dir in [&self.dir, &dirs[0], &dirs[1]] {
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        Ok(())
    }

    /// Held while an entry and its files are written, so that no other command takes the files
    /// away as ones no entry names. A log that is busy for half a second is written without it.
    fn held(&self) -> Option<File> {
        let lock = self.lock()?;
        for _ in 0..50 {
            if lock.try_lock_shared().is_ok() {
                return Some(lock);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }

    fn lock(&self) -> Option<File> {
        let mut open = OpenOptions::new();
        open.write(true).create(true).truncate(false).mode(0o600);
        open.open(self.dir.join("lock")).ok()
    }

    /// The number of each entry, in order.
    fn numbers(&self) -> Vec<u64> {
        let entries = fs::read_dir(self.dir.join("entries"));
        let mut numbers: Vec<u64> = (entries.into_iter().flatten().flatten())
            .filter_map(|entry| {
                let name = entry.file_name();
                name.to_str()?.strip_suffix(".json")?.parse().ok()
            })
            .collect();
        numbers.sort_unstable();
        numbers
    }

    fn path(&self, number: u64) -> PathBuf {
        self.dir.join("entries").join(format!("{number:06}.json"))
    }

    fn read(&self, number: u64) -> Option<Value> {
        serde_json::from_slice(&fs::read(self.path(number)).ok()?).ok()
    }

    /// Writes `entry` under the next free number, which it gives.
    fn add(&self, entry: &Value) -> io::Result<u64> {
        let mut number = self.numbers().last().map_or(1, |last| last + 1);
        loop {
            match create(&self.path(number), entry.to_string().as_bytes()) {
                Ok(()) => return Ok(number),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
                Err(error) => return Err(error),
            }
        }
    }

    /// Puts `entry` in the place of the one under `number`, whole or not at all.
    fn replace(&self, number: u64, entry: &Value) -> io::Result<()> {
        let path = self.path(number);
        let written = path.with_extension("tmp");
        let _ = fs::remove_file(&written);
        create(&written, entry.to_string().as_bytes())?;
        fs::rename(&written, path)
    }

    /// Keeps `bytes` once, and gives the name of the file that holds them. `kind` ends the name.
    fn keep(&self, bytes: &[u8], kind: &str) -> io::Result<String> {
        let name = format!("{}.{kind}", hash(bytes));
        let path = self.dir.join("files").join(&name);
        if !path.is_file() {
            // Under its name only once whole, since the next command takes it as it is.
            let part = path.with_extension(format!("{}.tmp", std::process::id()));
            let _ = fs::remove_file(&part);
            create(&part, bytes)?;
            fs::rename(&part, &path)?;
        }
        Ok(name)
    }

    fn file(&self, name: &str) -> Option<Vec<u8>> {
        // The name comes from an entry, and it is only ever a name.
        let name = Path::new(name).file_name()?;
        fs::read(self.dir.join("files").join(name)).ok()
    }

    /// Each name in `files/` that `entry` rests on.
    fn rests_on(&self, entry: &Value) -> Vec<String> {
        let mut names = Vec::new();
        if let Some(list) = entry["files"].as_str() {
            names.push(list.to_string());
            names.extend(self.list(list).into_values().filter_map(|kept| kept.name));
        }
        let pictures = entry["pictures"].as_array().into_iter().flatten();
        names.extend(pictures.filter_map(|one| Some(one["kept"].as_str()?.to_string())));
        names
    }

    /// What the list `name` says of each file, by its path from the project's folder.
    fn list(&self, name: &str) -> BTreeMap<String, Kept> {
        let read = self
            .file(name)
            .and_then(|text| serde_json::from_slice(&text).ok());
        let Some(Value::Object(files)) = read else {
            return BTreeMap::new();
        };
        (files.into_iter())
            .map(|(path, kept)| {
                let text = |key: &str| kept[key].as_str().map(str::to_string);
                let kept = Kept {
                    name: text("kept"),
                    hash: text("hash"),
                    bytes: kept["bytes"].as_u64().unwrap_or(0),
                };
                (path, kept)
            })
            .collect()
    }

    /// Takes the oldest entries away while the log is past its limit, and every file no entry
    /// is left for. The newest entry stays, however large.
    fn trim(&self, most_bytes: u64, most_entries: usize) {
        let size = |path: &Path| fs::metadata(path).map_or(0, |meta| meta.len());
        let all = |dir: &str| -> Vec<(PathBuf, u64)> {
            let entries = fs::read_dir(self.dir.join(dir)).into_iter().flatten();
            (entries.flatten())
                .map(|entry| (entry.path(), entry.metadata().map_or(0, |meta| meta.len())))
                .collect()
        };
        let sum = |dir: &str| all(dir).iter().map(|(_, size)| size).sum::<u64>();
        if sum("files") + sum("entries") <= most_bytes && self.numbers().len() <= most_entries {
            return;
        }
        // Alone from here on, so no entry comes whose files are not looked at.
        let Some(_alone) = self.lock().filter(|lock| lock.try_lock().is_ok()) else {
            return;
        };
        let (numbers, files) = (self.numbers(), all("files"));
        let (bytes, entries) = (most_bytes as f64 * KEEP, most_entries as f64 * KEEP);
        let mut used: BTreeSet<String> = BTreeSet::new();
        let (mut total, mut first) = (0, 0);
        for (kept, number) in numbers.iter().rev().enumerate() {
            total += size(&self.path(*number));
            let rests_on = self.read(*number).map(|entry| self.rests_on(&entry));
            let rests_on = rests_on.unwrap_or_default();
            total += (rests_on.iter())
                .filter(|name| !used.contains(*name))
                .map(|name| size(&self.dir.join("files").join(name)))
                .sum::<u64>();
            if kept > 0 && (total as f64 > bytes || kept as f64 >= entries) {
                first = *number;
                break;
            }
            used.extend(rests_on);
        }
        for number in numbers.iter().take_while(|number| **number <= first) {
            let _ = fs::remove_file(self.path(*number));
            let _ = fs::remove_file(self.path(*number).with_extension("tmp"));
        }
        for (path, _) in files {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if !used.contains(name.as_ref()) {
                let _ = fs::remove_file(&path);
            }
        }
    }

    /// Takes over each command that ran before the project was there, in its folder or in one
    /// above it, in the last day.
    fn take_waiting(&self) {
        if !self.own {
            return;
        }
        let now = crate::tested::now();
        for from in self.home.ancestors().filter_map(Folder::waiting) {
            if !from.dir.is_dir() {
                continue;
            }
            // One command at a time takes them, and none while another writes there.
            let Some(_alone) = from.lock().filter(|lock| lock.try_lock().is_ok()) else {
                continue;
            };
            for number in from.numbers() {
                let Some(entry) = from.read(number) else {
                    continue;
                };
                let old = now.saturating_sub(BEFORE).as_millis() > u128::from(at_ms(&entry));
                if old || is_running(&entry) {
                    continue;
                }
                let kept = from.rests_on(&entry).iter().try_for_each(|name| {
                    let bytes = from.file(name).unwrap_or_default();
                    let kind = name.rsplit_once('.').map_or("", |(_, kind)| kind);
                    self.keep(&bytes, kind).map(drop)
                });
                if kept.is_ok() && self.add(&entry).is_ok() {
                    let _ = fs::remove_file(from.path(number));
                }
            }
            if from.numbers().is_empty() {
                let _ = fs::remove_dir_all(&from.dir);
            }
        }
    }
}

/// What an entry's list says of one file.
#[derive(Clone, Debug, PartialEq)]
struct Kept {
    /// Its name in `files/`. `None` for a built image, and for one too large.
    name: Option<String>,
    hash: Option<String>,
    bytes: u64,
}

fn at_ms(entry: &Value) -> u64 {
    entry["at_ms"].as_u64().unwrap_or(0)
}

/// Whether the command of `entry` still runs.
fn is_running(entry: &Value) -> bool {
    let pid = entry["pid"]
        .as_u64()
        .and_then(|pid| u32::try_from(pid).ok());
    entry["ms"].is_null() && pid.is_some_and(crate::live::pid_alive)
}

/// The first 16 hex digits of the SHA-256 of `bytes`.
fn hash(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Writes a file that is not there yet, for its owner alone. One written in part goes.
fn create(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut open = OpenOptions::new();
    let mut file = open.write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(bytes).inspect_err(|_| {
        let _ = fs::remove_file(path);
    })
}

/// The project's files as they are now, and the passwords in them. A folder with no project,
/// such as a home folder, is not looked through.
fn look(folder: &Folder) -> (Vec<(String, Vec<u8>)>, Secrets) {
    if !folder.own {
        return Default::default();
    }
    let files = sources::written(&folder.home).unwrap_or_default();
    let secrets = Secrets::of(&files);
    (files, secrets)
}

/// Keeps `files` with their passwords hidden, and each image a scene names by its size and
/// hash. Gives the name of the list.
fn keep_files(
    folder: &Folder,
    files: &[(String, Vec<u8>)],
    secrets: &Secrets,
) -> io::Result<String> {
    let mut list = Map::new();
    let mut room = MOST_FILES;
    for (name, bytes) in files {
        let mut kept = json!({ "bytes": bytes.len() });
        if bytes.len() <= MOST_FILE.min(room) {
            room -= bytes.len();
            let text = secrets.hide(&String::from_utf8_lossy(bytes));
            let kind = name.rsplit_once('.').map_or("txt", |(_, kind)| kind);
            let plain = kind.bytes().all(|byte| byte.is_ascii_alphanumeric());
            let kind = if plain { kind } else { "txt" };
            kept["kept"] = json!(folder.keep(text.as_bytes(), kind)?);
        }
        list.insert(secrets.hide(name), kept);
    }
    for (name, bytes) in files {
        if !name.ends_with(".jsonc") || name.starts_with("parts/") {
            continue;
        }
        let (above, text) = (Path::new(name).parent(), String::from_utf8_lossy(bytes));
        for image in text
            .split('"')
            .skip(1)
            .step_by(2)
            .filter(|text| text.contains('.'))
        {
            let path = above.unwrap_or(Path::new("")).join(image);
            let shown = path.display().to_string();
            if files.iter().any(|(name, _)| *name == shown) || !folder.home.join(&path).is_file() {
                continue;
            }
            let read = orbe_scene::as_command(|| orbe_scene::read_file(&folder.home.join(&path)));
            if let Ok(bytes) = read {
                let image = json!({ "bytes": bytes.len(), "hash": hash(&bytes) });
                list.insert(secrets.hide(&shown), image);
            }
        }
    }
    folder.keep(Value::Object(list).to_string().as_bytes(), "json")
}

/// A text of an answer, and whether it went to stderr.
type Said = (bool, String);

/// The command this process runs, while a log keeps it.
struct Running {
    folder: Folder,
    number: u64,
    entry: Value,
    words: Vec<String>,
    secrets: Secrets,
    began: Duration,
    answer: Vec<Said>,
    pictures: Vec<(PathBuf, Vec<u8>)>,
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

/// The reader of stdout, and of stderr, went away while a log kept the answer.
static GONE: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];

fn running() -> MutexGuard<'static, Option<Running>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Says on stderr, once in a process, that the log is short of something. A command goes on.
fn unwritten(error: &io::Error) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Ordering::Relaxed) {
        let text = format!("note: orbe could not write its log ({error})\n");
        let _ = io::stderr().write_all(orbe_registry::shown(&text).as_bytes());
    }
}

/// The log that keeps the command `words`: the first that is on, of the project of each file or
/// folder a word names and of the one it runs in.
fn log_for(words: &[String], cwd: &Path, everywhere: bool) -> Option<Folder> {
    let named = words.iter().filter_map(|word| {
        let path = cwd.join(word).canonicalize().ok()?;
        let dir = if path.is_dir() {
            path.as_path()
        } else {
            path.parent()?
        };
        project(dir).map(Folder::of_project)
    });
    (named.chain(Folder::of(cwd))).find(|folder| folder.keeps(everywhere))
}

/// Writes the entry of the command `args`, as typed, before it runs. `orbe log` itself and a
/// session's process have none.
pub(crate) fn begin(args: &[OsString]) {
    let words: Vec<String> = (args.iter().skip(1))
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    let command = words.iter().find(|word| !word.starts_with('-'));
    if command.is_some_and(|name| name == "log" || name == "daemon") {
        return;
    }
    let Ok(cwd) = std::env::current_dir().and_then(|dir| dir.canonicalize()) else {
        return;
    };
    let Some(folder) = log_for(&words, &cwd, everywhere()) else {
        return;
    };
    let began = crate::tested::now();
    let (files, mut secrets) = look(&folder);
    secrets.learn_words(&words);
    let mut entry = json!({
        "kind": "command",
        "at_ms": ms(began),
        "pid": std::process::id(),
        "orbe": crate::VERSION,
        "cwd": secrets.hide(&cwd.display().to_string()),
        "words": words.iter().map(|word| secrets.hide(word)).collect::<Vec<_>>(),
    });
    let mut write = || {
        folder.make()?;
        folder.take_waiting();
        let _held = folder.held();
        if !files.is_empty() {
            entry["files"] = json!(keep_files(&folder, &files, &secrets)?);
        }
        folder.add(&entry)
    };
    // A project's command may have just taken over the folder this one waits in.
    let written = write().or_else(|error| match error.kind() {
        io::ErrorKind::NotFound => write(),
        _ => Err(error),
    });
    match written {
        Ok(number) => {
            *running() = Some(Running {
                folder,
                number,
                entry,
                words,
                secrets,
                began,
                answer: Vec::new(),
                pictures: Vec::new(),
            });
        }
        Err(error) => unwritten(&error),
    }
}

fn ms(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

/// Whether a log keeps the command this process runs.
pub(crate) fn keeps() -> bool {
    running().is_some()
}

/// Adds `text` to the answer of the command that runs.
pub(crate) fn said(to_stderr: bool, text: &str) {
    if let Some(running) = running().as_mut() {
        match running.answer.last_mut() {
            Some((last, so_far)) if *last == to_stderr => so_far.push_str(text),
            _ => running.answer.push((to_stderr, text.to_string())),
        }
    }
}

/// Writes `text` to stdout or stderr. Without a log a closed pipe ends the command, as
/// `install_panic_hook` says. With one the command goes on, so the log has its whole answer.
pub(crate) fn write(to_stderr: bool, text: &str) {
    if !keeps() {
        if to_stderr {
            std::eprint!("{text}");
        } else {
            std::print!("{text}");
        }
        return;
    }
    let gone = &GONE[usize::from(to_stderr)];
    if gone.load(Ordering::Relaxed) {
        return;
    }
    let (written, name) = if to_stderr {
        (io::stderr().write_all(text.as_bytes()), "stderr")
    } else {
        (io::stdout().write_all(text.as_bytes()), "stdout")
    };
    match written {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {
            gone.store(true, Ordering::Relaxed);
        }
        Err(error) => panic!("failed printing to {name}: {error}"),
        Ok(()) => {}
    }
}

/// Keeps the picture the command wrote to `path`, which is part of its answer.
pub(crate) fn picture(path: &Path) {
    if keeps()
        && let Ok(bytes) = fs::read(path)
        && let Some(running) = running().as_mut()
    {
        running.pictures.push((path.to_path_buf(), bytes));
    }
}

/// Writes the end of the command that runs, with the exit code `code` and its whole answer.
/// Gives the code the process ends with, which is 0 when a reader went away.
pub(crate) fn end(code: u8) -> u8 {
    let Some(mut running) = running().take() else {
        return code;
    };
    let took = crate::tested::now().saturating_sub(running.began);
    // The command, or someone beside it, may have written a password meanwhile.
    let (_, now) = look(&running.folder);
    let mut secrets = std::mem::take(&mut running.secrets);
    secrets.join(now);
    running
        .answer
        .iter()
        .for_each(|(_, text)| secrets.learn(text));
    let answer = running.answer.iter().map(|(to_stderr, text)| {
        json!({ if *to_stderr { "stderr" } else { "stdout" }: secrets.hide(text) })
    });
    let mut entry = running.entry;
    entry["words"] = (running.words.iter())
        .map(|word| secrets.hide(word))
        .collect();
    entry["ms"] = json!(ms(took));
    entry["exit"] = json!(code);
    entry["answer"] = answer.collect();
    let folder = &running.folder;
    let written = (|| {
        let _held = folder.held();
        let mut pictures = Vec::new();
        for (path, bytes) in &running.pictures {
            let kind = path.extension().and_then(|kind| kind.to_str());
            let kept = folder.keep(bytes, kind.unwrap_or("png"))?;
            let file = secrets.hide(&path.display().to_string());
            pictures.push(json!({ "file": file, "kept": kept }));
        }
        if !pictures.is_empty() {
            entry["pictures"] = json!(pictures);
        }
        folder.replace(running.number, &entry)
    })();
    if let Err(error) = written {
        unwritten(&error);
    }
    let wrote = running
        .answer
        .iter()
        .map(|(_, text)| text.len())
        .sum::<usize>()
        + running
            .pictures
            .iter()
            .map(|(_, bytes)| bytes.len())
            .sum::<usize>();
    if running.number.is_multiple_of(LOOK_EVERY) || wrote > MUCH {
        folder.trim(MOST_BYTES, MOST_ENTRIES);
    }
    if GONE.iter().any(|gone| gone.load(Ordering::Relaxed)) {
        return 0;
    }
    code
}

/// Writes what a person does on a session's page. `at` is a gesture's own key, `scene` the open
/// scene, and `done` says it ended. It runs on a thread of the session, so the page never waits.
#[derive(Default)]
pub(crate) struct Page {
    open: BTreeMap<u64, (Folder, u64)>,
}

impl Page {
    pub(crate) fn write(&mut self, at: u64, scene: &Path, entry: &Value, done: bool) {
        let known = self.open.remove(&at);
        let folder = known.as_ref().map(|(folder, _)| folder.clone());
        let Some(folder) = folder.or_else(|| Folder::of(scene.parent()?)) else {
            return;
        };
        let (_, mut secrets) = look(&folder);
        secrets.learn(&entry.to_string());
        let entry = secrets.hide(&entry.to_string());
        let entry: Value = serde_json::from_str(&entry).unwrap_or_default();
        let written = folder.make().and_then(|()| match known {
            Some((_, number)) => folder.replace(number, &entry).map(|()| number),
            None => folder.add(&entry),
        });
        match written {
            Ok(number) if done => {
                if number.is_multiple_of(LOOK_EVERY) {
                    folder.trim(MOST_BYTES, MOST_ENTRIES);
                }
            }
            Ok(number) => drop(self.open.insert(at, (folder, number))),
            Err(error) => unwritten(&error),
        }
    }
}

/// Whether a log keeps what a person does on the page of `scene`, a real path.
pub(crate) fn keeps_page(scene: &Path) -> bool {
    let folder = scene.parent().and_then(Folder::of);
    folder.is_some_and(|folder| folder.keeps(everywhere()))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use super::Folder;

    /// Past the limit the oldest entries go with the files only they name, and the newest stays
    /// however large it is.
    #[test]
    fn past_its_limit_the_log_drops_the_oldest() {
        let dir = tempfile::tempdir().unwrap();
        let folder = Folder::of_project(dir.path().to_path_buf());
        folder.make().unwrap();
        let shared = folder.keep(b"shared", "txt").unwrap();
        for n in 0..20 {
            let own = folder.keep(format!("{n:01000}").as_bytes(), "txt").unwrap();
            let list =
                json!({ "a": { "bytes": 6, "kept": shared }, "b": { "bytes": 1000, "kept": own } });
            let list = folder.keep(list.to_string().as_bytes(), "json").unwrap();
            folder
                .add(&json!({ "kind": "command", "files": list }))
                .unwrap();
        }
        folder.trim(1_000_000, 1_000);
        assert_eq!(folder.numbers().len(), 20);

        folder.trim(12_000, 1_000);
        let left = folder.numbers();
        assert!(
            (5..15).contains(&left.len()) && left.last() == Some(&20),
            "{left:?}"
        );
        let files = fs::read_dir(folder.dir.join("files")).unwrap().count();
        assert_eq!(files, 2 * left.len() + 1);
        for number in left {
            let entry = folder.read(number).unwrap();
            assert!(
                folder
                    .rests_on(&entry)
                    .iter()
                    .all(|name| folder.file(name).is_some())
            );
        }

        folder.trim(1_000_000, 4);
        assert_eq!(folder.numbers(), [17, 18, 19, 20]);
        folder.trim(10, 4);
        assert_eq!(folder.numbers(), [20]);
        // A number is not given twice.
        assert_eq!(folder.add(&json!({})).unwrap(), 21);
    }
}
