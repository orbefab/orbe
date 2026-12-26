//! A `detent_knob` on an ESP32-S3, with contact `A`, the kind's clockwise contact, on GPIO2 and
//! `B` on GPIO1, each pulled up by 10 kohm to 3V3. The netlist is
//! `packages/engine/tests/circuits/esp32s3-encoder` with its two switches replaced by the knob,
//! so the S3 runs that example's app, which counts each line's falls with an interrupt and with
//! a 3 ms poll. A turn clockwise pulls GPIO2 low for the low time each detent, a turn back pulls
//! GPIO1 low, the app counts both, and a session that turns the knob live in chunks reads what a
//! batch run of the same turns writes.

use crate::runs::common;
use common::examples::blobs;
use orbe_engine::blob::Blobs;
use orbe_engine::logic::{Change, Level};
use orbe_engine::run_folder::RunFolder;
use orbe_engine::timestamp::Timestamp;

const MS: u64 = 1_000_000_000;

/// 80 ms closed in a 130 ms detent: 50 ms open, then 80 ms closed.
const LOW_PS: u64 = 80 * MS;
const DETENT_PS: u64 = 130 * MS;

/// Three detents clockwise, two back, then one clockwise again, as `(t_ps, detents)`. The app
/// prints `encoder ready` before 200 ms.
const TURNS: [(u64, f64); 3] = [(200 * MS, 3.0), (700 * MS, 1.0), (1000 * MS, 2.0)];

/// Where each contact closes in [`TURNS`], as (contact, close time), with `a` for GPIO2.
const CLOSES: [(char, u64); 6] = [
    ('a', 250 * MS),
    ('a', 380 * MS),
    ('a', 510 * MS),
    ('b', 750 * MS),
    ('b', 880 * MS),
    ('a', 1050 * MS),
];

fn example() -> std::path::PathBuf {
    common::repo("packages/engine/tests/circuits/esp32s3-encoder")
}

/// The encoder example with its switches replaced by the knob, which turns to `turns`.
fn netlist(turns: &[(u64, f64)]) -> Vec<u8> {
    let json = std::fs::read(example().join("netlist.json")).unwrap();
    let mut doc: serde_json::Value = serde_json::from_slice(&json).unwrap();
    let parts = doc["parts"].as_array_mut().unwrap();
    parts.retain(|part| part["name"] != "sw_a" && part["name"] != "sw_b");
    let events: Vec<serde_json::Value> = turns
        .iter()
        .map(|&(t_ps, detents)| {
            serde_json::json!({ "t_ps": t_ps, "level": { "value": detents, "unit": "1" } })
        })
        .collect();
    parts.push(serde_json::json!({
        "name": "knob",
        "kind": "detent_knob",
        "pins": { "A": "ec_a", "B": "ec_b", "C": "gnd" },
        "detents": {
            "kind": "steps",
            "initial": { "value": 0.0, "unit": "1" },
            "events": events
        },
        "low_time": { "value": LOW_PS, "unit": "ps" },
        "detent_time": { "value": DETENT_PS, "unit": "ps" },
        "on_resistance": { "value": 0.1, "unit": "ohm" }
    }));
    serde_json::to_vec(&doc).unwrap()
}

fn example_blobs() -> Blobs {
    blobs(&example())
}

fn stamp() -> Timestamp {
    Timestamp::from_unix_seconds(0)
}

/// The app's console, from `serial.csv`'s USB-Serial-JTAG rows.
fn console(folder: &RunFolder) -> String {
    let csv = std::str::from_utf8(folder.file("traces/serial.csv").unwrap()).unwrap();
    csv.lines()
        .skip(1)
        .filter(|row| row.split(',').nth(2) == Some("USB_SERIAL_JTAG"))
        .map(|row| char::from(row.rsplit(',').next().unwrap().parse::<u8>().unwrap()))
        .collect()
}

