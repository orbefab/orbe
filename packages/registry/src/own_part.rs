//! A folder of a Block's own part, such as a printed case: `case/` with its `part.jsonc` and the
//! `.glb` model the scene draws, and nothing else. How the model was made stays with whoever
//! made it. A Block ships one only with a scene at [`orbe_scene::MOUNT_SCENE_FORMAT`] or newer,
//! and a build takes one only when it reads that scene format, so a build that does not treats
//! such a Block as it treats any file a Block does not ship.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use orbe_scene::{Diagnostic, MOUNT_SCENE_FORMAT};
use serde_json::Value;

use crate::{BLOCK_FILES, case_clash, declared, declared_format, is_block_file, is_plain_name};

/// The folders a Block holds already, in any case. A part folder named like one would be that
/// folder on a disk that ignores case.
const HELD: [&str; 4] = ["firmware", "build", "tests", "parts"];

/// What a folder of a Block's own part holds, after "A" in a message.
pub(crate) const HOLDS: &str =
    "folder of a Block's own part holds only its part.jsonc and the .glb model its part names";

/// Whether a build that reads the scene formats `reads` takes a Block's own part folder.
pub(crate) fn open_in(reads: &[u32]) -> bool {
    reads.contains(&MOUNT_SCENE_FORMAT)
}

/// Whether this build takes a Block's own part folder.
pub(crate) fn open() -> bool {
    open_in(orbe_scene::SCENE_FORMATS)
}

/// The files a Block ships, for a message that names them, when a build takes a part folder
/// only if `open`.
pub(crate) fn shipped(open: bool) -> String {
    if !open {
        return BLOCK_FILES.to_string();
    }
    format!(
        "{BLOCK_FILES}, and, with a scene at format {MOUNT_SCENE_FORMAT} or newer, a folder of its own part the scene names by its path, such as case/, with its part.jsonc and its .glb model"
    )
}

/// The rule `path`, one of a Block's files `paths` that it does not ship, breaks, after "A" in
/// a message. A file beside a part's `part.jsonc` breaks what that folder holds, and any other
/// what a Block ships.
pub(crate) fn rule(path: &str, paths: &[&str], open: bool) -> String {
    let in_part_folder = path.split_once('/').is_some_and(|(folder, _)| {
        is_part_folder(folder) && paths.contains(&format!("{folder}/part.jsonc").as_str())
    });
    if open && in_part_folder {
        HOLDS.to_string()
    } else {
        format!("Block ships only {}", shipped(open))
    }
}

/// Whether `path` is a file a Block ships, when a build takes a part folder only if `open`.
pub(crate) fn ships(path: &str, open: bool) -> bool {
    is_block_file(path) || open && is_own_part_file(path)
}

/// Whether `folder`, a Block's top folder, may be a folder of its own part: a plain name that
/// is none of [`HELD`] in any case.
fn is_part_folder(folder: &str) -> bool {
    is_plain_name(folder) && !HELD.iter().any(|held| folder.eq_ignore_ascii_case(held))
}

/// Whether `path` is a file in a folder of a Block's own part, such as `case/case.glb`: its
/// `part.jsonc` or a `.glb`, one level down, in a part folder.
fn is_own_part_file(path: &str) -> bool {
    let [folder, name] = path.split('/').collect::<Vec<_>>()[..] else {
        return false;
    };
    let glb = name
        .strip_suffix(".glb")
        .is_some_and(|stem| !stem.is_empty());
    is_part_folder(folder)
        && is_plain_name(name)
        && orbe_scene::is_published(path)
        && (name == "part.jsonc" || glb)
}

/// The Block's own part folders among its files `paths`.
fn own_folders<'p>(paths: impl IntoIterator<Item = &'p str>) -> BTreeSet<&'p str> {
    paths
        .into_iter()
        .filter(|path| !is_block_file(path) && is_own_part_file(path))
        .filter_map(|path| path.split_once('/').map(|(folder, _)| folder))
        .collect()
}

