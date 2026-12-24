//! `orbe add <block>` installs a Block into a project. It copies each part the scene names into
//! `parts/`, then writes the scene, firmware, tests and README.

#![cfg(unix)]

mod live;
#[path = "registry_env.rs"]
mod registry_env;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use live::{common, orbe, orbe_cached};
use orbe_scene::Files;

/// Every file below `dir` with its bytes, by its path from `dir`.
fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(at) = stack.pop() {
        for entry in fs::read_dir(&at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let rel = path
                    .strip_prefix(dir)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_string();
                files.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    files
}

/// The Blocks whose install `orbe check` and a second `orbe add` also run on: one for each of the
/// four boards, and the one Block whose scene has an `accept`. The others' scenes are read by the
/// call `orbe check` makes.
const CHECKED: [&str; 5] = [
    "nano-button-led",
    "uno-button-led",
    "devkitc-button-led",
    "knob-dial",
    "devkitc-gy-bmp280",
];

/// Each thread installs with one cache, so a part many Blocks use is fetched once.
#[test]
fn a_block_installs_into_an_empty_folder_and_checks_there() {
    let repo_parts = common::repo().join("parts");
    let repo_blocks = common::repo().join("blocks");
    let catalog = orbe_scene::catalog_cards(&repo_parts);
    let cards: BTreeMap<String, orbe_scene::Card> = catalog
        .iter()
        .map(|card| (card.name.clone(), card.clone()))
        .collect();
    let blocks = common::block_ids();
    for id in CHECKED {
        assert!(blocks.iter().any(|block| block == id), "{id} is a Block");
    }
    let new_cache = || tempfile::tempdir().unwrap();
    common::in_parallel_with(&blocks, new_cache, |cache, id| {
        let id = id.as_str();
        let project = tempfile::tempdir().unwrap();
        let dir = project.path();
        let run = orbe_cached(dir, cache.path(), &["add", id]);
        assert_eq!(run.code, 0, "{id}: {}{}", run.stdout, run.stderr);
        assert!(
            run.stdout.ends_with(&format!(
                "installed the Block `{id}`. run `orbe check scene.jsonc` and `orbe test`\n"
            )),
            "{}",
            run.stdout
        );

        let block = repo_blocks.join(id);
        let installed = tree(dir);
        for (rel, bytes) in tree(&block) {
            if rel == "block.jsonc" {
                assert!(
                    !installed.contains_key(&rel),
                    "{id}: block.jsonc stays in the repo"
                );
            } else {
                assert_eq!(installed.get(&rel), Some(&bytes), "{id}: {rel}");
            }
        }
        let mut copied: Vec<String> = fs::read_dir(dir.join("parts"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|name| dir.join("parts").join(name).join("part.jsonc").is_file())
            .collect();
        copied.sort();
        let scene = fs::read_to_string(block.join("scene.jsonc")).unwrap();
        let mut expected = orbe_scene::catalog_part_ids(&scene);
        expected.sort();
        assert!(!expected.is_empty(), "{id}: scene places no catalog part");
        assert_eq!(copied, expected, "{id}");
        for part in &copied {
            let catalog = tree(&repo_parts.join(part));
            let got = tree(&dir.join("parts").join(part));
            for (rel, bytes) in &catalog {
                if orbe_scene::is_published(rel) {
                    assert_eq!(got.get(rel), Some(bytes), "{id}: parts/{part}/{rel}");
                } else {
                    assert!(
                        !got.contains_key(rel),
                        "{id}: parts/{part}/{rel} is not copied"
                    );
                }
            }
        }
        let files: orbe_scene::Folder = tree(&block)
            .into_iter()
            .filter(|(rel, _)| orbe_scene::is_published(rel))
            .collect();
        let card = orbe_scene::block_card(id, &files, &catalog).unwrap();
        let board = &cards[&card.board];
        assert!(
            !board.uses.is_empty(),
            "{id}: board `{}` has no nested parts",
            card.board
        );
        for dep in board.uses.keys() {
            assert!(
                dir.join("parts")
                    .join(&card.board)
                    .join("parts")
                    .join(dep)
                    .join("part.jsonc")
                    .is_file(),
                "{id}: `{}` nests `{dep}`",
                card.board
            );
        }

        let scene = dir.join("scene.jsonc");
        let read = orbe_scene::as_command(|| orbe_scene::read(&Files::disk(), &scene));
        if let Err(found) = read {
            panic!("{id}: {found:#?}");
        }
        if !CHECKED.contains(&id) {
            return;
        }
        let check = orbe(dir, &["check", "scene.jsonc"]);
        assert_eq!(check.code, 0, "{id}: {}", check.stdout);

        let again = orbe_cached(dir, cache.path(), &["add", id]);
        assert_eq!(again.code, 1, "{id}: {}{}", again.stdout, again.stderr);
        assert!(
            again.stderr.contains("error[part_exists]"),
            "{id}: {}",
            again.stderr
        );
        assert!(
            again.stderr.contains(&format!("run `orbe add {id}`")),
            "{id}: {}",
            again.stderr
        );
        assert_eq!(
            tree(dir),
            installed,
            "{id}: a second install writes nothing"
        );
    });
}

/// `orbe add` writes the image and the sketch it came from together, so an edit before the first
/// test already tells that the sketch was not built, and an untouched Block tests clean.
#[test]
fn a_new_block_edited_and_not_built_is_not_clean() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let add = orbe(dir, &["add", "nano-button-led"]);
    assert_eq!(add.code, 0, "{}", add.stderr);
    let tested = |not_built: bool| {
        let test = orbe(dir, &["test"]);
        assert_eq!(test.code, 0, "{}", test.stdout);
        let said = test.stdout.contains("  not built    the sketch changed");
        assert_eq!(said, not_built, "{}", test.stdout);
    };
    let ino = dir.join("firmware/button/button.ino");
    let shipped = fs::read_to_string(&ino).unwrap();
    fs::write(&ino, format!("{shipped}// edited\n")).unwrap();
    tested(true);
    fs::write(&ino, shipped).unwrap();
    tested(false);
}

#[test]
fn a_block_json_names_the_same_next_as_the_text() {
    let text = orbe(
        tempfile::tempdir().unwrap().path(),
        &["add", "nano-button-led"],
    );
    assert_eq!(text.code, 0, "{}", text.stdout);
    let next = text
        .stdout
        .lines()
        .find(|line| line.starts_with("installed the Block "))
        .unwrap()
        .split_once(". ")
        .unwrap()
        .1;
    let envelope = orbe(
        tempfile::tempdir().unwrap().path(),
        &["add", "--json", "nano-button-led"],
    )
    .json();
    assert_eq!(envelope["ok"], true);
    assert_eq!(envelope["data"]["next"], next);
}

#[test]
fn a_second_add_refuses_when_the_part_folders_are_already_there() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let first = orbe(dir, &["add", "nano-button-led"]);
    assert_eq!(first.code, 0, "{}", first.stdout);
    fs::remove_file(dir.join("scene.jsonc")).unwrap();
    let again = orbe(dir, &["add", "nano-button-led"]);
    assert_eq!(again.code, 1, "{}{}", again.stdout, again.stderr);
    assert!(
        again.stderr.contains("error[part_exists]"),
        "{}",
        again.stderr
    );
    assert!(
        again.stderr.contains("run `orbe add nano-button-led`"),
        "{}",
        again.stderr
    );
    assert!(again.stderr.contains("parts/led-5mm"), "{}", again.stderr);
    assert!(!dir.join("scene.jsonc").exists());
    assert!(!again.stdout.contains("wrote "), "{}", again.stdout);
}

