//! `orbe.jsonc`, the project file. It marks the project's folder, the root every command finds
//! by looking upward for it. It lists the catalogs the project uses and each part `orbe add` or
//! `orbe update` wrote into `parts/`, with its version and the hash of the copy as it was
//! published. `orbe add` writes it in the folder it runs in when no folder above holds one.
//!
//! A copy's hash is the folder hash a registry record stores, over every file in
//! `parts/<id>/`. A board's copy holds the copies of the parts it is built from in its own
//! `parts/`, so its hash covers them too, and a board updates as one unit.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use orbe_scene::Version;
use serde_json::Value;

pub(crate) const NAME: &str = orbe_scene::PROJECT_FILE;
/// The shape of the file. A newer one is refused with a hint to update orbe.
const FORMAT: u64 = 1;

/// What `orbe.jsonc` holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Project {
    pub(crate) catalogs: Vec<String>,
    pub(crate) parts: BTreeMap<String, Entry>,
}

/// One part `orbe add` or `orbe update` wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) version: String,
    /// The hash of the copy as published, `sha256:<hex>`.
    pub(crate) hash: String,
}

/// A new project's file, which reads the official catalog.
impl Default for Project {
    fn default() -> Project {
        Project {
            catalogs: vec![orbe_scene::REGISTRY.to_string()],
            parts: BTreeMap::new(),
        }
    }
}

/// The nearest folder above `start`, `start` first, that holds `orbe.jsonc`.
pub(crate) fn root_above(start: &Path) -> Option<PathBuf> {
    orbe_scene::project_root(&orbe_scene::Files::disk(), start)
}

/// The project file in `root`. `Ok(None)` when there is none. An error is the message for a
/// file that does not read, which names what is wrong.
pub(crate) fn read(root: &Path) -> Result<Option<Project>, String> {
    let path = root.join(NAME);
    let bytes = match orbe_scene::read_file(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("cannot read {NAME}: {error}")),
    };
    let text = String::from_utf8(bytes).map_err(|_| format!("{NAME} is not UTF-8 text"))?;
    parse(&text).map(Some)
}

/// Reads the text of `orbe.jsonc`.
pub(crate) fn parse(text: &str) -> Result<Project, String> {
    let value =
        jsonc_parser::parse_to_serde_value::<Value>(text, &jsonc_parser::ParseOptions::default())
            .map_err(|error| format!("{NAME} is not JSONC: {error}"))?;
    let Value::Object(top) = value else {
        return Err(format!("{NAME} is not an object"));
    };
    if let Some(key) = top
        .keys()
        .find(|key| !["format", "catalogs", "parts"].contains(&key.as_str()))
    {
        return Err(format!(
            "{NAME} has the key `{key}`, and this orbe reads `format`, `catalogs` and `parts`"
        ));
    }
    match top.get("format").map(Value::as_u64) {
        Some(Some(FORMAT)) => {}
        Some(Some(format)) if format > FORMAT => {
            return Err(format!(
                "{NAME} is format {format}, and this orbe reads format {FORMAT}; this project needs a newer orbe"
            ));
        }
        _ => return Err(format!("{NAME} has no `\"format\": {FORMAT}`")),
    }
    let mut project = Project {
        catalogs: Vec::new(),
        parts: BTreeMap::new(),
    };
    match top.get("catalogs") {
        None => {}
        Some(Value::Array(names)) => {
            for name in names {
                match name.as_str() {
                    Some(name) if orbe_scene::is_registry_name(name) => {
                        project.catalogs.push(name.to_string());
                    }
                    _ => {
                        return Err(format!(
                            "{NAME} lists the catalog {name}, which is not a name such as `@orbefab`"
                        ));
                    }
                }
            }
        }
        Some(_) => return Err(format!("{NAME}'s `catalogs` is not a list")),
    }
    match top.get("parts") {
        None => {}
        Some(Value::Object(parts)) => {
            for (id, entry) in parts {
                if !orbe_scene::is_id(id) {
                    return Err(format!("{NAME} lists `{id}`, which is not a part id"));
                }
                project.parts.insert(id.clone(), entry_of(id, entry)?);
            }
        }
        Some(_) => return Err(format!("{NAME}'s `parts` is not an object")),
    }
    Ok(project)
}

fn entry_of(id: &str, value: &Value) -> Result<Entry, String> {
    let field = |key: &str| value.get(key).and_then(Value::as_str);
    let version = field("version")
        .and_then(Version::parse)
        .ok_or_else(|| format!("{NAME} gives `{id}` no `version` of three numbers"))?;
    let hash = field("hash").filter(|hash| is_hash(hash)).ok_or_else(|| {
        format!("{NAME} gives `{id}` no `hash` such as `sha256:` and 64 hex digits")
    })?;
    if let Value::Object(map) = value
        && let Some(key) = map
            .keys()
            .find(|key| !["version", "hash"].contains(&key.as_str()))
    {
        return Err(format!(
            "{NAME} gives `{id}` the key `{key}`, and a part takes `version` and `hash`"
        ));
    }
    Ok(Entry {
        version: version.to_string(),
        hash: hash.to_string(),
    })
}

fn is_hash(text: &str) -> bool {
    text.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// The text orbe writes. It keeps no comment a person added, since orbe writes the whole file.
pub(crate) fn text(project: &Project) -> String {
    let mut out = String::from(
        "// The orbe project file. orbe finds the project's folder by it. `orbe add` and\n\
         // `orbe update` write `parts`: each part they added, its version, and the hash of its\n\
         // files as published.\n{\n",
    );
    out.push_str(&format!("  \"format\": {FORMAT},\n"));
    let catalogs: Vec<String> = project
        .catalogs
        .iter()
        .map(|name| format!("\"{name}\""))
        .collect();
    out.push_str(&format!("  \"catalogs\": [{}],\n", catalogs.join(", ")));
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

    #[test]
    fn the_written_text_reads_back() {
        let mut project = Project::default();
        assert_eq!(parse(&text(&project)).unwrap(), project);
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
        assert_eq!(parse(&written).unwrap(), project);
        assert!(
            written.contains("\"led-5mm\": { \"version\": \"0.3.4\""),
            "{written}"
        );
    }

    #[test]
    fn a_file_this_orbe_cannot_read_says_why() {
        for (text, says) in [
            ("[]", "is not an object"),
            ("{}", "no `\"format\": 1`"),
            ("{ \"format\": 2 }", "needs a newer orbe"),
            ("{ \"format\": 1, \"scenes\": [] }", "the key `scenes`"),
            (
                "{ \"format\": 1, \"catalogs\": [\"orbefab\"] }",
                "the catalog",
            ),
            (
                "{ \"format\": 1, \"parts\": { \"led-5mm\": { \"version\": \"1\" } } }",
                "no `version`",
            ),
            (
                "{ \"format\": 1, \"parts\": { \"led-5mm\": { \"version\": \"0.1.0\", \"hash\": \"x\" } } }",
                "no `hash`",
            ),
        ] {
            let error = parse(text).unwrap_err();
            assert!(error.contains(says), "{text}: {error}");
        }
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
