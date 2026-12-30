use crate::common;

use common::{
    column, held_capacitor, resistor, simulate, simulate_steps, source, source_on, span, trace,
    transient,
};

/// 5 V through 1 kohm into 10 fF, and a 0.1 ohm switch across it that closes at 1 us.
/// The discharge after the edge has a 1 fs time constant, far under the 1 ps step floor.
const FEMTOSECOND_EDGE: &str = r#"{
  "version": 1,
  "seed": 0,
  "analysis": { "transient": { "stop_ps": 20000000000, "max_step_ps": 100000, "grid_ps": 100000 } },
  "ground": "gnd",
  "nets": ["gnd", "vcc", "vout"],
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
      "pins": { "a": "vcc", "b": "vout" },
      "resistance": { "value": 1000.0, "unit": "ohm" },
      "ratings": { "power": null }
    },
    {
      "name": "c1",
      "kind": "capacitor",
      "pins": { "a": "vout", "b": "gnd" },
      "capacitance": { "value": 1e-14, "unit": "F" },
      "initial": null
    },
    {
      "name": "sw1",
      "kind": "switch",
      "pins": { "a": "vout", "b": "gnd" },
      "on_resistance": { "value": 0.1, "unit": "ohm" },
      "off_resistance": { "value": 1e9, "unit": "ohm" },
      "initial": "open",
      "events": [{ "t_ps": 1000000, "state": "closed" }],
      "bounce": null
    }
  ]
}"#;

#[test]
fn a_mode_faster_than_the_step_floor_dies_out_instead_of_ringing() {
    let results = simulate(FEMTOSECOND_EDGE);
    let trace = trace(&results);
    // One row per `max_step_ps` over 20 ms is 200000.
    assert!(trace.rows() < 201_000, "{} rows", trace.rows());
    let vout = column(trace, "#net.vout");
    let settled = 5.0 * 0.1 / 1000.1;
    for (row, (&v, at)) in vout.iter().zip(trace.time()).enumerate() {
        assert!(v >= -1e-9, "row {row} at {at:?}: {v}");
        if at.as_ps() >= 1_001_000 {
            assert!((v - settled).abs() <= 1e-9, "row {row} at {at:?}: {v}");
        }
    }
}

/// 1 V through 1 kohm into 100.1 pF, and a 1 ohm switch across it that closes at 10 ns.
/// It discharges with a 100 ps time constant.
const PICOSECOND_EDGE: &str = r#"{
  "version": 1,
  "seed": 0,
  "analysis": { "transient": { "stop_ps": 15000, "max_step_ps": 1000, "grid_ps": 1000 } },
  "ground": "gnd",
  "nets": ["gnd", "vcc", "vout"],
  "parts": [
    {
      "name": "v1",
      "kind": "voltage_source",
      "pins": { "p": "vcc", "n": "gnd" },
      "voltage": { "value": 1.0, "unit": "V" }
    },
    {
      "name": "r1",
      "kind": "resistor",
      "pins": { "a": "vcc", "b": "vout" },
      "resistance": { "value": 1000.0, "unit": "ohm" },
      "ratings": { "power": null }
    },
    {
      "name": "c1",
      "kind": "capacitor",
      "pins": { "a": "vout", "b": "gnd" },
      "capacitance": { "value": 1.001e-10, "unit": "F" },
      "initial": null
    },
    {
      "name": "sw1",
      "kind": "switch",
      "pins": { "a": "vout", "b": "gnd" },
      "on_resistance": { "value": 1.0, "unit": "ohm" },
      "off_resistance": { "value": 1e9, "unit": "ohm" },
      "initial": "open",
      "events": [{ "t_ps": 10000, "state": "closed" }],
      "bounce": null
    }
  ]
}"#;