/// The first of a Block's files `paths` in a folder of its own part whose folder holds no
/// `part.jsonc`, so no scene reads it as a part.
pub(crate) fn loose<'p>(paths: &[&'p str]) -> Option<&'p str> {
    let parts: BTreeSet<&str> = paths
        .iter()
        .filter_map(|path| path.strip_suffix("/part.jsonc"))
        .collect();
    paths.iter().copied().find(|path| {
        !is_block_file(path)
            && is_own_part_file(path)
            && path
                .split_once('/')
                .is_some_and(|(folder, _)| !parts.contains(folder))
    })
}

/// The first entry in a folder of a Block's own part on disk that is none of its files
/// `paths`, by its path in the Block, with `dir` the Block's folder. A registry build leaves
/// out what a part's own build writes, such as `model.py` or `__pycache__/`, so the folder is
/// read again here and such an entry is refused rather than left behind.
pub(crate) fn left_out(dir: &Path, paths: &[&str]) -> Option<String> {
    own_folders(paths.iter().copied())
        .into_iter()
        .flat_map(|folder| {
            let mut names: Vec<String> = std::fs::read_dir(dir.join(folder))
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
                .into_iter()
                .map(move |name| format!("{folder}/{name}"))
        })
        .find(|rel| !paths.contains(&rel.as_str()))
}

/// Why a Block's own part folders are not ones a Block ships.
#[derive(Debug)]
pub enum OwnPartProblem {
    /// The detail after where the Block is named: `holds …`, `lists …`.
    Refused(String),
    /// The part reader refuses `<folder>/part.jsonc` with this finding.
    Unread {
        /// The folder, such as `case`.
        folder: String,
        /// The reader's first finding.
        finding: Box<Diagnostic>,
    },
}

/// Why the folders of its own part that Block `block` holds, among its `files` by path, are
/// not ones a Block ships. `Ok` for a Block that holds none. A part folder needs a scene at
/// [`MOUNT_SCENE_FORMAT`] or newer that this build reads, a `part.jsonc` the part reader
/// reads, and that scene naming it by its path, as `./case`. Its one model, if any, is the
/// `<part>.glb` its part file's `part` names. Laid out beside the copy of each
/// part the scene names in `parts/<id>/`, no two of its files are one on a disk that ignores
/// case. `orbe registry build` and `orbe add` run this on a Block's files before anything is
/// written.
pub fn own_part_problem<B: AsRef<[u8]>>(
    block: &str,
    files: &BTreeMap<String, B>,
) -> Result<(), OwnPartProblem> {
    own_part_problem_in(block, files, orbe_scene::SCENE_FORMATS)
}

/// [`own_part_problem`], in a build that reads the scene formats `reads`.
pub(crate) fn own_part_problem_in<B: AsRef<[u8]>>(
    block: &str,
    files: &BTreeMap<String, B>,
    reads: &[u32],
) -> Result<(), OwnPartProblem> {
    let refused = |detail: String| Err(OwnPartProblem::Refused(detail));
    let open = open_in(reads);
    let paths: Vec<&str> = files.keys().map(String::as_str).collect();
    if let Some(path) = paths.iter().find(|path| !ships(path, open)) {
        return refused(format!(
            "lists `{path}`, and a {}",
            rule(path, &paths, open)
        ));
    }
    let folders = own_folders(paths.iter().copied());
    let Some(first) = folders.first() else {
        return Ok(());
    };
    let text = |rel: &str| {
        files
            .get(rel)
            .and_then(|bytes| std::str::from_utf8(bytes.as_ref()).ok())
    };
    let scene = text("scene.jsonc").unwrap_or_default();
    let format = declared_format(scene);
    if !format.is_some_and(|format| format >= MOUNT_SCENE_FORMAT && reads.contains(&format)) {
        let is = format.map_or("of no format".to_string(), |format| {
            format!("format {format}")
        });
        return refused(format!(
            "holds `{first}/`, a folder of its own part, and its scene is {is}. A Block holds one only with a scene at format {MOUNT_SCENE_FORMAT} or newer that this orbe reads"
        ));
    }
    if let Some(path) = loose(&paths) {
        return refused(format!(
            "lists `{path}`, whose folder holds no part.jsonc, and a Block ships only {}",
            shipped(open)
        ));
    }
    let named: BTreeSet<String> = orbe_scene::part_children(scene)
        .into_iter()
        .filter_map(|(_, ty, _)| path_folder(&ty))
        .collect();
    for folder in &folders {
        let rel = format!("{folder}/part.jsonc");
        let Some(part) = text(&rel) else {
            return refused(format!("lists `{rel}`, which is not UTF-8 text"));
        };
        if let Some(finding) = orbe_scene::block_part_findings(block, folder, part)
            .into_iter()
            .next()
        {
            return Err(OwnPartProblem::Unread {
                folder: folder.to_string(),
                finding: Box::new(finding),
            });
        }
        if !named.contains(*folder) {
            return refused(format!(
                "holds `{rel}`, a part its scene does not name. A scene names a Block's own part by its path, as \"type\": \"./{folder}\""
            ));
        }
        let model = declared(part)
            .as_ref()
            .and_then(|value| value.get("part"))
            .and_then(Value::as_str)
            .map(|name| format!("{folder}/{name}.glb"));
        let prefix = format!("{folder}/");
        if let Some(path) = paths.iter().find(|path| {
            path.strip_prefix(&prefix)
                .is_some_and(|name| name.ends_with(".glb"))
                && Some(**path) != model.as_deref()
        }) {
            return refused(format!(
                "lists `{path}`, and a {HOLDS}{}",
                model.map_or(String::new(), |model| format!(", `{model}`"))
            ));
        }
    }
    let laid: Vec<String> = orbe_scene::catalog_part_ids(scene)
        .into_iter()
        .map(|id| format!("parts/{id}/part.jsonc"))
        .collect();
    let all = paths
        .iter()
        .copied()
        .filter(|path| *path != "block.jsonc")
        .chain(laid.iter().map(String::as_str));
    if let Some(clash) = case_clash(all) {
        return refused(format!("would lay out {}", clash.describe("")));
    }
    Ok(())
}

