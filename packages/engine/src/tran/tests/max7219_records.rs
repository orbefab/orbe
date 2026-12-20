//! A chain of MAX7219s on an ATmega328P's hardware SPI takes the bus as records where its edges
//! give the same answer, and keeps the edges where they might not.

use orbe_model::Time;

use super::active::{US, capacitor, resistor};
use super::avr::{FUSES, MHZ_16, atmega, stepped_board};
use super::fixtures::open;
use crate::diagnostic::Diagnostic;
use crate::display::lit_count;
use crate::name::{Name, Ref};
use crate::netlist::Netlist;
use crate::session::BUDGET;
use crate::trace::Trace;

const CHAIN: &str = include_str!("../../../tests/firmware/max7219_chain.hex");
const TORN: &str = include_str!("../../../tests/firmware/max7219_torn.hex");

const STOP: u64 = 60 * US;

/// A MAX7219 on the 5 V rail, its clock on `clk`, `LOAD` on `PB2`, its data in on `din` and out
/// on `dout`, with 10 kohm from `ISET` to the rail.
fn max7219(name: &str, clk: &str, din: &str, dout: &str) -> [String; 2] {
    let value = |v: f64, unit: &str| serde_json::json!({ "value": v, "unit": unit });
    let part = serde_json::json!({
        "name": name,
        "kind": "max7219",
        "pins": {
            "VCC": "vcc", "GND": "gnd", "DIN": din, "CLK": clk,
            "LOAD": "pb2", "DOUT": dout, "ISET": format!("{name}_iset"),
        },
        "input_threshold": {
            "low": { "value": 0.8, "unit": "V", "typical": value(1.65, "V") },
            "high": { "value": 3.5, "unit": "V", "typical": value(2.65, "V") },
        },
        "dout": {
            "high_drop": value(0.0, "V"), "high_resistance": value(1000.0, "ohm"),
            "low_drop": value(0.0, "V"), "low_resistance": value(250.0, "ohm"),
        },
        "led_forward_voltage": value(1.85, "V"),
        "draw": {
            "shutdown_current": value(0.00015, "A"),
            "logic_current": value(0.008, "A"),
            "holds_above": value(4.0, "V"),
        },
        "ratings": {
            "rail_margin": value(0.3, "V"),
            "supply_voltage": value(6.0, "V"),
            "supply_min": value(4.0, "V"),
            "input_voltage": value(6.0, "V"),
            "supply_current": { "value": 0.5, "unit": "A", "basis": "peak" },
        },
    });
    let iset = format!("{name}_iset");
    [
        part.to_string(),
        resistor(&format!("{name}_rset"), &iset, "vcc", 10e3),
    ]
}

/// The ATmega328P running `hex` with its absolute maximum pin current and supply,
/// DS40002061B §29.1.
fn rated_atmega(hex: &str) -> String {
    let mut mcu: serde_json::Value =
        serde_json::from_str(&atmega("vcc", hex, MHZ_16, FUSES)).unwrap();
    mcu["ratings"] = serde_json::json!({
        "pin_current": { "value": 0.04, "unit": "A" },
        "supply_current": null,
        "rail_margin": null,
        "reset_voltage": null,
        "supply_voltage": { "value": 6.0, "unit": "V" },
    });
    mcu.to_string()
}

/// Two MAX7219s chained on `PB5`, `PB3` and `PB2`, `m0` first, the chip running `hex`, with
/// `parts` and `nets` added. `clk` is the net of both parts' `CLK`. The maker wires every net
/// but the chain link and those in `board`, which sit on a module's board, as on a 4-in-1
/// matrix.
fn chain(hex: &str, clk: &str, nets: &[&str], parts: &[String], board: &[&str]) -> Netlist {
    let mut all: Vec<String> = max7219("m0", clk, "pb3", "link")
        .into_iter()
        .chain(max7219("m1", clk, "link", "out"))
        .collect();
    all.extend_from_slice(parts);
    let mut named = vec!["link", "out", "m0_iset", "m1_iset"];
    named.extend_from_slice(nets);
    let mut netlist = stepped_board(STOP, US, &named, &all, rated_atmega(hex));
    let wired: Vec<_> = netlist
        .nets()
        .filter(|(_, net)| net.as_str() != "link" && !board.contains(&net.as_str()))
        .map(|(id, _)| id)
        .collect();
    for id in wired {
        netlist.set_wiring(id, 0.0);
    }
    netlist
}

/// What the parts show at `STOP`, and the run's warnings and trace.
struct Run {
    screens: Vec<Vec<u8>>,
    lit: Vec<usize>,
    diagnostics: Vec<Diagnostic>,
    trace: Trace,
}

fn finish(netlist: &Netlist) -> Run {
    let mut session = open(netlist, Vec::new(), BUDGET);
    session.warnings.clear();
    session.advance_to(Time::from_ps(STOP));
    let displays: Vec<_> = ["m0", "m1"]
        .iter()
        .map(|name| session.display(&Name::new(name).unwrap()).unwrap())
        .collect();
    let screens = displays.iter().map(|d| d.pixels()).collect();
    let lit = displays
        .iter()
        .map(|d| lit_count(&d.panel(), &d.pixels()))
        .collect();
    let mut diagnostics = Vec::new();
    let trace = session.outcome(&mut diagnostics).trace.unwrap();
    Run {
        screens,
        lit,
        diagnostics,
        trace,
    }
}

