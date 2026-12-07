//! A pin edge on a supply rail whose stores answer it within picoseconds. An ATmega328P runs
//! `toggle.S`, which toggles PB5 at cycle 4 and every 100 cycles after, 6.25 us apart. Its rail is
//! fed from an ideal 5 V source through the 0.15 ohm of a USB fuse, and either through an Uno's
//! FDN340P with its gate held low or onto 100 nF.
//!
//! A step from an edge's restart solve reads the slopes the restart gave each store, which
//! carry the whole jump the edge gave it. On the FDN340P's caps that jump decays within tens of
//! picoseconds. The step's filtered estimate lets a long first step through it, so each edge
//! takes about one landing, where an estimate that charges the held jump at the step's length
//! creeps through the first nanosecond and takes about 95. On 100 nF the rail's 15 ns dip is
//! a real mode, and the steps still follow it.

use orbe_model::Time;

use crate::runs::common::repo;
use orbe_engine::blob::Blobs;
use orbe_engine::finite::Finite;
use orbe_engine::name::{Name, Ref};
use orbe_engine::netlist::{self, Appended};
use orbe_engine::{Input, Session, Setting, Status};

/// A cycle of the 16 MHz crystal.
const CYCLE_PS: u64 = 62_500;
/// `toggle.S`'s first PB5 toggle, and its period, in cycles.
const FIRST_CYCLES: u64 = 4;
const PERIOD_CYCLES: u64 = 100;
/// 2 ms: 321 PB5 edges.
const STOP_PS: u64 = 2_000_000_000;
/// The step cap of the reference runs. Each lands at least 3 times within a 6.25 us gap.
const REFERENCE_STEP_PS: u64 = 20_000;

/// What sits between the fuse and the chip's VCC.
#[derive(Clone, Copy, Debug)]
enum Rail {
    /// The Uno's Q1, an FDN340P (onsemi FDN340P/D, Rev. 9, May 2025, as
    /// `parts/pmos-fdn340p-sot23` cites it), source on the fuse, drain on VCC, gate on ground.
    Pmos,
    /// 100 nF from VCC to ground, the fuse straight onto VCC.
    Cap,
}

/// What PB5 drives.
#[derive(Clone, Copy, Debug)]
enum Load {
    /// Nothing. Only the solver's 1e-12 S to ground at the pin moves on an edge, a few pA.
    Open,
    /// A resistor to ground, in ohm.
    Resistor(f64),
    /// A resistor in ohm into `atmega-blink`'s LED.
    Led(f64),
}

fn resistor(name: &str, a: &str, b: &str, ohm: f64) -> serde_json::Value {
    serde_json::json!({
        "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
        "resistance": { "value": ohm, "unit": "ohm" }, "ratings": { "power": null },
    })
}

