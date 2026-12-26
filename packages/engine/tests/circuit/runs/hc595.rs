//! A 74HC595 sources an LED through 220 ohm, and eight outputs on 22 ohm go past
//! the sheet's pin and supply currents.

use std::str::FromStr;

use orbe_engine::Session;
use orbe_engine::blob::Blobs;
use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::name::Ref;
use orbe_engine::netlist::{self, Chip, Model};
use orbe_model::Time;

fn val(value: f64, unit: &str) -> serde_json::Value {
    serde_json::json!({ "value": value, "unit": unit })
}

fn stage(high: f64, low: f64) -> serde_json::Value {
    serde_json::json!({
        "high_drop": val(0.0, "V"),
        "high_resistance": val(high, "ohm"),
        "low_drop": val(0.0, "V"),
        "low_resistance": val(low, "ohm"),
    })
}

fn source(name: &str, net: &str, volts: f64) -> serde_json::Value {
    serde_json::json!({
        "name": name,
        "kind": "voltage_source",
        "pins": { "p": net, "n": "gnd" },
        "voltage": val(volts, "V"),
    })
}

fn steps(name: &str, net: &str, events: &[(u64, f64)]) -> serde_json::Value {
    let events: Vec<_> = events
        .iter()
        .map(|(t, volts)| serde_json::json!({ "t_ps": t, "level": val(*volts, "V") }))
        .collect();
    serde_json::json!({
        "name": name,
        "kind": "voltage_source",
        "pins": { "p": net, "n": "gnd" },
        "voltage": {
            "kind": "steps",
            "initial": val(0.0, "V"),
            "events": events,
        },
    })
}

fn register(
    loads: Vec<serde_json::Value>,
    clocks: serde_json::Value,
    latch: serde_json::Value,
) -> serde_json::Value {
    let mut nets = [
        "gnd", "vcc", "ser", "srclk", "rclk", "qa", "qb", "qc", "qd", "qe", "qf", "qg", "qh", "qhp",
    ]
    .map(str::to_string)
    .to_vec();
    let mut parts = vec![
        source("vcc", "vcc", 5.0),
        source("ser", "ser", 5.0),
        clocks,
        latch,
        serde_json::json!({
            "name": "u1",
            "kind": "hc595",
            "pins": {
                "QB": "qb", "QC": "qc", "QD": "qd", "QE": "qe", "QF": "qf", "QG": "qg", "QH": "qh",
                "GND": "gnd", "QHp": "qhp", "SRCLR": "vcc", "SRCLK": "srclk", "RCLK": "rclk",
                "OE": "gnd", "SER": "ser", "QA": "qa", "VCC": "vcc",
            },
            "output": stage(33.333333333333336, 28.333333333333332),
            "serial_output": stage(50.0, 42.5),
            "input_threshold": { "low": val(0.3, "1"), "high": val(0.7, "1") },
            "ratings": {
                "pin_current": val(0.035, "A"),
                "supply_current": val(0.07, "A"),
                "input_margin": val(0.5, "V"),
                "output_margin": val(0.5, "V"),
            },
        }),
    ];
    for load in loads {
        if let Some(net) = load.get("net").and_then(|net| net.as_str()) {
            nets.push(net.to_string());
        }
        parts.push(load["part"].clone());
    }
    serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": 50_000_000_000u64, "max_step_ps": 1_000_000_000u64, "grid_ps": 1_000_000_000u64 } },
        "ground": "gnd",
        "nets": nets,
        "parts": parts,
    })
}

fn open(netlist: serde_json::Value) -> Session {
    Session::open_json(netlist.to_string().as_bytes(), &Blobs::new())
        .unwrap_or_else(|err| panic!("{err:?}\n{netlist}"))
}

fn amps(session: &Session, reference: &str) -> f64 {
    session
        .probe()
        .unwrap()
        .get(&Ref::from_str(reference).unwrap())
        .unwrap_or_else(|| panic!("{reference} is not a column"))
        .get()
}

#[test]
fn eight_outputs_on_22_ohm_warn_on_the_pin_and_the_supply() {
    let mut loads = Vec::new();
    for (name, net) in [
        ("ra", "qa"),
        ("rb", "qb"),
        ("rc", "qc"),
        ("rd", "qd"),
        ("re", "qe"),
        ("rf", "qf"),
        ("rg", "qg"),
        ("rh", "qh"),
    ] {
        loads.push(serde_json::json!({
            "net": null,
            "part": {
                "name": name,
                "kind": "resistor",
                "pins": { "a": net, "b": "gnd" },
                "resistance": val(22.0, "ohm"),
                "ratings": { "power": null },
            },
        }));
    }
    let mut clocks = Vec::new();
    for n in 0..8 {
        let t = 1_000_000 + n * 100_000_000;
        clocks.push((t, 5.0));
        clocks.push((t + 20_000_000, 0.0));
    }
    let netlist = register(
        loads,
        steps("srclk", "srclk", &clocks),
        steps("rclk", "rclk", &[(900_000_000, 5.0)]),
    );
    let mut session = open(netlist);
    session.advance_to(Time::from_ps(2_000_000_000));
    let names: Vec<String> = session
        .diagnostics()
        .iter()
        .filter_map(|d| match d {
            Diagnostic::RatingCurrent(excursion) => Some(excursion.quantity.to_string()),
            _ => None,
        })
        .collect();
    assert!(
        names.iter().any(|name| name.contains("QA")),
        "pin warning missing in {names:?}"
    );
    assert!(
        names.iter().any(|name| name.contains("VCC")),
        "supply warning missing in {names:?}"
    );
}

fn resistor(name: &str, a: &str, b: &str, ohm: f64) -> serde_json::Value {
    serde_json::json!({
        "name": name,
        "kind": "resistor",
        "pins": { "a": a, "b": b },
        "resistance": val(ohm, "ohm"),
        "ratings": { "power": null },
    })
}

/// `QA` and `QHp` each have 100 kΩ to 5 V and 10 kΩ to ground. `vcc` is a source when
/// `supply` is set, and open when it is not.
fn loaded(supply: Option<f64>) -> serde_json::Value {
    let mut parts = vec![
        source("five", "five", 5.0),
        resistor("qa_up", "five", "qa", 100_000.0),
        resistor("qa_dn", "qa", "gnd", 10_000.0),
        resistor("qhp_up", "five", "qhp", 100_000.0),
        resistor("qhp_dn", "qhp", "gnd", 10_000.0),
        serde_json::json!({
            "name": "u1",
            "kind": "hc595",
            "pins": {
                "QB": "gnd", "QC": "gnd", "QD": "gnd", "QE": "gnd", "QF": "gnd", "QG": "gnd", "QH": "gnd",
                "GND": "gnd", "QHp": "qhp", "SRCLR": "five", "SRCLK": "gnd", "RCLK": "gnd",
                "OE": "gnd", "SER": "gnd", "QA": "qa", "VCC": "vcc",
            },
            "output": stage(33.333333333333336, 28.333333333333332),
            "serial_output": stage(50.0, 42.5),
            "input_threshold": { "low": val(0.3, "1"), "high": val(0.7, "1") },
            "ratings": {
                "pin_current": val(0.035, "A"),
                "supply_current": val(0.07, "A"),
                "input_margin": serde_json::Value::Null,
                "output_margin": serde_json::Value::Null,
            },
        }),
    ];
    if let Some(volts) = supply {
        parts.insert(0, source("vcc", "vcc", volts));
    }
    serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": 1_000_000u64, "max_step_ps": 1_000_000u64, "grid_ps": 1_000_000u64 } },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "five", "qa", "qhp"],
        "parts": parts,
    })
}

fn pin_volts(supply: Option<f64>, net: &str) -> f64 {
    let mut session = open(loaded(supply));
    session.advance_to(Time::from_ps(1_000_000));
    amps(&session, &format!("#net.{net}"))
}

/// Released, 100 kΩ to 5 V against 10 kΩ to ground.
const DIVIDER_V: f64 = 5.0 * 10_000.0 / 110_000.0;

#[test]
fn below_2v_qa_and_qhp_sit_on_their_dividers_and_at_5v_they_drive_low() {
    for supply in [Some(0.0), None, Some(1.9)] {
        let qa = pin_volts(supply, "qa");
        let qhp = pin_volts(supply, "qhp");
        assert!(
            (qa - DIVIDER_V).abs() < 1e-3 && (qhp - DIVIDER_V).abs() < 1e-3,
            "supply {supply:?}: QA {qa}, QHp {qhp}, divider {DIVIDER_V}"
        );
    }
    let qa = pin_volts(Some(5.0), "qa");
    let qhp = pin_volts(Some(5.0), "qhp");
    assert!(qa < 0.01 && qhp < 0.01, "driven low: QA {qa}, QHp {qhp}");
}

