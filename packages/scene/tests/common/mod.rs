//! A temporary project built from a fixture, as `orbe add` would leave it: the fixture's own
//! files, every catalog part, and the firmware build output.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

pub fn fixture(name: &str) -> PathBuf {
    repo().join("packages/scene/tests/fixtures").join(name)
}

/// Catalog part `id` installed as the folder `dest`, with every part it uses nested below it, as
/// `orbe add` writes them. [`orbe_scratch::link_part`] says which files a test may write.
pub fn install_part(id: &str, dest: &Path) {
    orbe_scratch::link_part(id, dest);
    nest_uses(dest, &mut Vec::new());
}

/// Every catalog part installed below `dir/parts/`, as [`install_part`] installs one.
pub fn install_catalog(dir: &Path) {
    let parts = dir.join("parts");
    for entry in fs::read_dir(orbe_scratch::parts()).unwrap() {
        let from = entry.unwrap().path();
        if from.join("part.jsonc").is_file() {
            let id = from.file_name().unwrap().to_str().unwrap();
            install_part(id, &parts.join(id));
        }
    }
}

/// Links each part named in `dest`'s `uses` to `dest/parts/<id>/`, then the same for those.
/// A cycle is skipped.
fn nest_uses(dest: &Path, stack: &mut Vec<String>) {
    let Ok(text) = fs::read_to_string(dest.join("part.jsonc")) else {
        return;
    };
    for dep in use_ids(&text) {
        if stack.iter().any(|seen| seen == &dep) {
            continue;
        }
        if !orbe_scratch::parts()
            .join(&dep)
            .join("part.jsonc")
            .is_file()
        {
            continue;
        }
        let child = dest.join("parts").join(&dep);
        if !child.join("part.jsonc").is_file() {
            orbe_scratch::link_part(&dep, &child);
        }
        stack.push(dep);
        nest_uses(&child, stack);
        stack.pop();
    }
}

/// The ids in a part file's `uses` object. A string is a key when `:` follows it.
fn use_ids(text: &str) -> Vec<String> {
    let Some(at) = text.find("\"uses\"") else {
        return Vec::new();
    };
    let rest = &text[at + "\"uses\"".len()..];
    let Some(start) = rest.find('{') else {
        return Vec::new();
    };
    let body = &rest[start + 1..];
    let mut ids = Vec::new();
    let mut depth = 1usize;
    let mut i = 0usize;
    let bytes = body.as_bytes();
    while i < bytes.len() && depth > 0 {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            b'"' if depth == 1 => {
                let Some(end) = body[i + 1..].find('"') else {
                    break;
                };
                let key = &body[i + 1..i + 1 + end];
                let after = body[i + 1 + end + 1..].trim_start();
                if after.starts_with(':') {
                    ids.push(key.to_string());
                }
                i += end + 2;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    ids
}

/// The `button.ino.hex` the first target builds: the Block's own build of the same sketch.
pub fn firmware() -> PathBuf {
    repo().join("blocks/nano-button-led/build/button.ino.hex")
}

/// Copies every file below `from` to the same path below `to`. A file already there is removed
/// first, since it may be a link to the parts every test reads.
pub fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_dir(&path, &target);
        } else {
            let _ = fs::remove_file(&target);
            fs::copy(&path, &target).unwrap();
        }
    }
}

/// True when this process can read a file with mode 000. Root can, so a chmod test
/// would not be the repair.
pub fn mode_000_reads() -> bool {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hidden");
    fs::write(&path, b"x").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    fs::read(&path).is_ok()
}

pub fn project(name: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_dir(&fixture(name), dir.path());
    // A part of the fixture's own may use catalog parts too.
    for entry in fs::read_dir(dir.path().join("parts")).into_iter().flatten() {
        nest_uses(&entry.unwrap().path(), &mut Vec::new());
    }
    install_catalog(dir.path());
    fs::create_dir_all(dir.path().join("build")).unwrap();
    fs::copy(firmware(), dir.path().join("build/button.ino.hex")).unwrap();
    dir
}

