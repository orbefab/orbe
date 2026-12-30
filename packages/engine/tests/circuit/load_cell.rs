use orbe_engine::finite::Finite;
use orbe_engine::name::{Name, Ref};
use orbe_engine::netlist;
use orbe_engine::{Input, Session, Setting, Status};
use orbe_model::Time;

use crate::common;

use common::simulate;

fn op_val(results: &orbe_engine::run_folder::Results, reference: &str) -> f64 {
    let op = results.observations().op().unwrap();
    op.values[&reference.parse::<Ref>().unwrap()].get()
}

fn op_bridge(vexc: f64, weight: f64, zero_balance: f64, max_v: Option<f64>) -> String {
    let rating = match max_v {
        Some(v) => format!(r#", "ratings": {{ "voltage": {{ "value": {v}, "unit": "V" }} }}"#),
        None => String::new(),
    };
    format!(
        r#"{{
      "version": 1,
      "seed": 0,
      "analysis": {{ "op": {{}} }},
      "ground": "gnd",
      "nets": ["gnd", "ep", "ap", "am"],
      "parts": [
        {{
          "name": "v1",
          "kind": "voltage_source",
          "pins": {{ "p": "ep", "n": "gnd" }},
          "voltage": {{ "value": {vexc}, "unit": "V" }}
        }},
        {{
          "name": "lc1",
          "kind": "load_cell",
          "pins": {{ "e_plus": "ep", "e_minus": "gnd", "a_plus": "ap", "a_minus": "am" }},
          "resistance": {{ "value": 1000.0, "unit": "ohm" }},
          "rated_output": {{ "value": 0.001, "unit": "1" }},
          "zero_balance": {{ "value": {zero_balance}, "unit": "1" }},
          "capacity": {{ "value": 5.0, "unit": "kg" }},
          "weight": {{ "value": {weight}, "unit": "kg" }}{rating}
        }}
      ]
    }}"#
    )
}

#[test]
fn load_cell_bridge_matches_closed_form_for_positive_zero_and_negative_weights() {
    for (weight, zero, vexc) in [
        (0.0, 0.0, 4.3),
        (2.5, 0.0, 4.3),
        (5.0, 0.0, 5.0),
        (-1.5, 0.0001, 4.3),
    ] {
        let results = simulate(&op_bridge(vexc, weight, zero, Some(10.0)));
        assert!(
            results.diagnostics().is_empty(),
            "{:?}",
            results.diagnostics()
        );
        let ap = op_val(&results, "#net.ap");
        let am = op_val(&results, "#net.am");
        let diff = ap - am;
        let expect = vexc * (zero + 0.001 * weight / 5.0);
        assert!(
            (diff - expect).abs() <= 1e-9,
            "weight {weight}: got {diff} vs {expect}"
        );
        assert!(((ap + am) / 2.0 - vexc / 2.0).abs() <= 1e-8);
    }
}

#[test]
fn load_cell_warns_above_10v_excitation_in_either_polarity() {
    for vexc in [10.0, -10.0] {
        let results = simulate(&op_bridge(vexc, 1.0, 0.0, Some(10.0)));
        assert!(
            results.diagnostics().is_empty(),
            "{vexc} V: {:?}",
            results.diagnostics()
        );
    }
    for vexc in [10.5, -10.5] {
        let results = simulate(&op_bridge(vexc, 1.0, 0.0, Some(10.0)));
        let codes: Vec<_> = results.diagnostics().iter().map(|d| d.code()).collect();
        assert_eq!(
            codes,
            ["rating.voltage"],
            "{vexc} V: {:?}",
            results.diagnostics()
        );
    }
}

#[test]
fn load_cell_with_loose_e_plus_pulls_both_outputs_to_e_minus() {
    let results = simulate(
        r#"{
      "version": 1,
      "seed": 0,
      "analysis": { "op": {} },
      "ground": "gnd",
      "nets": ["gnd", "ep", "ap", "am"],
      "parts": [
        {
          "name": "lc1",
          "kind": "load_cell",
          "pins": { "e_plus": "ep", "e_minus": "gnd", "a_plus": "ap", "a_minus": "am" },
          "resistance": { "value": 1000.0, "unit": "ohm" },
          "rated_output": { "value": 0.001, "unit": "1" },
          "zero_balance": { "value": 0.0, "unit": "1" },
          "capacity": { "value": 5.0, "unit": "kg" },
          "weight": { "value": 2.5, "unit": "kg" }
        }
      ]
    }"#,
    );
    assert!(
        results.diagnostics().is_empty(),
        "{:?}",
        results.diagnostics()
    );
    assert!(op_val(&results, "#net.ap").abs() <= 1e-12);
    assert!(op_val(&results, "#net.am").abs() <= 1e-12);
}