fn rated() -> serde_json::Value {
    serde_json::json!({
        "pin_current": val(0.035, "A"),
        "supply_current": val(0.07, "A"),
        "input_margin": val(0.5, "V"),
        "output_margin": val(0.5, "V"),
    })
}

fn voltage_pins(session: &Session) -> Vec<String> {
    session
        .diagnostics()
        .iter()
        .filter_map(|d| match d {
            Diagnostic::RatingVoltage(excursion) => Some(excursion.pin.to_string()),
            _ => None,
        })
        .collect()
}

/// One `SRCLK` with `SER` at `high`, then `RCLK`. `SRCLR` sits on `VCC`.
fn shifted_from(supply: f64, high: f64) -> (f64, Vec<String>) {
    let netlist = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": 4_000_000_000u64, "max_step_ps": 1_000_000_000u64, "grid_ps": 1_000_000_000u64 } },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "ser", "srclk", "rclk", "qa"],
        "parts": [
            source("vcc", "vcc", supply),
            source("ser", "ser", high),
            steps("srclk", "srclk", &[(1_000_000_000, high), (1_020_000_000, 0.0)]),
            steps("rclk", "rclk", &[(2_000_000_000, high)]),
            resistor("qa_dn", "qa", "gnd", 10_000.0),
            serde_json::json!({
                "name": "u1",
                "kind": "hc595",
                "pins": {
                    "QB": "gnd", "QC": "gnd", "QD": "gnd", "QE": "gnd", "QF": "gnd", "QG": "gnd", "QH": "gnd",
                    "GND": "gnd", "QHp": "gnd", "SRCLR": "vcc", "SRCLK": "srclk", "RCLK": "rclk",
                    "OE": "gnd", "SER": "ser", "QA": "qa", "VCC": "vcc",
                },
                "output": stage(33.333333333333336, 28.333333333333332),
                "serial_output": stage(50.0, 42.5),
                "input_threshold": { "low": val(0.3, "1"), "high": val(0.7, "1") },
                "ratings": rated(),
            }),
        ],
    });
    let mut session = open(netlist);
    session.advance_to(Time::from_ps(3_000_000_000));
    (amps(&session, "#net.qa"), voltage_pins(&session))
}

#[test]
fn a_3v3_part_with_5v_inputs_warns_and_still_shifts() {
    let (qa, names) = shifted_from(3.3, 5.0);
    assert!(qa > 3.0, "QA is {qa}");
    for pin in ["SER", "SRCLK", "RCLK"] {
        assert!(
            names.iter().any(|name| name.contains(pin)),
            "{pin} missing from {names:?}"
        );
    }
}

/// Eight highs, so `QHp` rises. `OE` is high and `QA` is pulled to `pull`.
fn cascaded(supply: f64, pull: f64) -> (f64, Vec<String>) {
    let mut clocks = Vec::new();
    for n in 0..8 {
        let t = 200_000_000 + n * 100_000_000;
        clocks.push((t, supply));
        clocks.push((t + 20_000_000, 0.0));
    }
    let netlist = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": 2_000_000_000u64, "max_step_ps": 100_000_000u64, "grid_ps": 100_000_000u64 } },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "srclk", "pull", "qa", "qhp"],
        "parts": [
            source("vcc", "vcc", supply),
            source("pull", "pull", pull),
            steps("srclk", "srclk", &clocks),
            resistor("qa_up", "pull", "qa", 100_000.0),
            resistor("qhp_dn", "qhp", "gnd", 10_000.0),
            serde_json::json!({
                "name": "u1",
                "kind": "hc595",
                "pins": {
                    "QB": "gnd", "QC": "gnd", "QD": "gnd", "QE": "gnd", "QF": "gnd", "QG": "gnd", "QH": "gnd",
                    "GND": "gnd", "QHp": "qhp", "SRCLR": "vcc", "SRCLK": "srclk", "RCLK": "gnd",
                    "OE": "vcc", "SER": "vcc", "QA": "qa", "VCC": "vcc",
                },
                "output": stage(33.333333333333336, 28.333333333333332),
                "serial_output": stage(50.0, 42.5),
                "input_threshold": { "low": val(0.3, "1"), "high": val(0.7, "1") },
                "ratings": rated(),
            }),
        ],
    });
    let mut session = open(netlist);
    session.advance_to(Time::from_ps(1_200_000_000));
    (amps(&session, "#net.qhp"), voltage_pins(&session))
}

#[test]
fn an_output_pulled_above_vcc_warns_and_qhp_still_shifts() {
    let (qhp, names) = cascaded(3.3, 5.0);
    assert!(qhp > 3.0, "QHp is {qhp}");
    assert!(names.iter().any(|name| name.contains("QA")), "{names:?}");
}

#[test]
fn logic_traces_name_each_input_and_keep_its_level() {
    let done = orbe_engine::run(
        &serde_json::to_vec(&loaded(Some(5.0))).unwrap(),
        orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
    );
    let vcd = std::str::from_utf8(done.folder.file("traces/logic.vcd").unwrap()).unwrap();
    let vars: Vec<&str> = vcd
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("$var wire 1 ")?.strip_suffix(" $end")?;
            Some(rest.split_once(' ')?.1)
        })
        .collect();
    assert_eq!(vars, ["OE", "RCLK", "SER", "SRCLK", "SRCLR"]);
    let observations: serde_json::Value =
        serde_json::from_slice(done.folder.file("observations.json").unwrap()).unwrap();
    let logic = &observations["logic"];
    assert_eq!(
        logic.as_object().unwrap().keys().collect::<Vec<_>>(),
        [
            "#u1.logic.OE",
            "#u1.logic.RCLK",
            "#u1.logic.SER",
            "#u1.logic.SRCLK",
            "#u1.logic.SRCLR",
        ]
    );
    assert_eq!(logic["#u1.logic.OE"]["initial"], "low");
    assert_eq!(logic["#u1.logic.RCLK"]["initial"], "low");
    assert_eq!(logic["#u1.logic.SER"]["initial"], "low");
    assert_eq!(logic["#u1.logic.SRCLK"]["initial"], "low");
    assert_eq!(logic["#u1.logic.SRCLR"]["initial"], "high");
}

fn trace_samples(folder: &orbe_engine::run_folder::RunFolder, column: &str) -> Vec<f64> {
    let index: serde_json::Value =
        serde_json::from_slice(folder.file("traces/index.json").unwrap()).unwrap();
    let rows = index["rows"].as_u64().unwrap() as usize;
    let col = index["analog"]["columns"]
        .as_array()
        .unwrap()
        .iter()
        .position(|entry| entry["ref"] == column)
        .unwrap_or_else(|| panic!("{column} missing from trace index"));
    let raw = folder.file("traces/analog.f64").unwrap();
    raw.as_chunks::<8>()
        .0
        .iter()
        .skip(col * rows)
        .take(rows)
        .map(|&chunk| f64::from_le_bytes(chunk))
        .collect()
}

fn pullup_hc595_netlist(analysis: serde_json::Value, with_diode: bool) -> serde_json::Value {
    let mut nets = vec!["gnd", "vcc", "qa", "qhp"];
    let mut parts = vec![
        source("vcc", "vcc", 5.0),
        resistor("r_qa", "vcc", "qa", 10_000.0),
        resistor("r_qhp", "vcc", "qhp", 10_000.0),
        serde_json::json!({
            "name": "u1",
            "kind": "hc595",
            "pins": {
                "QB": "gnd", "QC": "gnd", "QD": "gnd", "QE": "gnd", "QF": "gnd", "QG": "gnd", "QH": "gnd",
                "GND": "gnd", "QHp": "qhp", "SRCLR": "vcc", "SRCLK": "gnd", "RCLK": "gnd",
                "OE": "gnd", "SER": "gnd", "QA": "qa", "VCC": "vcc",
            },
            "output": stage(25.0, 25.0),
            "serial_output": stage(50.0, 50.0),
            "input_threshold": { "low": val(0.3, "1"), "high": val(0.7, "1") },
            "ratings": {
                "pin_current": val(0.035, "A"),
                "supply_current": val(0.07, "A"),
                "input_margin": serde_json::Value::Null,
                "output_margin": serde_json::Value::Null,
            },
        }),
    ];
    if with_diode {
        nets.push("dmid");
        parts.push(resistor("r_d", "vcc", "dmid", 100_000.0));
        parts.push(serde_json::json!({
            "name": "d1",
            "kind": "diode",
            "pins": { "anode": "dmid", "cathode": "gnd" },
            "saturation_current": val(1e-9, "A"),
            "emission_coefficient": val(1.8, "1"),
            "series_resistance": val(1.0, "ohm"),
            "ratings": { "current": null, "reverse_voltage": null, "power": null },
        }));
    }
    serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": analysis,
        "ground": "gnd",
        "nets": nets,
        "parts": parts,
    })
}

