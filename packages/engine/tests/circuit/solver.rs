use orbe_engine::diagnostic::Severity;

fn simulate(bytes: &[u8]) -> orbe_engine::run_folder::Results {
    let netlist = orbe_engine::netlist::parse(bytes).unwrap();
    orbe_engine::simulate(&netlist)
}

fn source_and_resistor(volts: &str, ohms: &str) -> String {
    format!(
        r#"{{
      "version": 1,
      "seed": 0,
      "analysis": {{ "op": {{}} }},
      "ground": "gnd",
      "nets": ["gnd", "vin"],
      "parts": [
        {{
          "name": "r1",
          "kind": "resistor",
          "pins": {{ "a": "vin", "b": "gnd" }},
          "resistance": {{ "value": {ohms}, "unit": "ohm" }},
          "ratings": {{ "power": null }}
        }},
        {{
          "name": "v1",
          "kind": "voltage_source",
          "pins": {{ "p": "vin", "n": "gnd" }},
          "voltage": {{ "value": {volts}, "unit": "V" }}
        }}
      ]
    }}"#
    )
}

#[test]
fn a_huge_voltage_across_one_ohm_is_nonfinite_at_the_resistor() {
    let results = simulate(source_and_resistor("1e200", "1.0").as_bytes());
    assert!(results.observations().op().is_none());
    assert_eq!(
        results.diagnostics().len(),
        1,
        "{:?}",
        results.diagnostics()
    );
    let found = &results.diagnostics()[0];
    assert_eq!(found.code(), "solver.nonfinite");
    assert_eq!(found.severity(), Severity::Error);
    assert_eq!(found.refs(), vec!["#r1".parse().unwrap()]);
    assert_eq!(found.at(), Some(orbe_model::Time::ZERO));
}

#[test]
fn a_huge_voltage_across_a_tiny_resistor_is_nonfinite_in_the_solution() {
    let results = simulate(source_and_resistor("1e200", "1e-300").as_bytes());
    assert!(results.observations().op().is_none());
    assert_eq!(
        results.diagnostics().len(),
        1,
        "{:?}",
        results.diagnostics()
    );
    let found = &results.diagnostics()[0];
    assert_eq!(found.code(), "solver.nonfinite");
    assert_eq!(found.refs(), vec!["#net.vin".parse().unwrap()]);
}

fn chain(signal_nets: usize) -> String {
    let mut nets = vec!["\"gnd\"".to_string()];
    let mut parts = Vec::new();
    let mut previous = "gnd".to_string();
    for index in 0..signal_nets {
        let net = format!("n{index}");
        nets.push(format!("\"{net}\""));
        parts.push(format!(
            r#"{{"name":"r{index}","kind":"resistor","pins":{{"a":"{previous}","b":"{net}"}},"resistance":{{"value":1000.0,"unit":"ohm"}},"ratings":{{"power":null}}}}"#
        ));
        previous = net;
    }
    format!(
        r#"{{"version":1,"seed":0,"analysis":{{"op":{{}}}},"ground":"gnd","nets":[{}],"parts":[{}]}}"#,
        nets.join(","),
        parts.join(",")
    )
}

#[test]
fn a_chain_one_past_the_solver_limit_is_too_large() {
    let results = simulate(chain(4097).as_bytes());
    assert!(results.observations().op().is_none());
    assert_eq!(
        results.diagnostics().len(),
        1,
        "{:?}",
        results.diagnostics()
    );
    let found = &results.diagnostics()[0];
    assert_eq!(found.code(), "solver.too_large");
    assert_eq!(found.severity(), Severity::Error);
    let text = serde_json::to_string(found).unwrap();
    assert!(
        text.contains(r#""data":{"limit":4096,"unknowns":4097}"#),
        "{text}"
    );
    assert_eq!(found.at(), Some(orbe_model::Time::ZERO));
}

/// `volts` on `vin`, `ohms` from `vin` to `a`, and a diode from `a` to ground, so every solve
/// is one of Newton's. `second` adds a second source on `vin`.
fn source_into_a_diode(volts: &str, ohms: &str, second: bool) -> String {
    let v2 = if second {
        r#",{"name":"v2","kind":"voltage_source","pins":{"p":"vin","n":"gnd"},"voltage":{"value":3.0,"unit":"V"}}"#
    } else {
        ""
    };
    format!(
        r#"{{"version":1,"seed":0,"analysis":{{"op":{{}}}},"ground":"gnd","nets":["gnd","vin","a"],"parts":[
          {{"name":"v1","kind":"voltage_source","pins":{{"p":"vin","n":"gnd"}},"voltage":{{"value":{volts},"unit":"V"}}}},
          {{"name":"r1","kind":"resistor","pins":{{"a":"vin","b":"a"}},"resistance":{{"value":{ohms},"unit":"ohm"}},"ratings":{{"power":null}}}},
          {{"name":"d1","kind":"diode","pins":{{"anode":"a","cathode":"gnd"}},
            "saturation_current":{{"value":1e-14,"unit":"A"}},"emission_coefficient":{{"value":1.0,"unit":"1"}},
            "series_resistance":{{"value":1.0,"unit":"ohm"}},"ratings":{{"current":null,"power":null}}}}{v2}]}}"#
    )
}

