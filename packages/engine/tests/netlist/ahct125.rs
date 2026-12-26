//! An `ahct125` keeps its stage, its volt thresholds, its delays and its ratings, and refuses a
//! threshold in the wrong unit or a delay of 0.

use orbe_engine::netlist::{self, Chip, Model};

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
fn an_ahct125_keeps_its_drive_its_delays_and_its_ratings() {
    let netlist = netlist::parse(part().as_bytes()).unwrap();
    let (_, parsed) = netlist.parts().next().unwrap();
    let Model::Chip(Chip::Ahct125(dev)) = &parsed.model else {
        panic!("{:?}", parsed.model);
    };
    assert_eq!(
        parsed.model.pin_names(),
        [
            "OE1", "A1", "Y1", "OE2", "A2", "Y2", "GND", "Y3", "A3", "OE3", "Y4", "A4", "OE4",
            "VCC"
        ]
    );
    assert_eq!(dev.output.high_resistance.si.get(), 70.0);
    assert_eq!(dev.output.low_resistance.si.get(), 45.0);
    assert_eq!(dev.input_threshold.low.si.get(), 0.8);
    assert_eq!(dev.input_threshold.high.si.get(), 2.0);
    assert_eq!(dev.delay.value, 3_800);
    assert_eq!(dev.enable_delay.value, 3_600);
    assert_eq!(dev.disable_delay.value, 4_600);
    let ratings = &dev.ratings;
    assert_eq!(ratings.pin_current.as_ref().unwrap().si.get(), 0.025);
    assert_eq!(ratings.supply_current.as_ref().unwrap().si.get(), 0.05);
    assert_eq!(ratings.rail_margin.as_ref().unwrap().si.get(), 0.5);
    assert_eq!(ratings.supply_voltage.as_ref().unwrap().si.get(), 7.0);
    assert_eq!(ratings.input_voltage.as_ref().unwrap().si.get(), 7.0);
    assert_eq!(ratings.supply_min.as_ref().unwrap().si.get(), 4.5);
    assert_eq!(ratings.supply_max.as_ref().unwrap().si.get(), 5.5);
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
fn a_typical_switch_point_pair_switches_there_and_keeps_the_guaranteed_band() {
    let netlist = netlist::parse(with_typical(Some(1.3), Some(1.5)).as_bytes()).unwrap();
    let (_, parsed) = netlist.parts().next().unwrap();
    let Model::Chip(Chip::Ahct125(dev)) = &parsed.model else {
        panic!("{:?}", parsed.model);
    };
    let threshold = &dev.input_threshold;
    assert_eq!(threshold.fall(), 1.3);
    assert_eq!(threshold.rise(), 1.5);
    assert_eq!(threshold.low.si.get(), 0.8);
    assert_eq!(threshold.high.si.get(), 2.0);

    let netlist = netlist::parse(part().as_bytes()).unwrap();
    let (_, parsed) = netlist.parts().next().unwrap();
    let Model::Chip(Chip::Ahct125(dev)) = &parsed.model else {
        panic!("{:?}", parsed.model);
    };
    assert!(dev.input_threshold.typical.is_none());
    assert_eq!(dev.input_threshold.fall(), 0.8);
    assert_eq!(dev.input_threshold.rise(), 2.0);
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
