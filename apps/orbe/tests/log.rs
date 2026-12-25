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
use std::process::{Child, Command, Stdio};

use serde_json::{Value, json};
use tempfile::TempDir;

use harness::{Run, Runtime, kill, wait_until};
use live::{edit_scene, project};

const TEST: &str = "open\nstep 1ms\nexpect no diagnostics\n";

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

    /// `orbe` in the background, with nothing to read its output.
    fn start(&self, cwd: &Path, args: &[&str]) -> Child {
        let mut command = self.command(cwd, args);
        command.stdout(Stdio::null()).stderr(Stdio::null());
        command.spawn().unwrap()
    }

    /// The first-target project with its log on.
    fn logged(&self) -> TempDir {
        let dir = project(TEST);
        self.orbe(dir.path(), &["log", "on"]).ok();
        dir
    }

    /// The timeline's entries.
    fn entries(&self, cwd: &Path) -> Vec<Value> {
        let log = self.orbe(cwd, &["log", "--json"]).ok().json();
        log["data"]["entries"].as_array().unwrap().clone()
    }

    fn did(&self, cwd: &Path) -> Vec<String> {
        let entries = self.entries(cwd);
        let did = entries.iter().map(|entry| entry["did"].as_str().unwrap());
        did.map(String::from).collect()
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
    (answer.iter())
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
    let dir = project(TEST);
    let at = dir.path();
    for value in ["", "0"] {
        home.with(value, at, &["check"]).ok();
    }
    assert!(!at.join(".orbe").exists());
    assert_eq!(files(home.dir.path()), Vec::<PathBuf>::new());
    let off = home.orbe(at, &["log"]).ok().stdout;
    assert!(off.starts_with("log off, "), "{off}");

    let on = home.orbe(at, &["log", "on"]).ok().stdout;
    let folder = log_dir(&at.canonicalize().unwrap());
    assert!(on.contains(folder.to_str().unwrap()), "{on}");
    let ignored = fs::read_to_string(at.join(".orbe/.gitignore")).unwrap();
    assert_eq!(ignored, "*\n");
    home.orbe(at, &["check"]).ok();
    home.orbe(at, &["log", "off"]).ok();
    home.orbe(at, &["check"]).ok();
    assert_eq!(home.entries(at).len(), 1, "off keeps what is there");

    home.with("1", at, &["check"]).ok();
    assert_eq!(home.entries(at).len(), 2);
    let off = home.with("1", at, &["log", "off"]).ok().stdout;
    assert!(off.starts_with("the log is still on"), "{off}");
}

/// An archive, a clone or a copy may carry the switch with every bit of its mode, and a person
/// turned it on for none of them. A project that moves is the same one.
#[test]
fn a_copy_of_a_project_has_its_log_off() {
    let home = Home::new();
    let dir = home.logged();
    let copy = tempfile::tempdir().unwrap();
    let shell = |line: &str| {
        let mut shell = Command::new("sh");
        shell.args(["-c", line]).current_dir(copy.path());
        assert!(shell.env("FROM", dir.path()).status().unwrap().success());
    };
    shell("mkdir tar && tar -C \"$FROM\" -c . | tar -C tar -xp && cp -a \"$FROM\" cp");
    for name in ["tar", "cp"] {
        let at = copy.path().join(name);
        assert!(log_dir(&at).join("on").is_file());
        home.orbe(&at, &["check"]).ok();
        assert_eq!(home.entries(&at).len(), 0, "{name}");
    }
    fs::rename(dir.path().join(".orbe"), dir.path().join("moved")).unwrap();
    fs::rename(dir.path().join("moved"), dir.path().join(".orbe")).unwrap();
    home.orbe(dir.path(), &["check"]).ok();
    assert_eq!(home.entries(dir.path()).len(), 1);
}

