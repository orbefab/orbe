//! The files of a project that its tests rest on beside the scene: the sketch, the tests and the
//! parts. orbe compiles nothing, so contents tell whether one changed after a test, and dates
//! whether the program was built from the sketch.

use std::collections::BTreeMap;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// What names C, C++, assembly and Arduino sources and headers, and a linker script.
const SOURCES: [&str; 20] = [
    "ino", "pde", "c", "cc", "cpp", "cxx", "c++", "h", "hh", "hpp", "hxx", "h++", "inc", "inl",
    "ipp", "tpp", "s", "asm", "ld", "cmake",
];

/// The files that steer a build.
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

fn kind(name: &str) -> String {
    let kind = name.rsplit_once('.').map_or("", |(_, kind)| kind);
    kind.to_ascii_lowercase()
}

/// Whether the file `name`, a path from the project's folder, is one a sketch is built from.
fn is_sketch(name: &str) -> bool {
    let file = name.rsplit_once('/').map_or(name, |(_, file)| file);
    let kind = kind(file);
    !name.starts_with("parts/")
        && (SOURCES.contains(&kind.as_str())
            || STEERS.contains(&file)
            || (file.starts_with("partitions") && kind == "csv"))
}

/// Whether `name` is a test or a screen `orbe get --out` saved for one.
fn is_test(name: &str) -> bool {
    ["test", "screen", "rgb565"].contains(&kind(name).as_str())
}

/// Whether a run may rest on `name`, a scene, a project file and a part among them.
fn counts(name: &str) -> bool {
    let of_part = name.starts_with("parts/") || ["jsonc", "glb"].contains(&kind(name).as_str());
    of_part || is_test(name) || is_sketch(name)
}

/// What the file system says of a file. Any write moves it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stamp {
    bytes: u64,
    /// When it was last written, which a copy may keep.
    pub(crate) written: SystemTime,
    /// When it was last written, renamed or put in place, which nothing keeps.
    pub(crate) moved: SystemTime,
}

impl Stamp {
    pub(crate) fn of(path: &Path) -> Option<Stamp> {
        Stamp::from(&fs::metadata(path).ok()?)
    }

    fn from(meta: &Metadata) -> Option<Stamp> {
        let written = meta.modified().ok()?;
        #[cfg(unix)]
        let moved = {
            use std::os::unix::fs::MetadataExt;
            let since = Duration::new(meta.ctime().try_into().ok()?, meta.ctime_nsec() as u32);
            SystemTime::UNIX_EPOCH + since
        };
        #[cfg(not(unix))]
        let moved = written;
        Some(Stamp {
            bytes: meta.len(),
            written,
            moved,
        })
    }
}

/// How the program a test ran stands to the sketch beside it, by dates.
pub(crate) const BUILT: &str = "built";
/// The sketch is newer by [`CLOSE`] at most, as after `git clone`, or was put in place later.
pub(crate) const CLOSE_TO: &str = "close";
pub(crate) const OLDER: &str = "older";

/// A checkout or a copy writes a program and its sketch in any order, well within this.
const CLOSE: Duration = Duration::from_secs(10);

/// The files of a project that count, by their paths from its folder. Hidden ones, `build`,
/// `node_modules` and a folder with an `orbe.jsonc` of its own are left out.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Folder {
    root: PathBuf,
    files: BTreeMap<String, Stamp>,
    /// Each folder no one looked in: a link, or one that does not read.
    closed: Vec<String>,
}

/// What the files of a [`Folder`] hold.
pub(crate) struct Held {
    /// A hash over the names and contents of the sketch, and one over those of the tests.
    pub(crate) sketch: String,
    pub(crate) tests: String,
    /// A file or folder they may use that neither hash covers.
    pub(crate) unwatched: Option<String>,
}

