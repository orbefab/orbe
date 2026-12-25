//! The skills `orbe skills` prints, held to this binary. The core skill's worked example runs
//! from an empty folder and prints what the skill shows, each topic's examples run too, and
//! each skill stays within its budget.

#![cfg(target_os = "linux")]

#[path = "../../../packages/scene/tests/common/mod.rs"]
mod common;
#[allow(dead_code)]
#[path = "session/harness.rs"]
mod harness;
#[path = "registry_env.rs"]
mod registry_env;
#[path = "shown/mod.rs"]
mod shown;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use harness::Runtime;
use orbe_scene::Files;
use shown::*;

#[test]
fn the_core_examples_run_from_an_empty_folder_as_shown() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    fs::create_dir_all(dir.join("build")).unwrap();
    fs::copy(common::firmware(), dir.join("build/button.ino.hex")).unwrap();
    let sessions = run_blocks(&skill("core"), dir);
    assert!(
        sessions[0].matches("$ orbe ").count() >= 10,
        "the worked example"
    );
    assert!(sessions[0].contains("\n$ orbe test\n"));
}

/// Each topic's console examples run as shown, from the core skill's worked example.
#[test]
fn the_topic_examples_run_as_shown() {
    let runtime = Runtime::new();
    let names: Vec<String> = runtime
        .orbe(Path::new("."), &["skills", "list"])
        .ok()
        .stdout
        .lines()
        .map(|line| line.split(' ').next().unwrap().to_string())
        .filter(|name| name != "core")
        .collect();
    assert!(names.len() > 3, "{names:?}");
    for name in &names {
        let project = worked_example();
        let sessions = run_blocks(&skill(name), project.path());
        if matches!(name.as_str(), "scenes" | "parts") {
            assert!(!sessions.is_empty(), "{name} shows no console example");
        }
    }
}

/// A ceiling that catches a runaway skill, such as a pasted catalog. Review keeps each skill
/// short. Core is read before every build, so its ceiling is lower.
#[test]
fn each_skill_stays_within_its_budget() {
    let runtime = Runtime::new();
    let list = runtime.orbe(Path::new("."), &["skills", "list"]).ok();
    for name in list.stdout.lines().map(|l| l.split(' ').next().unwrap()) {
        let size = skill(name).len();
        let limit = if name == "core" { 8 * 1024 } else { 12 * 1024 };
        assert!(
            size <= limit,
            "`orbe skills get {name}` prints {size} bytes, over {limit}"
        );
    }
}

#[test]
fn the_arduino_sketch_is_the_one_the_prebuilt_firmware_was_built_from() {
    let text = skill("arduino");
    let (_, sketch) = blocks(&text)
        .into_iter()
        .find(|(info, _)| info == "cpp button/button.ino")
        .expect("the arduino skill shows the sketch");
    let built_from = common::repo().join("blocks/nano-button-led/firmware/button/button.ino");
    assert_eq!(sketch, fs::read_to_string(built_from).unwrap());
}

#[test]
fn the_nano_block_leaves_no_board_pin_open() {
    let scene = common::repo().join("blocks/nano-button-led/scene.jsonc");
    let netlist = orbe_scene::read(&Files::disk(), &scene).expect("the Nano Block checks");
    let left_out: BTreeSet<&str> = netlist.refs.parts["nano"]
        .pins
        .iter()
        .filter(|(_, net)| net.is_none())
        .map(|(pin, _)| pin.as_str())
        .collect();
    assert_eq!(left_out, BTreeSet::new());
}

#[test]
fn the_uno_block_leaves_only_vin_open() {
    let scene = common::repo().join("blocks/uno-button-led/scene.jsonc");
    let netlist = orbe_scene::read(&Files::disk(), &scene).expect("the Uno Block checks");
    let left_out: BTreeSet<&str> = netlist.refs.parts["uno"]
        .pins
        .iter()
        .filter(|(_, net)| net.is_none())
        .map(|(pin, _)| pin.as_str())
        .collect();
    assert_eq!(left_out, BTreeSet::from(["VIN"]));
}

/// INPUT_PULLUP on the Uno's D13 pulls the pin to about 1.45 V through the L LED, so it reads low.
#[test]
fn the_uno_d13_with_its_pull_up_reads_low() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    add_parts(dir, &["uno-board", "usb-cable-b"]);
    fs::copy(
        common::repo().join("packages/engine/tests/firmware/pullup.hex"),
        dir.join("pullup.hex"),
    )
    .unwrap();
    write_file(
        dir,
        "scene.jsonc",
        r#"{ "format": 4, "parts": { "uno": { "type": "uno-board", "firmware": "pullup.hex" }, "usb": { "type": "usb-cable-b" } }, "layout": { "uno": { "at": [0, 0, 0] }, "usb": { "mate": "uno.usb" } } }"#,
    );
    write_file(
        dir,
        "tests/pullup.test",
        "open\nstep 76ms\nexpect @uno.D13 low\nexpect @uno.D13 > 1.4V\nexpect @uno.D13 < 1.5V\n",
    );
    let run = Runtime::new().orbe(dir, &["test"]).ok();
    assert!(
        run.stdout.contains("1 passed, 0 failed\n"),
        "{}",
        run.stdout
    );
}

