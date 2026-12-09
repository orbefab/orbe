//! A Mabuchi RF-300FA-12350 at its 3 V nominal, held to the three points of its sheet, and a
//! shaft left to coast, held to the stop time its friction gives.

use crate::common::{column, simulate, trace, transient};

/// The sheet's terminal resistance, 3.0 V over the 0.39 A stall current, ohm.
const OHM: f64 = 7.692;
const KE: f64 = 0.007723;
const KT: f64 = 0.006821;
const INERTIA: f64 = 1.8e-7;
const FRICTION: f64 = 0.0001501;
const RPM_PER_RAD_S: f64 = 60.0 / (2.0 * std::f64::consts::PI);

fn motor(load: f64) -> String {
    format!(
        r#"{{ "name": "m1", "kind": "dc_motor", "pins": {{ "a": "vcc", "b": "gnd" }},
          "resistance": {{ "value": {OHM:?}, "unit": "ohm" }},
          "inductance": {{ "value": 0.001, "unit": "H" }},
          "back_emf_constant": {{ "value": {KE:?}, "unit": "V*s/rad" }},
          "torque_constant": {{ "value": {KT:?}, "unit": "N*m/A" }},
          "inertia": {{ "value": {INERTIA:?}, "unit": "kg*m^2" }},
          "friction_torque": {{ "value": {FRICTION:?}, "unit": "N*m" }},
          "load_torque": {{ "value": {load:?}, "unit": "N*m" }} }}"#
    )
}

/// The current and the speed after 0.5 s on 3 V, about 19 mechanical time constants.
fn settled(load: f64) -> (f64, f64) {
    let json = transient(
        500_000_000_000,
        5_000_000_000,
        r#""gnd", "vcc""#,
        &[&crate::common::source(3.0), &motor(load)],
    );
    let results = simulate(&json);
    let trace = trace(&results);
    let last = |r: &str| *column(trace, r).last().unwrap();
    (last("#m1.i"), last("#m1.rpm"))
}

fn within(got: f64, want: f64, share: f64) -> bool {
    (got - want).abs() <= share * want.abs()
}

/// RF-300FA-12350 at 3.0 V: no load 3500 r/min at 0.022 A, maximum efficiency 2830 r/min at
/// 0.093 A with 0.48 mN*m on the shaft, and stall at 0.39 A with 2.51 mN*m.
#[test]
fn the_motor_meets_its_sheet_at_no_load_maximum_efficiency_and_stall() {
    let (i, rpm) = settled(0.0);
    assert!(within(i, 0.022, 1e-3), "no-load current {i}");
    assert!(within(rpm, 3500.0, 1e-3), "no-load speed {rpm}");
    let (i, rpm) = settled(0.48e-3);
    assert!(within(i, 0.093, 1e-2), "maximum-efficiency current {i}");
    assert!(within(rpm, 2830.0, 1e-3), "maximum-efficiency speed {rpm}");
    let (i, rpm) = settled(10e-3);
    assert!(within(i, 0.39, 1e-3), "stall current {i}");
    assert!(rpm.abs() < 0.1, "a stalled shaft turns at {rpm} rpm");
}

/// The shaft starts at rest, so the first current is the winding's alone, `3 V / 7.692 ohm`
/// less what the back-EMF builds while the inductance lets the current rise, and the speed
/// rises to the no-load speed with the mechanical time constant `R J / (Ke Kt)`, 26.3 ms.
#[test]
fn the_start_draws_the_stall_current_and_spins_up_with_the_mechanical_time_constant() {
    let json = transient(
        200_000_000_000,
        100_000_000,
        r#""gnd", "vcc""#,
        &[&crate::common::source(3.0), &motor(0.0)],
    );
    let results = simulate(&json);
    let trace = trace(&results);
    let i = column(trace, "#m1.i");
    let rpm = column(trace, "#m1.rpm");
    assert!(
        within(i[0], 3.0 / OHM, 1e-9),
        "the operating point draws {}",
        i[0]
    );
    assert!(rpm[0].abs() < 1e-9, "the shaft starts at {} rpm", rpm[0]);
    let tau = OHM * INERTIA / (KE * KT);
    let no_load = (3.0 - OHM * FRICTION / KT) / KE * RPM_PER_RAD_S;
    // One time constant in, past the inductance's 0.13 ms, the speed has made 1 - 1/e of it.
    let row = (tau / 100e-6).round() as usize;
    let want = no_load * (1.0 - libm::exp(-(row as f64) * 100e-6 / tau));
    assert!(
        within(rpm[row], want, 1e-2),
        "{} rpm at one time constant, want {want}",
        rpm[row]
    );
}

/// At 400 ms a switch opens the winding and a 1N4007 across the motor takes its current. The
/// friction alone then slows the shaft at `Tf / J`, so it stops after `w0 J / Tf`, 0.44 s.
#[test]
fn a_coasting_shaft_stops_when_its_friction_says() {
    let switch = r#"{ "name": "s1", "kind": "switch", "pins": { "a": "vcc", "b": "m" },
      "on_resistance": { "value": 0.001, "unit": "ohm" },
      "off_resistance": { "value": 1e9, "unit": "ohm" },
      "initial": "closed", "events": [{ "t_ps": 400000000000, "state": "open" }],
      "bounce": null }"#;
    let diode = r#"{ "name": "d1", "kind": "diode", "pins": { "anode": "gnd", "cathode": "m" },
      "saturation_current": { "value": 9.4334e-8, "unit": "A" },
      "emission_coefficient": { "value": 2.0844, "unit": "1" },
      "series_resistance": { "value": 0.0317, "unit": "ohm" },
      "ratings": { "current": null, "power": null } }"#;
    let json = transient(
        1_000_000_000_000,
        1_000_000_000,
        r#""gnd", "vcc", "m""#,
        &[
            &crate::common::source(3.0),
            switch,
            diode,
            &motor(0.0).replace(r#""a": "vcc""#, r#""a": "m""#),
        ],
    );
    let results = simulate(&json);
    let trace = trace(&results);
    let rpm = column(trace, "#m1.rpm");
    let start = rpm[400];
    let stop_s = start / RPM_PER_RAD_S * INERTIA / FRICTION;
    assert!(within(stop_s, 0.4396, 1e-3), "{stop_s} s from {start} rpm");
    let want = start * (1.0 - 0.2 / stop_s);
    assert!(
        within(rpm[600], want, 1e-3),
        "{} rpm 0.2 s after the switch, want {want}",
        rpm[600]
    );
    assert!(rpm[900].abs() < 0.1, "{} rpm after the stop", rpm[900]);
    assert!(rpm[999].abs() < 0.1, "{} rpm at the end", rpm[999]);
}