/// A command that was killed, or under way when a person turned the log off or deleted it.
#[test]
fn a_command_cut_off_from_its_log_shows_so_and_writes_no_more() {
    let home = Home::new();
    let dir = home.logged();
    let at = dir.path();
    let slow = "open\nstep --until @led1 lit --timeout 60s\n";
    fs::write(at.join("tests/a.test"), slow).unwrap();
    let runs = |count: usize| {
        let child = home.start(at, &["test"]);
        wait_until("the entry is there", || home.entries(at).len() == count);
        assert_eq!(home.entries(at)[count - 1]["ended"], "running");
        child
    };
    let mut child = runs(1);
    kill("-KILL", child.id());
    child.wait().unwrap();
    let mut child = runs(2);
    home.orbe(at, &["log", "off"]).ok();
    child.wait().unwrap();
    for entry in home.entries(at) {
        assert_eq!(
            (&entry["ended"], &entry["did"]),
            (&json!("cut off"), &json!("orbe test"))
        );
    }
    home.orbe(at, &["log", "on"]).ok();
    let mut child = runs(3);
    fs::remove_dir_all(log_dir(at)).unwrap();
    child.wait().unwrap();
    home.orbe(at, &["log"]).ok();
    assert!(!log_dir(at).exists());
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
        assert_eq!(entry["words"], json!(args));
        assert!(entry["ms"].is_u64());
    }

    // A text too long to print goes to a temporary file, and the log keeps all of it.
    let part = |n| format!("\"x{n}\": {{ \"type\": \"led-5mm\", \"nope\": 1 }}, ");
    let parts: String = (0..400).map(part).collect();
    edit_scene(&dir, "\"parts\": {", &format!("\"parts\": {{ {parts}"));
    let run = home.orbe(at, &["check"]);
    let (_, spilled) = run.stdout.trim_end().rsplit_once(" are in ").unwrap();
    let whole = fs::read_to_string(spilled).unwrap();
    fs::remove_file(spilled).unwrap();
    assert!(whole.len() > run.stdout.len());
    assert_eq!(stream(&home.last(at), "stdout"), whole);

    // A full disk under stdout is a panic.
    let full = File::options().write(true).open("/dev/full").unwrap();
    let mut command = home.command(at, &["skills", "list"]);
    let output = command.stdout(full).output().unwrap();
    assert_eq!(output.status.code(), Some(101));
    assert!(stream(&home.last(at), "stderr").contains("panicked"));

    // A reader that goes away early gets no more, and the log has it all.
    let whole = home.orbe(at, &["skills", "list"]).ok().stdout;
    let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
    drop(child.stdout.take());
    assert_eq!(child.wait().unwrap().code(), Some(0), "as without a log");
    assert_eq!(stream(&home.last(at), "stdout"), whole);
}

#[test]
fn commands_that_run_at_once_each_keep_their_entry() {
    let home = Home::new();
    let dir = home.logged();
    let at = dir.path();
    let name = |n| format!("missing{n}.jsonc");
    let children: Vec<_> = (0..12)
        .map(|n| home.start(at, &["check", &name(n)]))
        .collect();
    for mut child in children {
        child.wait().unwrap();
    }
    let did: BTreeSet<String> = home.did(at).into_iter().collect();
    let want: BTreeSet<String> = (0..12).map(|n| format!("orbe check {}", name(n))).collect();
    assert_eq!(did, want);
    for entry in home.entries(at) {
        let name = entry["did"].as_str().unwrap().rsplit(' ').next().unwrap();
        assert!(entry["said"].as_str().unwrap().contains(name), "{entry}");
    }
}

/// What ran in the project's own folder before `orbe add` joins its log, and `orbe log` shows it
/// at once. What ran in a folder above belongs to no one project.
#[test]
fn what_ran_in_the_folder_before_the_project_joins_its_log() {
    let home = Home::new();
    let above = tempfile::tempdir().unwrap();
    let at = above.path().join("a");
    fs::create_dir(&at).unwrap();
    home.with("1", above.path(), &["search", "relay"]).ok();
    home.with("1", &at, &["search", "button"]).ok();
    assert_eq!(fs::read_dir(&at).unwrap().count(), 0);
    let before = home.with("1", &at, &["log"]).ok().stdout;
    assert!(before.contains("orbe search button"), "{before}");
    home.with("1", &at, &["add", "nano-button-led"]).ok();

    // A log that is off takes nothing in.
    assert_eq!(home.did(&at), Vec::<String>::new());
    assert!(!log_dir(&at).exists());
    let log = home.with("1", &at, &["log"]).ok().stdout;
    let (first, then) = log.split_once("orbe search button").expect("shown at once");
    assert!(then.contains("orbe add nano-button-led"), "{log}");
    assert!(!first.contains("relay") && !then.contains("relay"), "{log}");
    assert_eq!(home.did(&at).len(), 2);
    let waits = files(&home.dir.path().join("config/orbe/log"));
    assert_eq!(waits.len(), 1, "{waits:?}");
}