#[test]
fn operating_point_and_first_sample_drive_outputs_low_without_nonlinear_parts() {
    let expected_qa = 5.0 * 25.0 / 10_025.0;
    let expected_qhp = 5.0 * 50.0 / 10_050.0;
    let transient = serde_json::json!({
        "transient": { "stop_ps": 1_000_000_000u64, "max_step_ps": 100_000_000u64, "grid_ps": 100_000_000u64 }
    });

    // Operating-point-only analysis.
    let json = pullup_hc595_netlist(serde_json::json!({ "op": {} }), false).to_string();
    // The inputs switch at the part's own limits.
    let netlist = netlist::parse(json.as_bytes()).unwrap();
    let limits = netlist.parts().find_map(|(_, part)| match &part.model {
        Model::Chip(Chip::Hc595(dev)) => Some(&dev.input_threshold),
        _ => None,
    });
    let limits = limits.map(|limits| [&limits.low, &limits.high].map(|v| v.si.get()));
    assert_eq!(limits, Some([0.3, 0.7]));

    let op_run = orbe_engine::run(
        json.as_bytes(),
        orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
    );
    let op_only: serde_json::Value =
        serde_json::from_slice(op_run.folder.file("observations.json").unwrap()).unwrap();
    let op_qa = op_only["op"]["#net.qa"].as_f64().unwrap();
    let op_qhp = op_only["op"]["#net.qhp"].as_f64().unwrap();
    assert!((op_qa - expected_qa).abs() < 1e-6, "op QA {op_qa}");
    assert!((op_qhp - expected_qhp).abs() < 1e-6, "op QHp {op_qhp}");

    // Transient operating point (t = 0) and first sample, with and without an unrelated diode.
    for with_diode in [false, true] {
        let done = orbe_engine::run(
            &serde_json::to_vec(&pullup_hc595_netlist(transient.clone(), with_diode)).unwrap(),
            orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
        );
        let obs: serde_json::Value =
            serde_json::from_slice(done.folder.file("observations.json").unwrap()).unwrap();
        let qa_op = obs["op"]["#net.qa"].as_f64().unwrap();
        let qhp_op = obs["op"]["#net.qhp"].as_f64().unwrap();
        let qa_trace = trace_samples(&done.folder, "#net.qa");
        let qhp_trace = trace_samples(&done.folder, "#net.qhp");
        assert!(
            (qa_op - expected_qa).abs() < 1e-6,
            "with_diode={with_diode}: op QA {qa_op} vs {expected_qa}"
        );
        assert!(
            (qhp_op - expected_qhp).abs() < 1e-6,
            "with_diode={with_diode}: op QHp {qhp_op} vs {expected_qhp}"
        );
        assert!(
            (qa_trace[0] - expected_qa).abs() < 1e-6 && (qa_trace[1] - expected_qa).abs() < 1e-6,
            "with_diode={with_diode}: QA trace[0..2] = {:?}",
            &qa_trace[..2]
        );
        assert!(
            (qhp_trace[0] - expected_qhp).abs() < 1e-6
                && (qhp_trace[1] - expected_qhp).abs() < 1e-6,
            "with_diode={with_diode}: QHp trace[0..2] = {:?}",
            &qhp_trace[..2]
        );
    }
}

const NS: u64 = 1_000;
const US: u64 = 1_000_000;
const MS: u64 = 1_000_000_000;

const QS: [&str; 9] = ["qa", "qb", "qc", "qd", "qe", "qf", "qg", "qh", "qhp"];
const A5_PAT: &str = "HLHLLHLH H";
const ZERO_PAT: &str = "LLLLLLLL L";
const OFF_PAT: &str = "ZZZZZZZZ Z";
const OE_OFF_ZERO_PAT: &str = "ZZZZZZZZ L";
const STEP_SIZES: [u64; 3] = [US, 20 * US, 200 * US];

fn cap(name: &str, net: &str, farad: f64) -> serde_json::Value {
    serde_json::json!({
        "name": name,
        "kind": "capacitor",
        "pins": { "a": net, "b": "gnd" },
        "capacitance": val(farad, "F"),
        "initial": null,
    })
}

fn steps_wave(initial: f64, events: &[(u64, f64)]) -> serde_json::Value {
    let mut events = events.to_vec();
    events.sort_by_key(|e| e.0);
    let mut level = initial;
    let mut kept = Vec::new();
    for (t, v) in events {
        if v != level {
            kept.push(serde_json::json!({ "t_ps": t, "level": val(v, "V") }));
            level = v;
        }
    }
    serde_json::json!({ "kind": "steps", "initial": val(initial, "V"), "events": kept })
}

fn vsrc(name: &str, p: &str, n: &str, wave: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "name": name,
        "kind": "voltage_source",
        "pins": { "p": p, "n": n },
        "voltage": wave,
    })
}

fn hc595_part(name: &str, pins: [&str; 16]) -> serde_json::Value {
    let names = [
        "QB", "QC", "QD", "QE", "QF", "QG", "QH", "GND", "QHp", "SRCLR", "SRCLK", "RCLK", "OE",
        "SER", "QA", "VCC",
    ];
    let mut map = serde_json::Map::new();
    for (n, p) in names.iter().zip(pins) {
        map.insert(n.to_string(), serde_json::json!(p));
    }
    serde_json::json!({
        "name": name,
        "kind": "hc595",
        "pins": map,
        "output": stage(33.333333333333336, 28.333333333333332),
        "serial_output": stage(50.0, 42.5),
        "input_threshold": { "low": val(0.3, "1"), "high": val(0.7, "1") },
        "ratings": {
            "pin_current": null,
            "supply_current": null,
            "input_margin": null,
            "output_margin": null,
        },
    })
}

#[derive(Clone, Default)]
struct LogicWave {
    ser: Vec<(u64, f64)>,
    srclk: Vec<(u64, f64)>,
    rclk: Vec<(u64, f64)>,
    srclr: Vec<(u64, f64)>,
    oe: Vec<(u64, f64)>,
    srclr_init: f64,
    oe_init: f64,
}

impl LogicWave {
    fn new() -> LogicWave {
        LogicWave {
            srclr_init: 5.0,
            ..LogicWave::default()
        }
    }

    fn shift(&mut self, t0: u64, period: u64, byte: u8) -> u64 {
        let mut t = t0;
        for bit in (0..8).rev() {
            self.bit(t, period, (byte >> bit) & 1 != 0);
            t += period;
        }
        t
    }

    fn bit(&mut self, t: u64, period: u64, high: bool) {
        self.ser.push((t, if high { 5.0 } else { 0.0 }));
        self.srclk.push((t + period / 4, 5.0));
        self.srclk.push((t + period / 2, 0.0));
    }

    fn latch(&mut self, t: u64, width: u64) {
        self.rclk.push((t, 5.0));
        self.rclk.push((t + width, 0.0));
    }

    fn parts(&self) -> Vec<serde_json::Value> {
        vec![
            vsrc("ser", "ser", "gnd", steps_wave(0.0, &self.ser)),
            vsrc("srclk", "srclk", "gnd", steps_wave(0.0, &self.srclk)),
            vsrc("rclk", "rclk", "gnd", steps_wave(0.0, &self.rclk)),
            vsrc(
                "srclr",
                "srclr",
                "gnd",
                steps_wave(self.srclr_init, &self.srclr),
            ),
            vsrc("oe", "oe", "gnd", steps_wave(self.oe_init, &self.oe)),
        ]
    }
}

struct Rig {
    stop: u64,
    grid: u64,
    max_step: u64,
    logic: LogicWave,
    supply: Vec<serde_json::Value>,
    supply_nets: Vec<String>,
    gnd_net: &'static str,
    oe_net: &'static str,
}