#[test]
fn a_100_ps_discharge_after_an_edge_stays_on_its_closed_form() {
    let results = simulate(PICOSECOND_EDGE);
    let trace = trace(&results);
    let vout = column(trace, "#net.vout");
    let before = 1e9 / (1e9 + 1000.0);
    let after = 1.0 / 1001.0;
    let mut worst = 0.0f64;
    for (row, at) in trace.time().iter().enumerate() {
        let t = at.as_ps().saturating_sub(10_000) as f64 * 1e-12;
        let v = after + (before - after) * libm::exp(-t / 1e-10);
        worst = worst.max((vout[row] - v).abs() / (before - after));
    }
    // Backward Euler alone is near 2e-3.
    assert!(worst <= 1e-4, "{worst}");
}

/// 5 V through 1 kohm into 100 nF, and a 0.1 ohm switch across it that closes at 1 us.
/// It discharges with a time constant just under 10 ns.
const FAST_EDGE: &str = r#"{
  "version": 1,
  "seed": 0,
  "analysis": { "transient": { "stop_ps": 2000000, "max_step_ps": 10000, "grid_ps": 10000 } },
  "ground": "gnd",
  "nets": ["gnd", "vcc", "vout"],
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
      "pins": { "a": "vcc", "b": "vout" },
      "resistance": { "value": 1000.0, "unit": "ohm" },
      "ratings": { "power": null }
    },
    {
      "name": "c1",
      "kind": "capacitor",
      "pins": { "a": "vout", "b": "gnd" },
      "capacitance": { "value": 1e-7, "unit": "F" },
      "initial": null
    },
    {
      "name": "sw1",
      "kind": "switch",
      "pins": { "a": "vout", "b": "gnd" },
      "on_resistance": { "value": 0.1, "unit": "ohm" },
      "off_resistance": { "value": 1e9, "unit": "ohm" },
      "initial": "open",
      "events": [{ "t_ps": 1000000, "state": "closed" }],
      "bounce": null
    }
  ]
}"#;

/// `#net.vout` and `#c1.i` of `FAST_EDGE` at `t_ps`. The row at the edge holds the open contact.
fn fast_edge_closed_form(t_ps: u64) -> (f64, f64) {
    let thevenin = |switch: f64| {
        (
            5.0 * switch / (1000.0 + switch),
            1000.0 * switch / (1000.0 + switch),
        )
    };
    let (before, _) = thevenin(1e9);
    if t_ps <= 1_000_000 {
        return (before, 0.0);
    }
    let (vth, rth) = thevenin(0.1);
    let decay = libm::exp(-((t_ps - 1_000_000) as f64 * 1e-12) / (rth * 1e-7));
    (vth + (before - vth) * decay, -(before - vth) / rth * decay)
}

#[test]
fn a_10_ns_discharge_after_an_edge_follows_its_closed_form_from_the_first_row() {
    let results = simulate_steps(FAST_EDGE);
    let trace = trace(&results);
    let (vout, current) = (column(trace, "#net.vout"), column(trace, "#c1.i"));
    let (v_span, i_span) = (span(vout), span(current));
    let mut worst = (0.0f64, 0.0f64);
    let mut early = 0;
    for (row, at) in trace.time().iter().enumerate() {
        let at = at.as_ps();
        let (v, i) = fast_edge_closed_form(at);
        worst.0 = worst.0.max((vout[row] - v).abs() / v_span);
        worst.1 = worst.1.max((current[row] - i).abs() / i_span);
        if at > 1_000_000 && at <= 1_050_000 {
            early += 1;
        }
    }
    assert!(early >= 10, "{early} rows in the first 50 ns");
    // docs/engine/engine.md promises under 1e-4 of the swing.
    assert!(worst.0 <= 1e-4 && worst.1 <= 1e-4, "{worst:?}");
}