#[test]
fn the_files_are_kept_once_and_each_changed_line_shows() {
    let home = Home::new();
    let dir = home.logged();
    let at = dir.path();
    fs::create_dir_all(at.join("firmware/button")).unwrap();
    let sketch = at.join("firmware/button/button.ino");
    fs::write(&sketch, "int a = 1;\nvoid setup() {}\nint b = 1;\n").unwrap();
    home.orbe(at, &["check"]).ok();
    let kept = files(&log_dir(at).join("files")).len();
    home.orbe(at, &["check"]).ok();
    assert_eq!(files(&log_dir(at).join("files")).len(), kept);

    fs::write(&sketch, "int a = 2;\nvoid setup() {}\nint b = 2;\n").unwrap();
    let image = fs::read(at.join("build/button.ino.hex")).unwrap();
    let image = [&image[..], b"\n"].concat();
    fs::write(at.join("build/button.ino.hex"), image).unwrap();
    home.orbe(at, &["draw", "--out", "a.png"]).ok();
    assert_eq!(home.entries(at)[1]["changed"], json!([]));
    let whole = home.last(at);
    let changed = whole["changed"].as_array().unwrap();
    let rebuilt = changed[0].as_str().unwrap();
    assert!(rebuilt.starts_with("rebuilt build/button.ino.hex, "));
    let lines = "int a = 1; -> int a = 2;; int b = 1; -> int b = 2;";
    let changes = format!("changed firmware/button/button.ino: {lines}");
    assert_eq!(changed[1], changes);
    let text = home.orbe(at, &["log", "3"]).ok().stdout;
    for line in ["-int a = 1;", "+int a = 2;", "-int b = 1;", "+int b = 2;"] {
        assert!(text.contains(line), "{line}: {text}");
    }

    let stored = |file: &Value| {
        let name = file["kept"].as_str().unwrap();
        fs::read(log_dir(at).join("files").join(name)).unwrap()
    };
    let kept = &whole["files"];
    for name in ["scene.jsonc", "tests/a.test", "firmware/button/button.ino"] {
        let is = fs::read(at.join(name)).unwrap();
        assert_eq!(stored(&kept[name]), is, "{name}");
    }
    assert!(kept["build/button.ino.hex"]["kept"].is_null());
    let picture = fs::read(at.join("a.png")).unwrap();
    assert_eq!(stored(&whole["pictures"][0]), picture);

    // Only the owner reads any of it.
    let log = log_dir(at);
    let dirs = [log.clone(), log.join("entries"), log.join("files")];
    for path in files(&log).into_iter().chain(dirs) {
        let mode = fs::metadata(&path).unwrap().mode();
        assert_eq!(mode & 0o077, 0, "{} {mode:o}", path.display());
    }
}

/// Every way a password reaches orbe: the scene, a header, a sketch, an argument, what a board
/// prints, what it sends and what a finding quotes. Its plain text is in no file of the log.
#[test]
fn no_password_is_in_any_file_of_the_log() {
    const SCENE: &str = "quiet-otter-41";
    const SKETCH: &str = "amber-kettle-77";
    const HEADER: &str = "north-violin-23";
    const TYPED: &str = "early-copper-58";
    let secrets = [SCENE, SKETCH, HEADER, TYPED];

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
    let header = format!("#define K2 \"{HEADER}\"\n// WiFi.begin(\"home\", K2);\n");
    fs::write(at.join("firmware/relay/net.h"), header).unwrap();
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
    let texts: String = (kept.iter())
        .map(|file| String::from_utf8_lossy(&fs::read(file).unwrap()).into_owned())
        .collect();
    for secret in secrets {
        assert!(!texts.contains(secret), "{secret}");
    }
    // What is no password stays, such as a topic and what the sketch prints.
    for text in ["[hidden]", "orbe-lab", "relay on", "cmd/relay"] {
        assert!(texts.contains(text), "{text}");
    }
}

