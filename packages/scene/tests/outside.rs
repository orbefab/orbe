//! A scene reads files only inside its folder, the project root. An absolute path, a `..` that
//! steps out of the folder and a link that leads out of it are refused, with a hint to copy the
//! file in, whether the project is on disk or in memory.

use crate::common;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use orbe_scene::{Code, Diagnostic, Files};

const WRITTEN: &str = "\"firmware\": \"build/button.ino.hex\"";

/// The `nano-button` project in `outer/project`, with `outer/outside.hex` beside it.
fn project() -> tempfile::TempDir {
    let outer = tempfile::tempdir().unwrap();
    let copy = common::project("nano-button");
    common::copy_dir(copy.path(), &outer.path().join("project"));
    fs::copy(common::firmware(), outer.path().join("outside.hex")).unwrap();
    outer
}

fn read_with(outer: &Path, firmware: &str) -> Result<(), Vec<Diagnostic>> {
    let scene = outer.join("project/scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    assert!(text.contains(WRITTEN));
    let text = text.replace(WRITTEN, &format!("\"firmware\": \"{firmware}\""));
    fs::write(&scene, text).unwrap();
    orbe_scene::read(&Files::disk(), &scene).map(|_| ())
}

fn assert_outside(found: &[Diagnostic], firmware: &str) {
    assert_eq!(found.len(), 1, "{firmware}: {found:#?}");
    let found = &found[0];
    assert_eq!(found.code, Code::Param, "{firmware}");
    assert_eq!(found.file, "scene.jsonc", "{firmware}");
    assert_eq!(
        found.message,
        format!(
            "`nano.firmware`: `{firmware}` is outside the project's folder, and a project reads only its own files"
        ),
        "{firmware}"
    );
    assert!(
        found
            .hint
            .starts_with("copy the file into the project's folder"),
        "{firmware}: {}",
        found.hint
    );
}

#[test]
fn a_path_that_leaves_the_project_is_refused_even_where_the_file_is() {
    let outer = project();
    let absolute = outer.path().join("outside.hex");
    for firmware in [
        absolute.to_str().unwrap(),
        "../outside.hex",
        "./../outside.hex",
        "build/../../outside.hex",
        "../project/build/button.ino.hex",
        "/etc/passwd",
    ] {
        let found = read_with(outer.path(), firmware).unwrap_err();
        assert_outside(&found, firmware);
        // Put the scene back for the next path.
        let scene = outer.path().join("project/scene.jsonc");
        let text = fs::read_to_string(&scene).unwrap();
        fs::write(
            &scene,
            text.replace(&format!("\"{firmware}\""), "\"build/button.ino.hex\""),
        )
        .unwrap();
    }
}

#[test]
fn a_path_inside_the_project_reads_through_dot_dot_and_links_that_stay_inside() {
    let outer = project();
    let build = outer.path().join("project/build");
    symlink(build.join("button.ino.hex"), build.join("alias.hex")).unwrap();
    for firmware in [
        "build/../build/button.ino.hex",
        "./build/button.ino.hex",
        "build/alias.hex",
    ] {
        read_with(outer.path(), firmware).unwrap_or_else(|found| panic!("{firmware}: {found:#?}"));
        let scene = outer.path().join("project/scene.jsonc");
        let text = fs::read_to_string(&scene).unwrap();
        fs::write(
            &scene,
            text.replace(&format!("\"{firmware}\""), "\"build/button.ino.hex\""),
        )
        .unwrap();
    }
}

#[test]
fn a_link_that_leads_out_of_the_project_is_refused() {
    let outer = project();
    let project = outer.path().join("project");
    symlink(
        outer.path().join("outside.hex"),
        project.join("build/link.hex"),
    )
    .unwrap();
    let found = read_with(outer.path(), "build/link.hex").unwrap_err();
    assert_outside(&found, "build/link.hex");

    let outer = self::project();
    let project = outer.path().join("project");
    fs::create_dir(outer.path().join("away")).unwrap();
    fs::copy(common::firmware(), outer.path().join("away/button.ino.hex")).unwrap();
    symlink(outer.path().join("away"), project.join("linked")).unwrap();
    let found = read_with(outer.path(), "linked/button.ino.hex").unwrap_err();
    assert_outside(&found, "linked/button.ino.hex");
}

/// A viewer reads a scene from memory. The same paths are refused there.
#[test]
fn a_scene_in_memory_reads_only_inside_its_folder() {
    let outer = project();
    let project = outer.path().join("project");
    let mut files = Vec::new();
    let mut stack = vec![project.clone()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let rel = path.strip_prefix(&project).unwrap().to_path_buf();
                files.push((Path::new("site").join(rel), fs::read(&path).unwrap()));
            }
        }
    }
    files.push((
        Path::new("outside.hex").to_path_buf(),
        fs::read(common::firmware()).unwrap(),
    ));
    let scene = Path::new("site/scene.jsonc");
    let original = files.clone();
    for firmware in ["../outside.hex", "/outside.hex", "build/../../outside.hex"] {
        let mut files = original.clone();
        for (path, bytes) in &mut files {
            if path == scene {
                let text = String::from_utf8(bytes.clone()).unwrap();
                *bytes = text
                    .replace(WRITTEN, &format!("\"firmware\": \"{firmware}\""))
                    .into_bytes();
            }
        }
        let Err(found) = orbe_scene::read(&Files::memory(files), scene) else {
            panic!("{firmware}: read");
        };
        assert_outside(&found, firmware);
    }
    orbe_scene::read(&Files::memory(original), scene).unwrap_or_else(|found| panic!("{found:#?}"));
}

