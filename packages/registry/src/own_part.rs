//! A folder of a Block's own part, such as a printed case: `case/` with its `part.jsonc`, the
//! `.glb` the scene draws, the `.3mf` print file and the script that writes them. A Block
//! ships one only with a scene at [`orbe_scene::MOUNT_SCENE_FORMAT`] or newer, and a build
//! takes one only when it reads that scene format, so a build that does not treats such a
//! Block as it treats any file a Block does not ship.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use orbe_scene::{Diagnostic, MOUNT_SCENE_FORMAT};

use crate::{BLOCK_FILES, case_clash, declared_format, is_block_file, is_plain_name};

/// The folders a Block holds already, in any case. A part folder named like one would be that
/// folder on a disk that ignores case.
const HELD: [&str; 4] = ["firmware", "build", "tests", "parts"];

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
        "{BLOCK_FILES}, and, with a scene at format {MOUNT_SCENE_FORMAT} or newer, a folder of its own part the scene names by its path, such as case/, with its part.jsonc and its .glb, .3mf, .json and .py files but model.py and asset.json"
    )
}

/// Whether `path` is a file a Block ships, when a build takes a part folder only if `open`.
pub(crate) fn ships(path: &str, open: bool) -> bool {
    is_block_file(path) || open && is_own_part_file(path)
}

/// Whether `path` is a file in a folder of a Block's own part, such as `case/case.glb`: one
/// level down, in a folder that is none of [`HELD`] in any case. `model.py` and `asset.json`
/// are not, since no published folder holds them ([`orbe_scene::is_published`]), so a Block
/// names its part's script otherwise, such as `case/case.py`.
fn is_own_part_file(path: &str) -> bool {
    let [folder, name] = path.split('/').collect::<Vec<_>>()[..] else {
        return false;
    };
    let extension = name
        .rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map(|(_, extension)| extension);
    is_plain_name(folder)
        && is_plain_name(name)
        && !HELD.iter().any(|held| folder.eq_ignore_ascii_case(held))
        && orbe_scene::is_published(name)
        && (name == "part.jsonc" || matches!(extension, Some("glb" | "3mf" | "json" | "py")))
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

/// The first `model.py` or `asset.json` in a Block's own part folder in `dir`, the Block's
/// folder on disk, by its path in the Block. A registry build leaves both out of every folder
/// it publishes, so a Block that holds one is refused rather than shipped without it.
pub(crate) fn unpublished(dir: &Path, files: &BTreeMap<String, Vec<u8>>) -> Option<String> {
    own_folders(files.keys().map(String::as_str))
        .into_iter()
        .flat_map(|folder| ["model.py", "asset.json"].map(|name| format!("{folder}/{name}")))
        .find(|rel| std::fs::symlink_metadata(dir.join(rel)).is_ok())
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
/// reads, and that scene naming it by its path, as `./case`. Laid out beside the copy of each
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
    if let Some(path) = files.keys().find(|path| !ships(path, open)) {
        return refused(format!(
            "lists `{path}`, and a Block ships only {}",
            shipped(open)
        ));
    }
    let folders = own_folders(files.keys().map(String::as_str));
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
    let paths: Vec<&str> = files.keys().map(String::as_str).collect();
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
            (
                "case/case.3mf".to_string(),
                b"PK\x03\x04\x14\x00\xff\xfe".to_vec(),
            ),
            ("case/case.py".to_string(), b"import build123d\n".to_vec()),
            ("case/layout.json".to_string(), b"{}".to_vec()),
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
                format!("lists `case/case.3mf`, and a Block ships only {BLOCK_FILES}")
            );
        }
        for path in [
            "case/part.jsonc",
            "case/case.glb",
            "case/case.3mf",
            "case/case.py",
        ] {
            assert!(!ships(path, open_in(&[1, 2, 3, 4])), "{path}");
            assert!(ships(path, open_in(OPEN)), "{path}");
        }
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
            "would lay out `CASE/part.jsonc` and `case/case.3mf`, and a disk that ignores case holds the folder `CASE/` and the folder `case/` at one name"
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
        let files = block(
            5,
            &[("arm/part.jsonc", &case_part()), ("arm/arm.py", b"x = 1\n")],
        );
        assert_eq!(
            refused(&files, OPEN),
            "holds `arm/part.jsonc`, a part its scene does not name. A scene names a Block's own part by its path, as \"type\": \"./arm\""
        );
    }

    /// A registry build leaves `model.py` and `asset.json` out of every folder, so a Block
    /// names its part's script otherwise and a record that lists one is refused.
    #[test]
    fn a_model_py_or_asset_json_in_a_part_folder_is_refused() {
        for name in ["model.py", "asset.json"] {
            let path = format!("case/{name}");
            assert!(!ships(&path, true), "{path}");
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir(dir.path().join("case")).unwrap();
            std::fs::write(dir.path().join(&path), "x = 1\n").unwrap();
            assert_eq!(unpublished(dir.path(), &block(5, &[])), Some(path));
        }
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(unpublished(dir.path(), &block(5, &[])), None);
    }

    /// A `.3mf` that starts as a zip is binary only in a build that takes a part folder, so
    /// before that it is checked as text, as any file named `.3mf` was.
    #[test]
    fn a_print_file_is_binary_only_with_the_part_folder() {
        let print = b"PK\x03\x04\x14\x00\xff\x1b[2J";
        assert!(crate::binary_in("case/case.3mf", print, true));
        assert!(crate::binary_in("CASE.3MF", print, true));
        assert!(!crate::binary_in("case/case.3mf", print, false));
        assert!(!crate::binary_in("case.zip", print, true));
        assert!(!crate::binary_in("case.3mf", b"glTF\xff", true));
    }

    /// The registry build reads a Block's part folder from disk only in a build that takes one,
    /// and refuses a `model.py` beside it rather than leave it out.
    #[test]
    fn the_build_reads_a_part_folder_only_where_it_is_taken() {
        let src = tempfile::tempdir().unwrap();
        let dir = src.path().join("blocks/lamp-demo");
        std::fs::create_dir_all(dir.join("case")).unwrap();
        for (path, bytes) in block(5, &[]) {
            std::fs::write(dir.join(path), bytes).unwrap();
        }
        let read = crate::folders_in(src.path(), "blocks", true).expect("taken");
        assert!(read["lamp-demo"].contains_key("case/case.3mf"));
        let message = crate::folders_in(src.path(), "blocks", false)
            .unwrap_err()
            .to_string();
        assert_eq!(
            message,
            format!(
                "blocks/lamp-demo/case/case.3mf is not a file a Block ships. A Block ships only {BLOCK_FILES}"
            )
        );
        std::fs::write(dir.join("case/model.py"), "x = 1\n").unwrap();
        let message = crate::folders_in(src.path(), "blocks", true)
            .unwrap_err()
            .to_string();
        assert!(
            message.starts_with(
                "blocks/lamp-demo/case/model.py is left out of every folder a registry publishes"
            ),
            "{message}"
        );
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
