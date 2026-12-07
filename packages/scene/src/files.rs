//! Where the reader reads a project from: the disk, or a set of files held in memory, such as a
//! scene and its parts handed to a browser. A Block on disk reads the `parts/` beside `blocks/`.
//! A Block in memory reads the part folders handed in with [`Files::with_catalog`].

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::catalog;

/// File bytes by path, each path in [`normal`] form. A file placed at many paths, such as a
/// part nested once per part that uses it, is held once.
type Map = BTreeMap<PathBuf, Arc<[u8]>>;

/// The files a scene is read from, and the part folders a memory Block reads.
#[derive(Clone, Debug)]
pub struct Files {
    store: Store,
    catalog: catalog::Source,
}

#[derive(Clone, Debug)]
enum Store {
    Disk,
    Memory(Map),
    /// These files laid over the disk. A path the map holds, or a folder above one, is read
    /// from the map, and any other path from disk.
    Over(Map),
}

/// What is at a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    File,
    Dir,
    Link,
    Other,
}

impl Files {
    pub fn disk() -> Files {
        Files {
            store: Store::Disk,
            catalog: catalog::Source::empty(),
        }
    }

    /// Files by path. A stored path drops `.` and applies `..` lexically. A read applies `..`
    /// only through a directory the set contains, and a trailing separator names a directory.
    /// Every folder above a file holds it. There are no links.
    pub fn memory<P: AsRef<Path>>(files: impl IntoIterator<Item = (P, Vec<u8>)>) -> Files {
        Files::shared(files.into_iter().map(|(path, bytes)| (path, bytes.into())))
    }

    /// [`Files::memory`], with bytes that may be shared between paths, and with other sets,
    /// without a copy.
    pub fn shared<P: AsRef<Path>>(files: impl IntoIterator<Item = (P, Arc<[u8]>)>) -> Files {
        Files {
            store: Store::Memory(map(files)),
            catalog: catalog::Source::empty(),
        }
    }

    /// These files laid over the disk, as a project will be once they are written: a path the
    /// set holds, or a folder above one, reads as [`Files::memory`] reads it, and any other
    /// path reads from disk. A folder both hold lists what each holds. The paths are absolute,
    /// or relative to the current folder.
    pub fn over_disk<P: AsRef<Path>>(files: impl IntoIterator<Item = (P, Arc<[u8]>)>) -> Files {
        Files {
            store: Store::Over(map(files)),
            catalog: catalog::Source::empty(),
        }
    }

    /// These files, with a Block's parts read from `parts`. Each key is a part's id and a path
    /// in its folder, such as `led-5mm/part.jsonc`. A Block on disk that is not given parts
    /// reads the `parts/` beside `blocks/` instead.
    pub fn with_catalog(self, parts: impl IntoIterator<Item = (String, Vec<u8>)>) -> Files {
        Files {
            catalog: catalog::Source::given(parts),
            ..self
        }
    }

    pub(crate) fn catalog(&self) -> &catalog::Source {
        &self.catalog
    }

    pub fn is_file(&self, path: &Path) -> bool {
        self.kind(path) == Some(Kind::File)
    }

    pub(crate) fn is_dir(&self, path: &Path) -> bool {
        self.kind(path) == Some(Kind::Dir)
    }

    /// What is at `path`, through any links.
    fn kind(&self, path: &Path) -> Option<Kind> {
        match &self.store {
            Store::Disk => fs::metadata(path).ok().map(|meta| disk_kind(&meta)),
            Store::Memory(files) => memory_kind(files, path),
            Store::Over(files) => memory_kind(files, path)
                .or_else(|| fs::metadata(path).ok().map(|meta| disk_kind(&meta))),
        }
    }

    /// What is at `path` itself, a link not followed.
    pub(crate) fn link_kind(&self, path: &Path) -> Option<Kind> {
        match &self.store {
            Store::Disk => disk_link_kind(path),
            Store::Memory(files) => memory_kind(files, path),
            Store::Over(files) => memory_kind(files, path).or_else(|| disk_link_kind(path)),
        }
    }

