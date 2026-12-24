//! Which I2C buses the build arms to run as records, as `crate::mcu::i2c_records` says, for an
//! ATmega328P's TWI on `PC5` and `PC4`, a `cst816` on them and their pull-ups to the 5 V rail.

use orbe_model::Time;

use super::active::{capacitor, resistor};
use super::avr::{FUSES, MHZ_16, TOGGLE, atmega, board};
use super::fixtures::open;
use crate::active::route::NetLines;
use crate::coverage::{Covering, of};
use crate::mcu::i2c_records::{armed_lines, qualify};
use crate::name::Ref;
use crate::netlist::Netlist;
use crate::newton::Circuit;
use crate::session::BUDGET;

/// Sets `TWEN` and starts no transfer.
const TWI_ON: &str = include_str!("../../../tests/firmware/twi_on.hex");
/// Toggles `PC4` as a plain output with the TWI off.
const A4_TOGGLE: &str = include_str!("../../../tests/firmware/a4_toggle.hex");

const CST816: &str = r#"{ "name": "u2", "kind": "cst816",
    "pins": { "VCC": "vcc", "GND": "gnd", "SCL": "pc5", "SDA": "pc4", "INT": "pd2", "RST": "vcc" },
    "low_drop": { "value": 0.0, "unit": "V" }, "low_resistance": { "value": 133.3, "unit": "ohm" },
    "input_threshold": { "low": { "value": 0.3, "unit": "1" }, "high": { "value": 0.7, "unit": "1" } } }"#;

/// The bus with `ohms` pull-ups to `rail` and `parts` beside them, the chip on `vdd` running
/// `hex`, with a 0.5 V rail margin on each pin as the ATmega328P's sheet gives it.
fn bus_on(rail: &str, vdd: &str, ohms: f64, parts: &[String], hex: &str) -> Netlist {
    let mut all = vec![
        CST816.to_string(),
        resistor("rscl", rail, "pc5", ohms),
        resistor("rsda", rail, "pc4", ohms),
    ];
    all.extend_from_slice(parts);
    let mut mcu: serde_json::Value =
        serde_json::from_str(&atmega(vdd, hex, MHZ_16, FUSES)).unwrap();
    let sustained = serde_json::json!({ "sustained": { "average": "rms", "tau": { "value": 0.0102, "unit": "s" } } });
    mcu["ratings"] = serde_json::json!({
        "pin_current": { "value": 0.04, "unit": "A", "basis": sustained },
        "rail_margin": { "value": 0.5, "unit": "V" },
        "reset_voltage": { "value": 13, "unit": "V" },
        "supply_current": { "value": 0.2, "unit": "A", "basis": sustained },
        "supply_min": { "value": 1.8, "unit": "V" },
        "supply_voltage": { "value": 6, "unit": "V" },
    });
    let nets: Vec<&str> = ["v33", "vp"]
        .into_iter()
        .filter(|net| [rail, vdd].contains(net))
        .collect();
    board(3_000_000_000, &nets, &all, mcu.to_string())
}

fn bus(ohms: f64, parts: &[String]) -> Netlist {
    bus_on("vcc", "vcc", ohms, parts, TOGGLE)
}

fn source(name: &str, net: &str, volts: f64) -> String {
    format!(
        r#"{{ "name": "{name}", "kind": "voltage_source", "pins": {{ "p": "{net}", "n": "gnd" }},
              "voltage": {{ "value": {volts:?}, "unit": "V" }} }}"#
    )
}

/// Whether the bus qualifies to run as records.
fn armed(netlist: &Netlist) -> bool {
    let circuit = Circuit::new(netlist.clone()).unwrap();
    let k = (circuit.actives.iter())
        .position(|chip| matches!(chip.core, crate::active::Core::Mcu(_)))
        .unwrap();
    let [scl, sda] = orbe_microchip::Bridge::twi_outputs();
    let lines: Vec<_> = circuit.actives.iter().flat_map(armed_lines).collect();
    let held = qualify(
        netlist,
        &NetLines::new(netlist),
        &circuit.actives,
        k,
        [scl, sda],
    );
    assert_eq!(lines.len(), usize::from(held));
    held
}

#[test]
fn pull_ups_of_any_strength_arm_the_bus() {
    // The edge check judges each line from the edges the records carry, at the clock each
    // transfer runs, so a weak pull-up arms too and warns or marks near as on its edges.
    for ohms in [2200.0, 6800.0, 22_000.0] {
        assert!(armed(&bus(ohms, &[])), "{ohms}");
    }
}

#[test]
fn a_low_that_does_not_read_low_keeps_the_bus_on_its_edges() {
    // 100 ohm against the cst816's 133 ohm low: 2.9 V.
    assert!(!armed(&bus(100.0, &[])));
}

#[test]
fn a_part_that_is_no_target_or_pull_up_keeps_the_bus_on_its_edges() {
    for part in [
        capacitor("cbus", "pc4", 10e-12),
        resistor("rkeep", "pc5", "gnd", 1e9),
        resistor("rjoin", "pc5", "pd2", 1000.0),
    ] {
        assert!(!armed(&bus(2200.0, std::slice::from_ref(&part))), "{part}");
    }
}

