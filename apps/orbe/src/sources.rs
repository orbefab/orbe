//! The files of a project that its tests rest on beside the scene: the sketch, the tests and the
//! parts. orbe compiles nothing, so contents tell whether one changed after a test, and dates
//! whether the program was built from the sketch.

use std::collections::BTreeMap;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// What names a source or a header, a linker script, or the settings of a build.
const SOURCES: [&str; 24] = [
    "ino",
    "pde",
    "c",
    "cc",
    "cpp",
    "cxx",
    "c++",
    "h",
    "hh",
    "hpp",
    "hxx",
    "h++",
    "inc",
    "inl",
    "ipp",
    "tpp",
    "s",
    "asm",
    "ld",
    "cmake",
    "ini",
    "properties",
    "defaults",
    "projbuild",
];

/// The other files that steer a build.
const STEERS: [&str; 8] = [
    "sketch.yaml",
    "sketch.yml",
    "library.json",
    "CMakeLists.txt",
    "Makefile",
    "makefile",
    "sdkconfig",
    "idf_component.yml",
];

fn kind(name: &str) -> String {
    let kind = name.rsplit_once('.').map_or("", |(_, kind)| kind);
    kind.to_ascii_lowercase()
}

/// Whether a file of this name is a source or steers a build, wherever it lies.
fn is_source(file: &str) -> bool {
    SOURCES.contains(&kind(file).as_str()) || STEERS.contains(&file)
}

/// What a run rests on a file for. A part, a scene and a project file are a `Part`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Use {
    Sketch,
    Test,
    Part,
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
/// Written too close together to tell, as after `git clone`, or the sketch was put in place later.
pub(crate) const CLOSE_TO: &str = "close";
pub(crate) const OLDER: &str = "older";

/// A checkout or a copy writes a program and its sketch in any order, well within this.
const CLOSE: Duration = Duration::from_secs(10);

/// No build ends this soon after a sketch is saved. The shortest, of a small sketch for a Nano
/// with all else cached, takes 0.7 s, and a copy writes the two files milliseconds apart.
pub(crate) const BUILD: Duration = Duration::from_millis(250);

