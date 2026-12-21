//! A bus of shift registers a sketch drives by toggling two port pins, as `shiftOut` does,
//! takes the bits as records where its edges give the same answer, and keeps the edges where
//! they might not.

use orbe_model::Time;

use super::active::{US, capacitor, resistor, volts};
use super::avr::stepped_board;
use super::fixtures::open;
use super::max7219_records::{at_each_latch, edge_count, led, max7219_on, rated_atmega_on, source};
use crate::diagnostic::Diagnostic;
use crate::display::lit_count;
use crate::name::{Name, Ref};
use crate::netlist::Netlist;
use crate::session::BUDGET;
use crate::trace::Trace;

const CHAIN: &str = include_str!("../../../tests/firmware/max7219_bang.hex");
const HC595: &str = include_str!("../../../tests/firmware/hc595_bang.hex");

/// Long enough for [`CHAIN`]'s five frames.
const CHAIN_STOP: u64 = 200 * US;
/// Long enough for each of [`HC595`]'s steps and its wait.
const HC595_STOP: u64 = 400 * US;

/// Two MAX7219s chained on the clock `PB0`, the data `PB1` and `LOAD` `PB2`, `m0` first, each
/// part on `rail`, the chip on `vcc`, with `parts` and `nets` added. The maker wires every net
/// but the chain link and those in `board`.
fn chain(rail: &str, nets: &[&str], parts: &[String], board: &[&str]) -> Netlist {
    let mut all: Vec<String> = max7219_on("m0", rail, "pb0", "pb1", "link")
        .into_iter()
        .chain(max7219_on("m1", rail, "pb0", "link", "out"))
        .collect();
    all.extend_from_slice(parts);
    let mut named = vec!["link", "out", "m0_iset", "m1_iset"];
    named.extend_from_slice(nets);
    let mut netlist = stepped_board(CHAIN_STOP, US, &named, &all, rated_atmega_on("vcc", CHAIN));
    wire(&mut netlist, &["link"], board);
    netlist
}

/// Marks every net the maker wires: all but `inside` and `board`.
fn wire(netlist: &mut Netlist, inside: &[&str], board: &[&str]) {
    let wired: Vec<_> = (netlist.nets())
        .filter(|(_, net)| !inside.contains(&net.as_str()) && !board.contains(&net.as_str()))
        .map(|(id, _)| id)
        .collect();
    for id in wired {
        netlist.set_wiring(id, 0.0);
    }
}

/// Whether the bus on clock `pin` ran as records, the clock holding its level through every
/// burst.
fn ran_as_records(trace: &Trace, pin: &str) -> bool {
    edge_count(trace, "u1", pin) <= 1
}

/// What the parts show at the end, and the run's warnings and trace.
struct Run {
    screens: Vec<Vec<u8>>,
    lit: Vec<usize>,
    diagnostics: Vec<Diagnostic>,
    trace: Trace,
}

