//! The files a scene's sketch is built from, and which of their contents each image came from.
//! orbe never compiles, so a source edited after the image was built changes nothing a run
//! shows. The image alone cannot tell, so a project keeps in `.orbe/sketch/` what the sources
//! held when `orbe test` last ran each image, or when `orbe add` wrote it with its Block. For
//! any other image only the dates tell.
//!
//! A source counts by its kind, anywhere in the scene's folder, and so does a file one of them
//! includes by its path. An editor's and git's own files are none of those kinds.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsString;
use std::fs::{self, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What names C, C++, assembly and Arduino sources and headers, in lower case.
const KINDS: [&str; 20] = [
    "ino", "pde", "c", "cc", "cpp", "cxx", "c++", "h", "hh", "hpp", "hxx", "h++", "inc", "inl",
    "ipp", "tpp", "s", "asm", "ld", "cmake",
];

/// The files that steer a build, by their whole name.
const STEERS: [&str; 12] = [
    "platformio.ini",
    "sketch.yaml",
    "sketch.yml",
    "library.properties",
    "library.json",
    "CMakeLists.txt",
    "Makefile",
    "makefile",
    "sdkconfig",
    "sdkconfig.defaults",
    "idf_component.yml",
    "Kconfig.projbuild",
];

/// Whether a file named `name` is a source or steers a build. A hidden file is neither, since
/// no build reads one and editors and systems keep their own there.
fn counts(name: &str) -> bool {
    if name.starts_with('.') {
        return false;
    }
    let kind = name.rsplit_once('.').map(|(_, kind)| kind);
    kind.is_some_and(|kind| KINDS.contains(&kind.to_ascii_lowercase().as_str()))
        || STEERS.contains(&name)
        || (name.starts_with("partitions") && kind == Some("csv"))
}

/// Whether a folder named `name` holds no source of the person's: what a build writes, a
/// package folder, or a hidden one, such as `.git`, `.pio` and `.orbe`. `top` says it is in the
/// scene's own folder, where `parts/` holds orbe's parts.
fn skipped(name: &str, top: bool) -> bool {
    name.starts_with('.') || name == "build" || name == "node_modules" || (top && name == "parts")
}

/// The size, the times and the place of a file, which move when it is written.
pub(crate) type Stamp = [i64; 7];

/// What the file system says of `path` now, `None` when it says nothing.
pub(crate) fn stamp(path: &Path) -> Option<Stamp> {
    fs::metadata(path).ok().map(|meta| stamp_of(&meta))
}

fn stamp_of(meta: &Metadata) -> Stamp {
    [
        meta.dev().cast_signed(),
        meta.ino().cast_signed(),
        meta.size().cast_signed(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
    ]
}

/// When the file was last written, in ns since 1970. A copy that keeps dates keeps it.
fn written_ns(stamp: &Stamp) -> i128 {
    i128::from(stamp[3]) * SECOND_NS + i128::from(stamp[4])
}

/// When the file was last written or put in place, in ns since 1970. Unlike the time a program
/// may set, this one always moves.
fn moved_ns(stamp: &Stamp) -> i128 {
    i128::from(stamp[5]) * SECOND_NS + i128::from(stamp[6])
}

const SECOND_NS: i128 = 1_000_000_000;

/// A source on the disk.
struct Found {
    /// Its path from the scene's folder.
    name: String,
    /// Its real path.
    path: PathBuf,
}

/// How many files and folders [`list`] looks at, so a link to a whole disk costs a fraction of
/// a second. The largest libraries hold a few thousand.
pub(crate) const MOST_ENTRIES: usize = 50_000;

/// Why the sources of a scene are not known.
#[derive(Debug, PartialEq)]
pub(crate) enum Unknown {
    /// The scene's folder holds more than [`MOST_ENTRIES`], with what its links lead to.
    TooMany,
    /// The folder does not read, or a file went while it was read.
    Unread,
}

impl From<io::Error> for Unknown {
    fn from(_: io::Error) -> Unknown {
        Unknown::Unread
    }
}

/// Every source in the scene's `folder`, a real path, in the order of their names. A folder
/// with an `orbe.jsonc` of its own is another project, and a link to a folder that holds the
/// scene leads to no library. `closed` gets each folder no one may list, which the compiler
/// cannot read either.
fn list(folder: &Path, closed: &mut Vec<String>) -> Result<Vec<Found>, Unknown> {
    let mut found = Vec::new();
    let mut room = MOST_ENTRIES;
    // A folder is read once, by whichever link leads to it first, so a link to one above ends.
    let mut seen = BTreeSet::new();
    let mut left = vec![(String::new(), folder.to_path_buf())];
    while let Some((prefix, dir)) = left.pop() {
        let top = prefix.is_empty();
        let opened = fs::metadata(&dir).and_then(|place| Ok((place, fs::read_dir(&dir)?)));
        let (place, entries) = match opened {
            Ok(opened) => opened,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied && !top => {
                closed.push(prefix);
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        if !seen.insert((place.dev(), place.ino())) {
            continue;
        }
        let entries = entries.take(room + 1).collect::<io::Result<Vec<_>>>()?;
        room = room.checked_sub(entries.len()).ok_or(Unknown::TooMany)?;
        if !top && (entries.iter()).any(|entry| entry.file_name() == crate::project_file::NAME) {
            continue;
        }
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let mut kind = entry.file_type()?;
            let mut path = entry.path();
            if kind.is_symlink() {
                if name.starts_with('.') {
                    continue;
                }
                // A link that leads nowhere holds nothing to read.
                let Ok(real) = path.canonicalize() else {
                    continue;
                };
                if folder.starts_with(&real) {
                    continue;
                }
                kind = fs::metadata(&real)?.file_type();
                path = real;
            }
            let shown = format!("{prefix}{name}");
            if kind.is_dir() {
                if !skipped(&name, top) {
                    left.push((format!("{shown}/"), path));
                }
            } else if counts(&name) {
                found.push(Found { name: shown, path });
            }
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// The stamp of every source in the scene's `folder`, for a page to see one move.
pub(crate) fn stamps(folder: &Path) -> Vec<(PathBuf, Option<Stamp>)> {
    let real = folder.canonicalize().map_err(Unknown::from);
    let found = real.and_then(|folder| list(&folder, &mut Vec::new()));
    (found.unwrap_or_default().into_iter())
        .map(|found| {
            let stamp = stamp(&found.path);
            (found.path, stamp)
        })
        .collect()
}

/// `path` with each `.` and `..` taken away. Its folders are real, so each `..` is the one above.
fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// Each file `text` includes, as the line writes it. A name in `<...>` is one the compiler looks
/// for among its libraries, so it counts only when it leads up from the file.
fn includes(text: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    for line in text.split(|byte| *byte == b'\n') {
        let line = line.trim_ascii_start();
        let Some(rest) = line.strip_prefix(b"#") else {
            continue;
        };
        let Some(rest) = rest.trim_ascii_start().strip_prefix(b"include") else {
            continue;
        };
        let rest = rest.trim_ascii_start();
        let (close, up) = match rest.first() {
            Some(b'"') => (b'"', false),
            Some(b'<') => (b'>', true),
            _ => continue,
        };
        let rest = &rest[1..];
        let Some(end) = rest.iter().position(|byte| *byte == close) else {
            continue;
        };
        let name = String::from_utf8_lossy(&rest[..end]).into_owned();
        if !name.is_empty() && (!up || name.starts_with("../")) && !found.contains(&name) {
            found.push(name);
        }
    }
    found
}

/// What one source holds.
#[derive(Clone, Debug, Default, PartialEq)]
struct Held {
    /// The start of its SHA-256, or [`unread`]'s words.
    hash: String,
    stamp: Stamp,
    /// Each file it includes, as [`includes`] gives it.
    includes: Vec<String>,
    /// Each of those that is a source here, by name.
    to: Vec<String>,
}

/// Every source of a scene's folder and every file they include, as they are now.
#[derive(Clone, Debug, Default)]
pub(crate) struct Scan {
    /// Each folder with an `.ino` of its own name in it, which is how the Arduino tools name a
    /// sketch, and that name. The scene's own folder is the empty path.
    sketches: BTreeMap<String, String>,
    files: BTreeMap<String, Held>,
    closed: Vec<String>,
    /// Each file outside those [`list`] gives that a source includes, there or not.
    pub(crate) outside: Vec<PathBuf>,
}

/// The files of a sketch by name, each with the start of its hash.
pub(crate) type Sketch = BTreeMap<String, String>;

impl Scan {
    /// Reads the sources of the scene in `folder`. One whose stamp is as in `before`, a scan of
    /// this run, is not read again, since 90 MB of libraries take half a second.
    pub(crate) fn of(folder: &Path, before: Option<&Scan>) -> Result<Scan, Unknown> {
        let folder = folder.canonicalize()?;
        let mut scan = Scan::default();
        let listed = list(&folder, &mut scan.closed)?;
        // By the text of the path, since a path compares name by name, which adds up here.
        let mut names: BTreeMap<OsString, String> = (listed.iter())
            .map(|found| (found.path.clone().into_os_string(), found.name.clone()))
            .collect();
        let mut left = VecDeque::from(listed);
        while let Some(found) = left.pop_front() {
            let known = before.and_then(|scan| scan.files.get(&found.name));
            let mut held = match known.filter(|held| stamp(&found.path) == Some(held.stamp)) {
                Some(held) => held.clone(),
                None => read(&found.path)?,
            };
            held.to.clear();
            let dir = found.path.parent().unwrap_or(&folder);
            for name in &held.includes {
                let target = plain(&dir.join(name));
                if let Some(name) = names.get(target.as_os_str()) {
                    held.to.push(name.clone());
                    continue;
                }
                // The compiler looks for it among its libraries when it is not here.
                let real = target.canonicalize().ok().filter(|real| real.is_file());
                if real.is_some() || name.contains("..") || !counts(name) {
                    scan.outside.push(target);
                }
                let Some(path) = real else {
                    continue;
                };
                // A link gives a file a second name, and it is read under its own.
                if let Some(name) = names.get(path.as_os_str()) {
                    held.to.push(name.clone());
                    continue;
                }
                let name = crate::verdict::from_folder(&folder, &path.to_string_lossy());
                held.to.push(name.clone());
                names.insert(path.clone().into_os_string(), name.clone());
                left.push_back(Found { name, path });
            }
            scan.files.insert(found.name, held);
        }
        let own = folder.file_name().unwrap_or_default().to_string_lossy();
        for name in scan.files.keys() {
            let (dir, file) = name.rsplit_once('/').unwrap_or(("", name));
            let last = match dir {
                "" => &own,
                dir => dir.rsplit_once('/').map_or(dir, |(_, last)| last),
            };
            if file.strip_suffix(".ino") == Some(last) {
                scan.sketches.insert(dir.to_string(), last.to_string());
            }
        }
        scan.outside.sort();
        scan.outside.dedup();
        Ok(scan)
    }

    /// The sketch whose folder holds the source `name`, the nearest one above it.
    fn sketch_of(&self, name: &str) -> Option<&str> {
        let mut dir = name;
        while !dir.is_empty() {
            dir = dir.rsplit_once('/').map_or("", |(above, _)| above);
            if let Some(sketch) = self.sketches.get(dir) {
                return Some(sketch);
            }
        }
        None
    }

    /// The sources `image` is built from. The Arduino tools name an image after its sketch, so
    /// when that sketch is here, another sketch's folder is not among them, unless a source of
    /// this one includes a file in it. Otherwise every source counts.
    fn of_image(&self, image: &Image) -> BTreeMap<&str, &Held> {
        let own = |name: &str| (image.sketches.iter()).any(|sketch| sketch == name);
        let known = self.sketches.values().any(|sketch| own(sketch));
        let mut left: Vec<&str> = (self.files.keys())
            .filter(|name| !name.starts_with("../"))
            .filter(|name| !known || self.sketch_of(name).is_none_or(own))
            .map(String::as_str)
            .collect();
        let mut sources = BTreeMap::new();
        while let Some(name) = left.pop() {
            let Some((name, held)) = self.files.get_key_value(name) else {
                continue;
            };
            if sources.insert(name.as_str(), held).is_none() {
                left.extend(held.to.iter().map(String::as_str));
            }
        }
        sources
    }

    /// The sources of `image` whose content is known, each by name with its hash.
    fn sketch(&self, image: &Image) -> Sketch {
        (self.of_image(image).into_iter())
            .filter(|(_, held)| !is_unread(&held.hash))
            .map(|(name, held)| (name.to_string(), held.hash.clone()))
            .collect()
    }

    /// The hash of every source the `images` of a scene are built from. A scene that runs no
    /// image of its own rests on none.
    pub(crate) fn hash(&self, images: &[Image]) -> String {
        let mut sources = BTreeMap::new();
        for image in images {
            sources.extend(self.of_image(image));
        }
        let mut lines = String::new();
        for (name, held) in sources {
            lines.extend([held.hash.as_str(), " ", name, "\n"]);
        }
        for name in self.closed.iter().filter(|_| !images.is_empty()) {
            lines.extend(["closed ", name, "\n"]);
        }
        orbe_scene::hash_files(std::iter::once(("sources", lines.as_bytes())))
    }
}

/// What stands for the hash of a file orbe does not read, such as a pipe, one its owner shut or
/// one too large: all the file system says of it, so it still tells when the file moved.
fn unread(meta: Option<&Metadata>) -> String {
    let said = meta.map(|meta| (meta.mode(), stamp_of(meta)));
    let text = said.map(|(mode, stamp)| format!("{mode} {:?}", &stamp[2..]));
    format!("?{}", text.unwrap_or_default())
}

fn is_unread(hash: &str) -> bool {
    hash.starts_with('?')
}

/// What the source at `path` holds.
fn read(path: &Path) -> io::Result<Held> {
    let meta = match fs::metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(error),
        meta => meta.ok(),
    };
    // Each file has the whole budget, or the ones read before would tell which it reads.
    let bytes = (meta.as_ref().filter(|meta| meta.is_file()))
        .and_then(|_| orbe_scene::as_command(|| orbe_scene::read_file(path)).ok());
    let (hash, includes) = match &bytes {
        Some(bytes) => {
            let hash = orbe_scene::hash_files(std::iter::once(("", bytes.as_slice())));
            (start(&hash).to_string(), includes(bytes))
        }
        None => (unread(meta.as_ref()), Vec::new()),
    };
    Ok(Held {
        hash,
        stamp: meta.as_ref().map(stamp_of).unwrap_or_default(),
        includes,
        to: Vec::new(),
    })
}

/// The first 16 hex digits of a `sha256:` hash.
fn start(hash: &str) -> &str {
    let hex = hash.strip_prefix("sha256:").unwrap_or(hash);
    &hex[..hex.len().min(16)]
}

/// The files one part of a scene runs, such as an app and its partition table, which one build
/// writes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Image {
    /// The scene's part that runs them.
    pub(crate) part: String,
    /// The first as the scene writes it.
    pub(crate) shown: String,
    /// Each sketch the Arduino tools name a file after: `button` for `build/button.ino.hex`.
    sketches: Vec<String>,
    hash: String,
    /// When the newest was written, in ns since 1970.
    written: i128,
}

/// A file a param of a scene names.
pub(crate) struct ImageFile<'a> {
    /// The param, such as `nano.firmware`.
    pub(crate) site: &'a str,
    /// The path as the scene writes it, and from here.
    pub(crate) shown: &'a str,
    pub(crate) path: &'a Path,
    pub(crate) bytes: &'a [u8],
}

/// The images `files` make, one for each part that runs any.
pub(crate) fn images<'a>(files: impl Iterator<Item = ImageFile<'a>>) -> Vec<Image> {
    let mut parts: BTreeMap<&str, Vec<ImageFile<'a>>> = BTreeMap::new();
    for file in files {
        let part = file.site.rsplit_once('.');
        let part = part.map_or(file.site, |(part, _)| part);
        parts.entry(part).or_default().push(file);
    }
    (parts.into_iter())
        .map(|(part, files)| {
            let written = (files.iter()).filter_map(|file| Some(written_ns(&stamp(file.path)?)));
            let sketches = files.iter().filter_map(|file| {
                let name = Path::new(file.shown).file_name()?.to_str()?;
                Some(name.split_once(".ino.")?.0.to_string())
            });
            let names: Vec<String> = (0..files.len()).map(|k| k.to_string()).collect();
            let hash = orbe_scene::hash_files(
                (names.iter().zip(&files)).map(|(name, file)| (name.as_str(), file.bytes)),
            );
            Image {
                part: part.to_string(),
                shown: files[0].shown.to_string(),
                sketches: sketches.collect(),
                hash: start(&hash).to_string(),
                written: written.max().unwrap_or(i128::MAX),
            }
        })
        .collect()
}

/// What an image is known to be built from: what its sources held at a test that ran it, or in
/// the Block that shipped it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Built {
    part: String,
    image: String,
    sketch: Sketch,
}

/// The shape of a [`Memory`]. One of another shape reads as empty.
const FORMAT: u64 = 2;

/// How many images it keeps.
const MOST_IMAGES: usize = 8;

/// What a project knows of the images of a scene.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Memory {
    format: u64,
    /// The image tested last comes last.
    built: Vec<Built>,
}

