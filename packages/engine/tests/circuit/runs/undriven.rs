//! `net.undriven` on `packages/engine/tests/circuits/atmega-button`, whose PD2 `button.S` turns
//! into an input with its pull-up. With that `SBI` made a `CBI` nothing drives PD2.

use std::fs;

use crate::runs::common::repo;
use orbe_engine::diagnostic::{Diagnostic, Group};
use orbe_engine::timestamp::Timestamp;
use serde_json::{Value, json};

/// `button.hex` with `SBI PORTD,2` made `CBI PORTD,2`, its checksum 2 up.
const NO_PULL_UP: &str =
    ":1000000052985A98259A09B1009502FB15B115F935\n:0400100015B9F9CF56\n:00000001FF\n";

const MS: u64 = 1_000_000_000;

fn val(value: f64, unit: &str) -> Value {
    json!({ "value": value, "unit": unit })
}

/// The fixture cut to 5 ms, running `firmware`, with `nets` and `parts` added and its button
/// gone.
fn netlist(firmware: &str, nets: &[&str], parts: &[Value]) -> Value {
    let path = repo("packages/engine/tests/circuits/atmega-button/netlist.json");
    let mut netlist: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    netlist["analysis"]["transient"] = json!({
        "stop_ps": 5 * MS, "max_step_ps": MS / 10, "grid_ps": MS / 10
    });
    (netlist["nets"].as_array_mut().unwrap()).extend(nets.iter().map(|&net| net.into()));
    let all = netlist["parts"].as_array_mut().unwrap();
    all.retain(|part| part["name"] != "sw1");
    for part in all.iter_mut().filter(|part| part["name"] == "u1") {
        part["firmware"] = firmware.into();
    }
    all.extend_from_slice(parts);
    netlist
}

fn resistor(name: &str, a: &str, b: &str, ohm: f64) -> Value {
    json!({
        "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
        "resistance": val(ohm, "ohm"), "ratings": { "power": null }
    })
}

/// An N-channel MOSFET whose gate is on PD2, with `ohm` from its drain to 5 V.
fn switched(ohm: f64) -> Vec<Value> {
    vec![
        json!({
            "name": "q1", "kind": "nmos",
            "pins": { "drain": "d", "gate": "pd2", "source": "gnd" },
            "transconductance_parameter": val(12.5, "A/V^2"),
            "threshold_voltage": val(1.8, "V"),
            "channel_length_modulation": val(0.01, "1/V"),
            "gate_source_capacitance": val(1.56e-9, "F"),
            "gate_drain_capacitance": val(1.4e-10, "F"),
            "drain_source_capacitance": val(2.6e-10, "F"),
            "ratings": { "current": null, "power": null }
        }),
        resistor("load", "vcc", "d", ohm),
    ]
}

fn undriven(netlist: &Value) -> Vec<Diagnostic> {
    let run = orbe_engine::run(
        netlist.to_string().as_bytes(),
        Timestamp::from_unix_seconds(0),
    );
    let found = run.results.diagnostics();
    assert!(
        found.iter().all(|d| !d.code().starts_with("netlist.")),
        "{found:?}"
    );
    (found.iter().filter(|d| d.code() == "net.undriven"))
        .cloned()
        .collect()
}

fn only(found: Vec<Diagnostic>) -> (Diagnostic, Value) {
    assert_eq!(found.len(), 1, "{found:?}");
    let json = serde_json::to_value(&found[0]).unwrap();
    (found.into_iter().next().unwrap(), json)
}

#[test]
fn a_gate_nothing_drives_is_a_problem_when_its_transistor_carries_a_load() {
    let (found, json) = only(undriven(&netlist(NO_PULL_UP, &["d"], &switched(10.0))));
    assert_eq!(found.rule(), Some("gate"));
    assert_eq!(found.group(), Group::BuildProblem);
    assert_eq!(json["refs"], json!(["#q1.pin.gate", "#net.pd2"]));
    assert_eq!(json["t_ps"], 0);
    assert_eq!(json["data"]["over_ps"], 5 * MS);
    assert!(json["data"]["amps"].as_f64().unwrap() > 0.04, "{json}");
    let message = json["message"].as_str().unwrap();
    assert!(
        message.starts_with(
            "nothing drives the gate #q1.pin.gate on #net.pd2 for 5000000000 ps from 0 ps, and the "
        ),
        "{message}"
    );
    assert!(message.contains("is not a real level"), "{message}");
}

#[test]
fn a_gate_that_switches_little_or_that_a_capacitor_holds_is_for_the_bench() {
    let (found, _) = only(undriven(&netlist(NO_PULL_UP, &["d"], &switched(1000.0))));
    assert_eq!(found.rule(), Some("gate_light_load"));
    assert_eq!(found.group(), Group::Margin);

    let mut parts = switched(10.0);
    parts.push(json!({
        "name": "hold", "kind": "capacitor", "pins": { "a": "pd2", "b": "gnd" },
        "capacitance": val(1e-6, "F"), "initial": val(4.0, "V")
    }));
    let (found, _) = only(undriven(&netlist(NO_PULL_UP, &["d"], &parts)));
    assert_eq!(found.rule(), Some("gate_light_load"));
}

