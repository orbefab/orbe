//! `packages/engine/tests/circuits/atmega-cst816`: an ATmega328P at 3.3 V and 8 MHz reads a `cst816` over the TWI and
//! prints the finger count and the point. The touches sit on the part, and a session that
//! applies the same points live reads what a batch run of the example writes.

use std::path::PathBuf;
use std::process::Command;

use orbe_model::{Time, Value};

use crate::runs::common;
use common::atmega::logic_edges;
use common::{read_vcd, repo};
use orbe_engine::name::Name;
use orbe_engine::run_folder::RunFolder;
use orbe_engine::timestamp::Timestamp;
use orbe_engine::{DeviceEvent, EdgeCursor, Input, Session, Setting, Status};

const TEXT: &str = "1 291 69\r\n1 16 32\r\n";

/// A point's `x`, `y` and `down`.
type Point = (i64, i64, bool);

const FIRST: Point = (291, 69, true);
const SECOND: Point = (16, 32, true);

const FIRST_AT: u64 = 20_000_000_000;
const SECOND_AT: u64 = 41_000_000_000;
const INT_PULSE_PS: u64 = 100_000_000;

#[test]
fn the_chip_runs_cst816_hex_at_8_mhz() {
    let path = repo("packages/engine/tests/circuits/atmega-cst816/netlist.json");
    let netlist: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let chip = netlist["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["name"] == "u1")
        .unwrap();
    assert_eq!(chip["clock_hz"]["value"], 8_000_000);
    assert_eq!(
        common::records(chip["firmware"].as_str().unwrap()),
        common::records(
            &std::fs::read_to_string(repo("packages/engine/tests/firmware/sketch/cst816.hex"))
                .unwrap()
        )
    );
}

#[test]
fn the_sketch_prints_the_points_and_the_decoder_agrees() {
    let folder = render_on_edges(&example_bytes());
    assert_eq!(serial_text(folder.file("traces/serial.csv").unwrap()), TEXT);
    assert_eq!(
        phases(folder.file("traces/i2c.csv").unwrap()),
        read_phases()
    );
    let vcd = read_vcd(std::str::from_utf8(folder.file("traces/logic.vcd").unwrap()).unwrap());
    let int = logic_edges(&vcd, "#u2.logic.INT");
    assert_eq!(
        int,
        vec![
            (FIRST_AT + 1, false),
            (FIRST_AT + 1 + INT_PULSE_PS, true),
            (SECOND_AT + 1, false),
            (SECOND_AT + 1 + INT_PULSE_PS, true),
        ]
    );
    let dir = scratch_dir();
    let _ = std::fs::remove_dir_all(&dir);
    folder.write(&dir).unwrap();
    let output = Command::new("uv")
        .args(["run", "packages/engine/scripts/i2c_decode.py"])
        .arg(&dir)
        .current_dir(repo("."))
        .output()
        .expect("uv run packages/engine/scripts/i2c_decode.py: uv is not installed");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{text}");
    assert!(text.contains("22 of 22 rows match"), "{text}");
}

/// The example's bus meets the build's checks, so it runs as records and moves no edge on
/// `SCL` or `SDA`, and the master's phases, the target's touches and the serial text are those
/// of the same bus on its edges, to the picosecond.
#[test]
fn the_example_as_records_reads_what_its_edges_read() {
    let records = render_example();
    let edges = render_on_edges(&example_bytes());
    for file in ["traces/i2c.csv", "traces/serial.csv"] {
        assert_eq!(records.file(file), edges.file(file), "{file}");
    }
    let vcd = |folder: &RunFolder| {
        read_vcd(std::str::from_utf8(folder.file("traces/logic.vcd").unwrap()).unwrap())
    };
    let (records_vcd, edges_vcd) = (vcd(&records), vcd(&edges));
    for pin in ["#u2.logic.INT", "#u1.logic.PD2"] {
        assert_eq!(
            logic_edges(&records_vcd, pin),
            logic_edges(&edges_vcd, pin),
            "{pin}"
        );
    }
    for pin in ["#u1.logic.PC5", "#u1.logic.PC4"] {
        assert!(logic_edges(&records_vcd, pin).len() <= 1, "{pin}");
    }
    // Each record ends where a target acts, at a write's 8th SCL rise, a read's first SCL fall,
    // the master's ACK or NACK rise and the STOP's SDA rise, and carries the target's ACK or the
    // byte it read out: the two touches' points.
    let link = std::str::from_utf8(records.file("traces/link.csv").unwrap()).unwrap();
    let ops: Vec<&str> = (link.lines().skip(1))
        .map(|row| row.split(',').nth(6).unwrap())
        .collect();
    let first = [
        "S W2a+", "W02+", "S W2b+", "R01", "A", "R01", "A", "R23", "A", "R00", "A", "R45", "N", "P",
    ];
    let second = [
        "S W2a+", "W02+", "S W2b+", "R01", "A", "R00", "A", "R10", "A", "R00", "A", "R20", "N", "P",
    ];
    assert_eq!(ops, [first, second].concat(), "{link}");
}

/// The example with its touches taken off, opened, and the same two points applied live, reads
/// the logic edges and the serial rows a batch run of the example writes.
#[test]
fn a_session_touch_reads_as_a_batch_run_of_the_example() {
    let mut json: serde_json::Value = serde_json::from_slice(
        &std::fs::read(repo(
            "packages/engine/tests/circuits/atmega-cst816/netlist.json",
        ))
        .unwrap(),
    )
    .unwrap();
    let parts = json["parts"].as_array_mut().unwrap();
    let chip = parts.iter_mut().find(|part| part["name"] == "u2").unwrap();
    chip.as_object_mut().unwrap().remove("touches");
    let bytes = serde_json::to_vec(&json).unwrap();
    let mut session = Session::open(orbe_engine::netlist::parse(&bytes).unwrap()).unwrap();
    let part = Name::new("u2").unwrap();
    let first = session
        .apply(&touch(&part, FIRST_AT, FIRST))
        .expect("the first point lands");
    let second = session
        .apply(&touch(&part, SECOND_AT, SECOND))
        .expect("the second point lands");
    assert_eq!(first.at, Time::from_ps(FIRST_AT));
    assert_eq!(second.at, Time::from_ps(SECOND_AT));
    assert_eq!(session.advance_to(Time::from_ps(u64::MAX)), Status::Stopped);
    let example = std::fs::read(repo(
        "packages/engine/tests/circuits/atmega-cst816/netlist.json",
    ))
    .unwrap();
    let results = orbe_engine::simulate(&orbe_engine::netlist::parse(&example).unwrap());
    let (edges, _) = session.edges_since(EdgeCursor::default()).unwrap();
    assert_eq!(edges, results.trace().unwrap().logic().unwrap().changes());
    let folder = render_example();
    assert_eq!(common::serial_rows(&session), common::csv_rows(&folder));
    assert_eq!(serial_text(folder.file("traces/serial.csv").unwrap()), TEXT);
}

fn touch(part: &Name, at: u64, (x, y, down): Point) -> Input {
    Input {
        part: part.clone(),
        at: Time::from_ps(at),
        setting: Setting::Event(DeviceEvent {
            name: "touch".into(),
            fields: vec![
                ("x".into(), Value::Int(x)),
                ("y".into(), Value::Int(y)),
                ("down".into(), Value::Bool(down)),
            ],
        }),
    }
}

#[test]
fn a_20_mhz_twi_reads_the_chip_id_and_nacks() {
    let folder = render_on_edges(&fast_bytes());
    assert!(
        folder.file("diagnostics.json").unwrap() == b"[]\n",
        "{}",
        std::str::from_utf8(folder.file("diagnostics.json").unwrap()).unwrap()
    );
    assert_eq!(
        phases(folder.file("traces/i2c.csv").unwrap()),
        chip_id_read()
    );
    let vcd = read_vcd(std::str::from_utf8(folder.file("traces/logic.vcd").unwrap()).unwrap());
    for (scl_name, sda_name) in [
        ("#u1.logic.PC5", "#u1.logic.PC4"),
        ("#u2.logic.SCL", "#u2.logic.SDA"),
    ] {
        let moves =
            sda_levels_while_scl_high(&logic_edges(&vcd, scl_name), &logic_edges(&vcd, sda_name));
        assert_eq!(
            moves,
            vec![false, false, true],
            "{sda_name} moved while SCL was high outside the start, the repeated start and the stop"
        );
    }
    let dir = scratch_dir().with_file_name("cst816-fast-check");
    let _ = std::fs::remove_dir_all(&dir);
    folder.write(&dir).unwrap();
    let output = Command::new("uv")
        .args(["run", "packages/engine/scripts/i2c_decode.py"])
        .arg(&dir)
        .current_dir(repo("."))
        .output()
        .expect("uv run packages/engine/scripts/i2c_decode.py: uv is not installed");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{text}");
    assert!(text.contains("7 of 7 rows match"), "{text}");
}

/// The fast fixture's 20 MHz TWI clocks its bus at 1.25 MHz, past every I2C mode, and runs as
/// records, since each SCL low outlasts the target's data hold. It reads and warns what its
/// edges do.
#[test]
fn a_20_mhz_twi_as_records_reads_what_its_edges_read() {
    let records = render_bytes(&fast_bytes());
    let edges = render_on_edges(&fast_bytes());
    assert!(ran_as_records(&records));
    assert_eq!(records.file("diagnostics.json").unwrap(), b"[]\n");
    assert_eq!(records.file("traces/i2c.csv"), edges.file("traces/i2c.csv"));
}

/// The TWI's fastest SCL low is 9 CPU cycles. At 29 MHz that is 310 ns, longer than the 300 ns
/// the target holds SDA after SCL falls, so the bus runs as records and reads what its edges
/// read. At 30 MHz it is the 300 ns itself, and on its edges the master samples the target's ACK
/// as it releases it, a NACK. At 31 MHz it is 290 ns, and the target moves SDA while SCL is high.
/// Records have no model of either, so those runs end at the transfer's start.
#[test]
fn the_records_bound_is_the_targets_data_hold() {
    let records = render_bytes(&at_clock(&fast_bytes(), 29_000_000));
    let edges = render_on_edges(&at_clock(&fast_bytes(), 29_000_000));
    assert!(ran_as_records(&records));
    assert_eq!(
        records.file("diagnostics.json"),
        edges.file("diagnostics.json")
    );
    assert_eq!(records.file("traces/i2c.csv"), edges.file("traces/i2c.csv"));
    for hz in [30_000_000, 31_000_000] {
        let found = diagnostics(&render_bytes(&at_clock(&fast_bytes(), hz)));
        assert_eq!(found.len(), 1, "{hz} Hz {found:?}");
        assert_eq!(found[0]["code"], "chip.unsupported_setting");
        assert_eq!(found[0]["data"]["peripheral"], "TWI");
        assert_eq!(found[0]["data"]["setting"], "records_clock");
    }
    let at_30 = render_on_edges(&at_clock(&fast_bytes(), 30_000_000));
    assert_eq!(
        phases(at_30.file("traces/i2c.csv").unwrap())[2],
        ("data".into(), [None, Some(0), Some(0xA7), Some(0)])
    );
    let at_31 = diagnostics(&render_on_edges(&at_clock(&fast_bytes(), 31_000_000)));
    assert!(
        at_31
            .iter()
            .any(|item| item["data"]["rule"] == "sda_while_scl_high"),
        "{at_31:?}"
    );
}

#[test]
fn sda_while_scl_high_reaches_diagnostics_json() {
    let folder = render_on_edges(&at_clock(&fast_bytes(), 40_000_000));
    let found: Vec<serde_json::Value> =
        serde_json::from_slice(folder.file("diagnostics.json").unwrap()).unwrap();
    let rule = found
        .iter()
        .find(|item| item["data"]["rule"] == "sda_while_scl_high")
        .expect("sda_while_scl_high is in diagnostics.json");
    assert_eq!(rule["code"], "chip.protocol");
    assert_eq!(rule["refs"], serde_json::json!(["#u2"]));
    let t_ps = rule["t_ps"].as_u64().unwrap();
    assert_eq!(
        rule["message"],
        format!(
            "#u2 left SDA unmoved because SCL was high at {t_ps} ps, breaking rule sda_while_scl_high, the first time"
        )
    );
}

fn chip_id_read() -> Vec<(String, [Option<u8>; 4])> {
    let none = [None; 4];
    let row = |phase: &str, cells: [Option<u8>; 4]| (phase.to_string(), cells);
    vec![
        row("start", none),
        row("address", [Some(0x15), Some(0), None, Some(1)]),
        row("data", [None, Some(0), Some(0xA7), Some(1)]),
        row("repeated_start", none),
        row("address", [Some(0x15), Some(1), None, Some(1)]),
        row("data", [None, Some(1), Some(0xB4), Some(0)]),
        row("stop", none),
    ]
}

fn sda_levels_while_scl_high(scl: &[(u64, bool)], sda: &[(u64, bool)]) -> Vec<bool> {
    let before_first_edge = scl.first().is_none_or(|&(_, high)| !high);
    let scl_high_at = |t: u64| match scl.iter().rfind(|&&(at, _)| at <= t) {
        Some(&(_, high)) => high,
        None => before_first_edge,
    };
    sda.iter()
        .filter(|&&(t, _)| scl_high_at(t))
        .map(|&(_, level)| level)
        .collect()
}

fn example_bytes() -> Vec<u8> {
    std::fs::read(repo(
        "packages/engine/tests/circuits/atmega-cst816/netlist.json",
    ))
    .unwrap()
}

fn fast_bytes() -> Vec<u8> {
    std::fs::read(repo(
        "packages/engine/tests/circuit/fixtures/i2c-cst816-fast/netlist.json",
    ))
    .unwrap()
}

fn at_clock(bytes: &[u8], hz: u64) -> Vec<u8> {
    let mut json: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    json["parts"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["name"] == "u1")
        .unwrap()["clock_hz"]["value"] = serde_json::json!(hz);
    serde_json::to_vec(&json).unwrap()
}

/// The run of `bytes` with a 1 Gohm resistor from `SCL` to ground. A bus with a pull-down does
/// not run as records, so this one runs on its edges, and the resistor moves its levels by
/// microvolts.
fn render_on_edges(bytes: &[u8]) -> RunFolder {
    let folder = render_with_keeper(bytes);
    assert!(!ran_as_records(&folder), "the bus ran as records");
    folder
}

/// Whether the TWI sent records, which it does only when its bus runs as records, and then
/// `SCL` moves no more than once.
fn ran_as_records(folder: &RunFolder) -> bool {
    let link = folder
        .file("traces/link.csv")
        .map(|csv| String::from_utf8(csv.to_vec()).unwrap())
        .unwrap_or_default();
    let records = link.lines().any(|row| row.contains(",i2c,"));
    let vcd = read_vcd(std::str::from_utf8(folder.file("traces/logic.vcd").unwrap()).unwrap());
    let scl = logic_edges(&vcd, "#u1.logic.PC5").len();
    assert_eq!(records, scl <= 1, "{scl} SCL edges, link.csv {link}");
    records
}

fn diagnostics(folder: &RunFolder) -> Vec<serde_json::Value> {
    serde_json::from_slice(folder.file("diagnostics.json").unwrap()).unwrap()
}

fn render_with_keeper(bytes: &[u8]) -> RunFolder {
    let mut json: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    json["parts"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "rkeep",
            "kind": "resistor",
            "pins": {"a": "pc5", "b": "gnd"},
            "resistance": {"value": 1e9, "unit": "ohm"},
            "ratings": {"power": null}
        }));
    render_bytes(&serde_json::to_vec(&json).unwrap())
}