#[test]
fn read_project_file_gives_the_same_refusal() {
    let outer = project();
    let root = outer.path().join("project");
    let files = Files::disk();
    assert_eq!(
        orbe_scene::read_project_file(&files, &root, "build/button.ino.hex")
            .unwrap()
            .unwrap(),
        fs::read(root.join("build/button.ino.hex")).unwrap()
    );
    symlink(
        outer.path().join("outside.hex"),
        root.join("build/link.hex"),
    )
    .unwrap();
    assert!(orbe_scene::read_project_file(&files, &root, "build/link.hex").is_err());
    let (message, hint) =
        orbe_scene::read_project_file(&files, &root, "../outside.hex").unwrap_err();
    assert_eq!(
        message,
        "`../outside.hex` is outside the project's folder, and a project reads only its own files"
    );
    assert!(hint.starts_with("copy the file into the project's folder"));
}

/// A project reads its parts only inside its own folder, so a `parts/`, a part's folder or its
/// `part.jsonc` that is a link out of that folder is refused, and nothing it leads to is read.
#[test]
fn a_part_through_a_link_out_of_the_project_is_refused() {
    let fixture = common::fixture("catalog-defaults");
    for linked in ["parts", "parts/text-chip", "parts/text-chip/part.jsonc"] {
        let outer = tempfile::tempdir().unwrap();
        let shared = outer.path().join("shared");
        common::copy_dir(&fixture.join("catalog"), &shared);
        let project = outer.path().join("project");
        common::copy_dir(&fixture.join("catalog"), &project.join("parts"));
        fs::copy(fixture.join("scene.jsonc"), project.join("scene.jsonc")).unwrap();
        let scene = project.join("scene.jsonc");
        orbe_scene::read(&Files::disk(), &scene).unwrap_or_else(|found| panic!("{found:#?}"));

        let at = project.join(linked);
        if at.is_dir() {
            fs::remove_dir_all(&at).unwrap();
        } else {
            fs::remove_file(&at).unwrap();
        }
        symlink(
            shared.join(
                linked
                    .strip_prefix("parts")
                    .unwrap()
                    .trim_start_matches('/'),
            ),
            &at,
        )
        .unwrap();
        let Err(found) = orbe_scene::read(&Files::disk(), &scene) else {
            panic!("{linked}: read");
        };
        assert!(
            found.iter().any(|d| d.message
                == "`parts/text-chip/part.jsonc` is outside the project's folder, and a project reads only its own files"),
            "{linked}: {found:#?}"
        );
    }
}

const PART: &str = "\"type\": \"./parts/pulled-button.jsonc\", \"resistance\"";

/// The `nano-button` project in `outer/project`, with a copy of its own part file at
/// `outer/x.jsonc` and in `outer/away/part.jsonc`.
fn part_project() -> tempfile::TempDir {
    let outer = project();
    let part = outer.path().join("project/parts/pulled-button.jsonc");
    fs::copy(&part, outer.path().join("x.jsonc")).unwrap();
    fs::create_dir(outer.path().join("away")).unwrap();
    fs::copy(&part, outer.path().join("away/part.jsonc")).unwrap();
    outer
}

