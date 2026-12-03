//! `packages/engine/tests/circuits/atmega-dht22`: a Nano reads a `dht22` on D2 every 2 s and
//! prints the read's number, the temperature and the humidity. The world steps from 23.4 C and
//! 61.7 %RH to -10.1 C and 40 %RH at 3 s. A read sends what the sensor measured as the read
//! before it ended, so the step shows on the third read. AREF sits on 5V, so no net floats.

use orbe_engine::blob::Blobs;
use orbe_engine::diagnostic::{Diagnostic, ProtocolRule};
use orbe_engine::name::{Name, Ref};
use orbe_engine::netlist::Contact;
use orbe_engine::timestamp::Timestamp;
use orbe_engine::{Input, SerialCursor, Session, Setting, Status};
use orbe_model::Time;

use crate::runs::common;
use common::atmega::logic_edges;
use common::{read_vcd, records, repo};

const NETLIST: &str = "packages/engine/tests/circuits/atmega-dht22/netlist.json";

const TEXT: &str = "n=1 t=23.4 h=61.7\r\nn=2 t=23.4 h=61.7\r\nn=3 t=-10.1 h=40.0\r\n";

/// Each read's five bytes: 617 and 234 tenths twice, then 400 and 101 tenths with the sign bit.
const FRAMES: [[u8; 5]; 3] = [
    [0x02, 0x69, 0x00, 0xEA, 0x55],
    [0x02, 0x69, 0x00, 0xEA, 0x55],
    [0x01, 0x90, 0x80, 0x65, 0x76],
];

const US: u64 = 1_000_000;
const MS: u64 = 1_000 * US;
const S: u64 = 1_000 * MS;

#[test]
fn the_nano_runs_dht22_hex() {
    let netlist: serde_json::Value =
        serde_json::from_slice(&std::fs::read(repo(NETLIST)).unwrap()).unwrap();
    let mcu = netlist["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["name"] == "nano__mcu")
        .unwrap();
    assert_eq!(
        records(mcu["firmware"].as_str().unwrap()),
        records(
            &std::fs::read_to_string(repo("packages/engine/tests/firmware/sketch/dht22.hex"))
                .unwrap()
        )
    );
}

/// The sketch prints the world a read before, and the line the sensor sees carries each frame:
/// a host low of at least 0.8 ms, the 80 us response, 40 bits whose high is a 1 over 48 us,
/// and the last low.
#[test]
fn the_sketch_prints_the_world_the_read_before_measured() {
    let bytes = std::fs::read(repo(NETLIST)).unwrap();
    let parsed = orbe_engine::netlist::parse(&bytes).unwrap();
    let results = orbe_engine::simulate(&parsed);
    assert!(
        results.diagnostics().is_empty(),
        "{}",
        serde_json::to_string(results.diagnostics()).unwrap()
    );
    let folder = orbe_engine::run_folder::render(
        &bytes,
        Some(&parsed),
        &results,
        orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
    );
    assert_eq!(serial_text(folder.file("traces/serial.csv").unwrap()), TEXT);

    let vcd = read_vcd(std::str::from_utf8(folder.file("traces/logic.vcd").unwrap()).unwrap());
    let edges = logic_edges(&vcd, "#dht__sensor.logic.DATA");
    let reads: Vec<&[(u64, bool)]> = edges.chunks(2 + 84).collect();
    assert_eq!(reads.len(), 3, "{edges:?}");
    for (read, frame) in reads.iter().zip(FRAMES) {
        assert_eq!(decode(read), frame);
    }
}

/// The frame of one read's edges: the host's fall and release, then the sensor's 84 edges.
fn decode(read: &[(u64, bool)]) -> [u8; 5] {
    assert_eq!(read.len(), 86, "{read:?}");
    assert!(read.iter().step_by(2).all(|&(_, high)| !high), "{read:?}");
    assert!(
        read.iter().skip(1).step_by(2).all(|&(_, high)| high),
        "{read:?}"
    );
    let spans: Vec<u64> = read.windows(2).map(|w| w[1].0 - w[0].0).collect();
    assert!(spans[0] >= 800 * US, "the host's low {}", spans[0]);
    let mut bytes = [0u8; 5];
    for bit in 0..40 {
        let high = spans[5 + 2 * bit];
        bytes[bit / 8] |= u8::from(high > 48 * US) << (7 - bit % 8);
    }
    bytes
}

fn serial_text(csv: &[u8]) -> String {
    let mut text = String::new();
    for line in std::str::from_utf8(csv).unwrap().lines().skip(1) {
        let byte: u8 = line.split(',').nth(3).unwrap().parse().unwrap();
        text.push(char::from(byte));
    }
    text
}

fn load_netlist() -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(repo(NETLIST)).unwrap()).unwrap()
}

