//! A Nano that nothing powers: `orbe check` and `orbe lint` warn `scene.no_supply`, and a run
//! goes on to its end with the chip off, warning the same.

mod live;
#[path = "registry_env.rs"]
mod registry_env;

use std::fs;
use std::path::Path;

use live::{common, orbe, project};
use serde_json::Value;
use tempfile::TempDir;

/// Writes `text` to every copy of part `id` in the project, the board's nested copy included.
fn replace_part(dir: &Path, id: &str, text: &str) {
    let mut stack = vec![dir.join("parts")];
    while let Some(folder) = stack.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if !path.is_dir() {
                continue;
            }
            if path.file_name().unwrap() == id {
                fs::write(path.join("part.jsonc"), text).unwrap();
            }
            stack.push(path.join("parts"));
        }
    }
}

/// The `nano-button` project with `test` as its one test, its Nano running the button sketch,
/// and the Nano's USB socket holding no supply of its own, as a socket with no cable mated.
/// Nothing powers the board.
fn unpowered(test: &str) -> TempDir {
    let dir = project(test);
    let fixture = |name: &str| fs::read_to_string(common::fixture("mate").join(name)).unwrap();
    replace_part(dir.path(), "usb-mini-b", &fixture("socket.jsonc"));
    fs::create_dir_all(dir.path().join("parts/test-usb-cable")).unwrap();
    fs::write(
        dir.path().join("parts/test-usb-cable/part.jsonc"),
        fixture("cable.jsonc"),
    )
    .unwrap();
    dir
}

const MESSAGE: &str = "`nano.mcu` has no supply: no source reaches its `VCC` or `AVCC`, so it stays off and its firmware will not run";

#[test]
fn check_and_lint_warn_and_pass() {
    let dir = unpowered("open\n");

    let check = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(check.code, 0, "{}{}", check.stdout, check.stderr);
    assert!(
        check.stdout.contains(&format!(
            "warning[scene.no_supply]: {MESSAGE}\n  hint: feed `nano.5V`, the usb-mini-b socket `nano.usb` or `nano.VIN`"
        )),
        "{}",
        check.stdout
    );
    assert!(
        check.stdout.contains("scene.jsonc: ok, "),
        "{}",
        check.stdout
    );

    let check = orbe(dir.path(), &["check", "scene.jsonc", "--json"]).json();
    assert_eq!(check["ok"], true, "{check}");
    let found = check["data"]["diagnostics"].as_array().unwrap();
    assert_eq!(found.len(), 1, "{check}");
    assert_eq!(found[0]["code"], "scene.no_supply");
    assert_eq!(found[0]["message"], MESSAGE);

    let lint = orbe(dir.path(), &["lint", "scene.jsonc", "--json"]).json();
    assert_eq!(lint["ok"], true, "{lint}");
    let codes: Vec<&str> = lint["data"]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"scene.no_supply"), "{lint}");
}

/// The run reaches 10 ms. The chip stays off, so the LED it would light stays off. `open`
/// reports the `scene.no_supply` warning, the one diagnostic, and the run finds nothing more:
/// `expect no diagnostics` counts what a run finds while time runs, as it does for
/// `net.floating`.
#[test]
fn an_unpowered_nano_runs_to_its_end_with_the_warning() {
    let dir = unpowered("open\nstep 10ms\nexpect @led1 off\nexpect no diagnostics\n");
    let run = orbe(dir.path(), &["test", "--json", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let test = &run.json()["data"]["tests"][0];
    let replies: Vec<&Value> = test["replies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r["reply"])
        .collect();
    let step = replies[1];
    assert_eq!(step["ok"], true, "{step}");
    assert_eq!(step["t_ps"], 10_000_000_000u64, "{step}");

    let open = replies[0];
    let found = open["data"]["diagnostics"].as_array().unwrap();
    let codes: Vec<(&str, &str)> = found
        .iter()
        .map(|d| (d["code"].as_str().unwrap(), d["severity"].as_str().unwrap()))
        .collect();
    assert_eq!(codes, [("scene.no_supply", "warning")], "{open}");
    assert_eq!(found[0]["refs"], serde_json::json!(["#nano__mcu"]));
    assert_eq!(
        found[0]["message"],
        "#nano__mcu (nano.mcu) has no supply: no source reaches its VCC or AVCC, so it stays off and its firmware will not run"
    );
}
