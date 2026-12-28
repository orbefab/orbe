//! `get --out` of an SD card: its files on the disk. The session's process writes them, a piece at
//! a time, so any amount comes out in little memory. The names come from the card, where a sketch
//! may write any bytes, so no name leads out of the folder the command names, and no file that is
//! there already is written over.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use orbe_scene::fat32::{Found, Unread};
use orbe_session::{Code, Data, Error, Taken};

/// Whether `name` is one name in a folder on every system.
fn one_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.contains(['/', '\\', ':'])
        && !name.contains(char::is_control)
}

/// `path` on the card as the names in it, or an error that names it.
fn names(path: &str) -> Result<Vec<&str>, String> {
    let names: Vec<&str> = path.split('/').collect();
    if names.iter().all(|name| one_name(name)) {
        return Ok(names);
    }
    Err(format!(
        "the card has a file named {path:?}, which is no name for a file here, so nothing was written"
    ))
}

fn there(path: &Path) -> String {
    format!(
        "`{}` is there already, and orbe does not write over it. name another place, or move it away",
        path.display()
    )
}

/// Where the files go: `out` as the command has it, from the folder `cwd`. `read` gives a file's
/// bytes in pieces, and `stopped` says that nobody waits for them any more.
struct Save<'a, R> {
    cwd: &'a Path,
    out: &'a Path,
    read: R,
    stopped: &'a dyn Fn() -> bool,
}

/// Writes what `taken` holds to `out`.
pub(super) fn save(
    taken: &Taken,
    cwd: &Path,
    out: &Path,
    stopped: &dyn Fn() -> bool,
) -> Result<Data, Error> {
    let to = Save {
        cwd,
        out,
        read: |found: &Found| taken.card.pieces(found),
        stopped,
    };
    let wrote = match taken.files.as_slice() {
        [found] if taken.one => to.one(found),
        files => to.all(files),
    };
    let files = taken.files.iter().filter(|found| !found.folder);
    Ok(Data::Taken {
        target: taken.target.clone(),
        files: files.clone().count(),
        bytes: files.map(|found| u64::from(found.size)).sum(),
        wrote: wrote.map_err(|why| Error::new(Code::IoError, why, ""))?,
    })
}