/// The one diagnostic `json`'s run gives, after checking it gave no operating point.
fn only_diagnostic(json: &str) -> orbe_engine::diagnostic::Diagnostic {
    let results = simulate(json.as_bytes());
    assert!(results.observations().op().is_none());
    let [found] = results.diagnostics() else {
        panic!("{:?}", results.diagnostics());
    };
    assert_eq!(found.severity(), Severity::Error);
    assert_eq!(found.at(), Some(orbe_model::Time::ZERO));
    found.clone()
}

#[test]
fn a_huge_voltage_across_a_tiny_resistor_into_a_diode_is_nonfinite_in_the_solution() {
    let found = only_diagnostic(&source_into_a_diode("1e200", "1e-300", false));
    assert_eq!(found.code(), "solver.nonfinite");
    assert_eq!(found.refs(), vec!["#net.vin".parse().unwrap()]);
}

#[test]
fn parallel_sources_beside_a_diode_are_singular_at_the_second_source() {
    let found = only_diagnostic(&source_into_a_diode("5.0", "1000.0", true));
    assert_eq!(found.code(), "solver.singular");
    assert_eq!(found.refs(), vec!["#v2".parse().unwrap()]);
}

/// Asserts that advancing `netlist` in one call matches advancing it across `splits` bit for bit
/// on every probed net and part quantity and every diagnostic.
fn assert_split_identical(json: &str, splits: &[u64]) -> orbe_engine::run_folder::Results {
    let netlist = orbe_engine::netlist::parse(json.as_bytes()).unwrap();
    let batch = orbe_engine::simulate(&netlist);
    let mut one = orbe_engine::Session::open(netlist.clone()).unwrap();
    let mut chunked = orbe_engine::Session::open(netlist).unwrap();
    let stop = splits[splits.len() - 1];
    one.advance_to(orbe_model::Time::from_ps(stop));
    for &t in splits {
        chunked.advance_to(orbe_model::Time::from_ps(t));
    }
    let p1 = one.probe().unwrap();
    let p2 = chunked.probe().unwrap();
    assert_eq!(p1.at(), p2.at());
    assert_eq!(
        p1.values()
            .iter()
            .map(|v| v.get().to_bits())
            .collect::<Vec<_>>(),
        p2.values()
            .iter()
            .map(|v| v.get().to_bits())
            .collect::<Vec<_>>(),
    );
    assert_eq!(one.diagnostics(), chunked.diagnostics());
    assert_eq!(batch.diagnostics(), one.diagnostics());
    batch
}