impl Folder {
    pub(crate) fn of(root: &Path) -> Folder {
        let (mut files, mut closed) = (BTreeMap::new(), Vec::new());
        let mut left = vec![String::new()];
        while let Some(prefix) = left.pop() {
            let Ok(entries) = fs::read_dir(root.join(&prefix)) else {
                closed.push(prefix);
                continue;
            };
            let entries: Vec<_> = entries.flatten().collect();
            let project = |entry: &fs::DirEntry| entry.file_name() == crate::project_file::NAME;
            if !prefix.is_empty() && entries.iter().any(project) {
                continue;
            }
            for entry in entries {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || name == "build" || name == "node_modules" {
                    continue;
                }
                let name = format!("{prefix}{name}");
                let linked = entry.file_type().is_ok_and(|kind| kind.is_symlink());
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    left.push(format!("{name}/"));
                } else if (linked || counts(&name))
                    // A link that leads nowhere holds nothing.
                    && let Ok(meta) = fs::metadata(entry.path())
                {
                    if meta.is_dir() {
                        closed.push(name);
                    } else if meta.is_file()
                        && counts(&name)
                        && let Some(stamp) = Stamp::from(&meta)
                    {
                        files.insert(name, stamp);
                    }
                }
            }
        }
        closed.sort();
        Folder {
            root: root.to_path_buf(),
            files,
            closed,
        }
    }

    /// The tests `orbe test` runs in this project.
    pub(crate) fn tests(&self) -> impl Iterator<Item = &String> {
        self.files.keys().filter(|name| {
            let file = name.strip_prefix("tests/").unwrap_or("/");
            !file.contains('/') && kind(file) == "test"
        })
    }

    pub(crate) fn read(&self) -> Held {
        let (mut sketch, mut tests) = (String::new(), String::new());
        let mut unwatched = self.closed.first().cloned();
        for name in self.files.keys() {
            let test = is_test(name);
            if !test && !is_sketch(name) {
                continue;
            }
            // Each file has the whole budget, or the ones before would tell which it reads.
            let read = (self.root.join(name).canonicalize())
                .and_then(|path| orbe_scene::as_command(|| orbe_scene::read_file(&path)));
            let Ok(bytes) = read else {
                unwatched = Some(name.clone());
                continue;
            };
            let lines = if test { &mut tests } else { &mut sketch };
            let hash = orbe_scene::hash_files(std::iter::once((name.as_str(), &bytes[..])));
            lines.push_str(&hash);
            // A test names a file from the project's folder, and a source from its own.
            let dir = name.rsplit_once('/').filter(|_| !test);
            let dir = dir.map_or("", |(dir, _)| dir);
            let left_out = |used: &&str| {
                let read = |name: String| {
                    (is_test(&name) || is_sketch(&name)) && self.files.contains_key(&name)
                };
                !inside(dir, used).is_some_and(read) && self.root.join(dir).join(used).is_file()
            };
            let text = String::from_utf8_lossy(&bytes);
            if let Some(used) = text.lines().filter_map(used).find(left_out) {
                unwatched = Some(used.to_string());
            }
        }
        let hash = |lines: &str| orbe_scene::hash_files(std::iter::once(("", lines.as_bytes())));
        Held {
            sketch: hash(&sketch),
            tests: hash(&tests),
            unwatched,
        }
    }

    /// Whether a program written at `program` was built from the sketch as it is.
    pub(crate) fn built(&self, program: SystemTime) -> &'static str {
        let newer_by = |time: fn(&Stamp) -> SystemTime| {
            let sketch = self.files.iter().filter(|(name, _)| is_sketch(name));
            let newest = sketch.map(|(_, stamp)| time(stamp)).max();
            newest.and_then(|newest| newest.duration_since(program).ok())
        };
        let written = newer_by(|stamp| stamp.written).unwrap_or_default();
        let moved = newer_by(|stamp| stamp.moved).unwrap_or_default();
        match written.max(moved) {
            _ if written > CLOSE => OLDER,
            Duration::ZERO => BUILT,
            _ => CLOSE_TO,
        }
    }
}

/// The file a line of a source includes, or a line of a test compares a screen with.
fn used(line: &str) -> Option<&str> {
    if let Some((_, file)) = line.split_once(" shows ") {
        return file.split_whitespace().next();
    }
    let said = line.trim_start().strip_prefix(['#', '.'])?.trim_start();
    let named = (["include", "incbin", "embed"].iter()).find_map(|word| said.strip_prefix(word))?;
    let named = named.trim_start().strip_prefix(['"', '<'])?;
    named.split(['"', '>']).next()
}