/// The counts each `edge` or `poll` line prints, and the edge lines' `esp_timer` microseconds.
fn counts(console: &str, kind: &str) -> Vec<(u32, u32, Option<u64>)> {
    console
        .lines()
        .filter_map(|line| line.strip_prefix(kind))
        .map(|rest| {
            let mut a = None;
            let mut b = None;
            let mut t = None;
            for field in rest.split_whitespace() {
                let (key, value) = field.split_once('=').unwrap();
                match key {
                    "a" => a = Some(value.parse().unwrap()),
                    "b" => b = Some(value.parse().unwrap()),
                    "t" => t = Some(value.parse().unwrap()),
                    other => panic!("{other} in {rest}"),
                }
            }
            (a.unwrap(), b.unwrap(), t)
        })
        .collect()
}

/// The changes of the logic signal `name` among `signals`.
fn changes_of(signals: &[String], changes: &[Change], name: &str) -> Vec<(u64, Level)> {
    let index = signals
        .iter()
        .position(|signal| signal == name)
        .unwrap_or_else(|| panic!("no {name} in {signals:?}"));
    changes
        .iter()
        .filter(|change| change.signal == index)
        .map(|change| (change.at.as_ps(), change.level))
        .collect()
}

/// Each line low from a close to that close plus the low time, and high otherwise.
fn lows(contact: char) -> Vec<(u64, Level)> {
    CLOSES
        .iter()
        .filter(|&&(c, _)| c == contact)
        .flat_map(|&(_, at)| [(at, Level::Low), (at + LOW_PS, Level::High)])
        .collect()
}

#[test]
fn each_detent_pulls_its_line_low_for_the_low_time_and_the_app_counts_both_ways() {
    let json = netlist(&TURNS);
    let done = orbe_engine::run_with(&json, &example_blobs(), stamp());
    assert!(
        done.results.diagnostics().is_empty(),
        "{}",
        serde_json::to_string(done.results.diagnostics()).unwrap()
    );

    // The pins the contacts pull read low from each close for the low time, at the knob's
    // times: GPIO2, on `A`, for each detent clockwise and GPIO1, on `B`, for each detent back.
    let logic = done.results.trace().unwrap().logic().unwrap();
    let signals: Vec<String> = logic.signals().iter().map(ToString::to_string).collect();
    for (gpio, contact) in [("GPIO2", 'a'), ("GPIO1", 'b')] {
        assert_eq!(
            changes_of(&signals, logic.changes(), &format!("#u1.logic.{gpio}")),
            lows(contact),
            "{gpio}"
        );
    }

    // One `edge` line a close, each with the counts so far, and the same counts polled.
    let console = console(&done.folder);
    let ready = console
        .lines()
        .position(|line| line.trim_end() == "encoder ready");
    let first_edge = console.lines().position(|line| line.starts_with("edge "));
    assert!(ready.is_some() && ready < first_edge, "{console}");
    let mut want = Vec::new();
    let (mut a, mut b) = (0, 0);
    for &(contact, _) in &CLOSES {
        match contact {
            'a' => a += 1,
            _ => b += 1,
        }
        want.push((a, b));
    }
    let edges = counts(&console, "edge ");
    let polls = counts(&console, "poll ");
    let pairs = |lines: &[(u32, u32, Option<u64>)]| -> Vec<(u32, u32)> {
        lines.iter().map(|&(a, b, _)| (a, b)).collect()
    };
    assert_eq!(pairs(&edges), want, "{console}");
    assert_eq!(pairs(&polls), want, "{console}");
    // The interrupt takes `esp_timer` within a few microseconds of each fall, so the times
    // between two edges are the times between their closes.
    let times: Vec<u64> = edges.iter().map(|&(_, _, t)| t.unwrap()).collect();
    for (k, pair) in times.windows(2).enumerate() {
        let between = (CLOSES[k + 1].1 - CLOSES[k].1) / 1_000_000;
        assert!(
            (pair[1] - pair[0]).abs_diff(between) <= 20,
            "edges {k} and {}: {} us apart, closes {between} us",
            k + 1,
            pair[1] - pair[0]
        );
    }
}
