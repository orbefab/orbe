//! A board whose USB sockets have no host source, as a board with no cable plugged in is.
//!
//! Its chips sit on a dead rail. The Uno's rail settles a few nanovolts under its ground, which
//! turns each pad's band inside out: the high threshold, 0.52 of the supply, falls under the low
//! one, 0.42. Each pad then read high from low and low from high, so the run landed at every
//! picosecond and a 1 ms step never finished. The pads now hold their levels, and the board runs
//! its first millisecond in no more steps than the powered board takes.
//!
//! A chip with no supply reads nothing, so every pad of a dead chip reads low, on a rail a
//! little under its ground or a little over, and a button pressed on it changes no reading.

mod common;

use std::fs;
use std::path::Path;

use orbe_engine::logic::Level;
use orbe_engine::name::{Name, Ref};
use orbe_engine::netlist::{Contact, Netlist};
use orbe_engine::{Input, Session, Setting};
use orbe_model::Time;
use tempfile::TempDir;

/// One millisecond, in picoseconds.
const STOP_PS: u64 = 1_000_000_000;

/// Long enough for the old inside-out band to flip ten thousand times, at a picosecond each.
const FIRST_PS: u64 = 10_000;

const SOCKETS: [&str; 3] = ["usb-b-socket", "usb-mini-b", "usb-micro-b"];

/// The board's own fixture, with the board alone in its scene, or a Block's scene beside the
/// sketch it runs for `blocks/<id>`.
fn project(board: &str) -> (TempDir, &'static str) {
    if let Some(block) = board.strip_prefix("blocks/") {
        let project = common::project("nano-button");
        fs::copy(
            common::repo()
                .join("blocks")
                .join(block)
                .join("scene.jsonc"),
            project.path().join("with-block.jsonc"),
        )
        .unwrap();
        return (project, "with-block.jsonc");
    }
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
    let host = if host { Host::Plugged } else { Host::Unplugged };
    netlist_with(board, host, STOP_PS)
}

/// What feeds a board's USB sockets.
#[derive(Clone, Copy, Debug)]
enum Host {
    Plugged,
    Unplugged,
    /// Unplugged, with a source holding the net `net` at `volts` over GND.
    Rail {
        net: &'static str,
        volts: f64,
    },
}

/// The netlist of `board`, a board or `blocks/<id>`, cut to `stop_ps`, with `host` on its
/// sockets.
fn netlist_with(board: &str, host: Host, stop_ps: u64) -> Netlist {
    let (project, scene) = project(board);
    if !matches!(host, Host::Plugged) {
        unplug(&project.path().join("parts"));
    }
    let read = orbe_scene::read(&orbe_scene::Files::disk(), &project.path().join(scene))
        .unwrap_or_else(|found| panic!("{board}: {found:#?}"));
    let mut json: serde_json::Value = serde_json::from_str(&read.json).unwrap();
    let parts = json["parts"].as_array_mut().unwrap();
    let hosts = parts
        .iter()
        .filter(|part| part["name"].as_str().unwrap().ends_with("__host"))
        .count();
    assert_eq!(
        hosts > 0,
        matches!(host, Host::Plugged),
        "{board}: {hosts} host sources"
    );
    if let Host::Rail { net, volts } = host {
        parts.push(serde_json::json!({
            "name": "rail",
            "kind": "voltage_source",
            "pins": { "p": net, "n": "GND" },
            "voltage": { "value": volts, "unit": "V" },
        }));
    }
    let transient = &mut json["analysis"]["transient"];
    transient["stop_ps"] = stop_ps.into();
    for field in ["max_step_ps", "grid_ps"] {
        let ps = transient[field].as_u64().unwrap().min(stop_ps);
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

/// Each signal of `mcu` and its level now.
fn readings(session: &Session, mcu: &str) -> Vec<(String, Level)> {
    let prefix = format!("#{mcu}.");
    session
        .signals()
        .iter()
        .zip(session.levels())
        .map(|(signal, &level)| (signal.to_string(), level))
        .filter(|(signal, _)| signal.starts_with(&prefix))
        .collect()
}

/// `block`'s board, its sockets fed by `host`, reads every input of `mcu` low over its first
/// millisecond, and still does while `btn1` is held and after it is let go. Returns the rail
/// `vcc` net it ran on.
fn reads_every_input_low(block: &str, mcu: &str, vcc: &str, host: Host) -> f64 {
    let ms = |n: u64| n * STOP_PS;
    let mut session = Session::open(netlist_with(block, host, ms(3))).unwrap();
    let cursor = session.edge_cursor();
    let ms = |n: u64| Time::from_ps(ms(n));
    let press = |session: &mut Session, at: u64, contact: Contact| {
        session
            .apply(&Input {
                part: Name::new("btn1").unwrap(),
                at: ms(at),
                setting: Setting::Contact(contact),
            })
            .unwrap();
    };
    session.advance_to(ms(1));
    let read = readings(&session, mcu);
    assert!(read.len() > 20, "{block}: {read:?}");
    let high: Vec<_> = read.iter().filter(|(_, l)| *l == Level::High).collect();
    assert!(
        high.is_empty(),
        "{block} {host:?}: high on a dead chip: {high:?}"
    );
    press(&mut session, 1, Contact::Closed);
    session.advance_to(ms(2));
    assert_eq!(readings(&session, mcu), read, "{block} {host:?}: btn1 held");
    press(&mut session, 2, Contact::Open);
    session.advance_to(ms(3));
    assert!(session.fault().is_none(), "{block}: {:?}", session.fault());
    assert_eq!(
        readings(&session, mcu),
        read,
        "{block} {host:?}: btn1 let go"
    );
    let (changes, _) = session.edges_since(cursor).unwrap();
    let signals = session.signals();
    let changed: Vec<_> = changes
        .iter()
        .map(|change| signals[change.signal].to_string())
        .filter(|signal| signal.starts_with(&format!("#{mcu}.")))
        .collect();
    assert!(changed.is_empty(), "{block} {host:?}: {changed:?}");
    session
        .probe()
        .get(&format!("#net.{vcc}").parse::<Ref>().unwrap())
        .unwrap_or_else(|| panic!("{block}: no #net.{vcc}"))
        .get()
}

#[test]
fn an_unplugged_uno_block_reads_every_input_low() {
    reads_every_input_low(
        "blocks/uno-button-led",
        "uno__mcu",
        "uno__5V",
        Host::Unplugged,
    );
}

#[test]
fn an_unplugged_nano_block_reads_every_input_low() {
    reads_every_input_low(
        "blocks/nano-button-led",
        "nano__mcu",
        "nano__5V",
        Host::Unplugged,
    );
}

/// A rail a microvolt under ground, at it, or a microvolt over it reads the same: every input
/// low.
#[test]
fn a_rail_at_or_near_zero_reads_every_input_low() {
    for volts in [-1e-6, 0.0, 1e-6] {
        let net = "uno__5V";
        let rail = reads_every_input_low(
            "blocks/uno-button-led",
            "uno__mcu",
            net,
            Host::Rail { net, volts },
        );
        assert!(
            (rail - volts).abs() < 1e-12,
            "{volts} V held: rail at {rail} V"
        );
    }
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