    /// The bytes at `path`. On disk that is [`read_file`], so it is a file and its last name
    /// is not a link.
    pub(crate) fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        match &self.store {
            Store::Disk => read_file(path),
            Store::Memory(files) => memory_read(files, path),
            Store::Over(files) if memory_kind(files, path).is_some() => memory_read(files, path),
            Store::Over(_) => read_file(path),
        }
    }

    /// The bytes of the file at `path` when that file is inside the folder `home`, after every
    /// link. `Ok(None)` when it is not. `path` is `home` joined with the names inside it.
    ///
    /// On disk the read opens `home`, then each name from the directory opened before it,
    /// never following a link. A link's target is read and walked the same way, and a target
    /// that leaves `home` is refused, so a folder swapped for a link at any moment cannot lead
    /// the read out. Only Unix systems can open a name in a directory that way, so elsewhere
    /// a read from disk is an error.
    pub(crate) fn read_inside(&self, path: &Path, home: &Path) -> io::Result<Option<Vec<u8>>> {
        self.read_inside_with(path, home, |_| {})
    }

    /// [`Files::read_inside`], calling `step` with each name on disk before it is opened.
    fn read_inside_with(
        &self,
        path: &Path,
        home: &Path,
        step: impl FnMut(&OsStr),
    ) -> io::Result<Option<Vec<u8>>> {
        let Ok(rel) = path.strip_prefix(home) else {
            return Ok(None);
        };
        let home = if home.as_os_str().is_empty() {
            Path::new(".")
        } else {
            home
        };
        match &self.store {
            Store::Over(files) if memory_kind(files, path).is_none() => {
                beneath::read(home, rel, step)
            }
            Store::Disk => beneath::read(home, rel, step),
            Store::Memory(_) | Store::Over(_) => {
                let real = self.real(path)?;
                if !real.starts_with(self.real(home)?) {
                    return Ok(None);
                }
                self.read(&real).map(Some)
            }
        }
    }

    /// The file as UTF-8 text. A leading byte order mark is dropped, so a scene or a test
    /// an editor saved with one still parses.
    pub fn read_to_string(&self, path: &Path) -> io::Result<String> {
        utf8(self.read(path)?)
    }

    /// The paths of what a folder holds, in no set order.
    pub(crate) fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        match &self.store {
            Store::Disk => fs::read_dir(dir)?
                .map(|entry| entry.map(|e| e.path()))
                .collect(),
            Store::Memory(files) => memory_list(files, dir),
            Store::Over(files) => match memory_list(files, dir) {
                Ok(mut listed) => {
                    if let Ok(entries) = fs::read_dir(dir) {
                        for entry in entries {
                            let path = entry?.path();
                            if !listed.contains(&path) {
                                listed.push(path);
                            }
                        }
                    }
                    Ok(listed)
                }
                Err(_) => fs::read_dir(dir)?
                    .map(|entry| entry.map(|e| e.path()))
                    .collect(),
            },
        }
    }

    /// The path with every link resolved, and with no `.` or `..`. An error when nothing is
    /// there.
    pub(crate) fn real(&self, path: &Path) -> io::Result<PathBuf> {
        match &self.store {
            Store::Disk => path.canonicalize(),
            Store::Memory(files) => memory_real(files, path),
            Store::Over(files) => memory_real(files, path).or_else(|_| path.canonicalize()),
        }
    }
}

/// The text of a file read as bytes, with [`strip_bom`] applied.
pub(crate) fn utf8(bytes: Vec<u8>) -> io::Result<String> {
    String::from_utf8(bytes).map(strip_bom).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "stream did not contain valid UTF-8",
        )
    })
}

/// The most bytes one file a project or a registry holds is read up to. The largest catalog
/// file, a Block's firmware image, is about 1 MB, and the most one command holds of a registry
/// is the same 256 MiB.
pub const MOST_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// The bytes of the file at `path`, read the one way orbe reads a file of a project or a
/// registry. A link as the last name is refused, not followed, and so is anything but a file,
/// such as a pipe, which a read would wait on for good, or a device such as `/dev/zero`, which
/// never ends. The open does not wait on a pipe either, and a file over [`MOST_FILE_BYTES`] is
/// refused, so no read hangs or fills the memory.
pub fn read_file(path: &Path) -> io::Result<Vec<u8>> {
    #[cfg(unix)]
    {
        use rustix::fs::{Mode, OFlags};
        let flags =
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        let fd = rustix::fs::open(path, flags, Mode::empty()).map_err(not_followed)?;
        read_opened(fs::File::from(fd))
    }
    #[cfg(not(unix))]
    {
        if fs::symlink_metadata(path)?.file_type().is_symlink() {
            return Err(io::Error::other(
                "it is a link, and orbe reads no link here",
            ));
        }
        read_opened(fs::File::open(path)?)
    }
}

