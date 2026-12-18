//! `orbe.jsonc`, `orbe add <id>@<version>`, `--diff`, `orbe outdated`, `orbe update`,
//! `orbe part copy` and `orbe part` on the project's own copy, against a registry built from
//! this commit and a copy of it with a newer `led-5mm`. Nothing here calls orbefab.com.

#[path = "registry_env.rs"]
mod registry_env;

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// A registry and a cache of this test's own.
struct Registry {
    template: String,
    cache: tempfile::TempDir,
    _copy: Option<tempfile::TempDir>,
}

impl Registry {
    /// The registry built from this commit.
    fn built() -> Registry {
        Registry {
            template: registry_env::template(),
            cache: tempfile::tempdir().unwrap(),
            _copy: None,
        }
    }

    /// The built registry with `led-5mm` published again at the next patch version, its
    /// `part.jsonc` naming that version. Returns the registry, the old version and the new.
    fn with_newer_led() -> (Registry, String, String) {
        let copy = tempfile::tempdir().unwrap();
        let reg = copy.path().join("r");
        link_tree(registry_env::dir(), &reg);
        let old = highest_version(&reg, "led-5mm");
        let mut parts: Vec<u64> = old.split('.').map(|n| n.parse().unwrap()).collect();
        parts[2] += 1;
        let new = format!("{}.{}.{}", parts[0], parts[1], parts[2]);
        publish(&reg, "led-5mm", &old, &new);
        let registry = Registry {
            template: format!("file://{}/{{name}}.json", reg.display()),
            cache: tempfile::tempdir().unwrap(),
            _copy: Some(copy),
        };
        (registry, old, new)
    }