impl Rig {
    fn json(&self, analysis: serde_json::Value) -> serde_json::Value {
        let mut nets: Vec<String> = ["gnd", "five", "vcc", "ser", "srclk", "rclk", "srclr", "oe"]
            .map(str::to_string)
            .to_vec();
        nets.extend(QS.iter().map(|q| (*q).to_string()));
        nets.extend(self.supply_nets.iter().cloned());
        let mut parts = vec![vsrc("five", "five", "gnd", val(5.0, "V"))];
        parts.extend(self.logic.parts());
        for q in QS {
            parts.push(resistor(&format!("{q}_up"), "five", q, 100_000.0));
            parts.push(resistor(&format!("{q}_dn"), q, "gnd", 10_000.0));
        }
        parts.extend(self.supply.iter().cloned());
        parts.push(hc595_part(
            "u1",
            [
                "qb",
                "qc",
                "qd",
                "qe",
                "qf",
                "qg",
                "qh",
                self.gnd_net,
                "qhp",
                "srclr",
                "srclk",
                "rclk",
                self.oe_net,
                "ser",
                "qa",
                "vcc",
            ],
        ));
        serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": analysis,
            "ground": "gnd",
            "nets": nets,
            "parts": parts,
        })
    }

    fn transient(&self) -> serde_json::Value {
        self.json(serde_json::json!({
            "transient": {
                "stop_ps": self.stop,
                "max_step_ps": self.max_step,
                "grid_ps": self.grid,
            }
        }))
    }
}

fn classify_pin(v: f64, low_ref: f64) -> char {
    if (v - low_ref).abs() < 0.1 {
        'L'
    } else if (v - DIVIDER_V).abs() < 0.03 {
        'Z'
    } else if v > 1.0 + low_ref {
        'H'
    } else {
        '?'
    }
}

fn output_pattern(session: &Session, low_ref: f64) -> String {
    let mut s: String = QS[..8]
        .iter()
        .map(|q| classify_pin(amps(session, &format!("#net.{q}")), low_ref))
        .collect();
    s.push(' ');
    s.push(classify_pin(amps(session, "#net.qhp"), low_ref));
    s
}

/// Runs `rig` as a batch and across three session split schedules, checking bit-for-bit equality
/// against the batch trace at every grid row and returning the output patterns at `checks`.
fn run_rig_splits(rig: &Rig, checks: &[u64], extra: &[u64]) -> Vec<String> {
    let doc = rig.transient();
    let bytes = serde_json::to_vec(&doc).unwrap();
    let done = orbe_engine::run(
        &bytes,
        orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
    );
    let errs: Vec<_> = done
        .results
        .diagnostics()
        .iter()
        .filter(|d| d.severity() == orbe_engine::diagnostic::Severity::Error)
        .collect();
    assert!(errs.is_empty(), "batch errors: {errs:?}");
    let trace = done.results.trace().expect("trace");
    let columns = trace.columns().to_vec();
    let grid_rows: Vec<u64> = (0..trace.rows() as u64)
        .map(|k| (k * rig.grid).min(rig.stop))
        .collect();
    let mut edges: Vec<u64> = Vec::new();
    for c in checks {
        edges.extend([*c, c.saturating_sub(1), c + 1]);
    }
    let mut jitter = Vec::new();
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..40 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        jitter.push(x % rig.stop);
    }
    let schedules: Vec<Vec<u64>> = vec![
        vec![],
        [edges.clone(), extra.to_vec()].concat(),
        [edges, jitter].concat(),
    ];
    let mut first: Option<Vec<String>> = None;
    for sched in schedules {
        let mut session = Session::open_json(&bytes, &Blobs::new()).unwrap();
        let mut stops: Vec<u64> = grid_rows.clone();
        stops.extend(sched.iter().copied().filter(|&t| t > 0 && t <= rig.stop));
        stops.extend(checks.iter().copied());
        stops.sort_unstable();
        stops.dedup();
        let mut got = Vec::new();
        for at in stops {
            let status = session.advance_to(Time::from_ps(at));
            assert_ne!(
                status,
                orbe_engine::Status::Faulted,
                "faulted at {at}: {:?}",
                session.diagnostics()
            );
            if let Some(row) = grid_rows.iter().position(|&g| g == at) {
                let probe = session.probe().unwrap();
                for (col, reference) in columns.iter().enumerate() {
                    let g = probe.get(reference).unwrap().get().to_bits();
                    let w = trace.column(col)[row].to_bits();
                    assert_eq!(
                        g, w,
                        "split differs from batch: col {reference} at {at} ps (max_step {})",
                        rig.max_step
                    );
                }
            }
            if checks.contains(&at) {
                let low_ref = if rig.gnd_net == "gnd" {
                    0.0
                } else {
                    amps(&session, "#net.cg")
                };
                got.push(output_pattern(&session, low_ref));
            }
        }
        match &first {
            None => first = Some(got),
            Some(f) => assert_eq!(f, &got, "patterns differ between split schedules"),
        }
    }
    first.unwrap()
}

fn expect_patterns(
    make: impl Fn(u64) -> Rig,
    max_steps: &[u64],
    checks: &[(u64, &str)],
    extra: &[u64],
) {
    let times: Vec<u64> = checks.iter().map(|c| c.0).collect();
    let want: Vec<String> = checks.iter().map(|c| c.1.to_string()).collect();
    for &ms in max_steps {
        let rig = make(ms);
        let got = run_rig_splits(&rig, &times, extra);
        assert_eq!(got, want, "max_step {ms}");
    }
}

fn source_supply(wave: serde_json::Value) -> (Vec<serde_json::Value>, Vec<String>) {
    (vec![vsrc("vcc", "vcc", "gnd", wave)], vec![])
}

fn rc_supply(wave: serde_json::Value, r: f64, c: f64) -> (Vec<serde_json::Value>, Vec<String>) {
    (
        vec![
            vsrc("vs", "vs", "gnd", wave),
            resistor("r_vcc", "vs", "vcc", r),
            cap("c_vcc", "vcc", c),
        ],
        vec!["vs".to_string()],
    )
}

fn loaded_a5_logic() -> LogicWave {
    let mut logic = LogicWave::new();
    logic.shift(10 * US, 10 * US, 0xA5);
    logic.latch(100 * US, 2 * US);
    logic
}

fn make_rig(
    stop: u64,
    grid: u64,
    max_step: u64,
    logic: LogicWave,
    supply: (Vec<serde_json::Value>, Vec<String>),
) -> Rig {
    Rig {
        stop,
        grid,
        max_step,
        logic,
        supply: supply.0,
        supply_nets: supply.1,
        gnd_net: "gnd",
        oe_net: "oe",
    }
}

fn staircase(from: f64, to: f64, t0: u64, dur: u64, n: u64) -> Vec<(u64, f64)> {
    (1..=n)
        .map(|k| (t0 + dur * k / n, from + (to - from) * k as f64 / n as f64))
        .collect()
}

#[test]
fn oe_high_at_t0_keeps_outputs_off_with_no_disable_glitch() {
    let mut logic = LogicWave::new();
    logic.oe_init = 5.0;

    // Operating-point-only analysis: QA-QH sit at DIVIDER_V (Off) and QHp drives Low.
    let op_doc = make_rig(
        400 * US,
        50 * US,
        US,
        logic.clone(),
        source_supply(val(5.0, "V")),
    )
    .json(serde_json::json!({ "op": {} }));
    let op_run = orbe_engine::run(
        &serde_json::to_vec(&op_doc).unwrap(),
        orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
    );
    let op_obs: serde_json::Value =
        serde_json::from_slice(op_run.folder.file("observations.json").unwrap()).unwrap();
    for q in &QS[..8] {
        let v = op_obs["op"][format!("#net.{q}")].as_f64().unwrap();
        assert!(
            (v - DIVIDER_V).abs() < 1e-3,
            "op {q} = {v} V, expected divider {DIVIDER_V} V"
        );
    }
    let qhp_v = op_obs["op"]["#net.qhp"].as_f64().unwrap();
    assert!(qhp_v < 0.05, "op QHp = {qhp_v} V, expected low");

    // Transient from t = 0: no 23 ns low drive on QA-QH across step sizes and split schedules.
    expect_patterns(
        |ms| {
            make_rig(
                400 * US,
                50 * US,
                ms,
                logic.clone(),
                source_supply(val(5.0, "V")),
            )
        },
        &STEP_SIZES,
        &[
            (NS, OE_OFF_ZERO_PAT),
            (10 * NS, OE_OFF_ZERO_PAT),
            (22 * NS, OE_OFF_ZERO_PAT),
            (50 * US, OE_OFF_ZERO_PAT),
        ],
        &[23 * NS],
    );
}