#[test]
fn a_block_refuses_a_folder_with_a_scene_and_writes_nothing() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let installed = orbe(dir, &["add", "uno-button-led"]);
    assert_eq!(installed.code, 0, "{}", installed.stdout);
    let before = tree(dir);

    let run = orbe(dir, &["add", "nano-button-led"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        run.stderr,
        "error[scene_exists]: scene.jsonc already holds a scene, and the Block `nano-button-led` brings its own. orbe does not merge scenes. nothing was written\n  hint: install it into an empty folder: `mkdir nano-button-led && orbe add -C nano-button-led nano-button-led`\n"
    );
    assert_eq!(tree(dir), before, "the refusal wrote nothing");

    let envelope = orbe(dir, &["add", "nano-button-led", "--json"]).json();
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["error"]["code"], "scene_exists");
    assert_eq!(tree(dir), before);

    let run = orbe(dir, &["add", "nano-led-fade", "--json"]).json();
    assert_eq!(
        run["error"]["code"], "scene_exists",
        "the scene is named even when the firmware differs too"
    );
    assert_eq!(tree(dir), before);
}

#[test]
fn a_block_refuses_a_file_in_its_way_and_writes_nothing() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    fs::create_dir(dir.join("tests")).unwrap();
    fs::write(dir.join("tests/button.test"), "open\n").unwrap();
    let before = tree(dir);
    let run = orbe(dir, &["add", "nano-button-led"]);
    assert_eq!(run.code, 1, "{}", run.stdout);
    assert!(
        run.stderr.starts_with(
            "error[file_exists]: tests/button.test is already there and is not the Block `nano-button-led`'s. nothing was written\n"
        ),
        "{}",
        run.stderr
    );
    assert_eq!(tree(dir), before);
}

