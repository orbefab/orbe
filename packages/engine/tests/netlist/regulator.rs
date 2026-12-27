use orbe_engine::netlist::{self};

fn regulator(fields: &str) -> String {
    format!(
        r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "op": {{}} }},
          "ground": "gnd",
          "nets": ["gnd", "vin", "vout"],
          "parts": [
            {{
              "name": "u1",
              "kind": "linear_regulator",
              "pins": {{ "in": "vin", "out": "vout", "gnd": "gnd" }},
              {fields}
            }}
          ]
        }}"#
    )
}

fn fitted() -> String {
    regulator(
        r#"
          "output_voltage": { "value": 3.3, "unit": "V" },
          "line_regulation": { "value": 0.0, "unit": "1" },
          "output_resistance": { "value": 0.00125, "unit": "ohm" },
          "dropout_voltage": { "value": 1.1, "unit": "V" },
          "dropout_resistance": { "value": 0.14, "unit": "ohm" },
          "current_limit": { "value": 1.2, "unit": "A" },
          "quiescent_current": { "value": 0.0, "unit": "A" },
          "ground_current_ratio": { "value": 0.0, "unit": "1" },
          "ratings": { "current": null, "power": null }
        "#,
    )
}

fn codes(json: &str) -> Vec<String> {
    netlist::parse(json.as_bytes())
        .unwrap_err()
        .iter()
        .map(|d| {
            let doc: serde_json::Value =
                serde_json::from_str(&serde_json::to_string(d).unwrap()).unwrap();
            format!(
                "{} {} {}",
                doc["code"].as_str().unwrap(),
                doc["data"]["field"].as_str().unwrap_or(""),
                doc["data"]["rule"].as_str().unwrap_or("")
            )
        })
        .collect()
}

fn edited(field: &str, value: &str, unit: &str) -> String {
    let mut doc: serde_json::Value = serde_json::from_str(&fitted()).unwrap();
    let part = &mut doc["parts"][0];
    let target = if let Some(name) = field.strip_prefix("ratings.") {
        &mut part["ratings"][name]
    } else {
        &mut part[field]
    };
    *target = serde_json::json!({
        "value": serde_json::from_str::<serde_json::Value>(value).unwrap(),
        "unit": unit,
    });
    doc.to_string()
}

#[test]
fn each_field_rejects_a_bad_value_and_the_wrong_unit() {
    let cases = [
        (
            "output_voltage",
            "V",
            "mV",
            &[("0.0", "positive"), ("-1.0", "positive")][..],
        ),
        (
            "output_resistance",
            "ohm",
            "kohm",
            &[("0.0", "positive"), ("-1.0", "positive")][..],
        ),
        (
            "dropout_voltage",
            "V",
            "mV",
            &[("0.0", "positive"), ("-1.0", "positive")][..],
        ),
        (
            "dropout_resistance",
            "ohm",
            "kohm",
            &[("0.0", "positive"), ("-1.0", "positive")][..],
        ),
        (
            "current_limit",
            "A",
            "mA",
            &[("0.0", "positive"), ("-1.0", "positive")][..],
        ),
        (
            "line_regulation",
            "1",
            "V",
            &[("1.0", "below_one"), ("-0.1", "below_one")][..],
        ),
        (
            "quiescent_current",
            "A",
            "mA",
            &[("-0.001", "non_negative")][..],
        ),
        (
            "ground_current_ratio",
            "1",
            "A",
            &[("-0.2", "non_negative")][..],
        ),
        (
            "ratings.current",
            "A",
            "mA",
            &[("0.0", "positive"), ("-1.0", "positive")][..],
        ),
        (
            "ratings.power",
            "W",
            "mW",
            &[("0.0", "positive"), ("-1.0", "positive")][..],
        ),
        (
            "ratings.input_voltage",
            "V",
            "mV",
            &[("0.0", "positive"), ("-1.0", "positive")][..],
        ),
        (
            "ratings.reverse_voltage",
            "V",
            "mV",
            &[("0.0", "positive"), ("-1.0", "positive")][..],
        ),
    ];
    for (field, unit, wrong, rejects) in cases {
        assert_eq!(
            codes(&edited(field, "1.0", wrong)),
            [format!("netlist.unit {field} ")],
            "{field}"
        );
        for (value, rule) in rejects {
            assert_eq!(
                codes(&edited(field, value, unit)),
                [format!("netlist.value {field} {rule}")],
                "{field} {value}"
            );
        }
    }
}

#[test]
fn a_reverse_diode_follows_the_diode_rules_under_its_own_field() {
    for (current, resistance, want) in [
        ("1e-13", "0.0", "series_resistance positive"),
        ("1.0", "0.05", "emission_coefficient finite_junction"),
    ] {
        let diode = format!(
            r#""reverse_diode": {{ "saturation_current": {{ "value": {current}, "unit": "A" }},
                "emission_coefficient": {{ "value": 1.0, "unit": "1" }}, "series_resistance": {{ "value": {resistance}, "unit": "ohm" }} }}, "ratings""#
        );
        let found = codes(&fitted().replace(r#""ratings""#, &diode)).join(" ");
        assert_eq!(found.replace("netlist.value reverse_diode.", ""), want);
    }
}