/// A link at a name opened without following one fails with ELOOP, or EMLINK on some BSDs.
#[cfg(unix)]
fn not_followed(error: rustix::io::Errno) -> io::Error {
    use rustix::io::Errno;
    match error {
        Errno::LOOP | Errno::MLINK => io::Error::other("it is a link, and orbe reads no link here"),
        error => error.into(),
    }
}

/// The bytes of `file`, an open file, when it is a file of at most [`MOST_FILE_BYTES`].
fn read_opened(file: fs::File) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let meta = file.metadata()?;
    if meta.is_dir() {
        #[cfg(unix)]
        return Err(rustix::io::Errno::ISDIR.into());
        #[cfg(not(unix))]
        return Err(io::ErrorKind::IsADirectory.into());
    }
    if !meta.is_file() {
        return Err(io::Error::other(
            "it is not a file, such as a pipe or a device, and orbe reads only files",
        ));
    }
    let too_large = || {
        io::Error::other(format!(
            "it is larger than {} MiB, the most orbe reads of one file",
            MOST_FILE_BYTES / 1024 / 1024
        ))
    };
    if meta.len() > MOST_FILE_BYTES {
        return Err(too_large());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MOST_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MOST_FILE_BYTES {
        return Err(too_large());
    }
    Ok(bytes)
}

/// Drops one leading U+FEFF. Editors write those bytes as a UTF-8 byte order mark, and they
/// are not part of the file.
pub(crate) fn strip_bom(text: String) -> String {
    match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_string(),
        None => text,
    }
}

/// A read that walks down from a folder one name at a time.
#[cfg(unix)]
mod beneath {
    use std::collections::VecDeque;
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use std::io;
    use std::os::fd::OwnedFd;
    use std::os::unix::ffi::OsStringExt;
    use std::path::{Component, Path};

    use rustix::fs::{Mode, OFlags};
    use rustix::io::Errno;

    /// As many links as Linux follows in one path.
    const MAX_LINKS: usize = 40;