impl<P: Iterator<Item = Vec<u8>>, R: Fn(&Found) -> Result<P, Unread>> Save<'_, R> {
    /// Writes `file` at `place`. One that does not get to its end is taken away again.
    fn write(&self, place: &Path, file: &Found) -> Result<(), String> {
        let shown = place.display();
        let pieces = (self.read)(file).map_err(|why| why.to_string())?;
        let at = self.cwd.join(place);
        let failed = |error: std::io::Error| format!("cannot write `{shown}`: {error}");
        // It makes the file or fails, and follows no link that stands there.
        let mut made = (fs::OpenOptions::new().write(true).create_new(true))
            .open(&at)
            .map_err(|error| match error.kind() {
                ErrorKind::AlreadyExists => there(place),
                _ => failed(error),
            })?;
        let write = || {
            for piece in pieces {
                if (self.stopped)() {
                    return Err(format!("stopped while it wrote `{shown}`"));
                }
                made.write_all(&piece).map_err(failed)?;
            }
            Ok(())
        };
        write().map_err(|why| match fs::remove_file(&at) {
            Ok(()) => why,
            Err(_) => format!("{why}, and a part of that file is left there"),
        })
    }

    fn make(&self, folder: &Path) -> Result<(), String> {
        fs::create_dir_all(self.cwd.join(folder))
            .map_err(|error| format!("cannot make the folder `{}`: {error}", folder.display()))
    }

    /// Writes `found` to `out`, or into `out` when that is a folder.
    fn one(&self, found: &Found) -> Result<String, String> {
        let out = self.out;
        let folder =
            self.cwd.join(out).is_dir() || out.as_os_str().as_encoded_bytes().ends_with(b"/");
        let place = if folder {
            let names = names(&found.path)?;
            self.make(out)?;
            out.join(names.last().expect("a path has a name"))
        } else {
            out.to_path_buf()
        };
        self.write(&place, found)?;
        Ok(place.display().to_string())
    }

    /// Writes `files` into the folder `out`, each at its path on the card. It writes none of them
    /// when one has no place there. When one then fails, the message says which are written.
    fn all(&self, files: &[Found]) -> Result<String, String> {
        let mut places: Vec<PathBuf> = Vec::new();
        for file in files {
            let mut place = self.out.to_path_buf();
            place.extend(names(&file.path)?);
            match fs::symlink_metadata(self.cwd.join(&place)) {
                Ok(meta) if file.folder && meta.is_dir() => {}
                Ok(_) => return Err(there(&place)),
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(format!("cannot read `{}`: {error}", place.display())),
            }
            places.push(place);
        }
        self.make(self.out)?;
        let total = files.iter().filter(|file| !file.folder).count();
        let mut wrote = 0;
        for (file, place) in files.iter().zip(&places) {
            let made = if file.folder {
                match fs::create_dir(self.cwd.join(place)) {
                    // The check above saw a folder of its own there, and a link is none.
                    Err(error) if error.kind() != ErrorKind::AlreadyExists => Err(format!(
                        "cannot make the folder `{}`: {error}",
                        place.display()
                    )),
                    _ => Ok(()),
                }
            } else {
                self.write(place, file).map(|()| wrote += 1)
            };
            made.map_err(|why| {
                format!(
                    "{why}. `{}` has {wrote} of the card's {total} files, the first ones `get` lists, and none of the rest",
                    self.out.display()
                )
            })?;
        }
        Ok(self.out.display().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, size: u32) -> Found {
        Found {
            path: path.into(),
            folder: false,
            size,
            first: 0,
        }
    }

    fn folder(path: &str) -> Found {
        Found {
            folder: true,
            ..file(path, 0)
        }
    }

    type Pieces = std::vec::IntoIter<Vec<u8>>;
    type Read = fn(&Found) -> Result<Pieces, Unread>;

    /// Each byte of a file is the last letter of its name, in pieces of one.
    fn pieces(found: &Found) -> Result<Pieces, Unread> {
        let last = *found.path.as_bytes().last().unwrap_or(&0);
        Ok(vec![vec![last]; found.size as usize].into_iter())
    }

    fn save_all(files: &[Found], out: &Path) -> Result<String, String> {
        to(out, &|| false).all(files)
    }

    fn save_one(file: &Found, out: &Path) -> Result<String, String> {
        to(out, &|| false).one(file)
    }

    fn to<'a>(out: &'a Path, stopped: &'a dyn Fn() -> bool) -> Save<'a, Read> {
        Save {
            cwd: Path::new(""),
            out,
            read: pieces,
            stopped,
        }
    }

    /// What was written before a failure stays, whole, and the file it stopped in goes.
    #[test]
    fn a_failure_says_what_is_written_and_leaves_no_part_of_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("saved");
        let files = [file("a", 3), folder("f"), file("f/b", 3), file("c", 3)];
        let left = std::cell::Cell::new(4);
        let stopped = || left.replace(left.get() - 1) == 0;
        let why = to(&out, &stopped).all(&files).unwrap_err();
        assert!(why.contains("stopped while it wrote"), "{why}");
        assert!(why.contains("has 1 of the card's 3 files"), "{why}");
        assert_eq!(fs::read(out.join("a")).unwrap(), b"aaa");
        assert!(!out.join("f/b").exists() && !out.join("c").exists());
    }

    #[test]
    fn a_card_goes_into_the_folder_and_over_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("saved");
        let files = [file("log.csv", 3), folder("web"), file("web/a.txt", 1)];
        assert!(save_all(&files, &out).unwrap().ends_with("saved"));
        assert_eq!(fs::read(out.join("web/a.txt")).unwrap(), b"t");
        fs::remove_file(out.join("log.csv")).unwrap();
        fs::write(out.join("web/a.txt"), "mine").unwrap();
        let refused = save_all(&files, &out).unwrap_err();
        assert!(refused.contains("a.txt` is there already"), "{refused}");
        assert!(!out.join("log.csv").exists(), "none is written");
        assert_eq!(fs::read(out.join("web/a.txt")).unwrap(), b"mine");
        assert!(save_one(&files[2], &out.join("web/a.txt")).is_err());
        save_one(&files[0], &out).unwrap();
        assert_eq!(fs::read(out.join("log.csv")).unwrap(), b"vvv");
    }

    #[test]
    fn no_name_on_a_card_leads_out_of_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("saved");
        for name in [
            "../a",
            "/a",
            "a/../../b",
            "..",
            "a\\..\\b",
            "",
            "a//b",
            "a\0b",
            "C:x",
        ] {
            let files = [file("good", 1), file(name, 1)];
            assert!(save_all(&files, &out).is_err(), "{name:?}");
            assert!(save_one(&files[1], &out.join("")).is_err(), "{name:?}");
        }
        assert!(!out.join("good").exists());
    }

    /// A link that stands where the card has a folder leads elsewhere, so it is refused.
    #[cfg(unix)]
    #[test]
    fn a_link_in_the_folder_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let (out, away) = (dir.path().join("saved"), dir.path().join("away"));
        fs::create_dir(&out).unwrap();
        fs::create_dir(&away).unwrap();
        std::os::unix::fs::symlink(&away, out.join("web")).unwrap();
        std::os::unix::fs::symlink(away.join("x"), out.join("log.csv")).unwrap();
        assert!(save_all(&[folder("web"), file("web/a", 1)], &out).is_err());
        assert!(save_all(&[file("log.csv", 1)], &out).is_err());
        assert!(save_one(&file("log.csv", 1), &out).is_err());
        assert_eq!(fs::read_dir(&away).unwrap().count(), 0);
    }
}
