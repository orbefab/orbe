//! A board whose USB sockets have no host source, as a board with no cable plugged in is.
//!
//! Its chips sit on a dead rail. The Uno's rail settles a few nanovolts under its ground, which
//! turns each pad's band inside out: the high threshold, 0.52 of the supply, falls under the low
//! one, 0.42. Each pad then read high from low and low from high, so the run landed at every
//! picosecond and a 1 ms step never finished. The pads now hold their levels, and the board runs
//! its first millisecond in no more steps than the powered board takes.

mod common;

use std::fs;
use std::path::Path;

use orbe_engine::Session;
use orbe_engine::netlist::Netlist;
use orbe_model::Time;
use tempfile::TempDir;

/// One millisecond, in picoseconds.
const STOP_PS: u64 = 1_000_000_000;

/// Long enough for the old inside-out band to flip ten thousand times, at a picosecond each.
const FIRST_PS: u64 = 10_000;

const SOCKETS: [&str; 3] = ["usb-b-socket", "usb-mini-b", "usb-micro-b"];

/// The board's own fixture, with the board alone in its scene.
fn project(board: &str) -> (TempDir, &'static str) {
    match board {
        "esp32s3-devkitc-1" => (common::project("esp32s3-devkitc"), "scene.jsonc"),
        _ => {
            let project = common::project("nano-button");
            fs::write(
                project.path().join("alone.jsonc"),
                format!(
                    r#"{{ "format": 1, "parts": {{ "b": {{ "type": "{board}", "firmware": "build/button.ino.hex" }} }} }}"#
                ),
            )
            .unwrap();
            (project, "alone.jsonc")
        }
    }
}

/// Drops the `model` object, the host's 5 V source, from every copy of a USB socket under `dir`.
fn unplug(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if !path.is_dir() {
            continue;
        }
        let file = path.join("part.jsonc");
        let socket = path
            .file_name()
            .is_some_and(|name| SOCKETS.iter().any(|id| name == *id));
        if socket && file.is_file() {
            let text = fs::read_to_string(&file).unwrap();
            fs::write(&file, without_model(&text)).unwrap();
        }
        unplug(&path);
    }
}

fn without_model(text: &str) -> String {
    let start = text.find("\"model\": {").expect("a socket has a model");
    let open = start + text[start..].find('{').unwrap();
    let mut depth = 0;
    let mut end = open;
    for (k, c) in text[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            end = open + k + 1;
            break;
        }
    }
    let end = if text[end..].starts_with(',') {
        end + 1
    } else {
        end
    };
    format!("{}{}", &text[..start], &text[end..])
}

/// The board's netlist, cut to `STOP_PS`, with its host or without.
fn netlist(board: &str, host: bool) -> Netlist {
    let (project, scene) = project(board);
    if !host {
        unplug(&project.path().join("parts"));
    }
    let read = orbe_scene::read(&orbe_scene::Files::disk(), &project.path().join(scene))
        .unwrap_or_else(|found| panic!("{board}: {found:#?}"));
    let mut json: serde_json::Value = serde_json::from_str(&read.json).unwrap();
    let hosts = json["parts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|part| part["name"].as_str().unwrap().ends_with("__host"))
        .count();
    assert_eq!(hosts > 0, host, "{board}: {hosts} host sources");
    let transient = &mut json["analysis"]["transient"];
    transient["stop_ps"] = STOP_PS.into();
    for field in ["max_step_ps", "grid_ps"] {
        let ps = transient[field].as_u64().unwrap().min(STOP_PS);
        transient[field] = ps.into();
    }
    orbe_engine::netlist::parse_with(json.to_string().as_bytes(), &read.blobs).unwrap()
}

/// No pad of the unplugged board changes level in its first millisecond, and the run takes
/// no more steps than the powered board's.
fn stays_quiet(board: &str) {
    let mut session = Session::open(netlist(board, false)).unwrap();
    let cursor = session.edge_cursor();
    session.advance_to(Time::from_ps(FIRST_PS));
    let (changes, _) = session.edges_since(cursor).unwrap();
    assert!(
        changes.is_empty(),
        "{board}: {} level changes in its first {FIRST_PS} ps on a dead rail",
        changes.len()
    );
    session.advance_to(Time::from_ps(STOP_PS));
    assert!(session.fault().is_none(), "{board}: {:?}", session.fault());
    let (changes, _) = session.edges_since(cursor).unwrap();
    assert!(changes.is_empty(), "{board}: {changes:?}");

    let (_, unplugged) = orbe_engine::simulate_stats(&netlist(board, false));
    let (_, powered) = orbe_engine::simulate_stats(&netlist(board, true));
    assert!(
        unplugged.landings <= powered.landings,
        "{board}: {} steps unplugged, {} powered",
        unplugged.landings,
        powered.landings
    );
}

#[test]
fn an_unplugged_uno_stays_quiet() {
    stays_quiet("uno-board");
}

#[test]
fn an_unplugged_nano_stays_quiet() {
    stays_quiet("nano-board");
}

#[test]
fn an_unplugged_devkitc_stays_quiet() {
    stays_quiet("esp32s3-devkitc-1");
}