#[test]
fn load_cell_live_weight_moves_differential_voltage_in_session() {
    let text = r#"{
      "version": 1,
      "seed": 0,
      "analysis": { "transient": { "stop_ps": 10000, "max_step_ps": 1000, "grid_ps": 1000 } },
      "ground": "gnd",
      "nets": ["gnd", "ep", "ap", "am"],
      "parts": [
        {
          "name": "v1",
          "kind": "voltage_source",
          "pins": { "p": "ep", "n": "gnd" },
          "voltage": { "value": 4.3, "unit": "V" }
        },
        {
          "name": "lc1",
          "kind": "load_cell",
          "pins": { "e_plus": "ep", "e_minus": "gnd", "a_plus": "ap", "a_minus": "am" },
          "resistance": { "value": 1000.0, "unit": "ohm" },
          "rated_output": { "value": 0.001, "unit": "1" },
          "zero_balance": { "value": 0.0, "unit": "1" },
          "capacity": { "value": 5.0, "unit": "kg" },
          "weight": { "value": 0.0, "unit": "kg" }
        }
      ]
    }"#;
    let parsed = netlist::parse(text.as_bytes()).unwrap();
    let mut session = Session::open(parsed).unwrap();
    let ap: Ref = "#net.ap".parse().unwrap();
    let am: Ref = "#net.am".parse().unwrap();
    let diff = |s: &Session| {
        let p = s.probe().unwrap();
        p.get(&ap).unwrap().get() - p.get(&am).unwrap().get()
    };
    assert_eq!(netlist::live_fields("load_cell"), &["weight"]);
    assert!(diff(&session).abs() <= 1e-12);
    let applied = session
        .apply(&Input {
            part: Name::new("lc1").unwrap(),
            at: Time::ZERO,
            setting: Setting::Level {
                field: "weight".to_string(),
                value: Finite::new(2.5).unwrap(),
            },
        })
        .unwrap();
    assert_eq!(applied.at, Time::from_ps(1));
    assert_eq!(session.advance_to(Time::from_ps(2)), Status::Running);
    let expect = 4.3 * 0.001 * 2.5 / 5.0;
    assert!(
        (diff(&session) - expect).abs() <= 1e-9,
        "{} vs {expect}",
        diff(&session)
    );
}

#[test]
fn hx711_unpowered_at_zero_stays_silent_and_powers_up_cleanly() {
    let text = r#"{
      "version": 1,
      "seed": 0,
      "analysis": { "transient": { "stop_ps": 60000000000, "max_step_ps": 1000000000, "grid_ps": 1000000000 } },
      "ground": "gnd",
      "nets": ["gnd", "vcc", "base", "avdd", "ap", "am", "sck", "dout"],
      "open": ["vcc", "base", "avdd", "ap", "am", "sck", "dout"],
      "parts": [
        {
          "name": "v1",
          "kind": "voltage_source",
          "pins": { "p": "vcc", "n": "gnd" },
          "voltage": {
            "kind": "steps",
            "initial": { "value": 0.0, "unit": "V" },
            "events": [
              { "t_ps": 2000000000, "level": { "value": 2.0, "unit": "V" } },
              { "t_ps": 5000000000, "level": { "value": 5.0, "unit": "V" } }
            ]
          }
        },
        {
          "name": "vavdd",
          "kind": "voltage_source",
          "pins": { "p": "avdd", "n": "gnd" },
          "voltage": { "value": 4.3, "unit": "V" }
        },
        {
          "name": "rsck",
          "kind": "resistor",
          "pins": { "a": "sck", "b": "gnd" },
          "resistance": { "value": 10000.0, "unit": "ohm" },
          "ratings": { "power": null }
        },
        {
          "name": "rdout",
          "kind": "resistor",
          "pins": { "a": "dout", "b": "gnd" },
          "resistance": { "value": 100000.0, "unit": "ohm" },
          "ratings": { "power": null }
        },
        {
          "name": "lc1",
          "kind": "load_cell",
          "pins": { "e_plus": "avdd", "e_minus": "gnd", "a_plus": "ap", "a_minus": "am" },
          "resistance": { "value": 1000.0, "unit": "ohm" },
          "rated_output": { "value": 0.001, "unit": "1" },
          "zero_balance": { "value": 0.0, "unit": "1" },
          "capacity": { "value": 5.0, "unit": "kg" },
          "weight": { "value": 1.0, "unit": "kg" }
        },
        {
          "name": "u1",
          "kind": "hx711",
          "pins": {
            "VSUP": "vcc", "BASE": "base", "AVDD": "avdd", "AGND": "gnd",
            "INNA": "am", "INPA": "ap", "INNB": "am", "INPB": "ap",
            "PD_SCK": "sck", "DOUT": "dout", "DVDD": "vcc"
          },
          "output": {
            "high_drop": { "value": 0.0, "unit": "V" },
            "high_resistance": { "value": 100.0, "unit": "ohm" },
            "low_drop": { "value": 0.0, "unit": "V" },
            "low_resistance": { "value": 100.0, "unit": "ohm" }
          },
          "input_threshold": {
            "low": { "value": 0.3, "unit": "1" },
            "high": { "value": 0.7, "unit": "1" }
          },
          "fast": true,
          "ratings": {
            "supply_min": { "value": 2.6, "unit": "V" },
            "supply_max": { "value": 5.5, "unit": "V" }
          }
        }
      ]
    }"#;
    let results = simulate(text);
    // Clean power-up ramp stays silent; 50 ms after 5 ms power-up (55 ms) DOUT goes low (ready).
    assert!(
        results.diagnostics().is_empty(),
        "{:?}",
        results.diagnostics()
    );
    let trace = results.trace().unwrap();
    let dout_col = trace
        .columns()
        .iter()
        .position(|r| r.to_string() == "#net.dout")
        .unwrap();
    let dout = trace.column(dout_col);
    // At t = 0 (unpowered): DOUT is pulled to 0 V by rdout, drives nothing.
    assert!(dout[0].abs() < 0.01);
    // At t = 20 ms (powered, settling): DOUT is driven high (~5 V).
    let at_20ms = trace
        .time()
        .iter()
        .position(|t| t.as_ps() >= 20_000_000_000)
        .unwrap();
    assert!(dout[at_20ms] > 4.5, "at 20 ms: {}", dout[at_20ms]);
    // At t = 60 ms (past 5 ms + 50 ms settling): DOUT is low (reading ready).
    let last = dout.len() - 1;
    assert!(dout[last] < 0.1, "at 60 ms: {}", dout[last]);
}

