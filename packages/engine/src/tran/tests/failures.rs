use std::ops::RangeInclusive;

use orbe_model::Time;

use crate::netlist::Netlist;

use crate::diagnostic::Diagnostic;

use super::super::*;
use super::fixtures::*;
use crate::session::Budget;
use crate::{Session, Status};

/// `failed` is `want` as JSON, where `N` stands for the iterations it took, which `within`
/// holds. The count adds up over every try, and each try takes at least one iteration, so the
/// least is the number of tries. The most is what the solver takes today: fewer is no loss, and
/// more is a slower solver.
fn assert_failed_within(within: RangeInclusive<u64>, failed: &Diagnostic, want: &str) {
    let text = serde_json::to_string(failed).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let took = value["data"]["iterations"].as_u64().unwrap();
    assert!(within.contains(&took), "{took} iterations: {text}");
    let text = text
        .replace(&format!("after {took} iterations"), "after N iterations")
        .replace(&format!("\"iterations\":{took},"), "\"iterations\":N,");
    assert_eq!(text, want);
}

/// One Newton iteration per step converges only where nothing moves: before the edge.
#[test]
fn a_step_that_fails_down_to_one_picosecond_ends_the_run_at_the_last_accepted_time() {
    let netlist = fast_discharge(false);
    let mut diagnostics = Vec::new();
    let outcome = run_with(
        &netlist,
        &transient(&netlist),
        Vec::new(),
        Budget { step: 1, ..BUDGET },
        Rows::Grid,
        &mut diagnostics,
    );
    assert_eq!(reached(&outcome), Time::from_ps(1_000_000));
    let [failed] = diagnostics.as_slice() else {
        panic!("{diagnostics:?}");
    };
    // From 1 ns, ten steps down to 1 ps, then that step again on backward Euler.
    assert_failed_within(
        11..=11,
        failed,
        r##"{"code":"solver.convergence","severity":"error","refs":["#v1"],"t_ps":1000000,"message":"Newton did not converge at #v1 after N iterations; the time step halved to 1 ps","data":{"gmin":null,"iterations":N,"source_scale":1.0,"step_ps":1}}"##,
    );
}

/// `led_switch` with 10 fF from `vk` to ground, which discharges through the LED
/// after the edge.
fn led_discharge() -> Netlist {
    let json = r#"{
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
              "name": "c1",
              "kind": "capacitor",
              "pins": { "a": "vk", "b": "gnd" },
              "capacitance": { "value": 1e-14, "unit": "F" },
              "initial": null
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
        }"#;
    crate::netlist::parse(json.as_bytes()).unwrap()
}

/// The edge dumps 10 fF at 5 V into the LED in femtoseconds, so even a 1 ps step moves
/// the junction far. Two Newton iterations per step do not reach it.
#[test]
fn a_junction_step_that_fails_down_to_one_picosecond_names_the_junction() {
    let netlist = led_discharge();
    let mut diagnostics = Vec::new();
    let outcome = run_with(
        &netlist,
        &transient(&netlist),
        Vec::new(),
        Budget { step: 2, ..BUDGET },
        Rows::Grid,
        &mut diagnostics,
    );
    assert_eq!(outcome.trace.unwrap().end(), Some(Time::from_ps(1_000_000)));
    let [failed] = diagnostics.as_slice() else {
        panic!("{diagnostics:?}");
    };
    // The same eleven tries, of one or two iterations each.
    assert_failed_within(
        11..=22,
        failed,
        r##"{"code":"solver.convergence","severity":"error","refs":["#led1"],"t_ps":1000000,"message":"Newton did not converge at #led1 after N iterations; the time step halved to 1 ps","data":{"gmin":null,"iterations":N,"source_scale":1.0,"step_ps":1}}"##,
    );
    let mut diagnostics = Vec::new();
    let outcome = run(&netlist, &transient(&netlist), Rows::Grid, &mut diagnostics);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(outcome.trace.unwrap().end(), Some(Time::from_ps(2_000_000)));
}