#[test]
fn oe_high_on_first_power_up_from_zero_keeps_outputs_off() {
    let mut logic = LogicWave::new();
    logic.oe_init = 5.0;

    // Sharp step from 0 V to 5 V at 10 us with OE held high.
    expect_patterns(
        |ms| {
            make_rig(
                400 * US,
                50 * US,
                ms,
                logic.clone(),
                source_supply(steps_wave(0.0, &[(10 * US, 5.0)])),
            )
        },
        &STEP_SIZES,
        &[
            (5 * US, OFF_PAT),
            (10 * US + NS, OE_OFF_ZERO_PAT),
            (10 * US + 10 * NS, OE_OFF_ZERO_PAT),
            (10 * US + 22 * NS, OE_OFF_ZERO_PAT),
            (50 * US, OE_OFF_ZERO_PAT),
        ],
        &[10 * US, 10 * US + 23 * NS],
    );

    // First power-up with OE tied directly to VCC (both step and RC ramp from 0 V).
    expect_patterns(
        |ms| Rig {
            oe_net: "vcc",
            ..make_rig(
                400 * US,
                50 * US,
                ms,
                LogicWave::new(),
                source_supply(steps_wave(0.0, &[(10 * US, 5.0)])),
            )
        },
        &STEP_SIZES,
        &[
            (5 * US, OFF_PAT),
            (10 * US + NS, OE_OFF_ZERO_PAT),
            (10 * US + 22 * NS, OE_OFF_ZERO_PAT),
            (50 * US, OE_OFF_ZERO_PAT),
        ],
        &[10 * US, 10 * US + 23 * NS],
    );

    expect_patterns(
        |ms| Rig {
            oe_net: "vcc",
            ..make_rig(
                400 * US,
                50 * US,
                ms,
                LogicWave::new(),
                rc_supply(steps_wave(0.0, &[(10 * US, 5.0)]), 100.0, 100e-9),
            )
        },
        &STEP_SIZES,
        &[
            (5 * US, OFF_PAT),
            (15_500 * NS, OE_OFF_ZERO_PAT),
            (20 * US, OE_OFF_ZERO_PAT),
            (100 * US, OE_OFF_ZERO_PAT),
        ],
        &[],
    );
}

#[test]
fn staircase_ramps_through_release_band_clear_registers() {
    for dur in [2 * US, 100 * US] {
        let down_at = 200 * US;
        let up_at = down_at + dur + 100 * US;
        let mut ev = staircase(5.0, 0.0, down_at, dur, 50);
        ev.extend(staircase(0.0, 5.0, up_at, dur, 50));
        let end = up_at + dur + 100 * US;
        let mut logic = loaded_a5_logic();
        logic.latch(end + 50 * US, 2 * US);
        let stop = end + 100 * US;
        expect_patterns(
            |ms| {
                make_rig(
                    stop,
                    50 * US,
                    ms,
                    logic.clone(),
                    source_supply(steps_wave(5.0, &ev)),
                )
            },
            &STEP_SIZES,
            &[
                (150 * US, A5_PAT),
                (down_at + dur + 50 * US, OFF_PAT),
                (end, ZERO_PAT),
                (stop, ZERO_PAT),
            ],
            &[],
        );
    }
}

#[test]
fn dip_at_exact_release_boundary_keeps_or_clears_registers() {
    for (dip, kept) in [
        (1.8, true),
        (1.8 + 1e-9, true),
        (1.8 - 2e-6, false),
        (1.9, true),
        (1.799, false),
    ] {
        let mut logic = loaded_a5_logic();
        logic.latch(600 * US, 2 * US);
        let during = if kept { A5_PAT } else { OFF_PAT };
        let after = if kept { A5_PAT } else { ZERO_PAT };
        expect_patterns(
            |ms| {
                make_rig(
                    800 * US,
                    50 * US,
                    ms,
                    logic.clone(),
                    source_supply(steps_wave(5.0, &[(200 * US, dip), (400 * US, 5.0)])),
                )
            },
            &STEP_SIZES,
            &[
                (150 * US, A5_PAT),
                (300 * US, during),
                (500 * US, after),
                (700 * US, after),
            ],
            &[200 * US, 400 * US],
        );
    }
}

#[test]
fn oscillation_inside_hysteresis_band_holds_state_until_threshold() {
    // Powered: oscillate inside 1.801..2.05 V, then return to 5 V: registers survive.
    let mut ev = vec![(200 * US, 1.9)];
    for k in 0..20u64 {
        ev.push((210 * US + k * 10 * US, if k % 2 == 0 { 1.81 } else { 1.99 }));
    }
    for k in 0..20u64 {
        ev.push((
            420 * US + k * 10 * US,
            if k % 2 == 0 { 1.801 } else { 2.05 },
        ));
    }
    ev.push((700 * US, 5.0));
    let mut logic = loaded_a5_logic();
    logic.latch(800 * US, 2 * US);
    expect_patterns(
        |ms| {
            make_rig(
                900 * US,
                50 * US,
                ms,
                logic.clone(),
                source_supply(steps_wave(5.0, &ev)),
            )
        },
        &STEP_SIZES,
        &[
            (150 * US, A5_PAT),
            (650 * US, A5_PAT),
            (750 * US, A5_PAT),
            (850 * US, A5_PAT),
        ],
        &[],
    );

    // Released, then oscillate 1.79..1.999998 V (never reaching 2.0 V): stays off; at 2.0 V powers on cleared.
    let mut ev = vec![(200 * US, 0.0), (250 * US, 1.9)];
    for k in 0..20u64 {
        ev.push((
            260 * US + k * 10 * US,
            if k % 2 == 0 { 1.79 } else { 1.999_998 },
        ));
    }
    ev.push((500 * US, 2.0));
    ev.push((600 * US, 5.0));
    let logic = loaded_a5_logic();
    expect_patterns(
        |ms| {
            make_rig(
                700 * US,
                50 * US,
                ms,
                logic.clone(),
                source_supply(steps_wave(5.0, &ev)),
            )
        },
        &STEP_SIZES,
        &[
            (150 * US, A5_PAT),
            (450 * US, OFF_PAT),
            (550 * US, ZERO_PAT),
            (650 * US, ZERO_PAT),
        ],
        &[],
    );
}

#[test]
fn gnd_lift_crossing_release_threshold_clears_registers() {
    for (lift, kept) in [(4.0, false), (3.15, true)] {
        let supply = (
            vec![
                vsrc("vcc", "vcc", "gnd", val(5.0, "V")),
                vsrc(
                    "cg",
                    "cg",
                    "gnd",
                    steps_wave(0.0, &[(200 * US, lift), (400 * US, 0.0)]),
                ),
            ],
            vec!["cg".to_string()],
        );
        let mut logic = loaded_a5_logic();
        logic.latch(600 * US, 2 * US);
        let after = if kept { A5_PAT } else { ZERO_PAT };
        expect_patterns(
            |ms| Rig {
                gnd_net: "cg",
                ..make_rig(800 * US, 50 * US, ms, logic.clone(), supply.clone())
            },
            &STEP_SIZES,
            &[(150 * US, A5_PAT), (500 * US, after), (700 * US, after)],
            &[],
        );
    }
}

#[test]
fn inputs_toggled_during_outage_do_nothing() {
    let mut logic = loaded_a5_logic();
    for k in 0..3 {
        logic.bit(220 * US + k * 10 * US, 10 * US, true);
    }
    logic.latch(260 * US, 2 * US);
    logic.srclr.extend([(270 * US, 0.0), (275 * US, 5.0)]);
    logic.oe.extend([(280 * US, 5.0), (290 * US, 0.0)]);
    logic.ser.push((300 * US, 0.0));
    logic.latch(600 * US, 2 * US);
    expect_patterns(
        |ms| {
            make_rig(
                800 * US,
                50 * US,
                ms,
                logic.clone(),
                source_supply(steps_wave(5.0, &[(200 * US, 0.0), (400 * US, 5.0)])),
            )
        },
        &STEP_SIZES,
        &[
            (150 * US, A5_PAT),
            (350 * US, OFF_PAT),
            (500 * US, ZERO_PAT),
            (700 * US, ZERO_PAT),
        ],
        &[],
    );
}