/// The images that may not come from the sketch beside them, as the scene writes them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Doubts {
    /// Each that is older than its sketch.
    pub(crate) older: Vec<String>,
    /// Each no test knows, with a source written [`CLOSE_NS`] after it at most.
    pub(crate) close: Vec<String>,
}

/// A checkout or a copy writes an image and its sources in any order, well within this.
const CLOSE_NS: i128 = 10 * SECOND_NS;

impl Memory {
    /// The one in `text`, empty when that is of another shape.
    pub(crate) fn from_json(text: &[u8]) -> Memory {
        let read: Option<Memory> = serde_json::from_slice(text).ok();
        (read.filter(|memory| memory.format == FORMAT)).unwrap_or(Memory {
            format: FORMAT,
            built: Vec::new(),
        })
    }

    pub(crate) fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Which of `images` may not come from the sources in `scan`.
    pub(crate) fn doubts(&self, folder: &Path, scan: &Scan, images: &[Image]) -> Doubts {
        let mut doubts = Doubts::default();
        for image in images {
            let known = self.built.iter().any(|built| built.image == image.hash);
            match self.later_by(folder, scan, image) {
                Some(by) if by > CLOSE_NS || known => doubts.older.push(image.shown.clone()),
                Some(by) if by > 0 => doubts.close.push(image.shown.clone()),
                _ => {}
            }
        }
        doubts
    }

