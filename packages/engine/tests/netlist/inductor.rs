use orbe_engine::netlist::{self};

/// `l1` from `vin` to ground, with one field's unit and value replaced when `changed` names it.
fn inductor(changed: Option<(&str, &str, &str)>) -> String {
    let field = |name: &str, unit: &str, value: &str| {
        let (unit, value) = match changed {
            Some((field, unit, value)) if field == name => (unit, value),
            _ => (unit, value),
        };
        format!(r#""{name}": {{ "value": {value}, "unit": "{unit}" }}"#)
    };
    format!(
        r#"{{
      "version": 1,
      "seed": 0,
      "analysis": {{ "op": {{}} }},
      "ground": "gnd",
      "nets": ["gnd", "vin"],
      "parts": [
        {{
          "name": "l1",
          "kind": "inductor",
          "pins": {{ "a": "vin", "b": "gnd" }},
          {},
          {}
        }}
      ]
    }}"#,
        field("inductance", "H", "0.505"),
        field("series_resistance", "ohm", "70.0"),
    )
}

/// `code`, `field` and `rule` of each diagnostic.
fn rejected(json: &str) -> Vec<(String, String, String)> {
    netlist::parse(json.as_bytes())
        .unwrap_err()
        .iter()
        .map(|d| {
            let d = serde_json::to_value(d).unwrap();
            let text = |key: &str| d["data"][key].as_str().unwrap_or("").to_string();
            (
                d["code"].as_str().unwrap().to_string(),
                text("field"),
                text("rule"),
            )
        })
        .collect()
}

#[test]
fn each_field_names_its_unit_and_must_be_positive_with_a_finite_reciprocal() {
    for (field, unit) in [("inductance", "H"), ("series_resistance", "ohm")] {
        assert_eq!(
            rejected(&inductor(Some((field, "mH", "1.0")))),
            [("netlist.unit".to_string(), field.to_string(), String::new())],
            "{field}"
        );
        for (value, rule) in [
            ("0.0", "positive"),
            ("-1.0", "positive"),
            ("1e-320", "finite_reciprocal"),
        ] {
            assert_eq!(
                rejected(&inductor(Some((field, unit, value)))),
                [(
                    "netlist.value".to_string(),
                    field.to_string(),
                    rule.to_string()
                )],
                "{field} {value}"
            );
        }
    }
}
