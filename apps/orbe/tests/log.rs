//! `orbe log`, by the real binary: what it keeps, what it hides, and that it stays out of a
//! command's way.

#![cfg(target_os = "linux")]

#[allow(dead_code)]
#[path = "session/harness.rs"]
mod harness;
mod live;
#[path = "registry_env.rs"]
mod registry_env;

use std::collections::BTreeSet;
use std::fs::{self, File, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;
use tempfile::TempDir;

use harness::{Run, Runtime, kill, wait_until};
use live::{edit_scene, project};

/// A home folder with no log in it, and the sessions its commands start.
struct Home {
    runtime: Runtime,
    dir: TempDir,
}

impl Home {
    fn new() -> Home {
        Home {
            runtime: Runtime::new(),
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn command(&self, cwd: &Path, args: &[&str]) -> Command {
        let mut command = self.runtime.command(cwd, args);
        command
            .env("HOME", self.dir.path())
            .env("XDG_CONFIG_HOME", self.dir.path().join("config"))
            .env_remove("ORBE_LOG");
        command
    }

    fn orbe(&self, cwd: &Path, args: &[&str]) -> Run {
        Run::new(self.command(cwd, args).output().unwrap())
    }

    /// `orbe` with `ORBE_LOG` set to `value`.
    fn with(&self, value: &str, cwd: &Path, args: &[&str]) -> Run {
        let mut command = self.command(cwd, args);
        Run::new(command.env("ORBE_LOG", value).output().unwrap())
    }

    /// The first-target project with its log on.
    fn logged(&self) -> TempDir {
        let dir = project("open\nstep 1ms\nexpect no diagnostics\n");
        self.orbe(dir.path(), &["log", "on"]).ok();
        dir
    }

    /// The timeline's entries.
    fn entries(&self, cwd: &Path) -> Vec<Value> {
        let log = self.orbe(cwd, &["log", "--json"]).ok().json();
        log["data"]["entries"].as_array().unwrap().clone()
    }

    /// The last entry, whole.
    fn last(&self, cwd: &Path) -> Value {
        let number = self.entries(cwd).last().unwrap()["number"].to_string();
        self.orbe(cwd, &["log", &number, "--json"]).ok().json()["data"].clone()
    }
}

/// The text of one stream of an entry's answer.
fn stream(entry: &Value, name: &str) -> String {
    let answer = entry["answer"].as_array().unwrap();
    answer
        .iter()
        .filter_map(|said| said[name].as_str())
        .collect()
}

fn log_dir(dir: &Path) -> PathBuf {
    dir.join(".orbe/log")
}

/// Every file below `dir`.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        match path.is_dir() {
            true => found.extend(files(&path)),
            false => found.push(path),
        }
    }
    found
}

#[test]
fn the_log_is_off_until_a_person_turns_it_on() {
    let home = Home::new();
    let dir = project("open\n");
    let at = dir.path();
    for value in ["", "0"] {
        home.with(value, at, &["check"]).ok();
    }
    assert!(!at.join(".orbe").exists());
    assert_eq!(files(home.dir.path()), Vec::<PathBuf>::new());
    let off = home.orbe(at, &["log"]).ok().stdout;
    assert!(off.starts_with("log off, "), "{off}");

    let on = home.orbe(at, &["log", "on"]).ok().stdout;
    assert!(
        on.contains(at.canonicalize().unwrap().to_str().unwrap()),
        "{on}"
    );
    assert_eq!(
        fs::read_to_string(at.join(".orbe/.gitignore")).unwrap(),
        "*\n"
    );
    home.orbe(at, &["check"]).ok();
    assert_eq!(home.entries(at).len(), 1);

    home.orbe(at, &["log", "off"]).ok();
    home.orbe(at, &["check"]).ok();
    assert_eq!(
        home.entries(at).len(),
        1,
        "off keeps what is there and adds nothing"
    );

    home.with("1", at, &["check"]).ok();
    assert_eq!(home.entries(at).len(), 2);
    let off = home.with("1", at, &["log", "off"]);
    assert_eq!(off.code, 1);
    assert!(off.stderr.contains("the log is still on"), "{}", off.stderr);
}

/// A checkout writes files others may read, so a switch in someone's commit is not on.
#[test]
fn a_switch_from_a_checkout_is_off() {
    let home = Home::new();
    let dir = home.logged();
    fs::set_permissions(
        log_dir(dir.path()).join("on"),
        Permissions::from_mode(0o644),
    )
    .unwrap();
    home.orbe(dir.path(), &["check"]).ok();
    assert_eq!(home.entries(dir.path()).len(), 0);
}

