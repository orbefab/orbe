//! An ATmega328P and two SD cards on its SPI bus, each with a chip select. The sketch
//! `packages/engine/tests/firmware/sketch/sd_card/sd_card.ino` writes a block to each in turn,
//! reads it back and prints how that went.

use orbe_engine::diagnostic::{Diagnostic, ProtocolRule};
use orbe_engine::finite::Finite;
use orbe_engine::name::Name;
use orbe_engine::netlist;
use orbe_engine::run_folder::{RunFolder, render};
use orbe_engine::timestamp::Timestamp;
use orbe_engine::{Input, SerialCursor, Session, Setting, Status};
use orbe_model::Time;
use serde_json::{Value, json};

use crate::runs::common::repo;

const MS: u64 = 1_000_000_000;

fn volts(value: f64) -> Value {
    json!({ "value": value, "unit": "V" })
}

/// `sd10` and `sd9`, named after the pin the sketch selects each with.
fn card(pin: u8, supply: &str) -> Value {
    let stage = json!({ "value": 50.0, "unit": "ohm" });
    json!({
        "name": format!("sd{pin}"),
        "kind": "sd_card",
        "pins": { "VCC": supply, "GND": "gnd", "CS": format!("pb{}", pin - 8), "SCLK": "pb5",
                  "DI": "pb3", "DO": "pb4" },
        "output": { "high_drop": volts(0.0), "high_resistance": stage,
                    "low_drop": volts(0.0), "low_resistance": stage },
        "input_threshold": { "low": { "value": 0.25, "unit": "1" },
                             "high": { "value": 0.625, "unit": "1" } },
        "blocks": 1024,
        "ratings": { "supply_min": volts(2.7) }
    })
}

/// Keeps the edges on the bus.
fn capacitor_on_sck() -> Value {
    json!({ "name": "csck", "kind": "capacitor", "pins": { "a": "pb5", "b": "gnd" },
            "capacitance": { "value": 1e-13, "unit": "F" }, "initial": null })
}

fn source(name: &str, net: &str, voltage: Value) -> Value {
    json!({ "name": name, "kind": "voltage_source", "pins": { "p": net, "n": "gnd" },
            "voltage": voltage })
}

/// The chip on 5 V with the sketch, and `parts`.
fn board(stop_ms: u64, parts: Vec<Value>) -> Vec<u8> {
    let path = "packages/engine/tests/circuits/atmega-ds18b20/netlist.json";
    let mut netlist: Value = serde_json::from_slice(&std::fs::read(repo(path)).unwrap()).unwrap();
    netlist["analysis"]["transient"] =
        json!({ "stop_ps": stop_ms * MS, "max_step_ps": 10 * MS, "grid_ps": 10 * MS });
    let nets = netlist["nets"].as_array_mut().unwrap();
    nets.extend(["v33", "vsd"].map(Value::from));
    let all = netlist["parts"].as_array_mut().unwrap();
    all.retain(|part| part["name"] != "s1" && part["name"] != "rpu");
    let chip = all.iter_mut().find(|part| part["name"] == "mcu").unwrap();
    let hex = repo("packages/engine/tests/firmware/sketch/sd_card.hex");
    chip["firmware"] = std::fs::read_to_string(hex).unwrap().into();
    all.push(source("v33", "v33", volts(3.3)));
    all.extend(parts);
    if !all.iter().any(|part| part["name"] == "vsd") {
        all.push(source("vsd", "vsd", volts(3.3)));
    }
    serde_json::to_vec(&netlist).unwrap()
}

fn run(json: &[u8]) -> (RunFolder, Vec<Diagnostic>) {
    let netlist = netlist::parse(json).unwrap_or_else(|errors| panic!("{errors:?}"));
    let results = orbe_engine::simulate(&netlist);
    let diagnostics = results.diagnostics().to_vec();
    let folder = render(
        json,
        Some(&netlist),
        &results,
        Timestamp::from_unix_seconds(0),
    );
    (folder, diagnostics)
}