/// The skills a user installs: the one `npx skills add` offers, and the plugin's.
const STUBS: [&str; 2] = ["skills/orbe/SKILL.md", "plugin/skills/orbe/SKILL.md"];

#[test]
fn the_stubs_follow_the_agent_skills_format_and_their_commands_work() {
    let runtime = Runtime::new();
    for name in STUBS {
        let path = common::repo().join(name);
        let stub = fs::read_to_string(&path).unwrap();
        let front = stub
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .unwrap_or_else(|| panic!("{name} opens with no frontmatter"))
            .0;
        let field = |key: &str| {
            front
                .lines()
                .find_map(|l| l.strip_prefix(&format!("{key}: ")))
                .unwrap_or_else(|| panic!("{name}: no `{key}`"))
        };
        let folder = path.parent().unwrap().file_name().unwrap();
        assert_eq!(field("name"), folder.to_str().unwrap());
        assert!((1..=1024).contains(&field("description").len()));

        let commands: Vec<&str> = stub
            .split('`')
            .skip(1)
            .step_by(2)
            .filter(|span| span.starts_with("orbe "))
            .collect();
        assert!(commands.contains(&"orbe skills get core"), "{name}");
        for command in commands {
            let words: Vec<&str> = command.split(' ').skip(1).collect();
            let run = runtime.orbe(Path::new("."), &words).ok();
            assert!(!run.stdout.is_empty(), "`{command}` printed nothing");
        }
    }
}

/// The plugin's skill leaves the install command and every web address to the plugin's README.
#[test]
fn the_plugin_skill_holds_no_web_address_and_no_install_command() {
    let text = fs::read_to_string(common::repo().join(STUBS[1])).unwrap();
    for word in ["://", "www.", ".com", "curl", "npx", "install.sh"] {
        assert!(!text.contains(word), "the plugin's skill holds `{word}`");
    }
    let code: BTreeSet<&str> = text.split('`').skip(1).step_by(2).collect();
    assert_eq!(code, BTreeSet::from(["orbe", "orbe skills get core"]));
}

#[test]
fn the_plugin_has_orbes_version_and_both_indexes_point_at_it() {
    let read = |path: &str| -> serde_json::Value {
        let text = fs::read_to_string(common::repo().join(path)).unwrap();
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
    };
    for path in ["plugin/plugin.json", "plugin/.claude-plugin/plugin.json"] {
        assert_eq!(read(path)["version"], env!("CARGO_PKG_VERSION"), "{path}");
    }
    let claude = read(".claude-plugin/marketplace.json");
    assert_eq!(claude["plugins"][0]["source"], "./plugin");
    let codex = read(".agents/plugins/marketplace.json");
    assert_eq!(codex["plugins"][0]["source"]["path"], "./plugin");
}

/// Each contributor skill in `.agents/skills/<name>` names its folder, says when to load it
/// in one plain YAML line and carries the string flag that hides it from `npx skills add`,
/// and `.claude/skills/<name>` links to it. The stubs are the only other
/// `SKILL.md` files, so a user installs only `orbe`.
#[test]
fn contributor_skills_are_hidden_and_linked() {
    let repo = common::repo();
    let names = |dir: &str| -> BTreeSet<String> {
        fs::read_dir(repo.join(dir))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    };
    let skills = names(".agents/skills");
    assert!(skills.contains("write-skill"), "{skills:?}");
    for name in &skills {
        let text = fs::read_to_string(repo.join(format!(".agents/skills/{name}/SKILL.md")))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let front = text
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .unwrap_or_else(|| panic!("{name} opens with no frontmatter"))
            .0;
        let lines: Vec<&str> = front.lines().collect();
        let field = |key: &str| {
            lines
                .iter()
                .find_map(|l| l.strip_prefix(&format!("{key}: ")))
                .unwrap_or_else(|| panic!("{name}: no `{key}`"))
        };
        assert_eq!(field("name"), name);
        assert!(
            name.len() <= 64
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "{name}: a name is lowercase letters, digits and hyphens, at most 64"
        );
        let description = field("description");
        assert!(
            (1..=1024).contains(&description.len())
                && !description.starts_with(['|', '>', '"', '\''])
                && !description.contains(['<', '>'])
                && !description.contains(": ")
                && !description.contains(" #"),
            "{name}: a description is one plain YAML line of at most 1024 characters, no < or >"
        );
        let metadata = lines.iter().skip_while(|l| **l != "metadata:").skip(1);
        assert!(
            metadata
                .take_while(|l| l.starts_with("  "))
                .any(|l| *l == "  internal: \"true\""),
            "{name}: metadata.internal"
        );
        let link = repo.join(format!(".claude/skills/{name}"));
        assert_eq!(
            fs::read_link(&link).ok(),
            Some(format!("../../.agents/skills/{name}").into()),
            "{name}: .claude/skills link"
        );
    }
    assert_eq!(names(".claude/skills"), skills, ".claude/skills");

    let listed = std::process::Command::new("git")
        .args(["ls-files", "-z", "--", "SKILL.md", "*/SKILL.md"])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(listed.status.success());
    let stray: Vec<&str> = std::str::from_utf8(&listed.stdout)
        .unwrap()
        .split('\0')
        .filter(|path| !path.is_empty() && !STUBS.contains(path))
        .filter(|path| !path.starts_with(".agents/skills/"))
        .collect();
    assert!(stray.is_empty(), "a user could install {stray:?}");
}