#[test]
fn the_same_circuit_converges_with_the_step_budget() {
    let netlist = fast_discharge(false);
    let mut diagnostics = Vec::new();
    let outcome = run(&netlist, &transient(&netlist), Rows::Grid, &mut diagnostics);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(outcome.observations.end(), Some(Time::from_ps(2_000_000)));
    assert_eq!(outcome.trace.unwrap().end(), Some(Time::from_ps(2_000_000)));
}

#[test]
fn a_restart_that_fails_keeps_the_edge_row_and_names_the_edge() {
    let netlist = led_switch();
    let mut diagnostics = Vec::new();
    let outcome = run_with(
        &netlist,
        &transient(&netlist),
        Vec::new(),
        Budget {
            restart: 1,
            ..BUDGET
        },
        Rows::Grid,
        &mut diagnostics,
    );
    assert_eq!(reached(&outcome), Time::from_ps(1_000_000));
    // The edge at the end never took effect, so it is not listed.
    let switches = outcome.observations.switches().unwrap();
    assert_eq!(switches[&"#sw1".parse().unwrap()], []);
    let [failed] = diagnostics.as_slice() else {
        panic!("{diagnostics:?}");
    };
    // Plain Newton, then a try with gmin and one with the sources stepped.
    assert_failed_within(
        3..=3,
        failed,
        r##"{"code":"solver.convergence","severity":"error","refs":["#led1"],"t_ps":1000000,"message":"Newton did not converge at #led1 after N iterations in the restart solve at 1000000 ps; source stepping reached 0","data":{"gmin":null,"iterations":N,"source_scale":0.0}}"##,
    );
}

/// A source step from 0 V to 1e200 V at 5000 ps. The grid is 10000 and the stop is
/// 20000, so 5000 is neither a row time nor the stop.
fn huge_step() -> (Netlist, &'static [u8]) {
    let json = br#"{
      "version": 1,
      "seed": 0,
      "analysis": { "transient": { "stop_ps": 20000, "max_step_ps": 10000, "grid_ps": 10000 } },
      "ground": "gnd",
      "nets": ["gnd", "vin"],
      "parts": [
        {
          "name": "v1",
          "kind": "voltage_source",
          "pins": { "p": "vin", "n": "gnd" },
          "voltage": {
            "kind": "step",
            "initial": { "value": 0.0, "unit": "V" },
            "final": { "value": 1e200, "unit": "V" },
            "at_ps": 5000
          }
        },
        {
          "name": "c1",
          "kind": "capacitor",
          "pins": { "a": "vin", "b": "gnd" },
          "capacitance": { "value": 1e-9, "unit": "F" },
          "initial": null
        }
      ]
    }"#;
    (crate::netlist::parse(json).unwrap(), json)
}

#[test]
fn an_off_grid_failure_keeps_that_accepted_step_as_its_last_row() {
    let (netlist, json) = huge_step();
    let run_one = |rows| {
        let mut diagnostics = Vec::new();
        let outcome = run(&netlist, &transient(&netlist), rows, &mut diagnostics);
        (outcome, diagnostics)
    };
    let (grid, grid_diagnostics) = run_one(Rows::Grid);
    let (steps, step_diagnostics) = run_one(Rows::Steps);
    let end = reached(&grid);
    assert_eq!(end, Time::from_ps(5_000));
    assert_eq!(reached(&steps), end);
    assert_ne!(end.as_ps() % transient(&netlist).grid, 0);
    assert_ne!(end, transient(&netlist).stop);
    let [failed] = grid_diagnostics.as_slice() else {
        panic!("{grid_diagnostics:?}");
    };
    assert_eq!(failed.code(), "solver.nonfinite");
    assert_eq!(failed.refs(), vec!["#c1".parse().unwrap()]);
    assert_eq!(failed.at(), Some(end));
    assert_eq!(step_diagnostics[0].code(), failed.code());
    assert_eq!(step_diagnostics[0].at(), failed.at());
    let trace = grid.trace.unwrap();
    assert_eq!(
        trace.time().iter().map(|t| t.as_ps()).collect::<Vec<_>>(),
        [0, 5_000]
    );
    let vin = trace
        .columns()
        .iter()
        .position(|reference| reference.to_string() == "#net.vin")
        .unwrap();
    assert_eq!(trace.column(vin).last().copied(), Some(0.0));
    let results = crate::run_folder::Results::new(grid.observations, Some(trace), grid_diagnostics);
    let folder = crate::run_folder::render(
        json,
        Some(&netlist),
        &results,
        crate::timestamp::Timestamp::from_unix_seconds(0),
    );
    let index: serde_json::Value =
        serde_json::from_slice(folder.file("traces/index.json").unwrap()).unwrap();
    assert_eq!(index["end_ps"], end.as_ps());
    let time = folder.file("traces/time.u64").unwrap();
    let last = time.len() - 8;
    let written = u64::from_le_bytes(time[last..].try_into().unwrap());
    assert_eq!(written, end.as_ps());
    let observations: serde_json::Value =
        serde_json::from_slice(folder.file("observations.json").unwrap()).unwrap();
    assert_eq!(observations["end_ps"], end.as_ps());
}

