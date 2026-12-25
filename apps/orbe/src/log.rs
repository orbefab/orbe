//! The log of what orbe did in a project, kept only when a person asked for it. `orbe log on`
//! keeps it for one project, and `ORBE_LOG=1` for every one. Nothing here is ever sent.
//!
//! Each command passes through here once: [`begin`] writes its entry before it runs, [`said`]
//! takes every text on its way out of [`crate::out`], and [`end`] writes the answer. A killed
//! command so leaves an entry with no end. A session's process adds one entry for each thing a
//! person does on its page.
//!
//! The log is the folder `.orbe/log/` of the project:
//!
//! - `on` is the project's switch. It holds what the file is on this disk, so a copy of it is off.
//! - `entries/000001.json` is one entry. Each is a file of its own, whose number the file system
//!   gives to one process only, so commands that run at once never mix or lose one.
//! - `files/` holds each content once, named by its hash: the scenes, the part files, the tests
//!   and the sketch as they were, and each list of them that an entry names in `files`.
//!
//! A command that runs outside a project keeps its entry in orbe's config folder, until a project
//! is made in the folder it ran in.
//!
//! [`secrets`] says what is hidden before anything is written. No fault of the log changes what
//! a command prints or its exit code.

mod secrets;
mod show;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use rustix::process::{Resource, getrlimit};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::{count, project_file, sources, verdict};
use secrets::Secrets;
pub(crate) use show::log;

/// Past this many bytes the oldest entries go. A long day with an agent takes some 10 MB, most
/// of it pictures, so this holds weeks, and a project folder still copies in a moment.
const MOST_BYTES: u64 = 100_000_000;

/// Past this many entries the oldest go too, since each command lists them.
const MOST_ENTRIES: usize = 10_000;

/// How often a command looks at the size, in entries.
const LOOK_EVERY: u64 = 16;

/// A larger file is kept by its name and size.
const MOST_FILE: u64 = 1_000_000;

/// Whether `ORBE_LOG` keeps a log on this whole computer.
fn everywhere() -> bool {
    count::is_set(&|key| std::env::var_os(key), "ORBE_LOG")
}

/// A folder that holds a log.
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
fn project(start: &Path) -> Option<Folder> {
    let marked =
        |dir: &&Path| dir.join(project_file::NAME).is_file() || dir.join(".orbe/log").is_dir();
    let scene = |dir: &&Path| dir.join("scene.jsonc").is_file();
    let found = start.ancestors().find(marked);
    let found = found.or_else(|| start.ancestors().find(scene));
    found.map(Folder::of_project)
}

/// What the file `path` is on this disk. A copy, a clone or an unpacked archive makes another
/// one, and a folder that moves keeps it.
fn identity(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    let born = meta.created().unwrap_or(SystemTime::UNIX_EPOCH);
    let born = born.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_nanos();
    (meta.is_file()).then(|| format!("{}-{born}", meta.ino()))
}

impl Folder {
    fn of_project(root: &Path) -> Folder {
        Folder {
            dir: root.join(".orbe").join("log"),
            home: root.to_path_buf(),
            own: true,
        }
    }

