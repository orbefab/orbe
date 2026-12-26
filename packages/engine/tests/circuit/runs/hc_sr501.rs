//! HC-SR501 circuit tests with no microcontroller: a supply, the module, a load on `OUT` and a
//! `motion` schedule.
//!
//! - `OUT` reads the module's 3.3 V through its 1 kohm into the load, and 0 V low.
//! - Unpowered at t = 0: `OUT` stays at 0 V with motion, and nothing warns.
//! - Slow power-up and power-down ramps at a fine and a coarse step: silent, and the warm-up
//!   counts from the power-up.
//! - A supply sag below 4.05 V drops `OUT`, warns `rating.supply_low`, and warms up again on
//!   recovery.
//! - A supply above 20 V keeps the module running and warns `rating.voltage`.
//! - A session split into chunks, with `motion` set through `Session::apply`, reads the batch run
//!   with the same motion scheduled, bit for bit.

use orbe_engine::blob::Blobs;
use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::finite::Finite;
use orbe_engine::name::{Name, Ref};
use orbe_engine::timestamp::Timestamp;
use orbe_engine::{Input, Session, Setting, Status};
use orbe_model::Time;
use serde_json::{Value, json};

const MS: u64 = 1_000_000_000;
const S: u64 = 1_000 * MS;

/// 100 kohm on `OUT`: high reads 3.3 V x 100 / 101.
const LOAD_OHM: f64 = 100_000.0;
const HIGH_V: f64 = 3.3 * LOAD_OHM / (LOAD_OHM + 1_000.0);

fn pir(vcc: &str, motion: Value) -> Value {
    json!({
        "name": "pir",
        "kind": "hc_sr501",
        "pins": { "VCC": vcc, "OUT": "out", "GND": "gnd" },
        "output_high": { "value": 3.3, "unit": "V" },
        "output_resistance": { "value": 1000.0, "unit": "ohm" },
        "warmup": { "value": 2 * S, "unit": "ps" },
        "delay": { "value": 5 * S, "unit": "ps" },
        "retrigger": true,
        "motion": motion,
        "ratings": {
            "supply_min": { "value": 4.5, "unit": "V" },
            "supply_max": { "value": 20.0, "unit": "V" }
        }
    })
}

fn motion_steps(events: &[(u64, bool)]) -> Value {
    let events: Vec<Value> = events
        .iter()
        .map(|&(t_ps, on)| json!({ "t_ps": t_ps, "level": { "value": f64::from(u8::from(on)), "unit": "1" } }))
        .collect();
    json!({ "kind": "steps", "initial": { "value": 0.0, "unit": "1" }, "events": events })
}

fn source(volts: Value) -> Value {
    json!({ "name": "vsrc", "kind": "voltage_source", "pins": { "p": "vcc", "n": "gnd" }, "voltage": volts })
}

fn netlist(stop_ps: u64, max_step_ps: u64, supply: Vec<Value>, vcc: &str, motion: Value) -> Value {
    let mut parts = supply;
    parts.push(pir(vcc, motion));
    parts.push(json!({
        "name": "rload",
        "kind": "resistor",
        "pins": { "a": "out", "b": "gnd" },
        "resistance": { "value": LOAD_OHM, "unit": "ohm" },
        "ratings": { "power": null }
    }));
    let mut nets = vec!["gnd", "vcc", "out"];
    if vcc != "vcc" {
        nets.push(vcc);
    }
    json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": stop_ps, "max_step_ps": max_step_ps, "grid_ps": 100 * MS } },
        "ground": "gnd",
        "nets": nets,
        "parts": parts
    })
}

/// `OUT`'s volts at each `at`, read from a session, and the diagnostics at the end.
fn read_out(json: &Value, at: &[u64]) -> (Vec<f64>, Vec<Diagnostic>) {
    let bytes = serde_json::to_vec(json).unwrap();
    let mut session = Session::open_json(&bytes, &Blobs::new()).unwrap();
    let out: Ref = "#net.out".parse().unwrap();
    let volts = at
        .iter()
        .map(|&at| {
            let status = session.advance_to(Time::from_ps(at));
            assert_ne!(status, Status::Faulted, "at {at} ps");
            session.probe().unwrap().get(&out).unwrap().get()
        })
        .collect();
    let stop = json["analysis"]["transient"]["stop_ps"].as_u64().unwrap();
    session.advance_to(Time::from_ps(stop));
    (volts, session.diagnostics().to_vec())
}

