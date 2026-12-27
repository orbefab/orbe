//! `get --out` of an SD card: its files on the disk. The names come from the card, where a sketch
//! may write any bytes, so no name leads out of the folder the command names, and no file that is
//! there already is written over.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use orbe_session::CardFile;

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

fn write(path: &Path, file: &CardFile) -> Result<(), String> {
    let bytes = (file.bytes()).ok_or_else(|| format!("{} came with no bytes", file.path))?;
    let failed = |error: std::io::Error| match error.kind() {
        ErrorKind::AlreadyExists => there(path),
        _ => format!("cannot write `{}`: {error}", path.display()),
    };
    // It makes the file or fails, and follows no link that stands there.
    let mut made = (fs::OpenOptions::new().write(true).create_new(true))
        .open(path)
        .map_err(failed)?;
    made.write_all(&bytes).map_err(failed)
}

/// Writes `found` to `out`, or into `out` when that is a folder.
pub(super) fn one(found: &CardFile, out: &Path) -> Result<String, String> {
    let folder = out.is_dir() || out.as_os_str().as_encoded_bytes().ends_with(b"/");
    let path = if folder {
        make(out)?;
        out.join(names(&found.path)?.last().expect("a path has a name"))
    } else {
        out.to_path_buf()
    };
    write(&path, found)?;
    Ok(format!("{}, {} bytes", path.display(), found.size))
}

fn make(folder: &Path) -> Result<(), String> {
    fs::create_dir_all(folder)
        .map_err(|error| format!("cannot make the folder `{}`: {error}", folder.display()))
}

/// Writes `files` into the folder `out`, each at its path on the card. It writes none of them
/// when one has no place there.
pub(super) fn all(files: &[CardFile], out: &Path) -> Result<String, String> {
    let mut places: Vec<PathBuf> = Vec::new();
    for file in files {
        let mut place = out.to_path_buf();
        place.extend(names(&file.path)?);
        match fs::symlink_metadata(&place) {
            Ok(meta) if file.folder && meta.is_dir() => {}
            Ok(_) => return Err(there(&place)),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(format!("cannot read `{}`: {error}", place.display())),
        }
        places.push(place);
    }
    make(out)?;
    let mut wrote = 0;
    for (file, place) in files.iter().zip(&places) {
        if !file.folder {
            write(place, file)?;
            wrote += 1;
            continue;
        }
        match fs::create_dir(place) {
            // The check above saw a folder of its own there, and a link is none.
            Err(error) if error.kind() != ErrorKind::AlreadyExists => {
                return Err(format!(
                    "cannot make the folder `{}`: {error}",
                    place.display()
                ));
            }
            _ => {}
        }
    }
    let s = if wrote == 1 { "" } else { "s" };
    Ok(format!("{}, {wrote} file{s}", out.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> CardFile {
        CardFile {
            path: path.into(),
            folder: false,
            size: text.len() as u32,
            hex: Some(text.bytes().map(|byte| format!("{byte:02x}")).collect()),
        }
    }

    fn folder(path: &str) -> CardFile {
        CardFile {
            path: path.into(),
            folder: true,
            size: 0,
            hex: None,
        }
    }

    #[test]
    fn a_card_goes_into_the_folder_and_over_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("saved");
        let files = [
            file("log.csv", "1,2"),
            folder("web"),
            file("web/a.txt", "a"),
        ];
        assert!(all(&files, &out).unwrap().ends_with("saved, 2 files"));
        assert_eq!(fs::read(out.join("web/a.txt")).unwrap(), b"a");
        fs::remove_file(out.join("log.csv")).unwrap();
        fs::write(out.join("web/a.txt"), "mine").unwrap();
        let refused = all(&files, &out).unwrap_err();
        assert!(refused.contains("a.txt` is there already"), "{refused}");
        assert!(!out.join("log.csv").exists(), "none is written");
        assert_eq!(fs::read(out.join("web/a.txt")).unwrap(), b"mine");
        assert!(one(&files[2], &out.join("web/a.txt")).is_err());
        one(&files[0], &out).unwrap();
        assert_eq!(fs::read(out.join("log.csv")).unwrap(), b"1,2");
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
            let files = [file("good", "1"), file(name, "2")];
            assert!(all(&files, &out).is_err(), "{name:?}");
            assert!(one(&files[1], &out.join("")).is_err(), "{name:?}");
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
        assert!(all(&[folder("web"), file("web/a", "1")], &out).is_err());
        assert!(all(&[file("log.csv", "1")], &out).is_err());
        assert!(one(&file("log.csv", "1"), &out).is_err());
        assert_eq!(fs::read_dir(&away).unwrap().count(), 0);
    }
}
