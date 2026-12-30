use orbe_model::Time;

use orbe_engine::netlist::{self, Model};

use crate::common;

use common::errors;

fn document(body: &str) -> String {
    format!(
        r#"{{
      "version": 1,
      "seed": 0,
      "analysis": {{ "op": {{}} }},
      "ground": "gnd",
      "nets": ["gnd", "ep", "ap", "am"],
      "parts": [{{
        "name": "lc1",
        "kind": "load_cell",
        {body}
      }}]
    }}"#
    )
}

fn value(number: &str, unit: &str) -> String {
    format!(r#"{{ "value": {number}, "unit": "{unit}" }}"#)
}

fn cell(
    resistance: &str,
    rated_output: &str,
    zero_balance: &str,
    capacity: &str,
    weight: &str,
) -> String {
    document(&format!(
        r#""pins": {{ "e_plus": "ep", "e_minus": "gnd", "a_plus": "ap", "a_minus": "am" }},
        "resistance": {resistance},
        "rated_output": {rated_output},
        "zero_balance": {zero_balance},
        "capacity": {capacity},
        "weight": {weight}"#
    ))
}

#[test]
fn parses_a_load_cell_with_every_field_and_rating() {
    let text = document(
        r#""pins": { "e_plus": "ep", "e_minus": "gnd", "a_plus": "ap", "a_minus": "am" },
        "resistance": { "value": 1000.0, "unit": "ohm" },
        "rated_output": { "value": 0.001, "unit": "1" },
        "zero_balance": { "value": 0.0, "unit": "1" },
        "capacity": { "value": 5.0, "unit": "kg" },
        "weight": {
            "kind": "steps",
            "initial": { "value": 0.5, "unit": "kg" },
            "events": [{ "t_ps": 1000, "level": { "value": 2.5, "unit": "kg" } }]
        },
        "ratings": { "voltage": { "value": 10.0, "unit": "V" } }"#,
    );
    let parsed = netlist::parse(text.as_bytes()).unwrap();
    let part = parsed.parts().next().unwrap().1;
    assert_eq!(
        part.model.pin_names(),
        &["e_plus", "e_minus", "a_plus", "a_minus"]
    );
    assert!(part.model.quantities().is_empty());
    let Model::LoadCell(lc) = &part.model else {
        panic!("not a load_cell");
    };
    assert_eq!(lc.resistance.si.get(), 1000.0);
    assert_eq!(lc.rated_output.si.get(), 0.001);
    assert_eq!(lc.zero_balance.si.get(), 0.0);
    assert_eq!(lc.capacity.si.get(), 5.0);
    assert_eq!(lc.weight.initial().si.get(), 0.5);
    assert_eq!(lc.weight.events().len(), 1);
    assert_eq!(lc.weight.events()[0].at, Time::from_ps(1000));
    assert_eq!(lc.weight.events()[0].to.si.get(), 2.5);
    assert_eq!(lc.max_voltage.as_ref().unwrap().si.get(), 10.0);
}

#[test]
fn rejects_bad_units_and_out_of_range_values() {
    assert_eq!(
        errors(&cell(
            &value("0", "ohm"),
            &value("0.001", "1"),
            &value("0", "1"),
            &value("5", "kg"),
            &value("1", "kg"),
        )),
        [r##""netlist.value" ["#lc1"] {"field":"resistance","rule":"positive","value":0.0}"##]
    );
    assert_eq!(
        errors(&cell(
            &value("1000", "ohm"),
            &value("0", "1"),
            &value("0", "1"),
            &value("5", "kg"),
            &value("1", "kg"),
        )),
        [r##""netlist.value" ["#lc1"] {"field":"rated_output","rule":"positive","value":0.0}"##]
    );
    assert_eq!(
        errors(&cell(
            &value("1000", "ohm"),
            &value("0.001", "1"),
            &value("0", "1"),
            &value("5", "g"),
            &value("1", "kg"),
        )),
        [r##""netlist.unit" ["#lc1"] {"expected":"kg","field":"capacity","found":"g"}"##]
    );
    let extreme = errors(&cell(
        &value("1000", "ohm"),
        &value("0.001", "1"),
        &value("0", "1"),
        &value("5", "kg"),
        &value("3000", "kg"),
    ));
    assert_eq!(extreme.len(), 1, "{extreme:?}");
    assert!(
        extreme[0].contains(r#""field":"weight","rule":"range""#),
        "{extreme:?}"
    );
}
