//! Readings of a step the solver may take long, as the rail island takes a capacitor's decay in
//! one step of milliseconds. A rating's peak, a sustained rating's filter and when it went over,
//! and the envelope read the decay inside the step as its closed form has it, not as its ends.
//! Each run is held to its circuit's closed form by what the plain steps of a step source edge
//! land within.

use crate::common::simulate;
use orbe_engine::run_folder::Results;
use serde_json::{Value, json};

const MS: u64 = 1_000_000_000;

fn val(value: f64, unit: &str) -> Value {
    json!({ "value": value, "unit": unit })
}

fn resistor(name: &str, a: &str, b: &str, ohm: f64, power: Value) -> Value {
    json!({
        "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
        "resistance": val(ohm, "ohm"), "ratings": { "power": power },
    })
}

fn capacitor(name: &str, a: &str, farad: f64, volts: f64) -> Value {
    json!({
        "name": name, "kind": "capacitor", "pins": { "a": a, "b": "gnd" },
        "capacitance": val(farad, "F"), "initial": val(volts, "V"),
    })
}

/// A source on `in` that steps from `from` to `to` volts at `edge_ps`, with `parts`, run to
/// 20 ms in steps of up to 5 ms, a row each 1 ms.
fn netlist(nets: &[&str], (from, to, edge_ps): (f64, f64, u64), parts: Vec<Value>) -> String {
    let mut all = vec![json!({
        "name": "vs", "kind": "voltage_source", "pins": { "p": "in", "n": "gnd" },
        "voltage": {
            "kind": "steps", "initial": val(from, "V"),
            "events": [{ "t_ps": edge_ps, "level": val(to, "V") }],
        },
    })];
    all.extend(parts);
    let mut names = vec!["gnd", "in"];
    names.extend(nets);
    json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": 20 * MS, "max_step_ps": 5 * MS, "grid_ps": MS } },
        "ground": "gnd",
        "nets": names,
        "parts": all,
    })
    .to_string()
}

fn sustained(watts: f64) -> Value {
    json!({
        "value": watts, "unit": "W",
        "basis": { "sustained": { "average": "mean", "tau": val(1e-3, "s") } },
    })
}

fn peak(watts: f64) -> Value {
    json!({ "value": watts, "unit": "W", "basis": "peak" })
}

/// Each warning's subject, when it went over, its peak and for how long.
fn warnings(results: &Results) -> Vec<(String, u64, f64, Option<u64>)> {
    (results.diagnostics().iter())
        .map(|diagnostic| {
            let json = serde_json::to_value(diagnostic).unwrap();
            assert_eq!(json["code"], "rating.power", "{json}");
            (
                json["refs"][0].as_str().unwrap().to_owned(),
                json["t_ps"].as_u64().unwrap(),
                json["data"]["peak"].as_f64().unwrap(),
                json["data"]["over_ps"].as_u64(),
            )
        })
        .collect()
}

/// A power of `p0` W that decays at `k` per second, from an edge, through a 1 ms first-order
/// filter: its reading `t` s after the edge.
fn heat(p0: f64, k: f64, t: f64) -> f64 {
    let f = 1e3;
    p0 * f / (k - f) * (libm::exp(-f * t) - libm::exp(-k * t))
}

/// When `reading`, rising then falling once in the first 10 ms, is at `level`, on each side of
/// its peak at `top`.
fn crossings(reading: impl Fn(f64) -> f64, top: f64, level: f64) -> (f64, f64) {
    let solve = |(mut lo, mut hi): (f64, f64), rising: bool| {
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            match (reading(mid) < level) == rising {
                true => lo = mid,
                false => hi = mid,
            }
        }
        0.5 * (lo + hi)
    };
    (solve((0.0, top), true), solve((top, 10e-3), false))
}

/// The closed form's peak, when it went over and for how long, against a run's warning: the
/// peak within 1% and the times within 1 us and 2%, which the steps of an edge's restart land
/// within as they hold each sample to the next.
fn assert_heat(
    warning: &(String, u64, f64, Option<u64>),
    (p0, k): (f64, f64),
    edge_ps: u64,
    limit: f64,
) {
    let top = libm::log(k / 1e3) / (k - 1e3);
    let want = heat(p0, k, top);
    // A reading rounds over the limit at 3 significant digits from half a unit of the third.
    let (up, down) = crossings(|t| heat(p0, k, t), top, limit * 1.0025);
    let (_, first, peak, over) = warning;
    assert!(
        (peak - want).abs() <= 0.01 * want,
        "a peak of {peak} W against {want} W"
    );
    let first = (*first as f64 - edge_ps as f64) * 1e-12;
    assert!(
        (first - up).abs() <= 1e-6,
        "over {first} s after the edge, against {up} s"
    );
    let over = over.unwrap() as f64 * 1e-12;
    let want = down - up;
    assert!(
        (over - want).abs() <= 0.02 * want,
        "over for {over} s, against {want} s"
    );
}