#[test]
fn each_answer_is_kept_whole_with_its_exit_code() {
    let home = Home::new();
    let dir = home.logged();
    let at = dir.path();
    for args in [
        &["check"][..],
        &["check", "--json"],
        &["check", "missing.jsonc"],
        &["check", "--no-such-flag"],
        &["frobnicate"],
        &["test"],
        &["test", "--json"],
        &["step", "1ms"],
        &["--version"],
    ] {
        let run = home.orbe(at, args);
        let entry = home.last(at);
        assert_eq!(stream(&entry, "stdout"), run.stdout, "{args:?}");
        assert_eq!(stream(&entry, "stderr"), run.stderr, "{args:?}");
        assert_eq!(entry["exit"], run.code, "{args:?}");
        assert_eq!(entry["words"], serde_json::json!(args));
        assert!(entry["ms"].is_u64());
    }
}

/// A text too long to print goes to a temporary file, and the log keeps all of it.
#[test]
fn a_long_answer_is_kept_whole() {
    let home = Home::new();
    let dir = home.logged();
    let mut parts = String::new();
    for n in 0..400 {
        parts.push_str(&format!(
            "\"x{n}\": {{ \"type\": \"led-5mm\", \"nope\": 1 }}, "
        ));
    }
    edit_scene(&dir, "\"parts\": {", &format!("\"parts\": {{ {parts}"));
    let run = home.orbe(dir.path(), &["check"]);
    let (_, spilled) = run
        .stdout
        .trim_end()
        .rsplit_once(" are in ")
        .expect("a cut text");
    let whole = fs::read_to_string(spilled).unwrap();
    fs::remove_file(spilled).unwrap();
    assert!(whole.len() > run.stdout.len());
    assert_eq!(stream(&home.last(dir.path()), "stdout"), whole);
}

#[test]
fn a_reader_that_goes_away_leaves_the_whole_answer() {
    let home = Home::new();
    let dir = home.logged();
    let at = dir.path();
    for n in 0..5 {
        fs::write(
            at.join(format!("tests/b{n}.test")),
            "open\nstep 1ms\nexpect no diagnostics\n",
        )
        .unwrap();
    }
    for args in [&["test"][..], &["nets"]] {
        let whole = home.orbe(at, args).ok().stdout;
        assert!(whole.lines().count() > 3);
        let mut command = home.command(at, args);
        let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
        drop(child.stdout.take());
        assert_eq!(child.wait().unwrap().code(), Some(0), "as without a log");
        let kept = stream(&home.last(at), "stdout");
        let names = |text: &str| -> Vec<String> {
            let words = text.lines().filter_map(|line| line.split(':').next());
            words.map(String::from).collect()
        };
        assert_eq!(names(&kept).len(), names(&whole).len(), "{kept}");
    }
}

