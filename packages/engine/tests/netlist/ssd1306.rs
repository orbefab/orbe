//! An `ssd1306`: its pins, its address, 0x3C or 0x3D, and SDA's open-drain stage. An `sh1106`
//! takes the same fields under the same rules.

use orbe_engine::diagnostic::{Diagnostic, ValueRule};
use orbe_engine::netlist::{self, Chip, Model, engine_kinds};

fn chip(address: u32, low_drop: f64) -> String {
    format!(
        r#"{{
      "version": 1,
      "seed": 0,
      "analysis": {{ "transient": {{ "stop_ps": 1000000000, "max_step_ps": 1000000, "grid_ps": 1000000 }} }},
      "ground": "gnd",
      "nets": ["gnd", "vdd", "scl", "sda", "res"],
      "parts": [{{
        "name": "u1",
        "kind": "ssd1306",
        "pins": {{ "VDD": "vdd", "VSS": "gnd", "SCL": "scl", "SDA": "sda", "RES": "res" }},
        "address": {address},
        "low_drop": {{ "value": {low_drop}, "unit": "V" }},
        "low_resistance": {{ "value": 1000.0, "unit": "ohm" }},
        "input_threshold": {{
          "low": {{ "value": 0.2, "unit": "1" }},
          "high": {{ "value": 0.8, "unit": "1" }}
        }}
      }}]
    }}"#
    )
}

#[test]
fn a_part_keeps_its_address_and_its_stage() {
    let netlist = netlist::parse(chip(0x3c, 0.0).as_bytes()).unwrap();
    let Model::Chip(Chip::Ssd1306(dev)) = &netlist.parts().next().unwrap().1.model else {
        panic!("u1 is an ssd1306");
    };
    assert_eq!(dev.address, 0x3c);
    assert_eq!(dev.low_resistance.si.get(), 1000.0);
    assert_eq!(dev.input_threshold.high.si.get(), 0.8);
    let (_, pins, _) = engine_kinds()
        .iter()
        .find(|(name, _, _)| *name == "ssd1306")
        .expect("orbe check knows the kind");
    assert_eq!(*pins, ["VDD", "VSS", "SCL", "SDA", "RES"]);
}

#[test]
fn an_address_sa0_cannot_select_is_unsupported() {
    assert!(netlist::parse(chip(0x3d, 0.0).as_bytes()).is_ok());
    let err = netlist::parse(chip(0x3e, 0.0).as_bytes()).unwrap_err();
    assert!(err.iter().any(|d| matches!(
        d,
        Diagnostic::NetlistValue { field, rule: ValueRule::Unsupported, .. } if field == "address"
    )));
}

#[test]
fn a_negative_low_drop_is_refused() {
    let err = netlist::parse(chip(0x3c, -0.1).as_bytes()).unwrap_err();
    assert!(err.iter().any(|d| matches!(
        d,
        Diagnostic::NetlistValue { field, rule: ValueRule::NonNegative, .. } if field == "low_drop"
    )));
}

#[test]
fn ratings_are_optional_and_validated_when_present() {
    let base = chip(0x3c, 0.0);
    let rated = base.replace(
        "        }\n      }]",
        "        },\n        \"ratings\": {\n          \"rail_margin\": { \"value\": 0.3, \"unit\": \"V\" },\n          \"supply_voltage\": { \"value\": 4.0, \"unit\": \"V\" }\n        }\n      }]",
    );
    let parsed = netlist::parse(rated.as_bytes()).unwrap();
    let Model::Chip(Chip::Ssd1306(dev)) = &parsed.parts().next().unwrap().1.model else {
        panic!("u1 is an ssd1306");
    };
    let ratings = dev.ratings.as_ref().unwrap();
    assert_eq!(ratings.rail_margin.as_ref().unwrap().si.get(), 0.3);
    assert_eq!(ratings.supply_voltage.as_ref().unwrap().si.get(), 4.0);

    let bad_unit = rated.replace(
        r#""value": 0.3, "unit": "V""#,
        r#""value": 0.3, "unit": "A""#,
    );
    let err = netlist::parse(bad_unit.as_bytes()).unwrap_err();
    assert!(err.iter().any(|d| matches!(
        d,
        Diagnostic::NetlistUnit { field, .. } if field == "ratings.rail_margin"
    )));

    let zero = rated.replace(
        r#""value": 4.0, "unit": "V""#,
        r#""value": 0.0, "unit": "V""#,
    );
    let err = netlist::parse(zero.as_bytes()).unwrap_err();
    assert!(err.iter().any(|d| matches!(
        d,
        Diagnostic::NetlistValue { field, rule: ValueRule::Positive, .. } if field == "ratings.supply_voltage"
    )));
}

#[test]
fn an_sh1106_takes_the_same_fields_and_rules() {
    let sh1106 =
        |address| chip(address, 0.0).replace(r#""kind": "ssd1306""#, r#""kind": "sh1106""#);
    let netlist = netlist::parse(sh1106(0x3d).as_bytes()).unwrap();
    let Model::Chip(Chip::Sh1106(dev)) = &netlist.parts().next().unwrap().1.model else {
        panic!("u1 is an sh1106");
    };
    assert_eq!(dev.address, 0x3d);
    assert_eq!(dev.low_resistance.si.get(), 1000.0);
    let (_, pins, _) = engine_kinds()
        .iter()
        .find(|(name, _, _)| *name == "sh1106")
        .expect("orbe check knows the kind");
    assert_eq!(*pins, ["VDD", "VSS", "SCL", "SDA", "RES"]);
    let err = netlist::parse(sh1106(0x3e).as_bytes()).unwrap_err();
    assert!(err.iter().any(|d| matches!(
        d,
        Diagnostic::NetlistValue { field, rule: ValueRule::Unsupported, .. } if field == "address"
    )));
}