/// 1 uF held at 5 V at the operating point, then discharging through 1 kohm.
const HELD_DISCHARGE: &str = r#"{
  "version": 1,
  "seed": 0,
  "analysis": { "transient": { "stop_ps": 5000000000, "max_step_ps": 10000000, "grid_ps": 10000000 } },
  "ground": "gnd",
  "nets": ["gnd", "vout"],
  "parts": [
    {
      "name": "r1",
      "kind": "resistor",
      "pins": { "a": "vout", "b": "gnd" },
      "resistance": { "value": 1000.0, "unit": "ohm" },
      "ratings": { "power": null }
    },
    {
      "name": "c1",
      "kind": "capacitor",
      "pins": { "a": "vout", "b": "gnd" },
      "capacitance": { "value": 1e-6, "unit": "F" },
      "initial": { "value": 5.0, "unit": "V" }
    }
  ]
}"#;

#[test]
fn a_held_capacitor_discharges_along_its_closed_form() {
    let results = simulate(HELD_DISCHARGE);
    let trace = trace(&results);
    let (vout, current) = (column(trace, "#net.vout"), column(trace, "#c1.i"));
    // At t = 0 the solved current feeds r1 and gmin's 1e-12 S. The hold sits behind
    // 1 fs / 1 uF ohm, so that 5 mA moves it by 5 pV, and the current by 5 fA.
    assert!(
        (vout[0] - 5.0).abs() <= 5e-3 * 1e-15 / 1e-6 + 1e-15,
        "{}",
        vout[0]
    );
    assert!((current[0] + 5e-3 + 5e-12).abs() <= 1e-14, "{}", current[0]);
    let (v_span, i_span) = (span(vout), span(current));
    let mut worst = (0.0f64, 0.0f64);
    for (row, at) in trace.time().iter().enumerate() {
        let decay = libm::exp(-(at.as_ps() as f64 * 1e-12) / 1e-3);
        worst.0 = worst.0.max((vout[row] - 5.0 * decay).abs() / v_span);
        worst.1 = worst.1.max((current[row] + 5e-3 * decay).abs() / i_span);
    }
    assert!(worst.0 <= 1e-5 && worst.1 <= 1e-5, "{worst:?}");
}

/// 1 uF and 3 uF in parallel, held at 5 V, discharge through 1 kohm as one 4 uF. Each carries
/// the share of the current its capacitance is.
#[test]
fn capacitors_in_parallel_each_carry_their_share_of_the_discharge() {
    let json = transient(
        8_000_000_000,
        10_000_000,
        r#""gnd", "vout""#,
        &[
            &resistor("r1", "vout", "gnd", 1000.0),
            &held_capacitor("c1", "vout", "gnd", 1e-6, 5.0),
            &held_capacitor("c2", "vout", "gnd", 3e-6, 5.0),
        ],
    );
    let results = simulate(&json);
    let trace = trace(&results);
    let (vout, small, large) = (
        column(trace, "#net.vout"),
        column(trace, "#c1.i"),
        column(trace, "#c2.i"),
    );
    let total: Vec<f64> = small.iter().zip(large).map(|(a, b)| a + b).collect();
    let (v_span, i_span) = (span(vout), span(&total));
    let mut worst = (0.0f64, 0.0f64);
    for (row, at) in trace.time().iter().enumerate() {
        assert!(
            (large[row] - 3.0 * small[row]).abs() <= 1e-12 * large[row].abs(),
            "row {row}: {} A and {} A",
            small[row],
            large[row]
        );
        let decay = libm::exp(-(at.as_ps() as f64 * 1e-12) / 4e-3);
        worst.0 = worst.0.max((vout[row] - 5.0 * decay).abs() / v_span);
        worst.1 = worst.1.max((total[row] + 5e-3 * decay).abs() / i_span);
    }
    assert!(worst.0 <= 1e-5 && worst.1 <= 1e-5, "{worst:?}");
}

#[test]
fn a_10_ps_discharge_after_an_edge_is_within_the_documented_floor_error() {
    let results = simulate(&PICOSECOND_EDGE.replace("1.001e-10", "1.001e-11"));
    let trace = trace(&results);
    let vout = column(trace, "#net.vout");
    let before = 1e9 / (1e9 + 1000.0);
    let after = 1.0 / 1001.0;
    let mut worst = 0.0f64;
    for (row, at) in trace.time().iter().enumerate() {
        let t = at.as_ps().saturating_sub(10_000) as f64 * 1e-12;
        let v = after + (before - after) * libm::exp(-t / 1e-11);
        worst = worst.max((vout[row] - v).abs() / (before - after));
    }
    // docs/engine/engine.md gives 5.1e-3 for a 10 ps time constant.
    assert!(worst <= 5.1e-3, "{worst}");
}

