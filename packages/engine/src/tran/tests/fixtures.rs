use crate::netlist::{Analysis, Netlist};

use super::super::*;
use crate::active;
use crate::session::Budget;

/// A 5 V source, 220 ohm and an LED onto a switch that closes at 1 us.
pub(super) fn led_switch() -> Netlist {
    crate::netlist::parse(
        br#"{
          "version": 1,
          "seed": 0,
          "analysis": { "transient": { "stop_ps": 2000000, "max_step_ps": 100000, "grid_ps": 100000 } },
          "ground": "gnd",
          "nets": ["gnd", "vcc", "vk", "vbtn"],
          "parts": [
            {
              "name": "v1",
              "kind": "voltage_source",
              "pins": { "p": "vcc", "n": "gnd" },
              "voltage": { "value": 5.0, "unit": "V" }
            },
            {
              "name": "r1",
              "kind": "resistor",
              "pins": { "a": "vcc", "b": "vk" },
              "resistance": { "value": 220.0, "unit": "ohm" },
              "ratings": { "power": null }
            },
            {
              "name": "led1",
              "kind": "led",
              "pins": { "anode": "vk", "cathode": "vbtn" },
              "saturation_current": { "value": 6.711e-10, "unit": "A" },
              "emission_coefficient": { "value": 4.427, "unit": "1" },
              "series_resistance": { "value": 2.115, "unit": "ohm" },
              "ratings": { "current": null, "power": null }
            },
            {
              "name": "sw1",
              "kind": "switch",
              "pins": { "a": "vbtn", "b": "gnd" },
              "on_resistance": { "value": 0.1, "unit": "ohm" },
              "off_resistance": { "value": 1e9, "unit": "ohm" },
              "initial": "open",
              "events": [{ "t_ps": 1000000, "state": "closed" }],
              "bounce": null
            }
          ]
        }"#,
    )
    .unwrap()
}

pub(super) fn transient(netlist: &Netlist) -> Transient {
    let Analysis::Transient(transient) = netlist.analysis() else {
        panic!("not a transient");
    };
    *transient
}

/// 1 V through 1 kohm into 1 pF, and a 1 kohm switch across it that closes at 1 us.
/// The capacitor then discharges with a 0.5 ns time constant. `bleed` adds 10 ohm
/// across the source, rated 1 uW. Its 0.1 W crosses that over the window by 0.102 us.
pub(super) fn fast_discharge(bleed: bool) -> Netlist {
    let bleeder = if bleed {
        r#"{
              "name": "rbleed",
              "kind": "resistor",
              "pins": { "a": "vcc", "b": "gnd" },
              "resistance": { "value": 10.0, "unit": "ohm" },
              "ratings": { "power": { "value": 1e-6, "unit": "W" } }
            },"#
    } else {
        ""
    };
    let json = format!(
        r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "transient": {{ "stop_ps": 2000000, "max_step_ps": 100000, "grid_ps": 100000 }} }},
          "ground": "gnd",
          "nets": ["gnd", "vcc", "vout"],
          "parts": [
            {{
              "name": "v1",
              "kind": "voltage_source",
              "pins": {{ "p": "vcc", "n": "gnd" }},
              "voltage": {{ "value": 1.0, "unit": "V" }}
            }},
            {bleeder}
            {{
              "name": "r1",
              "kind": "resistor",
              "pins": {{ "a": "vcc", "b": "vout" }},
              "resistance": {{ "value": 1000.0, "unit": "ohm" }},
              "ratings": {{ "power": null }}
            }},
            {{
              "name": "c1",
              "kind": "capacitor",
              "pins": {{ "a": "vout", "b": "gnd" }},
              "capacitance": {{ "value": 1e-12, "unit": "F" }},
              "initial": null
            }},
            {{
              "name": "s1",
              "kind": "switch",
              "pins": {{ "a": "vout", "b": "gnd" }},
              "on_resistance": {{ "value": 1000.0, "unit": "ohm" }},
              "off_resistance": {{ "value": 1e9, "unit": "ohm" }},
              "initial": "open",
              "events": [{{ "t_ps": 1000000, "state": "closed" }}],
              "bounce": null
            }}
          ]
        }}"#
    );
    crate::netlist::parse(json.as_bytes()).unwrap()
}

/// The observations of a run that ended early hold what it reached: `end` is the last row,
/// `op` is row 0, every switch edge is before `end`, and the logic summary is the trace's.
/// Returns `end`.
pub(super) fn reached(outcome: &Outcome) -> Time {
    let trace = outcome.trace.as_ref().unwrap();
    let Observations::Transient {
        end,
        op,
        switches,
        logic,
        ..
    } = &outcome.observations
    else {
        panic!("{:?}", outcome.observations);
    };
    assert_eq!(Some(*end), trace.end());
    for (column, quantity) in trace.columns().iter().enumerate() {
        assert_eq!(
            op.values[quantity].get(),
            trace.column(column)[0],
            "{quantity}"
        );
    }
    assert!(switches.values().flatten().all(|edge| edge.at < *end));
    assert_eq!(logic.as_ref(), trace.logic().map(Logic::summary).as_ref());
    *end
}