    /// How long after `image` its sketch last changed, in ns, or `None` when the image comes from
    /// it. For an image a test knows, only a source that holds something else counts, by the time
    /// no program can set, so a checkout, which moves only dates, tells nothing. For any other
    /// one, only dates tell.
    fn later_by(&self, folder: &Path, scan: &Scan, image: &Image) -> Option<i128> {
        let sketch = scan.sketch(image);
        let same = |built: &Built| built.sketch == sketch;
        let of_image = || self.built.iter().rev().filter(|b| b.image == image.hash);
        if of_image().any(same) {
            return None;
        }
        let known = of_image().next();
        // These sources gave another image, and this one came from others, such as an older
        // image put back.
        if known.is_some() && self.built.iter().any(same) {
            return Some(0);
        }
        let last = || self.built.iter().rev().find(|b| b.part == image.part);
        let before: BTreeMap<&String, &String> = (known.or_else(last).into_iter())
            .flat_map(|built| built.sketch.iter().map(|(name, hash)| (hash, name)))
            .collect();
        let now: BTreeSet<&String> = sketch.values().collect();
        let sources = scan.of_image(image);
        let changed = (sources.values()).filter_map(|held| match known {
            // A file moved to another folder holds what it held.
            Some(_) if before.contains_key(&held.hash) || is_unread(&held.hash) => None,
            Some(_) => Some(moved_ns(&held.stamp)),
            None => Some(written_ns(&held.stamp)),
        });
        // A source that is gone moved the time of its folder.
        let gone = (before.iter()).filter_map(|(hash, name)| {
            let path = folder.join(name);
            let gone = !now.contains(hash) && matches!(path.try_exists(), Ok(false));
            let place = path.ancestors().skip(1).find_map(stamp).filter(|_| gone);
            place.as_ref().map(written_ns)
        });
        let by = changed.chain(gone).max()?.saturating_sub(image.written);
        (by >= 0).then_some(by)
    }