#[test]
fn hx711_warns_undriven_only_on_the_converted_channel() {
    use orbe_engine::diagnostic::{Diagnostic, UndrivenRule};

    let run = |a_plus: &str, a_minus: &str, b_plus: &str, b_minus: &str, pulses: u64| {
        // At 80 Hz (`fast: true`), the default power-on conversion finishes at 50 ms. Send
        // `pulses` (0 = never chosen, 25 = channel A, 26 = channel B) at 55 ms, then run past
        // multiple subsequent conversions to 140 ms so each open pin warns at most once.
        let mut events = Vec::new();
        for i in 0..pulses {
            let rise = 55_000_000_000 + i * 20_000_000;
            let fall = rise + 10_000_000;
            events.push(format!(
                r#"{{ "t_ps": {rise}, "level": {{ "value": 5.0, "unit": "V" }} }}"#
            ));
            events.push(format!(
                r#"{{ "t_ps": {fall}, "level": {{ "value": 0.0, "unit": "V" }} }}"#
            ));
        }
        let sck_events = events.join(",\n");
        let stop_ps: u64 = 140_000_000_000;
        let mut nets = vec![
            "gnd", "vcc", "base", "avdd", "ap", "am", "bp", "bm", "inpa", "inpb", "sck", "dout",
        ];
        for n in [a_plus, a_minus, b_plus, b_minus] {
            if !nets.contains(&n) {
                nets.push(n);
            }
        }
        let nets_json = nets
            .iter()
            .map(|n| format!(r#""{n}""#))
            .collect::<Vec<_>>()
            .join(", ");
        let text = format!(
            r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "transient": {{ "stop_ps": {stop_ps}, "max_step_ps": 2000000000, "grid_ps": 2000000000 }} }},
          "ground": "gnd",
          "nets": [{nets_json}],
          "parts": [
            {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "vcc", "n": "gnd" }}, "voltage": {{ "value": 5.0, "unit": "V" }} }},
            {{ "name": "vavdd", "kind": "voltage_source", "pins": {{ "p": "avdd", "n": "gnd" }}, "voltage": {{ "value": 4.3, "unit": "V" }} }},
            {{
              "name": "vsck",
              "kind": "voltage_source",
              "pins": {{ "p": "sck", "n": "gnd" }},
              "voltage": {{
                "kind": "steps",
                "initial": {{ "value": 0.0, "unit": "V" }},
                "events": [{sck_events}]
              }}
            }},
            {{ "name": "lc_a", "kind": "load_cell", "pins": {{ "e_plus": "avdd", "e_minus": "gnd", "a_plus": "ap", "a_minus": "am" }}, "resistance": {{ "value": 1000.0, "unit": "ohm" }}, "rated_output": {{ "value": 0.001, "unit": "1" }}, "zero_balance": {{ "value": 0.0, "unit": "1" }}, "capacity": {{ "value": 5.0, "unit": "kg" }}, "weight": {{ "value": 1.0, "unit": "kg" }} }},
            {{ "name": "lc_b", "kind": "load_cell", "pins": {{ "e_plus": "avdd", "e_minus": "gnd", "a_plus": "bp", "a_minus": "bm" }}, "resistance": {{ "value": 1000.0, "unit": "ohm" }}, "rated_output": {{ "value": 0.001, "unit": "1" }}, "zero_balance": {{ "value": 0.0, "unit": "1" }}, "capacity": {{ "value": 5.0, "unit": "kg" }}, "weight": {{ "value": 1.0, "unit": "kg" }} }},
            {{ "name": "ra", "kind": "resistor", "pins": {{ "a": "{a_plus}", "b": "inpa" }}, "resistance": {{ "value": 1000.0, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
            {{ "name": "ca", "kind": "capacitor", "pins": {{ "a": "inpa", "b": "{a_minus}" }}, "capacitance": {{ "value": 1e-7, "unit": "F" }}, "initial": {{ "value": 0.0, "unit": "V" }} }},
            {{ "name": "rb", "kind": "resistor", "pins": {{ "a": "{b_plus}", "b": "inpb" }}, "resistance": {{ "value": 1000.0, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
            {{ "name": "cb", "kind": "capacitor", "pins": {{ "a": "inpb", "b": "{b_minus}" }}, "capacitance": {{ "value": 1e-7, "unit": "F" }}, "initial": {{ "value": 0.0, "unit": "V" }} }},
            {{
              "name": "u1",
              "kind": "hx711",
              "pins": {{
                "VSUP": "vcc", "BASE": "base", "AVDD": "avdd", "AGND": "gnd",
                "INNA": "{a_minus}", "INPA": "inpa", "INNB": "{b_minus}", "INPB": "inpb",
                "PD_SCK": "sck", "DOUT": "dout", "DVDD": "vcc"
              }},
              "output": {{
                "high_drop": {{ "value": 0.0, "unit": "V" }},
                "high_resistance": {{ "value": 100.0, "unit": "ohm" }},
                "low_drop": {{ "value": 0.0, "unit": "V" }},
                "low_resistance": {{ "value": 100.0, "unit": "ohm" }}
              }},
              "input_threshold": {{ "low": {{ "value": 0.3, "unit": "1" }}, "high": {{ "value": 0.7, "unit": "1" }} }},
              "fast": true
            }}
          ]
        }}"#
        );
        let results = simulate(&text);
        let floating: Vec<_> = results
            .diagnostics()
            .iter()
            .filter(|d| d.code() == "net.floating")
            .cloned()
            .collect();
        assert!(floating.is_empty(), "unexpected net.floating: {floating:?}");
        let mut undriven: Vec<String> = results
            .diagnostics()
            .iter()
            .filter_map(|d| match d {
                Diagnostic::NetUndriven(u) if u.rule == UndrivenRule::AnalogInput => {
                    Some(u.pin.to_string())
                }
                _ => None,
            })
            .collect();
        undriven.sort();
        undriven
    };

    // Unread default power-on conversion stays silent even with A open.
    assert_eq!(
        run("ap_open", "am_open", "bp", "bm", 0),
        Vec::<String>::new()
    );
    // Channel B unwired while only Channel A is chosen stays quiet.
    assert_eq!(
        run("ap", "am", "bp_open", "bm_open", 25),
        Vec::<String>::new()
    );
    // Channel A chosen: one wire left off or both left off each warn once, naming the outer pin
    // behind the series resistor (`ra.a`) for INPA and `u1.INNA` directly.
    assert_eq!(
        run("ap_open", "am", "bp_open", "bm_open", 25),
        vec!["#ra.pin.a"]
    );
    assert_eq!(
        run("ap", "am_open", "bp_open", "bm_open", 25),
        vec!["#u1.pin.INNA"]
    );
    assert_eq!(
        run("ap_open", "am_open", "bp_open", "bm_open", 25),
        vec!["#ra.pin.a", "#u1.pin.INNA"]
    );
    // Only channel B wired (A open): choosing channel B stays completely quiet.
    assert_eq!(
        run("ap_open", "am_open", "bp", "bm", 26),
        Vec::<String>::new()
    );
    // Channel B chosen: B+ open names `#rb.pin.a`, B- open names `#u1.pin.INNB`, both name both.
    assert_eq!(run("ap", "am", "bp", "bm", 26), Vec::<String>::new());
    assert_eq!(run("ap", "am", "bp_open", "bm", 26), vec!["#rb.pin.a"]);
    assert_eq!(run("ap", "am", "bp", "bm_open", 26), vec!["#u1.pin.INNB"]);
    assert_eq!(
        run("ap", "am", "bp_open", "bm_open", 26),
        vec!["#rb.pin.a", "#u1.pin.INNB"]
    );
}