/// `atmega-blink` running `toggle.hex`, its 5 V source and LED replaced by `rail` and `load`.
fn netlist(rail: Rail, load: Load, stop_ps: u64, max_step_ps: u64) -> serde_json::Value {
    let mut doc: serde_json::Value = serde_json::from_slice(
        &std::fs::read(repo(
            "packages/engine/tests/circuits/atmega-blink/netlist.json",
        ))
        .unwrap(),
    )
    .unwrap();
    let parts = doc["parts"].as_array().unwrap().clone();
    let led = parts
        .iter()
        .find(|part| part["name"] == "led1")
        .unwrap()
        .clone();
    let mut parts: Vec<serde_json::Value> = parts
        .into_iter()
        .filter(|part| !["v1", "r1", "led1"].contains(&part["name"].as_str().unwrap()))
        .collect();
    let chip = parts.iter_mut().find(|part| part["name"] == "u1").unwrap();
    chip["firmware"] = std::fs::read_to_string(repo("packages/engine/tests/firmware/toggle.hex"))
        .unwrap()
        .into();
    let mut nets: Vec<serde_json::Value> = doc["nets"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|net| *net != "vled")
        .cloned()
        .collect();
    nets.push("vusb".into());
    parts.push(serde_json::json!({
        "name": "v1", "kind": "voltage_source", "pins": { "p": "vusb", "n": "gnd" },
        "voltage": { "value": 5.0, "unit": "V" },
    }));
    match rail {
        Rail::Pmos => {
            nets.push("vs".into());
            parts.push(resistor("fuse", "vusb", "vs", 0.15));
            parts.push(serde_json::json!({
                "name": "q1", "kind": "pmos",
                "pins": { "drain": "vcc", "gate": "gnd", "source": "vs" },
                "threshold_voltage": { "value": 0.8, "unit": "V" },
                "transconductance_parameter": { "value": 4.579, "unit": "A/V^2" },
                "channel_length_modulation": { "value": 0.0, "unit": "1/V" },
                "body_diode_forward_voltage": { "value": 0.7, "unit": "V" },
                "gate_source_capacitance": { "value": 7.23e-10, "unit": "F" },
                "gate_drain_capacitance": { "value": 5.6e-11, "unit": "F" },
                "drain_source_capacitance": { "value": 6.5e-11, "unit": "F" },
                "ratings": { "current": null, "power": null },
            }));
        }
        Rail::Cap => {
            parts.push(resistor("fuse", "vusb", "vcc", 0.15));
            parts.push(serde_json::json!({
                "name": "crail", "kind": "capacitor", "pins": { "a": "vcc", "b": "gnd" },
                "capacitance": { "value": 1e-7, "unit": "F" }, "initial": null,
            }));
        }
    }
    match load {
        Load::Open => {}
        Load::Resistor(ohm) => parts.push(resistor("rl", "pb5", "gnd", ohm)),
        Load::Led(ohm) => {
            nets.push("vled".into());
            parts.push(resistor("rl", "pb5", "vled", ohm));
            parts.push(led);
        }
    }
    doc["parts"] = parts.into();
    doc["nets"] = nets.into();
    doc["analysis"] = serde_json::json!({ "transient": {
        "stop_ps": stop_ps, "max_step_ps": max_step_ps, "grid_ps": stop_ps / 20,
    }});
    doc
}

fn parse(doc: &serde_json::Value) -> netlist::Netlist {
    netlist::parse(doc.to_string().as_bytes()).unwrap()
}

/// PB5's toggles before `stop_ps`.
fn edges(stop_ps: u64) -> u64 {
    (stop_ps - FIRST_CYCLES * CYCLE_PS).div_ceil(PERIOD_CYCLES * CYCLE_PS)
}

/// The restarts before `stop_ps`: PB5 driven low at cycle 2, then each toggle.
fn restarts(stop_ps: u64) -> u64 {
    1 + edges(stop_ps)
}

/// Every accepted step's time and `#net.vcc`.
fn vcc_steps(doc: &serde_json::Value) -> Vec<(u64, f64)> {
    let results = orbe_engine::simulate_steps(&parse(doc));
    assert!(
        results.diagnostics().is_empty(),
        "{:?}",
        results.diagnostics()
    );
    let trace = results.trace().unwrap();
    let vcc: Ref = "#net.vcc".parse().unwrap();
    let column = trace.columns().iter().position(|r| *r == vcc).unwrap();
    (trace.time().iter().map(|at| at.as_ps()))
        .zip(trace.column(column).iter().copied())
        .collect()
}

/// `#net.vcc` at `at` on the line between the steps around it.
fn at(steps: &[(u64, f64)], at: u64) -> f64 {
    let k = steps.partition_point(|&(t, _)| t < at);
    let (t1, v1) = steps[k];
    if t1 == at || k == 0 {
        return v1;
    }
    let (t0, v0) = steps[k - 1];
    v0 + (v1 - v0) * (at - t0) as f64 / (t1 - t0) as f64
}

/// The run's landings and restarts, with the run's diagnostics checked empty.
fn landings(doc: &serde_json::Value) -> (u64, u64) {
    let (results, stats) = orbe_engine::simulate_stats(&parse(doc));
    assert!(
        results.diagnostics().is_empty(),
        "{:?}",
        results.diagnostics()
    );
    (stats.landings, stats.restarts)
}