    /// Notes that a test ran `images`, or a Block shipped them, with the sources as `scan` has
    /// them, but none of `doubts`.
    pub(crate) fn ran(&mut self, scan: &Scan, images: &[Image], doubts: &Doubts) {
        let ran: Vec<Built> = (images.iter())
            .filter(|image| {
                ![&doubts.older, &doubts.close]
                    .iter()
                    .any(|d| d.contains(&image.shown))
            })
            .map(|image| Built {
                part: image.part.clone(),
                image: image.hash.clone(),
                sketch: scan.sketch(image),
            })
            .collect();
        self.built.retain(|known| !ran.contains(known));
        self.built.extend(ran);
        let most = MOST_IMAGES.max(images.len());
        self.built.drain(..self.built.len().saturating_sub(most));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(tempfile::TempDir);

    impl Folder {
        fn new(files: &[&str]) -> Folder {
            let dir = Folder(tempfile::tempdir().unwrap());
            files.iter().for_each(|name| dir.write(name, name));
            dir
        }

        fn at(&self, name: &str) -> PathBuf {
            self.0.path().join("scene").join(name)
        }

        fn write(&self, name: &str, text: &str) {
            fs::create_dir_all(self.at(name).parent().unwrap()).unwrap();
            fs::write(self.at(name), text).unwrap();
        }

        fn scan(&self) -> Scan {
            Scan::of(&self.at(""), None).unwrap()
        }

        /// Whether `image` comes from the sketch as it is: `built`, `older` or `close`.
        fn is(&self, memory: &Memory, image: &Image) -> &'static str {
            let images = std::slice::from_ref(image);
            let doubts = memory.doubts(&self.at(""), &self.scan(), images);
            match (doubts.older.as_slice(), doubts.close.as_slice()) {
                ([], []) => "built",
                ([_], []) => "older",
                _ => "close",
            }
        }

        fn ran(&self, memory: &mut Memory, image: &Image) {
            let images = std::slice::from_ref(image);
            memory.ran(&self.scan(), images, &Doubts::default());
        }
    }