/// The `nano-button` project, or the fixture a `base` file names, with a case folder from
/// `tests/bad/` or `tests/good/` laid over it. An `edit` file changes one project file: its
/// path, the text, and the new text. A `blobs` file lists `<path> <sha256>` lines, each a blob
/// from [`blob_cache`] copied to that project path, for a file no fixture commits, such as a
/// ROM.
pub fn overlaid(case: &Path) -> TempDir {
    let base = fs::read_to_string(case.join("base"));
    let project = project(base.as_deref().map_or("nano-button", str::trim));
    for entry in fs::read_dir(case).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap();
        if ["expect", "edit", "base", "blobs"]
            .iter()
            .any(|n| name == *n)
        {
            continue;
        }
        let target = project.path().join(name);
        if path.is_dir() {
            copy_dir(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
    if let Ok(edit) = fs::read_to_string(case.join("edit")) {
        let lines: Vec<&str> = edit.lines().collect();
        let target = project.path().join(lines[0]);
        let text = fs::read_to_string(&target).unwrap();
        assert!(
            text.contains(lines[1]),
            "{}: `{}` is not in {}",
            case.display(),
            lines[1],
            lines[0]
        );
        fs::write(&target, text.replacen(lines[1], lines[2], 1)).unwrap();
    }
    if let Ok(blobs) = fs::read_to_string(case.join("blobs")) {
        for line in blobs.lines() {
            let (path, sha256) = line.split_once(' ').expect("`<path> <sha256>`");
            let blob = blob_cache().join(sha256);
            fs::copy(&blob, project.path().join(path)).unwrap_or_else(|_| {
                panic!(
                    "{}: the blob is not at {}; run packages/engine/scripts/blobs.sh",
                    case.display(),
                    blob.display()
                )
            });
        }
    }
    project
}

/// The folder `packages/engine/scripts/blobs.sh` fills: `$ORBE_BLOBS`, else
/// `$XDG_CACHE_HOME/orbe/blobs`, else `~/.cache/orbe/blobs`.
pub fn blob_cache() -> PathBuf {
    let set = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    set("ORBE_BLOBS").map(PathBuf::from).unwrap_or_else(|| {
        set("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("HOME").expect("HOME")).join(".cache")
            })
            .join("orbe/blobs")
    })
}

/// The case folders in `tests/<kind>/`, sorted.
pub fn cases(kind: &str) -> Vec<PathBuf> {
    let mut cases: Vec<PathBuf> = fs::read_dir(repo().join("packages/scene/tests").join(kind))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    cases.sort();
    cases
}

/// Every Block folder under `blocks/`, sorted by folder name. A file beside them, such as
/// `README.md`, is not one.
pub fn block_ids() -> Vec<String> {
    let mut ids: Vec<String> = fs::read_dir(repo().join("blocks"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .map(|path| path.file_name().unwrap().to_str().unwrap().to_string())
        .collect();
    ids.sort();
    assert!(!ids.is_empty(), "blocks/ has no Block");
    ids
}

/// The Blocks that are the round knob display alone: its supply is inside it, and it has no wire.
pub const ON_THE_KNOB: [&str; 3] = ["knob-dial", "knob-eye", "knob-thermostat"];

/// The hash of `dir`'s published files, each named by its `/`-separated path below `dir`.
pub fn folder_hash(dir: &Path) -> String {
    let mut files = Vec::new();
    published(dir, "", &mut files);
    orbe_scene::hash_files(
        files
            .iter()
            .map(|(path, bytes)| (path.as_str(), bytes.as_slice())),
    )
}

fn published(dir: &Path, prefix: &str, files: &mut Vec<(String, Vec<u8>)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let rel = format!("{prefix}{}", path.file_name().unwrap().to_str().unwrap());
        if !orbe_scene::is_published(&rel) {
            continue;
        }
        if path.is_dir() {
            published(&path, &format!("{rel}/"), files);
        } else {
            files.push((rel, fs::read(&path).unwrap()));
        }
    }
}

/// This repo's `parts/` as `dir/parts`, as [`orbe_scratch::link_parts`] links them, and a copy
/// of its `registry.jsonc`. With that file, a Block in `dir/blocks/` reads that `parts/` as a
/// Block in this repo does.
pub fn link_parts(dir: &Path) {
    orbe_scratch::link_parts(dir);
    fs::copy(repo().join("registry.jsonc"), dir.join("registry.jsonc")).unwrap();
}

/// `each` of every item, in the items' order, run on up to four threads at once. A test that
/// loops over every part or Block spends most of its time waiting on one `orbe` process at a
/// time, so the items run side by side. The first panic, in the items' order, is the test's.
pub fn in_parallel<T: Sync, R: Send>(items: &[T], each: impl Fn(&T) -> R + Sync) -> Vec<R> {
    in_parallel_with(items, || (), |(), item| each(item))
}

/// [`in_parallel`], where each thread first makes its own `state`, such as a project folder,
/// and hands it to `each` for every item it runs.
pub fn in_parallel_with<T: Sync, S, R: Send>(
    items: &[T],
    new_state: impl Fn() -> S + Sync,
    each: impl Fn(&mut S, &T) -> R + Sync,
) -> Vec<R> {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .clamp(1, 4);
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, std::thread::Result<R>)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    let mut state = None;
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(at) else {
                            return done;
                        };
                        let result = catch_unwind(AssertUnwindSafe(|| {
                            each(state.get_or_insert_with(&new_state), item)
                        }));
                        done.push((at, result));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect()
    });
    done.sort_by_key(|(at, _)| *at);
    done.into_iter()
        .map(|(_, result)| result.unwrap_or_else(|panic| resume_unwind(panic)))
        .collect()
}
