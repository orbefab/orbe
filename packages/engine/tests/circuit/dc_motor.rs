//! A Mabuchi RF-300FA-12350 at its 3 V nominal, held to the three points of its sheet, a
//! shaft left to coast, held to the stop time its friction gives, and a drive and a brake whose
//! energy balances.

use crate::common::{column, simulate, simulate_steps, trace, transient};

/// The sheet's terminal resistance, 3.0 V over the 0.39 A stall current, ohm.
const OHM: f64 = 7.692;
/// The motor constant, V*s/rad and N*m/A, from the sheet's no-load point.
const K: f64 = 0.007723;
const INERTIA: f64 = 1.8e-7;
const FRICTION: f64 = 0.0001699;
const INDUCTANCE: f64 = 0.001;
const RPM_PER_RAD_S: f64 = 60.0 / (2.0 * std::f64::consts::PI);

fn motor(load: f64) -> String {
    format!(
        r#"{{ "name": "m1", "kind": "dc_motor", "pins": {{ "a": "vcc", "b": "gnd" }},
          "resistance": {{ "value": {OHM:?}, "unit": "ohm" }},
          "inductance": {{ "value": {INDUCTANCE:?}, "unit": "H" }},
          "motor_constant": {{ "value": {K:?}, "unit": "V*s/rad" }},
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
/// 0.093 A, and stall at 0.39 A. The maximum-efficiency load is the one that draws the sheet's
/// 0.093 A, `K (0.093 - 0.022)` = 0.548 mN*m, since one constant puts the torque per ampere 13%
/// above the sheet's 0.48 mN*m there.
#[test]
fn the_motor_meets_its_sheet_at_no_load_maximum_efficiency_and_stall() {
    let (i, rpm) = settled(0.0);
    assert!(within(i, 0.022, 1e-3), "no-load current {i}");
    assert!(within(rpm, 3500.0, 1e-3), "no-load speed {rpm}");
    let (i, rpm) = settled(K * (0.093 - 0.022));
    assert!(within(i, 0.093, 1e-3), "maximum-efficiency current {i}");
    assert!(within(rpm, 2830.0, 3e-3), "maximum-efficiency speed {rpm}");
    let (i, rpm) = settled(10e-3);
    assert!(within(i, 0.39, 1e-3), "stall current {i}");
    assert!(rpm.abs() < 0.1, "a stalled shaft turns at {rpm} rpm");
}

/// 48 turns of the rotor for one of the wheel. The wheel turns at a 48th of the speed, a load on
/// it weighs a 48th on the rotor, and the winding cannot tell.
#[test]
fn a_gearbox_divides_the_speed_and_the_load() {
    let run = |load: f64, gear: &str| {
        let part = motor(load).replace(r#""load_torque""#, &format!(r#"{gear}"load_torque""#));
        let source = crate::common::source(3.0);
        let nets = r#""gnd", "vcc""#;
        let results = simulate(&transient(
            100_000_000_000,
            1_000_000_000,
            nets,
            &[&source, &part],
        ));
        let trace = trace(&results);
        ["#m1.i", "#m1.rpm"].map(|name| column(trace, name).to_vec())
    };
    let load = K * (0.093 - 0.022);
    let [amps, rotor] = run(load, "");
    let [geared, wheel] = run(
        48.0 * load,
        r#""gear_ratio": { "value": 48.0, "unit": "1" }, "#,
    );
    assert!(rotor[100] > 2_700.0);
    for k in 0..=100 {
        assert!(
            (geared[k] - amps[k]).abs() < 1e-12,
            "row {k}: {} A",
            geared[k]
        );
        let want = rotor[k] / 48.0;
        assert!((wheel[k] - want).abs() < 1e-9, "row {k}: {} rpm", wheel[k]);
    }
}

/// The shaft starts at rest, so the first current is the winding's alone, `3 V / 7.692 ohm`
/// less what the back-EMF builds while the inductance lets the current rise, and the speed
/// rises to the no-load speed with the mechanical time constant `R J / K²`, 23.2 ms.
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
    let tau = OHM * INERTIA / (K * K);
    let no_load = (3.0 - OHM * FRICTION / K) / K * RPM_PER_RAD_S;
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
/// friction alone then slows the shaft at `Tf / J`, so it stops after `w0 J / Tf`, 0.39 s.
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
    assert!(within(stop_s, 0.3883, 1e-3), "{stop_s} s from {start} rpm");
    let want = start * (1.0 - 0.2 / stop_s);
    assert!(
        within(rpm[600], want, 1e-3),
        "{} rpm 0.2 s after the switch, want {want}",
        rpm[600]
    );
    assert!(rpm[900].abs() < 0.1, "{} rpm after the stop", rpm[900]);
    assert!(rpm[999].abs() < 0.1, "{} rpm at the end", rpm[999]);
}

/// The energy of each half of a run, J, as the trace's terms: what the terminals took in, what
/// the winding's resistance burned, what the friction took, and how much the rotor's
/// `½ J ω²` and the inductance's `½ L i²` grew. Each sum is the trapezoid over every accepted
/// step from `from` to `to`, seconds.
struct Energy {
    taken: f64,
    copper: f64,
    friction: f64,
    stored: f64,
}

fn energy(time: &[f64], v: &[f64], i: &[f64], rpm: &[f64], from: f64, to: f64) -> Energy {
    let omega = |k: usize| rpm[k] / RPM_PER_RAD_S;
    let friction = |k: usize| FRICTION * libm::tanh(omega(k) / 0.01) * omega(k);
    let stored = |k: usize| 0.5 * INERTIA * omega(k) * omega(k) + 0.5 * INDUCTANCE * i[k] * i[k];
    let rows: Vec<usize> = (0..time.len())
        .filter(|&k| time[k] >= from && time[k] <= to)
        .collect();
    let mut sum = Energy {
        taken: 0.0,
        copper: 0.0,
        friction: 0.0,
        stored: stored(rows[rows.len() - 1]) - stored(rows[0]),
    };
    for pair in rows.windows(2) {
        let (k, n) = (pair[0], pair[1]);
        let dt = time[n] - time[k];
        sum.taken += 0.5 * dt * (v[k] * i[k] + v[n] * i[n]);
        sum.copper += 0.5 * dt * OHM * (i[k] * i[k] + i[n] * i[n]);
        sum.friction += 0.5 * dt * (friction(k) + friction(n));
    }
    sum
}

/// 3 V drives the shaft up from rest for 199 ms, then 0 V shorts the winding and brakes it. In
/// each half, the energy the terminals take in is the energy the resistance and the friction
/// burn plus what the rotor and the inductance store, so the motor makes and loses none.
#[test]
fn a_drive_and_a_brake_into_a_short_balance_their_energy() {
    let source = r#"{ "name": "v1", "kind": "voltage_source", "pins": { "p": "vcc", "n": "gnd" },
      "voltage": { "kind": "steps", "initial": { "value": 0.0, "unit": "V" },
        "events": [
          { "t_ps": 1000000000, "level": { "value": 3.0, "unit": "V" } },
          { "t_ps": 200000000000, "level": { "value": 0.0, "unit": "V" } }
        ] } }"#;
    let results = simulate_steps(&transient(
        400_000_000_000,
        1_000_000_000,
        r#""gnd", "vcc""#,
        &[source, &motor(0.0)],
    ));
    let trace = trace(&results);
    let time: Vec<f64> = trace
        .time()
        .iter()
        .map(|t| t.as_ps() as f64 * 1e-12)
        .collect();
    let (v, i, rpm) = (
        column(trace, "#m1.v"),
        column(trace, "#m1.i"),
        column(trace, "#m1.rpm"),
    );
    for (name, from, to) in [("drive", 0.0, 0.2), ("brake", 0.2, 0.4)] {
        let e = energy(&time, v, i, rpm, from, to);
        let gap = e.taken - e.copper - e.friction - e.stored;
        let scale = e.copper + e.friction + e.stored.abs();
        assert!(
            gap.abs() < 1e-3 * scale,
            "{name}: took in {} J, the resistance burned {}, the friction {}, the store grew {}, \
             {gap} J unaccounted",
            e.taken,
            e.copper,
            e.friction,
            e.stored
        );
    }
}

/// The sheet's 6.0 V is the top of its operating range, not a maximum, so a sustained 7 V drive
/// warns as outside its operating voltage, not over a rating.
#[test]
fn a_drive_past_the_operating_range_names_the_operating_voltage() {
    let rated = motor(0.0).replace(
        r#""load_torque""#,
        r#""ratings": { "voltage": { "value": 6.0, "unit": "V" } }, "load_torque""#,
    );
    let results = simulate(&transient(
        500_000_000_000,
        1_000_000_000,
        r#""gnd", "vcc""#,
        &[&crate::common::source(7.0), &rated],
    ));
    let found: Vec<serde_json::Value> = results
        .diagnostics()
        .iter()
        .map(|d| serde_json::to_value(d).unwrap())
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["code"], "rating.voltage", "{found:?}");
    let message = found[0]["message"].as_str().unwrap();
    assert!(
        message.contains("V RMS with a 250 ms time constant")
            && message.contains("outside its -6 V to 6 V operating voltage"),
        "{message}"
    );
}

