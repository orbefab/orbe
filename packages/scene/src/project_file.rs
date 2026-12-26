//! `orbe.jsonc`, the project file, as every command reads it. A scene command and `orbe add`
//! refuse the same file with the same message, so an older orbe never works on half of a
//! project a newer one wrote.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use crate::Version;
use crate::diagnostic::Findings;
use crate::files::{Files, utf8};
use crate::source::{FileId, Sources, Span};
use crate::syntax::{self, Json, Node};

/// The file that marks a project's root. `orbe add` writes it in the folder it runs in when
/// no folder above holds one.
pub const PROJECT_FILE: &str = "orbe.jsonc";

/// The shape of the file this orbe reads and writes.
pub const PROJECT_FORMAT: u32 = 1;

/// The command that installs the newest orbe, which a refusal of a newer project gives.
pub const UPDATE: &str = "curl -fsSL https://orbefab.com/orbe/install.sh | sh";

/// The version of this orbe.
pub fn this_orbe() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("the package version is three numbers")
}

/// What `orbe.jsonc` holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectFile {
    /// The oldest orbe that reads the project. `None` in a file with no `orbe`.
    pub orbe: Option<Version>,
    pub parts: BTreeMap<String, ProjectPart>,
}

/// One part `orbe add` or `orbe update` wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectPart {
    pub version: String,
    /// The hash of the copy as published, `sha256:<hex>`.
    pub hash: String,
}

/// Why `orbe.jsonc` does not read, and how to fix it. No hint removes the file, since it is the
/// only record of each part's version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectFileUnread {
    pub message: String,
    pub hint: String,
}

/// [`ProjectFileUnread`], with where in the file it is.
pub(crate) struct Refusal {
    pub(crate) span: Span,
    pub(crate) unread: ProjectFileUnread,
}

/// The project file in the folder `root`. `Ok(None)` when it holds none.
pub fn project_file(files: &Files, root: &Path) -> Result<Option<ProjectFile>, ProjectFileUnread> {
    read(files, root, &mut Sources::new(root)).map_err(|refusal| refusal.unread)
}