/// The ATmega328P on 3.3 V takes 3.8 V on a pin, its 0.5 V rail margin over its supply, and is
/// near from 3.75 V. Pull-ups to a rail past that would keep the line over the pin's window for
/// longer as records, since the line no longer falls, so that bus keeps its edges.
#[test]
fn pull_ups_past_or_near_a_pins_ceiling_keep_the_bus_on_its_edges() {
    let on = |volts: f64| {
        let rails = [source("v2", "v33", 3.3), source("v3", "vp", volts)];
        armed(&bus_on("vp", "v33", 2200.0, &rails, TOGGLE))
    };
    assert!(on(3.7));
    assert!(!on(3.8));
    assert!(!on(5.0));
}

/// The ATmega328P on `vcc`, its 5 V, and the `cst816` as a module with its own 3.3 V regulator of
/// a 100 mA limit, in at `feed`. The bus has pull-ups to both rails.
fn module(feed: &str, parts: &[String]) -> Netlist {
    let regulator = serde_json::json!({
        "name": "reg", "kind": "linear_regulator",
        "pins": { "in": feed, "out": "v33", "gnd": "gnd" },
        "output_voltage": { "value": 3.3, "unit": "V" },
        "line_regulation": { "value": 0.0, "unit": "1" },
        "output_resistance": { "value": 0.1, "unit": "ohm" },
        "dropout_voltage": { "value": 0.2, "unit": "V" },
        "dropout_resistance": { "value": 1.0, "unit": "ohm" },
        "current_limit": { "value": 0.1, "unit": "A" },
        "quiescent_current": { "value": 1e-6, "unit": "A" },
        "ground_current_ratio": { "value": 0.0, "unit": "1" },
        "ratings": { "current": null, "power": null },
    });
    let mut all = vec![
        CST816.replace("vcc", "v33"),
        regulator.to_string(),
        resistor("rscl", "vcc", "pc5", 4700.0),
        resistor("rsda", "vcc", "pc4", 4700.0),
        resistor("mscl", "v33", "pc5", 4700.0),
        resistor("msda", "v33", "pc4", 4700.0),
    ];
    all.extend_from_slice(parts);
    let mut nets = vec!["v33"];
    nets.extend((feed != "vcc").then_some(feed));
    nets.extend(
        ["load", "gate"]
            .into_iter()
            .filter(|net| all.iter().any(|part| part.contains(&format!("\"{net}\"")))),
    );
    board(
        3_000_000_000,
        &nets,
        &all,
        atmega("vcc", TOGGLE, MHZ_16, FUSES),
    )
}

fn switch(name: &str, a: &str, b: &str) -> String {
    format!(
        r#"{{ "name": "{name}", "kind": "switch", "pins": {{ "a": "{a}", "b": "{b}" }},
              "on_resistance": {{ "value": 0.05, "unit": "ohm" }},
              "off_resistance": {{ "value": 1e9, "unit": "ohm" }},
              "initial": "closed", "events": [], "bounce": null }}"#
    )
}

/// A module that pulls the bus up to its own rail runs as records, since its regulator is on the
/// ATmega328P's 5 V for the whole run. Through a fuse it still is.
#[test]
fn pull_ups_to_two_rails_that_stand_arm_the_bus() {
    assert!(armed(&module("vcc", &[])));
    let fuse = resistor("fuse", "vcc", "feed", 0.15);
    assert!(armed(&module("feed", &[fuse])));
}

/// A module whose supply can go while the ATmega328P runs would hold the lines between the
/// levels, so its bus keeps its edges, whatever takes the supply away.
#[test]
fn a_supply_that_can_fall_keeps_the_bus_on_its_edges() {
    let transistor = r#"{ "name": "q1", "kind": "nmos",
        "pins": { "drain": "vcc", "gate": "gate", "source": "feed" },
        "threshold_voltage": { "value": 1.3, "unit": "V" },
        "transconductance_parameter": { "value": 0.3, "unit": "A/V^2" },
        "channel_length_modulation": { "value": 0.0, "unit": "1/V" },
        "gate_source_capacitance": { "value": 1e-10, "unit": "F" },
        "gate_drain_capacitance": { "value": 1e-11, "unit": "F" },
        "drain_source_capacitance": { "value": 1e-11, "unit": "F" },
        "ratings": { "current": null, "power": null } }"#;
    let steps = r#"{ "name": "v2", "kind": "voltage_source", "pins": { "p": "feed", "n": "gnd" },
        "voltage": { "kind": "steps", "initial": { "value": 5, "unit": "V" },
            "events": [{ "t_ps": 2000000000, "level": { "value": 0, "unit": "V" } }] } }"#;
    for parts in [
        vec![switch("s1", "vcc", "feed")],
        vec![transistor.to_string(), source("vg", "gate", 12.0)],
        vec![steps.to_string()],
        // 100 ohm on the way drops more the more the module draws.
        vec![resistor("r1", "vcc", "feed", 100.0)],
    ] {
        assert!(!armed(&module("feed", &parts)), "{parts:?}");
    }
    // The same source with one level for the whole run stands.
    assert!(armed(&module("feed", &[source("v2", "feed", 5.0)])));
}

