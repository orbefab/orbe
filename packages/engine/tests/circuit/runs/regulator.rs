//! The LM1117-3.3 rows of TI LM1117, SNOS412Q, solved on the example's part.
//! p5: VOUT 3.267 to 3.333 V at 10 mA and 5 V, line regulation 1 mV typical
//! from 4.75 V to 15 V at 0 mA, load regulation 1 mV typical from 0 to 800 mA
//! at 4.75 V. p6: dropout 1.10, 1.15 and 1.20 V at 100, 500 and 800 mA, by
//! note 4's 100 mV drop from the value at 4.8 V. Current limit 0.8 to 1.5 A
//! at a 5 V differential. Quiescent current 5 mA typical.

use orbe_engine::netlist;
use serde_json::{Value, json};

fn part() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/circuits/regulator-3v3/netlist.json");
    let doc: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    doc["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["kind"] == "linear_regulator")
        .unwrap()
        .clone()
}

fn solve(parts: Vec<Value>) -> (f64, f64, f64) {
    let doc = json!({
        "version": 1,
        "seed": 1,
        "analysis": { "op": {} },
        "ground": "gnd",
        "nets": ["gnd", "vin", "vout"],
        "parts": parts,
    });
    let netlist = netlist::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let results = orbe_engine::simulate(&netlist);
    let errors: Vec<_> = results
        .diagnostics()
        .iter()
        .filter(|d| d.severity() == orbe_engine::diagnostic::Severity::Error)
        .map(|d| d.code().to_string())
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let op = results.observations().op().unwrap();
    let read = |reference: &str| op.values[&reference.parse().unwrap()].get();
    (read("#net.vout"), read("#u1.iin"), read("#u1.iout"))
}

fn source(name: &str, net: &str, volts: f64) -> Value {
    json!({
        "name": name,
        "kind": "voltage_source",
        "pins": { "p": net, "n": "gnd" },
        "voltage": { "value": volts, "unit": "V" }
    })
}

fn load(amps: f64) -> Value {
    json!({
        "name": "i1",
        "kind": "current_source",
        "pins": { "p": "gnd", "n": "vout" },
        "current": { "value": amps, "unit": "A" }
    })
}

fn at(vin: f64, amps: f64) -> (f64, f64, f64) {
    solve(vec![source("v1", "vin", vin), load(amps), part()])
}

fn dropout(amps: f64) -> f64 {
    let (reference, _, _) = at(4.8, amps);
    let target = reference - 0.1;
    let mut lo = target;
    let mut hi = 4.8;
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        let (vout, _, _) = at(mid, amps);
        if vout < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let vin = 0.5 * (lo + hi);
    let (vout, _, _) = at(vin, amps);
    vin - vout
}

#[test]
fn the_lm1117_3v3_table_holds() {
    let (vout, _, _) = at(5.0, 0.01);
    assert!(
        (3.267..=3.333).contains(&vout),
        "VOUT {vout} outside 3.267 to 3.333"
    );
    assert!((vout - 3.300153).abs() < 1e-4, "VOUT {vout}");

    let (high, _, _) = at(15.0, 0.0);
    let (low, _, _) = at(4.75, 0.0);
    let line = high - low;
    assert!((line - 0.001).abs() <= 1e-4, "line {line}");

    let (idle, _, _) = at(4.75, 0.0);
    let (full, _, _) = at(4.75, 0.8);
    let load = idle - full;
    assert!((load - 0.001).abs() <= 1e-4, "load {load}");
    let (light, _, _) = at(4.75, 0.1);
    let mid = light - full;
    assert!((mid - 0.000875).abs() <= 1e-4, "load 100 to 800 mA {mid}");

    let points = [(0.1, 1.10), (0.5, 1.15), (0.8, 1.20)];
    for (amps, table) in points {
        let got = dropout(amps);
        assert!((got - table).abs() <= 0.010, "{amps} A dropout {got}");
    }

    let (_, _, iout) = solve(vec![
        source("v1", "vin", 5.0),
        source("v2", "vout", 0.0),
        part(),
    ]);
    let limited = iout.abs();
    assert!((0.8..1.5).contains(&limited), "current limit {limited}");
    assert!((limited - 1.2).abs() < 0.02, "current limit {limited}");

    let (_, iin, iout) = at(5.0, 0.0);
    let ground = iin + iout;
    assert!((ground - 0.005).abs() <= 1e-6, "ground current {ground}");
}