fn part_mut<'a>(netlist: &'a mut serde_json::Value, name: &str) -> &'a mut serde_json::Value {
    netlist["parts"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["name"] == name)
        .unwrap()
}

/// Moves `dht__sensor` and its internal pull-up onto a separate supply rail `dht_vcc` driven by
/// `vdht`, and attaches the sheet's 3.3 V minimum supply rating.
fn with_dht_supply(
    mut netlist: serde_json::Value,
    stop_ps: u64,
    voltage: serde_json::Value,
) -> serde_json::Value {
    netlist["analysis"]["transient"]["stop_ps"] = stop_ps.into();
    netlist["nets"]
        .as_array_mut()
        .unwrap()
        .push("dht_vcc".into());
    {
        let sensor = part_mut(&mut netlist, "dht__sensor");
        sensor["pins"]["VCC"] = "dht_vcc".into();
        sensor["ratings"] = serde_json::json!({
            "supply_min": { "value": 3.3, "unit": "V" }
        });
    }
    part_mut(&mut netlist, "dht__pull_up")["pins"]["a"] = "dht_vcc".into();
    netlist["parts"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "vdht",
            "kind": "voltage_source",
            "pins": { "p": "dht_vcc", "n": "nano__GND" },
            "voltage": voltage,
        }));
    netlist
}

fn run_json(netlist: &serde_json::Value) -> (String, Vec<Diagnostic>) {
    let bytes = serde_json::to_vec(netlist).unwrap();
    let parsed = orbe_engine::netlist::parse(&bytes).unwrap();
    let results = orbe_engine::simulate(&parsed);
    let diagnostics = results.diagnostics().to_vec();
    let folder = orbe_engine::run_folder::render(
        &bytes,
        Some(&parsed),
        &results,
        Timestamp::from_unix_seconds(0),
    );
    let text = serial_text(folder.file("traces/serial.csv").unwrap());
    (text, diagnostics)
}

/// Below the 3.3 V minimum supply the DHT22 does not answer and the Nano firmware times out.
/// At 0 V nothing warns; at 0.552 V and 3.1 V `rating.supply_low` warns and no protocol rule
/// fires.
#[test]
fn underpowered_dht22_times_out_and_does_not_answer() {
    for (volts, expect_supply_low) in [(0.0, false), (0.552, true), (3.1, true)] {
        let netlist = with_dht_supply(
            load_netlist(),
            2_200 * MS,
            serde_json::json!({ "value": volts, "unit": "V" }),
        );
        let (text, diagnostics) = run_json(&netlist);
        assert_eq!(text, "n=1 error=timeout\r\n", "at {volts} V");
        if expect_supply_low {
            assert_eq!(diagnostics.len(), 1, "at {volts} V: {diagnostics:?}");
            assert_eq!(diagnostics[0].code(), "rating.supply_low", "at {volts} V");
            let refs: Vec<String> = diagnostics[0]
                .refs()
                .iter()
                .map(ToString::to_string)
                .collect();
            assert_eq!(refs, ["#dht__sensor.pin.VCC"], "at {volts} V");
        } else {
            assert!(
                diagnostics.is_empty(),
                "unpowered at 0 V warns nothing: {diagnostics:?}"
            );
        }
    }
}

