//! The repo's `parts/` for a test project, as hard links to one copy per test run.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;
use std::{env, fs, io};

/// What the name of every run's copy starts with, in the system temp folder.
const COPIES: &str = "orbe-parts-";

/// A copy older than this is one of a run that has ended.
const STALE: Duration = Duration::from_secs(6 * 60 * 60);

/// This test run's copy of the repo's `parts/`. Its files are read-only, and a hard link to one
/// is that file, so a test that writes a linked file in place fails there. It changes neither
/// the checkout nor the parts another test reads. A test that edits a file removes it first, or
/// copies it.
///
/// Nextest runs every test in a process of its own. The first that asks makes the copy, and the
/// rest of the run reads it. It is in the system temp folder, beside the test projects, because
/// a hard link cannot lead to another disk. A later run removes it once it is stale.
pub fn parts() -> &'static Path {
    static COPY: OnceLock<PathBuf> = OnceLock::new();
    COPY.get_or_init(|| {
        let run = env::var("NEXTEST_RUN_ID").ok();
        let shared = run.map(|run| env::temp_dir().join(format!("{COPIES}{run}")));
        if let Some(shared) = &shared
            && shared.is_dir()
        {
            return shared.clone();
        }
        let made = tempfile::Builder::new()
            .prefix(COPIES)
            .tempdir()
            .expect("a temp folder");
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../parts");
        remove_stale(made.path());
        copy_read_only(&repo, made.path());
        let made = made.keep();
        // Without nextest there is no run to share the copy with.
        let Some(shared) = shared else {
            return made;
        };
        // A rename onto a folder that holds files fails, so of two tests that made a copy at
        // once, the second reads the first's.
        if fs::rename(&made, &shared).is_err() {
            assert!(shared.is_dir(), "no copy at {}", shared.display());
            let _ = fs::remove_dir_all(&made);
        }
        shared
    })
}

/// This run's [`parts`] as `dir/parts`, each file a hard link. A project reads no link that
/// leads out of its folder, and a hard link is a file, so the project reads the catalog as its
/// own copies.
pub fn link_parts(dir: &Path) {
    link_dir(parts(), &dir.join("parts"));
}

/// Part `id` of this run's [`parts`] as the folder `to`. Its `part.jsonc` is a copy of its own,
/// since that is the file tests edit, and every other file is a hard link.
pub fn link_part(id: &str, to: &Path) {
    each_file(&parts().join(id), to, &|from, to| {
        if from.ends_with("part.jsonc") {
            fs::write(to, fs::read(from)?)
        } else {
            hard_link(from, to)
        }
    });
}

/// Every file below `from` as the same path below `to`, each a hard link, or a copy where a link
/// cannot be made.
pub fn link_dir(from: &Path, to: &Path) {
    each_file(from, to, &hard_link);
}

fn hard_link(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to).or_else(|_| fs::copy(from, to).map(drop))
}

fn copy_read_only(from: &Path, to: &Path) {
    each_file(from, to, &|from, to| {
        fs::copy(from, to)?;
        let mut bits = fs::metadata(to)?.permissions();
        bits.set_readonly(true);
        fs::set_permissions(to, bits)
    });
}

fn each_file(from: &Path, to: &Path, put: &dyn Fn(&Path, &Path) -> io::Result<()>) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let (from, to) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type().unwrap().is_dir() {
            each_file(&from, &to, put);
        } else {
            // One already there may be a link to the copy every test reads.
            let _ = fs::remove_file(&to);
            put(&from, &to).unwrap_or_else(|err| panic!("{}: {err}", to.display()));
        }
    }
}

/// Removes each copy made long before `made`, a folder just made.
fn remove_stale(made: &Path) {
    let Ok(now) = fs::metadata(made).and_then(|meta| meta.modified()) else {
        return;
    };
    let Ok(entries) = fs::read_dir(env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = (entry.file_name().to_str()).is_some_and(|name| name.starts_with(COPIES));
        let stale = (entry.metadata().and_then(|meta| meta.modified()))
            .is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > STALE));
        if ours && stale {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Root writes a read-only file, so the write lands there and only the checkout is safe.
    #[test]
    fn a_test_that_writes_a_linked_part_changes_nothing_in_the_checkout() {
        let model = "led-5mm/part.jsonc";
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../parts");
        let before = fs::read(repo.join(model)).unwrap();
        let project = crate::Scratch::new();
        link_parts(&project);
        let linked = project.join("parts").join(model);
        assert_eq!(fs::read(&linked).unwrap(), before);
        assert!(fs::metadata(&linked).unwrap().permissions().readonly());
        let as_root = fs::write(project.join("probe"), "").is_ok() && {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(project.join("probe"), fs::Permissions::from_mode(0o000)).unwrap();
            fs::read(project.join("probe")).is_ok()
        };
        if !as_root {
            assert!(
                fs::write(&linked, "mine").is_err(),
                "a write in place lands"
            );
        }
        fs::remove_file(&linked).unwrap();
        fs::write(&linked, "mine").unwrap();
        assert_eq!(fs::read(repo.join(model)).unwrap(), before);
        assert_eq!(fs::read(parts().join(model)).unwrap(), before);
    }
}