/// Runs `slow`, `fast`, and both side by side, each a list of nets besides ground and its parts.
/// `#net.{node}` stays within docs/engine/engine.md's 1e-4 of its swing from `closed` beside the fast
/// mode, and the pair takes no more rows than the two halves alone.
fn assert_a_fast_mode_leaves_a_slow_node_alone(
    run: impl Fn(&str, &[&str]) -> String,
    slow: (&str, &[&str]),
    fast: (&str, &[&str]),
    node: &str,
    closed: impl Fn(f64) -> f64,
) {
    let rows = |nets: &str, parts: &[&str]| simulate(&run(&format!(r#""gnd", {nets}"#), parts));
    let alone = rows(slow.0, slow.1);
    let other = rows(fast.0, fast.1);
    let both_parts: Vec<&str> = slow.1.iter().chain(fast.1).copied().collect();
    let both = rows(&format!("{}, {}", slow.0, fast.0), &both_parts);
    for results in [&alone, &both] {
        let trace = trace(results);
        let values = column(trace, &format!("#net.{node}"));
        let worst = trace
            .time()
            .iter()
            .zip(values)
            .map(|(at, v)| (v - closed(at.as_ps() as f64 * 1e-12)).abs())
            .fold(0.0, f64::max);
        assert!(
            worst <= 1e-4 * span(values),
            "{worst} against span {}",
            span(values)
        );
    }
    let (alone, other, both) = (trace(&alone), trace(&other), trace(&both));
    assert!(
        both.rows() <= alone.rows() + other.rows(),
        "{} rows against {} and {}",
        both.rows(),
        alone.rows(),
        other.rows()
    );
}

#[test]
fn a_30_ps_mode_switched_in_beside_a_10_ns_discharge_leaves_it_on_its_closed_form() {
    assert_a_fast_mode_leaves_a_slow_node_alone(
        |nets, parts| transient(200_000, 5_000, nets, parts),
        (
            r#""vs""#,
            &[
                &held_capacitor("cs", "vs", "gnd", 1e-11, 1.0),
                &resistor("rs", "vs", "gnd", 1000.0),
            ],
        ),
        (
            r#""vcc", "vf""#,
            &[
                &source(1.0),
                &resistor("rf", "vcc", "vf", 1000.0),
                &capacitor("cf", "vf", "gnd", 3.003e-11),
                &closing_switch("sw1", "vf", "gnd", 1.0, 5_000),
            ],
        ),
        "vs",
        |t| libm::exp(-t / 1e-8),
    );
}

#[test]
fn a_1_fs_mode_switched_in_beside_a_1_ms_charge_leaves_it_on_its_closed_form() {
    assert_a_fast_mode_leaves_a_slow_node_alone(
        |nets, parts| transient(5_000_000_000, 5_000_000_000, nets, parts),
        (
            r#""vcc", "vslow""#,
            &[
                &source(5.0),
                &resistor("r2", "vcc", "vslow", 1000.0),
                &held_capacitor("c2", "vslow", "gnd", 1e-6, 0.0),
            ],
        ),
        (
            r#""vdd", "vfast""#,
            &[
                &source_on("v2", "vdd", 5.0),
                &resistor("r1", "vdd", "vfast", 1000.0),
                &capacitor("c1", "vfast", "gnd", 1e-14),
                &closing_switch("sw1", "vfast", "gnd", 0.1, 1_000_000),
            ],
        ),
        "vslow",
        |t| 5.0 * (1.0 - libm::exp(-t / 1e-3)),
    );
}

fn capacitor(name: &str, a: &str, b: &str, farad: f64) -> String {
    format!(
        r#"{{ "name": "{name}", "kind": "capacitor", "pins": {{ "a": "{a}", "b": "{b}" }},
          "capacitance": {{ "value": {farad:?}, "unit": "F" }}, "initial": null }}"#
    )
}

/// Open at 1 Gohm, closed at `ohm` from `t_ps`.
fn closing_switch(name: &str, a: &str, b: &str, ohm: f64, t_ps: u64) -> String {
    format!(
        r#"{{ "name": "{name}", "kind": "switch", "pins": {{ "a": "{a}", "b": "{b}" }},
          "on_resistance": {{ "value": {ohm:?}, "unit": "ohm" }},
          "off_resistance": {{ "value": 1e9, "unit": "ohm" }},
          "initial": "open", "events": [{{ "t_ps": {t_ps}, "state": "closed" }}], "bounce": null }}"#
    )
}