/// How many changes `#<part>.logic.<pin>` made after t = 0.
fn edge_count(trace: &Trace, part: &str, pin: &str) -> usize {
    let signal: Ref = format!("#{part}.logic.{pin}").parse().unwrap();
    let logic = trace.logic().unwrap();
    let index = logic.signals().iter().position(|s| *s == signal).unwrap();
    logic.changes().iter().filter(|c| c.signal == index).count()
}

/// Whether the bus ran as records, with `SCK` holding its level through every byte.
fn ran_as_records(trace: &Trace) -> bool {
    edge_count(trace, "u1", "PB5") <= 1
}

#[test]
fn a_chain_takes_records_that_show_what_its_edges_show() {
    let records = finish(&chain(CHAIN, "pb5", &[], &[], &[]));
    assert!(records.diagnostics.is_empty(), "{:?}", records.diagnostics);
    assert!(ran_as_records(&records.trace));
    // `LOAD` still moves on its edges. It rises as the firmware starts, then falls and rises
    // for each of five words.
    assert_eq!(edge_count(&records.trace, "u1", "PB2"), 11);
    // Each part lit the two rows its words wrote, 0x18 and 0xC3 on `m0`, 0x81 and 0x3C on `m1`.
    assert_eq!(records.lit, [6, 6]);
    // A capacitor on `SCK` keeps the edges, and the parts show the same rows.
    let parts = [capacitor("csck", "pb5", 1e-12)];
    let edges = finish(&chain(CHAIN, "pb5", &[], &parts, &[]));
    assert!(!ran_as_records(&edges.trace));
    assert_eq!(edges.screens, records.screens);
}

#[test]
fn the_chain_links_of_a_bus_that_runs_as_records_say_so() {
    let netlist = chain(CHAIN, "pb5", &[], &[], &[]);
    let session = open(&netlist, Vec::new(), BUDGET);
    for (name, records) in [
        ("#u1.logic.PB5", true),
        ("#m0.logic.DIN", true),
        ("#m1.logic.DIN", true),
        ("#m1.logic.LOAD", false),
    ] {
        let signal: Ref = name.parse().unwrap();
        let index = session.signals().iter().position(|s| *s == signal).unwrap();
        assert_eq!(
            session.runs_as_records(index),
            records.then_some("SPI"),
            "{name}"
        );
    }
}

/// An LED from `anode` to `cathode`, as the Nano's L LED is.
fn led(name: &str, anode: &str, cathode: &str) -> String {
    format!(
        r#"{{ "name": "{name}", "kind": "led", "pins": {{ "anode": "{anode}", "cathode": "{cathode}" }},
          "saturation_current": {{ "value": 6.711e-10, "unit": "A" }},
          "emission_coefficient": {{ "value": 4.427, "unit": "1" }},
          "series_resistance": {{ "value": 2.115, "unit": "ohm" }},
          "ratings": {{ "current": null, "power": null }} }}"#
    )
}

/// A board's own LED on `SCK`, which the maker does not wire, shows the clock's idle level
/// while the bus runs as records. One the maker wires shows each edge, so the bus keeps them.
#[test]
fn an_led_the_maker_wires_on_sck_keeps_the_edges() {
    let parts = [resistor("rl", "pb5", "l", 1000.0), led("ledl", "l", "gnd")];
    for (maker, records) in [(false, true), (true, false)] {
        let board: &[&str] = if maker { &[] } else { &["l"] };
        let netlist = chain(CHAIN, "pb5", &["l"], &parts, board);
        let run = finish(&netlist);
        assert!(run.diagnostics.is_empty(), "{:?}", run.diagnostics);
        assert_eq!(ran_as_records(&run.trace), records, "maker LED {maker}");
        assert_eq!(run.lit, [6, 6]);
    }
}

/// 1 kohm in series with the clock and the two parts' pins would take longer than a quarter
/// of the fastest clock's gap to settle, so the edge check might warn there, and the bus keeps
/// its edges for it to judge.
#[test]
fn a_clock_that_might_settle_slowly_keeps_the_edges() {
    for (ohm, records) in [(10.0, true), (1000.0, false)] {
        let parts = [resistor("rclk", "pb5", "clk", ohm)];
        let run = finish(&chain(CHAIN, "clk", &["clk"], &parts, &[]));
        assert_eq!(ran_as_records(&run.trace), records, "{ohm} ohm");
        assert_eq!(run.lit, [6, 6]);
    }
}

/// A chain link that reaches another part reads each bit the parts shift out, which a record
/// does not carry, so the bus keeps its edges.
#[test]
fn a_chain_link_that_reaches_another_part_keeps_the_edges() {
    let parts = [resistor("rlink", "link", "gnd", 100e3)];
    let run = finish(&chain(CHAIN, "pb5", &[], &parts, &[]));
    assert!(!ran_as_records(&run.trace));
    assert_eq!(run.lit, [6, 6]);
}

/// `LOAD` rising while a byte shifts latches part of a byte on the bench, which no record
/// carries, so the run ends there.
#[test]
fn a_latch_that_moves_while_a_byte_shifts_ends_the_run() {
    let diagnostics = finish(&chain(TORN, "pb5", &[], &[], &[])).diagnostics;
    let refused = diagnostics
        .iter()
        .find(|d| d.code() == "chip.unsupported_setting")
        .unwrap_or_else(|| panic!("{diagnostics:?}"));
    let text = format!("{refused:?}");
    assert!(
        text.contains("a latch pin change while a byte shifts"),
        "{text}"
    );
}