/// A regulator holds its rail while its loads together stay under its limit, 100 mA here, with
/// each switch closed. The bus's own pull-ups and low sides draw about 50 mA at the most.
#[test]
fn a_regulator_its_loads_can_overrun_keeps_the_bus_on_its_edges() {
    let load = |ohms: f64| {
        [
            switch("s1", "v33", "load"),
            resistor("rl", "load", "gnd", ohms),
        ]
    };
    assert!(armed(&module("vcc", &load(1000.0))));
    assert!(!armed(&module("vcc", &load(33.0))));
    // A switch straight to ground.
    assert!(!armed(&module("vcc", &[switch("s1", "v33", "gnd")])));
    // A USB bridge's line over the rail, which a button takes to ground, draws through the
    // line's own resistance.
    let line = |ohms: f64| {
        let source = format!(
            r#"{{ "name": "host", "kind": "voltage_source", "pins": {{ "p": "gate", "n": "v33" }},
                  "voltage": {{ "value": 0, "unit": "V" }},
                  "series_resistance": {{ "value": {ohms}, "unit": "ohm" }} }}"#
        );
        [source, switch("s1", "gate", "gnd")]
    };
    assert!(armed(&module("vcc", &line(1000.0))));
    assert!(!armed(&module("vcc", &line(33.0))));
}

/// The Nano's own 5 V pull-ups push the OLED module's rail up while its display draws nothing.
/// The sensor module's power LED holds the other rail, and with it the lines. With no LED both
/// rails float, past the display's 4 V.
#[test]
fn a_rail_that_can_float_past_a_limit_keeps_the_bus_on_its_edges() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/pack/nano-i2c-two-rails/netlist.json"
    );
    let mut doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let on = |doc: &serde_json::Value| {
        armed(&crate::netlist::parse(doc.to_string().as_bytes()).unwrap())
    };
    assert!(on(&doc));
    let parts = doc["parts"].as_array_mut().unwrap();
    let led = parts.iter().position(|part| part["name"] == "imu__led");
    parts.remove(led.unwrap());
    assert!(!on(&doc));
}

/// The cst816 on 5 V reads high from 3.5 V, and pull-ups to 3.3 V leave the line under that,
/// where it warns on its edges.
#[test]
fn a_released_line_under_an_inputs_vih_keeps_the_bus_on_its_edges() {
    let on = |volts: f64| {
        let rail = source("v2", "v33", volts);
        armed(&bus_on("v33", "vcc", 2200.0, &[rail], TOGGLE))
    };
    assert!(on(4.0));
    assert!(!on(3.3));
}

/// The coverage list names a bus the build armed, while a reading's note and a wait for a level
/// follow whether the TWI drives the pins now: a sketch that leaves the TWI off uses `PC4` and
/// `PC5` as plain pins, which move as ever, and `PC4` toggles as an output.
#[test]
fn the_coverage_list_names_the_bus_and_a_level_wait_follows_the_twi() {
    for (hex, on) in [(A4_TOGGLE, false), (TWI_ON, true)] {
        let netlist = bus_on("vcc", "vcc", 2200.0, &[], hex);
        let circuit = Circuit::new(netlist.clone()).unwrap();
        let covered: Vec<_> = (of(&circuit).into_iter())
            .filter(|c| c.kind == Covering::I2cRecords)
            .collect();
        assert_eq!(covered.len(), 1, "{covered:?}");
        assert_eq!(covered[0].part, "#u1".parse::<Ref>().unwrap());
        assert_eq!(
            covered[0].message_in(&|r| r.to_string()),
            "#u1 runs I2C as whole records while its I2C hardware drives SCL and SDA, so the run solves no edge on those lines and checks each edge's rise from the records"
        );
        let mut session = open(&netlist, Vec::new(), BUDGET);
        let signal = |session: &crate::session::Session, pin: &str| {
            let signal: Ref = format!("#u1.logic.{pin}").parse().unwrap();
            session.signals().iter().position(|s| *s == signal).unwrap()
        };
        assert_eq!(session.runs_as_records(signal(&session, "PC5")), None);
        // The firmware starts after the start from reset the fuses set.
        let start = session.edge_cursor();
        session.advance_to(Time::from_ps(2_500_000_000));
        let pc4 = signal(&session, "PC4");
        let (changes, _) = session.edges_since(start).unwrap();
        let toggles = changes.iter().filter(|c| c.signal == pc4).count();
        assert_eq!(toggles > 10, !on, "{toggles} PC4 edges");
        let bus = on.then_some("I2C");
        assert_eq!(
            session.runs_as_records(signal(&session, "PC5")),
            bus,
            "{hex}"
        );
        assert_eq!(
            session.runs_as_records(signal(&session, "PC4")),
            bus,
            "{hex}"
        );
        assert_eq!(session.runs_as_records(signal(&session, "PB5")), None);
        assert_eq!(session.i2c_records_nets().len(), if on { 2 } else { 0 });
    }
}