/// `x' = a x + b` from `x0` at t = 0, for an `a` with real distinct eigenvalues, as two RC
/// networks coupled through a resistor have.
fn two_poles(a: [[f64; 2]; 2], b: [f64; 2], x0: [f64; 2]) -> impl Fn(f64) -> [f64; 2] {
    let [[a11, a12], [a21, a22]] = a;
    let det = a11 * a22 - a12 * a21;
    let settled = [
        (a12 * b[1] - a22 * b[0]) / det,
        (a21 * b[0] - a11 * b[1]) / det,
    ];
    let half = (a11 + a22) / 2.0;
    let root = (half * half - det).sqrt();
    let poles = [half + root, half - root];
    // Each pole's eigenvector is (a12, pole - a11).
    let [p, q] = poles.map(|pole| [a12, pole - a11]);
    let w = [x0[0] - settled[0], x0[1] - settled[1]];
    let cross = p[0] * q[1] - q[0] * p[1];
    let k = [
        (w[0] * q[1] - q[0] * w[1]) / cross,
        (p[0] * w[1] - w[0] * p[1]) / cross,
    ];
    move |t| {
        let [e0, e1] = poles.map(|pole| libm::exp(pole * t));
        [
            settled[0] + k[0] * p[0] * e0 + k[1] * q[0] * e1,
            settled[1] + k[0] * p[1] * e0 + k[1] * q[1] * e1,
        ]
    }
}

/// The worst error over `swing` of the nets `nodes` from `after_ps` past `edge_ps`, against
/// `a` and `b` started from the row at the edge, which holds the voltages before it.
fn two_pole_error(
    trace: &orbe_engine::trace::Trace,
    nodes: [&str; 2],
    edge_ps: u64,
    after_ps: u64,
    (a, b): ([[f64; 2]; 2], [f64; 2]),
    swing: f64,
) -> f64 {
    let columns = nodes.map(|node| column(trace, &format!("#net.{node}")));
    let edge = trace
        .time()
        .iter()
        .position(|at| at.as_ps() == edge_ps)
        .unwrap();
    let closed = two_poles(a, b, columns.map(|values| values[edge]));
    trace
        .time()
        .iter()
        .enumerate()
        .filter(|(_, at)| at.as_ps() >= edge_ps + after_ps)
        .flat_map(|(row, at)| {
            let want = closed((at.as_ps() - edge_ps) as f64 * 1e-12);
            [0, 1].map(|n| (columns[n][row] - want[n]).abs())
        })
        .fold(0.0, f64::max)
        / swing
}