    /// The bytes of `rel` in `home`, or `None` when a `..` or a link's target leaves `home`.
    pub(super) fn read(
        home: &Path,
        rel: &Path,
        mut step: impl FnMut(&OsStr),
    ) -> io::Result<Option<Vec<u8>>> {
        let dir = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        // The folders from `home` down to the one the next name is in.
        let mut dirs: Vec<OwnedFd> = vec![rustix::fs::open(home, dir, Mode::empty())?];
        let mut names: VecDeque<OsString> = VecDeque::new();
        if !push_front(&mut names, rel) {
            return Ok(None);
        }
        // A link's absolute target stays inside when it starts with `home`, as written or
        // with every link in it resolved.
        let homes = [std::path::absolute(home)?, home.canonicalize()?];
        let mut links = 0;
        while let Some(name) = names.pop_front() {
            if name == ".." {
                if dirs.len() == 1 {
                    return Ok(None);
                }
                dirs.pop();
                continue;
            }
            let last = names.is_empty();
            step(&name);
            let at = dirs.last().expect("home is always open");
            let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NOCTTY | OFlags::CLOEXEC;
            // The last name opens as [`super::read_file`] opens one: without waiting on a pipe.
            let flags = if last {
                flags | OFlags::NONBLOCK
            } else {
                flags | OFlags::DIRECTORY
            };
            match rustix::fs::openat(at, name.as_os_str(), flags, Mode::empty()) {
                Ok(fd) if last => return super::read_opened(fs::File::from(fd)).map(Some),
                Ok(fd) => dirs.push(fd),
                // `O_NOFOLLOW` on a link fails with ELOOP, or EMLINK on some BSDs, and with
                // ENOTDIR on Linux when a folder was asked for, as it does on a file. Only a
                // link has a target.
                Err(error @ (Errno::LOOP | Errno::MLINK | Errno::NOTDIR)) => {
                    if links == MAX_LINKS {
                        return Err(if error == Errno::NOTDIR {
                            error
                        } else {
                            Errno::LOOP
                        }
                        .into());
                    }
                    links += 1;
                    let target = match rustix::fs::readlinkat(at, name.as_os_str(), Vec::new()) {
                        Ok(target) => target,
                        // Not a link now: a file where a folder was asked for, or a folder
                        // another program swapped back in since the open. Open the name again,
                        // at most as many times as links are followed.
                        Err(Errno::INVAL) => {
                            names.push_front(name);
                            continue;
                        }
                        Err(_) => return Err(error.into()),
                    };
                    let target = OsString::from_vec(target.into_bytes());
                    let mut target = Path::new(&target);
                    if target.has_root() {
                        let Some(inside) = homes.iter().find_map(|h| target.strip_prefix(h).ok())
                        else {
                            return Ok(None);
                        };
                        target = inside;
                        dirs.truncate(1);
                    }
                    if !push_front(&mut names, target) {
                        return Ok(None);
                    }
                    if names.is_empty() {
                        // A link to `home` itself, last in the path: a folder, not a file.
                        return Err(io::ErrorKind::IsADirectory.into());
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
        // `rel` named `home` itself.
        Err(io::ErrorKind::IsADirectory.into())
    }

    /// Puts the names of `rel` before `names`. `false` when `rel` has a root.
    fn push_front(names: &mut VecDeque<OsString>, rel: &Path) -> bool {
        let mut parts = Vec::new();
        for part in rel.components() {
            match part {
                Component::Normal(name) => parts.push(name.to_os_string()),
                Component::ParentDir => parts.push(OsString::from("..")),
                Component::CurDir => {}
                Component::RootDir | Component::Prefix(_) => return false,
            }
        }
        for part in parts.into_iter().rev() {
            names.push_front(part);
        }
        true
    }
}

/// Without a way to open a name inside a held folder without following a link, no read is
/// known to stay inside its folder, so none is made.
#[cfg(not(unix))]
mod beneath {
    use std::ffi::OsStr;
    use std::io;
    use std::path::Path;

    pub(super) fn read(_: &Path, _: &Path, _: impl FnMut(&OsStr)) -> io::Result<Option<Vec<u8>>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a scene reads its own files from disk only on Linux and macOS",
        ))
    }
}

fn disk_kind(meta: &fs::Metadata) -> Kind {
    if meta.is_file() {
        Kind::File
    } else if meta.is_dir() {
        Kind::Dir
    } else {
        Kind::Other
    }
}

fn map<P: AsRef<Path>>(files: impl IntoIterator<Item = (P, Arc<[u8]>)>) -> Map {
    files
        .into_iter()
        .map(|(path, bytes)| (normal(path.as_ref()), bytes))
        .collect()
}

fn disk_link_kind(path: &Path) -> Option<Kind> {
    fs::symlink_metadata(path).ok().map(|meta| {
        if meta.file_type().is_symlink() {
            Kind::Link
        } else {
            disk_kind(&meta)
        }
    })
}

fn memory_read(files: &Map, path: &Path) -> io::Result<Vec<u8>> {
    let path = resolve(files, path)?;
    match files.get(&path) {
        Some(bytes) => Ok(bytes.to_vec()),
        None if lookup_exact(files, &path) == Some(Kind::Dir) => {
            Err(io::ErrorKind::IsADirectory.into())
        }
        None => Err(io::ErrorKind::NotFound.into()),
    }
}

fn memory_list(files: &Map, dir: &Path) -> io::Result<Vec<PathBuf>> {
    let dir = resolve(files, dir)?;
    match lookup_exact(files, &dir) {
        Some(Kind::Dir) => {}
        Some(_) => return Err(io::ErrorKind::NotADirectory.into()),
        None => return Err(io::ErrorKind::NotFound.into()),
    }
    let names: BTreeSet<_> = files
        .keys()
        .filter_map(|path| path.strip_prefix(&dir).ok()?.components().next())
        .collect();
    Ok(names.into_iter().map(|name| dir.join(name)).collect())
}

fn memory_real(files: &Map, path: &Path) -> io::Result<PathBuf> {
    let path = resolve(files, path)?;
    match lookup_exact(files, &path) {
        Some(_) => Ok(path),
        None => Err(io::ErrorKind::NotFound.into()),
    }
}

fn memory_kind(files: &Map, path: &Path) -> Option<Kind> {
    lookup_exact(files, &resolve(files, path).ok()?)
}

/// The file or folder at `path` after `.` and `..`, or the error disk would return.
/// `..` drops the name before it only when that name is a directory in `files`.
fn resolve(files: &Map, path: &Path) -> io::Result<PathBuf> {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {
                if !out.as_os_str().is_empty() {
                    require_dir(files, &out)?;
                }
            }
            Component::ParentDir => out = parent_dir(files, out)?,
            part => out = descend(files, out, part)?,
        }
    }
    if ends_with_separator(path) {
        require_dir(files, &out)?;
    }
    Ok(out)
}