/// The files of a project that count, by their paths from its folder. In a folder with a source
/// each file does, and in those under it. The project's own folder and one with a scene hold notes
/// and pictures too, so there the kind tells. Hidden files, an editor's copies, `build`,
/// `node_modules` and a folder with an `orbe.jsonc` of its own are left out.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Folder {
    root: PathBuf,
    files: BTreeMap<String, (Use, Stamp)>,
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
        let mut left = vec![(String::new(), false)];
        while let Some((prefix, within)) = left.pop() {
            let Ok(entries) = fs::read_dir(root.join(&prefix)) else {
                closed.push(prefix);
                continue;
            };
            let entries: Vec<_> = (entries.flatten())
                .map(|entry| (entry.file_name().to_string_lossy().into_owned(), entry))
                .collect();
            let has = |is: &dyn Fn(&str) -> bool| entries.iter().any(|(name, _)| is(name));
            if !prefix.is_empty() && has(&|name| name == crate::project_file::NAME) {
                continue;
            }
            let of_part = prefix.starts_with("parts/");
            let own = prefix.is_empty() || has(&|name| kind(name) == "jsonc");
            let whole = within || (!own && !of_part && has(&is_source));
            let platformio = has(&|name| name == "platformio.ini");
            let its_folders = ["src", "lib", "include", "data"];
            for (file, entry) in entries {
                let left_out = file.starts_with('.') || file.ends_with('~');
                if left_out || file == "build" || file == "node_modules" {
                    continue;
                }
                let name = format!("{prefix}{file}");
                let of = match kind(&file).as_str() {
                    "test" | "screen" | "rgb565" => Some(Use::Test),
                    _ if of_part => Some(Use::Part),
                    "csv" | "py" | "" if platformio => Some(Use::Sketch),
                    "csv" if own && file.starts_with("partitions") => Some(Use::Sketch),
                    _ if whole || is_source(&file) => Some(Use::Sketch),
                    "jsonc" | "glb" => Some(Use::Part),
                    _ => None,
                };
                let linked = entry.file_type().is_ok_and(|kind| kind.is_symlink());
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    let within = whole || (platformio && its_folders.contains(&&*file));
                    left.push((format!("{name}/"), within));
                } else if (linked || of.is_some())
                    // A link that leads nowhere holds nothing.
                    && let Ok(meta) = fs::metadata(entry.path())
                {
                    if meta.is_dir() {
                        closed.push(name);
                    } else if meta.is_file()
                        && let (Some(of), Some(stamp)) = (of, Stamp::from(&meta))
                    {
                        files.insert(name, (of, stamp));
                    }
                }
            }
        }
        closed.sort();
        Folder {
            root: root.canonicalize().unwrap_or_default(),
            files,
            closed,
        }
    }

    /// Each file but the 3D models, by its path from the folder, with its bytes.
    #[cfg(unix)]
    pub(crate) fn sizes(&self) -> impl Iterator<Item = (&String, u64)> {
        let models = |name: &str| kind(name) == "glb";
        let files = self.files.iter().filter(move |(name, _)| !models(name));
        files.map(|(name, (_, stamp))| (name, stamp.bytes))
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
        for (name, (of, _)) in &self.files {
            if *of == Use::Part {
                continue;
            }
            let test = *of == Use::Test;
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
            let dir = self.root.join(dir.map_or("", |(dir, _)| dir));
            let left_out = |used: &&str| {
                let real = dir.join(used).canonicalize().unwrap_or_default();
                let name = real.strip_prefix(&self.root).ok().and_then(Path::to_str);
                (name.and_then(|name| self.files.get(name))).is_none_or(|(of, _)| *of == Use::Part)
            };
            let text = String::from_utf8_lossy(&bytes);
            // Any word that is a file, so no macro or comment hides one.
            let named: Vec<&str> = match kind(name).as_str() {
                _ if test => (text.lines())
                    .filter_map(|line| Some(line.split_once(" shows ")?.1.split_whitespace()))
                    .flat_map(|words| words.take_while(|word| !word.starts_with('#')))
                    .collect(),
                "ini" => (text.split(|c: char| c.is_whitespace() || "=:,".contains(c))).collect(),
                _ if !is_source(name) => Vec::new(),
                _ => (text.split(['"', '<', '>', '\n']))
                    .map(|used| used.trim_end_matches('\\'))
                    .filter(|used| used.contains(['.', '/']) && !used.contains('\\'))
                    .collect(),
            };
            let file = |used: &&str| dir.join(used).is_file() && left_out(used);
            if let Some(used) = named.into_iter().find(file) {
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

    /// Counts each of `tests`, which orbe itself wrote just now, as it is.
    pub(crate) fn wrote(&mut self, tests: &[String]) {
        for name in tests {
            if let Some(stamp) = Stamp::of(&self.root.join(name)) {
                self.files.insert(name.clone(), (Use::Test, stamp));
            }
        }
    }

    /// Whether a program written at `program` was built from the sketch as it is.
    pub(crate) fn built(&self, program: SystemTime) -> &'static str {
        let newest = |time: fn(&Stamp) -> SystemTime| {
            let sketch = self.files.values().filter(|(of, _)| *of == Use::Sketch);
            sketch.map(|(_, stamp)| time(stamp)).max()
        };
        let written = newest(|stamp| stamp.written).unwrap_or(SystemTime::UNIX_EPOCH);
        let last = written.max(newest(|stamp| stamp.moved).unwrap_or(written));
        if program >= last + BUILD {
            BUILT
        } else if written > program + CLOSE {
            OLDER
        } else {
            CLOSE_TO
        }
    }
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

    /// Each source and test counts wherever it lies, with all that lies beside a source in a
    /// folder, and nothing an editor, a build, orbe or another project writes does.
    #[test]
    fn a_file_counts_by_its_kind_or_by_the_source_beside_it() {
        let counted = [
            "button.ino",
            "data/index.html",
            "firmware/button/button.ino",
            "firmware/button/img/logo.bin",
            "gen.py",
            "lib/Eigen/src/Eigen",
            "libraries/Debounce/src/Debounce.hpp",
            "my_parts.csv",
            "pins",
            "platformio.ini",
            "second/partitions_8mb.csv",
            "tests/a.test",
            "tests/glass.screen",
        ];
        let dir = project(&counted);
        let root = dir.path();
        write(root, "second/scene.jsonc", "a");
        write(root, "second/second.ino", "a");
        let before = hashes(root);
        for name in [
            "build/button.ino.cpp",
            "firmware/NOTICE",
            "firmware/button/.button.ino.swp",
            "firmware/button/button.ino~",
            "guide/wires.csv",
            "node_modules/a/a.c",
            "notes.txt",
            "other/orbe.jsonc",
            "other/other.ino",
            "parts/led-5mm/a.h",
            "second/LICENSE",
            "second/bom.csv",
            "second/plot.py",
            "second/render.png",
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
            (
                "asm(\".incbin \\\"../../build/v.h\\\"\");",
                "../../build/v.h",
            ),
        ] {
            assert_eq!(unwatched(ino, text).as_deref(), Some(file));
        }
        for (name, text) in [
            ("tests/a.test", "expect @oled shows build/v.h"),
            ("platformio.ini", "extra_scripts = pre:build/v.h"),
        ] {
            assert_eq!(unwatched(name, text).as_deref(), Some("build/v.h"));
        }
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
        assert_eq!(built(written + second / 100), CLOSE_TO);
        assert_eq!(built(written - second), CLOSE_TO);
        assert_eq!(built(written - 11 * second), OLDER);
        let file = fs::File::options().write(true).open(&ino).unwrap();
        file.set_modified(written - 100 * second).unwrap();
        assert_eq!(built(written - 50 * second), CLOSE_TO);
    }
}