/// Files under `dir`, without following a link. A link is recorded as the bytes `link`.
fn shallow(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(at) = stack.pop() {
        for entry in fs::read_dir(&at).unwrap() {
            let path = entry.unwrap().path();
            let rel = path
                .strip_prefix(dir)
                .unwrap()
                .to_str()
                .unwrap()
                .to_string();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.file_type().is_symlink() {
                files.insert(rel, b"link".to_vec());
            } else if meta.is_dir() {
                stack.push(path);
            } else {
                files.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    files
}

fn refuses_the_link(dir: &Path, outside: &Path, link: &str) {
    let before = shallow(outside);
    let project_before = shallow(dir);
    let run = orbe(dir, &["add", "nano-button-led"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        run.stderr,
        format!(
            "error[symlink]: {link} is a link, and orbe add does not write through a link. nothing was written\n  hint: remove the link {link}, then run `orbe add nano-button-led` again\n"
        ),
        "{}",
        run.stderr
    );
    assert!(!run.stderr.contains("kept"), "{}", run.stderr);
    assert_eq!(shallow(outside), before, "the link's target changed");
    assert_eq!(
        shallow(dir),
        project_before,
        "the refusal wrote in the project"
    );
}

#[test]
fn a_block_refuses_a_symlinked_firmware_directory() {
    let outside = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    symlink(outside.path(), project.path().join("firmware")).unwrap();
    refuses_the_link(project.path(), outside.path(), "firmware");
}

#[test]
fn a_leftover_add_folder_is_removed_and_the_block_installs() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let leftover = dir.join("parts/.add-led-5mm");
    fs::create_dir_all(&leftover).unwrap();
    fs::write(leftover.join("note"), b"OLD").unwrap();
    let run = orbe(dir, &["add", "nano-button-led"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!leftover.exists());
    assert!(dir.join("scene.jsonc").is_file());
}

/// A destination that is a link is refused again, even when the target already holds the
/// Block's bytes. The link stays, and the target is not rewritten.
#[test]
fn a_second_add_refuses_a_symlinked_destination() {
    let outside = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    fs::create_dir(dir.join("build")).unwrap();
    let hex = fs::read(common::repo().join("blocks/nano-button-led/build/button.ino.hex")).unwrap();
    let target = outside.path().join("button.ino.hex");
    fs::write(&target, &hex).unwrap();
    symlink(&target, dir.join("build/button.ino.hex")).unwrap();
    refuses_the_link(dir, outside.path(), "build/button.ino.hex");
    assert_eq!(fs::read(&target).unwrap(), hex);
}

#[test]
fn a_block_refuses_a_symlinked_nested_directory() {
    let outside = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    fs::create_dir(dir.join("firmware")).unwrap();
    symlink(outside.path(), dir.join("firmware/button")).unwrap();
    refuses_the_link(dir, outside.path(), "firmware/button");
}

#[test]
fn a_block_installs_when_the_project_path_is_a_symlink() {
    let parent = tempfile::tempdir().unwrap();
    let real = parent.path().join("real");
    fs::create_dir(&real).unwrap();
    symlink(&real, parent.path().join("link")).unwrap();
    let run = orbe(parent.path(), &["add", "-C", "link", "nano-button-led"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(real.join("scene.jsonc").is_file());
    assert!(real.join("build/button.ino.hex").is_file());
    assert!(
        fs::symlink_metadata(parent.path().join("link"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn a_block_installs_over_a_leftover_staging_directory() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    fs::create_dir_all(dir.join("parts/.add-nano-board")).unwrap();
    fs::write(dir.join("parts/.add-nano-board/part.jsonc"), b"OLD").unwrap();
    let run = orbe(dir, &["add", "nano-button-led"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!dir.join("parts/.add-nano-board").exists());
    let hex = fs::read(common::repo().join("blocks/nano-button-led/build/button.ino.hex")).unwrap();
    assert_eq!(fs::read(dir.join("build/button.ino.hex")).unwrap(), hex);
}

#[test]
fn a_block_installs_alone() {
    let project = tempfile::tempdir().unwrap();
    let mixed = orbe(project.path(), &["add", "nano-button-led", "led-5mm"]);
    assert_eq!(mixed.code, 2, "{}{}", mixed.stdout, mixed.stderr);
    assert!(
        mixed
            .stderr
            .starts_with("error[usage]: `nano-button-led` is a Block"),
        "{}",
        mixed.stderr
    );
    let text =
        fs::read_to_string(common::repo().join("blocks/nano-button-led/block.jsonc")).unwrap();
    let version = text
        .split("\"version\": \"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap();
    let pinned = format!("nano-button-led@{version}");
    let versioned = orbe(project.path(), &["add", &pinned]);
    assert_eq!(
        versioned.code, 2,
        "{}{}",
        versioned.stdout, versioned.stderr
    );
    assert!(
        versioned
            .stderr
            .contains("is a Block, and `orbe add` installs a Block at its newest version"),
        "{}",
        versioned.stderr
    );
    assert!(
        versioned
            .stderr
            .contains("hint: orbe add nano-button-led\n"),
        "{}",
        versioned.stderr
    );
    assert_eq!(fs::read_dir(project.path()).unwrap().count(), 0);
}

/// A test reads a screen file by its path from the scene's folder, and only inside that folder,
/// the way the scene reader reads a file param.
#[test]
fn a_screen_file_outside_the_project_is_refused() {
    let outer = tempfile::tempdir().unwrap();
    let dir = outer.path().join("project");
    fs::create_dir(&dir).unwrap();
    let run = orbe(&dir, &["add", "nano-oled"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    fs::copy(
        dir.join("tests/hello.screen"),
        outer.path().join("hello.screen"),
    )
    .unwrap();
    let test = dir.join("tests/hello.test");
    let text = fs::read_to_string(&test).unwrap();
    let written = "shows tests/hello.screen";
    assert!(text.contains(written), "{text}");
    for (path, link) in [("../hello.screen", false), ("tests/link.screen", true)] {
        if link {
            symlink(
                outer.path().join("hello.screen"),
                dir.join("tests/link.screen"),
            )
            .unwrap();
        }
        fs::write(&test, text.replace(written, &format!("shows {path}"))).unwrap();
        let run = orbe(&dir, &["test"]);
        assert_eq!(run.code, 1, "{path}: {}{}", run.stdout, run.stderr);
        let printed = format!("{}{}", run.stdout, run.stderr);
        assert!(
            printed.contains(&format!(
                "`{path}` is outside the project's folder, and a project reads only its own files"
            )) && printed.contains("copy the file into the project's folder"),
            "{path}: {printed}"
        );
    }
    fs::remove_file(dir.join("tests/link.screen")).unwrap();
    fs::write(&test, &text).unwrap();
    let run = orbe(&dir, &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
}