#[test]
fn clock_edges_at_exact_release_and_power_up_ticks_do_nothing() {
    let down = 200 * US;
    let up = 400 * US;
    let mut logic = loaded_a5_logic();
    logic.ser.push((190 * US, 5.0));
    logic.srclk.extend([(down, 5.0), (down + 5 * US, 0.0)]);
    logic.rclk.extend([(down, 5.0), (down + 5 * US, 0.0)]);
    logic.srclk.extend([(up, 5.0), (up + 5 * US, 0.0)]);
    logic.rclk.extend([(up, 5.0), (up + 5 * US, 0.0)]);
    logic.latch(600 * US, 2 * US);
    expect_patterns(
        |ms| {
            make_rig(
                800 * US,
                50 * US,
                ms,
                logic.clone(),
                source_supply(steps_wave(5.0, &[(down, 0.0), (up, 5.0)])),
            )
        },
        &STEP_SIZES,
        &[
            (150 * US, A5_PAT),
            (down + 1, OFF_PAT),
            (300 * US, OFF_PAT),
            (up + 1, ZERO_PAT),
            (up + 20 * NS, ZERO_PAT),
            (500 * US, ZERO_PAT),
            (700 * US, ZERO_PAT),
        ],
        &[down, up, down + 17 * NS, up + 17 * NS, up + 23 * NS],
    );
}

#[test]
fn pending_rclk_and_srclk_inside_delay_cancelled_by_supply_drop() {
    let t = 200 * US;
    // Pending RCLK inside 17 ns, short outage (5 ns) returning before T+17 ns.
    let mut logic = LogicWave::new();
    logic.shift(10 * US, 10 * US, 0xA5);
    logic.latch(t, 2 * US);
    expect_patterns(
        |ms| {
            make_rig(
                400 * US,
                50 * US,
                ms,
                logic.clone(),
                source_supply(steps_wave(5.0, &[(t + 5 * NS, 0.0), (t + 10 * NS, 5.0)])),
            )
        },
        &STEP_SIZES,
        &[
            (150 * US, "LLLLLLLL H"),
            (t + 4 * NS, "LLLLLLLL H"),
            (t + 7 * NS, OFF_PAT),
            (t + 12 * NS, ZERO_PAT),
            (t + 17 * NS, ZERO_PAT),
            (t + 18 * NS, ZERO_PAT),
            (t + 100 * NS, ZERO_PAT),
            (300 * US, ZERO_PAT),
        ],
        &[t, t + 5 * NS, t + 10 * NS, t + 17 * NS, t + 27 * NS],
    );

    // Pending SRCLK inside 17 ns, then latch after power-up: QA stays low.
    let mut logic = LogicWave::new();
    logic.ser.push((t - 10 * US, 5.0));
    logic.srclk.extend([(t, 5.0), (t + 2 * US, 0.0)]);
    logic.latch(300 * US, 2 * US);
    expect_patterns(
        |ms| {
            make_rig(
                400 * US,
                50 * US,
                ms,
                logic.clone(),
                source_supply(steps_wave(5.0, &[(t + 5 * NS, 0.0), (t + 10 * NS, 5.0)])),
            )
        },
        &STEP_SIZES,
        &[(t + 100 * NS, ZERO_PAT), (350 * US, ZERO_PAT)],
        &[t, t + 17 * NS],
    );

    // Long outage: RCLK at T, drop at T+5 ns, return at 300 us.
    let mut logic = LogicWave::new();
    logic.shift(10 * US, 10 * US, 0xA5);
    logic.latch(t, 2 * US);
    expect_patterns(
        |ms| {
            make_rig(
                400 * US,
                50 * US,
                ms,
                logic.clone(),
                source_supply(steps_wave(5.0, &[(t + 5 * NS, 0.0), (300 * US, 5.0)])),
            )
        },
        &STEP_SIZES,
        &[
            (t + 17 * NS, OFF_PAT),
            (250 * US, OFF_PAT),
            (300 * US + 20 * NS, ZERO_PAT),
            (350 * US, ZERO_PAT),
        ],
        &[t + 17 * NS],
    );
}

#[test]
fn daisy_chain_single_chip_power_loss_clears_only_that_chip() {
    let mut base_logic = LogicWave::new();
    let t = base_logic.shift(10 * US, 10 * US, 0xA5); // ends in u2
    base_logic.shift(t, 10 * US, 0x3C); // u1 holds 0x3C, u2 holds 0xA5
    base_logic.latch(200 * US, 2 * US);
    // Optional clock during u1's outage: u2 shifts QHp1 (released -> divider, reads low).
    base_logic.bit(320 * US, 10 * US, true);
    base_logic.latch(600 * US, 2 * US);

    let make = |ms: u64, clock_during: bool| {
        let mut logic = base_logic.clone();
        if !clock_during {
            logic.ser.retain(|e| e.0 != 320 * US);
            logic.srclk.retain(|e| e.0 < 300 * US || e.0 > 340 * US);
        }
        let mut nets: Vec<String> = ["gnd", "five", "vcc1", "ser", "srclk", "rclk", "srclr", "oe"]
            .map(str::to_string)
            .to_vec();
        let mut parts = vec![
            vsrc("five", "five", "gnd", val(5.0, "V")),
            vsrc(
                "vcc1",
                "vcc1",
                "gnd",
                steps_wave(5.0, &[(250 * US, 0.0), (450 * US, 5.0)]),
            ),
        ];
        parts.extend(logic.parts());
        for u in ["1", "2"] {
            for q in QS {
                let net = format!("{q}{u}");
                nets.push(net.clone());
                parts.push(resistor(&format!("{net}_up"), "five", &net, 100_000.0));
                parts.push(resistor(&format!("{net}_dn"), &net, "gnd", 10_000.0));
            }
        }
        parts.push(hc595_part(
            "u1",
            [
                "qb1", "qc1", "qd1", "qe1", "qf1", "qg1", "qh1", "gnd", "qhp1", "srclr", "srclk",
                "rclk", "oe", "ser", "qa1", "vcc1",
            ],
        ));
        parts.push(hc595_part(
            "u2",
            [
                "qb2", "qc2", "qd2", "qe2", "qf2", "qg2", "qh2", "gnd", "qhp2", "srclr", "srclk",
                "rclk", "oe", "qhp1", "qa2", "five",
            ],
        ));
        serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": {
                "transient": { "stop_ps": 700 * US, "max_step_ps": ms, "grid_ps": 50 * US }
            },
            "ground": "gnd",
            "nets": nets,
            "parts": parts,
        })
    };

    for clock_during in [false, true] {
        // u1 held 0x3C (QA..QH = LLHHHHLL, QHp = L); u2 held 0xA5 (HLHLLHLH, QHp = H).
        // After a single shift of 0 during u1's outage, u2 shifts 0xA5 << 1 = 0x4A (LHLHLLHL, QHp = L).
        let u2_final = if clock_during {
            "LHLHLLHLL"
        } else {
            "HLHLLHLHH"
        };
        for ms in STEP_SIZES {
            let doc = make(ms, clock_during);
            let bytes = serde_json::to_vec(&doc).unwrap();
            let done = orbe_engine::run(
                &bytes,
                orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
            );
            let trace = done.results.trace().unwrap();
            let cols = trace.columns().to_vec();
            let mut results = Vec::new();
            for sched in [
                vec![],
                vec![
                    250 * US,
                    250 * US + 1,
                    320 * US + 2_500 * NS,
                    450 * US,
                    450 * US + 17 * NS,
                    600 * US + 17 * NS,
                ],
            ] {
                let mut s = Session::open_json(&bytes, &Blobs::new()).unwrap();
                let mut stops: Vec<u64> = (0..trace.rows() as u64)
                    .map(|k| (k * 50 * US).min(700 * US))
                    .collect();
                stops.extend(sched);
                stops.extend([220 * US, 400 * US, 500 * US, 650 * US]);
                stops.sort_unstable();
                stops.dedup();
                let mut pats = Vec::new();
                for at in stops {
                    assert_ne!(
                        s.advance_to(Time::from_ps(at)),
                        orbe_engine::Status::Faulted
                    );
                    if at % (50 * US) == 0 || at == 700 * US {
                        let row = (at / (50 * US)) as usize;
                        let p = s.probe().unwrap();
                        for (c, r) in cols.iter().enumerate() {
                            assert_eq!(
                                p.get(r).unwrap().get().to_bits(),
                                trace.column(c)[row].to_bits(),
                                "{r} at {at}"
                            );
                        }
                    }
                    if [220 * US, 400 * US, 500 * US, 650 * US].contains(&at) {
                        let pat = |u: &str| -> String {
                            QS.iter()
                                .map(|q| classify_pin(amps(&s, &format!("#net.{q}{u}")), 0.0))
                                .collect()
                        };
                        pats.push((pat("1"), pat("2")));
                    }
                }
                results.push(pats);
            }
            assert_eq!(results[0], results[1]);
            assert_eq!(
                results[0],
                vec![
                    ("LLHHHHLLL".to_string(), "HLHLLHLHH".to_string()),
                    (
                        "ZZZZZZZZZ".to_string(),
                        if clock_during {
                            "HLHLLHLHL"
                        } else {
                            "HLHLLHLHH"
                        }
                        .to_string(),
                    ),
                    (
                        "LLLLLLLLL".to_string(),
                        if clock_during {
                            "HLHLLHLHL"
                        } else {
                            "HLHLLHLHH"
                        }
                        .to_string(),
                    ),
                    ("LLLLLLLLL".to_string(), u2_final.to_string()),
                ],
                "clock_during={clock_during} max_step={ms}"
            );
        }
    }
}