/// 10 pF charged to 5 V through 1 Mohm, switched at 1 ns through `share` ohm onto 1 nF at 0 V.
/// Then both charge through the 1 Mohm, with a time constant near 1 ms.
fn full_swing(share: f64) -> (orbe_engine::run_folder::Results, ([[f64; 2]; 2], [f64; 2])) {
    let results = simulate_steps(&transient(
        5_000_000_000,
        5_000_000_000,
        r#""gnd", "vcc", "va", "m""#,
        &[
            &source(5.0),
            &resistor("r2", "vcc", "va", 1e6),
            &capacitor("c2", "va", "gnd", 1e-11),
            &closing_switch("sw1", "va", "m", share, 1_000),
            &held_capacitor("c3", "m", "gnd", 1e-9, 0.0),
        ],
    ));
    let (c2, c3) = (1e-11, 1e-9);
    let a = [
        [-(1.0 / 1e6 + 1.0 / share) / c2, 1.0 / (share * c2)],
        [1.0 / (share * c3), -1.0 / (share * c3)],
    ];
    (results, (a, [5.0 / (1e6 * c2), 0.0]))
}

#[test]
fn a_stiff_capacitor_whose_own_voltage_keeps_moving_stays_on_its_closed_form() {
    // A 2 ohm share is a 20 ps mode. A 200 kohm share is 2 us.
    let (stiff, closed) = full_swing(2.0);
    let (smooth, smooth_closed) = full_swing(2e5);
    let (stiff, smooth) = (trace(&stiff), trace(&smooth));
    // Held on backward Euler for the whole charge, the pair is 2.3e-4 of the swing off.
    // docs/engine/engine.md promises under 1e-4.
    let worst = two_pole_error(stiff, ["va", "m"], 1_000, 1_000, closed, 4.95);
    assert!(worst <= 1e-4, "{worst}");
    let control = two_pole_error(smooth, ["va", "m"], 1_000, 0, smooth_closed, 4.95);
    assert!(control <= 1e-4, "{control}");
    // The 20 ps mode takes 1 ps steps until it is under Newton's tolerance, at most
    // ln(4.95 V / 1 nV) of its time constants. Then it costs what the smooth pair does.
    let floor = libm::log(4.95 / 1e-9) * 20.0;
    assert!(
        stiff.rows() as f64 <= smooth.rows() as f64 + floor,
        "{} rows against {} and {floor}",
        stiff.rows(),
        smooth.rows()
    );
}

#[test]
fn stiff_capacitors_that_share_a_slow_mode_stay_on_its_closed_form() {
    // Two 100 pF at 5 V and 0 V join through 0.1 ohm at 1 us, a 5 ps mode that makes both
    // stiff. Then the pair discharges through 2 Mohm with a 400 us time constant.
    let pair = simulate_steps(&transient(
        2_000_000_000,
        2_000_000_000,
        r#""gnd", "nf", "ns""#,
        &[
            &held_capacitor("cf", "nf", "gnd", 1e-10, 5.0),
            &held_capacitor("cs", "ns", "gnd", 1e-10, 0.0),
            &resistor("rs", "ns", "gnd", 2e6),
            &closing_switch("sw", "nf", "ns", 0.1, 1_000_000),
        ],
    ));
    // The same discharge on one 200 pF from 2.5 V.
    let alone = simulate_steps(&transient(
        2_000_000_000,
        2_000_000_000,
        r#""gnd", "n""#,
        &[
            &held_capacitor("c", "n", "gnd", 2e-10, 2.5),
            &resistor("rs", "n", "gnd", 2e6),
        ],
    ));
    let (pair, alone) = (trace(&pair), trace(&alone));
    let c = 1e-10;
    let a = [
        [-1.0 / (0.1 * c), 1.0 / (0.1 * c)],
        [1.0 / (0.1 * c), -(1.0 / 0.1 + 1.0 / 2e6) / c],
    ];
    // cf swings from 5 V to near 0 in the segment, and its share of that sets the step.
    // docs/engine/engine.md promises under 1e-4 of it, which a pair held on backward Euler for the
    // whole discharge misses.
    let worst = two_pole_error(pair, ["nf", "ns"], 1_000_000, 1_000, (a, [0.0, 0.0]), 5.0);
    assert!(worst <= 1e-4, "{worst}");
    // The 5 ps mode costs 1 ps steps for at most ln(2.5 V / 1 nV) of its time constants.
    let floor = libm::log(2.5 / 1e-9) * 5.0;
    assert!(
        pair.rows() as f64 <= alone.rows() as f64 + floor,
        "{} rows against {} and {floor}",
        pair.rows(),
        alone.rows()
    );
}

