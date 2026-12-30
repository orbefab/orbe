use orbe_engine::netlist::{self, Chip, Model};

use crate::common::errors;

fn document(extra: &str) -> String {
    format!(
        r#"{{
      "version": 1,
      "seed": 0,
      "analysis": {{ "op": {{}} }},
      "ground": "gnd",
      "nets": ["gnd", "vcc", "base", "avdd", "inna", "inpa", "innb", "inpb", "sck", "dout"],
      "parts": [{{
        "name": "u1",
        "kind": "hx711",
        "pins": {{
          "VSUP": "vcc",
          "BASE": "base",
          "AVDD": "avdd",
          "AGND": "gnd",
          "INNA": "inna",
          "INPA": "inpa",
          "INNB": "innb",
          "INPB": "inpb",
          "PD_SCK": "sck",
          "DOUT": "dout",
          "DVDD": "vcc"
        }},
        "output": {{
          "high_drop": {{ "value": 0.0, "unit": "V" }},
          "high_resistance": {{ "value": 100.0, "unit": "ohm" }},
          "low_drop": {{ "value": 0.0, "unit": "V" }},
          "low_resistance": {{ "value": 100.0, "unit": "ohm" }}
        }},
        "input_threshold": {{
          "low": {{ "value": 0.3, "unit": "1" }},
          "high": {{ "value": 0.7, "unit": "1" }}
        }},
        "fast": false{extra}
      }}]
    }}"#
    )
}

#[test]
fn parses_an_hx711_with_ratings() {
    let text = document(
        r#", "ratings": {
            "supply_min": { "value": 2.6, "unit": "V" },
            "supply_max": { "value": 5.5, "unit": "V" }
        }"#,
    );
    let parsed = netlist::parse(text.as_bytes()).unwrap();
    let part = parsed.parts().next().unwrap().1;
    assert_eq!(part.model.pin_names().len(), 11);
    assert!(part.model.quantities().is_empty());
    let Model::Chip(Chip::Hx711(dev)) = &part.model else {
        panic!("not an hx711");
    };
    assert!(!dev.fast);
    let ratings = dev.ratings.as_ref().unwrap();
    assert_eq!(ratings.supply_min.as_ref().unwrap().si.get(), 2.6);
    assert_eq!(ratings.supply_max.as_ref().unwrap().si.get(), 5.5);
}

#[test]
fn rejects_supply_min_at_or_above_supply_max() {
    let text = document(
        r#", "ratings": {
            "supply_min": { "value": 5.5, "unit": "V" },
            "supply_max": { "value": 5.5, "unit": "V" }
        }"#,
    );
    assert_eq!(
        errors(&text),
        [
            r##""netlist.value" ["#u1"] {"field":"ratings.supply_min","rule":"above_high","value":5.5}"##
        ]
    );
}
