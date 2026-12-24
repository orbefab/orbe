//! Running `orbe` on a temporary first-target project, shared by the `orbe test` tests.

#![allow(dead_code)]

#[path = "../../../../packages/scene/tests/common/mod.rs"]
pub mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|e| panic!("{e}: {}", self.stdout))
    }
}

/// Runs `orbe` in `dir`.
pub fn orbe(dir: &Path, args: &[&str]) -> Run {
    run(dir, args, None)
}

/// [`orbe`] with its cache in the folder `cache`, so runs that share it fetch each file once.
pub fn orbe_cached(dir: &Path, cache: &Path, args: &[&str]) -> Run {
    run(dir, args, Some(cache))
}

fn run(dir: &Path, args: &[&str], cache: Option<&Path>) -> Run {
    let mut command = Command::new(env!("CARGO_BIN_EXE_orbe"));
    crate::registry_env::apply(&mut command);
    if let Some(cache) = cache {
        command.env("XDG_CACHE_HOME", cache);
    }
    let output = command
        .args(args)
        .current_dir(dir)
        .env_remove("ORBE_TEST_STEP_BUDGET")
        .env_remove("ORBE_TEST_STEP_PROGRESS")
        .output()
        .unwrap();
    Run {
        code: output.status.code().unwrap(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// The first-target project with one test file, `tests/a.test`.
pub fn project(test: &str) -> TempDir {
    let dir = common::project("nano-button");
    fs::create_dir_all(dir.path().join("tests")).unwrap();
    fs::write(dir.path().join("tests/a.test"), test).unwrap();
    dir
}

/// `project` with the Nano running `tests/firmware/<name>/<name>.hex`.
pub fn with_firmware(name: &str, test: &str) -> TempDir {
    let dir = project(test);
    fs::copy(firmware(name), dir.path().join("build/button.ino.hex")).unwrap();
    dir
}

pub fn firmware(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/firmware")
        .join(name)
        .join(format!("{name}.hex"))
}

/// Writes the image of `project` again, as a build that gives the same one does.
pub fn build(dir: &TempDir) {
    let hex = dir.path().join("build/button.ino.hex");
    let image = fs::read(&hex).unwrap();
    // The clock of a disk moves in steps.
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(&hex, image).unwrap();
}

pub fn edit_scene(dir: &TempDir, from: &str, to: &str) {
    let scene = dir.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    assert!(text.contains(from), "`{from}` is not in the scene");
    fs::write(&scene, text.replace(from, to)).unwrap();
}

/// Each reply of a `--json -v` run of the project's one test.
pub fn replies_in(dir: &TempDir) -> Vec<Value> {
    let run = orbe(dir.path(), &["test", "--json", "-v"]);
    run.json()["data"]["tests"][0]["replies"]
        .as_array()
        .unwrap_or_else(|| panic!("{}", run.stdout))
        .iter()
        .map(|r| r["reply"].clone())
        .collect()
}

pub fn replies(test: &str) -> Vec<Value> {
    replies_in(&project(test))
}

/// The error a one-test run stopped on, from `--json`, and its test entry. The exit code is
/// `orbe check`'s for that error.
pub fn failed(test: &str) -> (Value, Value) {
    let dir = project(test);
    let run = orbe(dir.path(), &["test", "--json"]);
    let entry = run.json()["data"]["tests"][0].clone();
    let exit = match entry["error"]["code"].as_str() {
        Some("usage") => 2,
        Some("io_error") => 3,
        _ => 1,
    };
    assert_eq!(run.code, exit, "{}", run.stdout);
    (entry["error"].clone(), entry)
}

pub fn change<'a>(reply: &'a Value, kind: &str, reference: &str) -> &'a Value {
    let list = if kind == "edge" { "edges" } else { "changes" };
    reply["data"][list]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == kind && c["refs"][0] == reference)
        .unwrap_or_else(|| panic!("no {kind} change on {reference}: {reply}"))
}

/// A time in a reply, given in ms, back in ps.
#[allow(dead_code)]
pub fn ps(ms: &Value) -> u64 {
    let ms = ms.as_f64().unwrap_or_else(|| panic!("no time: {ms}"));
    (ms * 1e9).round() as u64
}
