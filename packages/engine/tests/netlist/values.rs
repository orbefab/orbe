use orbe_engine::netlist::{self};

fn diode_at(is: &str, n: &str) -> String {
    format!(
        r#"{{
      "version": 1,
      "seed": 0,
      "analysis": {{ "op": {{}} }},
      "ground": "gnd",
      "nets": ["gnd", "a", "b"],
      "parts": [
        {{
          "name": "v1",
          "kind": "voltage_source",
          "pins": {{ "p": "a", "n": "gnd" }},
          "voltage": {{ "value": 1.0, "unit": "V" }}
        }},
        {{
          "name": "r1",
          "kind": "resistor",
          "pins": {{ "a": "a", "b": "b" }},
          "resistance": {{ "value": 1000.0, "unit": "ohm" }},
          "ratings": {{ "power": null }}
        }},
        {{
          "name": "d1",
          "kind": "diode",
          "pins": {{ "anode": "b", "cathode": "gnd" }},
          "saturation_current": {{ "value": {is}, "unit": "A" }},
          "emission_coefficient": {{ "value": {n}, "unit": "1" }},
          "series_resistance": {{ "value": 1.0, "unit": "ohm" }},
          "ratings": {{ "current": null, "power": null }}
        }}
      ]
    }}"#
    )
}

fn junction_value_error(json: &str) -> String {
    let err = netlist::parse(json.as_bytes()).unwrap_err();
    assert_eq!(err.len(), 1, "{err:?}");
    let text = serde_json::to_string(&err[0]).unwrap();
    assert!(text.contains(r#""code":"netlist.value""#), "{text}");
    assert!(text.contains(r#""rule":"finite_junction""#), "{text}");
    assert!(
        text.contains("n*VT must be normal, and vcrit must be finite and positive"),
        "{text}"
    );
    text
}

#[test]
fn a_junction_with_a_non_finite_vcrit_is_a_value_error() {
    let text = junction_value_error(&diode_at("1e-308", "100"));
    assert!(text.contains(r#""field":"saturation_current""#), "{text}");
    assert!(text.contains(r##""refs":["#d1"]"##), "{text}");
}

#[test]
fn a_tiny_emission_coefficient_is_a_value_error() {
    let text = junction_value_error(&diode_at("1e-14", "1e-300"));
    assert!(text.contains(r#""field":"emission_coefficient""#), "{text}");
}

#[test]
fn a_subnormal_saturation_current_prints_like_its_data_number() {
    let text = junction_value_error(&diode_at("1e-308", "100"));
    let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    let number = doc["data"]["value"].to_string();
    let message = doc["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("is {number};")),
        "{message} vs {number}"
    );
    assert_eq!(number, "1e-308");
}
