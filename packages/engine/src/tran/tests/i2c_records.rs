//! Which I2C buses the build arms to run as records, as `crate::mcu::i2c_records` says, for an
//! ATmega328P's TWI on `PC5` and `PC4`, a `cst816` on them and their pull-ups to the 5 V rail.
//! The bus never runs here, so the firmware is any.

use super::active::{capacitor, resistor};
use super::avr::{FUSES, MHZ_16, TOGGLE, atmega, board};
use super::fixtures::open;
use crate::active::route::NetLines;
use crate::coverage::{Covering, of};
use crate::mcu::i2c_records::{qualify, record_lines};
use crate::name::Ref;
use crate::netlist::Netlist;
use crate::newton::Circuit;
use crate::session::BUDGET;

const CST816: &str = r#"{ "name": "u2", "kind": "cst816",
    "pins": { "VCC": "vcc", "GND": "gnd", "SCL": "pc5", "SDA": "pc4", "INT": "pd2", "RST": "vcc" },
    "low_drop": { "value": 0.0, "unit": "V" }, "low_resistance": { "value": 133.3, "unit": "ohm" },
    "input_threshold": { "low": { "value": 0.3, "unit": "1" }, "high": { "value": 0.7, "unit": "1" } } }"#;

/// The bus with `ohms` pull-ups and `parts` beside them.
fn bus(ohms: f64, parts: &[String]) -> Netlist {
    let mut all = vec![
        CST816.to_string(),
        resistor("rscl", "vcc", "pc5", ohms),
        resistor("rsda", "vcc", "pc4", ohms),
    ];
    all.extend_from_slice(parts);
    board(1_000_000, &[], &all, atmega("vcc", TOGGLE, MHZ_16, FUSES))
}

/// The hold the bus qualifies with, or `None` when it runs on its edges.
fn hold(netlist: &Netlist) -> Option<orbe_mcu::I2cHold> {
    let circuit = Circuit::new(netlist.clone()).unwrap();
    let k = (circuit.actives.iter())
        .position(|chip| matches!(chip.core, crate::active::Core::Mcu(_)))
        .unwrap();
    let [scl, sda] = orbe_microchip::Bridge::twi_outputs();
    let armed: Vec<_> = circuit.actives.iter().flat_map(record_lines).collect();
    let held = qualify(
        netlist,
        &NetLines::new(netlist),
        &circuit.actives,
        k,
        [scl, sda],
    );
    assert_eq!(armed.len(), usize::from(held.is_some()));
    held
}

#[test]
fn strong_pull_ups_meet_fast_mode_plus_and_run_past_it() {
    // 2.2 kohm on two 10 pF pins: 44 ns, so a rise of 37 ns against 120 ns.
    let held = hold(&bus(2200.0, &[])).expect("the bus runs as records");
    assert_eq!(held.min_period_ps, 990_100);
    assert_eq!(held.min_level_ps, 300_001);
    let past = held.past_modes_level_ps.expect("a faster clock runs");
    assert_eq!(
        past,
        300_001.max((4.0 * 1.204 * 44e-9 * 1e12_f64).ceil() as u64)
    );
    assert!(held.allows(800_000, past));
    assert!(!held.allows(800_000, past - 1));
}

#[test]
fn pull_ups_that_settle_too_slowly_for_fast_mode_plus_hold_the_clock_to_fast_mode() {
    // 6.8 kohm: 136 ns, a rise of 115 ns, inside 120 ns, but 1.204 time constants, 164 ns, past a
    // quarter of the 450 ns high of a 1 MHz clock.
    let held = hold(&bus(6800.0, &[])).expect("the bus runs as records");
    assert_eq!(held.min_period_ps, 2_475_248);
    assert_eq!(held.past_modes_level_ps, None);
    assert!(held.allows(2_500_000, 1_125_000));
    assert!(!held.allows(1_000_000, 450_000));
}

#[test]
fn weak_pull_ups_keep_the_bus_on_its_edges() {
    // 22 kohm: 440 ns, a rise of 373 ns, past Fast-mode's 300 ns.
    assert_eq!(hold(&bus(22_000.0, &[])), None);
}

#[test]
fn a_low_that_does_not_read_low_keeps_the_bus_on_its_edges() {
    // 100 ohm against the cst816's 133 ohm low: 2.9 V.
    assert_eq!(hold(&bus(100.0, &[])), None);
}

#[test]
fn a_part_that_is_no_target_or_pull_up_keeps_the_bus_on_its_edges() {
    for part in [
        capacitor("cbus", "pc4", 10e-12),
        resistor("rkeep", "pc5", "gnd", 1e9),
        resistor("rjoin", "pc5", "pd2", 1000.0),
    ] {
        assert_eq!(
            hold(&bus(2200.0, std::slice::from_ref(&part))),
            None,
            "{part}"
        );
    }
}

#[test]
fn the_coverage_list_and_a_level_wait_name_the_bus() {
    let netlist = bus(2200.0, &[]);
    let circuit = Circuit::new(netlist.clone()).unwrap();
    let covered: Vec<_> = (of(&circuit).into_iter())
        .filter(|c| c.kind == Covering::I2cRecords)
        .collect();
    assert_eq!(covered.len(), 1, "{covered:?}");
    assert_eq!(covered[0].part, "#u1".parse::<Ref>().unwrap());
    assert_eq!(
        covered[0].message_in(&|r| r.to_string()),
        "#u1 runs I2C as whole records, so the run solves no edge on its SCL and SDA lines and checks their rise once, for the fastest clock it allows"
    );
    let session = open(&netlist, Vec::new(), BUDGET);
    let signal = |pin: &str| {
        let signal: Ref = format!("#u1.logic.{pin}").parse().unwrap();
        session.signals().iter().position(|s| *s == signal).unwrap()
    };
    assert_eq!(session.runs_as_records(signal("PC5")), Some("I2C"));
    assert_eq!(session.runs_as_records(signal("PC4")), Some("I2C"));
    assert_eq!(session.runs_as_records(signal("PB5")), None);
}