/// Paths sort part by part, so the paths below a folder come right after it, and the first path
/// from `path` on says whether it is a file, a folder or nothing.
fn lookup_exact(files: &Map, path: &Path) -> Option<Kind> {
    if path.as_os_str().is_empty() {
        return (!files.is_empty()).then_some(Kind::Dir);
    }
    let (first, _) = files.range(path.to_path_buf()..).next()?;
    if first == path {
        Some(Kind::File)
    } else {
        first.starts_with(path).then_some(Kind::Dir)
    }
}

fn require_dir(files: &Map, path: &Path) -> io::Result<()> {
    match lookup_exact(files, path) {
        Some(Kind::Dir) => Ok(()),
        Some(_) => Err(io::ErrorKind::NotADirectory.into()),
        None => Err(io::ErrorKind::NotFound.into()),
    }
}

fn descend(files: &Map, mut out: PathBuf, part: Component<'_>) -> io::Result<PathBuf> {
    if !out.as_os_str().is_empty() {
        require_dir(files, &out)?;
    }
    out.push(part);
    Ok(out)
}

fn parent_dir(files: &Map, mut out: PathBuf) -> io::Result<PathBuf> {
    if matches!(out.components().next_back(), Some(Component::Normal(_))) {
        require_dir(files, &out)?;
        out.pop();
        Ok(out)
    } else {
        // Above the view, or at `/`, there is no directory here to drop.
        out.push("..");
        Ok(out)
    }
}

fn ends_with_separator(path: &Path) -> bool {
    match path.as_os_str().as_encoded_bytes().last() {
        Some(b'/') => true,
        Some(b'\\') if std::path::is_separator('\\') => true,
        _ => false,
    }
}

fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir
                if matches!(out.components().next_back(), Some(Component::Normal(_))) =>
            {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set() -> Files {
        Files::memory([
            ("p/scene.jsonc", b"{}".to_vec()),
            ("./p/parts/led/part.jsonc", b"{}".to_vec()),
            ("p/parts/led/led.glb", vec![0xff]),
            ("p/parts-b", Vec::new()),
        ])
    }

    #[test]
    fn a_set_over_the_disk_reads_its_own_files_first_and_the_disk_for_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("parts/kept")).unwrap();
        fs::write(root.join("parts/kept/part.jsonc"), b"disk").unwrap();
        fs::write(root.join("scene.jsonc"), b"disk scene").unwrap();
        let shared: Arc<[u8]> = Arc::from(&b"memory"[..]);
        let files = Files::over_disk([
            (root.join("parts/new/part.jsonc"), shared.clone()),
            (root.join("parts/new/parts/leaf/part.jsonc"), shared),
            (root.join("scene.jsonc"), Arc::from(&b"memory scene"[..])),
        ]);
        assert_eq!(
            files.read(&root.join("scene.jsonc")).unwrap(),
            b"memory scene"
        );
        assert_eq!(
            files
                .read(&root.join("parts/new/parts/leaf/part.jsonc"))
                .unwrap(),
            b"memory"
        );
        assert_eq!(
            files.read(&root.join("parts/kept/part.jsonc")).unwrap(),
            b"disk"
        );
        assert!(files.is_dir(&root.join("parts/new/parts")));
        assert!(files.is_file(&root.join("parts/kept/part.jsonc")));
        let mut listed = files.list(&root.join("parts")).unwrap();
        listed.sort();
        assert_eq!(listed, [root.join("parts/kept"), root.join("parts/new")]);
        assert_eq!(
            files
                .read_inside(&root.join("parts/new/part.jsonc"), root)
                .unwrap()
                .unwrap(),
            b"memory"
        );
        assert_eq!(
            files
                .read_inside(&root.join("parts/kept/part.jsonc"), root)
                .unwrap()
                .unwrap(),
            b"disk"
        );
        assert!(files.read(&root.join("parts/gone/part.jsonc")).is_err());
    }

    #[test]
    fn a_memory_set_has_the_folders_above_its_files() {
        let files = set();
        assert_eq!(files.kind(Path::new("")), Some(Kind::Dir));
        assert_eq!(files.kind(Path::new("p/parts")), Some(Kind::Dir));
        assert_eq!(
            files.kind(Path::new("p/parts/../parts-b")),
            Some(Kind::File)
        );
        assert_eq!(files.kind(Path::new("p/part")), None);
        assert!(files.is_file(Path::new("p/./parts/led/part.jsonc")));
        assert_eq!(
            files.list(Path::new("p")).unwrap(),
            [
                Path::new("p/parts"),
                Path::new("p/parts-b"),
                Path::new("p/scene.jsonc")
            ]
        );
        assert_eq!(
            files.real(Path::new("p/parts/led/../led")).unwrap(),
            Path::new("p/parts/led")
        );
        assert_eq!(
            files
                .real(Path::new("p/parts/x/../led"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
        assert!(files.real(Path::new("p/parts/x")).is_err());
        assert_eq!(
            files.read(Path::new("p/parts")).unwrap_err().kind(),
            io::ErrorKind::IsADirectory
        );
        assert_eq!(
            files
                .read_to_string(Path::new("p/parts/led/led.glb"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn a_parent_past_the_start_stays() {
        assert_eq!(normal(Path::new("a/../../b/./c")), Path::new("../b/c"));
        assert_eq!(normal(Path::new("/a/../b")), Path::new("/b"));
    }

    /// `missing/../a` is missing, and a trailing slash on a file is not a directory.
    /// Disk and memory report the same kind, except where `realpath` accepts that slash.
    /// A `..` through a real directory still reads.
    #[test]
    fn memory_matches_disk_on_a_missing_parent_and_a_trailing_slash() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::create_dir(root.join("sub")).unwrap();
        fs::write(root.join("a"), b"A").unwrap();
        fs::write(root.join("sub").join("b"), b"B").unwrap();
        let disk = Files::disk();
        let memory = Files::memory([
            (root.join("a"), b"A".to_vec()),
            (root.join("sub").join("b"), b"B".to_vec()),
        ]);
        let missing = root.join("missing").join("..").join("a");
        let slash = PathBuf::from(format!("{}/", root.join("a").display()));
        let through = root.join("sub").join("..").join("a");
        // macOS realpath resolves a trailing slash on a file. Memory keeps the Linux answer:
        // that slash names a directory.
        let disk_refuses_slash = slash.canonicalize().is_err();

        for path in [&missing, &slash, &through] {
            assert_eq!(
                disk.is_file(path),
                memory.is_file(path),
                "is_file {}",
                path.display()
            );
            assert_eq!(
                outcome(disk.read(path)),
                outcome(memory.read(path)),
                "read {}",
                path.display()
            );
            if disk_refuses_slash || path.as_path() != slash.as_path() {
                assert_eq!(
                    outcome(disk.real(path)),
                    outcome(memory.real(path)),
                    "real {}",
                    path.display()
                );
            }
        }
        assert_eq!(
            memory.read(&missing).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(
            memory.read(&slash).unwrap_err().kind(),
            io::ErrorKind::NotADirectory
        );
        assert_eq!(
            memory.real(&slash).unwrap_err().kind(),
            io::ErrorKind::NotADirectory
        );
        assert_eq!(memory.read(&through).unwrap(), b"A");
        assert_eq!(disk.real(&through).unwrap(), memory.real(&through).unwrap());
    }

    /// Points the link `at` to `target` in one rename, so the name is never missing.
    #[cfg(unix)]
    fn point(at: &Path, target: &Path) {
        let next = at.with_extension("next");
        let _ = fs::remove_file(&next);
        std::os::unix::fs::symlink(target, &next).unwrap();
        fs::rename(&next, at).unwrap();
    }

    /// A file link swapped for one out of the folder, before or during the read, never hands
    /// over the file outside.
    #[cfg(unix)]
    #[test]
    fn a_link_swapped_during_the_read_never_reads_outside() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("project");
        fs::create_dir(&home).unwrap();
        fs::write(home.join("inside.hex"), b"IN").unwrap();
        fs::write(tmp.path().join("outside.hex"), b"OUT").unwrap();
        let alias = home.join("alias.hex");
        let disk = Files::disk();
        let inside = home.join("inside.hex");
        let outside = tmp.path().join("outside.hex");

        point(&alias, &inside);
        assert_eq!(disk.read_inside(&alias, &home).unwrap().unwrap(), b"IN");
        point(&alias, &outside);
        assert_eq!(disk.read_inside(&alias, &home).unwrap(), None);

        // Pointed back inside just before its name is opened.
        point(&alias, &outside);
        let read = disk.read_inside_with(&alias, &home, |_| point(&alias, &inside));
        assert_eq!(read.unwrap().unwrap(), b"IN");
        // Pointed outside just before its name is opened.
        point(&alias, &inside);
        let read = disk.read_inside_with(&alias, &home, |_| point(&alias, &outside));
        assert_eq!(read.unwrap(), None);
    }

    /// A folder in the path swapped for a link out of `home`, before its name is opened, after
    /// it, or back and forth all through the read, never hands over the file outside.
    #[cfg(unix)]
    #[test]
    fn a_folder_swapped_for_a_link_out_never_reads_outside() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("project");
        let away = tmp.path().join("away");
        let real = home.join("real-build");
        let build = home.join("build");
        fs::create_dir_all(&real).unwrap();
        fs::create_dir(&away).unwrap();
        fs::write(real.join("alias.hex"), b"IN").unwrap();
        fs::write(away.join("alias.hex"), b"OUT").unwrap();
        let alias = build.join("alias.hex");
        let disk = Files::disk();
        let swap = |to_away: bool| {
            // A real folder that holds the file, or a link to the folder outside.
            let parked = home.join("parked");
            if to_away {
                let _ = fs::rename(&build, &parked);
                point(&build, &away);
            } else {
                fs::remove_file(&build).ok();
                fs::rename(&parked, &build).ok();
            }
        };
        fs::rename(&real, &build).unwrap();
        assert_eq!(disk.read_inside(&alias, &home).unwrap().unwrap(), b"IN");

        // Swapped out just before `build` is opened.
        let read = disk.read_inside_with(&alias, &home, |name| {
            if name == "build" {
                swap(true);
            }
        });
        assert_eq!(read.unwrap(), None);
        swap(false);
        // Swapped out after `build` is opened: the folder already open still holds the file.
        let read = disk.read_inside_with(&alias, &home, |name| {
            if name == "alias.hex" {
                swap(true);
            }
        });
        assert_eq!(read.unwrap().unwrap(), b"IN");
        swap(false);

        // Exchanged with a link out in one step, over and over by another thread, while the
        // read repeats.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            use rustix::fs::{CWD, RenameFlags, renameat_with};
            use std::sync::atomic::{AtomicBool, Ordering};
            let link = home.join("build.out");
            std::os::unix::fs::symlink(&away, &link).unwrap();
            let stop = AtomicBool::new(false);
            let (mut inside, mut outside) = (0, 0);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    while !stop.load(Ordering::Relaxed) {
                        renameat_with(CWD, &build, CWD, &link, RenameFlags::EXCHANGE).unwrap();
                    }
                });
                for _ in 0..20_000 {
                    match disk.read_inside(&alias, &home) {
                        Ok(Some(bytes)) if bytes == b"OUT" => outside += 1,
                        Ok(Some(_)) => inside += 1,
                        _ => {}
                    }
                }
                stop.store(true, Ordering::Relaxed);
            });
            assert_eq!(outside, 0, "{inside} reads inside");
            assert!(inside > 0);
        }
    }

    /// Links that stay inside `home` read: relative, absolute, through a linked folder and
    /// through a `..` in a link's target. A `..` or a link out of `home` does not.
    #[cfg(unix)]
    #[test]
    fn links_that_stay_inside_read() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("project");
        fs::create_dir_all(home.join("build")).unwrap();
        fs::create_dir(home.join("other")).unwrap();
        fs::write(home.join("build").join("a.hex"), b"A").unwrap();
        fs::write(tmp.path().join("out.hex"), b"OUT").unwrap();
        symlink("a.hex", home.join("build").join("rel.hex")).unwrap();
        symlink(home.join("build").join("a.hex"), home.join("abs.hex")).unwrap();
        symlink("../build", home.join("other").join("up")).unwrap();
        symlink("other/up/rel.hex", home.join("chain.hex")).unwrap();
        symlink(
            tmp.path().join("project").join("build"),
            home.join("abs-dir"),
        )
        .unwrap();
        symlink("../out.hex", home.join("escape.hex")).unwrap();
        symlink("..", home.join("parent")).unwrap();
        symlink(tmp.path(), home.join("above")).unwrap();
        let disk = Files::disk();
        let read = |rel: &str| disk.read_inside(&home.join(rel), &home).unwrap();
        for rel in [
            "build/a.hex",
            "build/rel.hex",
            "abs.hex",
            "other/up/a.hex",
            "chain.hex",
            "abs-dir/rel.hex",
        ] {
            assert_eq!(read(rel).as_deref(), Some(&b"A"[..]), "{rel}");
        }
        for rel in [
            "escape.hex",
            "parent/out.hex",
            "above/out.hex",
            "../out.hex",
        ] {
            assert_eq!(read(rel), None, "{rel}");
        }
        symlink("loop", home.join("loop")).unwrap();
        assert!(disk.read_inside(&home.join("loop"), &home).is_err());
        let past_a_file = disk.read_inside(&home.join("build/a.hex/x"), &home);
        assert_eq!(
            past_a_file.unwrap_err().kind(),
            io::ErrorKind::NotADirectory
        );
    }

    /// An empty `home` is the current folder, as for a scene named from its own folder. Tests
    /// run in the package's folder.
    #[cfg(unix)]
    #[test]
    fn an_empty_home_is_the_current_folder() {
        let disk = Files::disk();
        let read = disk.read_inside(Path::new("Cargo.toml"), Path::new(""));
        assert_eq!(read.unwrap().unwrap(), fs::read("Cargo.toml").unwrap());
        let read = disk.read_inside(Path::new("../Cargo.toml"), Path::new(""));
        assert_eq!(read.unwrap(), None);
    }

    fn outcome(result: io::Result<impl Sized>) -> Result<(), io::ErrorKind> {
        result.map(|_| ()).map_err(|error| error.kind())
    }

    /// A pipe, a link and a device each read at once as an error, and a file reads.
    #[cfg(unix)]
    #[test]
    fn only_a_file_reads_and_nothing_waits() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("file");
        fs::write(&file, b"bytes").unwrap();
        assert_eq!(read_file(&file).unwrap(), b"bytes");
        let pipe = tmp.path().join("pipe");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &pipe,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .unwrap();
        let zero = tmp.path().join("zero");
        std::os::unix::fs::symlink("/dev/zero", &zero).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink("file", &link).unwrap();
        for (path, says) in [
            (
                &pipe,
                "it is not a file, such as a pipe or a device, and orbe reads only files",
            ),
            (&zero, "it is a link, and orbe reads no link here"),
            (&link, "it is a link, and orbe reads no link here"),
            (
                &"/dev/zero".into(),
                "it is not a file, such as a pipe or a device, and orbe reads only files",
            ),
        ] {
            let error = read_file(path).unwrap_err();
            assert_eq!(error.to_string(), says, "{}", path.display());
        }
        let home = tmp.path();
        assert_eq!(
            Files::disk()
                .read_inside(&pipe, home)
                .unwrap_err()
                .to_string(),
            "it is not a file, such as a pipe or a device, and orbe reads only files"
        );
    }
}