/// An LP2985's own limits: `out` at most 0.3 V over `in`, for 1 ms or longer. A supply on `out`
/// is past it when nothing feeds `in`. The pull-ups of a module that is off put `out` there too,
/// and they are no supply.
#[test]
fn a_supply_on_the_output_past_the_input_warns_and_a_pull_up_does_not() {
    let ms = 1_000_000_000u64;
    let warned = |ohm: f64, steps: &[(u64, f64)]| {
        let mut regulator = part();
        regulator["reverse_diode"] = json!({
            "saturation_current": { "value": 1e-13, "unit": "A" },
            "emission_coefficient": { "value": 1.0, "unit": "1" },
            "series_resistance": { "value": 1.8, "unit": "ohm" }
        });
        regulator["ratings"]["reverse_voltage"] = json!({ "value": 0.3, "unit": "V" });
        let mut supply = source("v2", "vsup", 0.0);
        let events: Vec<Value> = (steps.iter())
            .map(|&(t_ps, volts)| json!({ "t_ps": t_ps, "level": { "value": volts, "unit": "V" } }))
            .collect();
        supply["voltage"] = json!({
            "kind": "steps", "initial": { "value": 0.0, "unit": "V" }, "events": events
        });
        let resistor = |name: &str, [a, b]: [&str; 2], ohm: f64| {
            json!({
                "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
                "resistance": { "value": ohm, "unit": "ohm" }, "ratings": { "power": null }
            })
        };
        let doc = json!({
            "version": 1,
            "seed": 1,
            "analysis": { "transient": { "stop_ps": 10 * ms, "max_step_ps": ms / 10, "grid_ps": ms / 10 } },
            "ground": "gnd",
            "nets": ["gnd", "vin", "vout", "vsup"],
            "parts": [
                supply, regulator, resistor("r1", ["vsup", "vout"], ohm), resistor("r2", ["vin", "gnd"], 1e3)
            ],
        });
        let netlist = netlist::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
        let results = orbe_engine::simulate(&netlist);
        (results.diagnostics().iter())
            .filter(|d| d.code() == "rating.voltage")
            .map(|d| {
                serde_json::to_value(d).unwrap()["message"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect::<Vec<_>>()
    };
    let on = [(ms, 5.0)];
    for ohm in [0.1, 100.0] {
        let found = warned(ohm, &on);
        assert_eq!(found.len(), 1, "{ohm} ohm: {found:?}");
        assert!(found[0].starts_with("#u1.pin.out reaches "), "{found:?}");
    }
    assert_eq!(warned(4_700.0, &on), [""; 0]);
    assert_eq!(warned(0.1, &[(ms, 5.0), (ms + ms / 2, 0.0)]), [""; 0]);
}

/// A regulator whose input falls at 1 ms, with 100 uF on its output and a 3.3 V backup behind a
/// contact or a transistor. While that is open the capacitor alone holds the output over the input,
/// which harms nothing. The open contact then sits a few mV under the backup for over 1 ms, as a
/// closed one does. Once it closes the backup feeds the output, and that warns.
#[test]
fn a_backup_warns_from_when_its_contact_closes() {
    let ms = 1_000_000_000u64;
    let at = |ms_from: u64, volts: f64| json!({ "t_ps": ms_from * ms, "level": { "value": volts, "unit": "V" } });
    let stepped = |name: &str, net: &str, initial: f64, events: Vec<Value>| {
        let mut source = source(name, net, 0.0);
        source["voltage"] = json!({
            "kind": "steps", "initial": { "value": initial, "unit": "V" }, "events": events
        });
        source
    };
    let resistor = |name: &str, a: &str, b: &str, ohm: f64| {
        json!({
            "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
            "resistance": { "value": ohm, "unit": "ohm" }, "ratings": { "power": null }
        })
    };
    let fixture = |path: &str, kind: &str, pins: Value| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/circuit/fixtures")
            .join(path)
            .join("netlist.json");
        let doc: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let mut parts = doc["parts"].as_array().unwrap().iter();
        let mut part = parts.find(|part| part["kind"] == kind).unwrap().clone();
        part["name"] = json!("x1");
        part["pins"] = pins;
        part
    };
    let changeover = |a: &str, com: &str| {
        json!({
            "name": "x1", "kind": "changeover_switch", "pins": { "a": a, "com": com, "b": "nc" },
            "on_resistance": { "value": 0.03, "unit": "ohm" },
            "off_resistance": { "value": 1e8, "unit": "ohm" },
            "open_time": { "value": ms, "unit": "ps" }, "bounce": null
        })
    };
    // Each with the level of `ctl` that opens it and the level that closes it.
    let kinds = [
        (
            fixture(
                "p-relay-npn-bare",
                "relay",
                json!({ "coil_a": "ctl", "coil_b": "gnd", "com": "vbak", "no": "vout", "nc": "nc" }),
            ),
            [0.0, 5.0],
        ),
        (
            fixture(
                "p-relay-npn-bare",
                "relay",
                json!({ "coil_a": "ctl", "coil_b": "gnd", "com": "vout", "no": "nc", "nc": "vbak" }),
            ),
            [5.0, 0.0],
        ),
        (
            fixture(
                "pmos-off",
                "pmos",
                json!({ "drain": "vout", "gate": "ctl", "source": "vbak" }),
            ),
            [3.3, 0.0],
        ),
        (
            fixture(
                "pnp-reverse",
                "pnp",
                json!({ "collector": "vout", "base": "base", "emitter": "vbak" }),
            ),
            [3.3, 0.0],
        ),
        (
            fixture(
                "regulator-rdo-1",
                "switch",
                json!({ "a": "vout", "b": "vbak" }),
            ),
            [0.0, 0.0],
        ),
        (changeover("vbak", "vout"), [0.0, 0.0]),
        (changeover("vout", "vbak"), [0.0, 0.0]),
    ];
    for (part_between, [open, closed]) in kinds {
        for closes in [false, true] {
            let mut between = part_between.clone();
            let mut control = Vec::new();
            if closes {
                control.push(at(20, closed));
            }
            if between["kind"] == "switch" {
                let events = json!([{ "t_ps": 20 * ms, "state": "closed" }]);
                between["events"] = if closes { events } else { json!([]) };
                control.clear();
            }
            if between["kind"] == "changeover_switch" {
                let leg = |leg: f64| json!({ "value": leg, "unit": "1" });
                let events = json!([{ "t_ps": 20 * ms, "level": leg(1.0) }]);
                between["position"] = json!({
                    "kind": "steps", "initial": leg(3.0), "events": if closes { events } else { json!([]) }
                });
                control.clear();
            }
            let mut regulator = part();
            regulator["reverse_diode"] = json!({
                "saturation_current": { "value": 1e-13, "unit": "A" },
                "emission_coefficient": { "value": 1.0, "unit": "1" },
                "series_resistance": { "value": 100.0, "unit": "ohm" }
            });
            regulator["ratings"]["reverse_voltage"] = json!({ "value": 0.3, "unit": "V" });
            let doc = json!({
                "version": 1,
                "seed": 1,
                "analysis": { "transient": { "stop_ps": 45 * ms, "max_step_ps": ms, "grid_ps": ms } },
                "ground": "gnd",
                "nets": ["gnd", "vin", "vout", "vbak", "ctl", "base", "nc"],
                "parts": [
                    stepped("v1", "vin", 5.0, vec![at(1, 2.7)]),
                    source("v2", "vbak", 3.3),
                    stepped("v3", "ctl", open, control),
                    regulator,
                    between.clone(),
                    { "name": "c1", "kind": "capacitor", "pins": { "a": "vout", "b": "gnd" },
                      "capacitance": { "value": 1e-4, "unit": "F" }, "initial": null },
                    resistor("r1", "vout", "gnd", 1e4),
                    resistor("r2", "ctl", "base", 1e3),
                    resistor("r3", "nc", "gnd", 13.0)
                ],
            });
            let netlist = netlist::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
            let results = orbe_engine::simulate(&netlist);
            let found: Vec<Value> = (results.diagnostics().iter())
                .map(|d| serde_json::to_value(d).unwrap())
                .filter(|d| d["severity"] == "error" || d["refs"][0] == "#u1.pin.out")
                .collect();
            let what = format!("{} closes: {closes}: {found:?}", between["kind"]);
            assert_eq!(found.len(), usize::from(closes), "{what}");
            for warning in found {
                assert_eq!(warning["code"], "rating.voltage", "{what}");
                let first = warning["t_ps"].as_u64().unwrap();
                assert!((20 * ms..40 * ms).contains(&first), "{what}");
            }
        }
    }
}