/// Reads `two-buttons.jsonc` with its second button's `type` set to `ty`.
fn read_part(outer: &Path, ty: &str) -> Result<(), Vec<Diagnostic>> {
    let scene = outer.join("project/two-buttons.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    assert!(text.contains(PART));
    let text = text.replace(PART, &format!("\"type\": \"{ty}\", \"resistance\""));
    let edited = outer.join("project/edited.jsonc");
    fs::write(&edited, text).unwrap();
    orbe_scene::read(&Files::disk(), &edited).map(|_| ())
}

fn assert_part_outside(found: &[Diagnostic], ty: &str) {
    assert_eq!(found.len(), 1, "{ty}: {found:#?}");
    let found = &found[0];
    assert_eq!(found.code, Code::Type, "{ty}");
    assert_eq!(found.file, "edited.jsonc", "{ty}");
    assert_eq!(
        found.message,
        format!("`{ty}` is outside the project's folder, and a project reads only its own files"),
        "{ty}"
    );
    assert!(
        found
            .hint
            .starts_with("copy the part into the project's folder"),
        "{ty}: {}",
        found.hint
    );
}

#[test]
fn a_part_path_that_leaves_the_project_is_refused_even_where_the_file_is() {
    let outer = part_project();
    for ty in [
        "../x.jsonc",
        "./../x.jsonc",
        "./parts/../../x.jsonc",
        "../away",
        "../away/part.jsonc",
        "../project/parts/pulled-button.jsonc",
    ] {
        let found = read_part(outer.path(), ty).unwrap_err();
        assert_part_outside(&found, ty);
    }
}

#[test]
fn an_absolute_part_path_is_refused() {
    let outer = part_project();
    let absolute = outer.path().join("x.jsonc");
    for ty in [absolute.to_str().unwrap(), "/etc/passwd"] {
        let found = read_part(outer.path(), ty).unwrap_err();
        assert_eq!(found.len(), 1, "{ty}: {found:#?}");
        assert_eq!(found[0].code, Code::Type, "{ty}");
        assert_eq!(
            found[0].message,
            format!("`{ty}` is neither a part id nor a ./ or ../ path"),
        );
    }
}

#[test]
fn a_part_path_through_a_link_that_leads_out_is_refused() {
    let outer = part_project();
    let project = outer.path().join("project");
    symlink(outer.path().join("x.jsonc"), project.join("link.jsonc")).unwrap();
    symlink(outer.path().join("away"), project.join("linked")).unwrap();
    fs::create_dir(project.join("mine")).unwrap();
    symlink(
        outer.path().join("away/part.jsonc"),
        project.join("mine/part.jsonc"),
    )
    .unwrap();
    for ty in [
        "./link.jsonc",
        "./linked",
        "./linked/part.jsonc",
        "./mine",
        "./mine/part.jsonc",
        "./linked/../x.jsonc",
    ] {
        let found = read_part(outer.path(), ty).unwrap_err();
        assert_part_outside(&found, ty);
    }
}

/// A part file inside the project names its own children only inside the project too.
#[test]
fn a_part_file_cannot_name_a_child_outside_the_project() {
    let outer = part_project();
    let project = outer.path().join("project");
    fs::create_dir(project.join("mine")).unwrap();
    fs::write(
        project.join("mine/part.jsonc"),
        r#"{
  "format": 1,
  "pins": ["vcc", "out", "gnd"],
  "parts": { "inner": { "type": "../../x.jsonc" } },
  "wires": [["inner.vcc", "vcc"], ["inner.out", "out"], ["inner.gnd", "gnd"]],
}
"#,
    )
    .unwrap();
    let scene = project.join("two-buttons.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    let edited = project.join("edited.jsonc");
    fs::write(
        &edited,
        text.replace(PART, "\"type\": \"./mine\", \"resistance\""),
    )
    .unwrap();
    let Err(found) = orbe_scene::read(&Files::disk(), &edited) else {
        panic!("read");
    };
    assert!(
        found.iter().any(|d| d.code == Code::Type
            && d.file == "mine/part.jsonc"
            && d.message
                == "`../../x.jsonc` is outside the project's folder, and a project reads only its own files"),
        "{found:#?}"
    );
}

#[test]
fn a_part_path_inside_the_project_reads_through_dot_dot_and_links_that_stay_inside() {
    let outer = part_project();
    let project = outer.path().join("project");
    fs::create_dir(project.join("mine")).unwrap();
    fs::copy(
        project.join("parts/pulled-button.jsonc"),
        project.join("mine/part.jsonc"),
    )
    .unwrap();
    symlink(
        project.join("parts/pulled-button.jsonc"),
        project.join("alias.jsonc"),
    )
    .unwrap();
    symlink(project.join("mine"), project.join("same")).unwrap();
    for ty in [
        "./parts/pulled-button.jsonc",
        "./parts/../parts/pulled-button.jsonc",
        "./mine",
        "./mine/",
        "./mine/part.jsonc",
        "./alias.jsonc",
        "./same",
    ] {
        read_part(outer.path(), ty).unwrap_or_else(|found| panic!("{ty}: {found:#?}"));
    }
}