/// `rc-picofarad` is 1 pF behind 1 ohm on a 5 V rail of 0.2 ohm, which a 0.5 mA load steps at
/// 1 ms. ngspice-42 accepts 63 timepoints on its reference deck run with the print step and the
/// step cap both at the stop, at reltol 1e-3, 1e-5 and 1e-9 alike. The engine is held to three
/// times that.
#[test]
fn a_picofarad_behind_an_ohm_steps_within_three_times_ngspice() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/circuits/rc-picofarad/netlist.json");
    let bytes = std::fs::read(&path).unwrap();
    let netlist = orbe_engine::netlist::parse(&bytes).unwrap();
    let (results, stats) = orbe_engine::simulate_stats(&netlist);
    assert!(
        results.diagnostics().is_empty(),
        "{:?}",
        results.diagnostics()
    );
    let bound = 63 * 3;
    assert!(
        stats.landings <= bound,
        "{} steps, bound {bound}",
        stats.landings
    );
}

/// `atmega-fade` for 40 ms, with its chip and its PWM LED on a rail 0.5 ohm from the supply, with
/// 300 nF and 47 uF on it as an Uno has.
fn fade_on_a_rail(max_step_ps: u64) -> String {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/circuits/atmega-fade/netlist.json"
    );
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    json["analysis"]["transient"] = serde_json::json!({
        "stop_ps": 40_000_000_000u64, "max_step_ps": max_step_ps, "grid_ps": 1_000_000,
    });
    json["nets"].as_array_mut().unwrap().push("five".into());
    let parts = json["parts"].as_array_mut().unwrap();
    let supply = parts.iter_mut().find(|part| part["name"] == "v1").unwrap();
    supply["pins"]["p"] = "five".into();
    let farad = |farad: f64| serde_json::json!({ "value": farad, "unit": "F" });
    parts.extend([
        serde_json::from_str(&resistor("rs", "five", "vcc", 0.5)).unwrap(),
        serde_json::json!({
            "name": "c_vcc", "kind": "capacitor", "pins": { "a": "vcc", "b": "gnd" },
            "capacitance": farad(300e-9), "initial": null,
        }),
        serde_json::json!({
            "name": "c_5v", "kind": "capacitor", "pins": { "a": "vcc", "b": "gnd" },
            "capacitance": farad(47e-6), "initial": null,
            "series_resistance": { "value": 0.5, "unit": "ohm" },
        }),
    ]);
    json.to_string()
}

/// A rail's charged capacitors settle after each edge a chip drives in few steps, and the rail
/// stays inside the share of its own ripple the ngspice references allow. The ripple is
/// millivolts at 5 V, and steps held to 1e-7 of it take nearly twice as many.
#[test]
fn a_rail_with_charged_capacitors_settles_after_a_chip_s_edge_in_few_steps() {
    let run = |max_step_ps: u64| {
        let json = fade_on_a_rail(max_step_ps);
        let netlist = orbe_engine::netlist::parse(json.as_bytes()).unwrap();
        orbe_engine::simulate_stats(&netlist)
    };
    let (own, stats) = run(1_000_000_000);
    let (fine, _) = run(500_000);
    let (own, fine) = (trace(&own), trace(&fine));
    let (own, fine) = (column(own, "#net.vcc"), column(fine, "#net.vcc"));
    let ripple = span(&fine[1..]);
    assert!((1e-3..0.1).contains(&ripple), "{ripple} V of ripple");
    let worst = own
        .iter()
        .zip(fine)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max);
    assert!(
        worst <= 1e-3 * ripple,
        "{worst:e} V off a {ripple} V ripple"
    );
    assert!(stats.landings <= 2_000, "{} steps", stats.landings);
}

