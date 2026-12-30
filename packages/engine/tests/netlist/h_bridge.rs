//! What an `h_bridge` reads from a netlist and what it refuses.

use orbe_engine::netlist;
use serde_json::{Value, json};

fn val(value: f64, unit: &str) -> Value {
    json!({ "value": value, "unit": unit })
}

/// A bridge with every field, on nets of its own.
fn bridge() -> Value {
    let ps = |n: u64| json!({ "value": n, "unit": "ps" });
    let delays = json!({ "source_on": ps(4), "source_off": ps(3), "sink_on": ps(2),
                         "sink_off": ps(1) });
    let supply = json!({
        "min": val(4.5, "V"), "release": val(2.5, "V"), "max": val(7.0, "V"),
        "off_current": val(0.001, "A"), "low_current": val(0.002, "A"),
        "high_current": val(0.003, "A"),
    });
    json!({
        "name": "u1", "kind": "h_bridge", "control": "half_bridges",
        "pins": { "vs": "vs", "vcc": "vcc", "gnd": "gnd", "enable": "en", "in1": "in1",
                  "in2": "in2", "standby": "en", "out1": "o1", "out2": "o2", "sense": "gnd" },
        "source": { "drop": val(0.7, "V"), "resistance": val(0.65, "ohm") },
        "sink": { "drop": val(0.7, "V"), "resistance": val(0.5, "ohm") },
        "clamps": { "drop": val(0.8, "V"), "resistance": val(0.2, "ohm") },
        "input_threshold": { "low": { "value": 1.5, "unit": "V", "typical": val(1.8, "V") },
                             "high": { "value": 2.3, "unit": "V", "typical": val(2.0, "V") } },
        "input_resistance": val(1e5, "ohm"),
        "input_delays": delays, "enable_delays": delays,
        "vs": supply, "vcc": supply,
        "ratings": {
            "output_current": val(2.0, "A"), "power": val(20.0, "W"),
            "vs_voltage": val(50.0, "V"), "vcc_voltage": val(7.0, "V"),
            "input_voltage": val(7.0, "V"), "input_below_gnd": val(0.3, "V"),
            "output_margin": val(1.0, "V"), "sense_voltage": val(2.3, "V"),
            "sense_below_gnd": val(1.0, "V"),
        },
    })
}

/// `code field rule` of each finding of a netlist with `bridge` alone in it.
fn findings(bridge: &Value) -> Vec<String> {
    let json = json!({
        "version": 1, "seed": 0, "analysis": { "op": {} }, "ground": "gnd",
        "nets": ["gnd", "vs", "vcc", "en", "in1", "in2", "o1", "o2"], "parts": [bridge],
    });
    let Err(found) = netlist::parse(json.to_string().as_bytes()) else {
        return Vec::new();
    };
    (found.iter())
        .map(|found| {
            let found = serde_json::to_value(found).unwrap();
            let text = |key: &str| found["data"][key].as_str().unwrap_or("").to_string();
            let code = found["code"].as_str().unwrap();
            format!("{code} {} {}", text("field"), text("rule"))
        })
        .collect()
}

/// Every `{value, unit}` under `node`, by its path from the part, as `vs.min`.
fn fields(node: &Value, path: &str, out: &mut Vec<String>) {
    let Some(map) = node.as_object() else { return };
    if map.contains_key("unit") {
        out.push(path.to_string());
    }
    for (key, child) in map {
        let dot = if path.is_empty() { "" } else { "." };
        fields(child, &format!("{path}{dot}{key}"), out);
    }
}

fn set(bridge: &Value, path: &str, value: Value) -> Value {
    let mut bridge = bridge.clone();
    *bridge
        .pointer_mut(&format!("/{}", path.replace('.', "/")))
        .unwrap() = value;
    bridge
}

#[test]
fn every_field_has_a_unit_and_a_finding_that_names_it() {
    let bridge = bridge();
    assert_eq!(findings(&bridge), Vec::<String>::new());
    let mut paths = Vec::new();
    fields(&bridge, "", &mut paths);
    assert_eq!(paths.len(), 40, "{paths:?}");
    for path in paths {
        let mut value = bridge
            .pointer(&format!("/{}", path.replace('.', "/")))
            .unwrap()
            .clone();
        value["unit"] = "furlong".into();
        let found = findings(&set(&bridge, &path, value));
        assert!(
            found.contains(&format!("netlist.unit {path} ")),
            "{path}: {found:?}"
        );
    }
}

#[test]
fn a_value_no_driver_has_is_refused_by_name() {
    let bridge = bridge();
    for (path, value, want) in [
        ("source.drop", val(0.0, "V"), "source.drop positive"),
        (
            "sink.resistance",
            val(0.0, "ohm"),
            "sink.resistance positive",
        ),
        ("clamps.drop", val(-0.7, "V"), "clamps.drop positive"),
        (
            "input_resistance",
            val(0.0, "ohm"),
            "input_resistance positive",
        ),
        (
            "input_threshold.low.value",
            json!(2.4),
            "input_threshold.low above_high",
        ),
        ("vs.release", val(4.6, "V"), "vs.release above_high"),
        (
            "vcc.low_current",
            val(-0.001, "A"),
            "vcc.low_current non_negative",
        ),
        ("ratings.power", val(0.0, "W"), "ratings.power positive"),
    ] {
        let found = findings(&set(&bridge, path, value));
        assert_eq!(found, [format!("netlist.value {want}")], "{path}");
    }
}

/// `open_input` is `low`, `high` or left out, and nothing else.
#[test]
fn an_open_input_reads_low_or_high() {
    let mut bridge = bridge();
    for (open, refused) in [("low", false), ("high", false), ("floating", true)] {
        bridge["open_input"] = open.into();
        assert_eq!(!findings(&bridge).is_empty(), refused, "{open}");
    }
}

/// A MOSFET stage has no drop, a bridge may have no diodes, no ceiling and no ratings, and its
/// inputs may switch at a share of `vcc`.
#[test]
fn what_a_driver_may_lack_can_be_left_out() {
    let mut bridge = bridge();
    let map = bridge.as_object_mut().unwrap();
    map.remove("clamps");
    map.remove("ratings");
    for (field, key) in [
        ("source", "drop"),
        ("sink", "drop"),
        ("vs", "max"),
        ("vcc", "max"),
    ] {
        map[field].as_object_mut().unwrap().remove(key);
    }
    map["input_threshold"] = json!({ "low": val(0.3, "1"), "high": val(0.7, "1") });
    assert_eq!(findings(&bridge), Vec::<String>::new());
    let above = set(&bridge, "input_threshold.high", val(1.2, "1"));
    assert_eq!(findings(&above).len(), 1);
}