fn finish(netlist: &Netlist, stop: u64, displays: &[&str]) -> Run {
    let mut session = open(netlist, Vec::new(), BUDGET);
    session.warnings.clear();
    session.advance_to(Time::from_ps(stop));
    let shown: Vec<_> = (displays.iter())
        .map(|name| session.display(&Name::new(name).unwrap()).unwrap())
        .collect();
    let screens = shown.iter().map(|d| d.pixels()).collect();
    let lit = (shown.iter())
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

/// The sketch's words reach both parts as records, the third frame's split by a store to
/// another pin inside each byte, and the parts show what they show on the edges, which a
/// capacitor on the clock keeps.
#[test]
fn a_bit_banged_chain_takes_records_that_show_what_its_edges_show() {
    let records = finish(&chain("vcc", &[], &[], &[]), CHAIN_STOP, &["m0", "m1"]);
    assert!(records.diagnostics.is_empty(), "{:?}", records.diagnostics);
    assert!(ran_as_records(&records.trace, "PB0"));
    // `LOAD` rises as the firmware starts, then falls and rises for each of five words, and
    // `PB4` toggles once inside each of the third frame's four bytes.
    assert_eq!(edge_count(&records.trace, "u1", "PB2"), 11);
    assert_eq!(edge_count(&records.trace, "u1", "PB4"), 4);
    assert_eq!(records.lit, [6, 6]);
    let parts = [capacitor("cclk", "pb0", 1e-18)];
    let edges = finish(&chain("vcc", &[], &parts, &[]), CHAIN_STOP, &["m0", "m1"]);
    assert!(!ran_as_records(&edges.trace, "PB0"));
    assert_eq!(edges.screens, records.screens);
}

/// The clock, the data and the chain link run as records once the firmware makes both pins
/// outputs, and `LOAD` never does, so a wait for a level ends there.
#[test]
fn the_lines_of_a_bit_banged_chain_say_they_run_as_records() {
    let netlist = chain("vcc", &[], &[], &[]);
    let mut session = open(&netlist, Vec::new(), BUDGET);
    for (until, on) in [(0, false), (10 * US, true)] {
        session.advance_to(Time::from_ps(until));
        for (name, records) in [
            ("#u1.logic.PB0", on),
            ("#u1.logic.PB1", on),
            ("#m0.logic.DIN", on),
            ("#m1.logic.DIN", on),
            ("#m1.logic.LOAD", false),
            ("#u1.logic.PB4", false),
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

/// The chain on a rail 2 ohm behind its source, held by 10 uF, with a board's LED on the clock
/// through 1 kohm. With `edges`, a capacitor on the clock keeps the bus on its edges.
fn led_on_clock(edges: bool) -> Netlist {
    let mut parts = vec![
        resistor("rsrc", "vcc", "rail", 2.0),
        capacitor("cdec", "rail", 10e-6),
        resistor("rl", "pb0", "l", 1000.0),
        led("ledl", "l", "gnd"),
    ];
    if edges {
        parts.push(capacitor("cclk", "pb0", 1e-18));
    }
    let all: Vec<String> = max7219_on("m0", "rail", "pb0", "pb1", "link")
        .into_iter()
        .chain(max7219_on("m1", "rail", "pb0", "link", "out"))
        .chain(parts)
        .collect();
    let named = ["link", "out", "m0_iset", "m1_iset", "rail", "l"];
    let mcu = rated_atmega_on("rail", CHAIN);
    let mut netlist = stepped_board(CHAIN_STOP, US, &named, &all, mcu);
    wire(&mut netlist, &["link"], &["l"]);
    netlist
}

/// A board's LED on the clock draws from the rail while the clock is high. While the bus runs
/// as records the clock shows its idle low, and the chip's supply draws what the LED would on
/// the edges by each stop, so the rail at each latch is within 40 uV of the edges'.
#[test]
fn a_board_led_on_the_clock_draws_from_the_rail_as_its_edges_would() {
    let rail = |edges: bool| {
        let run = finish(&led_on_clock(edges), CHAIN_STOP, &["m0", "m1"]);
        assert!(run.diagnostics.is_empty(), "{:?}", run.diagnostics);
        assert_eq!(ran_as_records(&run.trace, "PB0"), !edges);
        assert_eq!(run.lit, [6, 6]);
        at_each_latch(&run.trace, "rail")
    };
    let (records, edges) = (rail(false), rail(true));
    assert_eq!(records.len(), edges.len());
    for (k, (a, b)) in records.iter().zip(&edges).enumerate() {
        assert!(
            (a - b).abs() < 40e-6,
            "latch {k}: {a} V on records, {b} V on edges"
        );
    }
}

/// The held LED's draw, advanced in calls that end inside bursts, at each latch and 1 ps either
/// side of it, on the step about to land, or a stride on, reads the batch run at every row a
/// call ends on and writes the same run folder, bit for bit.
#[test]
fn a_held_led_draw_split_anywhere_reads_the_batch() {
    use super::session::{Rng, assert_same_folder, batch};
    use crate::session::State;

    let netlist = led_on_clock(false);
    let batch = batch(&netlist, BUDGET);
    let trace = batch.trace().unwrap();
    assert!(ran_as_records(trace, "PB0"));
    let latch: Ref = "#u1.logic.PB2".parse().unwrap();
    let logic = trace.logic().unwrap();
    let index = logic.signals().iter().position(|s| *s == latch).unwrap();
    // Each latch, 1 ps either side of it, odd times inside the frame before it, as each frame
    // takes about 30 us, and each row.
    let mut fixed: Vec<u64> = (logic.changes().iter())
        .filter(|c| c.signal == index && c.at > Time::ZERO)
        .flat_map(|c| {
            let at = c.at.as_ps();
            [1, 0, 1_234_567, 7_700_001, 19_100_003]
                .map(|before| at.saturating_sub(before))
                .into_iter()
                .chain([at + 1])
        })
        .filter(|&at| at > 0)
        .chain((1..=CHAIN_STOP / US).map(|k| k * US))
        .collect();
    fixed.sort_unstable();
    fixed.dedup();
    for seed in [None, Some(7), Some(31)] {
        let mut session = open(&netlist, Vec::new(), BUDGET);
        session.warnings.clear();
        let mut rng = Rng(seed.unwrap_or(1));
        let mut fixed = fixed.iter().copied().peekable();
        let mut on_rows = 0;
        while let State::Running { now, next, .. } = &session.state {
            let (now, landing) = (now.as_ps(), next.at.as_ps());
            let to = match seed {
                None => {
                    while fixed.next_if(|&at| at <= now).is_some() {}
                    fixed.next().unwrap_or(CHAIN_STOP)
                }
                Some(_) => match rng.below(5) {
                    0 => landing,
                    1 => landing - 1,
                    2 => landing + 1,
                    3 => now + 1 + rng.below(US),
                    _ => now + 1 + rng.below(10 * US),
                },
            };
            session.advance_to(Time::from_ps(to.min(CHAIN_STOP)));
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

/// The 74HC595's outputs, `QA` to `QH`.
const OUTPUTS: [&str; 8] = ["qa", "qb", "qc", "qd", "qe", "qf", "qg", "qh"];

/// A 74HC595 named `name` on `vcc` with `SRCLK` on `srclk`, `SER` on `PB3`, `RCLK` on `PB0`,
/// `SRCLR` on `PD2`, `OE` on `PD3`, `QHp` on `qhp`, and `QA` to `QH` on [`OUTPUTS`] with
/// `prefix` before each.
fn hc595_part(name: &str, vcc: &str, srclk: &str, qhp: &str, prefix: &str) -> String {
    let value = |v: f64, unit: &str| serde_json::json!({ "value": v, "unit": unit });
    let stage = serde_json::json!({
        "high_drop": value(0.0, "V"), "high_resistance": value(33.3, "ohm"),
        "low_drop": value(0.0, "V"), "low_resistance": value(28.3, "ohm"),
    });
    let fraction = |v: f64, typical: f64| serde_json::json!({ "value": v, "unit": "1", "typical": value(typical, "1") });
    let mut pins = serde_json::json!({
        "VCC": vcc, "GND": "gnd", "SER": "pb3", "SRCLK": srclk, "RCLK": "pb0",
        "SRCLR": "pd2", "OE": "pd3", "QHp": qhp,
    });
    for (pin, net) in ["QA", "QB", "QC", "QD", "QE", "QF", "QG", "QH"]
        .iter()
        .zip(OUTPUTS)
    {
        pins[*pin] = format!("{prefix}{net}").into();
    }
    serde_json::json!({
        "name": name, "kind": "hc595", "pins": pins,
        "output": stage, "serial_output": stage,
        "input_threshold": { "low": fraction(0.3, 0.5), "high": fraction(0.7, 0.5) },
        "ratings": {
            "pin_current": null, "supply_current": null,
            "input_margin": value(0.5, "V"), "output_margin": value(0.5, "V"),
            "supply_min": value(2.0, "V"),
        },
    })
    .to_string()
}

/// A 74HC595, [`hc595_part`] named `sr`, the chip running [`HC595`], with each output pulled
/// to 2.5 V through 10 kohm, so an output that is off reads apart from a low one. `parts` and
/// `nets` are added.
fn hc595(vcc: &str, srclk: &str, qhp: &str, nets: &[&str], parts: &[String]) -> Netlist {
    let mut all = vec![
        hc595_part("sr", vcc, srclk, qhp, ""),
        source("vhalf", "half", 2.5),
    ];
    for net in OUTPUTS {
        all.push(resistor(&format!("r{net}"), net, "half", 10e3));
    }
    all.extend_from_slice(parts);
    let mut named = vec!["half", qhp];
    named.extend(OUTPUTS);
    named.extend_from_slice(nets);
    let mut netlist = stepped_board(HC595_STOP, US, &named, &all, rated_atmega_on("vcc", HC595));
    wire(&mut netlist, &[], &[]);
    netlist
}

/// Each output's volts every microsecond, and the run's warnings and trace.
fn outputs(netlist: &Netlist) -> (Vec<Vec<f64>>, Vec<Diagnostic>, Trace) {
    let run = finish(netlist, HC595_STOP, &[]);
    let at = |rows: &[(u64, f64)], ps: u64| {
        let k = rows.partition_point(|&(t, _)| t <= ps);
        rows[k.saturating_sub(1)].1
    };
    let levels = (OUTPUTS.iter())
        .map(|net| {
            let rows = volts(&run.trace, net);
            (1..HC595_STOP / US).map(|k| at(&rows, k * US)).collect()
        })
        .collect();
    (levels, run.diagnostics, run.trace)
}

/// The register at the end: 0x0F sent least significant bit first, so `QE` to `QH` high.
fn ends_on_0x0f(levels: &[Vec<f64>]) -> bool {
    (levels.iter().enumerate()).all(|(k, rows)| {
        let last = *rows.last().unwrap();
        if k >= 4 { last > 4.5 } else { last < 0.5 }
    })
}

/// A 74HC595 takes the sketch's bits as records and drives its outputs as on the edges, through
/// a register its `SRCLR` pulse clears, bits shifted while `SRCLR` holds low, a latch while `OE`
/// holds the outputs off, and a byte sent least significant bit first.
#[test]
fn a_74hc595_takes_the_bits_its_edges_take() {
    let (records, diagnostics, trace) = outputs(&hc595("vcc", "pb4", "qhp", &[], &[]));
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert!(ran_as_records(&trace, "PB4"));
    assert!(ends_on_0x0f(&records));
    let parts = [capacitor("cclk", "pb4", 1e-18)];
    let (edges, _, trace) = outputs(&hc595("vcc", "pb4", "qhp", &[], &parts));
    assert!(!ran_as_records(&trace, "PB4"));
    for (net, (a, b)) in OUTPUTS.iter().zip(records.iter().zip(&edges)) {
        for (k, (a, b)) in a.iter().zip(b).enumerate() {
            assert!(
                (a - b).abs() < 1e-3,
                "{net} at {} us: {a} V, {b} V on edges",
                k + 1
            );
        }
    }
    // 0xA5 shows once the first latch lands, and `OE` high turns the outputs off at the fourth.
    let qa = &records[0];
    assert!(qa.iter().any(|&v| v > 4.5) && qa.iter().any(|&v| (v - 2.5).abs() < 0.1));
}

/// A bus the records might not give the edges' answer on keeps its edges, and the register
/// ends as the sketch left it: a capacitor on the clock, a `QHp` that reaches another part, an
/// LED the maker wires on the data line, a register on a supply of its own, and a data line
/// that a second register on another clock reads too.
#[test]
fn a_bus_that_might_read_otherwise_keeps_its_edges() {
    let cases: [(&str, Netlist); 5] = [
        (
            "capacitor",
            hc595("vcc", "pb4", "qhp", &[], &[capacitor("cclk", "pb4", 1e-12)]),
        ),
        (
            "QHp",
            hc595(
                "vcc",
                "pb4",
                "qhp",
                &[],
                &[resistor("rq", "qhp", "gnd", 100e3)],
            ),
        ),
        (
            "LED on data",
            hc595(
                "vcc",
                "pb4",
                "qhp",
                &["d"],
                &[resistor("rd", "pb3", "d", 1000.0), led("ledd", "d", "gnd")],
            ),
        ),
        (
            "own supply",
            hc595("v2", "pb4", "qhp", &["v2"], &[source("vs2", "v2", 5.0)]),
        ),
        (
            "shared data",
            hc595(
                "vcc",
                "pb4",
                "qhp",
                &[
                    "qhp2", "b_qa", "b_qb", "b_qc", "b_qd", "b_qe", "b_qf", "b_qg", "b_qh",
                ],
                &[hc595_part("sr2", "vcc", "pd4", "qhp2", "b_")],
            ),
        ),
    ];
    for (label, netlist) in cases {
        let (levels, _, trace) = outputs(&netlist);
        assert!(!ran_as_records(&trace, "PB4"), "{label}");
        assert!(ends_on_0x0f(&levels), "{label}");
    }
}