    /// The image at `path`, holding `hash`, written when the newest source of `folder` was, and
    /// `after_s` later.
    fn image(folder: &Folder, path: &str, hash: &str, after_s: i64) -> Image {
        let site = "nano.firmware";
        let path = Path::new(path);
        let shown = path.to_str().unwrap();
        let bytes = hash.as_bytes();
        let file = ImageFile {
            site,
            shown,
            path,
            bytes,
        };
        let mut image = images(std::iter::once(file)).remove(0);
        let scan = folder.scan();
        let newest = scan.files.values().map(|held| moved_ns(&held.stamp)).max();
        image.written = newest.unwrap() + i128::from(after_s) * SECOND_NS;
        image
    }

    const HEX: &str = "build/button.ino.hex";

    /// A source counts wherever it lies in the scene's folder, and what no compiler reads, what a
    /// build writes and what belongs to another project never does.
    #[test]
    fn a_source_counts_by_its_kind_and_not_by_its_folder() {
        let sources = [
            "button.ino",
            "firmware/button/button.ino",
            "firmware/button/data.S",
            "libraries/Debounce/src/Debounce.hpp",
            "partitions.csv",
            "platformio.ini",
            "shared/pins.h",
            "sketches/other/sketch.yaml",
            "src/main.cpp",
        ];
        let folder = Folder::new(&sources);
        for name in [
            ".git/hooks/a.c",
            ".pio/libdeps/a.h",
            ".vscode/a.h",
            "build/sketch/button.ino.cpp",
            "firmware/.git/index",
            "firmware/.vscode/settings.json",
            "firmware/button/.#button.ino",
            "firmware/button/.button.ino.swp",
            "firmware/button/._button.ino",
            "firmware/button/#button.ino#",
            "firmware/button/button.ino~",
            "firmware/button/4913",
            "firmware/.DS_Store",
            "log.csv",
            "node_modules/a/a.c",
            "notes.txt",
            "other/orbe.jsonc",
            "other/other.ino",
            "parts/led-5mm/a.h",
        ] {
            folder.write(name, "a");
        }
        std::os::unix::fs::symlink("/nowhere", folder.at("src/.#main.cpp")).unwrap();
        std::os::unix::fs::symlink("/nowhere", folder.at("src/gone.cpp")).unwrap();
        std::os::unix::fs::symlink("..", folder.at("src/up")).unwrap();
        let names: Vec<String> = folder.scan().files.into_keys().collect();
        assert_eq!(names, sources);
    }

