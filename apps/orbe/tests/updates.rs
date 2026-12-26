//! `orbe.jsonc`, `orbe add <id>@<version>`, `--diff`, `orbe outdated`, `orbe update`,
//! `orbe part copy` and `orbe part` on the project's own copy, against a registry built from
//! this commit and a copy of it with a newer `led-5mm`. Nothing here calls orbefab.com.

#[path = "registry_env.rs"]
mod registry_env;

use std::fs;
use std::os::unix::fs::PermissionsExt;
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
        let old = highest_version(registry_env::dir(), "led-5mm");
        let new = next_patch(&old);
        (Registry::changed(&["led-5mm"], None, &[]), old, new)
    }

    /// The built registry with each of `newer` published again at its next patch version,
    /// whose row asks for `orbe` when one is given, and with every row of each of `unreadable`
    /// asking for an orbe far newer than this one.
    fn changed(newer: &[&str], orbe: Option<&str>, unreadable: &[&str]) -> Registry {
        let copy = tempfile::tempdir().unwrap();
        let reg = copy.path().join("r");
        link_tree(registry_env::dir(), &reg);
        for name in newer {
            let old = highest_version(&reg, name);
            publish(&reg, name, &old, &next_patch(&old), orbe);
        }
        if !unreadable.is_empty() {
            let mut index = read_json(&reg.join("index.json"));
            for row in index["items"].as_array_mut().unwrap() {
                if unreadable.contains(&row["name"].as_str().unwrap()) {
                    row["orbe"] = json!(FAR_ORBE);
                }
            }
            write_fresh(
                &reg.join("index.json"),
                &serde_json::to_vec(&index).unwrap(),
            );
        }
        Registry {
            template: format!("file://{}/{{name}}.json", reg.display()),
            cache: tempfile::tempdir().unwrap(),
            _copy: Some(copy),
        }
    }

    /// Publishes `name` again at its next patch version in this registry's copy, its row
    /// asking for `orbe`.
    fn publish_next(&self, name: &str, orbe: &str) {
        let reg = self._copy.as_ref().unwrap().path().join("r");
        let old = highest_version(&reg, name);
        publish(&reg, name, &old, &next_patch(&old), Some(orbe));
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

/// An orbe version far past this one.
const FAR_ORBE: &str = "99.0.0";

fn next_patch(version: &str) -> String {
    let mut parts: Vec<u64> = version.split('.').map(|n| n.parse().unwrap()).collect();
    parts[2] += 1;
    format!("{}.{}.{}", parts[0], parts[1], parts[2])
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
/// Its row asks for `orbe` when one is given.
fn publish(reg: &Path, name: &str, old: &str, new: &str, orbe: Option<&str>) {
    let from = format!("\"version\": \"{old}\"");
    let to = format!("\"version\": \"{new}\"");
    publish_edited(reg, name, (old, new), orbe, ("part.jsonc", &from, &to));
}

/// Publishes `name` at the second of `versions`, its files those of the first with one text in
/// one file replaced: `edit` is the file's path, the text and the new text.
fn publish_edited(
    reg: &Path,
    name: &str,
    versions: (&str, &str),
    orbe: Option<&str>,
    edit: (&str, &str, &str),
) {
    let (old, new) = versions;
    let (path, from, to) = edit;
    let mut record = read_json(&reg.join(format!("{name}@{old}.json")));
    for file in record["files"].as_array_mut().unwrap() {
        if file["path"] != path {
            continue;
        }
        let sha = file["sha256"].as_str().unwrap().to_string();
        let text = fs::read_to_string(reg.join("files").join(&sha)).unwrap();
        assert_eq!(text.matches(from).count(), 1, "{text}");
        let bytes = text.replacen(from, to, 1).into_bytes();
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
    if let Some(orbe) = orbe {
        row["orbe"] = json!(orbe);
    }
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
    let orbe = env!("CARGO_PKG_VERSION");
    assert!(text.contains(&format!("\"orbe\": \"{orbe}\"")), "{text}");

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

    // With no ids the edited copy is named and left. Naming it shows the diff.
    let stdout = registry.ok(dir.path(), &["update"]);
    assert_eq!(
        stdout,
        format!(
            "skipped led-5mm {old}: edited since published; `orbe update led-5mm` shows what {new} changes, and `orbe update --force led-5mm` replaces it\nnothing was written\n"
        )
    );
    let (code, stdout, stderr) = registry.run(dir.path(), &["update", "led-5mm"]);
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
            "wrote ./my-led, a copy of led-5mm {version} from parts/led-5mm\nname it in a scene beside it as \"type\": \"./my-led\"; orbe add and orbe update never touch it\nfor another part, change what in ./my-led/part.jsonc still describes led-5mm: `title`, `summary`, `docs`, `real`, `not_simulated` and the `source` of each value\n"
        )
    );
    let text = fs::read_to_string(dir.path().join("my-led/part.jsonc")).unwrap();
    assert!(text.contains("\"part\": \"my-led\""), "{text}");
    // The buy links sell the LED that was copied, so they stay behind, with nothing else.
    let old = fs::read_to_string(dir.path().join("parts/led-5mm/part.jsonc")).unwrap();
    let old: serde_json::Value =
        jsonc_parser::parse_to_serde_value(&old, &Default::default()).unwrap();
    let mut new: serde_json::Value =
        jsonc_parser::parse_to_serde_value(&text, &Default::default()).unwrap();
    assert!(old["buy"][0]["url"].is_string(), "{old}");
    new["part"] = "led-5mm".into();
    new["buy"] = old["buy"].clone();
    assert_eq!(new, old);
    // With no breadboard in the project, the card says that, and not that it plugs into none.
    let stdout = registry.ok(dir.path(), &["part", "./my-led"]);
    assert!(
        stdout.contains(
            "\nthe project has no breadboard, so orbe did not try the leads in its holes. `orbe add breadboard-400` adds one\n"
        ),
        "{stdout}"
    );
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
    // On a breadboard, the copy's legs go into its holes as the catalog part's do, by the
    // anchors file the copy renamed.
    registry.ok(dir.path(), &["add", "breadboard-400"]);
    fs::write(
        dir.path().join("scene.jsonc"),
        r#"{
  "format": 4,
  "parts": {
    "bb": { "type": "breadboard-400" },
    "bat": { "type": "battery-aa-4x" },
    "r1": { "type": "resistor-axial", "resistance": "390" },
    "d1": { "type": "./my-led" }
  },
  "layout": {
    "bb": { "at": [0, 0, 0] },
    "bat": { "at": [0, -60, 0] },
    "r1": { "on": { "a": "bb.d25" } },
    "d1": { "on": { "anode": "bb.c29" } }
  },
  "wires": [["bat.pos", "bb.a25"], ["bb.a30", "bat.neg"]],
  "ground": "bat.neg"
}
"#,
    )
    .unwrap();
    let stdout = registry.ok(dir.path(), &["check"]);
    assert!(
        stdout.starts_with("scene.jsonc: ok, 4 scene parts"),
        "{stdout}"
    );
    let stdout = registry.ok(dir.path(), &["part", "./my-led"]);
    assert!(
        stdout.starts_with(
            "./my-led: a part of this project's own, named as \"type\": \"./my-led\"\nmy-led  "
        ),
        "{stdout}"
    );
    assert!(stdout.contains("\"on\": { \"anode\": \"bb."), "{stdout}");

    let (code, _, stderr) = registry.run(dir.path(), &["part", "copy", "led-5mm", "my-led"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.starts_with("error[part_exists]: ./my-led is already there. nothing was written\n"),
        "{stderr}"
    );

    // A finding in the copy names the file at the path the project has it.
    let file = dir.path().join("my-led/part.jsonc");
    fs::write(&file, text.replacen("\"anode\"", "\"anodd\"", 1)).unwrap();
    let (code, _, stderr) = registry.run(dir.path(), &["part", "./my-led"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("./my-led/part.jsonc:"), "{stderr}");
    assert!(!stderr.contains("parts/my-led"), "{stderr}");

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

/// A Block brings its own scene, so it installs into the folder named, which becomes a
/// project of its own, and never into a project above it. `scene_exists`'s hint then works.
#[test]
fn a_block_installs_into_its_own_folder_below_a_project() {
    let registry = Registry::built();
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", "nano-led-fade"]);
    let (code, _, stderr) = registry.run(dir.path(), &["add", "nano-button-led"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains(
            "hint: install it into an empty folder: `mkdir nano-button-led && orbe add -C nano-button-led nano-button-led`"
        ),
        "{stderr}"
    );
    let scene = fs::read(dir.path().join("scene.jsonc")).unwrap();

    fs::create_dir(dir.path().join("nano-button-led")).unwrap();
    let stdout = registry.ok(
        dir.path(),
        &["add", "-C", "nano-button-led", "nano-button-led"],
    );
    assert!(
        stdout.ends_with(
            "wrote nano-button-led/orbe.jsonc\ninstalled the Block `nano-button-led`. run `orbe check nano-button-led/scene.jsonc` and `orbe test nano-button-led`\n"
        ),
        "{stdout}"
    );
    let block = dir.path().join("nano-button-led");
    for file in ["scene.jsonc", "orbe.jsonc", "parts/nano-board/part.jsonc"] {
        assert!(block.join(file).is_file(), "{file}");
    }
    assert_eq!(fs::read(dir.path().join("scene.jsonc")).unwrap(), scene);
    assert!(recorded(dir.path(), "led-5mm").is_object());
    assert!(recorded(&block, "nano-board").is_object());

    // An empty folder below a project, from inside it.
    let empty = dir.path().join("empty");
    fs::create_dir(&empty).unwrap();
    let stdout = registry.ok(&empty, &["add", "nano-button-led"]);
    assert!(
        stdout.ends_with("run `orbe check scene.jsonc` and `orbe test`\n"),
        "{stdout}"
    );
    assert!(empty.join("scene.jsonc").is_file());
    assert!(empty.join("orbe.jsonc").is_file());
    registry.ok(&empty, &["check"]);
}

/// The error `orbe` gives when a path leads out of the project's folder.
fn led_out(stderr: &str, shown: &str) {
    assert!(
        stderr.starts_with(&format!(
            "error[outside_project]: {shown} leads out of the project's folder, and a project reads only inside its own folder."
        )),
        "{stderr}"
    );
}

/// A project reads only inside its own folder, so `outdated`, `update`, `part` and `part
/// copy` refuse a part folder, a `parts/` or a path that leads out of it, and read nothing
/// there. A link that stays inside is followed.
#[cfg(unix)]
#[test]
fn a_link_that_leads_out_of_the_project_is_never_read() {
    use std::os::unix::fs::symlink;
    let (registry, old, _) = Registry::with_newer_led();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("p");
    fs::create_dir(&project).unwrap();
    registry.ok(&project, &["add", &format!("led-5mm@{old}")]);
    let outside = dir.path().join("outside");
    fs::rename(project.join("parts/led-5mm"), &outside).unwrap();
    fs::write(outside.join("secret.txt"), "TOP SECRET\n").unwrap();
    symlink(&outside, project.join("parts/led-5mm")).unwrap();

    for args in [
        &["outdated"][..],
        &["update"],
        &["update", "--diff", "led-5mm"],
        &["update", "--force", "led-5mm"],
        &["part", "led-5mm"],
        &["part", "copy", "led-5mm", "mine"],
    ] {
        let (code, stdout, stderr) = registry.run(&project, args);
        assert_eq!(code, 1, "{args:?}: {stdout}{stderr}");
        assert!(!stdout.contains("secret"), "{args:?}: {stdout}");
        led_out(&stderr, "parts/led-5mm");
    }
    assert!(!project.join("mine").exists());
    assert!(outside.join("secret.txt").is_file());

    // A part of the project's own named by a path that leads out, or by a link that does.
    let (_, _, stderr) = registry.run(&project, &["part", "../outside"]);
    led_out(&stderr, "../outside");
    symlink(&outside, project.join("mine")).unwrap();
    let (_, _, stderr) = registry.run(&project, &["part", "./mine"]);
    led_out(&stderr, "./mine");
    fs::remove_file(project.join("mine")).unwrap();

    // `parts/` itself a link out.
    fs::remove_file(project.join("parts/led-5mm")).unwrap();
    let parts_out = dir.path().join("parts-out");
    fs::rename(project.join("parts"), &parts_out).unwrap();
    fs::rename(&outside, parts_out.join("led-5mm")).unwrap();
    symlink(&parts_out, project.join("parts")).unwrap();
    let (code, _, stderr) = registry.run(&project, &["outdated"]);
    assert_eq!(code, 1, "{stderr}");
    led_out(&stderr, "parts/led-5mm");

    // A link that stays inside the project is read.
    fs::remove_file(project.join("parts")).unwrap();
    fs::create_dir_all(project.join("kept")).unwrap();
    fs::rename(&parts_out, project.join("kept/parts")).unwrap();
    fs::remove_file(project.join("kept/parts/led-5mm/secret.txt")).unwrap();
    symlink("kept/parts", project.join("parts")).unwrap();
    let stdout = registry.ok(&project, &["part", "led-5mm"]);
    assert!(
        stdout.starts_with("parts/led-5mm: as published\n"),
        "{stdout}"
    );
}

/// A file where a part's folder belongs is in the way: `add` names it, `update` stops on it,
/// and `update --force` replaces it.
#[test]
fn a_file_where_a_copy_belongs_is_named_and_replaced_only_by_force() {
    let (registry, old, new) = Registry::with_newer_led();
    let dir = tempfile::tempdir().unwrap();
    let pinned = format!("led-5mm@{old}");
    registry.ok(dir.path(), &["add", &pinned]);
    let copy = dir.path().join("parts/led-5mm");
    fs::remove_dir_all(&copy).unwrap();
    fs::write(&copy, "not a folder\n").unwrap();

    let (code, _, stderr) = registry.run(dir.path(), &["add", &pinned]);
    assert_eq!(code, 1, "{stderr}");
    assert_eq!(
        stderr,
        format!(
            "error[part_exists]: parts/led-5mm is already a file, not a folder\n  hint: remove it and run `orbe add {pinned}`\n"
        )
    );
    let stdout = registry.ok(dir.path(), &["outdated"]);
    assert!(
        stdout.starts_with(&format!(
            "led-5mm {old}: parts/led-5mm is a file, not a folder; {new} is newer\n"
        )),
        "{stdout}"
    );
    let (code, _, stderr) = registry.run(dir.path(), &["update", "led-5mm"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.starts_with(
            "error[file_exists]: parts/led-5mm is a file, not a folder. nothing was written\n"
        ),
        "{stderr}"
    );
    let stdout = registry.ok(dir.path(), &["update", "--diff", "led-5mm"]);
    assert!(
        stdout.starts_with(&format!(
            "parts/led-5mm: {old} a file, not a folder, to {new}\nnew parts/led-5mm/"
        )),
        "{stdout}"
    );
    assert!(copy.is_file());
    let stdout = registry.ok(dir.path(), &["update", "--force", "led-5mm"]);
    assert_eq!(
        stdout,
        format!("replaced parts/led-5mm {old} with {new}\nwrote orbe.jsonc\n")
    );
    assert!(copy.join("part.jsonc").is_file());
}

/// `orbe part copy` copies a part. A Block is a usage error, and a part whose every version
/// needs a newer orbe says so.
#[test]
fn part_copy_names_a_block_and_a_part_for_a_newer_orbe() {
    let registry = Registry::changed(&[], None, &["bme280"]);
    let dir = tempfile::tempdir().unwrap();
    let (code, _, stderr) = registry.run(dir.path(), &["part", "copy", "nano-button-led", "mine"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.starts_with(
            "error[usage]: `nano-button-led` is a Block, and `orbe part copy` copies a part\n"
        ),
        "{stderr}"
    );
    let (code, _, stderr) = registry.run(dir.path(), &["part", "copy", "bme280", "mine"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.starts_with("error[part_format]: `bme280` ")
            && stderr.contains("needs a newer orbe"),
        "{stderr}"
    );
    assert!(
        stderr.contains("hint: curl -fsSL https://orbefab.com/orbe/install.sh | sh"),
        "{stderr}"
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// A newer version that needs a newer orbe is named, and neither `outdated` nor `update`
/// offers `orbe update` for it.
#[test]
fn a_version_for_a_newer_orbe_is_named_and_not_offered() {
    let registry = Registry::changed(&["led-5mm"], Some(FAR_ORBE), &[]);
    let old = highest_version(registry_env::dir(), "led-5mm");
    let new = next_patch(&old);
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", "led-5mm"]);
    let stdout = registry.ok(dir.path(), &["outdated"]);
    assert_eq!(
        stdout,
        format!(
            "led-5mm {old}: {new} is newer and needs a newer orbe\na version that needs a newer orbe installs once orbe is updated: `curl -fsSL https://orbefab.com/orbe/install.sh | sh`\n"
        )
    );
    let skipped = format!(
        "skipped led-5mm {old}: {new} is newer and needs a newer orbe; `curl -fsSL https://orbefab.com/orbe/install.sh | sh` installs it\nnothing was written\n"
    );
    assert_eq!(registry.ok(dir.path(), &["update"]), skipped);
    assert_eq!(registry.ok(dir.path(), &["update", "--diff"]), skipped);
    let stdout = registry.ok(dir.path(), &["update", "led-5mm"]);
    assert!(
        stdout.starts_with(&format!(
            "parts/led-5mm is already led-5mm {old}, the newest this orbe reads; {new} needs a newer orbe"
        )),
        "{stdout}"
    );
}

/// `orbe update` with no ids replaces every copy that has a newer version and no edits, and
/// names each edited copy it leaves.
#[test]
fn update_with_no_ids_replaces_the_unedited_and_names_the_edited() {
    let registry = Registry::changed(&["led-5mm", "resistor-axial"], None, &[]);
    let led = highest_version(registry_env::dir(), "led-5mm");
    let resistor = highest_version(registry_env::dir(), "resistor-axial");
    let dir = tempfile::tempdir().unwrap();
    registry.ok(
        dir.path(),
        &[
            "add",
            &format!("led-5mm@{led}"),
            &format!("resistor-axial@{resistor}"),
        ],
    );
    let part = dir.path().join("parts/led-5mm/part.jsonc");
    let mut text = fs::read_to_string(&part).unwrap();
    text.push_str("// mine\n");
    fs::write(&part, &text).unwrap();

    let stdout = registry.ok(dir.path(), &["outdated"]);
    assert!(
        stdout.ends_with(
            "run `orbe update` to replace each copy that has a newer version and no edits\n"
        ),
        "{stdout}"
    );
    let stdout = registry.ok(dir.path(), &["update"]);
    let (led_new, resistor_new) = (next_patch(&led), next_patch(&resistor));
    assert_eq!(
        stdout,
        format!(
            "skipped led-5mm {led}: edited since published; `orbe update led-5mm` shows what {led_new} changes, and `orbe update --force led-5mm` replaces it\nreplaced parts/resistor-axial {resistor} with {resistor_new}\nwrote orbe.jsonc\n"
        )
    );
    assert_eq!(
        recorded(dir.path(), "resistor-axial")["version"],
        json!(resistor_new)
    );
    assert_eq!(recorded(dir.path(), "led-5mm")["version"], json!(led));
    assert_eq!(fs::read_to_string(&part).unwrap(), text);
    let envelope: Value =
        serde_json::from_str(&registry.ok(dir.path(), &["update", "--json"])).unwrap();
    assert_eq!(envelope["data"]["skipped"][0]["id"], "led-5mm");

    // Now only the edited copy is out of date, so `outdated` offers no bare `orbe update`.
    let stdout = registry.ok(dir.path(), &["outdated"]);
    assert_eq!(
        stdout,
        format!("led-5mm {led}: edited since published; {led_new} is newer\n")
    );
}

/// Every command that works in a project refuses an `orbe.jsonc` it cannot read, with the same
/// message and hint, the ones that read a scene and the ones that read the registry.
#[test]
fn every_command_refuses_a_project_file_it_cannot_read() {
    let registry = Registry::built();
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", "led-5mm", "battery-9v"]);
    registry.ok(dir.path(), &["part", "copy", "led-5mm", "my-led"]);
    let scene = r#"{
  "format": 4,
  "parts": {
    "bat": { "type": "battery-9v" },
    "led": { "type": "led-5mm" },
  },
  "wires": [["bat.pos", "led.anode"], ["bat.neg", "led.cathode"]],
  "ground": "bat.neg",
}
"#;
    fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
    fs::create_dir(dir.path().join("tests")).unwrap();
    fs::write(dir.path().join("tests/a.test"), "open\nstep 1ms\n").unwrap();
    registry.ok(dir.path(), &["check", "scene.jsonc"]);
    let keep = "fix that in orbe.jsonc, and keep the file";
    let install = "curl -fsSL https://orbefab.com/orbe/install.sh | sh";
    let newer = "a newer orbe may read it";
    for (text, says, hint) in [
        (
            "{ broken\n",
            "orbe.jsonc is not JSONC orbe reads. line 1: ",
            keep,
        ),
        (
            "{ \"format\": 2, \"parts\": {} }\n",
            "orbe.jsonc is format 2, and this orbe reads format 1; this project needs a newer orbe",
            install,
        ),
        (
            "{ \"format\": 2, \"orbe\": \"99.0.0\", \"boards\": 2 }\n",
            "this project needs orbe 99.0.0 or newer, and this is orbe ",
            install,
        ),
        (
            "{ \"format\": 1, \"boards\": 2 }\n",
            "orbe.jsonc has the key `boards`, and this orbe reads `format`, `orbe` and `parts`",
            newer,
        ),
        (
            "{ \"format\": 1, \"orbe\": \"9.0.0-rc.1\" }\n",
            "orbe.jsonc gives `orbe` as \"9.0.0-rc.1\", which is not three numbers",
            keep,
        ),
        (
            "{ \"format\": 1, \"catalogs\": [\"@orbefab\"] }\n",
            "orbe.jsonc has the key `catalogs`, which orbe does not read",
            "remove `catalogs` and its value",
        ),
    ] {
        fs::write(dir.path().join("orbe.jsonc"), text).unwrap();
        for args in [
            &["check", "scene.jsonc"][..],
            &["lint", "scene.jsonc"],
            &["nets", "scene.jsonc"],
            &["facts", "scene.jsonc"],
            &["draw", "scene.jsonc", "--out", "drawn.png"],
            &["sheet", "scene.jsonc"],
            &["open", "scene.jsonc"],
            &["test"],
            &["add", "resistor-axial"],
            &["outdated"],
            &["update"],
            &["part", "led-5mm"],
            &["part", "./my-led"],
        ] {
            let (code, stdout, stderr) = registry.run(dir.path(), args);
            let said = format!("{stdout}{stderr}");
            assert_ne!(code, 0, "{args:?} on {text}: {said}");
            let message = format!("error[project_file]: {says}");
            assert!(said.contains(&message), "{args:?} on {text}: {said}");
            assert!(said.contains(hint), "{args:?} on {text}: {said}");
        }
    }
}

/// `--diff` shows what `update` would change in a copy `orbe.jsonc` does not list, without
/// `--force`, and writes nothing.
#[test]
fn update_diff_shows_a_copy_the_project_file_does_not_list() {
    let (registry, old, new) = Registry::with_newer_led();
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", &format!("led-5mm@{old}")]);
    fs::remove_file(dir.path().join("orbe.jsonc")).unwrap();
    let before = fs::read(dir.path().join("parts/led-5mm/part.jsonc")).unwrap();
    let stdout = registry.ok(dir.path(), &["update", "--diff", "led-5mm"]);
    assert!(
        stdout.starts_with(&format!(
            "parts/led-5mm: not in orbe.jsonc, to {new}\n--- parts/led-5mm/part.jsonc (yours)\n"
        )),
        "{stdout}"
    );
    assert!(
        stdout.ends_with("nothing was written; run `orbe update --force led-5mm` to write it\n"),
        "{stdout}"
    );
    assert_eq!(
        fs::read(dir.path().join("parts/led-5mm/part.jsonc")).unwrap(),
        before
    );
    let (code, _, stderr) = registry.run(dir.path(), &["update", "led-5mm"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("run `orbe update --diff led-5mm`"),
        "{stderr}"
    );
}

/// `orbe part copy` renames the `part` field however the copy spaces it.
#[test]
fn part_copy_renames_the_part_field_whatever_its_spacing() {
    let registry = Registry::built();
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", "led-5mm"]);
    let part = dir.path().join("parts/led-5mm/part.jsonc");
    let text = fs::read_to_string(&part).unwrap();
    assert_eq!(text.matches("\"part\": \"led-5mm\"").count(), 1, "{text}");
    fs::write(
        &part,
        text.replace(
            "\"part\": \"led-5mm\"",
            "\"part\" :\n  /* id */ \"led-5mm\"",
        ),
    )
    .unwrap();
    registry.ok(dir.path(), &["part", "copy", "led-5mm", "my-led"]);
    let copied = fs::read_to_string(dir.path().join("my-led/part.jsonc")).unwrap();
    assert!(
        copied.contains("\"part\" :\n  /* id */ \"my-led\""),
        "{copied}"
    );
    let stdout = registry.ok(dir.path(), &["part", "./my-led"]);
    assert!(
        stdout.lines().nth(1).unwrap().starts_with("my-led  "),
        "{stdout}"
    );
}

/// `orbe update --diff` with no ids shows what `orbe update` with no ids would write: it skips
/// an edited copy the same way, and only that copy's own line names `--force`.
#[test]
fn update_diff_with_no_ids_shows_what_update_writes() {
    let registry = Registry::changed(&["led-5mm", "resistor-axial"], None, &[]);
    let led = highest_version(registry_env::dir(), "led-5mm");
    let resistor = highest_version(registry_env::dir(), "resistor-axial");
    let (led_new, resistor_new) = (next_patch(&led), next_patch(&resistor));
    let dir = tempfile::tempdir().unwrap();
    registry.ok(
        dir.path(),
        &[
            "add",
            &format!("led-5mm@{led}"),
            &format!("resistor-axial@{resistor}"),
        ],
    );
    let part = dir.path().join("parts/led-5mm/part.jsonc");
    let mut text = fs::read_to_string(&part).unwrap();
    text.push_str("// mine\n");
    fs::write(&part, &text).unwrap();

    let stdout = registry.ok(dir.path(), &["update", "--diff"]);
    assert!(
        stdout.starts_with(&format!(
            "skipped led-5mm {led}: edited since published; `orbe update led-5mm` shows what {led_new} changes, and `orbe update --force led-5mm` replaces it\nparts/resistor-axial: {resistor} to {resistor_new}\n"
        )),
        "{stdout}"
    );
    assert!(!stdout.contains("parts/led-5mm/part.jsonc"), "{stdout}");
    assert!(
        stdout.ends_with("nothing was written; run `orbe update resistor-axial` to write it\n"),
        "{stdout}"
    );
    let envelope: Value =
        serde_json::from_str(&registry.ok(dir.path(), &["update", "--diff", "--json"])).unwrap();
    assert_eq!(envelope["data"]["would_write"], json!(["resistor-axial"]));
    assert_eq!(envelope["data"]["skipped"][0]["id"], "led-5mm");
    assert_eq!(envelope["data"]["skipped"][0]["reason"], "edited");
    assert_eq!(fs::read_to_string(&part).unwrap(), text);

    // `orbe update` writes just what `--diff` named.
    let envelope: Value =
        serde_json::from_str(&registry.ok(dir.path(), &["update", "--json"])).unwrap();
    let wrote: Vec<&Value> = envelope["data"]["wrote"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| &row["id"])
        .collect();
    assert_eq!(wrote, [&json!("resistor-axial")]);

    // `--force` adds the edited copy.
    let stdout = registry.ok(dir.path(), &["update", "--diff", "--force"]);
    assert!(
        stdout.ends_with("nothing was written; run `orbe update --force led-5mm` to write it\n"),
        "{stdout}"
    );
}

/// `orbe update` with no ids names each copy it skips, and why, in its text and in `--json`'s
/// `skipped`: an edited copy, a file in the way, a folder that is gone, and a newer version
/// only a newer orbe reads. A file in the way names `--diff` to show the change.
#[test]
fn update_names_each_skip_and_its_reason() {
    let registry = Registry::changed(&["led-5mm", "resistor-axial", "battery-9v"], None, &[]);
    registry.publish_next("tactile-switch-6mm", FAR_ORBE);
    let have = |id: &str| highest_version(registry_env::dir(), id);
    let dir = tempfile::tempdir().unwrap();
    let pinned: Vec<String> = [
        "battery-9v",
        "led-5mm",
        "resistor-axial",
        "tactile-switch-6mm",
    ]
    .iter()
    .map(|id| format!("{id}@{}", have(id)))
    .collect();
    let mut args = vec!["add"];
    args.extend(pinned.iter().map(String::as_str));
    registry.ok(dir.path(), &args);
    fs::remove_dir_all(dir.path().join("parts/battery-9v")).unwrap();
    let part = dir.path().join("parts/led-5mm/part.jsonc");
    let mut text = fs::read_to_string(&part).unwrap();
    text.push_str("// mine\n");
    fs::write(&part, &text).unwrap();
    let resistor = dir.path().join("parts/resistor-axial");
    fs::remove_dir_all(&resistor).unwrap();
    fs::write(&resistor, "not a folder\n").unwrap();

    let (led, resistor_old, switch) = (
        have("led-5mm"),
        have("resistor-axial"),
        have("tactile-switch-6mm"),
    );
    let (led_new, resistor_new, switch_new) = (
        next_patch(&led),
        next_patch(&resistor_old),
        next_patch(&switch),
    );
    let stdout = registry.ok(dir.path(), &["update"]);
    assert_eq!(
        stdout,
        format!(
            "skipped battery-9v: parts/battery-9v is gone; run `orbe update battery-9v` to write it again\n\
             skipped led-5mm {led}: edited since published; `orbe update led-5mm` shows what {led_new} changes, and `orbe update --force led-5mm` replaces it\n\
             skipped resistor-axial {resistor_old}: parts/resistor-axial is a file, not a folder; `orbe update --diff resistor-axial` shows what {resistor_new} changes, and `orbe update --force resistor-axial` replaces it\n\
             skipped tactile-switch-6mm {switch}: {switch_new} is newer and needs a newer orbe; `curl -fsSL https://orbefab.com/orbe/install.sh | sh` installs it\n\
             nothing was written\n"
        )
    );
    let envelope: Value =
        serde_json::from_str(&registry.ok(dir.path(), &["update", "--json"])).unwrap();
    let skipped: Vec<(&str, &str)> = envelope["data"]["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["id"].as_str().unwrap(), row["reason"].as_str().unwrap()))
        .collect();
    assert_eq!(
        skipped,
        [
            ("battery-9v", "missing"),
            ("led-5mm", "edited"),
            ("resistor-axial", "not_folder"),
            ("tactile-switch-6mm", "needs_newer_orbe"),
        ]
    );
    assert_eq!(envelope["data"]["skipped"][3]["newest"], json!(switch_new));

    // The command a file in the way names shows the change and writes nothing.
    let stdout = registry.ok(dir.path(), &["update", "--diff", "resistor-axial"]);
    assert!(
        stdout.starts_with(&format!(
            "parts/resistor-axial: {resistor_old} a file, not a folder, to {resistor_new}\nnew parts/resistor-axial/"
        )),
        "{stdout}"
    );
    assert!(resistor.is_file());
}

/// `orbe part copy` copies files only. A link in the copy, at any depth, is refused before
/// anything past it is read, and nothing is written.
#[cfg(unix)]
#[test]
fn part_copy_refuses_a_link_inside_the_copy() {
    use std::os::unix::fs::symlink;
    let registry = Registry::built();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("p");
    fs::create_dir(&project).unwrap();
    registry.ok(&project, &["add", "led-5mm", "nano-board"]);
    let outside = dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("part.jsonc"), "TOP SECRET\n").unwrap();

    // The part file itself a link.
    let part = project.join("parts/led-5mm/part.jsonc");
    fs::remove_file(&part).unwrap();
    symlink(outside.join("part.jsonc"), &part).unwrap();
    let (code, stdout, stderr) = registry.run(&project, &["part", "copy", "led-5mm", "mine"]);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert_eq!(
        stderr,
        "error[symlink]: parts/led-5mm/part.jsonc is a link, and `orbe part copy` copies only files. nothing was written\n  hint: put a copy of what it leads to in its place, then run `orbe part copy led-5mm mine` again\n"
    );
    assert!(!stdout.contains("SECRET"), "{stdout}");
    assert!(!project.join("mine").exists());

    // A board's part inside it a link.
    let inner = project.join("parts/nano-board/parts/led-0603");
    fs::remove_dir_all(&inner).unwrap();
    symlink(&outside, &inner).unwrap();
    let (code, stdout, stderr) = registry.run(&project, &["part", "copy", "nano-board", "my-nano"]);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stderr.starts_with(
            "error[symlink]: parts/nano-board/parts/led-0603 is a link, and `orbe part copy` copies only files. nothing was written\n"
        ),
        "{stderr}"
    );
    assert!(!project.join("my-nano").exists());
    let left: Vec<_> = fs::read_dir(&project)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with('.'))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// The release runs `scripts/check-stored-blocks.py` on the catalog it serves. A Block the first
/// of those orbes installs, and one stored since, is each installed at its own version, not the
/// newest, and one this orbe no longer reads fails the step.
#[test]
fn a_release_checks_each_block_installed_since_1_0_0() {
    let copy = tempfile::tempdir().unwrap();
    let reg = copy.path().join("r");
    link_tree(registry_env::dir(), &reg);
    let check = |since: &str| {
        let output = Command::new("python3")
            .arg("../../scripts/check-stored-blocks.py")
            .args(["--since", since, env!("CARGO_BIN_EXE_orbe")])
            .arg(&reg)
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap() + &String::from_utf8(output.stderr).unwrap(),
        )
    };
    let block = "nano-button-led";
    let mut index = read_json(&reg.join("index.json"));
    let rows = index["items"].as_array_mut().unwrap();
    rows.retain(|row| row["type"] != "block" || row["name"] == block);
    for row in rows {
        row["orbe"] = json!("0.1.0");
    }
    let index = serde_json::to_vec(&index).unwrap();
    write_fresh(&reg.join("index.json"), &index);

    let old = highest_version(&reg, block);
    let broken = next_patch(&old);
    let edit = ("scene.jsonc", "\"format\": ", "\"color\": 1, \"format\": ");
    publish_edited(&reg, block, (&old, &broken), Some("0.3.0"), edit);
    let version = env!("CARGO_PKG_VERSION");
    let (code, said) = check("0.2.0");
    assert_eq!(code, 1, "{said}");
    assert!(
        said.starts_with(&format!("{block}@{old} checks\n")),
        "{said}"
    );
    assert!(
        said.contains(&format!(
            "{block}@{broken} does not check\norbe add {block}\n"
        )),
        "{said}"
    );
    assert!(said.contains("a scene has no key `color`"), "{said}");
    assert!(
        said.ends_with(&format!(
            "1 of 2 Blocks installed since 0.2.0 check with orbe {version}\n"
        )),
        "{said}"
    );
}

/// Gives `id`@`version` a notice in this registry's index.
fn set_notice(registry: &Registry, id: &str, version: &str, text: &str) {
    let index = registry._copy.as_ref().unwrap().path().join("r/index.json");
    let mut rows = read_json(&index);
    for row in rows["items"].as_array_mut().unwrap() {
        if row["name"] == id && row["version"] == version {
            row["notice"] = json!(text);
        }
    }
    write_fresh(&index, &serde_json::to_vec(&rows).unwrap());
}

/// A copy `orbe.jsonc` does not list, such as one an older orbe wrote, is recorded as it stands
/// when its files are a published version's. `orbe update` then replaces it like any other.
#[test]
fn add_takes_on_a_copy_that_matches_a_published_version() {
    let (registry, old, new) = Registry::with_newer_led();
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", &format!("led-5mm@{old}")]);
    let listed = recorded(dir.path(), "led-5mm");
    fs::remove_file(dir.path().join("orbe.jsonc")).unwrap();

    let stdout = registry.ok(dir.path(), &["add", "led-5mm", "--diff"]);
    assert!(!dir.path().join("orbe.jsonc").exists(), "{stdout}");
    let stdout = registry.ok(dir.path(), &["add", "led-5mm"]);
    assert!(stdout.contains("wrote orbe.jsonc"), "{stdout}");
    assert_eq!(recorded(dir.path(), "led-5mm"), listed);
    let stdout = registry.ok(dir.path(), &["update"]);
    assert_eq!(
        stdout,
        format!("replaced parts/led-5mm {old} with {new}\nwrote orbe.jsonc\n")
    );
}

/// A copy that is no published version stays as it is, and the two ways on are named. Neither
/// `orbe add` nor `orbe update` sends the maker to the other.
#[test]
fn add_leaves_a_changed_copy_and_names_both_ways_on() {
    let registry = Registry::built();
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", "led-5mm"]);
    fs::remove_file(dir.path().join("orbe.jsonc")).unwrap();
    let part = dir.path().join("parts/led-5mm/part.jsonc");
    let mine = fs::read_to_string(&part).unwrap() + "// mine\n";
    fs::write(&part, &mine).unwrap();
    let (code, _, stderr) = registry.run(dir.path(), &["add", "led-5mm"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("its files are no version this registry has. nothing was written"),
        "{stderr}"
    );
    assert!(
        stderr.ends_with("hint: keep it as a part of your own with `orbe part copy led-5mm <new-name>`, or replace it with the newest version with `orbe update --force led-5mm`\n"),
        "{stderr}"
    );
    assert_eq!(fs::read_to_string(&part).unwrap(), mine);
    registry.ok(dir.path(), &["update", "--force", "led-5mm"]);
    let stdout = registry.ok(dir.path(), &["outdated"]);
    assert_eq!(
        stdout,
        "every part orbe.jsonc lists is the newest, as published\n"
    );
}

/// A published copy `orbe.jsonc` does not list, asked for at another version, is named as the
/// version it is. The hint says how to record it and how to have the other, and forces nothing.
#[test]
fn add_at_another_version_names_the_published_copy_it_finds() {
    let (registry, old, new) = Registry::with_newer_led();
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", &format!("led-5mm@{old}")]);
    fs::remove_file(dir.path().join("orbe.jsonc")).unwrap();
    let pinned = format!("led-5mm@{new}");
    let (code, _, stderr) = registry.run(dir.path(), &["add", &pinned]);
    assert_eq!(code, 1, "{stderr}");
    assert_eq!(
        stderr,
        format!(
            "error[part_exists]: parts/led-5mm is led-5mm {old} as published, not {new}, and orbe.jsonc does not list it. nothing was written\n  hint: `orbe add led-5mm` records it as it is. to have the version asked for, remove parts/led-5mm and run `orbe add {pinned}`\n"
        )
    );
    // Both ways on work as they are written.
    registry.ok(dir.path(), &["add", "led-5mm"]);
    assert_eq!(recorded(dir.path(), "led-5mm")["version"], old.as_str());
    fs::remove_dir_all(dir.path().join("parts/led-5mm")).unwrap();
    registry.ok(dir.path(), &["add", &pinned]);
    assert_eq!(recorded(dir.path(), "led-5mm")["version"], new.as_str());
}

/// The notices of a command's `--json`, one `<id> <version> <inside>` each.
fn json_notices(registry: &Registry, dir: &Path, args: &[&str]) -> Vec<String> {
    let mut args = args.to_vec();
    args.push("--json");
    let out: Value = serde_json::from_str(&registry.ok(dir, &args)).unwrap();
    let notices = out["data"]["notices"].as_array();
    notices
        .unwrap_or_else(|| panic!("{args:?}: {out}"))
        .iter()
        .map(|on| {
            let field = |key: &str| on[key].as_str().unwrap_or("-");
            assert!(!field("notice").is_empty(), "{on}");
            format!("{} {} {}", field("id"), field("version"), field("inside"))
        })
        .collect()
}

/// A notice on the version a project has prints wherever its parts are listed, and `--json`
/// gives the same ones.
#[test]
fn a_notice_on_a_version_prints_in_add_outdated_update_and_part() {
    let (registry, old, new) = Registry::with_newer_led();
    let text = "Its forward voltage was 0.2 V too low.";
    set_notice(&registry, "led-5mm", &old, text);
    let line = format!("notice on led-5mm {old}: {text}\n");
    let pinned = format!("led-5mm@{old}");
    let (said, coded) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for args in [
        &["add", &pinned, "--diff"][..],
        &["add", &pinned],
        &["add", &pinned],
        &["outdated"],
        &["part", "led-5mm"],
        &["update", "--diff"],
        &["update"],
    ] {
        let stdout = registry.ok(said.path(), args);
        assert_eq!(stdout.matches(&line).count(), 1, "{args:?}: {stdout}");
        assert_eq!(
            json_notices(&registry, coded.path(), args),
            [format!("led-5mm {old} -")],
            "{args:?}"
        );
    }
    for args in [&["outdated"][..], &["part", "led-5mm"], &["update"]] {
        let stdout = registry.ok(said.path(), args);
        assert!(!stdout.contains("notice"), "{args:?}: {stdout}");
        assert_eq!(json_notices(&registry, coded.path(), args), [""; 0]);
    }
    // The version an update writes can have one too.
    set_notice(&registry, "led-5mm", &new, text);
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", &pinned]);
    assert_eq!(
        json_notices(&registry, dir.path(), &["update"]),
        [format!("led-5mm {old} -"), format!("led-5mm {new} -")]
    );
}

/// The card of a copy asks the registry only for notices, so it gives up early. A command that
/// cannot do without the registry keeps the whole minute.
#[test]
fn only_the_card_of_a_copy_gives_up_on_the_registry_early() {
    let registry = Registry::built();
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", "led-5mm"]);
    // A `curl` that writes down what it was asked, and reaches nothing.
    let bin = tempfile::tempdir().unwrap();
    let (curl, asked) = (bin.path().join("curl"), bin.path().join("asked"));
    let script = format!("#!/bin/sh\necho \"$*\" >> '{}'\nexit 28\n", asked.display());
    fs::write(&curl, script).unwrap();
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    let inherited = std::env::var("PATH").unwrap();
    let path = format!("{}:{inherited}", bin.path().display());
    for (args, seconds) in [(["part", "led-5mm"], 5), (["search", "led"], 60)] {
        let _ = fs::remove_file(&asked);
        Command::new(env!("CARGO_BIN_EXE_orbe"))
            .args(args)
            .current_dir(dir.path())
            .env("ORBE_REGISTRY", "https://registry.invalid/{name}.json")
            .env("XDG_CACHE_HOME", registry.cache.path())
            .env("PATH", &path)
            .output()
            .unwrap();
        let said = fs::read_to_string(&asked).unwrap();
        assert!(
            said.contains(&format!("--max-time {seconds} ")),
            "{args:?}: {said}"
        );
    }
}

/// The notice comes after a diff of more than a command prints, and still prints.
#[test]
fn a_notice_after_a_long_diff_still_prints() {
    let (registry, old, new) = Registry::with_newer_led();
    set_notice(&registry, "led-5mm", &new, "It was too dim.");
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", &format!("led-5mm@{old}")]);
    let card = dir.path().join("parts/led-5mm/part.jsonc");
    let changed = fs::read_to_string(&card).unwrap() + &"// my own note\n".repeat(1_000);
    fs::write(card, changed).unwrap();
    let stdout = registry.ok(dir.path(), &["update", "led-5mm", "--diff"]);
    assert!(stdout.contains(" characters, are in "), "{stdout}");
    let notice = format!("in them:\nnotice on led-5mm {new}: It was too dim.\n");
    assert!(stdout.contains(&notice), "{stdout}");
}

/// A copy `orbe.jsonc` does not list has the notice of the version it is, in `orbe part` and
/// when `orbe add` takes it on.
#[test]
fn a_notice_reaches_a_copy_the_project_file_does_not_list() {
    let (registry, old, _) = Registry::with_newer_led();
    set_notice(&registry, "led-5mm", &old, "It was wrong.");
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", &format!("led-5mm@{old}")]);
    fs::remove_file(dir.path().join("orbe.jsonc")).unwrap();
    let line = format!("notice on led-5mm {old}: It was wrong.\n");
    for args in [
        &["part", "led-5mm"][..],
        &["add", "led-5mm", "--diff"],
        &["add", "led-5mm"],
    ] {
        let want = [format!("led-5mm {old} -")];
        if args != ["add", "led-5mm"] {
            assert_eq!(json_notices(&registry, dir.path(), args), want);
        }
        let stdout = registry.ok(dir.path(), args);
        assert_eq!(stdout.matches(&line).count(), 1, "{args:?}: {stdout}");
    }
}

/// A Block's own notice, those of the parts it installs and those of the parts inside them all
/// show, each naming what holds it.
#[test]
fn a_notice_reaches_a_block_its_parts_and_the_parts_inside_them() {
    let registry = Registry::changed(&[], None, &[]);
    let version = |id: &str| highest_version(registry_env::dir(), id);
    let ids = ["nano-button-led", "led-5mm", "led-0603"];
    let [block, led, inner] = ids.map(version);
    for (id, version) in ids.iter().zip([&block, &led, &inner]) {
        set_notice(&registry, id, version, &format!("{id} was wrong."));
    }
    let on_block = format!("notice on nano-button-led {block}: nano-button-led was wrong.\n");
    let on_led = format!("notice on led-5mm {led}: led-5mm was wrong.\n");
    let on_inner = format!("notice on led-0603 {inner}, inside nano-board: led-0603 was wrong.\n");
    let project = tempfile::tempdir().unwrap();
    for args in [
        &["add", "nano-button-led", "--diff"][..],
        &["add", "nano-button-led"],
    ] {
        let stdout = registry.ok(project.path(), args);
        for line in [&on_block, &on_led, &on_inner] {
            assert_eq!(stdout.matches(line).count(), 1, "{args:?}: {stdout}");
        }
    }
    // The project's own copy holds the inner parts, so each command on it finds them.
    for args in [&["outdated"][..], &["part", "nano-board"], &["update"]] {
        let stdout = registry.ok(project.path(), args);
        assert_eq!(stdout.matches(&on_inner).count(), 1, "{args:?}: {stdout}");
    }
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(
        json_notices(&registry, empty.path(), &["part", "nano-button-led"]),
        [
            format!("nano-button-led {block} -"),
            format!("led-0603 {inner} nano-button-led"),
            format!("led-5mm {led} nano-button-led"),
        ]
    );
    let on_inner = [format!("led-0603 {inner} nano-board")];
    for args in [&["part", "nano-board"][..], &["add", "nano-board"]] {
        assert_eq!(json_notices(&registry, empty.path(), args), on_inner);
    }
}

#[test]
fn part_files_prints_a_blocks_files_and_writes_nothing() {
    let registry = Registry::built();
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let stdout = registry.ok(dir, &["part", "nano-button-led", "--files"]);
    let block = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blocks/nano-button-led");
    for file in ["scene.jsonc", "firmware/button/button.ino", "README.md"] {
        let whole = fs::read_to_string(block.join(file)).unwrap();
        let shown = format!("=== {file} ===\n{}\n", whole.trim_end());
        assert!(stdout.contains(&shown), "{file}: {stdout}");
    }
    assert!(stdout.contains("button.ino.hex"), "{stdout}");
    assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
    let (code, _, stderr) = registry.run(dir, &["part", "led-5mm", "--files"]);
    assert_eq!(code, 2);
    assert!(
        stderr.contains("`led-5mm` is a part, and `--files`"),
        "{stderr}"
    );
}

/// A notice on a part inside both the copy a project has and the version that replaces it still
/// holds after the update, so it prints once.
#[test]
fn update_prints_a_notice_the_old_and_the_new_copy_share_once() {
    let registry = Registry::changed(&["nano-board"], None, &[]);
    let old = highest_version(registry_env::dir(), "nano-board");
    let inner = highest_version(registry_env::dir(), "led-0603");
    set_notice(&registry, "led-0603", &inner, "It was wrong.");
    let line = format!("notice on led-0603 {inner}, inside nano-board: It was wrong.\n");
    let on_inner = [format!("led-0603 {inner} nano-board")];
    let (said, coded) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for dir in [&said, &coded] {
        registry.ok(dir.path(), &["add", &format!("nano-board@{old}")]);
    }
    for args in [&["update", "--diff"][..], &["update"]] {
        let stdout = registry.ok(said.path(), args);
        assert_eq!(stdout.matches(&line).count(), 1, "{args:?}: {stdout}");
        assert_eq!(json_notices(&registry, coded.path(), args), on_inner);
    }
    let new = next_patch(&old);
    assert_eq!(recorded(said.path(), "nano-board")["version"], new.as_str());
}

/// `orbe.jsonc` asks for the newest orbe any of its parts needs.
#[test]
fn the_project_file_asks_for_the_orbe_its_parts_need() {
    let registry = Registry::changed(&["led-5mm"], Some("0.2.0"), &[]);
    let dir = tempfile::tempdir().unwrap();
    registry.ok(dir.path(), &["add", "led-5mm"]);
    let text = fs::read_to_string(dir.path().join("orbe.jsonc")).unwrap();
    assert!(text.contains("\"orbe\": \"0.2.0\""), "{text}");
}