/// Each line the sketch finished.
fn lines(folder: &RunFolder) -> Vec<String> {
    let csv = std::str::from_utf8(folder.file("traces/serial.csv").unwrap()).unwrap();
    let text: String = (csv.lines().skip(1))
        .map(|line| char::from(line.split(',').nth(3).unwrap().parse::<u8>().unwrap()))
        .collect();
    let done = text.rfind('\n').map_or("", |end| &text[..end]);
    done.lines()
        .map(|line| line.trim_end().to_string())
        .collect()
}

/// The number of each block a run wrote to a card, once its bytes are the sketch's.
fn written(folder: &RunFolder, pin: u8) -> Vec<u32> {
    let file = folder.file(&format!("traces/card-sd{pin}.blocks")).unwrap();
    let (entries, rest) = file.as_chunks::<{ 4 + 512 }>();
    assert!(rest.is_empty());
    let blocks = entries.iter().map(|entry| {
        let (block, bytes) = entry.split_first_chunk().unwrap();
        let block = u32::from_le_bytes(*block);
        for (k, &byte) in bytes.iter().enumerate() {
            let expected = (k as u32 * u32::from(pin) + block) as u8;
            assert_eq!(byte, expected, "byte {k} of block {block}");
        }
        block
    });
    blocks.collect()
}

/// Each card answers under its own chip select, and takes the time its part gives a write.
#[test]
fn two_cards_on_one_bus_each_keep_their_blocks() {
    let mut slow = card(9, "v33");
    slow["write_time"] = json!({ "value": 9 * MS, "unit": "ps" });
    let (folder, diagnostics) = run(&board(100, vec![card(10, "v33"), slow]));
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let said = lines(&folder);
    assert_eq!(said[..2], ["start 10 ok", "start 9 ok"]);
    let turns = [
        ("10 3 ok ", 4_000),
        ("9 3 ok ", 9_000),
        ("10 4 ok ", 4_000),
        ("9 4 ok ", 9_000),
    ];
    for (line, (start, write_us)) in said[2..].iter().zip(turns) {
        let busy = line
            .strip_prefix(start)
            .and_then(|us| us.parse::<u64>().ok());
        // The sketch looks each 50 us.
        let looks = write_us - 10..write_us + 80;
        assert!(busy.is_some_and(|us| looks.contains(&us)), "{said:?}");
    }
    for pin in [10, 9] {
        assert!(written(&folder, pin).starts_with(&[3, 4]), "{said:?}");
    }
}

/// The bus as records, and on the edges a capacitor on `SCK` keeps, up to the end of the first
/// write.
#[test]
fn records_and_edges_leave_the_same_card() {
    let [records, edges] = [false, true].map(|loaded| {
        let mut parts = vec![card(10, "v33")];
        if loaded {
            parts.push(capacitor_on_sck());
        }
        let (folder, diagnostics) = run(&board(33, parts));
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let link = folder.file("traces/link.csv").unwrap_or_default();
        assert_eq!(link.windows(5).any(|bytes| bytes == b",spi,"), !loaded);
        (lines(&folder), written(&folder, 10))
    });
    assert_eq!(records.0[0], "start 10 ok");
    assert_eq!(records.1, [3]);
    assert_eq!(records, edges);
}