/// A sketch that prints with a 10 kohm pull-up on its `TX`, as many boards have, moves a rail of
/// 4 mohm by 2 uV at each bit. The rail follows each edge in few steps, and stays within half a
/// microvolt of a run at 0.5 us steps, a tenth of the 5 uV `docs/engine/bars.md` keeps a net an
/// ADC reads to.
#[test]
fn a_pull_up_on_a_line_a_chip_prints_on_costs_few_steps_an_edge() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/circuits/atmega-analog-serial/netlist.json"
    );
    let bytes = std::fs::read(path).unwrap();
    let run = |max_step_ps: u64| {
        let mut json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        json["analysis"]["transient"] = serde_json::json!({
            "stop_ps": 40_000_000_000u64, "max_step_ps": max_step_ps, "grid_ps": 1_000_000,
        });
        json["nets"].as_array_mut().unwrap().push("five".into());
        let parts = json["parts"].as_array_mut().unwrap();
        let supply = parts.iter_mut().find(|part| part["name"] == "v1").unwrap();
        supply["pins"]["p"] = "five".into();
        // A capacitor inside a board, which is charged when the board's plug goes in.
        parts.extend(
            [
                resistor("rs", "five", "vcc", 4e-3),
                resistor("r_pull", "pd1", "vcc", 10e3),
                capacitor("board__c", "vcc", "gnd", 66e-6),
            ]
            .map(|part| serde_json::from_str(&part).unwrap()),
        );
        let netlist = orbe_engine::netlist::parse(json.to_string().as_bytes()).unwrap();
        orbe_engine::simulate_stats(&netlist)
    };
    let ((own, stats), (fine, _)) = (run(1_000_000_000), run(500_000));
    let (own, fine) = (trace(&own), trace(&fine));
    let (own, fine) = (column(own, "#net.vcc"), column(fine, "#net.vcc"));
    let ripple = span(&fine[1..]);
    assert!((1e-6..4e-6).contains(&ripple), "{ripple} V of ripple");
    let worst = own
        .iter()
        .zip(fine)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max);
    assert!(worst <= 5e-7, "{worst:e} V off");
    let edge = stats.landings as f64 / stats.restarts as f64;
    assert!(stats.restarts >= 40, "{} edges", stats.restarts);
    assert!(edge <= 15.0, "{edge} steps an edge");
}

/// A chip's `AVCC` and a divider of it on `A0` stay within the microvolt `docs/engine/bars.md` keeps
/// a net an ADC reads to, at every row while a PWM pin switches a load, since a conversion can sample
/// at any of them. The errors of the steps after an edge add up: at 0.2 uV a step the rail is 3.2 uV
/// off.
#[test]
fn a_rail_and_a_net_an_adc_reads_stay_within_a_microvolt_while_a_pin_switches() {
    let run = |max_step_ps: u64| {
        let mut json: serde_json::Value =
            serde_json::from_str(&fade_on_a_rail(max_step_ps)).unwrap();
        let parts = json["parts"].as_array_mut().unwrap();
        let bulk = parts.iter_mut().find(|part| part["name"] == "c_5v");
        let bulk = bulk.unwrap().as_object_mut().unwrap();
        bulk.remove("series_resistance").unwrap();
        parts.extend(
            [
                resistor("rl", "pb1", "gnd", 150.0),
                resistor("ra", "vcc", "pc0", 1e3),
                resistor("rb", "pc0", "gnd", 1e5),
            ]
            .map(|part| serde_json::from_str(&part).unwrap()),
        );
        simulate(&json.to_string())
    };
    let (own, fine) = (run(1_000_000_000), run(500_000));
    let (own, fine) = (trace(&own), trace(&fine));
    for net in ["#net.vcc", "#net.pc0"] {
        let (own, fine) = (column(own, net), column(fine, net));
        let ripple = span(&fine[1..]);
        assert!(ripple > 1e-3, "{net} ripples by {ripple} V");
        let worst = own
            .iter()
            .zip(fine)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max);
        assert!(worst <= 1e-6, "{net} is {worst:e} V off");
    }
}