/// The folder a scene's `type` names by its path, such as `case` for `./case`,
/// `./case/` or `./case/part.jsonc`. `None` for a catalog id or a path that leaves the folder.
fn path_folder(ty: &str) -> Option<String> {
    let rel = ty.strip_prefix("./")?;
    let folder = rel
        .strip_suffix("/part.jsonc")
        .or_else(|| rel.strip_suffix('/'))
        .unwrap_or(rel);
    is_plain_name(folder).then(|| folder.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The scene formats a build reads once it reads scene format 5.
    const OPEN: &[u32] = &[1, 2, 3, 4, 5];

    fn case_part() -> Vec<u8> {
        br#"{ "format": 1, "part": "case", "version": "0.1.0", "title": "Case", "license": "MIT" }"#
            .to_vec()
    }

    /// A Block that depends on `lamp`, whose scene at `format` names its own part `./case`, and
    /// holds `extra` too.
    fn block(format: u32, extra: &[(&str, &[u8])]) -> BTreeMap<String, Vec<u8>> {
        let scene = format!(
            r#"{{ "format": {format}, "parts": {{ "l1": {{ "type": "lamp" }}, "case": {{ "type": "./case" }} }}, "ground": "l1.a" }}"#
        );
        let mut files = BTreeMap::from([
            ("block.jsonc".to_string(), b"{}".to_vec()),
            ("scene.jsonc".to_string(), scene.into_bytes()),
            ("case/part.jsonc".to_string(), case_part()),
            ("case/case.glb".to_string(), b"glTF".to_vec()),
        ]);
        for (path, bytes) in extra {
            files.insert(path.to_string(), bytes.to_vec());
        }
        files
    }

    fn refused(files: &BTreeMap<String, Vec<u8>>, reads: &[u32]) -> String {
        match own_part_problem_in("lamp-demo", files, reads) {
            Err(OwnPartProblem::Refused(detail)) => detail,
            other => panic!("refused, got {other:?}"),
        }
    }

    #[test]
    fn a_block_with_a_scene_that_mounts_ships_its_own_part_folder() {
        own_part_problem_in("lamp-demo", &block(5, &[]), OPEN).expect("ships");
        let mut no_model = block(5, &[]);
        no_model.remove("case/case.glb");
        own_part_problem_in("lamp-demo", &no_model, OPEN).expect("a part with no model ships");
        let plain = BTreeMap::from([("scene.jsonc".to_string(), b"{ \"format\": 1 }".to_vec())]);
        own_part_problem_in("lamp-demo", &plain, &[1, 2, 3, 4]).expect("holds none");
    }

    /// Before a build reads scene format 5, a part folder is a file a Block does not ship, as
    /// it was before part folders, whatever format the scene says.
    #[test]
    fn a_build_that_does_not_read_the_mount_format_refuses_a_part_folder() {
        for format in [1, 4, 5] {
            assert_eq!(
                refused(&block(format, &[]), &[1, 2, 3, 4]),
                format!("lists `case/case.glb`, and a Block ships only {BLOCK_FILES}")
            );
        }
        for path in ["case/part.jsonc", "case/case.glb"] {
            assert!(!ships(path, open_in(&[1, 2, 3, 4])), "{path}");
            assert!(ships(path, open_in(OPEN)), "{path}");
        }
    }

    /// A part folder holds the part file and its model. A build script, a layout, a STEP or a
    /// print file stays with whoever made the part.
    #[test]
    fn a_part_folder_holds_only_its_part_file_and_model() {
        for path in [
            "case/case.py",
            "case/layout.json",
            "case/case.step",
            "case/case.3mf",
            "case/case.stl",
            "case/README.md",
            "case/model.py",
            "case/asset.json",
            "case/case.glb.py",
            "case/sub/case.glb",
            "case/.glb",
        ] {
            assert!(!ships(path, true), "{path}");
            assert_eq!(
                refused(&block(5, &[(path, b"x")]), OPEN),
                format!(
                    "lists `{path}`, and a folder of a Block's own part holds only its part.jsonc and the .glb model its part names"
                )
            );
        }
        assert_eq!(
            refused(&block(5, &[("case/other.glb", b"glTF")]), OPEN),
            "lists `case/other.glb`, and a folder of a Block's own part holds only its part.jsonc and the .glb model its part names, `case/case.glb`"
        );
        let unnamed = block(
            5,
            &[(
                "case/part.jsonc",
                br#"{ "format": 1, "part": "box", "version": "0.1.0", "title": "Case", "license": "MIT" }"#,
            )],
        );
        assert!(
            refused(&unnamed, OPEN).starts_with("lists `case/case.glb`, and a folder of"),
            "the model is named by the part file's `part`"
        );
    }

    /// Outside a part folder the message names everything a Block ships.
    #[test]
    fn a_stray_folder_names_what_a_block_ships() {
        let detail = refused(&block(5, &[("docs/notes.md", b"x")]), OPEN);
        assert_eq!(
            detail,
            format!(
                "lists `docs/notes.md`, and a Block ships only {}",
                shipped(true)
            )
        );
    }

    #[test]
    fn a_part_folder_needs_a_scene_at_the_mount_format() {
        assert_eq!(
            refused(&block(4, &[]), OPEN),
            "holds `case/`, a folder of its own part, and its scene is format 4. A Block holds one only with a scene at format 5 or newer that this orbe reads"
        );
        assert!(refused(&block(6, &[]), OPEN).contains("its scene is format 6."));
    }

    /// `PARTS/` is `parts/` on a disk that ignores case, so a Block's own `PARTS/part.jsonc`
    /// would land in the copy of the parts its scene names.
    #[test]
    fn a_part_folder_named_like_a_held_folder_in_any_case_is_refused() {
        for folder in ["PARTS", "Parts", "parts", "FIRMWARE", "Build", "TESTS"] {
            let path = format!("{folder}/part.jsonc");
            assert!(!ships(&path, true), "{path}");
            let detail = refused(&block(5, &[(&path, &case_part())]), OPEN);
            assert!(
                detail.starts_with(&format!("lists `{path}`, and a Block ships only")),
                "{detail}"
            );
        }
    }

    #[test]
    fn two_part_folders_that_are_one_by_case_are_refused() {
        let mut files = block(5, &[]);
        let scene = r#"{ "format": 5, "parts": { "l1": { "type": "lamp" }, "case": { "type": "./case" }, "c2": { "type": "./CASE" } }, "ground": "l1.a" }"#;
        files.insert("scene.jsonc".into(), scene.as_bytes().to_vec());
        files.insert("CASE/part.jsonc".into(), case_part());
        assert_eq!(
            refused(&files, OPEN),
            "would lay out `CASE/part.jsonc` and `case/case.glb`, and a disk that ignores case holds the folder `CASE/` and the folder `case/` at one name"
        );
    }

    #[test]
    fn a_part_folder_with_no_part_file_is_refused() {
        let mut files = block(5, &[("arm/arm.glb", b"glTF")]);
        files.remove("block.jsonc");
        assert!(refused(&files, OPEN).starts_with(
            "lists `arm/arm.glb`, whose folder holds no part.jsonc, and a Block ships only"
        ));
    }

    /// The part reader reads each part file, so `{}` or a part format this build does not read
    /// is refused before anything is written.
    #[test]
    fn a_part_file_the_reader_refuses_is_refused() {
        for (text, code) in [
            (&b"{}"[..], "part_format"),
            (
                br#"{ "format": 99, "part": "case", "version": "0.1.0", "title": "Case", "license": "MIT" }"#,
                "part_format",
            ),
        ] {
            let files = block(5, &[("case/part.jsonc", text)]);
            match own_part_problem_in("lamp-demo", &files, OPEN) {
                Err(OwnPartProblem::Unread { folder, finding }) => {
                    assert_eq!(folder, "case");
                    assert_eq!(finding.code.as_str(), code, "{finding:?}");
                    assert!(finding.file.ends_with("blocks/lamp-demo/case/part.jsonc"));
                }
                other => panic!("unread, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_part_file_its_scene_does_not_name_is_refused() {
        let files = block(5, &[("arm/part.jsonc", &case_part())]);
        assert_eq!(
            refused(&files, OPEN),
            "holds `arm/part.jsonc`, a part its scene does not name. A scene names a Block's own part by its path, as \"type\": \"./arm\""
        );
    }

    /// The registry build reads a Block's part folder from disk only in a build that takes one.
    /// What a registry build leaves out of every folder, such as a `model.py` or a
    /// `__pycache__/`, is refused in a part folder rather than left behind.
    #[test]
    fn the_build_reads_a_part_folder_only_where_it_is_taken() {
        let src = tempfile::tempdir().unwrap();
        let dir = src.path().join("blocks/lamp-demo");
        std::fs::create_dir_all(dir.join("case")).unwrap();
        for (path, bytes) in block(5, &[]) {
            std::fs::write(dir.join(path), bytes).unwrap();
        }
        let read = crate::folders_in(src.path(), "blocks", true).expect("taken");
        assert!(read["lamp-demo"].contains_key("case/case.glb"));
        let message = crate::folders_in(src.path(), "blocks", false)
            .unwrap_err()
            .to_string();
        assert_eq!(
            message,
            format!(
                "blocks/lamp-demo/case/case.glb is not a file a Block ships. A Block ships only {BLOCK_FILES}"
            )
        );
        std::fs::write(dir.join("case/case.py"), "x = 1\n").unwrap();
        let message = crate::folders_in(src.path(), "blocks", true)
            .unwrap_err()
            .to_string();
        assert_eq!(
            message,
            format!("blocks/lamp-demo/case/case.py is not a file a Block ships. A {HOLDS}")
        );
        std::fs::remove_file(dir.join("case/case.py")).unwrap();
        for left in ["model.py", "asset.json", "__pycache__"] {
            let path = dir.join("case").join(left);
            if left.contains('.') {
                std::fs::write(&path, "x = 1\n").unwrap();
            } else {
                std::fs::create_dir(&path).unwrap();
            }
            let message = crate::folders_in(src.path(), "blocks", true)
                .unwrap_err()
                .to_string();
            assert_eq!(
                message,
                format!("blocks/lamp-demo/case/{left} is not a file a Block ships. A {HOLDS}")
            );
            if left.contains('.') {
                std::fs::remove_file(&path).unwrap();
            } else {
                std::fs::remove_dir(&path).unwrap();
            }
        }
        crate::folders_in(src.path(), "blocks", true).expect("taken again");
    }

    #[test]
    fn a_scene_names_its_own_part_by_its_path() {
        for ty in ["./case", "./case/", "./case/part.jsonc"] {
            assert_eq!(path_folder(ty).as_deref(), Some("case"), "{ty}");
        }
        for ty in ["case", "../case", "./case/sub", "./"] {
            assert_eq!(path_folder(ty), None, "{ty}");
        }
    }
}