/// A supply sag below 2.97 V resets the DHT22 so it stops answering and warns `rating.supply_low`.
/// Once supply returns to 5 V, the sensor enters a fresh 2 s warm-up (refusing reads during it
/// with `chip.protocol` rule `interval`) and answers again afterward with the fresh measurement.
#[test]
fn supply_sag_and_recovery_restarts_warm_up_before_answering() {
    let mut netlist = with_dht_supply(
        load_netlist(),
        8_200 * MS,
        serde_json::json!({
            "kind": "steps",
            "initial": { "value": 5.0, "unit": "V" },
            "events": [
                { "t_ps": 3 * S, "level": { "value": 2.0, "unit": "V" } },
                { "t_ps": 4_500 * MS, "level": { "value": 5.0, "unit": "V" } }
            ]
        }),
    );
    netlist["world"] = serde_json::json!({
        "temperature": {
            "kind": "steps",
            "initial": { "value": 23.4, "unit": "degC" },
            "events": [{ "t_ps": 3_500 * MS, "level": { "value": 12.5, "unit": "degC" } }]
        },
        "humidity": {
            "kind": "steps",
            "initial": { "value": 61.7, "unit": "%RH" },
            "events": [{ "t_ps": 3_500 * MS, "level": { "value": 42.0, "unit": "%RH" } }]
        }
    });
    let (text, diagnostics) = run_json(&netlist);
    assert_eq!(
        text,
        "n=1 t=23.4 h=61.7\r\nn=2 error=timeout\r\nn=3 error=timeout\r\nn=4 t=12.5 h=42.0\r\n"
    );
    let codes: Vec<&str> = diagnostics.iter().map(Diagnostic::code).collect();
    assert_eq!(
        codes,
        ["rating.supply_low", "chip.protocol"],
        "{diagnostics:?}"
    );
    assert!(matches!(
        &diagnostics[1],
        Diagnostic::ChipProtocol {
            rule: ProtocolRule::Interval,
            ..
        }
    ));
}

/// Cutting supply mid-reply releases `DATA` immediately so the Nano times out, and after recovery
/// plus the 2 s warm-up the sensor answers again cleanly.
#[test]
fn supply_sag_mid_reply_aborts_reply_and_recovers() {
    let netlist = with_dht_supply(
        load_netlist(),
        6_200 * MS,
        serde_json::json!({
            "kind": "steps",
            "initial": { "value": 5.0, "unit": "V" },
            "events": [
                { "t_ps": 2_003 * MS, "level": { "value": 2.0, "unit": "V" } },
                { "t_ps": 2_500 * MS, "level": { "value": 5.0, "unit": "V" } }
            ]
        }),
    );
    let (text, diagnostics) = run_json(&netlist);
    assert_eq!(
        text,
        "n=1 error=timeout\r\nn=2 error=timeout\r\nn=3 t=-10.1 h=40.0\r\n"
    );
    let codes: Vec<&str> = diagnostics.iter().map(Diagnostic::code).collect();
    assert_eq!(
        codes,
        ["rating.supply_low", "chip.protocol"],
        "{diagnostics:?}"
    );
}

