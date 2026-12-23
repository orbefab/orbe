//! Two boards on two supplies that share no ground. Only leakage holds the second one's ground, so
//! rounding of the currents inside it moves all of it by microvolts from one solve to the next.

use std::fs;

use crate::runs::common::repo;
use orbe_engine::diagnostic::Severity;
use orbe_engine::timestamp::Timestamp;
use serde_json::{Value, json};

const MS: u64 = 1_000_000_000;

fn val(value: f64, unit: &str) -> Value {
    json!({ "value": value, "unit": unit })
}

/// The net `net` of the board whose nets start with `board`. The second board's `PD2` and `PD3`
/// are on the first one's `PD3` and `PD2`, as two signal wires run between them.
fn on(board: &str, net: &str) -> String {
    match (board, net) {
        ("two_", "pd2") => "pd3".to_string(),
        ("two_", "pd3") => "pd2".to_string(),
        _ => format!("{board}{net}"),
    }
}

/// `chip` starting from power-on, its 5 V through a diode as from a USB port, and `ohm` across
/// its rail.
fn board(name: &str, chip: &Value, ohm: f64) -> Vec<Value> {
    let mut chip = chip.clone();
    chip["name"] = format!("{name}u1").into();
    chip["start"] = "power_on".into();
    for net in chip["pins"].as_object_mut().unwrap().values_mut() {
        *net = on(name, net.as_str().unwrap()).into();
    }
    let [usb, vcc, gnd] = ["usb", "vcc", "gnd"].map(|net| on(name, net));
    vec![
        chip,
        json!({
            "name": format!("{name}v1"), "kind": "voltage_source", "pins": { "p": usb, "n": gnd },
            "voltage": val(5.0, "V")
        }),
        json!({
            "name": format!("{name}diode"), "kind": "diode",
            "pins": { "anode": usb, "cathode": vcc },
            "saturation_current": val(2.1308e-6, "A"),
            "emission_coefficient": val(0.97642, "1"),
            "series_resistance": val(0.091562, "ohm"),
            "ratings": { "current": null, "power": null }
        }),
        json!({
            "name": format!("{name}load"), "kind": "resistor", "pins": { "a": vcc, "b": gnd },
            "resistance": val(ohm, "ohm"), "ratings": { "power": null }
        }),
    ]
}

#[test]
fn two_boards_with_no_ground_between_them_run() {
    let path = repo("packages/engine/tests/circuits/atmega-button/netlist.json");
    let mut netlist: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    netlist["analysis"]["transient"] = json!({
        "stop_ps": MS, "max_step_ps": MS / 10, "grid_ps": MS / 10
    });
    let mut parts = netlist["parts"].as_array().unwrap().iter();
    let chip = parts.find(|part| part["name"] == "u1").unwrap().clone();
    for ohm in [12.0, 25.0, 47.0] {
        let parts = [board("", &chip, ohm), board("two_", &chip, ohm)].concat();
        let mut nets: Vec<&str> = (parts.iter())
            .flat_map(|part| part["pins"].as_object().unwrap().values())
            .map(|net| net.as_str().unwrap())
            .collect();
        nets.sort_unstable();
        nets.dedup();
        netlist["nets"] = nets.into();
        netlist["parts"] = parts.into();
        let run = orbe_engine::run(
            netlist.to_string().as_bytes(),
            Timestamp::from_unix_seconds(0),
        );
        let found = run.results.diagnostics();
        assert!(
            found.iter().all(|d| d.severity() == Severity::Warning),
            "{found:?}"
        );
        let trace = run.results.trace().unwrap();
        let last = |net: &str| {
            let net = format!("#net.{net}").parse().unwrap();
            let k = trace.columns().iter().position(|c| *c == net).unwrap();
            *trace.column(k).last().unwrap()
        };
        let [one, two] =
            ["", "two_"].map(|board| last(&on(board, "vcc")) - last(&on(board, "gnd")));
        assert!(
            (one - two).abs() < 1e-3,
            "{one} V and {two} V with {ohm} ohm"
        );
        assert!((4.0..5.0).contains(&two), "{two} V with {ohm} ohm");
    }
}
