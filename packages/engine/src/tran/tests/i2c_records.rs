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
    let names = |net: &str| {
        parts
            .iter()
            .any(|part| part.contains(&format!("\"{net}\"")))
    };
    let nets: Vec<&str> = ["v33", "vp", "vin", "out"]
        .into_iter()
        .filter(|net| [rail, vdd].contains(net) || names(net))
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
/// near from 3.75 V. Pull-ups to a rail clearly past that arm the bus too, since the ratings take
/// each low off the time the line is over. A line is over once both are rounded to 10 mV, so from
/// even up to that far apart, with 1 mV to spare, the bus keeps its edges.
#[test]
fn pull_ups_clearly_past_or_under_a_pins_ceiling_arm_the_bus() {
    let on = |volts: f64| {
        let rails = [source("v2", "v33", 3.3), source("v3", "vp", volts)];
        armed(&bus_on("vp", "v33", 2200.0, &rails, TOGGLE))
    };
    for (volts, records) in [(3.7, true), (3.798, true), (3.803, false), (3.81, false)] {
        assert_eq!(on(volts), records, "{volts}");
    }
    assert!(on(5.0));
}

/// Past a ceiling the bus runs as records only while its rails hold still or step. A load that
/// switches steps an ideal source's rail, and slopes one with a capacitor. A regulator needs head
/// room over its dropout and under its current limit.
#[test]
fn a_rail_that_slopes_keeps_a_bus_past_a_ceiling_on_its_edges() {
    let on = |parts: &[String]| {
        let mut all = vec![source("v2", "v33", 3.3)];
        all.extend_from_slice(parts);
        armed(&bus_on("vp", "v33", 2200.0, &all, TOGGLE))
    };
    let fixed = source("v3", "vp", 4.0);
    let switched = r#"{ "name": "k", "kind": "switch", "pins": { "a": "vp", "b": "out" },
        "on_resistance": { "value": 0.1, "unit": "ohm" },
        "off_resistance": { "value": 1e9, "unit": "ohm" }, "bounce": null,
        "initial": "closed", "events": [{ "t_ps": 1000000000, "state": "open" }] }"#
        .to_string();
    let load = resistor("load", "out", "gnd", 100.0);
    let cap = |net: &str| capacitor("cap", net, 1e-6);
    assert!(on(&[fixed.clone(), cap("vp")]));
    assert!(on(&[fixed.clone(), switched.clone(), load.clone()]));
    assert!(!on(&[
        fixed.clone(),
        switched.clone(),
        load.clone(),
        cap("vp")
    ]));
    assert!(!on(&[fixed, switched, load, cap("out")]));

    let regulated = |input: f64, ohms: f64| {
        let regulator = r#"{ "name": "u3", "kind": "linear_regulator",
            "pins": { "in": "vin", "out": "vp", "gnd": "gnd" },
            "output_voltage": { "value": 4.0, "unit": "V" },
            "line_regulation": { "value": 0.0, "unit": "1" },
            "output_resistance": { "value": 1.0, "unit": "ohm" },
            "dropout_voltage": { "value": 0.5, "unit": "V" },
            "dropout_resistance": { "value": 1.0, "unit": "ohm" },
            "current_limit": { "value": 0.05, "unit": "A" },
            "quiescent_current": { "value": 0.0, "unit": "A" },
            "ground_current_ratio": { "value": 0.0, "unit": "1" },
            "ratings": { "current": null, "power": null } }"#
            .to_string();
        let load = resistor("load", "vp", "gnd", ohms);
        on(&[source("v3", "vin", input), regulator, load])
    };
    assert!(regulated(5.0, 1000.0));
    assert!(!regulated(5.0, 100.0));
    assert!(!regulated(4.5, 1000.0));
}

/// An Uno's 5 V rail sits behind its USB fuse and switch, 0.28 ohm from the host's source. The
/// source sets it, so its pull-ups arm the bus as a Nano's do. One behind 10 ohm keeps its edges.
#[test]
fn a_rail_a_source_feeds_through_little_resistance_arms_the_bus() {
    let behind = |ohms: f64| {
        let feed = [resistor("feed", "vcc", "v33", ohms)];
        armed(&bus_on("v33", "v33", 2200.0, &feed, TWI_ON))
    };
    assert!(behind(0.28));
    assert!(!behind(10.0));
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
