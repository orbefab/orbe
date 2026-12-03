//! A slow RC ramp on a rail that a chip's edges kick, as a reset RC hangs off a board's 3.3 V
//! while a bus runs.

use orbe_model::Drive;

use crate::netlist::Netlist;

use super::super::*;
use super::active::{US, scripted, volts};
use super::fixtures::*;
use crate::active::script::Op;

const R0: f64 = 1.0;
const LOAD: f64 = 10_000.0;
/// The script chip's output stage.
const STAGE: f64 = 25.0;
const R: f64 = 4_700.0;
const C: f64 = 10e-6;
const BURST: u64 = 40_000 * US;
const EVERY: u64 = 2_500_000;
const EDGES: u64 = 400;
const STOP: u64 = BURST + EDGES * EVERY + 100 * US;

/// 5 V through `R0` to `rail`, `LOAD` from `rail` to the chip's `out`, and `R` to `slow`, whose
/// `C` starts at 0 V.
fn kicked_rail() -> Netlist {
    let json = format!(
        r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "transient": {{ "stop_ps": {STOP}, "max_step_ps": 1000000000, "grid_ps": 1000000000 }} }},
          "ground": "gnd",
          "nets": ["gnd", "vcc", "rail", "out", "in", "slow"],
          "parts": [
            {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "vcc", "n": "gnd" }},
              "voltage": {{ "value": 5.0, "unit": "V" }} }},
            {{ "name": "r0", "kind": "resistor", "pins": {{ "a": "vcc", "b": "rail" }},
              "resistance": {{ "value": {R0:?}, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
            {{ "name": "rl", "kind": "resistor", "pins": {{ "a": "rail", "b": "out" }},
              "resistance": {{ "value": {LOAD:?}, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
            {{ "name": "rin", "kind": "resistor", "pins": {{ "a": "in", "b": "gnd" }},
              "resistance": {{ "value": 1000.0, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
            {{ "name": "r", "kind": "resistor", "pins": {{ "a": "rail", "b": "slow" }},
              "resistance": {{ "value": {R:?}, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
            {{ "name": "c", "kind": "capacitor", "pins": {{ "a": "slow", "b": "gnd" }},
              "capacitance": {{ "value": {C:?}, "unit": "F" }},
              "initial": {{ "value": 0.0, "unit": "V" }} }}
          ]
        }}"#
    );
    crate::netlist::parse(json.as_bytes()).unwrap()
}

/// `out` high from 1 us, then low and high in turn every `EVERY` from `BURST`.
fn script() -> Vec<(u64, Op)> {
    let mut script = vec![(US, Op::Drive(Drive::High))];
    for k in 0..EDGES {
        let drive = if k % 2 == 0 { Drive::Low } else { Drive::High };
        script.push((BURST + k * EVERY, Op::Drive(drive)));
    }
    script
}

/// `slow` at `t` ps, solved exactly: the rail is a Thevenin source that holds while `out` holds,
/// so `C` charges on one exponential between each two drive changes.
fn exact(t: u64) -> f64 {
    let mut changes: Vec<(u64, Option<f64>)> = vec![(0, None)];
    for (at, op) in script() {
        let Op::Drive(drive) = op else { unreachable!() };
        let level = if drive == Drive::High { 5.0 } else { 0.0 };
        changes.push((at, Some(level)));
    }
    let mut v = 0.0;
    for (k, &(from, level)) in changes.iter().enumerate() {
        if from >= t {
            break;
        }
        let to = changes.get(k + 1).map_or(t, |&(next, _)| next.min(t));
        let (open, rail) = match level {
            None => (5.0, R0),
            Some(level) => {
                let g = 1.0 / R0 + 1.0 / (LOAD + STAGE);
                ((5.0 / R0 + level / (LOAD + STAGE)) / g, 1.0 / g)
            }
        };
        let tau = (R + rail) * C;
        let span = (to - from) as f64 * 1e-12;
        v = open + (v - open) * libm::exp(-span / tau);
    }
    v
}

/// Each edge moves the ramp's slope by about 2e-4 of itself and its bend is about 1e3 V/s^2, so
/// each edge takes the step to the next and no more. The steps before the burst leave the ramp
/// 2.1e-5 V off its exact value, 4e-6 of its 5 V swing, and the burst's long steps add nothing
/// to that. A first step from the ramp's whole slope took 9 an edge.
#[test]
fn a_slow_ramp_on_a_kicked_rail_takes_at_most_two_steps_an_edge_and_holds_its_closed_form() {
    let netlist = kicked_rail();
    let chip = scripted(&netlist, "out", "in", &script(), None);
    let mut diagnostics = Vec::new();
    let outcome = run_with(
        &netlist,
        &transient(&netlist),
        vec![chip],
        BUDGET,
        crate::tran::Rows::Steps,
        &mut diagnostics,
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let trace = outcome.trace.unwrap();
    let rows = volts(&trace, "slow");
    let landings = rows
        .iter()
        .filter(|&&(t, _)| t > BURST && t <= BURST + EDGES * EVERY)
        .count() as u64;
    assert!(
        landings <= 2 * EDGES,
        "{landings} landings for {EDGES} edges"
    );
    let swing = 5.0;
    let off = |&(t, v): &(u64, f64)| (v - exact(t)).abs();
    let before = rows.iter().rfind(|&&(t, _)| t <= BURST).map(off).unwrap();
    for row in &rows {
        let (t, v) = *row;
        let want = exact(t);
        assert!(off(row) <= 1e-5 * swing, "{v} V at {t} ps against {want} V");
        if t > BURST {
            assert!(
                off(row) <= before + 1e-6 * swing,
                "{v} V at {t} ps against {want} V, {before} V off at the burst"
            );
        }
    }
}