/// A module that drives `DO` with its `CS` high keeps the other card from the sketch, on records
/// and on edges, and says so. Its own card works.
#[test]
fn a_module_that_holds_miso_keeps_the_other_card_from_answering() {
    for loaded in [false, true] {
        let mut holds = card(10, "v33");
        holds["holds_output"] = true.into();
        let mut parts = vec![holds, card(9, "v33")];
        if loaded {
            parts.push(capacitor_on_sck());
        }
        let (folder, diagnostics) = run(&board(40, parts));
        let said = lines(&folder);
        assert_eq!(said[0], "start 10 ok");
        assert!(
            said[1..].iter().all(|line| !line.starts_with("start 9 ok")),
            "{said:?}"
        );
        let rules: Vec<_> = (diagnostics.iter())
            .map(|found| match found {
                Diagnostic::ChipProtocol { part, rule, .. } => (part.to_string(), *rule),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            rules,
            [("#sd10".to_string(), ProtocolRule::MisoHeld)],
            "{loaded}"
        );
    }
}

/// Alone on its bus, such a module reads and writes as any other.
#[test]
fn a_module_that_holds_miso_works_alone() {
    let [frees, holds] = [false, true].map(|held| {
        let mut one = card(10, "v33");
        one["holds_output"] = held.into();
        let (folder, diagnostics) = run(&board(33, vec![one]));
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        (lines(&folder)[0].clone(), written(&folder, 10))
    });
    assert_eq!(frees, ("start 10 ok".to_string(), vec![3]));
    assert_eq!(holds, frees);
}

/// A card whose supply sags while it is busy keeps what the block held, warns, and says nothing
/// from there on. The other card is not disturbed.
#[test]
fn a_supply_lost_in_a_write_leaves_the_block_as_it_was() {
    let mut slow = card(10, "vsd");
    slow["write_time"] = json!({ "value": 40 * MS, "unit": "ps" });
    let sag = json!({ "kind": "steps", "initial": volts(3.3),
                      "events": [{ "t_ps": 130 * MS, "level": volts(2.0) }] });
    let parts = vec![slow, card(9, "v33"), source("vsd", "vsd", sag)];
    let (folder, diagnostics) = run(&board(200, parts));
    let said = lines(&folder);
    let codes: Vec<_> = diagnostics.iter().map(Diagnostic::code).collect();
    let lost = said.iter().find(|line| line.ends_with("differs")).unwrap();
    let block: u32 = lost.split(' ').nth(1).unwrap().parse().unwrap();
    assert_eq!(written(&folder, 10), (3..block).collect::<Vec<_>>());
    assert_eq!(codes, ["rating.supply_low"]);
    assert!(said.contains(&format!("10 {} none", block + 1)), "{said:?}");
    assert!(written(&folder, 9).contains(&(block + 1)), "{said:?}");
}

/// Pulled in a live run, a card answers nothing. Put back, it waits for a start the sketch does
/// not give it again.
#[test]
fn a_card_pulled_in_a_running_sketch_stops_answering() {
    let json = board(320, vec![card(10, "v33"), card(9, "v33")]);
    let mut session = Session::open(netlist::parse(&json).unwrap()).unwrap();
    for (at_ms, inserted) in [(100, 0.0), (240, 1.0)] {
        let at = Time::from_ps(at_ms * MS);
        assert_eq!(session.advance_to(at), Status::Running);
        let setting = Setting::Level {
            field: "inserted".into(),
            value: Finite::new(inserted).unwrap(),
        };
        let part = Name::new("sd10").unwrap();
        session.apply(&Input { part, at, setting }).unwrap();
    }
    assert_eq!(session.advance_to(Time::from_ps(300 * MS)), Status::Running);
    let (bytes, _) = session.serial_since(SerialCursor::default()).unwrap();
    let mut said = (String::new(), String::new());
    for byte in bytes {
        let before = byte.at < Time::from_ps(100 * MS);
        let text = if before { &mut said.0 } else { &mut said.1 };
        text.push(char::from(byte.byte));
    }
    let turns = |text: &str, pin: &str| -> Vec<bool> {
        (text
            .lines()
            .filter(|line| line.starts_with(pin) && line.contains(['k', 'n'])))
        .map(|line| line.contains(" ok "))
        .collect()
    };
    assert!(turns(&said.0, "10 ").iter().all(|&ok| ok), "{said:?}");
    let after = turns(&said.1, "10 ");
    assert!(after.len() > 4 && !after.contains(&true), "{said:?}");
    assert!(turns(&said.1, "9 ").iter().all(|&ok| ok), "{said:?}");
    assert!(
        session.diagnostics().is_empty(),
        "{:?}",
        session.diagnostics()
    );
}