fn hc595_chip_with_loads(
    name: &str,
    prefix: &str,
    vcc: &str,
    oe: &str,
) -> (serde_json::Value, Vec<serde_json::Value>, Vec<String>) {
    let q = |s: &str| format!("{prefix}{s}");
    let nets: Vec<String> = QS.iter().map(|s| q(s)).collect();
    let part = hc595_part(
        name,
        [
            &q("qb"),
            &q("qc"),
            &q("qd"),
            &q("qe"),
            &q("qf"),
            &q("qg"),
            &q("qh"),
            "gnd",
            &q("qhp"),
            "five",
            "srclk",
            "rclk",
            oe,
            "ser",
            &q("qa"),
            vcc,
        ],
    );
    let mut loads = Vec::new();
    for n in &nets {
        loads.push(resistor(&format!("{n}_up"), "five", n, 100_000.0));
        loads.push(resistor(&format!("{n}_dn"), n, "gnd", 10_000.0));
    }
    (part, loads, nets)
}

fn pattern_of(volts: &[f64]) -> String {
    let mut s: String = volts[..8].iter().map(|&v| classify_pin(v, 0.0)).collect();
    s.push(' ');
    s.push(classify_pin(volts[8], 0.0));
    s
}

/// Runs `doc` as a batch and across three split schedules, asserting bit-for-bit equality at
/// every grid row and returning the voltages of `nets` at each of `checks`.
fn probe_doc_splits(
    doc: &serde_json::Value,
    stop: u64,
    grid: u64,
    checks: &[u64],
    nets: &[&str],
) -> Vec<Vec<f64>> {
    let bytes = serde_json::to_vec(doc).unwrap();
    let done = orbe_engine::run(
        &bytes,
        orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
    );
    let errs: Vec<_> = done
        .results
        .diagnostics()
        .iter()
        .filter(|d| d.severity() == orbe_engine::diagnostic::Severity::Error)
        .collect();
    assert!(errs.is_empty(), "batch errors: {errs:?}");
    let trace = done.results.trace().expect("trace");
    let columns = trace.columns().to_vec();
    let grid_rows: Vec<u64> = (0..trace.rows() as u64)
        .map(|k| (k * grid).min(stop))
        .collect();
    let mut edges = Vec::new();
    for &c in checks {
        edges.extend([c.saturating_sub(1), c, c + 1]);
    }
    let mut jitter = Vec::new();
    let mut x: u64 = 0x1234_5678_9ABC_DEF1;
    for _ in 0..60 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        jitter.push(x % stop);
    }
    let schedules: Vec<Vec<u64>> = vec![vec![], edges.clone(), [edges, jitter].concat()];
    let mut first: Option<Vec<Vec<f64>>> = None;
    for sched in schedules {
        let mut session = Session::open_json(&bytes, &Blobs::new()).unwrap();
        let mut stops = grid_rows.clone();
        stops.extend(sched.iter().copied().filter(|&t| t > 0 && t <= stop));
        stops.extend(checks.iter().copied());
        stops.sort_unstable();
        stops.dedup();
        let mut got = Vec::new();
        for at in stops {
            let status = session.advance_to(Time::from_ps(at));
            assert_ne!(
                status,
                orbe_engine::Status::Faulted,
                "faulted at {at}: {:?}",
                session.diagnostics()
            );
            if let Some(row) = grid_rows.iter().position(|&g| g == at) {
                let probe = session.probe().unwrap();
                for (col, reference) in columns.iter().enumerate() {
                    let g = probe.get(reference).unwrap().get().to_bits();
                    let w = trace.column(col)[row].to_bits();
                    assert_eq!(g, w, "split differs from batch: {reference} at {at}");
                }
            }
            if checks.contains(&at) {
                got.push(
                    nets.iter()
                        .map(|n| amps(&session, &format!("#net.{n}")))
                        .collect(),
                );
            }
        }
        match &first {
            None => first = Some(got),
            Some(f) => assert_eq!(f, &got, "split schedules disagree"),
        }
    }
    first.unwrap()
}

fn powerup_checks(t: u64) -> Vec<u64> {
    vec![
        t - 1,
        t,
        t + 1,
        t + 1_000,
        t + 14 * NS,
        t + 16 * NS,
        t + 22 * NS,
        t + 24 * NS,
        t + US,
    ]
}

/// When u1's OE is driven by u2's QHp (with a pull-up) and both share VCC, u2's QHp settles
/// u1's OE low in the same power-up instant; u1 must drive QA–QH low from te + 1 ps with no
/// 15 ns enable delay on both initial power-up and re-power (and across an RC supply ramp).
#[test]
fn hc595_oe_driven_by_chip_powering_up() {
    let te = MS;
    let re = 5 * MS;
    for pull_to in ["five", "vcc"] {
        let (p1, l1, n1) = hc595_chip_with_loads("u1", "a_", "vcc", "b_qhp");
        let (p2, l2, n2) = hc595_chip_with_loads("u2", "b_", "vcc", "gnd");
        let mut nets: Vec<String> = ["gnd", "five", "vcc", "ser", "srclk", "rclk"]
            .map(str::to_string)
            .to_vec();
        nets.extend(n1.iter().cloned());
        nets.extend(n2.iter().cloned());
        let mut parts = vec![
            vsrc("five", "five", "gnd", val(5.0, "V")),
            vsrc(
                "vcc",
                "vcc",
                "gnd",
                steps_wave(0.0, &[(te, 5.0), (3 * MS, 0.0), (re, 5.0)]),
            ),
            vsrc("ser", "ser", "gnd", val(0.0, "V")),
            vsrc("srclk", "srclk", "gnd", val(0.0, "V")),
            vsrc("rclk", "rclk", "gnd", val(0.0, "V")),
            p1,
            p2,
            resistor("oe_pull", pull_to, "b_qhp", 1_000.0),
        ];
        parts.extend(l1);
        parts.extend(
            l2.into_iter()
                .filter(|p| p["name"] != "b_qhp_up" && p["name"] != "b_qhp_dn"),
        );
        let doc = serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": { "transient": { "stop_ps": 7 * MS, "max_step_ps": 100 * US, "grid_ps": 500 * US } },
            "ground": "gnd",
            "nets": nets,
            "parts": parts,
        });
        let mut checks = powerup_checks(te);
        checks.extend(powerup_checks(re));
        let names: Vec<&str> = n1.iter().map(String::as_str).collect();
        let got = probe_doc_splits(&doc, 7 * MS, 500 * US, &checks, &names);
        for (&c, v) in checks.iter().zip(&got) {
            let want = if c == te - 1 || c == te || c == re - 1 || c == re {
                OFF_PAT
            } else {
                ZERO_PAT
            };
            assert_eq!(pattern_of(v), want, "pull={pull_to} u1 at {c} ps");
        }
    }

    // RC supply ramp crossing the start level on a landing (switched_on_landing -> restart settle).
    let (p1, l1, n1) = hc595_chip_with_loads("u1", "a_", "vcc", "b_qhp");
    let (p2, l2, n2) = hc595_chip_with_loads("u2", "b_", "vcc", "gnd");
    let mut nets: Vec<String> = ["gnd", "five", "vs", "vcc", "ser", "srclk", "rclk"]
        .map(str::to_string)
        .to_vec();
    nets.extend(n1.iter().cloned());
    nets.extend(n2.iter().cloned());
    let mut parts = vec![
        vsrc("five", "five", "gnd", val(5.0, "V")),
        vsrc("vs", "vs", "gnd", steps_wave(0.0, &[(MS, 5.0)])),
        resistor("r_vcc", "vs", "vcc", 100.0),
        cap("c_vcc", "vcc", 1e-6),
        vsrc("ser", "ser", "gnd", val(0.0, "V")),
        vsrc("srclk", "srclk", "gnd", val(0.0, "V")),
        vsrc("rclk", "rclk", "gnd", val(0.0, "V")),
        p1,
        p2,
        resistor("oe_pull", "five", "b_qhp", 1_000.0),
    ];
    parts.extend(l1);
    parts.extend(
        l2.into_iter()
            .filter(|p| p["name"] != "b_qhp_up" && p["name"] != "b_qhp_dn"),
    );
    let doc = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": 2 * MS, "max_step_ps": 100 * US, "grid_ps": 100 * US } },
        "ground": "gnd",
        "nets": nets,
        "parts": parts,
    });
    // The part starts from 1.995 V, the least that reads as its 2.00 V minimum, which the ramp
    // crosses near 1 ms + 0.5092 * 100 us ~= 1.05092 ms. Probe every 5 ns around it: u1 must transition straight from ZZZZZZZZ Z to LLLLLLLL L with no ZZZZZZZZ L
    // window.
    let checks: Vec<u64> = (0..60).map(|k| MS + 50_800 * NS + k * 5 * NS).collect();
    let names: Vec<&str> = n1.iter().map(String::as_str).collect();
    let got = probe_doc_splits(&doc, 2 * MS, 100 * US, &checks, &names);
    let pats: Vec<String> = got.iter().map(|v| pattern_of(v)).collect();
    assert_eq!(pats.first().unwrap(), OFF_PAT);
    assert_eq!(pats.last().unwrap(), ZERO_PAT);
    assert!(
        pats.iter().all(|p| p == OFF_PAT || p == ZERO_PAT),
        "unexpected intermediate ZZZZZZZZ L window on RC ramp: {pats:?}"
    );
}