/// `run` with `actives` beside the netlist's chips and each solve held to `budget`.
/// It checks no row limit and reports no floating net, because a test chip drives nets the
/// netlist leaves floating.
pub(super) fn run_with(
    netlist: &Netlist,
    transient: &Transient,
    actives: Vec<active::Chip>,
    budget: Budget,
    rows: Rows,
    diagnostics: &mut Vec<Diagnostic>,
) -> Outcome {
    let recorded = match Session::start(
        netlist.clone(),
        transient,
        actives,
        budget,
        Columns::new(netlist),
        Some(rows),
    ) {
        Ok(mut session) => {
            session.warnings.clear();
            Ok(session)
        }
        Err(failure) => Err(Unopened {
            error: failure.error,
            warnings: Vec::new(),
        }),
    };
    to_stop(recorded, transient, diagnostics)
}

/// A clean run with a row at every accepted step.
pub(super) fn run_steps(netlist: &Netlist) -> Trace {
    let mut diagnostics = Vec::new();
    let outcome = run_with(
        netlist,
        &transient(netlist),
        Vec::new(),
        BUDGET,
        Rows::Steps,
        &mut diagnostics,
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    outcome.trace.unwrap()
}

/// Backward Euler for 1 kohm into 1 nF, from `v0`, source at `v_src`. `g_load` is the
/// load on the capacitor, including gmin.
pub(super) fn backward_euler(v_src: f64, v0: f64, h_ps: u64, g_load: f64) -> f64 {
    let h = h_ps as f64 * 1e-12;
    let g_series = 1.0 / 1000.0;
    let c_over_h = 1e-9 / h;
    (g_series * v_src + c_over_h * v0) / (g_series + g_load + c_over_h)
}

/// Variable-step BDF for that RC to `end` through the points of `past`, a time in ps and the
/// voltage there, the newest first. Its order is how many there are.
pub(super) fn bdf(v_src: f64, past: &[(u64, f64)], end: u64, g_load: f64) -> f64 {
    let back = |k: usize| (end - past[k].0) as f64 * 1e-12;
    let g_series = 1.0 / 1000.0;
    let (mut current, mut g) = (g_series * v_src, g_series + g_load);
    for k in 0..past.len() {
        let others = (0..past.len()).filter(|&j| j != k);
        let weight: f64 = others.map(|j| back(j) / (back(j) - back(k))).product();
        g += 1e-9 / back(k);
        current += 1e-9 / back(k) * weight * past[k].1;
    }
    current / g
}

/// A session on the grid, opened with `chips` beside the netlist's.
pub(super) fn open(netlist: &Netlist, chips: Vec<active::Chip>, budget: Budget) -> Session {
    Session::start(
        netlist.clone(),
        &transient(netlist),
        chips,
        budget,
        Columns::new(netlist),
        Some(Rows::Grid),
    )
    .unwrap()
}

/// Each landing has one cause, each stall that ended no run was retried, and the iterations by
/// purpose and by kind of solve each add up to the run solver's.
pub(super) fn assert_counts_add_up(stats: &RunStats) {
    let set = stats.set_by_plan
        + stats.set_by_max_step
        + stats.set_by_breakpoint
        + stats.set_by_chip
        + stats.set_by_watch;
    assert_eq!(set, stats.landings, "{stats:?}");
    assert!(stats.euler_retries <= stats.stalls, "{stats:?}");
    let by_purpose = stats.start_iterations
        + stats.landing_iterations
        + stats.rejected_iterations
        + stats.failed_iterations
        + stats.locate_iterations
        + stats.restart_iterations;
    assert_eq!(by_purpose, stats.iterations, "{stats:?}");
    let by_kind = stats.memo_hits + stats.refactors + stats.repivots + stats.reorders;
    assert_eq!(by_kind, stats.iterations, "{stats:?}");
    assert!(stats.landing_iterations >= stats.landings, "{stats:?}");
    assert!(stats.row_iterations >= stats.row_probes, "{stats:?}");
    let pacing: u64 = stats.pacing.iter().map(|(_, count)| count).sum();
    assert!(pacing <= stats.landings, "{stats:?}");
    let rejecting: u64 = stats.rejecting.iter().map(|(_, count)| count).sum();
    assert!(rejecting <= stats.rejections, "{stats:?}");
    let held = stats.grown_at_cap + stats.error_limited;
    assert!(pacing <= held && held <= stats.landings, "{stats:?}");
    assert!(stats.restart_estimates <= stats.restarts, "{stats:?}");
    assert!(
        stats.restart_estimate_rejections <= stats.rejections,
        "{stats:?}"
    );
    let restart_pacing: u64 = stats.restart_pacing.iter().map(|(_, count)| count).sum();
    assert!(restart_pacing <= stats.restarts, "{stats:?}");
}