/// Slow power-up and power-down RC ramps stay silent at both fine and coarse step sizes, and the
/// powered supply draw matches the sheet: 1.2 mA during warm-up, 15 uA in sleep, and 0 A when off.
#[test]
fn slow_ramps_stay_silent_and_supply_draw_matches_datasheet() {
    // 1. Clean RC ramp up (0 -> 5 V at 5 ms, tau = 2 ms) and down (at 2.5 s) at fine & coarse step.
    for max_step_ps in [200 * US, 5 * MS] {
        let ramp = serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": {
                "transient": {
                    "stop_ps": 3 * S,
                    "max_step_ps": max_step_ps,
                    "grid_ps": 10 * MS
                }
            },
            "ground": "gnd",
            "nets": ["gnd", "src", "vcc", "data"],
            "world": {
                "temperature": { "value": 25.0, "unit": "degC" },
                "humidity": { "value": 50.0, "unit": "%RH" }
            },
            "parts": [
                {
                    "name": "vsrc",
                    "kind": "voltage_source",
                    "pins": { "p": "src", "n": "gnd" },
                    "voltage": {
                        "kind": "steps",
                        "initial": { "value": 0.0, "unit": "V" },
                        "events": [
                            { "t_ps": 5 * MS, "level": { "value": 5.0, "unit": "V" } },
                            { "t_ps": 2_500 * MS, "level": { "value": 0.0, "unit": "V" } }
                        ]
                    }
                },
                {
                    "name": "r_rc",
                    "kind": "resistor",
                    "pins": { "a": "src", "b": "vcc" },
                    "resistance": { "value": 100.0, "unit": "ohm" },
                    "ratings": { "power": null }
                },
                {
                    "name": "c_rc",
                    "kind": "capacitor",
                    "pins": { "a": "vcc", "b": "gnd" },
                    "capacitance": { "value": 20e-6, "unit": "F" },
                    "initial": { "value": 0.0, "unit": "V" }
                },
                {
                    "name": "rp",
                    "kind": "resistor",
                    "pins": { "a": "vcc", "b": "data" },
                    "resistance": { "value": 10_000.0, "unit": "ohm" },
                    "ratings": { "power": null }
                },
                {
                    "name": "dht",
                    "kind": "dht22",
                    "pins": { "VCC": "vcc", "DATA": "data", "GND": "gnd" },
                    "low_resistance": { "value": 37.5, "unit": "ohm" },
                    "input_threshold": {
                        "low": { "value": 0.3, "unit": "1" },
                        "high": { "value": 0.7, "unit": "1" }
                    },
                    "ratings": { "supply_min": { "value": 3.3, "unit": "V" } }
                }
            ]
        });
        let bytes = serde_json::to_vec(&ramp).unwrap();
        let parsed = orbe_engine::netlist::parse(&bytes).unwrap();
        let results = orbe_engine::simulate(&parsed);
        assert!(
            results.diagnostics().is_empty(),
            "clean ramp at max_step {max_step_ps} ps must stay silent: {:?}",
            results.diagnostics()
        );
    }

    // 2. Measure pure DHT22 VCC current: 0 A off (2.0 V), 1.2 mA during warm-up, 15 uA in sleep.
    let draw_netlist = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": {
            "transient": {
                "stop_ps": 3_500 * MS,
                "max_step_ps": 10 * MS,
                "grid_ps": 10 * MS
            }
        },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "pull", "data"],
        "world": {
            "temperature": { "value": 25.0, "unit": "degC" },
            "humidity": { "value": 50.0, "unit": "%RH" }
        },
        "parts": [
            {
                "name": "vdht",
                "kind": "voltage_source",
                "pins": { "p": "vcc", "n": "gnd" },
                "voltage": {
                    "kind": "steps",
                    "initial": { "value": 2.0, "unit": "V" },
                    "events": [{ "t_ps": 500 * MS, "level": { "value": 5.0, "unit": "V" } }]
                }
            },
            {
                "name": "vpull",
                "kind": "voltage_source",
                "pins": { "p": "pull", "n": "gnd" },
                "voltage": { "value": 5.0, "unit": "V" }
            },
            {
                "name": "rp",
                "kind": "resistor",
                "pins": { "a": "pull", "b": "data" },
                "resistance": { "value": 10_000.0, "unit": "ohm" },
                "ratings": { "power": null }
            },
            {
                "name": "dht",
                "kind": "dht22",
                "pins": { "VCC": "vcc", "DATA": "data", "GND": "gnd" },
                "low_resistance": { "value": 37.5, "unit": "ohm" },
                "input_threshold": {
                    "low": { "value": 0.3, "unit": "1" },
                    "high": { "value": 0.7, "unit": "1" }
                }
            }
        ]
    });
    let bytes = serde_json::to_vec(&draw_netlist).unwrap();
    let mut session = Session::open_json(&bytes, &Blobs::new()).unwrap();
    let current_ref: Ref = "#vdht.i".parse().unwrap();

    // Unpowered at 2.0 V (t = 200 ms): 0 A (only the solver's 1e-12 S GMIN shunt, 2 pA).
    assert_eq!(session.advance_to(Time::from_ps(200 * MS)), Status::Running);
    let i_off = -session.probe().get(&current_ref).unwrap().get();
    assert!(i_off.abs() < 1e-11, "unpowered draw {i_off} A");

    // Powered on at 500 ms -> warming up at 1.5 s: 1.2 mA.
    assert_eq!(
        session.advance_to(Time::from_ps(1_500 * MS)),
        Status::Running
    );
    let i_warm = -session.probe().get(&current_ref).unwrap().get();
    assert!((i_warm - 1.2e-3).abs() < 1e-9, "warm-up draw {i_warm} A");

    // Warm-up ends at 2.5 s -> sleeping at 3.0 s: 15 uA.
    assert_eq!(
        session.advance_to(Time::from_ps(3_000 * MS)),
        Status::Running
    );
    let i_sleep = -session.probe().get(&current_ref).unwrap().get();
    assert!((i_sleep - 15e-6).abs() < 1e-9, "sleep draw {i_sleep} A");
}

