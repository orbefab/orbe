//! An `hc_sr501` time field outside its bounds is refused with its own bounds in seconds.

use orbe_engine::netlist;
use serde_json::{Value, json};

const S: u64 = 1_000_000_000_000;

fn pir(warmup_ps: u64, delay_ps: u64) -> Value {
    json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": S, "max_step_ps": S / 10, "grid_ps": S / 10 } },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "out"],
        "parts": [
            { "name": "vsrc", "kind": "voltage_source", "pins": { "p": "vcc", "n": "gnd" },
              "voltage": { "value": 5.0, "unit": "V" } },
            { "name": "pir", "kind": "hc_sr501", "pins": { "VCC": "vcc", "OUT": "out", "GND": "gnd" },
              "output_high": { "value": 3.3, "unit": "V" },
              "output_resistance": { "value": 1000.0, "unit": "ohm" },
              "warmup": { "value": warmup_ps, "unit": "ps" },
              "delay": { "value": delay_ps, "unit": "ps" },
              "retrigger": true,
              "motion": { "value": 0.0, "unit": "1" } }
        ]
    })
}

/// Each diagnostic as its code, message and data.
fn refused(doc: &Value) -> Vec<(String, String, Value)> {
    let found = netlist::parse(doc.to_string().as_bytes()).unwrap_err();
    found
        .iter()
        .map(|d| {
            let json = serde_json::to_value(d).unwrap();
            (
                d.code().to_string(),
                json["message"].as_str().unwrap().to_string(),
                json["data"].clone(),
            )
        })
        .collect()
}

#[test]
fn a_delay_below_5_s_names_the_delay_bounds_in_seconds() {
    assert_eq!(
        refused(&pir(2 * S, 4 * S)),
        [(
            "netlist.value".to_string(),
            "#pir delay is 4 s; it must be from 5 s to 300 s, in whole picoseconds".to_string(),
            json!({ "field": "delay", "rule": "range", "value": 4e12 }),
        )]
    );
}

#[test]
fn a_warmup_past_a_minute_names_the_warmup_bounds_in_seconds() {
    let found = refused(&pir(61 * S, 5 * S));
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(
        found[0].1,
        "#pir warmup is 61 s; it must be from 0 s to 60 s, in whole picoseconds"
    );
}
