use orbe_engine::netlist::{self, Model, RatingKind};

use orbe_engine::name::Quantity;

/// `m1` from `vin` to ground with every field, one field's unit and value replaced when
/// `changed` names it.
fn motor(changed: Option<(&str, &str, &str)>) -> String {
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
          "name": "m1",
          "kind": "dc_motor",
          "pins": {{ "a": "vin", "b": "gnd" }},
          {}, {}, {}, {}, {}, {}, {}, {}, {},
          "ratings": {{ "current": {{ "value": 0.78, "unit": "A" }}, {} }}
        }}
      ]
    }}"#,
        field("resistance", "ohm", "7.692"),
        field("inductance", "H", "0.001"),
        field("loss_resistance", "ohm", "1000.0"),
        field("motor_constant", "V*s/rad", "0.007723"),
        field("inertia", "kg*m^2", "1.8e-7"),
        field("friction_torque", "N*m", "0.0001699"),
        field("viscous_friction", "N*m*s/rad", "1e-8"),
        field("load_torque", "N*m", "0.0002"),
        field("gear_ratio", "1", "48.0"),
        field("voltage", "V", "6.0"),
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
fn a_motor_keeps_its_fields_and_has_i_v_p_and_rpm() {
    let netlist = netlist::parse(motor(None).as_bytes()).unwrap();
    let (_, part) = netlist.parts().next().unwrap();
    let Model::DcMotor(m) = &part.model else {
        panic!("{:?}", part.model);
    };
    assert_eq!(m.resistance.si.get(), 7.692);
    assert_eq!(m.inductance.si.get(), 0.001);
    assert_eq!(m.loss_resistance.as_ref().unwrap().si.get(), 1000.0);
    assert_eq!(m.motor_constant.si.get(), 0.007723);
    assert_eq!(m.inertia.si.get(), 1.8e-7);
    assert_eq!(m.friction_torque.si.get(), 0.0001699);
    assert_eq!(m.viscous_friction.si.get(), 1e-8);
    assert_eq!(m.load_torque.si.get(), 0.0002);
    assert_eq!(m.gear_ratio.si.get(), 48.0);
    assert_eq!(m.max_voltage.as_ref().unwrap().si.get(), 6.0);
    assert_eq!(part.model.pin_names(), ["a", "b"]);
    assert_eq!(
        part.model.quantities(),
        [Quantity::I, Quantity::V, Quantity::P, Quantity::Rpm]
    );
    let ratings = part.model.ratings();
    assert_eq!(ratings.len(), 1);
    assert_eq!(
        (ratings[0].0, ratings[0].1),
        (RatingKind::Current, Quantity::I)
    );
    assert_eq!(ratings[0].2.si.get(), 0.78);
}

#[test]
fn each_constant_names_its_unit_and_must_be_positive() {
    for (field, unit) in [
        ("resistance", "ohm"),
        ("inductance", "H"),
        ("loss_resistance", "ohm"),
        ("motor_constant", "V*s/rad"),
        ("inertia", "kg*m^2"),
        ("gear_ratio", "1"),
    ] {
        assert_eq!(
            rejected(&motor(Some((field, "mH", "1.0")))),
            [("netlist.unit".to_string(), field.to_string(), String::new())],
            "{field}"
        );
        for value in ["0.0", "-1.0"] {
            assert_eq!(
                rejected(&motor(Some((field, unit, value)))),
                [(
                    "netlist.value".to_string(),
                    field.to_string(),
                    "positive".to_string()
                )],
                "{field} {value}"
            );
        }
    }
}

#[test]
fn each_torque_may_be_zero_and_not_below() {
    for (field, unit) in [
        ("friction_torque", "N*m"),
        ("viscous_friction", "N*m*s/rad"),
        ("load_torque", "N*m"),
    ] {
        assert!(netlist::parse(motor(Some((field, unit, "0.0"))).as_bytes()).is_ok());
        assert_eq!(
            rejected(&motor(Some((field, unit, "-1e-4")))),
            [(
                "netlist.value".to_string(),
                field.to_string(),
                "non_negative".to_string()
            )],
            "{field}"
        );
    }
}

#[test]
fn a_missing_or_unknown_key_is_a_syntax_error() {
    let missing = motor(None).replace(r#""inertia": { "value": 1.8e-7, "unit": "kg*m^2" }, "#, "");
    let unknown = motor(None).replace(r#""inertia""#, r#""speed": 1, "inertia""#);
    for json in [missing, unknown] {
        let found = rejected(&json);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, "netlist.syntax", "{found:?}");
    }
}

#[test]
fn ratings_voltage_accepts_a_basis() {
    let peak = motor(None).replace(
        r#""voltage": { "value": 6.0, "unit": "V" }"#,
        r#""voltage": { "value": 6.0, "unit": "V", "basis": "peak" }"#,
    );
    let parsed = netlist::parse(peak.as_bytes()).unwrap();
    let (_, part) = parsed.parts().next().unwrap();
    let Model::DcMotor(m) = &part.model else {
        panic!();
    };
    assert_eq!(
        m.max_voltage.as_ref().unwrap().basis,
        Some(netlist::Basis::Peak)
    );

    let sustained = motor(None).replace(
        r#""voltage": { "value": 6.0, "unit": "V" }"#,
        r#""voltage": { "value": 6.0, "unit": "V", "basis": { "sustained": { "average": "rms", "tau": { "value": 0.1, "unit": "s" } } } }"#,
    );
    let parsed = netlist::parse(sustained.as_bytes()).unwrap();
    let (_, part) = parsed.parts().next().unwrap();
    let Model::DcMotor(m) = &part.model else {
        panic!();
    };
    assert_eq!(
        m.max_voltage.as_ref().unwrap().basis,
        Some(netlist::Basis::Sustained {
            tau_ps: 100_000_000_000,
            average: netlist::Average::Rms,
        })
    );
}