/// [`project_file`], with the file added to `sources`.
pub(crate) fn read(
    files: &Files,
    root: &Path,
    sources: &mut Sources,
) -> Result<Option<ProjectFile>, Refusal> {
    let path = root.join(PROJECT_FILE);
    let text = match files.read_inside(&path, root) {
        Ok(Some(bytes)) => utf8(bytes).map_err(|_| format!("{PROJECT_FILE} is not UTF-8 text")),
        Ok(None) => Err(format!(
            "{PROJECT_FILE} is a link that leads out of the project's folder, and a project reads only inside its own folder"
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => Err(format!("cannot read {PROJECT_FILE}: {error}")),
    };
    match text {
        Ok(text) => {
            let file = sources.add(&path, text);
            decode(sources, file).map(Some)
        }
        Err(message) => {
            let file = sources.add(&path, String::new());
            Err(wrong(Span::start_of(file), message))
        }
    }
}

/// A file that says something wrong, with what.
fn wrong(span: Span, message: String) -> Refusal {
    let hint = format!(
        "fix that in {PROJECT_FILE}, and keep the file, since it records each part's version"
    );
    Refusal {
        span,
        unread: ProjectFileUnread { message, hint },
    }
}

/// A file only a newer orbe reads.
fn newer(span: Span, message: String) -> Refusal {
    Refusal {
        span,
        unread: ProjectFileUnread {
            message,
            hint: UPDATE.into(),
        },
    }
}

/// A key this orbe does not know.
fn unknown_key(span: Span, message: String) -> Refusal {
    Refusal {
        span,
        unread: ProjectFileUnread {
            message,
            hint: format!(
                "{}, and `{UPDATE}` installs the newest",
                crate::shape::NEWER_MAY_READ
            ),
        },
    }
}

/// Reads the file. `orbe`, the oldest orbe that reads the project, comes before any other key,
/// since a newer orbe may have written the rest.
fn decode(sources: &Sources, file: FileId) -> Result<ProjectFile, Refusal> {
    let mut findings = Findings::default();
    let node = syntax::parse(sources, file, &mut findings);
    if let Some(at) = node.as_ref().and_then(|node| node.get("orbe"))
        && let Some(need) = at.str().and_then(Version::parse)
        && need > this_orbe()
    {
        return Err(newer(
            at.span,
            format!(
                "this project needs orbe {need} or newer, and this is orbe {}",
                this_orbe()
            ),
        ));
    }
    let props = node.as_ref().and_then(Node::props);
    if let Some(prop) = props.and_then(|props| props.iter().find(|p| p.key == "catalogs")) {
        return Err(Refusal {
            span: prop.key_span,
            unread: ProjectFileUnread {
                message: format!("{PROJECT_FILE} has the key `catalogs`, which orbe does not read"),
                hint: format!(
                    "remove `catalogs` and its value from {PROJECT_FILE}, and keep the rest"
                ),
            },
        });
    }
    if let Some((span, line, message)) = findings.first(sources) {
        return Err(wrong(
            span,
            format!("{PROJECT_FILE} is not JSONC orbe reads. line {line}: {message}"),
        ));
    }
    let Some((node, props)) = node.as_ref().zip(props) else {
        let span = node.map_or(Span::start_of(file), |node| node.span);
        return Err(wrong(span, format!("{PROJECT_FILE} is not an object")));
    };
    let format = node.get("format");
    match format.and_then(|f| Some((f.span, f.number()?))) {
        Some((_, have)) if have == f64::from(PROJECT_FORMAT) => {}
        Some((span, have)) if have > f64::from(PROJECT_FORMAT) => {
            return Err(newer(
                span,
                format!(
                    "{PROJECT_FILE} is format {have}, and this orbe reads format {PROJECT_FORMAT}; this project needs a newer orbe"
                ),
            ));
        }
        _ => {
            return Err(wrong(
                format.map_or(node.span, |f| f.span),
                format!("{PROJECT_FILE} has no `\"format\": {PROJECT_FORMAT}`"),
            ));
        }
    }
    let mut project = ProjectFile::default();
    for prop in props {
        match prop.key.as_str() {
            "format" => {}
            "orbe" => project.orbe = Some(oldest(&prop.value)?),
            "parts" => project.parts = decode_parts(&prop.value)?,
            key => {
                return Err(unknown_key(
                    prop.key_span,
                    format!(
                        "{PROJECT_FILE} has the key `{key}`, and this orbe reads `format`, `orbe` and `parts`"
                    ),
                ));
            }
        }
    }
    Ok(project)
}

fn oldest(node: &Node) -> Result<Version, Refusal> {
    node.str().and_then(Version::parse).ok_or_else(|| {
        wrong(
            node.span,
            format!(
                "{PROJECT_FILE} gives `orbe` as {}, which is not three numbers, such as \"1.0.0\"",
                node.to_value()
            ),
        )
    })
}

fn decode_parts(node: &Node) -> Result<BTreeMap<String, ProjectPart>, Refusal> {
    let Json::Obj(props) = &node.json else {
        return Err(wrong(
            node.span,
            format!("{PROJECT_FILE}'s `parts` is not an object"),
        ));
    };
    let mut parts = BTreeMap::new();
    for prop in props {
        let id = &prop.key;
        if !crate::is_id(id) {
            return Err(wrong(
                prop.key_span,
                format!("{PROJECT_FILE} lists `{id}`, which is not a part id"),
            ));
        }
        let field = |key: &str| prop.value.get(key).and_then(Node::str);
        let version = field("version").and_then(Version::parse).ok_or_else(|| {
            wrong(
                prop.value.span,
                format!("{PROJECT_FILE} gives `{id}` no `version` of three numbers"),
            )
        })?;
        let hash = field("hash").filter(|hash| is_hash(hash)).ok_or_else(|| {
            wrong(
                prop.value.span,
                format!(
                    "{PROJECT_FILE} gives `{id}` no `hash` such as `sha256:` and 64 hex digits"
                ),
            )
        })?;
        let known = ["version", "hash"];
        if let Some(extra) = (prop.value.props().unwrap_or_default().iter())
            .find(|field| !known.contains(&field.key.as_str()))
        {
            return Err(unknown_key(
                extra.key_span,
                format!(
                    "{PROJECT_FILE} gives `{id}` the key `{}`, and a part takes `version` and `hash`",
                    extra.key
                ),
            ));
        }
        parts.insert(
            id.clone(),
            ProjectPart {
                version: version.to_string(),
                hash: hash.to_string(),
            },
        );
    }
    Ok(parts)
}

fn is_hash(text: &str) -> bool {
    text.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unread(text: &str) -> ProjectFileUnread {
        let files = Files::memory([(PROJECT_FILE, text.as_bytes().to_vec())]);
        project_file(&files, Path::new("")).unwrap_err()
    }

    #[test]
    fn a_folder_with_no_project_file_reads_as_none() {
        let files = Files::memory([("scene.jsonc", b"{}".to_vec())]);
        assert_eq!(project_file(&files, Path::new("")), Ok(None));
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(project_file(&Files::disk(), dir.path()), Ok(None));
    }

    #[test]
    fn a_file_this_orbe_cannot_read_says_why() {
        let newer = "a newer orbe may read it";
        let keep = "keep the file";
        for (text, says, hint) in [
            ("[]", "is not an object", keep),
            ("{}", "no `\"format\": 1`", keep),
            ("{ \"format\": 2 }", "needs a newer orbe", UPDATE),
            // The version it needs comes before everything else in the file.
            (
                "{ \"format\": 2, \"orbe\": \"9.0.0\", \"catalogs\": [], \"scenes\": [] }",
                "this project needs orbe 9.0.0 or newer, and this is orbe",
                UPDATE,
            ),
            (
                "{ \"format\": 1, \"orbe\": 9 }",
                "gives `orbe` as 9, which is not three numbers",
                keep,
            ),
            (
                "{ \"format\": 1, \"orbe\": \"9.0.0-rc.1\" }",
                "gives `orbe` as \"9.0.0-rc.1\", which is not three numbers",
                keep,
            ),
            (
                "{ \"format\": 1, \"orbe\": null }",
                "gives `orbe` as null",
                keep,
            ),
            (
                "{ \"format\": 1, \"orbe\": \"9.0.0\", broken",
                "is not JSONC orbe reads. line 1: ",
                keep,
            ),
            (
                "{ \"format\": 1,\n \"parts\": {}, \"parts\": {} }",
                "is not JSONC orbe reads. line 2: `parts` is listed twice",
                keep,
            ),
            (
                "{ \"format\": 1, \"scenes\": [] }",
                "the key `scenes`",
                newer,
            ),
            (
                "{ \"format\": 1, \"catalogs\": [\"@orbefab\"] }",
                "the key `catalogs`, which orbe does not read",
                "remove `catalogs` and its value",
            ),
            (
                "{ \"format\": 1, \"parts\": { \"led-5mm\": { \"version\": \"1\" } } }",
                "no `version`",
                keep,
            ),
            (
                "{ \"format\": 1, \"parts\": { \"led-5mm\": { \"version\": \"0.1.0\", \"hash\": \"x\" } } }",
                "no `hash`",
                keep,
            ),
            (
                &format!(
                    "{{ \"format\": 1, \"parts\": {{ \"led-5mm\": {{ \"version\": \"0.1.0\", \"hash\": \"sha256:{}\", \"from\": 1 }} }} }}",
                    "a".repeat(64)
                ),
                "the key `from`",
                newer,
            ),
        ] {
            let error = unread(text);
            assert!(error.message.contains(says), "{text}: {error:?}");
            assert!(error.hint.contains(hint), "{text}: {error:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_project_is_not_read() {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("p.jsonc"), "{ \"format\": 1 }").unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("p.jsonc"),
            dir.path().join(PROJECT_FILE),
        )
        .unwrap();
        let error = project_file(&Files::disk(), dir.path()).unwrap_err();
        assert!(error.message.contains("leads out"), "{error:?}");
    }
}