/// A 6 V motor on a 6 V drive with a 0.35 ms flyback spike to -7.39 V (two diode drops above the
/// pack, as an H-bridge produces when it lets go) stays quiet under the default RMS average,
/// while an explicit `"peak"` basis still warns on that instant.
#[test]
fn a_brief_flyback_spike_stays_quiet_under_sustained_voltage_and_warns_under_peak() {
    let source = r#"{ "name": "v1", "kind": "voltage_source", "pins": { "p": "vcc", "n": "gnd" },
      "voltage": { "kind": "steps", "initial": { "value": 6.0, "unit": "V" },
        "events": [
          { "t_ps": 100000000000, "level": { "value": -7.39, "unit": "V" } },
          { "t_ps": 100350000000, "level": { "value": 0.0, "unit": "V" } }
        ] } }"#;
    let sustained = motor(0.0).replace(
        r#""load_torque""#,
        r#""ratings": { "voltage": { "value": 6.0, "unit": "V" } }, "load_torque""#,
    );
    let results = simulate(&transient(
        150_000_000_000,
        1_000_000_000,
        r#""gnd", "vcc""#,
        &[source, &sustained],
    ));
    assert!(
        results.diagnostics().is_empty(),
        "brief flyback should stay quiet: {:?}",
        results.diagnostics()
    );

    let peak = motor(0.0).replace(
        r#""load_torque""#,
        r#""ratings": { "voltage": { "value": 6.0, "unit": "V", "basis": "peak" } }, "load_torque""#,
    );
    let results = simulate(&transient(
        150_000_000_000,
        1_000_000_000,
        r#""gnd", "vcc""#,
        &[source, &peak],
    ));
    let found: Vec<serde_json::Value> = results
        .diagnostics()
        .iter()
        .map(|d| serde_json::to_value(d).unwrap())
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["code"], "rating.voltage", "{found:?}");
}