/// Adverse scene: supply interruption (5 V -> 0 V -> 5 V) on a board with a linear regulator,
/// decoupling cap, LED, active chip with `Draw`, and a toggling linear signal branch.
#[test]
fn supply_interruption_with_regulator_diode_and_draw_stays_exact_and_split_independent() {
    let json = r#"{
      "version": 1, "seed": 0,
      "analysis": { "transient": { "stop_ps": 6000000000, "max_step_ps": 100000000, "grid_ps": 100000000 } },
      "ground": "gnd",
      "nets": ["gnd", "vin", "v33", "a", "sig", "mid", "rs", "rw", "e", "d4", "d5", "d6", "d7", "v0", "bl"],
      "parts": [
        { "name": "v_in", "kind": "voltage_source", "pins": { "p": "vin", "n": "gnd" },
          "voltage": { "kind": "steps", "initial": { "value": 5.0, "unit": "V" },
            "events": [
              { "t_ps": 1500000000, "level": { "value": 0.0, "unit": "V" } },
              { "t_ps": 3500000000, "level": { "value": 5.0, "unit": "V" } }
            ] } },
        { "name": "u_reg", "kind": "linear_regulator",
          "pins": { "in": "vin", "out": "v33", "gnd": "gnd" },
          "output_voltage": { "value": 3.3, "unit": "V" },
          "line_regulation": { "value": 9.756e-5, "unit": "1" },
          "output_resistance": { "value": 0.00125, "unit": "ohm" },
          "dropout_voltage": { "value": 1.086, "unit": "V" },
          "dropout_resistance": { "value": 0.143, "unit": "ohm" },
          "current_limit": { "value": 1.2, "unit": "A" },
          "quiescent_current": { "value": 0.005, "unit": "A" },
          "ground_current_ratio": { "value": 0.01, "unit": "1" },
          "ratings": { "current": null, "power": null } },
        { "name": "c_out", "kind": "capacitor", "pins": { "a": "v33", "b": "gnd" },
          "capacitance": { "value": 1e-6, "unit": "F" }, "initial": null },
        { "name": "r_load", "kind": "resistor", "pins": { "a": "v33", "b": "gnd" },
          "resistance": { "value": 500.0, "unit": "ohm" }, "ratings": { "power": null } },
        { "name": "r_led", "kind": "resistor", "pins": { "a": "v33", "b": "a" },
          "resistance": { "value": 330.0, "unit": "ohm" }, "ratings": { "power": null } },
        { "name": "led1", "kind": "led", "pins": { "anode": "a", "cathode": "gnd" },
          "saturation_current": { "value": 6.711e-10, "unit": "A" },
          "emission_coefficient": { "value": 4.427, "unit": "1" },
          "series_resistance": { "value": 2.115, "unit": "ohm" },
          "ratings": { "current": null, "power": null } },
        { "name": "v_sig", "kind": "voltage_source", "pins": { "p": "sig", "n": "gnd" },
          "voltage": { "kind": "pulse", "initial": { "value": 0.0, "unit": "V" },
            "pulsed": { "value": 3.3, "unit": "V" },
            "delay_ps": 100000000, "width_ps": 200000000, "period_ps": 500000000 } },
        { "name": "r_s1", "kind": "resistor", "pins": { "a": "sig", "b": "mid" },
          "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } },
        { "name": "r_s2", "kind": "resistor", "pins": { "a": "mid", "b": "gnd" },
          "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } },
        { "name": "r_v0", "kind": "resistor", "pins": { "a": "v0", "b": "gnd" },
          "resistance": { "value": 10000.0, "unit": "ohm" }, "ratings": { "power": null } },
        { "name": "r_bl", "kind": "resistor", "pins": { "a": "bl", "b": "gnd" },
          "resistance": { "value": 10000.0, "unit": "ohm" }, "ratings": { "power": null } },
        { "name": "lcd", "kind": "hd44780",
          "pins": {
            "VSS": "gnd", "VDD": "v33", "V0": "v0",
            "RS": "rs", "RW": "rw", "E": "e",
            "D0": "gnd", "D1": "gnd", "D2": "gnd", "D3": "gnd",
            "D4": "d4", "D5": "d5", "D6": "d6", "D7": "d7",
            "A": "bl", "K": "gnd"
          },
          "output": { "high_drop": { "value": 0.0, "unit": "V" }, "high_resistance": { "value": 100.0, "unit": "ohm" },
                      "low_drop": { "value": 0.0, "unit": "V" }, "low_resistance": { "value": 100.0, "unit": "ohm" } },
          "pull_up": { "value": 20000.0, "unit": "ohm" },
          "input_threshold": { "low": { "value": 0.2, "unit": "1" }, "high": { "value": 0.7, "unit": "1" } },
          "operating_voltage": { "value": 3.0, "unit": "V" },
          "lcd_voltage": { "value": 3.0, "unit": "V" },
          "backlight_voltage": { "value": 3.0, "unit": "V" },
          "draw": { "logic_current": { "value": 0.001, "unit": "A" }, "holds_above": { "value": 2.7, "unit": "V" } } }
      ]
    }"#;
    let results = assert_split_identical(
        json,
        &[
            500_000_000,
            1_600_000_000,
            2_500_000_000,
            3_600_000_000,
            6_000_000_000,
        ],
    );
    let errors: Vec<_> = results
        .diagnostics()
        .iter()
        .filter(|d| d.severity() == Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let trace = results.trace().unwrap();
    let col = trace
        .columns()
        .iter()
        .position(|r| r.to_string() == "#net.v33")
        .unwrap();
    let v33 = trace.column(col);
    // Powered before dropout, collapsed during interruption, recovered after.
    assert!((v33[10] - 3.3).abs() < 0.05, "before drop: {}", v33[10]);
    assert!(v33[30] < 0.2, "during drop: {}", v33[30]);
    assert!((v33[55] - 3.3).abs() < 0.05, "after recovery: {}", v33[55]);
}

/// Adverse scene: back-feed from a 5 V rail through a pull-up and protection diode into a 3.3 V
/// regulated rail whose input supply drops out, while an independent signal branch toggles.
#[test]
fn back_feed_into_regulated_rail_stays_exact_and_split_independent() {
    let json = r#"{
      "version": 1, "seed": 0,
      "analysis": { "transient": { "stop_ps": 4000000000, "max_step_ps": 100000000, "grid_ps": 100000000 } },
      "ground": "gnd",
      "nets": ["gnd", "v5", "vin", "v33", "bus", "sig", "mid"],
      "parts": [
        { "name": "v_5v", "kind": "voltage_source", "pins": { "p": "v5", "n": "gnd" },
          "voltage": { "kind": "step", "initial": { "value": 0.0, "unit": "V" },
            "final": { "value": 5.0, "unit": "V" }, "at_ps": 1500000000 } },
        { "name": "v_in", "kind": "voltage_source", "pins": { "p": "vin", "n": "gnd" },
          "voltage": { "value": 5.0, "unit": "V" } },
        { "name": "u_reg", "kind": "linear_regulator",
          "pins": { "in": "vin", "out": "v33", "gnd": "gnd" },
          "output_voltage": { "value": 3.3, "unit": "V" },
          "line_regulation": { "value": 9.756e-5, "unit": "1" },
          "output_resistance": { "value": 0.00125, "unit": "ohm" },
          "dropout_voltage": { "value": 1.086, "unit": "V" },
          "dropout_resistance": { "value": 0.143, "unit": "ohm" },
          "current_limit": { "value": 1.2, "unit": "A" },
          "quiescent_current": { "value": 0.005, "unit": "A" },
          "ground_current_ratio": { "value": 0.01, "unit": "1" },
          "ratings": { "current": null, "power": null } },
        { "name": "c_33", "kind": "capacitor", "pins": { "a": "v33", "b": "gnd" },
          "capacitance": { "value": 1e-7, "unit": "F" }, "initial": null },
        { "name": "r_bleed", "kind": "resistor", "pins": { "a": "v33", "b": "gnd" },
          "resistance": { "value": 10000.0, "unit": "ohm" }, "ratings": { "power": null } },
        { "name": "r_pu", "kind": "resistor", "pins": { "a": "v5", "b": "bus" },
          "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } },
        { "name": "d_esd", "kind": "diode", "pins": { "anode": "bus", "cathode": "v33" },
          "saturation_current": { "value": 1e-12, "unit": "A" },
          "emission_coefficient": { "value": 1.0, "unit": "1" },
          "series_resistance": { "value": 1.0, "unit": "ohm" },
          "ratings": { "current": null, "power": null } },
        { "name": "v_sig", "kind": "voltage_source", "pins": { "p": "sig", "n": "gnd" },
          "voltage": { "kind": "pulse", "initial": { "value": 0.0, "unit": "V" },
            "pulsed": { "value": 5.0, "unit": "V" },
            "delay_ps": 100000000, "width_ps": 200000000, "period_ps": 500000000 } },
        { "name": "r_s1", "kind": "resistor", "pins": { "a": "sig", "b": "mid" },
          "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } },
        { "name": "r_s2", "kind": "resistor", "pins": { "a": "mid", "b": "gnd" },
          "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } }
      ]
    }"#;
    let results = assert_split_identical(
        json,
        &[500_000_000, 1_550_000_000, 2_500_000_000, 4_000_000_000],
    );
    let errors: Vec<_> = results
        .diagnostics()
        .iter()
        .filter(|d| d.severity() == Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let trace = results.trace().unwrap();
    let col = trace
        .columns()
        .iter()
        .position(|r| r.to_string() == "#net.v33")
        .unwrap();
    let v33 = trace.column(col);
    // Before 5 V bus turns on: regulated at 3.3 V. After 5 V turns on: reverse-blocked regulator
    // lets 5 V pull-up through ESD diode back-feed v33 above 3.9 V.
    assert!((v33[10] - 3.3).abs() < 0.05, "regulated: {}", v33[10]);
    assert!(v33[35] > 3.9 && v33[35] < 4.5, "back-fed: {}", v33[35]);
}