    /// The log of `start`, a real path to a folder: its project's, or the one that waits in
    /// orbe's config folder for a project.
    fn of(start: &Path) -> Option<Folder> {
        project(start).or_else(|| Folder::waiting(start))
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

    /// Whether the project's own switch is on.
    fn is_on(&self) -> bool {
        let switch = self.dir.join("on");
        self.own && fs::read_to_string(&switch).is_ok_and(|is| Some(is) == identity(&switch))
    }

    /// Whether a command here is kept.
    fn keeps(&self) -> bool {
        everywhere() || self.is_on()
    }

    fn turn_on(&self) -> io::Result<()> {
        self.make()?;
        let path = self.dir.join("on");
        let _ = fs::remove_file(&path);
        create(&path, b"")?;
        fs::write(&path, identity(&path).unwrap_or_default())
    }

    /// Makes the folders. Only their owner may open them.
    fn make(&self) -> io::Result<()> {
        // The write past such a limit would end the command.
        let limit = getrlimit(Resource::Fsize);
        if limit.current.is_some() {
            return Err(io::Error::other("a limit on the size of files is set"));
        }
        let dirs = ["", "entries", "files"].map(|dir| self.dir.join(dir));
        // Refused first, since a project from elsewhere may hold a link that leads out of it.
        let above = self.dir.parent().unwrap_or(&self.dir);
        if let Some(link) = (dirs.iter().map(PathBuf::as_path).chain([above]))
            .find(|dir| self.own && fs::read_link(dir).is_ok())
        {
            let text = format!("{} is a link", link.display());
            return Err(io::Error::other(text));
        }
        if self.own {
            verdict::own_folder(&self.home, above)?;
        }
        let mut make = DirBuilder::new();
        make.recursive(true).mode(0o700);
        dirs.iter().try_for_each(|dir| make.create(dir))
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
        create(&written, entry.to_string().as_bytes())?;
        fs::rename(&written, path)
    }

    /// Keeps `bytes`, the content of the file `of`, once, and gives the name of the copy.
    fn keep(&self, bytes: &[u8], of: &str) -> io::Result<String> {
        let kind = Path::new(of).extension().unwrap_or_default();
        let name = format!("{}.{}", hash(bytes), kind.to_string_lossy());
        let path = self.dir.join("files").join(&name);
        // A date of now tells `trim` that a command is about to name it.
        let known = OpenOptions::new().append(true).open(&path);
        if (known.and_then(|file| file.set_modified(now()))).is_err() {
            // Under its name only once whole, since the next command takes it as it is.
            let part = path.with_extension(format!("{}.tmp", std::process::id()));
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

    /// What the list `name` says of each file, by its path from the project's folder.
    fn list(&self, name: &str) -> BTreeMap<String, Value> {
        (self.file(name))
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default()
    }

    /// Each file in the folder `dir` of the log, with what the file system says of it.
    fn stored(&self, dir: &str) -> Vec<(PathBuf, fs::Metadata)> {
        let files = fs::read_dir(self.dir.join(dir)).into_iter().flatten();
        (files.flatten())
            .filter_map(|file| Some((file.path(), file.metadata().ok()?)))
            .collect()
    }

    /// How many bytes the log takes.
    fn bytes(&self) -> u64 {
        let files = ["entries", "files"].map(|dir| self.stored(dir));
        files.iter().flatten().map(|(_, meta)| meta.len()).sum()
    }

    /// Each name in `files/` that `entry` rests on.
    fn rests_on(&self, entry: &Value) -> Vec<String> {
        let list = entry["files"].as_str();
        let files = list.map(|list| self.list(list)).unwrap_or_default();
        let pictures = entry["pictures"].as_array().into_iter().flatten();
        let kept = (files.values().chain(pictures)).map(|one| one["kept"].as_str());
        kept.chain([list]).flatten().map(String::from).collect()
    }

    /// Takes the oldest tenth of the entries away, and the files only they name, for as long as
    /// the log is past its limit. The newest entry stays, however large.
    fn trim(&self, most_bytes: u64, most_entries: usize) {
        let mut numbers = self.numbers();
        while numbers.len() > 1 && (numbers.len() > most_entries || self.bytes() > most_bytes) {
            let gone = numbers.drain(..numbers.len().div_ceil(10));
            gone.for_each(|number| drop(fs::remove_file(self.path(number))));
            let left = numbers.iter().filter_map(|number| self.read(*number));
            let used: BTreeSet<String> = left.flat_map(|entry| self.rests_on(&entry)).collect();
            for (path, meta) in self.stored("files") {
                // A command that runs now may be about to name a young one.
                let written = meta.modified().ok();
                let age = written.and_then(|written| written.elapsed().ok());
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                if age.is_some_and(|age| age > YOUNG) && !used.contains(name.as_ref()) {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }

    /// Takes over each command that ran in this very folder before it had a project.
    fn take_waiting(&self) {
        let waiting = Folder::waiting(&self.home).filter(|from| self.own && from.dir.is_dir());
        let Some(from) = waiting else { return };
        for number in from.numbers() {
            let Some(entry) = from.read(number).filter(|entry| !is_running(entry)) else {
                continue;
            };
            // Of the commands that run at once, one gets to move it.
            let (path, taken) = (from.path(number), from.path(number).with_extension("taken"));
            if fs::rename(&path, &taken).is_ok() {
                let _ = match self.add(&entry) {
                    Ok(_) => fs::remove_file(&taken),
                    Err(_) => fs::rename(&taken, &path),
                };
            }
        }
        if from.numbers().is_empty() {
            let _ = fs::remove_dir_all(&from.dir);
        }
    }
}

/// How long a file that no entry names stays.
const YOUNG: Duration = Duration::from_secs(60);

fn at_ms(entry: &Value) -> u64 {
    entry["at_ms"].as_u64().unwrap_or(0)
}

/// Whether the command of `entry` still runs.
fn is_running(entry: &Value) -> bool {
    let pid = (entry["pid"].as_u64()).and_then(|pid| u32::try_from(pid).ok());
    entry["ms"].is_null() && pid.is_some_and(crate::live::pid_alive)
}

/// The first 16 hex digits of the SHA-256 of `bytes`.
fn hash(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    (digest[..8].iter())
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

/// A file of the project: its path, its bytes, and what it says when it is a text to keep.
type Found = (String, u64, Option<String>);

/// The project's files as they are now. A folder with no project, such as a home folder, is not
/// looked through.
fn look(folder: &Folder) -> Vec<Found> {
    if !folder.own {
        return Vec::new();
    }
    let text = |name: &str, bytes: u64| {
        let read = (bytes <= MOST_FILE).then(|| fs::read(folder.home.join(name)).ok())??;
        (!read.contains(&0)).then(|| String::from_utf8_lossy(&read).into_owned())
    };
    (sources::Folder::of(&folder.home).sizes())
        .map(|(name, bytes)| (name.clone(), bytes, text(name, bytes)))
        .collect()
}

/// Keeps `files` with their passwords hidden, and each image a scene names by its size and
/// hash. Gives the name of the list.
fn keep_files(folder: &Folder, files: &[Found], secrets: &Secrets) -> io::Result<String> {
    let mut list = Map::new();
    for (name, bytes, text) in files {
        let mut kept = json!({ "bytes": bytes });
        if let Some(text) = text {
            kept["kept"] = json!(folder.keep(secrets.hide(text).as_bytes(), name)?);
        }
        list.insert(secrets.hide(name), kept);
        if !name.ends_with(".jsonc") || name.starts_with("parts/") {
            continue;
        }
        let above = Path::new(name).parent().unwrap_or(Path::new(""));
        let words = text.iter().flat_map(|text| text.split('"'));
        for image in words.filter(|word| word.contains('.')) {
            let shown = above.join(image).display().to_string();
            if files.iter().all(|(name, ..)| *name != shown)
                && let Ok(bytes) = fs::read(folder.home.join(&shown))
            {
                let image = json!({ "bytes": bytes.len(), "hash": hash(&bytes) });
                list.insert(secrets.hide(&shown), image);
            }
        }
    }
    folder.keep(Value::Object(list).to_string().as_bytes(), "list.json")
}

/// The command this process runs, while a log keeps it.
struct Running {
    folder: Folder,
    number: u64,
    entry: Value,
    secrets: Secrets,
    /// Each text of the answer, and whether it went to stderr.
    answer: Vec<(bool, String)>,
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
fn log_for(words: &[String], cwd: &Path) -> Option<Folder> {
    let named = words.iter().filter_map(|word| {
        let path = cwd.join(word).canonicalize().ok()?;
        project(if path.is_dir() { &path } else { path.parent()? })
    });
    named.chain(Folder::of(cwd)).find(Folder::keeps)
}

/// Writes the entry of the command `args`, as typed, before it runs. `orbe log` itself and a
/// session's process have none.
pub(crate) fn begin(args: &[OsString]) {
    let words = args.iter().skip(1).map(|word| word.to_string_lossy());
    let words: Vec<String> = words.map(String::from).collect();
    let command = words.iter().find(|word| !word.starts_with('-'));
    if command.is_some_and(|name| name == "log" || name == "daemon") {
        return;
    }
    let Ok(cwd) = std::env::current_dir().and_then(|dir| dir.canonicalize()) else {
        return;
    };
    let Some(folder) = log_for(&words, &cwd) else {
        return;
    };
    let at_ms = now_ms();
    let files = look(&folder);
    let mut secrets = Secrets::of(&files);
    let typed = words.iter().map(|word| orbe_scene::shell_word(word));
    secrets.learn(&typed.collect::<Vec<_>>().join(" "));
    let mut entry = json!({
        "kind": "command",
        "at_ms": at_ms,
        "pid": std::process::id(),
        "orbe": crate::VERSION,
        "cwd": secrets.hide(&cwd.display().to_string()),
        "words": words.iter().map(|word| secrets.hide(word)).collect::<Vec<_>>(),
        "pictures": [],
    });
    let written = folder.make().and_then(|()| {
        folder.take_waiting();
        if !files.is_empty() {
            entry["files"] = json!(keep_files(&folder, &files, &secrets)?);
        }
        folder.add(&entry)
    });
    match written {
        Ok(number) => {
            *running() = Some(Running {
                folder,
                number,
                entry,
                secrets,
                answer: Vec::new(),
            });
        }
        Err(error) => unwritten(&error),
    }
}

#[expect(clippy::disallowed_methods, reason = "a log says when a command ran")]
fn now() -> SystemTime {
    SystemTime::now()
}

/// The wall time in ms from 1970-01-01.
pub(crate) fn now_ms() -> u64 {
    let since = now().duration_since(SystemTime::UNIX_EPOCH);
    since.map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0))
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
    let written = match to_stderr {
        true => io::stderr().write_all(text.as_bytes()),
        false => io::stdout().write_all(text.as_bytes()),
    };
    if let Err(error) = written {
        assert!(
            error.kind() == io::ErrorKind::BrokenPipe,
            "failed printing: {error}"
        );
        gone.store(true, Ordering::Relaxed);
    }
}

/// Keeps the picture the command wrote to `path`, which is part of its answer.
pub(crate) fn picture(path: &Path) {
    if let Some(running) = running().as_mut().filter(|running| running.folder.keeps())
        && let Ok(bytes) = fs::read(path)
    {
        let name = path.display().to_string();
        let kept = running.folder.keep(&bytes, &name).ok();
        let picture = json!({ "file": running.secrets.hide(&name), "kept": kept });
        if let Some(pictures) = running.entry["pictures"].as_array_mut() {
            pictures.push(picture);
        }
    }
}

/// Writes the end of the command that runs, with the exit code `code` and its whole answer.
/// Gives the code the process ends with, which is 0 when a reader went away.
pub(crate) fn end(code: u8) -> u8 {
    let Some(mut running) = running().take() else {
        return code;
    };
    let (folder, secrets, mut entry) = (running.folder, &mut running.secrets, running.entry);
    (running.answer.iter()).for_each(|(_, text)| secrets.learn(text));
    let answer = running.answer.iter().map(|(to_stderr, text)| {
        json!({ if *to_stderr { "stderr" } else { "stdout" }: secrets.hide(text) })
    });
    entry["ms"] = json!(now_ms().saturating_sub(at_ms(&entry)));
    entry["exit"] = json!(code);
    entry["answer"] = answer.collect();
    // Someone may have turned the log off, or deleted it, while the command ran.
    let kept = (folder.keeps()).then(|| folder.replace(running.number, &entry));
    match kept {
        Some(Err(error)) if error.kind() != io::ErrorKind::NotFound => unwritten(&error),
        _ if running.number.is_multiple_of(LOOK_EVERY) => folder.trim(MOST_BYTES, MOST_ENTRIES),
        _ => {}
    }
    if GONE.iter().any(|gone| gone.load(Ordering::Relaxed)) {
        return 0;
    }
    code
}

/// Whether a log keeps what a person does on the page of `scene`, a real path.
pub(crate) fn keeps_page(scene: &Path) -> bool {
    (scene.parent().and_then(Folder::of)).is_some_and(|folder| folder.keeps())
}

/// Writes what a person did on the page of `scene`, once it ended.
pub(crate) fn page(scene: &Path, entry: &Value) {
    let folder = scene.parent().and_then(Folder::of).filter(Folder::keeps);
    let written = folder.map(|folder| folder.make().and_then(|()| folder.add(entry)));
    if let Some(Err(error)) = written {
        unwritten(&error);
    }
}

/// Turns on the log of the project in `root`.
#[cfg(test)]
pub(crate) fn turn_on(root: &Path) {
    Folder::of_project(root).turn_on().unwrap();
}

/// Past the limit the oldest entries go with the files only they name, and the newest stays
/// however large it is.
#[test]
fn past_its_limit_the_log_drops_the_oldest() {
    let dir = tempfile::tempdir().unwrap();
    let folder = Folder::of_project(dir.path());
    folder.make().unwrap();
    for n in 0..20 {
        let kept = ["shared".into(), format!("{n:01000}")].map(|text| {
            let name = folder.keep(text.as_bytes(), "a.txt").unwrap();
            json!({ "kept": name })
        });
        let list = json!({ "a": kept[0], "b": kept[1] }).to_string();
        let list = folder.keep(list.as_bytes(), "a.json").unwrap();
        folder.add(&json!({ "files": list })).unwrap();
    }
    for (path, _) in folder.stored("files") {
        let file = OpenOptions::new().append(true).open(path).unwrap();
        file.set_modified(now() - 2 * YOUNG).unwrap();
    }
    let young = folder.keep(b"of a command that runs", "a.txt").unwrap();
    folder.trim(12_000, 1_000);
    let left = folder.numbers();
    assert!((5..15).contains(&left.len()), "{left:?}");
    assert_eq!(left.last(), Some(&20));
    assert_eq!(folder.stored("files").len(), 2 * left.len() + 2);
    assert!(folder.file(&young).is_some());
    for entry in left.iter().map(|number| folder.read(*number).unwrap()) {
        let names = folder.rests_on(&entry);
        assert!(names.len() == 3 && names.iter().all(|name| folder.file(name).is_some()));
    }
    folder.trim(10, 1_000);
    assert_eq!(folder.numbers(), [20]);
    assert_eq!(folder.add(&json!({})).unwrap(), 21, "no number twice");
}