/// Each landing of the run against the 20 ns reference at the same time, where the reference
/// is read on the line between its own steps, at most 1e-4 of the rail's swing apart. Returns
/// the swing.
fn assert_follows_the_reference(rail: Rail, load: Load) -> f64 {
    let steps = vcc_steps(&netlist(rail, load, STOP_PS, STOP_PS));
    let reference = vcc_steps(&netlist(rail, load, STOP_PS, REFERENCE_STEP_PS));
    let lo = reference
        .iter()
        .map(|&(_, v)| v)
        .fold(f64::INFINITY, f64::min);
    let hi = reference
        .iter()
        .map(|&(_, v)| v)
        .fold(f64::NEG_INFINITY, f64::max);
    // The first 2 us charge the rail from 0 V.
    let settled = |&&(t, _): &&(u64, f64)| t > 2_000_000;
    let swing = (reference.iter().filter(settled))
        .map(|&(_, v)| v)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        });
    let swing = swing.1 - swing.0;
    assert!(hi > lo);
    let worst = (steps.iter().filter(settled))
        .map(|&(t, v)| (v - at(&reference, t)).abs())
        .fold(0.0, f64::max);
    assert!(
        worst <= 1e-4 * swing,
        "{rail:?} {load:?}: {worst:e} V off the reference, swing {swing:e} V"
    );
    swing
}

/// 47 kohm on PB5 is about 106 uA on each edge, as an HD44780's pull-ups take from an Uno's
/// 5 V rail. The FDN340P's caps answer it within tens of picoseconds, and each edge takes about
/// one landing. With the estimate unfiltered on those caps the run took 30422 landings.
#[test]
fn a_pin_edge_on_a_pmos_switched_rail_takes_about_one_landing() {
    let load = Load::Resistor(47_000.0);
    let (landings, restarts) = landings(&netlist(Rail::Pmos, load, STOP_PS, STOP_PS));
    assert_eq!(restarts, self::restarts(STOP_PS));
    assert!(
        landings <= 2 * restarts,
        "{landings} landings for {restarts} edges"
    );
    assert_follows_the_reference(Rail::Pmos, load);
}

/// With PB5 open, an edge moves only the few picoamps the solver's 1e-12 S to ground at the
/// pin takes from the rail. Each edge takes one landing, where the unfiltered estimate took 11.
#[test]
fn an_open_pin_edge_on_a_pmos_switched_rail_takes_one_landing() {
    let (landings, restarts) = landings(&netlist(Rail::Pmos, Load::Open, STOP_PS, STOP_PS));
    assert_eq!(restarts, self::restarts(STOP_PS));
    assert!(
        landings <= restarts + 20,
        "{landings} landings for {restarts} edges"
    );
}

/// 100 nF behind 0.15 ohm is a 15 ns mode, and 1 kohm on PB5 dips the rail by 0.75 mV on each
/// rising edge. The dip is real, so the steps follow it: its depth is the 20 ns reference's,
/// and each edge still takes over a hundred landings.
#[test]
fn a_100_nf_rail_still_follows_its_15_ns_dip() {
    let load = Load::Resistor(1_000.0);
    let swing = assert_follows_the_reference(Rail::Cap, load);
    assert!(swing > 5e-4, "the dip is {swing:e} V");
    let (landings, restarts) = landings(&netlist(Rail::Cap, load, STOP_PS, STOP_PS));
    assert!(
        landings > 100 * restarts,
        "{landings} landings for {restarts} edges"
    );
}

/// Each column's integral at the run's end, from a session.
fn integrals(doc: &serde_json::Value) -> (Vec<Ref>, Vec<f64>) {
    let mut session = Session::open_json(doc.to_string().as_bytes(), &Blobs::new()).unwrap();
    assert_eq!(session.advance_to(Time::from_ps(u64::MAX)), Status::Stopped);
    let probe = session.probe();
    (probe.refs().to_vec(), probe.integrals().to_vec())
}