#[test]
fn a_log_that_cannot_be_written_changes_no_answer() {
    let home = Home::new();
    let dir = home.logged();
    let at = dir.path();
    let plain = project(TEST);
    let run = |cwd: &Path, line: &str| {
        let orbe = home.command(cwd, &[]);
        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", line]).arg(orbe.get_program());
        let set = orbe
            .get_envs()
            .filter_map(|(key, value)| Some((key, value?)));
        Run::new(shell.current_dir(cwd).envs(set).output().unwrap())
    };
    let same = |line: &str| {
        let (with, without) = (run(at, line), run(plain.path(), line));
        assert_eq!((with.code, &with.stdout), (without.code, &without.stdout));
        let note = with.stderr.strip_suffix(&without.stderr).unwrap();
        assert!(note.starts_with("note: orbe could not write its log ("));
        assert_eq!(note.lines().count(), 1, "{note}");
    };
    same("ulimit -f 4; \"$0\" check");
    let entries = log_dir(at).join("entries");
    fs::set_permissions(&entries, Permissions::from_mode(0o500)).unwrap();
    same("\"$0\" check missing.jsonc");
    same("\"$0\" test --json missing");
    fs::set_permissions(&entries, Permissions::from_mode(0o700)).unwrap();
    assert_eq!(home.entries(at).len(), 0);

    // A folder that leads elsewhere is not written through.
    let elsewhere = tempfile::tempdir().unwrap();
    symlink(elsewhere.path(), plain.path().join(".orbe")).unwrap();
    let run = home.with("1", plain.path(), &["check"]).ok();
    assert!(run.stderr.contains("is a link"), "{}", run.stderr);
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
}

/// A long day prints its end, whole and in order, and says how to see the rest.
#[test]
fn the_newest_entries_always_print() {
    let home = Home::new();
    let dir = home.logged();
    let at = dir.path();
    for n in 1..=500_u64 {
        let entry = json!({
            "kind": "command", "at_ms": 1_700_000_000_000 + n * 1000, "ms": 30, "exit": 0,
            "words": ["check", format!("scene{n}.jsonc")],
            "answer": [{ "stdout": "scene.jsonc: ok, 4 scene parts, 35 nets, ground GND\n" }],
        });
        let path = log_dir(at).join(format!("entries/{n:06}.json"));
        fs::write(path, entry.to_string()).unwrap();
    }
    home.orbe(at, &["check", "a b.jsonc"]);
    let log = home.orbe(at, &["log"]).ok().stdout;
    let count = log.chars().count();
    assert!((7_000..=8_000).contains(&count), "{count}");
    let lines: Vec<&str> = log.lines().collect();
    let folder = log_dir(&at.canonicalize().unwrap());
    assert!(lines[0].starts_with("log on, entries 1 to 501, "), "{log}");
    assert!(lines[0].ends_with(&format!(" in {}", folder.display())));
    let numbers: Vec<usize> = (lines[3..].iter())
        .filter_map(|line| line.split_whitespace().next()?.parse().ok())
        .collect();
    let first = 502 - numbers.len();
    assert_eq!(numbers, (first..=501).collect::<Vec<_>>());
    let older = format!("{} older ones are not here. `orbe log all`", first - 1);
    assert!(lines[2].starts_with(&older), "{}", lines[2]);
    let last = lines.last().unwrap();
    assert!(last.contains("exit 3") && last.contains("orbe check 'a b.jsonc'  | error"));

    let all = home.orbe(at, &["log", "all"]).ok().stdout;
    let (_, path) = all.trim_end().rsplit_once(" are in ").unwrap();
    let whole = fs::read_to_string(path).unwrap();
    fs::remove_file(path).unwrap();
    assert!(whole.contains("scene1.jsonc") && whole.contains(last));
    let one = home.orbe(at, &["log", "501"]).ok().stdout;
    assert!(one.contains("$ orbe check 'a b.jsonc'\nerror"), "{one}");
    for what in ["900", "maybe"] {
        assert_eq!(home.orbe(at, &["log", what]).code, 2);
    }
}