/// `led_switch` plus 10 ohm from `vcc` to ground, rated 0.1 mW. That resistor is over from
/// t = 0, and its 10.2 ms filter crosses after about 0.1 mW / 2.5 W of that, 0.408 us. The
/// switch still closes at 1 us.
fn led_switch_over_from_the_start() -> Netlist {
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
              "name": "rbleed",
              "kind": "resistor",
              "pins": { "a": "vcc", "b": "gnd" },
              "resistance": { "value": 10.0, "unit": "ohm" },
              "ratings": { "power": { "value": 0.0001, "unit": "W" } }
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

fn rated_power(session: &Session) -> crate::diagnostic::Excursion {
    session
        .diagnostics()
        .into_iter()
        .find_map(|diagnostic| match diagnostic {
            Diagnostic::RatingPower(excursion) => Some(*excursion),
            _ => None,
        })
        .expect("rating.power")
}

/// The ratings `session` is over now at its probe, as `(code, ref, held_ps set)`.
fn over_now(session: &Session) -> Vec<(&'static str, String, bool)> {
    session
        .over_ratings(&session.probe().unwrap())
        .iter()
        .map(|d| (d.code(), d.refs()[0].to_string(), d.over_now()))
        .collect()
}

/// A session that faults on the step after t = 0 has no rating sample, because the t = 0 row is
/// none. One that runs keeps each rating it sampled before the fault.
#[test]
fn a_faulted_session_keeps_ratings_sampled_before_the_fault() {
    let netlist = led_switch_over_from_the_start();
    let limited = open(&netlist, Vec::new(), Budget { steps: 0, ..BUDGET });
    assert_eq!(limited.status(), Status::Faulted);
    assert_eq!(limited.now(), Time::ZERO);
    assert_eq!(limited.fault().unwrap().code(), "solver.step_limit");
    assert!(
        limited
            .diagnostics()
            .iter()
            .all(|diagnostic| !diagnostic.code().starts_with("rating."))
    );
    assert_eq!(over_now(&limited), []);

    let mut restarted = open(
        &netlist,
        Vec::new(),
        Budget {
            restart: 1,
            ..BUDGET
        },
    );
    assert_eq!(restarted.status(), Status::Running);
    assert!(
        restarted
            .diagnostics()
            .iter()
            .all(|diagnostic| !diagnostic.code().starts_with("rating."))
    );
    assert_eq!(
        over_now(&restarted),
        [("rating.power", "#rbleed.p".to_string(), true)]
    );
    let edge = Time::from_ps(1_000_000);
    assert_eq!(
        restarted.advance_to(transient(&netlist).stop),
        Status::Faulted
    );
    assert_eq!(restarted.now(), edge);
    let fault = restarted.fault().unwrap();
    assert_eq!(fault.code(), "solver.convergence");
    assert_eq!(fault.at(), Some(edge));
    let power = rated_power(&restarted);
    assert!(
        power.first > Time::from_ps(400_000) && power.first < Time::from_ps(500_000),
        "{:?}",
        power.first
    );
    assert_eq!(power.over_ps, Some(edge.as_ps() - power.first.as_ps()));
    assert!(power.peak > power.limit);
    assert_eq!(power.held_ps, None);
    assert!(
        restarted
            .diagnostics()
            .iter()
            .all(|diagnostic| diagnostic.code() != "solver.convergence")
    );
}