/// The first step after an edge, lengthened past what the FDN340P caps' slopes allow, starts on
/// the restart solve, which holds the rail's caps across the edge, so the fuse there still
/// carries the current from before it. The step's own formula, backward Euler, reads its end
/// over the whole step, and so does its integral. The LED's charge and the fuse's over the run
/// are then within 1e-6 of a run capped at 1 ns, whose first step after an edge is never
/// lengthened. A trapezoid from the restart solve's row counted the fuse's jump over each long
/// step.
#[test]
fn the_charge_over_a_lengthened_first_step_is_a_short_steps() {
    let load = Load::Led(47_000.0);
    let lengthened = netlist(Rail::Pmos, load, STOP_PS, STOP_PS);
    let (landings, restarts) = self::landings(&lengthened);
    let (refs, got) = integrals(&lengthened);
    let (_, want) = integrals(&netlist(Rail::Pmos, load, STOP_PS, REFERENCE_STEP_PS));
    for name in ["#led1.i", "#fuse.i"] {
        let r: Ref = name.parse().unwrap();
        let k = refs.iter().position(|x| *x == r).unwrap();
        let off = (got[k] - want[k]).abs() / want[k].abs();
        assert!(
            off <= 1e-6,
            "{name}: {} against {}, {off:e} off",
            got[k],
            want[k]
        );
    }
    assert!(landings <= 2 * restarts, "{landings} for {restarts}");
}

/// A session split 1 ps and 1 ns after each edge, where the first step is lengthened, reads
/// the batch run at every grid row, bit for bit. An input applied 1 ps after an edge solves
/// the held long step again from the restart, and the run reads the batch run of the netlist
/// with that input where it landed.
#[test]
fn a_split_right_after_an_edge_reads_the_batch() {
    let stop = 200_000_000;
    let doc = netlist(Rail::Pmos, Load::Resistor(47_000.0), stop, stop);
    let grid = stop / 20;
    let edge = |k: u64| (FIRST_CYCLES + PERIOD_CYCLES * k) * CYCLE_PS;
    let mut stops: Vec<u64> = (1..=20).map(|k| k * grid).collect();
    for k in 0..edges(stop) {
        stops.extend([edge(k) + 1, edge(k) + 1_000]);
    }
    stops.retain(|&at| at <= stop);
    stops.sort_unstable();
    stops.dedup();
    let mut landed = parse(&doc);
    let v1 = Name::new("v1").unwrap();
    let id = landed.part_id(&v1).unwrap();
    let mut session = Session::open_json(doc.to_string().as_bytes(), &Blobs::new()).unwrap();
    let mut rows = Vec::new();
    let mut applied = false;
    for &at in &stops {
        let status = session.advance_to(Time::from_ps(at));
        assert_eq!(
            status,
            if at == stop {
                Status::Stopped
            } else {
                Status::Running
            }
        );
        if at % grid == 0 {
            let probe = session.probe();
            let values: Vec<(Ref, u64)> = (probe.refs().iter().cloned())
                .zip(probe.values().iter().map(|v| v.get().to_bits()))
                .collect();
            rows.push((at, values));
        }
        if !applied && at == edge(10) + 1 {
            let value = Finite::new(4.9).unwrap();
            let input = Input {
                part: v1.clone(),
                at: session.now(),
                setting: Setting::Level {
                    field: "voltage".to_string(),
                    value,
                },
            };
            let landing = session.apply(&input).unwrap();
            landed.append(
                id,
                landing.at,
                Appended::Level {
                    field: "voltage".to_string(),
                    value,
                },
            );
            applied = true;
        }
    }
    assert!(applied);
    let results = orbe_engine::simulate(&landed);
    assert!(
        results.diagnostics().is_empty(),
        "{:?}",
        results.diagnostics()
    );
    let trace = results.trace().unwrap();
    for (at, values) in rows {
        let row = (at / grid) as usize;
        assert_eq!(trace.time()[row].as_ps(), at);
        for (k, column) in trace.columns().iter().enumerate() {
            let read = values.iter().find(|(r, _)| r == column).unwrap().1;
            assert_eq!(read, trace.column(k)[row].to_bits(), "{column} at {at} ps");
        }
    }
}