/// 5 V onto 100 uF through 1 ohm rated 0.5 W sustained: 25 W that decays in 50 us, which the
/// filter reads up to 1.068 W. A step of the whole charge that held its first sample would read
/// 38% more and warn for 42% longer.
#[test]
fn a_charge_s_heat_reads_its_closed_form() {
    const EDGE_PS: u64 = MS;
    let results = simulate(&netlist(
        &["a"],
        (0.0, 5.0, EDGE_PS),
        vec![
            resistor("r1", "in", "a", 1.0, sustained(0.5)),
            capacitor("c1", "a", 100e-6, 0.0),
        ],
    ));
    let found = warnings(&results);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "#r1.p");
    assert_heat(&found[0], (25.0, 2e4), EDGE_PS, 0.5);
}

/// 40 uF at 5 V discharged by an edge to 0 V through 1 ohm and 4 ohm, rated 0.2 W sustained: 4 W
/// that decays in 100 us, which the filter reads up to 0.310 W. The edge's restart reads the
/// first sample, which the first piece of the step after it starts from.
#[test]
fn a_discharge_s_heat_after_an_edge_reads_its_closed_form() {
    const EDGE_PS: u64 = 10 * MS;
    let results = simulate(&netlist(
        &["p", "a"],
        (5.0, 0.0, EDGE_PS),
        vec![
            resistor("r_in", "in", "p", 1.0, Value::Null),
            resistor("r_a", "p", "a", 4.0, sustained(0.2)),
            capacitor("c_a", "a", 40e-6, 5.0),
        ],
    ));
    let found = warnings(&results);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "#r_a.p");
    assert_heat(&found[0], (4.0, 1e4), EDGE_PS, 0.2);
}

/// Two poles at 5 V, 100 nF behind 26 ohm and 1 uF behind 25 ohm more, discharged by an edge:
/// the current between them rises and falls within 60 us, to 0.1901 W in the 25 ohm at 4.76 us.
/// A step from the edge to past it would read its peak at whichever end is higher.
fn two_poles(rating: Value) -> String {
    netlist(
        &["p", "a", "b"],
        (5.0, 0.0, 10 * MS),
        vec![
            resistor("r_in", "in", "p", 25.0, Value::Null),
            resistor("r_a", "p", "a", 1.0, Value::Null),
            capacitor("c_a", "a", 100e-9, 5.0),
            resistor("r_b", "a", "b", 25.0, rating),
            capacitor("c_b", "b", 1e-6, 5.0),
        ],
    )
}

/// The two poles' power in the 25 ohm at its peak, from their modes.
fn two_poles_peak() -> f64 {
    let (ca, cb): (f64, f64) = (100e-9, 1e-6);
    let a = [
        [-(1.0 / 26.0 + 1.0 / 25.0) / ca, 1.0 / 25.0 / ca],
        [1.0 / 25.0 / cb, -1.0 / 25.0 / cb],
    ];
    let half = 0.5 * (a[0][0] + a[1][1]);
    let root = (half * half - (a[0][0] * a[1][1] - a[0][1] * a[1][0])).sqrt();
    let modes = [half + root, half - root];
    // Each mode's vector (a01, lambda - a00), weighted so they sum to 5 V on each pole.
    let vectors = modes.map(|lambda| [a[0][1], lambda - a[0][0]]);
    let det = vectors[0][0] * vectors[1][1] - vectors[1][0] * vectors[0][1];
    let weights = [
        5.0 * (vectors[1][1] - vectors[1][0]) / det,
        5.0 * (vectors[0][0] - vectors[0][1]) / det,
    ];
    (0..=600_000)
        .map(|n| {
            let t = n as f64 * 1e-10;
            let apart: f64 = (0..2)
                .map(|m| weights[m] * (vectors[m][0] - vectors[m][1]) * libm::exp(modes[m] * t))
                .sum();
            apart * apart / 25.0
        })
        .fold(0.0, f64::max)
}

#[test]
fn a_peak_inside_a_step_warns_at_its_closed_form() {
    let results = simulate(&two_poles(peak(0.17)));
    let found = warnings(&results);
    assert_eq!(found.len(), 1, "{found:?}");
    let want = two_poles_peak();
    let (_, _, peak, _) = &found[0];
    assert!(
        (peak - want).abs() <= 1e-3 * want,
        "a peak of {peak} W against {want} W"
    );
    let trace = results.trace().unwrap();
    let power: orbe_engine::name::Ref = "#r_b.p".parse().unwrap();
    let j = trace.columns().iter().position(|r| *r == power).unwrap();
    let held = trace.max_column(j).iter().copied().fold(0.0, f64::max);
    assert!(
        (held - want).abs() <= 1e-3 * want,
        "the envelope holds {held} W against {want} W"
    );
}

/// Two poles of 1 uF and 10 uF, the 1 ohm between the source and them rated 2 mW sustained,
/// which its heat stays under at 1.90 mW as the modes decay. A step that held the edge's sample
/// across the 1 uF's decay reads 2.45 mW.
#[test]
fn a_sustained_rating_a_decay_stays_under_stays_quiet() {
    let json = netlist(
        &["p", "a", "b"],
        (5.0, 0.0, 10 * MS),
        vec![
            resistor("r_in", "in", "p", 25.0, Value::Null),
            resistor("r_a", "p", "a", 1.0, sustained(0.002)),
            capacitor("c_a", "a", 1e-6, 5.0),
            resistor("r_b", "a", "b", 25.0, Value::Null),
            capacitor("c_b", "b", 10e-6, 5.0),
        ],
    );
    let results = simulate(&json);
    assert_eq!(warnings(&results), []);
}