#[test]
fn skills_list_and_get_print_text_and_json_and_name_the_skills_on_a_typo() {
    let runtime = Runtime::new();
    let here = Path::new(".");
    let list = runtime.orbe(here, &["skills", "list"]).ok();
    let names: Vec<&str> = list
        .stdout
        .lines()
        .map(|l| l.split(' ').next().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "core",
            "arduino",
            "esp32",
            "wifi",
            "scenes",
            "parts",
            "testing",
            "instructions"
        ]
    );

    let json = runtime
        .orbe(here, &["skills", "list", "--json"])
        .ok()
        .json();
    assert_eq!(json["data"]["skills"][1]["name"], "arduino");

    let text = runtime.orbe(here, &["skills", "get", "core"]).ok().stdout;
    let json = runtime
        .orbe(here, &["skills", "get", "core", "--json"])
        .ok()
        .json();
    assert_eq!(json["ok"], true);
    assert_eq!(json["data"]["text"], text);
    let first = text.lines().next().unwrap();
    assert_eq!(
        first,
        format!(
            "<!-- orbe {}, skill core -->",
            json["data"]["version"].as_str().unwrap()
        )
    );
    assert!(first.contains(env!("CARGO_PKG_VERSION")), "{first}");

    let typo = runtime.orbe(here, &["skills", "get", "cor"]);
    assert_eq!(typo.code, 2);
    assert_eq!(
        typo.stderr,
        "error[usage]: no skill named `cor`\n  hint: the skills are core, arduino, esp32, wifi, scenes, parts, testing, instructions\n"
    );
    let old = runtime.orbe(here, &["skills", "get", "breadboards"]);
    assert_eq!(old.code, 2);
    assert!(
        old.stderr
            .starts_with("error[usage]: no skill named `breadboards`\n"),
        "{}",
        old.stderr
    );
    let typo = runtime
        .orbe(here, &["skills", "get", "cor", "--json"])
        .json();
    assert_eq!(typo["error"]["code"], "usage");
}

/// Each part or Block the board skills send the agent to, by `orbe part <id>`, `orbe add <id>`
/// or a backticked id, is in the catalog, so a renamed part cannot leave a skill pointing at
/// nothing.
#[test]
fn the_board_skills_name_parts_and_blocks_that_exist() {
    let repo = common::repo();
    for name in ["arduino", "esp32", "wifi"] {
        let text = skill(name);
        let mut named = BTreeSet::new();
        for span in text.split('`').skip(1).step_by(2) {
            let words: Vec<&str> = span.split_whitespace().collect();
            match words.as_slice() {
                ["orbe", "part" | "add", id, ..] if !id.starts_with('<') => {
                    named.insert(id.to_string());
                }
                [id] if repo.join("parts").join(id).is_dir() => {
                    named.insert(id.to_string());
                }
                _ => {}
            }
        }
        assert!(!named.is_empty(), "{name} names no part or Block");
        for id in named {
            assert!(
                repo.join("parts").join(&id).is_dir() || repo.join("blocks").join(&id).is_dir(),
                "`orbe skills get {name}` names `{id}`, which is neither a part nor a Block"
            );
        }
    }
}

/// The test CA the wifi skill prints is the one the HTTPS Block's sketch trusts.
#[test]
fn the_wifi_skill_prints_the_test_ca_a_block_uses() {
    let text = skill("wifi");
    let (_, shown) = blocks(&text)
        .into_iter()
        .find(|(info, body)| info == "cpp" && body.contains("ORBE_TEST_CA"))
        .expect("the wifi skill prints the test CA");
    let sketch = fs::read_to_string(
        common::repo().join("blocks/devkitc-wifi-bmp280-poster/firmware/poster/poster.ino"),
    )
    .unwrap();
    assert!(sketch.contains(shown.trim_end()), "{shown}");
}