/// `used`, a path from the folder `dir` of a project, as one from the project's own folder.
/// `None` when it leads out.
fn inside(dir: &str, used: &str) -> Option<String> {
    let mut at: Vec<&str> = dir.split('/').filter(|step| !step.is_empty()).collect();
    for step in used.split('/') {
        match step {
            "" | "." => {}
            ".." => {
                at.pop()?;
            }
            step => at.push(step),
        }
    }
    (!used.starts_with('/')).then(|| at.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        files.iter().for_each(|name| write(dir.path(), name, "a"));
        dir
    }

    fn write(root: &Path, name: &str, text: &str) {
        fs::create_dir_all(root.join(name).parent().unwrap()).unwrap();
        fs::write(root.join(name), text).unwrap();
    }

    fn hashes(root: &Path) -> (String, String) {
        let held = Folder::of(root).read();
        (held.sketch, held.tests)
    }

    /// Each source and test counts wherever it lies, and nothing an editor, a build, orbe or
    /// another project writes does.
    #[test]
    fn a_file_counts_by_its_kind_and_not_by_its_folder() {
        let counted = [
            "button.ino",
            "firmware/button/data.S",
            "libraries/Debounce/src/Debounce.hpp",
            "platformio.ini",
            "tests/a.test",
            "tests/glass.screen",
        ];
        let dir = project(&counted);
        let root = dir.path();
        let before = hashes(root);
        for name in [
            ".git/hooks/a.c",
            ".vscode/a.h",
            "build/button.ino.cpp",
            "firmware/.button.ino.swp",
            "firmware/button.ino~",
            "firmware/4913",
            "node_modules/a/a.c",
            "notes.txt",
            "other/orbe.jsonc",
            "other/other.ino",
            "parts/led-5mm/a.h",
            "scene.png",
        ] {
            write(root, name, "a");
        }
        assert_eq!(hashes(root), before);
        for name in counted {
            write(root, name, "b");
            assert_ne!(hashes(root), before, "{name}");
            write(root, name, "a");
            assert_eq!(hashes(root), before, "{name}");
        }
        fs::rename(root.join("button.ino"), root.join("knob.ino")).unwrap();
        assert_ne!(hashes(root), before);
    }

    /// A file a sketch or a test names is counted, or it is told.
    #[test]
    fn a_file_no_hash_covers_is_told() {
        let dir = project(&["project/firmware/pins.h", "project/build/v.h"]);
        let root = dir.path().join("project");
        write(dir.path(), "shared.h", "a");
        write(&root, "parts/led-5mm/a.h", "a");
        let unwatched = |name: &str, text: &str| {
            write(&root, name, text);
            let told = Folder::of(&root).read().unwatched;
            fs::remove_file(root.join(name)).unwrap();
            told
        };
        let ino = "firmware/b/b.ino";
        for text in [
            "#include <Arduino.h>",
            "#include \"../pins.h\"",
            "#include \"../../firmware/pins.h\"",
        ] {
            assert_eq!(unwatched(ino, text), None, "{text}");
        }
        for (text, file) in [
            (
                "  # include \"../../../shared.h\" // pins",
                "../../../shared.h",
            ),
            (
                "#include \"../../parts/led-5mm/a.h\"",
                "../../parts/led-5mm/a.h",
            ),
            ("#include \"../../build/v.h\"", "../../build/v.h"),
        ] {
            assert_eq!(unwatched(ino, text).as_deref(), Some(file));
        }
        let shows = "expect @oled shows build/v.h";
        assert_eq!(
            unwatched("tests/a.test", shows).as_deref(),
            Some("build/v.h")
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/", root.join("far")).unwrap();
            assert_eq!(Folder::of(&root).read().unwatched.as_deref(), Some("far"));
        }
    }

    /// Dates tell whether a program was built from its sketch, and a source put in place later
    /// with an old date still makes that less than sure.
    #[test]
    fn a_program_older_than_its_sketch_was_not_built_from_it() {
        let dir = project(&["button.ino", "tests/a.test"]);
        let ino = dir.path().join("button.ino");
        let written = Stamp::of(&ino).unwrap().moved;
        let second = Duration::from_secs(1);
        let built = |program| Folder::of(dir.path()).built(program);
        assert_eq!(built(written + second), BUILT);
        assert_eq!(built(written), BUILT);
        assert_eq!(built(written - second), CLOSE_TO);
        assert_eq!(built(written - 11 * second), OLDER);
        let file = fs::File::options().write(true).open(&ino).unwrap();
        file.set_modified(written - 100 * second).unwrap();
        assert_eq!(built(written - 50 * second), CLOSE_TO);
    }
}