fn render_bytes(bytes: &[u8]) -> RunFolder {
    let parsed = orbe_engine::netlist::parse(bytes).unwrap();
    let results = orbe_engine::simulate(&parsed);
    orbe_engine::run_folder::render(
        bytes,
        Some(&parsed),
        &results,
        Timestamp::from_unix_seconds(0),
    )
}

fn render_example() -> RunFolder {
    let bytes = example_bytes();
    let parsed = orbe_engine::netlist::parse(&bytes).unwrap();
    let results = orbe_engine::simulate(&parsed);
    assert!(
        results.diagnostics().is_empty(),
        "{}",
        serde_json::to_string(results.diagnostics()).unwrap()
    );
    orbe_engine::run_folder::render(
        &bytes,
        Some(&parsed),
        &results,
        Timestamp::from_unix_seconds(0),
    )
}

fn scratch_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target"))
        .join("cst816-check")
}

fn serial_text(csv: &[u8]) -> String {
    let mut text = String::new();
    for line in std::str::from_utf8(csv).unwrap().lines().skip(1) {
        let byte: u8 = line.split(',').nth(3).unwrap().parse().unwrap();
        text.push(char::from(byte));
    }
    text
}

/// `(phase, address, read, byte, ack)` of every row.
fn phases(csv: &[u8]) -> Vec<(String, [Option<u8>; 4])> {
    let mut lines = std::str::from_utf8(csv).unwrap().lines();
    assert_eq!(lines.next(), Some("t_ps,part,phase,address,read,byte,ack"));
    lines
        .map(|line| {
            let cell: Vec<&str> = line.split(',').collect();
            assert_eq!(cell.len(), 7, "{line}");
            let number = |k: usize| (!cell[k].is_empty()).then(|| cell[k].parse().unwrap());
            (
                cell[2].to_string(),
                [number(3), number(4), number(5), number(6)],
            )
        })
        .collect()
}

fn read_phases() -> Vec<(String, [Option<u8>; 4])> {
    let none = [None; 4];
    let row = |phase: &str, cells: [Option<u8>; 4]| (phase.to_string(), cells);
    let mut out = Vec::new();
    for (fingers, x_high, x_low, y_high, y_low) in [(1, 1, 35, 0, 69), (1, 0, 16, 0, 32)] {
        out.push(row("start", none));
        out.push(row("address", [Some(0x15), Some(0), None, Some(1)]));
        out.push(row("data", [None, Some(0), Some(0x02), Some(1)]));
        out.push(row("repeated_start", none));
        out.push(row("address", [Some(0x15), Some(1), None, Some(1)]));
        out.push(row("data", [None, Some(1), Some(fingers), Some(1)]));
        out.push(row("data", [None, Some(1), Some(x_high), Some(1)]));
        out.push(row("data", [None, Some(1), Some(x_low), Some(1)]));
        out.push(row("data", [None, Some(1), Some(y_high), Some(1)]));
        out.push(row("data", [None, Some(1), Some(y_low), Some(0)]));
        out.push(row("stop", none));
    }
    out
}
