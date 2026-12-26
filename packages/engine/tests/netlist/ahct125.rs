//! An `ahct125` keeps its stage, its volt thresholds, its delays and its ratings, and refuses a
//! threshold in the wrong unit or a delay of 0.

use orbe_engine::netlist::{self};

fn part() -> String {
    r#"{
      "version": 1,
      "seed": 0,
      "analysis": { "op": {} },
      "ground": "gnd",
      "nets": ["gnd", "vcc", "a1", "y1"],
      "parts": [{
        "name": "u1",
        "kind": "ahct125",
        "pins": {
          "OE1": "gnd", "A1": "a1", "Y1": "y1", "OE2": "vcc", "A2": "gnd", "Y2": "gnd", "GND": "gnd",
          "Y3": "gnd", "A3": "gnd", "OE3": "vcc", "Y4": "gnd", "A4": "gnd", "OE4": "vcc", "VCC": "vcc"
        },
        "output": {
          "high_drop": { "value": 0.0, "unit": "V" },
          "high_resistance": { "value": 70.0, "unit": "ohm" },
          "low_drop": { "value": 0.0, "unit": "V" },
          "low_resistance": { "value": 45.0, "unit": "ohm" }
        },
        "input_threshold": {
          "low": { "value": 0.8, "unit": "V" },
          "high": { "value": 2.0, "unit": "V" }
        },
        "delay": { "value": 3800, "unit": "ps" },
        "enable_delay": { "value": 3600, "unit": "ps" },
        "disable_delay": { "value": 4600, "unit": "ps" },
        "ratings": {
          "pin_current": { "value": 0.025, "unit": "A" },
          "supply_current": { "value": 0.05, "unit": "A" },
          "rail_margin": { "value": 0.5, "unit": "V" },
          "supply_voltage": { "value": 7.0, "unit": "V" },
          "input_voltage": { "value": 7.0, "unit": "V" },
          "supply_min": { "value": 4.5, "unit": "V" },
          "supply_max": { "value": 5.5, "unit": "V" }
        }
      }]
    }"#
    .to_string()
}

#[test]
fn a_threshold_as_a_fraction_is_rejected() {
    let json = part().replace(
        r#""low": { "value": 0.8, "unit": "V" }"#,
        r#""low": { "value": 0.3, "unit": "1" }"#,
    );
    let text = format!("{:?}", netlist::parse(json.as_bytes()).unwrap_err());
    assert!(text.contains("input_threshold.low"), "{text}");
}

#[test]
fn a_delay_of_zero_is_rejected() {
    let json = part().replace(
        r#""delay": { "value": 3800, "unit": "ps" }"#,
        r#""delay": { "value": 0, "unit": "ps" }"#,
    );
    let text = format!("{:?}", netlist::parse(json.as_bytes()).unwrap_err());
    assert!(text.contains("delay"), "{text}");
}

/// `part()` with typical switch points `fall` on `low` and `rise` on `high`, `None` leaving one
/// out.
fn with_typical(fall: Option<f64>, rise: Option<f64>) -> String {
    let typical = |v: Option<f64>| {
        v.map(|v| format!(r#", "typical": {{ "value": {v}, "unit": "V" }}"#))
            .unwrap_or_default()
    };
    part()
        .replace(
            r#""low": { "value": 0.8, "unit": "V" }"#,
            &format!(r#""low": {{ "value": 0.8, "unit": "V"{} }}"#, typical(fall)),
        )
        .replace(
            r#""high": { "value": 2.0, "unit": "V" }"#,
            &format!(
                r#""high": {{ "value": 2.0, "unit": "V"{} }}"#,
                typical(rise)
            ),
        )
}

#[test]
fn a_typical_switch_point_alone_outside_the_band_or_crossed_is_rejected() {
    for (fall, rise, field) in [
        (Some(1.4), None, "input_threshold.low.typical"),
        (None, Some(1.4), "input_threshold.high.typical"),
        (Some(0.5), Some(1.4), "input_threshold.low.typical"),
        (Some(1.4), Some(2.5), "input_threshold.high.typical"),
        (Some(1.6), Some(1.4), "input_threshold.high.typical"),
    ] {
        let text = format!(
            "{:?}",
            netlist::parse(with_typical(fall, rise).as_bytes()).unwrap_err()
        );
        assert!(
            text.contains(field) && text.contains("Typical"),
            "{fall:?} {rise:?}: {text}"
        );
    }
}