/// A live session split across chunks and rewound mid-step by a switch toggle across a supply
/// power-up and Nano read matches the reference batch run bit for bit.
#[test]
fn split_and_rewind_session_matches_batch() {
    let grid_ps = 50 * MS;
    let stop_ps = 4_200 * MS;
    let mut base = with_dht_supply(
        load_netlist(),
        stop_ps,
        serde_json::json!({
            "kind": "steps",
            "initial": { "value": 0.0, "unit": "V" },
            "events": [{ "t_ps": 1_200 * MS, "level": { "value": 5.0, "unit": "V" } }]
        }),
    );
    base["analysis"]["transient"]["grid_ps"] = grid_ps.into();
    base["nets"].as_array_mut().unwrap().push("load".into());
    base["parts"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "rload",
            "kind": "resistor",
            "pins": { "a": "load", "b": "nano__GND" },
            "resistance": { "value": 1_000.0, "unit": "ohm" },
            "ratings": { "power": null }
        }));

    let mut live_json = base.clone();
    live_json["parts"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "sw1",
            "kind": "switch",
            "pins": { "a": "nano__5V", "b": "load" },
            "on_resistance": { "value": 100.0, "unit": "ohm" },
            "off_resistance": { "value": 1e9, "unit": "ohm" },
            "initial": "open",
            "events": [],
            "bounce": null
        }));
    let live_bytes = serde_json::to_vec(&live_json).unwrap();
    let mut session = Session::open_json(&live_bytes, &Blobs::new()).unwrap();
    for split_ms in [500, 1_500, 2_500, 3_500] {
        assert_eq!(
            session.advance_to(Time::from_ps(split_ms * MS)),
            Status::Running
        );
    }
    let next_at = session.next_at().expect("session mid-step before stop");
    let toggle_at = (session.now().as_ps() + next_at.as_ps()) / 2;
    assert!(toggle_at > session.now().as_ps() && toggle_at < next_at.as_ps());
    assert_eq!(
        session.advance_to(Time::from_ps(toggle_at)),
        Status::Running
    );
    session
        .apply(&Input {
            part: Name::new("sw1").unwrap(),
            at: Time::from_ps(toggle_at),
            setting: Setting::Contact(Contact::Closed),
        })
        .unwrap();

    let mut batch_json = base;
    batch_json["parts"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "sw1",
            "kind": "switch",
            "pins": { "a": "nano__5V", "b": "load" },
            "on_resistance": { "value": 100.0, "unit": "ohm" },
            "off_resistance": { "value": 1e9, "unit": "ohm" },
            "initial": "open",
            "events": [{ "t_ps": toggle_at, "state": "closed" }],
            "bounce": null
        }));
    let batch_bytes = serde_json::to_vec(&batch_json).unwrap();
    let batch_parsed = orbe_engine::netlist::parse(&batch_bytes).unwrap();
    let batch_results = orbe_engine::simulate(&batch_parsed);
    let batch_trace = batch_results.trace().unwrap();
    let columns = batch_trace.columns().to_vec();
    let batch_folder = orbe_engine::run_folder::render(
        &batch_bytes,
        Some(&batch_parsed),
        &batch_results,
        Timestamp::from_unix_seconds(0),
    );

    for row in 0..batch_trace.rows() {
        let at = (row as u64) * grid_ps;
        if at <= toggle_at {
            continue;
        }
        let status = session.advance_to(Time::from_ps(at));
        assert_ne!(status, Status::Faulted, "at {at} ps");
        let probe = session.probe();
        for (k, col) in columns.iter().enumerate() {
            assert_eq!(
                probe.get(col).unwrap().get().to_bits(),
                batch_trace.column(k)[row].to_bits(),
                "column {col} at row {row} ({at} ps)"
            );
        }
    }
    assert_eq!(session.status(), Status::Stopped);
    assert_eq!(session.diagnostics(), batch_results.diagnostics());

    let (bytes, _) = session.serial_since(SerialCursor::from(0)).unwrap();
    let live_serial: String = bytes.iter().map(|b| char::from(b.byte)).collect();
    let batch_serial = serial_text(batch_folder.file("traces/serial.csv").unwrap());
    assert_eq!(live_serial, batch_serial);
    // Power-on at 1.2 s -> read 1 at ~2 s (inside warm-up) times out; warm-up ends at 3.2 s
    // (after the 3 s world step), so read 2 at ~4 s returns -10.1 C and 40.0 %RH.
    assert_eq!(batch_serial, "n=1 error=timeout\r\nn=2 t=-10.1 h=40.0\r\n");
}
