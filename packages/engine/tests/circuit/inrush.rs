//! A discharged 10 uF behind 0.2 ohm, closed onto a 5 V source rated 0.5 A peak, draws 25 A
//! that decays in 2 us. The source's `rating.current` warns on the first step after the close,
//! whether a switch's scheduled edge or a relay's contact, a chip's edge, closes it.

use crate::common::simulate;
use orbe_engine::logic::Level;
use orbe_engine::name::Ref;
use orbe_engine::run_folder::Results;
use serde_json::Value;

const OHM: f64 = 0.2;
const FARAD: f64 = 10e-6;
const LIMIT: f64 = 0.5;
const CLOSE_PS: u64 = 100_000_000;
const STOP_PS: u64 = 20_000_000_000;

fn netlist(nets: &str, closer: &str) -> String {
    format!(
        r#"{{
      "version": 1,
      "seed": 0,
      "analysis": {{ "transient": {{ "stop_ps": {STOP_PS}, "max_step_ps": 100000000, "grid_ps": 100000000 }} }},
      "ground": "gnd",
      "nets": ["gnd", "vcc", "cap"{nets}],
      "parts": [
        {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "vcc", "n": "gnd" }},
          "voltage": {{ "value": 5.0, "unit": "V" }},
          "ratings": {{ "current": {{ "value": {LIMIT:?}, "unit": "A", "basis": "peak" }} }} }},
        {{ "name": "c1", "kind": "capacitor", "pins": {{ "a": "cap", "b": "gnd" }},
          "capacitance": {{ "value": {FARAD:?}, "unit": "F" }},
          "initial": {{ "value": 0.0, "unit": "V" }} }},
        {closer}
      ]
    }}"#
    )
}

fn switch(name: &str, a: &str, b: &str, ohm: f64) -> String {
    format!(
        r#"{{ "name": "{name}", "kind": "switch", "pins": {{ "a": "{a}", "b": "{b}" }},
          "on_resistance": {{ "value": {ohm:?}, "unit": "ohm" }},
          "off_resistance": {{ "value": 1e9, "unit": "ohm" }},
          "initial": "open", "events": [{{ "t_ps": {CLOSE_PS}, "state": "closed" }}],
          "bounce": null }}"#
    )
}

/// A switch closes at `CLOSE_PS`, a scheduled edge.
fn switched() -> String {
    netlist("", &switch("sw1", "vcc", "cap", OHM))
}

/// A switch powers a relay's coil from its own source at `CLOSE_PS`, and the contact closes
/// about 10 ms later, when the coil's current reaches pull-in.
fn relayed() -> String {
    let relay = format!(
        r#"{{ "name": "k1", "kind": "relay",
          "pins": {{ "coil_a": "vc", "coil_b": "coil", "com": "vcc", "no": "cap", "nc": "nc" }},
          "inductance": {{ "value": 0.505, "unit": "H" }},
          "coil_resistance": {{ "value": 70.0, "unit": "ohm" }},
          "pull_in_current": {{ "value": 0.05357142857142857, "unit": "A" }},
          "drop_out_current": {{ "value": 0.007142857142857143, "unit": "A" }},
          "on_resistance": {{ "value": {OHM:?}, "unit": "ohm" }},
          "off_resistance": {{ "value": 1e8, "unit": "ohm" }} }}"#
    );
    let parts = [
        r#"{ "name": "v2", "kind": "voltage_source", "pins": { "p": "vc", "n": "gnd" },
          "voltage": { "value": 5.0, "unit": "V" } }"#
            .to_string(),
        switch("s1", "coil", "gnd", 0.1),
        relay,
        r#"{ "name": "rnc", "kind": "resistor", "pins": { "a": "nc", "b": "gnd" },
          "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } }"#
            .to_string(),
    ];
    netlist(r#", "vc", "coil", "nc""#, &parts.join(",\n"))
}

/// When the relay's contact closed.
fn contact_closed(results: &Results) -> u64 {
    let logic = results.trace().unwrap().logic().unwrap();
    let signal: Ref = "#k1.logic.contact".parse().unwrap();
    let index = logic.signals().iter().position(|s| *s == signal).unwrap();
    logic
        .changes()
        .iter()
        .find(|change| change.signal == index && change.level == Level::High)
        .map(|change| change.at.as_ps())
        .expect("the contact closes")
}

/// The source's one `rating.current` warning: when it starts, its peak and how long it is over.
fn warned(results: &Results) -> (u64, f64, u64) {
    let found: Vec<Value> = results
        .diagnostics()
        .iter()
        .map(|diagnostic| serde_json::to_value(diagnostic).unwrap())
        .filter(|found| found["code"] == "rating.current")
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    let warning = &found[0];
    assert_eq!(warning["refs"], serde_json::json!(["#v1.i"]), "{warning}");
    let data = &warning["data"];
    (
        warning["t_ps"].as_u64().unwrap(),
        data["peak"].as_f64().unwrap(),
        data["over_ps"].as_u64().unwrap(),
    )
}

/// The warning starts on the first step after the close, within 1 ns, its peak is the 25 A of
/// the closed form there within 0.1%, and it is over for the closed form's `tau ln(25 / 0.5)`,
/// 7.82 us, to the 1% the steps that sample it allow.
fn assert_warns_at(results: &Results, closed: u64) {
    let (at, peak, over) = warned(results);
    assert!(
        closed < at && at <= closed + 1_000,
        "warns at {at} ps, closed at {closed}"
    );
    let tau = OHM * FARAD;
    let want = 5.0 / OHM * libm::exp(-((at - closed) as f64) * 1e-12 / tau);
    assert!(
        (peak - want).abs() <= 1e-3 * want,
        "{peak} A against {want} A"
    );
    let over_ps = tau * libm::log(5.0 / OHM / LIMIT) * 1e12;
    assert!(
        (over as f64 - over_ps).abs() <= 0.01 * over_ps,
        "over {over} ps against {over_ps}"
    );
}

#[test]
fn a_switch_closing_onto_a_discharged_capacitor_warns_on_its_inrush() {
    let results = simulate(&switched());
    assert_warns_at(&results, CLOSE_PS);
}

#[test]
fn a_relay_contact_closing_onto_a_discharged_capacitor_warns_on_its_inrush() {
    let results = simulate(&relayed());
    let closed = contact_closed(&results);
    assert!(closed > 9_000_000_000, "the contact closed at {closed} ps");
    assert_warns_at(&results, closed);
}