    /// A file a source includes by its path counts wherever it lies, and with it what that one
    /// includes.
    #[test]
    fn an_include_leads_out_of_the_folder() {
        let folder = Folder::new(&["button/font.inc"]);
        let sketch = "#include <Arduino.h>\n  # include \"../../shared/pins.h\" // pins\n#include \"logo.xbm\"\n#include \"../build/version.h\"\n#include \"gone.txt\"\n";
        folder.write("button/button.ino", sketch);
        folder.write("button/logo.xbm", "a");
        folder.write("build/version.h", "a");
        folder.write("../shared/pins.h", "#include \"more.h\"\n");
        folder.write("../shared/more.h", "a");
        folder.write("../shared/other.h", "a");
        let scan = folder.scan();
        let names: Vec<&String> = scan.files.keys().collect();
        assert_eq!(
            names,
            [
                "../shared/more.h",
                "../shared/pins.h",
                "build/version.h",
                "button/button.ino",
                "button/font.inc",
                "button/logo.xbm",
            ]
        );
        let gone = folder.at("button").canonicalize().unwrap().join("gone.txt");
        assert!(scan.outside.contains(&gone), "{:?}", scan.outside);
        let button = image(&folder, HEX, "a", 1);
        let before = scan.hash(std::slice::from_ref(&button));
        folder.write("../shared/more.h", "b");
        let button = [button];
        assert_ne!(folder.scan().hash(&button), before);
        // A scan that reads only what moved since another one sees the same.
        let again = Scan::of(&folder.at(""), Some(&scan)).unwrap();
        assert_eq!(again.hash(&button), folder.scan().hash(&button));
    }