#[test]
fn a_gate_something_holds_is_quiet() {
    // Past the 1 ms after which a gate that nothing holds warns.
    let quiet = |firmware: &str, nets: &[&str], parts: &[Value]| {
        let mut netlist = netlist(firmware, nets, parts);
        netlist["analysis"]["transient"]["stop_ps"] = (2 * MS).into();
        assert_eq!(undriven(&netlist), []);
    };
    // Its pin's own pull-up.
    let pull_up = include_str!("../../firmware/button.hex");
    quiet(pull_up, &["d"], &switched(10.0));
    // A resistor to a rail.
    let mut parts = switched(10.0);
    parts.push(resistor("hold", "pd2", "gnd", 100e3));
    quiet(NO_PULL_UP, &["d"], &parts);
    // A resistor to its own source, on a supply that shares no ground with the chip.
    let mut parts = switched(10.0);
    parts[0]["pins"]["source"] = "neg".into();
    parts[1] = resistor("load", "pos", "d", 10.0);
    parts.push(json!({
        "name": "pack", "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" },
        "voltage": val(6.0, "V"), "ratings": { "current": null }
    }));
    parts.push(resistor("hold", "pd2", "neg", 100e3));
    quiet(NO_PULL_UP, &["d", "pos", "neg"], &parts);
    // Through a resistor from a pin the chip drives.
    let mut parts = switched(10.0);
    parts.push(resistor("series", "pd2", "pb5", 220.0));
    quiet(NO_PULL_UP, &["d"], &parts);
}

/// A relay's contact holds what it joins, as a switch's does: `no` while the coil is energized
/// and `nc` while it is not.
#[test]
fn a_gate_behind_an_open_relay_contact_is_undriven() {
    let relayed = |coil: &str, contact: &str| {
        let other = if contact == "no" { "nc" } else { "no" };
        let mut parts = switched(10.0);
        parts.push(json!({
            "name": "k1", "kind": "relay",
            "pins": { "coil_a": coil, "coil_b": "gnd", "com": "pd2", contact: "held", other: "free" },
            "inductance": val(0.005, "H"), "coil_resistance": val(70.0, "ohm"),
            "pull_in_current": val(0.05, "A"), "drop_out_current": val(0.007, "A"),
            "on_resistance": val(0.1, "ohm"), "off_resistance": val(1e8, "ohm")
        }));
        parts.push(resistor("hold", "held", "gnd", 10e3));
        undriven(&netlist(NO_PULL_UP, &["d", "held", "free"], &parts))
    };
    for (coil, contact, holds) in [
        ("gnd", "no", false),
        ("gnd", "nc", true),
        ("vcc", "no", true),
        ("vcc", "nc", false),
    ] {
        let found = relayed(coil, contact);
        assert_eq!(found.is_empty(), holds, "{coil} {contact}: {found:?}");
    }
}

#[test]
fn a_gate_with_no_load_to_switch_is_quiet() {
    let mut parts = switched(10.0);
    parts[1] = resistor("load", "gnd", "d", 10.0);
    assert_eq!(undriven(&netlist(NO_PULL_UP, &["d"], &parts)), []);
}

#[test]
fn an_analog_pin_measured_with_nothing_on_it_is_for_the_bench() {
    let firmware = include_str!("../../firmware/adc_late.hex");
    let (found, json) = only(undriven(&netlist(firmware, &[], &[])));
    assert_eq!(found.rule(), Some("analog_read"));
    assert_eq!(found.group(), Group::Margin);
    assert_eq!(json["refs"], json!(["#u1.pin.PC0", "#net.pc0"]));
    // The wait is 48,000 cycles at 16 MHz, and nothing drove the pin from the start.
    let at = found.at().unwrap().as_ps();
    assert!((3 * MS..4 * MS).contains(&at), "at {at} ps");
    assert_eq!(json["data"]["over_ps"], at);

    let held = [resistor("hold", "pc0", "gnd", 1e6)];
    assert_eq!(undriven(&netlist(firmware, &[], &held)), []);
}

/// `adc.S` measures PC0 as it starts, so nothing has driven it for under 1 ms.
#[test]
fn an_analog_pin_measured_just_after_it_was_let_go_is_quiet() {
    let firmware = include_str!("../../firmware/adc.hex");
    assert_eq!(undriven(&netlist(firmware, &[], &[])), []);
}

/// `adc_late.hex` with `REFS` 00, which measures against `AREF`. A capacitor does not drive it.
#[test]
fn an_aref_measured_against_with_nothing_on_it_is_a_build_problem() {
    let avcc = include_str!("../../firmware/adc_late.hex");
    let external = avcc.replace("00E400937C0007EC9C", "00E000937C0007ECA0");
    let held = [resistor("hold", "pc0", "gnd", 1e6)];
    let with = |firmware: &str, more: Option<Value>| {
        let parts: Vec<Value> = held.iter().cloned().chain(more).collect();
        let mut netlist = netlist(firmware, &["ref"], &parts);
        let mcu = (netlist["parts"].as_array_mut().unwrap().iter_mut())
            .find(|part| part["name"] == "u1")
            .unwrap();
        mcu["pins"]["AREF"] = "ref".into();
        undriven(&netlist)
    };
    let cap = json!({
        "name": "chold", "kind": "capacitor", "pins": { "a": "ref", "b": "gnd" },
        "capacitance": val(1e-7, "F"), "initial": val(0.0, "V")
    });
    assert_eq!(with(avcc, None), []);
    for more in [None, Some(cap)] {
        let (found, json) = only(with(&external, more));
        assert_eq!(found.rule(), Some("analog_reference"));
        assert_eq!(found.group(), Group::BuildProblem);
        assert_eq!(json["refs"], json!(["#u1.pin.AREF", "#net.ref"]));
    }
    assert_eq!(
        with(&external, Some(resistor("top", "vcc", "ref", 1e3))),
        []
    );
}