/// Overvoltage wrong builds must still warn: 3 V motor on 6 V, 3 V motor on 9 V for 500 ms,
/// 6 V motor on 12 V, and 6 V motor on 12 V at 50% duty across 490 Hz, 122 Hz and 20 Hz PWM.
#[test]
fn overvoltage_wrong_builds_still_warn_on_their_rms_average() {
    let rated = |limit: f64| {
        motor(0.0).replace(
            r#""load_torque""#,
            &format!(
                r#""ratings": {{ "voltage": {{ "value": {limit:?}, "unit": "V" }} }}, "load_torque""#
            ),
        )
    };
    // 3 V motor on 6 V DC, 3 V motor on 9 V for 500 ms, 6 V motor on 12 V DC.
    for (label, limit, volts, stop_ps) in [
        ("3V on 6V", 3.0, 6.0, 500_000_000_000u64),
        ("3V on 9V for 500ms", 3.0, 9.0, 500_000_000_000u64),
        ("6V on 12V", 6.0, 12.0, 500_000_000_000u64),
    ] {
        let results = simulate(&transient(
            stop_ps,
            5_000_000_000,
            r#""gnd", "vcc""#,
            &[&crate::common::source(volts), &rated(limit)],
        ));
        let found: Vec<_> = results
            .diagnostics()
            .iter()
            .filter(|d| d.code() == "rating.voltage")
            .collect();
        assert_eq!(found.len(), 1, "{label}: {found:?}");
    }
    // 6 V motor on 12 V at 50% duty (0 V off): V_rms = 8.49 V > 6 V at 490 Hz, 122 Hz and 20 Hz.
    for (label, period_ps) in [
        ("490 Hz", 2_040_000_000u64),
        ("122 Hz", 8_160_000_000u64),
        ("20 Hz", 50_000_000_000u64),
    ] {
        let width_ps = period_ps / 2;
        let pulse = format!(
            r#"{{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "vcc", "n": "gnd" }},
              "voltage": {{ "kind": "pulse",
                "initial": {{ "value": 0.0, "unit": "V" }},
                "pulsed": {{ "value": 12.0, "unit": "V" }},
                "delay_ps": 1000000000,
                "width_ps": {width_ps},
                "period_ps": {period_ps} }} }}"#
        );
        let results = simulate(&transient(
            500_000_000_000,
            5_000_000_000,
            r#""gnd", "vcc""#,
            &[&pulse, &rated(6.0)],
        ));
        let found: Vec<_> = results
            .diagnostics()
            .iter()
            .filter(|d| d.code() == "rating.voltage")
            .collect();
        assert_eq!(found.len(), 1, "12 V 50% at {label}: {found:?}");
    }
}