#[test]
fn a_killed_command_shows_as_cut_off() {
    let home = Home::new();
    let dir = home.logged();
    let at = dir.path();
    fs::write(at.join("tests/a.test"), "open\nstep 600s\n").unwrap();
    let mut child = home
        .command(at, &["test"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    wait_until("the entry is there", || home.entries(at).len() == 1);
    assert_eq!(home.entries(at)[0]["ended"], "running");
    kill("-KILL", child.id());
    child.wait().unwrap();
    assert_eq!(home.entries(at)[0]["ended"], "cut off");
    assert_eq!(home.entries(at)[0]["did"], "orbe test");
}

/// A full disk under stdout is a panic.
#[test]
fn a_crash_is_kept_with_its_text() {
    let home = Home::new();
    let dir = home.logged();
    let full = File::options().write(true).open("/dev/full").unwrap();
    let mut command = home.command(dir.path(), &["skills", "list"]);
    let output = command.stdout(full).output().unwrap();
    assert_eq!(output.status.code(), Some(101));
    let entry = home.last(dir.path());
    assert_eq!(entry["exit"], 101);
    assert!(stream(&entry, "stderr").contains("panicked"), "{entry}");
}

#[test]
fn commands_that_run_at_once_each_keep_their_entry() {
    let home = Home::new();
    let dir = home.logged();
    let at = dir.path();
    let children: Vec<_> = (0..12)
        .map(|n| {
            let mut command = home.command(at, &["check", &format!("missing{n}.jsonc")]);
            command
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut child in children {
        child.wait().unwrap();
    }
    let entries = home.entries(at);
    let names: BTreeSet<String> = entries
        .iter()
        .map(|entry| entry["did"].to_string())
        .collect();
    assert_eq!((entries.len(), names.len()), (12, 12));
    for entry in entries {
        let name = entry["did"]
            .as_str()
            .unwrap()
            .rsplit(' ')
            .next()
            .unwrap()
            .to_string();
        assert!(entry["said"].as_str().unwrap().contains(&name), "{entry}");
    }
}

/// The commands before `orbe add` are in the project's log, and until then nothing of orbe's is
/// in the folder.
#[test]
fn what_ran_before_the_project_joins_its_log() {
    let home = Home::new();
    let empty = tempfile::tempdir().unwrap();
    let at = empty.path();
    home.with("1", at, &["skills", "list"]).ok();
    home.with("1", at, &["search", "button"]).ok();
    assert_eq!(fs::read_dir(at).unwrap().count(), 0);
    let log = home.with("1", at, &["log"]).ok().stdout;
    assert!(log.contains("orbe search button"), "{log}");

    home.with("1", at, &["add", "nano-button-led"]).ok();
    home.with("1", at, &["check"]).ok();
    let did: Vec<Value> = (home.entries(at).iter())
        .map(|entry| entry["did"].clone())
        .collect();
    assert_eq!(
        did,
        [
            "orbe skills list",
            "orbe search button",
            "orbe add nano-button-led",
            "orbe check"
        ]
    );
    assert_eq!(files(home.dir.path()), Vec::<PathBuf>::new(), "they moved");
}

#[test]
fn the_scene_and_the_sketch_are_kept_once_and_a_change_shows() {
    let home = Home::new();
    let dir = home.logged();
    let at = dir.path();
    fs::create_dir_all(at.join("firmware/button")).unwrap();
    let sketch = at.join("firmware/button/button.ino");
    fs::write(&sketch, "int a = 1;\nvoid setup() {}\n").unwrap();
    home.orbe(at, &["check"]).ok();
    let kept = files(&log_dir(at).join("files"));
    home.orbe(at, &["check"]).ok();
    assert_eq!(files(&log_dir(at).join("files")).len(), kept.len());

    fs::write(&sketch, "int a = 2;\nvoid setup() {}\n").unwrap();
    home.orbe(at, &["check"]).ok();
    let entries = home.entries(at);
    assert_eq!(entries[1]["changed"], serde_json::json!([]));
    assert_eq!(
        entries[2]["changed"],
        serde_json::json!(["changed firmware/button/button.ino: int a = 1; -> int a = 2;"])
    );

    let whole = home.last(at);
    let file = |name: &str| {
        let mut files = whole["files"].as_array().unwrap().iter();
        files
            .find(|file| file["file"] == name)
            .unwrap_or_else(|| panic!("{name}: {whole}"))
            .clone()
    };
    for name in ["scene.jsonc", "tests/a.test", "firmware/button/button.ino"] {
        let kept = fs::read(file(name)["kept"].as_str().unwrap()).unwrap();
        assert_eq!(kept, fs::read(at.join(name)).unwrap(), "{name}");
    }
    let image = file("build/button.ino.hex");
    assert!(
        image["kept"].is_null() && image["hash"].is_string(),
        "{image}"
    );
}

#[test]
fn a_picture_a_command_wrote_is_kept() {
    let home = Home::new();
    let dir = home.logged();
    let at = dir.path();
    home.orbe(at, &["draw", "--out", "a.png"]).ok();
    let picture = home.last(at)["pictures"][0].clone();
    let kept = fs::read(picture["kept"].as_str().unwrap()).unwrap();
    assert_eq!(kept, fs::read(at.join("a.png")).unwrap());
}

/// Every way a password reaches orbe: the scene, a header, a sketch, an argument, what a board
/// prints, what it sends and what a finding quotes. Its plain text is in no file of the log.
#[test]
fn no_password_is_in_any_file_of_the_log() {
    const SCENE: &str = "quiet-otter-41";
    const SKETCH: &str = "amber-kettle-77";
    const HEADER: &str = "north-violin-23";
    const TYPED: &str = "early-copper-58";
    const OLD: &str = "slow-harbor-90";
    let secrets = [SCENE, SKETCH, HEADER, TYPED, OLD];

    let home = Home::new();
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path();
    home.orbe(at, &["add", "devkitc-wifi-mqtt-relay"]).ok();
    home.orbe(at, &["log", "on"]).ok();

    let edit = |name: &str, from: &str, to: &str| {
        let path = at.join(name);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{name}: {from}");
        fs::write(path, text.replace(from, to)).unwrap();
    };
    edit("scene.jsonc", "\"breadboard\"", &format!("\"{SCENE}\""));
    let ino = "firmware/relay/relay.ino";
    edit(ino, "\"breadboard\"", &format!("\"{SKETCH}\""));
    fs::write(
        at.join("firmware/relay/net.h"),
        format!("#define K2 \"{HEADER}\"\n// WiFi.begin(\"home\", \"{OLD}\");\n"),
    )
    .unwrap();
    let test = format!(
        "open\nstep 1ms\nset network.mqtt.publish cmd/relay {SCENE}\nexpect serial contains \"{SKETCH}\"\n"
    );
    fs::write(at.join("tests/relay.test"), test).unwrap();

    home.orbe(at, &["check", "--json"]);
    home.orbe(at, &["check", &format!("{SKETCH}.jsonc")]);
    home.orbe(at, &["test"]);
    home.orbe(at, &["test", "--json", "-v"]);
    home.orbe(at, &["set", "network.aps.home.password", TYPED]);
    home.orbe(at, &["open"]).ok();
    home.orbe(at, &["set", "network.mqtt.publish", "cmd/relay", HEADER]);
    home.orbe(at, &["get", "network", "--json"]).ok();
    home.orbe(at, &["snapshot"]).ok();
    home.orbe(at, &["close"]).ok();

    let kept = files(&log_dir(at));
    assert!(kept.len() > 15, "{kept:?}");
    for file in &kept {
        let text = String::from_utf8_lossy(&fs::read(file).unwrap()).into_owned();
        for secret in secrets {
            assert!(
                !text.contains(secret),
                "{secret} is in {}:\n{text}",
                file.display()
            );
        }
    }
    let shown = home.orbe(at, &["log"]).ok().stdout;
    assert!(shown.contains("[hidden]"), "{shown}");
    // What is no password stays.
    let texts: String = (kept.iter())
        .map(|file| String::from_utf8_lossy(&fs::read(file).unwrap()).into_owned())
        .collect();
    assert!(texts.contains("orbe-lab") && texts.contains("relay on"));
}

#[test]
fn a_log_that_cannot_be_written_changes_no_answer() {
    let home = Home::new();
    let dir = home.logged();
    let at = dir.path();
    let plain = project("open\nstep 1ms\nexpect no diagnostics\n");
    let entries = log_dir(at).join("entries");
    let same = |args: &[&str]| {
        let (with, without) = (home.orbe(at, args), home.orbe(plain.path(), args));
        assert_eq!((with.code, &with.stdout), (without.code, &without.stdout));
        let note = with
            .stderr
            .strip_suffix(&without.stderr)
            .unwrap_or(&with.stderr);
        assert!(
            note.starts_with("note: orbe could not write its log ("),
            "{note}"
        );
        assert_eq!(note.lines().count(), 1, "{note}");
    };
    fs::set_permissions(&entries, Permissions::from_mode(0o500)).unwrap();
    same(&["check"]);
    same(&["check", "missing.jsonc"]);
    same(&["test", "--json", "missing"]);
    fs::set_permissions(&entries, Permissions::from_mode(0o700)).unwrap();
    assert_eq!(home.entries(at).len(), 0);

    // A folder that leads elsewhere is not written through.
    let elsewhere = tempfile::tempdir().unwrap();
    fs::remove_dir_all(plain.path().join(".orbe")).ok();
    symlink(elsewhere.path(), plain.path().join(".orbe")).unwrap();
    let run = home.with("1", plain.path(), &["check"]).ok();
    assert!(run.stderr.contains("is a link"), "{}", run.stderr);
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
}

#[test]
fn only_the_owner_reads_the_log() {
    let home = Home::new();
    let dir = home.logged();
    home.orbe(dir.path(), &["draw", "--out", "a.png"]).ok();
    let log = log_dir(dir.path());
    let dirs = [log.clone(), log.join("entries"), log.join("files")];
    for path in files(&log).into_iter().chain(dirs) {
        let mode = fs::metadata(&path).unwrap().mode();
        assert_eq!(mode & 0o077, 0, "{} {mode:o}", path.display());
    }
}

/// The first line says where the files are, and a number prints its entry whole.
#[test]
fn the_timeline_reads_oldest_first() {
    let home = Home::new();
    let dir = home.logged();
    let at = dir.path();
    home.orbe(at, &["check"]).ok();
    home.orbe(at, &["check", "a b.jsonc"]);
    let log = home.orbe(at, &["log"]).ok().stdout;
    let lines: Vec<&str> = log.lines().collect();
    let folder = log_dir(&at.canonicalize().unwrap());
    assert!(lines[0].starts_with("log on, 2 entries, "), "{lines:?}");
    assert!(
        lines[0].ends_with(&format!(" in {}", folder.display())),
        "{lines:?}"
    );
    let [first, second] = &lines[lines.len() - 2..] else {
        panic!("{lines:?}")
    };
    assert!(
        first.contains("  ok ") && first.contains("orbe check  | "),
        "{first}"
    );
    assert!(
        second.contains("exit 3") && second.contains("orbe check 'a b.jsonc'  | error"),
        "{second}"
    );

    let whole = home.orbe(at, &["log", "2"]).ok().stdout;
    assert!(whole.contains("$ orbe check 'a b.jsonc'\nerror"), "{whole}");
    let missing = home.orbe(at, &["log", "9"]);
    assert_eq!(missing.code, 2);
    assert_eq!(home.orbe(at, &["log", "maybe"]).code, 2);
}