fn high(volts: f64) -> bool {
    assert!(
        volts.abs() < 1e-6 || (volts - HIGH_V).abs() < 1e-6,
        "OUT reads {volts} V, neither low nor {HIGH_V} V"
    );
    volts > 1.0
}

fn codes(diagnostics: &[Diagnostic]) -> Vec<&str> {
    diagnostics.iter().map(Diagnostic::code).collect()
}

#[test]
fn out_follows_warm_up_motion_delay_and_block_at_the_module_s_levels() {
    let json = netlist(
        20 * S,
        100 * MS,
        vec![source(json!({ "value": 5.0, "unit": "V" }))],
        "vcc",
        motion_steps(&[(S, true), (3 * S, false), (9 * S, true), (11 * S, false)]),
    );
    // Warm-up to 2 s, high from 2 s, the motion ends at 3 s, low at 8 s, blocked to 10.5 s,
    // motion from 9 s triggers at 10.5 s, ends at 11 s, low at 16 s.
    let at = [
        1_500 * MS,
        2_100 * MS,
        7_900 * MS,
        8_100 * MS,
        10_400 * MS,
        10_600 * MS,
        15_900 * MS,
        16_100 * MS,
    ];
    let (volts, diagnostics) = read_out(&json, &at);
    let levels: Vec<bool> = volts.iter().map(|&v| high(v)).collect();
    assert_eq!(
        levels,
        [false, true, true, false, false, true, true, false],
        "{volts:?}"
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn unpowered_at_t0_drives_nothing_and_warns_nothing() {
    let json = netlist(
        5 * S,
        100 * MS,
        vec![source(json!({ "value": 0.0, "unit": "V" }))],
        "vcc",
        motion_steps(&[(S, true)]),
    );
    let (volts, diagnostics) = read_out(&json, &[500 * MS, 3 * S, 5 * S]);
    assert!(volts.iter().all(|v| v.abs() < 1e-9), "{volts:?}");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn slow_ramps_up_and_down_stay_silent_and_the_warm_up_counts_from_power_up() {
    for max_step_ps in [2 * MS, 100 * MS] {
        // 0 V to 5 V at 1 s through 10 kohm onto 10 uF, a 100 ms time constant, and back at 6 s.
        let supply = vec![
            json!({
                "name": "vsrc", "kind": "voltage_source", "pins": { "p": "src", "n": "gnd" },
                "voltage": { "kind": "steps", "initial": { "value": 0.0, "unit": "V" }, "events": [
                    { "t_ps": S, "level": { "value": 5.0, "unit": "V" } },
                    { "t_ps": 6 * S, "level": { "value": 0.0, "unit": "V" } }
                ] }
            }),
            json!({
                "name": "r_rc", "kind": "resistor", "pins": { "a": "src", "b": "vcc" },
                "resistance": { "value": 10_000.0, "unit": "ohm" }, "ratings": { "power": null }
            }),
            json!({
                "name": "c_rc", "kind": "capacitor", "pins": { "a": "vcc", "b": "gnd" },
                "capacitance": { "value": 10e-6, "unit": "F" }, "initial": { "value": 0.0, "unit": "V" }
            }),
        ];
        let mut json = netlist(
            8 * S,
            max_step_ps,
            supply,
            "vcc",
            motion_steps(&[(100 * MS, true)]),
        );
        json["nets"].as_array_mut().unwrap().push("src".into());
        // The rail reaches 4.5 V near 1.23 s, so the 2 s warm-up ends near 3.23 s.
        let (volts, diagnostics) = read_out(&json, &[3_100 * MS, 3_400 * MS, 5_900 * MS, 7 * S]);
        let levels: Vec<bool> = volts.iter().map(|&v| v > 1.0).collect();
        assert_eq!(
            levels,
            [false, true, true, false],
            "max step {max_step_ps}: {volts:?}"
        );
        assert!(
            (volts[1] - HIGH_V).abs() < 1e-3,
            "max step {max_step_ps}: {volts:?}"
        );
        assert!(
            diagnostics.is_empty(),
            "max step {max_step_ps}: {diagnostics:?}"
        );
    }
}

#[test]
fn a_sag_drops_out_warns_and_warms_up_again() {
    let json = netlist(
        10 * S,
        100 * MS,
        vec![source(
            json!({ "kind": "steps", "initial": { "value": 5.0, "unit": "V" }, "events": [
            { "t_ps": 4 * S, "level": { "value": 3.0, "unit": "V" } },
            { "t_ps": 5 * S, "level": { "value": 5.0, "unit": "V" } }
        ] }),
        )],
        "vcc",
        motion_steps(&[(S, true)]),
    );
    let (volts, diagnostics) = read_out(&json, &[3 * S, 4_500 * MS, 6_900 * MS, 7_100 * MS]);
    let levels: Vec<bool> = volts.iter().map(|&v| high(v)).collect();
    assert_eq!(levels, [true, false, false, true], "{volts:?}");
    assert_eq!(
        codes(&diagnostics),
        ["rating.supply_low"],
        "{diagnostics:?}"
    );
    let refs: Vec<String> = diagnostics[0]
        .refs()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(refs, ["#pir.pin.VCC"]);
}

#[test]
fn a_supply_above_20_v_keeps_running_and_warns() {
    let json = netlist(
        4 * S,
        100 * MS,
        vec![source(json!({ "value": 24.0, "unit": "V" }))],
        "vcc",
        motion_steps(&[(S, true)]),
    );
    let (volts, diagnostics) = read_out(&json, &[3 * S]);
    assert!(high(volts[0]));
    assert_eq!(codes(&diagnostics), ["rating.voltage"], "{diagnostics:?}");
    let message = diagnostics[0].message_with(&|r| r.to_string());
    assert!(
        message.starts_with(
            "#pir.pin.VCC reaches 24 V over the chip's ground, above its 20 V maximum operating supply"
        ),
        "{message}"
    );
}

#[test]
fn motion_set_through_a_split_session_reads_the_batch_run() {
    let grid_ps = 100 * MS;
    let stop_ps = 14 * S;
    let sets = [
        (1_234 * MS, true),
        (3_100 * MS, false),
        (9_000 * MS, true),
        (9_500 * MS, false),
    ];
    let live = netlist(
        stop_ps,
        100 * MS,
        vec![source(json!({ "value": 5.0, "unit": "V" }))],
        "vcc",
        json!({ "value": 0.0, "unit": "1" }),
    );
    let batch = netlist(
        stop_ps,
        100 * MS,
        vec![source(json!({ "value": 5.0, "unit": "V" }))],
        "vcc",
        motion_steps(&sets),
    );
    let batch_bytes = serde_json::to_vec(&batch).unwrap();
    let done = orbe_engine::run(&batch_bytes, Timestamp::from_unix_seconds(0));
    let trace = done.results.trace().unwrap();
    let columns = trace.columns().to_vec();

    let live_bytes = serde_json::to_vec(&live).unwrap();
    let mut session = Session::open_json(&live_bytes, &Blobs::new()).unwrap();
    let mut stops: Vec<u64> = (0..trace.rows() as u64).map(|k| k * grid_ps).collect();
    stops.extend([
        377 * MS,
        2_001 * MS,
        2_000 * MS + 1,
        8_100 * MS + 1,
        13_333 * MS,
    ]);
    stops.extend(sets.iter().map(|&(at, _)| at));
    stops.sort_unstable();
    stops.dedup();
    let mut sets = sets.iter().peekable();
    for at in stops {
        assert_ne!(
            session.advance_to(Time::from_ps(at)),
            Status::Faulted,
            "at {at} ps"
        );
        if let Some(&&(set_at, on)) = sets.peek()
            && set_at == at
        {
            sets.next();
            session
                .apply(&Input {
                    part: Name::new("pir").unwrap(),
                    at: Time::from_ps(at),
                    setting: Setting::Level {
                        field: "motion".to_string(),
                        value: Finite::new(f64::from(u8::from(on))).unwrap(),
                    },
                })
                .unwrap();
        }
        if at % grid_ps != 0 {
            continue;
        }
        let row = (at / grid_ps) as usize;
        let probe = session.probe().unwrap();
        for (k, column) in columns.iter().enumerate() {
            assert_eq!(
                probe.get(column).unwrap().get().to_bits(),
                trace.column(k)[row].to_bits(),
                "{column} at {at} ps"
            );
        }
    }
    assert_eq!(session.diagnostics(), done.results.diagnostics());
    let out = columns
        .iter()
        .position(|c| c.to_string() == "#net.out")
        .unwrap();
    assert!(trace.column(out).iter().any(|&v| v > 3.0), "OUT went high");
}