    /// A header a link gives a second name is read once by each include that leads to it, in the
    /// scene's folder and out of it.
    #[test]
    fn a_header_with_two_names_reads() {
        let folder = Folder::new(&["shared/pins.h", "button/src/own.h", "../far/real.h"]);
        folder.write(
            "button/button.ino",
            "#include \"src/pins.h\"\n#include \"../build/far.h\"\n",
        );
        let link = |to: &str, at: &str| {
            fs::create_dir_all(folder.at(at).parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(to, folder.at(at)).unwrap();
        };
        link("../../shared/pins.h", "button/src/pins.h");
        link("../../far/real.h", "build/far.h");
        let button = [image(&folder, HEX, "a", 1)];
        for name in ["shared/pins.h", "../far/real.h"] {
            let before = folder.scan().hash(&button);
            assert_eq!(folder.scan().hash(&button), before);
            folder.write(name, "edited");
            assert_ne!(folder.scan().hash(&button), before, "{name}");
        }
    }

    /// A source orbe does not read, and never opens when it is no file, still tells by what the
    /// file system says of it, and never that the sketch was not built.
    #[test]
    fn a_source_that_does_not_read_counts_by_its_size_and_times() {
        use std::os::unix::fs::PermissionsExt;
        let folder = Folder::new(&["button/button.ino", "shut.c", "in/a.h"]);
        let button = image(&folder, HEX, "first", 0);
        let mut memory = Memory::from_json(b"");
        folder.ran(&mut memory, &button);
        let hash = || folder.scan().hash(std::slice::from_ref(&button));

        let huge = fs::File::create(folder.at("dump.c")).unwrap();
        huge.set_len(1 << 30).unwrap();
        rustix::fs::mkfifoat(
            rustix::fs::CWD,
            folder.at("pipe.c"),
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        )
        .unwrap();
        // It would end no read, so a scan that opened it would wait for good.
        let before = hash();
        assert_eq!(hash(), before);
        assert_eq!(folder.is(&memory, &button), "built");
        huge.set_len((1 << 30) + 1).unwrap();
        assert_ne!(hash(), before);
        fs::remove_file(folder.at("pipe.c")).unwrap();
        fs::remove_file(folder.at("dump.c")).unwrap();

        let shut = |name: &str, mode: u32| {
            fs::set_permissions(folder.at(name), fs::Permissions::from_mode(mode)).unwrap();
        };
        shut("shut.c", 0);
        // One may list it and not reach what is in it.
        shut("in", 0o400);
        // The one who runs this may read any file, such as in a container.
        if fs::read(folder.at("shut.c")).is_err() {
            let before = hash();
            assert_eq!(hash(), before);
            assert_eq!(folder.is(&memory, &button), "built");
        }
        shut("in", 0o700);
    }

    /// A link to a folder that holds the scene leads back to it and to all beside it, so it is
    /// not followed, and one to a library is. No folder is looked through without end.
    #[test]
    fn a_link_above_the_scene_is_not_followed_and_a_scan_ends() {
        let folder = Folder::new(&["button/button.ino", "../library/src/a.h", "../beside.c"]);
        let link = |to: &Path, at: &str| std::os::unix::fs::symlink(to, folder.at(at)).unwrap();
        link(Path::new("/"), "root");
        link(folder.0.path(), "above");
        link(Path::new("../library"), "library");
        let names: Vec<String> = folder.scan().files.into_keys().collect();
        assert_eq!(names, ["button/button.ino", "library/src/a.h"]);

        let many = folder.at("many");
        fs::create_dir(&many).unwrap();
        for n in 0..MOST_ENTRIES {
            // A name with no file of its own, which costs the disk least.
            std::os::unix::fs::symlink("a", many.join(format!("{n}"))).unwrap();
        }
        let scan = || Scan::of(&folder.at(""), None);
        assert_eq!(scan().err(), Some(Unknown::TooMany));
        fs::remove_file(folder.at("root")).unwrap();
        fs::remove_dir_all(&many).unwrap();
        assert!(scan().is_ok());
    }

    /// The Arduino tools name an image after its sketch, so a scene does not rest on the sketch
    /// of another image, unless its own includes a file of that one.
    #[test]
    fn an_image_rests_on_its_own_sketch_and_what_is_shared() {
        let files = [
            "button/button.ino",
            "button/libs/Knob/examples/Turn/Turn.ino",
            "button/src/a.cpp",
            "loose.ino",
            "other/deep/x.h",
            "other/other.ino",
            "other/pins.h",
            "shared/a.h",
        ];
        let folder = Folder::new(&files);
        folder.write("button/button.ino", "#include \"../other/pins.h\"\n");
        let scan = folder.scan();
        let of = |path: &str| -> Vec<&str> {
            let image = image(&folder, path, "a", 1);
            scan.of_image(&image).into_keys().collect()
        };
        assert_eq!(
            of(HEX),
            [
                "button/button.ino",
                "button/src/a.cpp",
                "loose.ino",
                "other/pins.h",
                "shared/a.h"
            ]
        );
        assert_eq!(of("build/firmware.hex"), files);
        assert_eq!(scan.hash(&[]), Scan::default().hash(&[]));
    }

    /// An image a test knows is older than its sketch only when a source holds what that test did
    /// not see, and changed after the image was written. Dates alone tell of any other one.
    #[test]
    fn an_image_comes_from_its_sketch_by_content_or_else_by_dates() {
        let folder = Folder::new(&["button/button.ino", "button/pins.h"]);
        let ino = "button/button.ino";
        let mut memory = Memory::from_json(b"");
        for (after_s, is) in [(1, "built"), (0, "built"), (-2, "close"), (-100, "older")] {
            let unknown = image(&folder, HEX, "first", after_s);
            assert_eq!(folder.is(&memory, &unknown), is, "{after_s} s");
        }
        // One that may not come from its sketch stays unknown.
        let first = image(&folder, HEX, "first", -2);
        let scan = folder.scan();
        let images = std::slice::from_ref(&first);
        let doubts = memory.doubts(&folder.at(""), &scan, images);
        memory.ran(&scan, images, &doubts);
        assert_eq!(folder.is(&memory, &first), "close");
        folder.ran(&mut memory, &first);
        assert_eq!(folder.is(&memory, &first), "built");

        // The same bytes written again, as a checkout does.
        folder.write(ino, ino);
        assert_eq!(folder.is(&memory, &first), "built");
        folder.write(ino, "edited");
        assert_eq!(folder.is(&memory, &first), "older");
        // Built again after a comment, it is the same image, and written later.
        let again = image(&folder, HEX, "first", 1);
        assert_eq!(folder.is(&memory, &again), "built");

        // The image that was tested with the edit, then the first one put back.
        folder.ran(&mut memory, &image(&folder, HEX, "second", 1));
        assert_eq!(folder.is(&memory, &again), "older");
        // And both put back.
        folder.write(ino, ino);
        assert_eq!(folder.is(&memory, &first), "built");
    }

    /// A source that is gone tells as one that changed does, and one that moved does not.
    #[test]
    fn a_source_taken_away_leaves_the_image_not_built() {
        let folder = Folder::new(&["button/button.ino", "button/pins.h", "button/a/more.h"]);
        let mut memory = Memory::from_json(b"");
        let built = image(&folder, HEX, "first", 0);
        folder.ran(&mut memory, &built);
        fs::rename(folder.at("button/pins.h"), folder.at("button/a/pins.h")).unwrap();
        // A rename moves the file's own time, and its content stays known.
        assert_eq!(folder.is(&memory, &built), "built");
        fs::remove_dir_all(folder.at("button/a")).unwrap();
        assert_eq!(folder.is(&memory, &built), "older");
        let later = image(&folder, HEX, "first", 1000);
        assert_eq!(folder.is(&memory, &later), "built");
    }
}
