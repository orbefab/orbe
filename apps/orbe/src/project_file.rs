//! `orbe.jsonc`, the project file. It marks the project's folder, the root every command finds
//! by looking upward for it. It names the oldest orbe that reads the project, and lists each part
//! `orbe add` or `orbe update` wrote into `parts/`, with its version and the hash of the copy as
//! it was published. `orbe add` writes it in the folder it runs in when no folder above holds one.
//!
//! A copy's hash is the folder hash a registry record stores, over every file in
//! `parts/<id>/`. A board's copy holds the copies of the parts it is built from in its own
//! `parts/`, so its hash covers them too, and a board updates as one unit.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(crate) use orbe_scene::{
    PROJECT_FILE as NAME, ProjectFile as Project, ProjectFileUnread as Unread, ProjectPart as Entry,
};

/// The nearest folder above `start`, `start` first, that holds `orbe.jsonc`.
pub(crate) fn root_above(start: &Path) -> Option<PathBuf> {
    orbe_scene::project_root(&orbe_scene::Files::disk(), start)
}

/// The project file in `root`, read as `orbe check` reads it. `Ok(None)` when there is none.
pub(crate) fn read(root: &Path) -> Result<Option<Project>, Unread> {
    orbe_scene::project_file(&orbe_scene::Files::disk(), root)
}

/// The text orbe writes. It keeps no comment a person added, since orbe writes the whole file.
pub(crate) fn text(project: &Project) -> String {
    let mut out = String::from(
        "// The orbe project file. orbe finds the project's folder by it. `orbe add` and\n\
         // `orbe update` write `orbe`, the oldest orbe that reads the project, and `parts`: each\n\
         // part they added, its version, and the hash of its files as published.\n{\n",
    );
    out.push_str(&format!("  \"format\": {},\n", orbe_scene::PROJECT_FORMAT));
    if let Some(orbe) = project.orbe {
        out.push_str(&format!("  \"orbe\": \"{orbe}\",\n"));
    }
    if project.parts.is_empty() {
        out.push_str("  \"parts\": {}\n");
    } else {
        out.push_str("  \"parts\": {\n");
        let last = project.parts.len() - 1;
        for (index, (id, entry)) in project.parts.iter().enumerate() {
            let comma = if index == last { "" } else { "," };
            out.push_str(&format!(
                "    \"{id}\": {{ \"version\": \"{}\", \"hash\": \"{}\" }}{comma}\n",
                entry.version, entry.hash
            ));
        }
        out.push_str("  }\n");
    }
    out.push_str("}\n");
    out
}

/// Writes `orbe.jsonc` in `root` whole, through a file beside it, so a reader never sees half.
/// A link at that path is refused, since orbe writes nothing through a link.
pub(crate) fn write(root: &Path, project: &Project) -> io::Result<()> {
    let path = root.join(NAME);
    if fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(io::Error::other(format!(
            "{} is a link, and orbe writes nothing through a link",
            path.display()
        )));
    }
    let tmp = root.join(format!(".{NAME}-{}", std::process::id()));
    fs::write(&tmp, text(project))?;
    fs::rename(&tmp, &path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// The hash of a copy's files, as a registry record's folder hash: every file below `dir` by
/// its `/` path, a board's nested copies included. A link counts by where it points, so
/// replacing a file with a link is an edit.
pub(crate) fn copy_hash(dir: &Path) -> io::Result<String> {
    let files = copy_files(dir)?;
    Ok(orbe_scene::hash_files(
        files
            .iter()
            .map(|(path, bytes)| (path.as_str(), bytes.as_slice())),
    ))
}

/// [`copy_hash`] without the files a system or an editor leaves beside a part's own. A registry
/// publishes no hidden file, so the hash of an untouched copy is the same.
pub(crate) fn part_hash(dir: &Path) -> io::Result<String> {
    let left = |name: &str| name.starts_with('.') || name.ends_with('~');
    let mut files = copy_files(dir)?;
    files.retain(|path, _| !path.split('/').any(left));
    Ok(orbe_scene::hash_files(
        files
            .iter()
            .map(|(path, bytes)| (path.as_str(), bytes.as_slice())),
    ))
}

/// Every file below `dir`, by its `/` path from `dir`. A link is the bytes `link:` and where
/// it points, never followed.
pub(crate) fn copy_files(dir: &Path) -> io::Result<BTreeMap<String, Vec<u8>>> {
    let mut out = BTreeMap::new();
    walk(dir, "", &mut out)?;
    Ok(out)
}

fn walk(dir: &Path, prefix: &str, out: &mut BTreeMap<String, Vec<u8>>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let rel = format!("{prefix}{name}");
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            let target = fs::read_link(entry.path())?;
            out.insert(rel, format!("link:{}", target.display()).into_bytes());
        } else if kind.is_dir() {
            walk(&entry.path(), &format!("{rel}/"), out)?;
        } else {
            out.insert(rel, orbe_scene::read_file(&entry.path())?);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Project {
        let files = orbe_scene::Files::memory([(NAME, text.as_bytes().to_vec())]);
        orbe_scene::project_file(&files, Path::new(""))
            .unwrap()
            .unwrap()
    }

    #[test]
    fn the_written_text_reads_back() {
        let mut project = Project::default();
        assert_eq!(parse(&text(&project)), project);
        project.orbe = orbe_scene::Version::parse("0.2.0");
        project.parts.insert(
            "led-5mm".into(),
            Entry {
                version: "0.3.4".into(),
                hash: format!("sha256:{}", "a".repeat(64)),
            },
        );
        project.parts.insert(
            "nano-board".into(),
            Entry {
                version: "0.2.9".into(),
                hash: format!("sha256:{}", "b".repeat(64)),
            },
        );
        let written = text(&project);
        assert_eq!(parse(&written), project);
        assert!(
            written.contains("\"led-5mm\": { \"version\": \"0.3.4\""),
            "{written}"
        );
    }

    #[test]
    fn a_copy_hash_is_the_registry_folder_hash_and_sees_every_edit() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("part.jsonc"), "{}\n").unwrap();
        fs::create_dir_all(dir.path().join("parts/led")).unwrap();
        fs::write(dir.path().join("parts/led/part.jsonc"), "{ }\n").unwrap();
        let hash = copy_hash(dir.path()).unwrap();
        let want = orbe_scene::hash_files(
            [
                ("part.jsonc", b"{}\n".as_slice()),
                ("parts/led/part.jsonc", b"{ }\n".as_slice()),
            ]
            .into_iter(),
        );
        assert_eq!(hash, want);
        fs::write(dir.path().join("parts/led/part.jsonc"), "{}\n").unwrap();
        assert_ne!(copy_hash(dir.path()).unwrap(), hash, "a nested edit shows");
    }
}