/// In `op` and at t = 0 in transient, u1's OE driven by u2's QHp (1 kohm pull-up) settles low
/// during operating-point settle; u1 must read driven low in `op`, in transient `obs["op"]`,
/// on a fresh `Session` probe at t = 0, and from t = 1 ps onward with no 15 ns enable delay.
#[test]
fn hc595_op_chained_oe() {
    let (p1, l1, n1) = hc595_chip_with_loads("u1", "a_", "vcc", "b_qhp");
    let (p2, l2, n2) = hc595_chip_with_loads("u2", "b_", "vcc", "gnd");
    let mut nets: Vec<String> = ["gnd", "five", "vcc", "ser", "srclk", "rclk"]
        .map(str::to_string)
        .to_vec();
    nets.extend(n1.iter().cloned());
    nets.extend(n2.iter().cloned());
    let mut parts = vec![
        vsrc("five", "five", "gnd", val(5.0, "V")),
        vsrc("vcc", "vcc", "gnd", val(5.0, "V")),
        vsrc("ser", "ser", "gnd", val(0.0, "V")),
        vsrc("srclk", "srclk", "gnd", val(0.0, "V")),
        vsrc("rclk", "rclk", "gnd", val(0.0, "V")),
        p1,
        p2,
        resistor("oe_pull", "five", "b_qhp", 1_000.0),
    ];
    parts.extend(l1);
    parts.extend(
        l2.into_iter()
            .filter(|p| p["name"] != "b_qhp_up" && p["name"] != "b_qhp_dn"),
    );
    let tran = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": MS, "max_step_ps": 100 * US, "grid_ps": 100 * US } },
        "ground": "gnd",
        "nets": nets,
        "parts": parts,
    });
    let mut op = tran.clone();
    op["analysis"] = serde_json::json!({ "op": {} });

    let op_run = orbe_engine::run(
        &serde_json::to_vec(&op).unwrap(),
        orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
    );
    assert!(
        op_run.results.diagnostics().is_empty(),
        "op diags: {:?}",
        op_run.results.diagnostics()
    );
    let obs: serde_json::Value =
        serde_json::from_slice(op_run.folder.file("observations.json").unwrap()).unwrap();
    let oe_v = obs["op"]["#net.b_qhp"].as_f64().unwrap();
    assert!(oe_v < 0.3, "expected b_qhp driven low in op, got {oe_v}");
    let v: Vec<f64> = n1
        .iter()
        .map(|q| obs["op"][format!("#net.{q}")].as_f64().unwrap())
        .collect();
    assert_eq!(pattern_of(&v), ZERO_PAT, "op u1 with chained OE");

    let tr_bytes = serde_json::to_vec(&tran).unwrap();
    let tr_run = orbe_engine::run(
        &tr_bytes,
        orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
    );
    let tr_obs: serde_json::Value =
        serde_json::from_slice(tr_run.folder.file("observations.json").unwrap()).unwrap();
    let v: Vec<f64> = n1
        .iter()
        .map(|q| tr_obs["op"][format!("#net.{q}")].as_f64().unwrap())
        .collect();
    assert_eq!(pattern_of(&v), ZERO_PAT, "tran op u1 with chained OE");

    let session = Session::open_json(&tr_bytes, &Blobs::new()).unwrap();
    let v: Vec<f64> = n1
        .iter()
        .map(|q| amps(&session, &format!("#net.{q}")))
        .collect();
    assert_eq!(pattern_of(&v), ZERO_PAT, "session t=0 u1 with chained OE");

    let names: Vec<&str> = n1.iter().map(String::as_str).collect();
    let checks = [1, 1_000, 14 * NS, 16 * NS, 22 * NS, 24 * NS, US];
    let got = probe_doc_splits(&tran, MS, 100 * US, &checks, &names);
    for (&c, v) in checks.iter().zip(&got) {
        assert_eq!(pattern_of(v), ZERO_PAT, "tran u1 at {c} ps");
    }
}

/// When u1 loses VCC at the same instant u2 gains VCC, and u2's OE is u1's QA with a pull-up,
/// u1 releasing QA pulls u2's OE high in that same power-up instant; u2 must come up off (Z)
/// from te + 1 ps with no 23 ns low-drive glitch.
#[test]
fn hc595_release_and_powerup_same_solve() {
    let te = MS;
    for (label, v1, v2, powerup) in [
        (
            "same instant",
            steps_wave(5.0, &[(te, 0.0)]),
            steps_wave(0.0, &[(te, 5.0)]),
            te,
        ),
        (
            "u2 later",
            steps_wave(5.0, &[(te, 0.0)]),
            steps_wave(0.0, &[(te + 100 * NS, 5.0)]),
            te + 100 * NS,
        ),
    ] {
        let (p1, l1, n1) = hc595_chip_with_loads("u1", "a_", "vcc1", "gnd");
        let (p2, l2, n2) = hc595_chip_with_loads("u2", "b_", "vcc2", "a_qa");
        let mut nets: Vec<String> = ["gnd", "five", "vcc1", "vcc2", "ser", "srclk", "rclk"]
            .map(str::to_string)
            .to_vec();
        nets.extend(n1.iter().cloned());
        nets.extend(n2.iter().cloned());
        let mut parts = vec![
            vsrc("five", "five", "gnd", val(5.0, "V")),
            vsrc("vcc1", "vcc1", "gnd", v1),
            vsrc("vcc2", "vcc2", "gnd", v2),
            vsrc("ser", "ser", "gnd", val(0.0, "V")),
            vsrc("srclk", "srclk", "gnd", val(0.0, "V")),
            vsrc("rclk", "rclk", "gnd", val(0.0, "V")),
            p1,
            p2,
            resistor("oe_pull", "five", "a_qa", 1_000.0),
        ];
        parts.extend(
            l1.into_iter()
                .filter(|p| p["name"] != "a_qa_up" && p["name"] != "a_qa_dn"),
        );
        parts.extend(l2);
        let doc = serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": { "transient": { "stop_ps": 2 * MS, "max_step_ps": 100 * US, "grid_ps": 500 * US } },
            "ground": "gnd",
            "nets": nets,
            "parts": parts,
        });
        let checks = powerup_checks(powerup);
        let mut names: Vec<&str> = n2.iter().map(String::as_str).collect();
        names.push("a_qa");
        let got = probe_doc_splits(&doc, 2 * MS, 500 * US, &checks, &names);
        for (&c, v) in checks.iter().zip(&got) {
            if c == powerup - 1 || c == powerup {
                assert_eq!(pattern_of(v), OFF_PAT, "{label} before power-up at {c} ps");
            } else {
                assert!(
                    v[9] > 4.9,
                    "{label} expected u2.OE pulled high at {c} ps, got {}",
                    v[9]
                );
                assert_eq!(
                    pattern_of(v),
                    OE_OFF_ZERO_PAT,
                    "{label} u2 at {c} ps (OE={:.3} V)",
                    v[9]
                );
            }
        }
    }
}