    fn run(&self, dir: &Path, args: &[&str]) -> (i32, String, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_orbe"))
            .args(args)
            .current_dir(dir)
            .env("ORBE_REGISTRY", &self.template)
            .env("XDG_CACHE_HOME", self.cache.path())
            .env_remove("ORBE_SESSION")
            .output()
            .unwrap();
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    /// `run`, which must exit 0. Its stdout.
    fn ok(&self, dir: &Path, args: &[&str]) -> String {
        let (code, stdout, stderr) = self.run(dir, args);
        assert_eq!(code, 0, "orbe {args:?}: {stdout}{stderr}");
        stdout
    }
}

fn link_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            link_tree(&entry.path(), &target);
        } else {
            fs::hard_link(entry.path(), target).unwrap();
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

/// Replaces the file at `path`, which may be a hard link into the built registry.
fn write_fresh(path: &Path, bytes: &[u8]) {
    let _ = fs::remove_file(path);
    fs::write(path, bytes).unwrap();
}

fn highest_version(reg: &Path, name: &str) -> String {
    let index = read_json(&reg.join("index.json"));
    index["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["name"] == name)
        .map(|row| row["version"].as_str().unwrap().to_string())
        .max_by_key(|version| {
            version
                .split('.')
                .map(|n| n.parse::<u64>().unwrap())
                .collect::<Vec<_>>()
        })
        .unwrap()
}

/// Publishes `name` at `new`, its files those of `old` with the version in `part.jsonc` raised.
fn publish(reg: &Path, name: &str, old: &str, new: &str) {
    let mut record = read_json(&reg.join(format!("{name}@{old}.json")));
    for file in record["files"].as_array_mut().unwrap() {
        if file["path"] != "part.jsonc" {
            continue;
        }
        let sha = file["sha256"].as_str().unwrap().to_string();
        let text = fs::read_to_string(reg.join("files").join(&sha)).unwrap();
        let from = format!("\"version\": \"{old}\"");
        assert_eq!(text.matches(&from).count(), 1, "{text}");
        let bytes = text
            .replacen(&from, &format!("\"version\": \"{new}\""), 1)
            .into_bytes();
        let sha = sha256_hex(&bytes);
        write_fresh(&reg.join("files").join(&sha), &bytes);
        file["sha256"] = json!(sha);
        file["bytes"] = json!(bytes.len());
        file["url"] = json!(format!("files/{sha}"));
    }
    let mut files: Vec<(String, String)> = record["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| {
            (
                file["path"].as_str().unwrap().to_string(),
                file["sha256"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    files.sort();
    let lines: String = files
        .iter()
        .map(|(path, sha)| format!("{sha}  {path}\n"))
        .collect();
    record["hash"] = json!(format!("sha256:{}", sha256_hex(lines.as_bytes())));
    record["version"] = json!(new);
    let body = serde_json::to_vec(&record).unwrap();
    let url = format!("{name}@{new}.json");
    write_fresh(&reg.join(&url), &body);
    let mut index = read_json(&reg.join("index.json"));
    let items = index["items"].as_array_mut().unwrap();
    let mut row = items
        .iter()
        .find(|row| row["name"] == name && row["version"] == old)
        .unwrap()
        .clone();
    row["version"] = json!(new);
    row["url"] = json!(url);
    row["sha256"] = json!(sha256_hex(&body));
    row["bytes"] = json!(body.len());
    items.push(row);
    write_fresh(
        &reg.join("index.json"),
        &serde_json::to_vec(&index).unwrap(),
    );
}

/// What `orbe.jsonc` in `dir` records of `id`.
fn recorded(dir: &Path, id: &str) -> Value {
    let text = fs::read_to_string(dir.join("orbe.jsonc")).unwrap();
    let value = orbe_scene::read_value(&text).unwrap();
    value["parts"][id].clone()
}

#[test]
fn add_records_each_part_and_a_second_add_writes_nothing() {
    let registry = Registry::built();
    let dir = tempfile::tempdir().unwrap();
    let version = highest_version(registry_env::dir(), "led-5mm");
    let stdout = registry.ok(dir.path(), &["add", "led-5mm"]);
    assert_eq!(
        stdout,
        format!("wrote parts/led-5mm {version}\nwrote orbe.jsonc\n")
    );
    let record = read_json(&registry_env::dir().join(format!("led-5mm@{version}.json")));
    assert_eq!(
        recorded(dir.path(), "led-5mm"),
        json!({ "version": version, "hash": record["hash"] })
    );
    let text = fs::read_to_string(dir.path().join("orbe.jsonc")).unwrap();
    assert!(text.contains("\"format\": 1"), "{text}");
    assert!(text.contains("\"catalogs\": [\"@orbefab\"]"), "{text}");

    let before = fs::read(dir.path().join("orbe.jsonc")).unwrap();
    let stdout = registry.ok(dir.path(), &["add", "led-5mm"]);
    assert_eq!(
        stdout,
        format!("parts/led-5mm is already led-5mm {version}, the newest\nnothing was written\n")
    );
    assert_eq!(fs::read(dir.path().join("orbe.jsonc")).unwrap(), before);

    let stdout = registry.ok(dir.path(), &["part", "led-5mm"]);
    assert!(
        stdout.starts_with("parts/led-5mm: as published\nled-5mm  "),
        "{stdout}"
    );
    let stdout = registry.ok(dir.path(), &["outdated"]);
    assert_eq!(
        stdout,
        "every part orbe.jsonc lists is the newest, as published\n"
    );
}

#[test]
fn a_pinned_version_installs_and_update_replaces_it() {
    let (registry, old, new) = Registry::with_newer_led();
    let dir = tempfile::tempdir().unwrap();
    let pinned = format!("led-5mm@{old}");

    let stdout = registry.ok(dir.path(), &["add", "--diff", &pinned]);
    assert!(
        stdout.starts_with(&format!(
            "parts/led-5mm: new, led-5mm {old}\n  new parts/led-5mm/"
        )),
        "{stdout}"
    );
    assert!(
        stdout.ends_with(&format!(
            "would write orbe.jsonc, recording led-5mm {old}\nnothing was written; run `orbe add {pinned}` to write it\n"
        )),
        "{stdout}"
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

    let stdout = registry.ok(dir.path(), &["add", &pinned]);
    assert_eq!(
        stdout,
        format!("wrote parts/led-5mm {old}\nwrote orbe.jsonc\n")
    );
    let stdout = registry.ok(dir.path(), &["add", &pinned]);
    assert_eq!(
        stdout,
        format!(
            "parts/led-5mm is already led-5mm {old}, the version asked for\nnothing was written\n"
        )
    );
    let (code, stdout, stderr) = registry.run(dir.path(), &["add", "led-5mm"]);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(stderr.starts_with("error[part_exists]: "), "{stderr}");
    assert!(
        stderr.contains("or run `orbe update` for its newest version"),
        "{stderr}"
    );
    let (code, _, stderr) = registry.run(dir.path(), &["add", "led-5mm@9.9.9"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.starts_with(
            "error[unknown_version]: the registry has no `led-5mm` 9.9.9. nothing was written\n"
        ),
        "{stderr}"
    );

    let stdout = registry.ok(dir.path(), &["outdated"]);
    assert_eq!(
        stdout,
        format!(
            "led-5mm {old}: {new} is newer\nrun `orbe update` to replace each copy that has a newer version and no edits\n"
        )
    );
    let before = fs::read(dir.path().join("parts/led-5mm/part.jsonc")).unwrap();
    let stdout = registry.ok(dir.path(), &["update", "--diff"]);
    assert!(
        stdout.starts_with(&format!(
            "parts/led-5mm: {old} to {new}\n--- parts/led-5mm/part.jsonc (yours)\n+++ parts/led-5mm/part.jsonc ({new})\n@@ "
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "-  \"version\": \"{old}\",\n+  \"version\": \"{new}\",\n"
        )),
        "{stdout}"
    );
    assert!(
        stdout.ends_with("nothing was written; run `orbe update led-5mm` to write it\n"),
        "{stdout}"
    );
    assert_eq!(
        fs::read(dir.path().join("parts/led-5mm/part.jsonc")).unwrap(),
        before
    );

    let stdout = registry.ok(dir.path(), &["update"]);
    assert_eq!(
        stdout,
        format!("replaced parts/led-5mm {old} with {new}\nwrote orbe.jsonc\n")
    );
    assert_eq!(recorded(dir.path(), "led-5mm")["version"], json!(new));
    let stdout = registry.ok(dir.path(), &["outdated"]);
    assert_eq!(
        stdout,
        "every part orbe.jsonc lists is the newest, as published\n"
    );
    let stdout = registry.ok(dir.path(), &["update"]);
    assert_eq!(
        stdout,
        "every part orbe.jsonc lists is the newest\nnothing was written\n"
    );
}

#[test]
fn an_edited_copy_is_named_and_update_stops_until_force() {
    let (registry, old, new) = Registry::with_newer_led();
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", &format!("led-5mm@{old}")]);
    let part = dir.path().join("parts/led-5mm/part.jsonc");
    let mut text = fs::read_to_string(&part).unwrap();
    text.push_str("// my note\n");
    fs::write(&part, &text).unwrap();

    let stdout = registry.ok(dir.path(), &["part", "led-5mm"]);
    assert!(
        stdout.starts_with(&format!(
            "parts/led-5mm: edited since published; it differs from led-5mm {old} as orbe.jsonc records it\n"
        )),
        "{stdout}"
    );
    let card = registry.ok(dir.path(), &["part", "led-5mm", "--json"]);
    let card: Value = serde_json::from_str(&card).unwrap();
    assert_eq!(card["data"]["edited"], true);
    let stdout = registry.ok(dir.path(), &["outdated"]);
    assert!(
        stdout.starts_with(&format!(
            "led-5mm {old}: edited since published; {new} is newer\n"
        )),
        "{stdout}"
    );

    let (code, stdout, stderr) = registry.run(dir.path(), &["update"]);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(
        stderr.starts_with(&format!(
            "error[part_edited]: parts/led-5mm was edited since led-5mm {old} was published. nothing was written\n--- parts/led-5mm/part.jsonc (yours)\n+++ parts/led-5mm/part.jsonc ({new})\n"
        )),
        "{stderr}"
    );
    assert!(stderr.contains("-// my note\n"), "{stderr}");
    assert!(
        stderr.ends_with("  hint: keep the edits in a part of your own with `orbe part copy led-5mm <new-name>`, or lose them with `orbe update --force led-5mm`\n"),
        "{stderr}"
    );
    assert_eq!(fs::read_to_string(&part).unwrap(), text);

    let stdout = registry.ok(dir.path(), &["update", "--force", "led-5mm"]);
    assert_eq!(
        stdout,
        format!("replaced parts/led-5mm {old} with {new}\nwrote orbe.jsonc\n")
    );
    assert!(!fs::read_to_string(&part).unwrap().contains("my note"));
    let stdout = registry.ok(dir.path(), &["outdated"]);
    assert_eq!(
        stdout,
        "every part orbe.jsonc lists is the newest, as published\n"
    );
}

/// A board's copy holds the parts it is built from, so its hash covers them, and it updates
/// as one unit.
#[test]
fn a_board_copy_covers_the_parts_inside_it() {
    let registry = Registry::built();
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", "nano-board"]);
    let version = recorded(dir.path(), "nano-board")["version"].clone();
    let inner = dir
        .path()
        .join("parts/nano-board/parts/led-0603/part.jsonc");
    let published = fs::read(&inner).unwrap();
    let mut edited = published.clone();
    edited.extend_from_slice(b"// mine\n");
    fs::write(&inner, &edited).unwrap();

    let stdout = registry.ok(dir.path(), &["outdated"]);
    assert_eq!(
        stdout,
        format!(
            "nano-board {}: edited since published\n",
            version.as_str().unwrap()
        )
    );
    let (code, _, stderr) = registry.run(dir.path(), &["update", "nano-board"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("--- parts/nano-board/parts/led-0603/part.jsonc (yours)"),
        "{stderr}"
    );
    registry.ok(dir.path(), &["update", "--force", "nano-board"]);
    assert_eq!(fs::read(&inner).unwrap(), published);
    let stdout = registry.ok(dir.path(), &["outdated"]);
    assert_eq!(
        stdout,
        "every part orbe.jsonc lists is the newest, as published\n"
    );
}

#[test]
fn a_missing_folder_is_named_and_written_again_only_when_named() {
    let registry = Registry::built();
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", "led-5mm"]);
    let version = highest_version(registry_env::dir(), "led-5mm");
    fs::remove_dir_all(dir.path().join("parts/led-5mm")).unwrap();
    let stdout = registry.ok(dir.path(), &["outdated"]);
    assert_eq!(
        stdout,
        format!(
            "led-5mm {version}: missing from parts/; run `orbe update led-5mm` to write it again, or remove it from orbe.jsonc\n"
        )
    );
    let stdout = registry.ok(dir.path(), &["update"]);
    assert_eq!(
        stdout,
        "skipped led-5mm: parts/led-5mm is gone; run `orbe update led-5mm` to write it again\nnothing was written\n"
    );
    assert!(!dir.path().join("parts/led-5mm").exists());
    let stdout = registry.ok(dir.path(), &["update", "led-5mm"]);
    assert_eq!(
        stdout,
        format!("wrote parts/led-5mm {version}\nwrote orbe.jsonc\n")
    );
    assert!(dir.path().join("parts/led-5mm/part.jsonc").is_file());
}

#[test]
fn outdated_and_update_need_a_project_file() {
    let registry = Registry::built();
    let dir = tempfile::tempdir().unwrap();
    for args in [&["outdated"][..], &["update"][..]] {
        let (code, stdout, stderr) = registry.run(dir.path(), args);
        assert_eq!(code, 1, "{stdout}{stderr}");
        assert_eq!(
            stderr,
            "error[no_project_file]: no orbe.jsonc in this folder or above, so orbe knows of no part this project added\n  hint: `orbe add <id>` writes it, with each part it adds\n"
        );
    }
    let (code, _, stderr) = registry.run(dir.path(), &["update", "led-5mm"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.starts_with("error[part_missing]: `led-5mm` is not in this project\n"),
        "{stderr}"
    );
}

#[test]
fn part_copy_makes_a_part_of_the_projects_own() {
    let registry = Registry::built();
    let dir = tempfile::tempdir().unwrap();
    registry.ok(
        dir.path(),
        &["add", "led-5mm", "battery-aa-4x", "resistor-axial"],
    );
    let version = highest_version(registry_env::dir(), "led-5mm");
    let before = fs::read(dir.path().join("orbe.jsonc")).unwrap();
    let stdout = registry.ok(dir.path(), &["part", "copy", "led-5mm", "my-led"]);
    assert_eq!(
        stdout,
        format!(
            "wrote ./my-led, a copy of led-5mm {version} from parts/led-5mm\nname it in a scene beside it as \"type\": \"./my-led\"; orbe add and orbe update never touch it\n"
        )
    );
    let text = fs::read_to_string(dir.path().join("my-led/part.jsonc")).unwrap();
    assert!(text.contains("\"part\": \"my-led\""), "{text}");
    assert!(dir.path().join("my-led/my-led.glb").is_file());
    assert!(dir.path().join("my-led/my-led.anchors.json").is_file());
    assert_eq!(fs::read(dir.path().join("orbe.jsonc")).unwrap(), before);

    fs::write(
        dir.path().join("scene.jsonc"),
        r#"{
  "format": 1,
  "parts": {
    "bat": { "type": "battery-aa-4x" },
    "r1": { "type": "resistor-axial", "resistance": "390" },
    "d1": { "type": "./my-led" }
  },
  "wires": [["bat.pos", "r1.a"], ["r1.b", "d1.anode"], ["d1.cathode", "bat.neg"]],
  "ground": "bat.neg"
}
"#,
    )
    .unwrap();
    let stdout = registry.ok(dir.path(), &["check"]);
    assert!(
        stdout.starts_with("scene.jsonc: ok, 3 scene parts"),
        "{stdout}"
    );
    let stdout = registry.ok(dir.path(), &["part", "./my-led"]);
    assert!(
        stdout.starts_with(
            "./my-led: a part of this project's own, named as \"type\": \"./my-led\"\nmy-led  "
        ),
        "{stdout}"
    );

    let (code, _, stderr) = registry.run(dir.path(), &["part", "copy", "led-5mm", "my-led"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.starts_with("error[part_exists]: ./my-led is already there. nothing was written\n"),
        "{stderr}"
    );

    // With no copy in the project, the registry's newest is copied.
    let empty = tempfile::tempdir().unwrap();
    let stdout = registry.ok(empty.path(), &["part", "copy", "led-5mm", "red"]);
    assert!(
        stdout.starts_with(&format!(
            "wrote ./red, a copy of led-5mm {version} from the registry\n"
        )),
        "{stdout}"
    );
    assert!(!empty.path().join("orbe.jsonc").exists());
}
