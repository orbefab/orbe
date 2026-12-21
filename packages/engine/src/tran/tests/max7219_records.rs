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

/// A MAX7219 on the rail `vcc`, its clock on `clk`, `LOAD` on `PB2`, its data in on `din` and
/// out on `dout`, with 10 kohm from `ISET` to the rail.
pub(super) fn max7219_on(name: &str, vcc: &str, clk: &str, din: &str, dout: &str) -> [String; 2] {
    let value = |v: f64, unit: &str| serde_json::json!({ "value": v, "unit": unit });
    let part = serde_json::json!({
        "name": name,
        "kind": "max7219",
        "pins": {
            "VCC": vcc, "GND": "gnd", "DIN": din, "CLK": clk,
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
        resistor(&format!("{name}_rset"), &iset, vcc, 10e3),
    ]
}

/// The ATmega328P on the rail `vcc` running `hex` with its absolute maximum pin current and
/// supply, DS40002061B §29.1.
pub(super) fn rated_atmega_on(vcc: &str, hex: &str) -> String {
    let mut mcu: serde_json::Value =
        serde_json::from_str(&atmega(vcc, hex, MHZ_16, FUSES)).unwrap();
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
    chain_on(["vcc", "vcc"], hex, clk, nets, parts, board)
}

/// [`chain`] with the parts on the rail `rails[0]` and the chip on `rails[1]`.
fn chain_on(
    rails: [&str; 2],
    hex: &str,
    clk: &str,
    nets: &[&str],
    parts: &[String],
    board: &[&str],
) -> Netlist {
    let mut all: Vec<String> = max7219_on("m0", rails[0], clk, "pb3", "link")
        .into_iter()
        .chain(max7219_on("m1", rails[0], clk, "link", "out"))
        .collect();
    all.extend_from_slice(parts);
    let mut named = vec!["link", "out", "m0_iset", "m1_iset"];
    named.extend_from_slice(nets);
    let mut netlist = stepped_board(STOP, US, &named, &all, rated_atmega_on(rails[1], hex));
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
pub(super) fn edge_count(trace: &Trace, part: &str, pin: &str) -> usize {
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
    let mut session = open(&netlist, Vec::new(), BUDGET);
    // Before the firmware sets `SPE` and `MSTR` the pins are plain port pins, which move as
    // ever. The firmware has by 10 us.
    for (until, on) in [(0, false), (10 * US, true)] {
        session.advance_to(Time::from_ps(until));
        for (name, records) in [
            ("#u1.logic.PB5", on),
            ("#m0.logic.DIN", on),
            ("#m1.logic.DIN", on),
            ("#m1.logic.LOAD", false),
        ] {
            let signal: Ref = name.parse().unwrap();
            let index = session.signals().iter().position(|s| *s == signal).unwrap();
            assert_eq!(
                session.runs_as_records(index),
                records.then_some("SPI"),
                "{name} at {until} ps"
            );
        }
    }
}

/// An LED from `anode` to `cathode`, as the Nano's L LED is.
pub(super) fn led(name: &str, anode: &str, cathode: &str) -> String {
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
    assert!(text.contains("records_latch"), "{text}");
}

/// A voltage source from `net` to ground.
pub(super) fn source(name: &str, net: &str, volts: f64) -> String {
    format!(
        r#"{{ "name": "{name}", "kind": "voltage_source", "pins": {{ "p": "{net}", "n": "gnd" }},
          "voltage": {{ "value": {volts:?}, "unit": "V" }} }}"#
    )
}

/// A chain on a supply of its own keeps the edges, where the run judges its levels and its
/// inputs' fixed 6 V rating (p. 2) at each edge, as with no records. At 4.0 V, the parts' own
/// minimum, nothing warns, and at 3.3 V only the supply under it does.
#[test]
fn a_chain_on_a_supply_of_its_own_keeps_the_edges() {
    for (volts, codes) in [(4.0, &[][..]), (3.3, &["rating.supply_low"][..])] {
        let parts = [source("v2", "vled", volts)];
        let run = finish(&chain_on(
            ["vled", "vcc"],
            CHAIN,
            "pb5",
            &["vled"],
            &parts,
            &[],
        ));
        assert!(!ran_as_records(&run.trace), "{volts} V");
        let mut found: Vec<&str> = run.diagnostics.iter().map(|d| d.code()).collect();
        found.dedup();
        assert_eq!(found, codes, "{volts} V: {:?}", run.diagnostics);
    }
}

/// The volts of `net` at each rise of `#u1.logic.PB2`, the latch, after t = 0.
pub(super) fn at_each_latch(trace: &Trace, net: &str) -> Vec<f64> {
    let signal: Ref = "#u1.logic.PB2".parse().unwrap();
    let logic = trace.logic().unwrap();
    let index = logic.signals().iter().position(|s| *s == signal).unwrap();
    let rows = super::active::volts(trace, net);
    // Between two steps, along the line through them.
    let between = |ps: u64| {
        let k = rows.partition_point(|&(at, _)| at < ps);
        let (t1, v1) = rows[k];
        if t1 == ps || k == 0 {
            return v1;
        }
        let (t0, v0) = rows[k - 1];
        v0 + (v1 - v0) * (ps - t0) as f64 / (t1 - t0) as f64
    };
    (logic.changes().iter())
        .filter(|c| c.signal == index && c.level == crate::logic::Level::High && c.at > Time::ZERO)
        .map(|c| between(c.at.as_ps()))
        .collect()
}

/// The chain on a rail 2 ohm behind its source, held by 10 uF, with a board's LED on `SCK`
/// through 1 kohm. With `edges`, a capacitor on `SCK` keeps the bus on its edges.
fn led_on_sck(edges: bool) -> Netlist {
    let mut parts = vec![
        resistor("rsrc", "vcc", "rail", 2.0),
        capacitor("cdec", "rail", 10e-6),
        resistor("rl", "pb5", "l", 1000.0),
        led("ledl", "l", "gnd"),
    ];
    if edges {
        parts.push(capacitor("csck", "pb5", 1e-18));
    }
    chain_on(
        ["rail", "rail"],
        CHAIN,
        "pb5",
        &["rail", "l"],
        &parts,
        &["l"],
    )
}

/// The held LED's draw, advanced in calls that end inside bursts, at each latch and 1 ps either
/// side of it, on the step about to land, or a stride on, reads the batch run at every row a
/// call ends on and writes the same run folder, bit for bit.
#[test]
fn a_held_led_draw_split_anywhere_reads_the_batch() {
    use super::session::{Rng, assert_same_folder, batch};
    use crate::session::State;

    let netlist = led_on_sck(false);
    let batch = batch(&netlist, BUDGET);
    let trace = batch.trace().unwrap();
    assert!(ran_as_records(trace));
    let latch: Ref = "#u1.logic.PB2".parse().unwrap();
    let logic = trace.logic().unwrap();
    let index = logic.signals().iter().position(|s| *s == latch).unwrap();
    // Each latch, 1 ps either side of it, odd times inside the burst before it, as each word
    // takes about 2.5 us, and each row.
    let mut fixed: Vec<u64> = (logic.changes().iter())
        .filter(|c| c.signal == index && c.at > Time::ZERO)
        .flat_map(|c| {
            let at = c.at.as_ps();
            [1, 0, 1_234_567, 3_700_001, 6_100_003]
                .map(|before| at.saturating_sub(before))
                .into_iter()
                .chain([at + 1])
        })
        .filter(|&at| at > 0)
        .chain((1..=STOP / US).map(|k| k * US))
        .collect();
    fixed.sort_unstable();
    fixed.dedup();
    assert!(fixed.len() > 20, "{fixed:?}");
    for seed in [None, Some(7), Some(31)] {
        let mut session = open(&netlist, Vec::new(), BUDGET);
        // The fixture's own warnings on the board's unwired pins, which a batch run leaves out.
        session.warnings.clear();
        let mut rng = Rng(seed.unwrap_or(1));
        let mut fixed = fixed.iter().copied().peekable();
        let mut on_rows = 0;
        while let State::Running { now, next, .. } = &session.state {
            let (now, landing) = (now.as_ps(), next.at.as_ps());
            let to = match seed {
                None => {
                    while fixed.next_if(|&at| at <= now).is_some() {}
                    fixed.next().unwrap_or(STOP)
                }
                Some(_) => match rng.below(5) {
                    0 => landing,
                    1 => landing - 1,
                    2 => landing + 1,
                    3 => now + 1 + rng.below(US),
                    _ => now + 1 + rng.below(10 * US),
                },
            };
            session.advance_to(Time::from_ps(to.min(STOP)));
            let probe = session.probe().unwrap();
            let at = probe.at();
            if let Ok(k) = trace.time().binary_search(&at) {
                for (j, value) in probe.values().iter().enumerate() {
                    assert_eq!(
                        value.get().to_bits(),
                        trace.column(j)[k].to_bits(),
                        "{seed:?}: {} at {at:?}",
                        trace.columns()[j]
                    );
                }
                on_rows += 1;
            }
        }
        assert!(on_rows > 0, "{seed:?}: no call ended on a row");
        assert_same_folder(b"", &netlist, &super::session::finish(session), &batch);
    }
}

/// A board's own LED on `SCK`, as a Nano's L LED is, draws from the rail at each high of the
/// clock. While the bus runs as records `SCK` holds low, and the chip's supply draws what the
/// LED would on the edges by each stop, so a rail 2 ohm behind its source sags as it would, and
/// each part takes nearly the same `V+` as it latches. A 10 uF capacitor holds the rail, as a
/// board's does.
#[test]
fn a_board_led_on_sck_draws_from_the_rail_as_its_edges_would() {
    let rail = |edges: bool| {
        let run = finish(&led_on_sck(edges));
        assert_eq!(ran_as_records(&run.trace), !edges);
        assert_eq!(run.lit, [6, 6]);
        at_each_latch(&run.trace, "rail")
    };
    let (records, edges) = (rail(false), rail(true));
    assert_eq!(records.len(), edges.len());
    // With the LED's draw left out the records sit 1 mV to 2 mV over the edges by the later
    // latches. With it they sit within 40 uV, spread over each stretch to a stop as it is, since
    // the capacitor holds the rail to the charge drawn. A gray level of the display is about
    // 32 mV of the rail. On a rail with no such capacitor the latch reads the current there,
    // where the mean share still draws and the edges' LED is idle.
    for (k, (a, b)) in records.iter().zip(&edges).enumerate() {
        assert!(
            (a - b).abs() < 40e-6,
            "latch {k}: {a} V on records, {b} V on edges"
        );
    }
}
