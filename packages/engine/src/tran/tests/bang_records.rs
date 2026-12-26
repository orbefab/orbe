//! A bus of shift registers a sketch drives by toggling two port pins, as `shiftOut` does,
//! takes the bits as records where its edges give the same answer, and keeps the edges where
//! they might not.

use orbe_model::Time;

use super::active::{US, capacitor, resistor, volts};
use super::avr::stepped_board;
use super::fixtures::open;
use super::max7219_records::{at_each_latch, edge_count, led, max7219_on, rated_atmega_on, source};
use crate::diagnostic::{Diagnostic, Group, UndrivenRule};
use crate::display::lit_count;
use crate::logic::Level;
use crate::name::{Name, Ref};
use crate::netlist::Netlist;
use crate::session::BUDGET;
use crate::trace::Trace;

const CHAIN: &str = include_str!("../../../tests/firmware/max7219_bang.hex");
const HC595: &str = include_str!("../../../tests/firmware/hc595_bang.hex");
const HC595_SPI: &str = include_str!("../../../tests/firmware/hc595_spi.hex");
const HC595_PULLUP: &str = include_str!("../../../tests/firmware/hc595_pullup.hex");
const HC595_IDLE_HIGH: &str = include_str!("../../../tests/firmware/hc595_idle_high.hex");
const HC595_NO_SER: &str = include_str!("../../../tests/firmware/hc595_no_ser.hex");
const HC595_LATE_SER: &str = include_str!("../../../tests/firmware/hc595_late_ser.hex");
const RESTART: &str = include_str!("../../../tests/firmware/hc595_restart.hex");
const LATE_DIN: &str = include_str!("../../../tests/firmware/max7219_late_din.hex");
const HC595_READBACK: &str = include_str!("../../../tests/firmware/hc595_readback.hex");

/// Long enough for [`CHAIN`]'s five frames.
const CHAIN_STOP: u64 = 200 * US;
/// Long enough for each of [`HC595`]'s steps and its wait, and for those of [`HC595_PULLUP`]
/// and [`HC595_IDLE_HIGH`].
const HC595_STOP: u64 = 400 * US;
/// Long enough for [`HC595_SPI`]'s eight bytes.
const HC595_SPI_STOP: u64 = 900 * US;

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
    hc595_running(HC595, HC595_STOP, vcc, srclk, qhp, nets, parts)
}

/// [`hc595`] with the chip running `firmware` to `stop`. `qhp` is a net of its own or one of the
/// chip's port pins, such as `pb4`.
fn hc595_running(
    firmware: &str,
    stop: u64,
    vcc: &str,
    srclk: &str,
    qhp: &str,
    nets: &[&str],
    parts: &[String],
) -> Netlist {
    let mcu = rated_atmega_on("vcc", firmware);
    hc595_on(mcu, stop, [vcc, srclk, qhp], nets, parts)
}

/// [`hc595_running`] on the chip `mcu`, with the register's supply, clock and `QHp` nets.
fn hc595_on(
    mcu: String,
    stop: u64,
    [vcc, srclk, qhp]: [&str; 3],
    nets: &[&str],
    parts: &[String],
) -> Netlist {
    let mut all = vec![
        hc595_part("sr", vcc, srclk, qhp, ""),
        source("vhalf", "half", 2.5),
    ];
    for net in OUTPUTS {
        all.push(resistor(&format!("r{net}"), net, "half", 10e3));
    }
    all.extend_from_slice(parts);
    let mut named = vec!["half"];
    named.extend((!qhp.starts_with('p')).then_some(qhp));
    named.extend(OUTPUTS);
    named.extend_from_slice(nets);
    let mut netlist = stepped_board(stop, US, &named, &all, mcu);
    wire(&mut netlist, &[], &[]);
    netlist
}

/// Each output's volts every microsecond, and the run's warnings and trace.
fn outputs(netlist: &Netlist) -> (Vec<Vec<f64>>, Vec<Diagnostic>, Trace) {
    outputs_to(netlist, HC595_STOP)
}

/// [`outputs`] of a run to `stop`.
fn outputs_to(netlist: &Netlist, stop: u64) -> (Vec<Vec<f64>>, Vec<Diagnostic>, Trace) {
    let run = finish(netlist, stop, &[]);
    let at = |rows: &[(u64, f64)], ps: u64| {
        let k = rows.partition_point(|&(t, _)| t <= ps);
        rows[k.saturating_sub(1)].1
    };
    let levels = (OUTPUTS.iter())
        .map(|net| {
            let rows = volts(&run.trace, net);
            (1..stop / US).map(|k| at(&rows, k * US)).collect()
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

/// `mcu` started from power-on, with the shortest start from reset, 1,038 cycles.
fn from_power_on(mcu: &str) -> serde_json::Value {
    let mut mcu: serde_json::Value = serde_json::from_str(mcu).unwrap();
    mcu["start"] = "power_on".into();
    mcu["fuses"]["low"] = 0xEE.into();
    mcu
}

/// The `net.undriven` warnings of [`hc595_on`] running `firmware` from power-on, with the clock
/// on `srclk`.
fn undriven_on(firmware: &str, srclk: &str, nets: &[&str], parts: &[String]) -> Vec<Diagnostic> {
    let mcu = from_power_on(&rated_atmega_on("vcc", firmware)).to_string();
    let netlist = hc595_on(mcu, HC595_STOP, ["vcc", srclk, "qhp"], nets, parts);
    undriven(outputs(&netlist).1)
}

fn undriven(mut warnings: Vec<Diagnostic>) -> Vec<Diagnostic> {
    warnings.retain(|warning| warning.code() == "net.undriven");
    warnings
}

/// A sketch that never makes `SER`'s pin an output clocks in the bits it leaves to nothing. The
/// ones it leaves to the pull-up are driven.
#[test]
fn a_shift_register_that_latches_bits_nothing_drove_warns_once() {
    let found = undriven_on(HC595_NO_SER, "pb4", &[], &[]);
    let [Diagnostic::NetUndriven(undriven)] = &found[..] else {
        panic!("{found:?}");
    };
    assert_eq!(undriven.rule, UndrivenRule::ClockedInput);
    assert_eq!(undriven.pin.to_string(), "#sr.pin.SER");
    assert_eq!(undriven.net.to_string(), "#net.pb3");
    assert_eq!(
        undriven.clock.as_ref().unwrap().to_string(),
        "#sr.pin.SRCLK"
    );
    assert_eq!(found[0].group(), Group::BuildProblem);

    // A resistor on the line drives it, and so does a sketch that sets its pins as outputs.
    let pull_down = resistor("rser", "pb3", "gnd", 10e3);
    assert_eq!(undriven_on(HC595_NO_SER, "pb4", &[], &[pull_down]), []);
    assert_eq!(undriven_on(HC595, "pb4", &[], &[]), []);
}

/// [`HC595_SPI`] with `MOSI` left an input: `ldi r16,0x2D` made `ldi r16,0x25`, its checksum 8 up.
fn spi_with_mosi_an_input() -> String {
    let changed = (HC595_SPI.replace("0CBD0DE2", "0CBD05E2")).replace("0DB507FF17", "0DB507FF1F");
    assert_ne!(changed, HC595_SPI);
    changed
}

/// The SPI hardware sends its bytes as records, from a pin the sketch left an input as from one
/// it drives.
#[test]
fn bytes_the_spi_hardware_sends_count_as_the_pins_edges_do() {
    let spi = spi_with_mosi_an_input();
    let found = undriven_on(&spi, "pb5", &[], &[]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].rule(), Some("clocked_input"));
    assert_eq!(undriven_on(HC595_SPI, "pb5", &[], &[]), []);
    let pull_down = resistor("rser", "pb3", "gnd", 10e3);
    assert_eq!(undriven_on(&spi, "pb5", &[], &[pull_down]), []);
}

/// Bits nothing drove that a driven byte pushes out, or that `SRCLR` clears, before the register
/// latches reach no output. The third time the sketch latches them.
#[test]
fn bits_nothing_drove_count_only_while_the_register_holds_them() {
    // A capacitor on the clock keeps its edges, so the same bits come the other way too.
    for parts in [vec![], vec![capacitor("cclk", "pb4", 1e-18)]] {
        let mcu = from_power_on(&rated_atmega_on("vcc", HC595_LATE_SER)).to_string();
        let netlist = hc595_on(mcu, HC595_STOP, ["vcc", "pb4", "qhp"], &[], &parts);
        let run = finish(&netlist, HC595_STOP, &[]);
        let latches = rises_of(&run.trace, "PB0");
        assert_eq!(latches.len(), 3, "{latches:?}");
        let found = undriven(run.diagnostics);
        let [warning] = &found[..] else {
            panic!("{found:?}");
        };
        let at = warning.at().unwrap().as_ps();
        assert!(
            (latches[1]..latches[2]).contains(&at),
            "{at} ps against latches at {latches:?}"
        );
    }
}

const MS: u64 = 1_000_000_000;

/// The `net.undriven` warnings of [`RESTART`] with `RESET` low from `press` to `release`, on a
/// chip with Optiboot or none. `again` has the sketch leave the data pin an input after the reset.
/// `lost` has it do so before the reset, for a byte it sends with its SPI hardware and never
/// latches, into a MAX7219 in place of the 74HC595.
fn undriven_over_a_reset(
    optiboot: bool,
    [again, lost]: [bool; 2],
    [press, release]: [u64; 2],
    parts: &[String],
) -> Vec<Diagnostic> {
    let mut mcu = from_power_on(&rated_atmega_on("vcc", RESTART));
    if optiboot {
        mcu["bootloader"] = "optiboot".into();
        mcu["fuses"]["high"] = 0xDE.into();
    }
    let rail = |high: bool| if high { "vcc" } else { "gnd" };
    let register = match lost {
        true => max7219_on("m0", "vcc", "pb5", "pb3", "out").to_vec(),
        false => vec![hc595_part("sr", "vcc", "pb5", "qhp", "")],
    };
    let mut all = vec![
        resistor("rsrclr", "pd2", "vcc", 10e3),
        resistor("roe", "pd3", "gnd", 10e3),
        resistor("ragain", "pb1", rail(again), 10e3),
        resistor("rlost", "pb4", rail(lost), 10e3),
        serde_json::json!({
            "name": "reset", "kind": "switch", "pins": { "a": "pc6", "b": "gnd" },
            "on_resistance": { "value": 0.1, "unit": "ohm" },
            "off_resistance": { "value": 1e9, "unit": "ohm" },
            "initial": "open", "bounce": null,
            "events": [
                { "t_ps": press, "state": "closed" },
                { "t_ps": release, "state": "open" },
            ],
        })
        .to_string(),
    ];
    all.extend(register);
    all.extend_from_slice(parts);
    // Optiboot's wait takes 1.4 s, and its 1 s watchdog ends it.
    let stop = release + if optiboot { 1_500 * MS } else { 5 * MS };
    let mut nets = vec!["out", "m0_iset"];
    if !lost {
        nets = vec!["qhp"];
        nets.extend(OUTPUTS);
    }
    let mut netlist = stepped_board(stop, MS, &nets, &all, mcu.to_string());
    wire(&mut netlist, &[], &[]);
    let run = finish(&netlist, stop, &[]);
    // Each run that latches does so twice.
    let latches = rises_of(&run.trace, "PB0");
    let before = latches.iter().filter(|&&at| at < release).count();
    let want = if lost { (0, 2) } else { (2, 2) };
    assert_eq!((before, latches.len() - before), want, "{latches:?}");
    let blinks = rises_of(&run.trace, "PB5");
    let blinked = blinks.iter().any(|&at| at > release + 50 * MS);
    assert_eq!(blinked, optiboot, "{blinks:?}");
    undriven(run.diagnostics)
}

/// Optiboot blinks `PB5` after a reset from `RESET`, which clocks a `SER` nothing drives yet, and
/// the sketch then latches once before it shifts, as LedControl does. Nothing is wrong with the
/// circuit, and it reads as it does at power-on. A sketch that then leaves `SER` to nothing warns.
#[test]
fn a_bootloaders_blinks_after_a_reset_are_not_the_sketchs_and_its_own_bits_are() {
    for optiboot in [true, false] {
        for parts in [vec![], vec![capacitor("cclk", "pb5", 1e-18)]] {
            let over =
                |firmware| undriven_over_a_reset(optiboot, firmware, [5 * MS, 8 * MS], &parts);
            assert_eq!(over([false, false]), [], "optiboot {optiboot}, {parts:?}");
            let found = over([true, false]);
            let [Diagnostic::NetUndriven(warning)] = &found[..] else {
                panic!("optiboot {optiboot}, {parts:?}: {found:?}");
            };
            assert_eq!(warning.rule, UndrivenRule::ClockedInput);
            assert_eq!(warning.pin.to_string(), "#sr.pin.SER");
            // Its own bits, past the blinks.
            let wait = if optiboot { 1_000 * MS } else { 0 };
            assert!(warning.at.as_ps() > 8 * MS + wait, "{warning:?}");
        }
    }
}

/// A byte the sketch sent from a data pin nothing drove stays in the register through a reset,
/// and the first latch after it acts on it, whether it came on the edges or as a record the
/// reset cut.
#[test]
fn bits_a_sketch_sent_before_a_reset_still_count_after_it() {
    for parts in [vec![], vec![capacitor("cclk", "pb5", 1e-18)]] {
        // Inside the 1 ms a record waits for more bits.
        let press = 500 * US;
        let records = parts.is_empty();
        let found = undriven_over_a_reset(false, [false, true], [press, 3 * MS], &parts);
        let [Diagnostic::NetUndriven(warning)] = &found[..] else {
            panic!("{parts:?}: {found:?}");
        };
        let at = warning.at.as_ps();
        assert!(at < press + US && (at >= press) == records, "{warning:?}");
    }
}

/// When the pin `pin` of the chip rose.
fn rises_of(trace: &Trace, pin: &str) -> Vec<u64> {
    let logic = trace.logic().unwrap();
    let signal: Ref = format!("#u1.logic.{pin}").parse().unwrap();
    let index = logic.signals().iter().position(|s| *s == signal).unwrap();
    (logic.changes().iter())
        .filter(|change| change.signal == index && change.level == Level::High)
        .map(|change| change.at.as_ps())
        .collect()
}

/// A MAX7219 does not read the top four bits of a word, so only the second word, whose fifth bit
/// comes from a pin nothing drives, counts.
#[test]
fn a_max7219_counts_only_the_bits_it_reads() {
    for parts in [vec![], vec![capacitor("cclk", "pb0", 1e-18)]] {
        let mut all = max7219_on("m0", "vcc", "pb0", "pb1", "out").to_vec();
        all.extend(parts);
        let mcu = from_power_on(&rated_atmega_on("vcc", LATE_DIN)).to_string();
        let mut netlist = stepped_board(HC595_STOP, US, &["out", "m0_iset"], &all, mcu);
        wire(&mut netlist, &[], &[]);
        let run = finish(&netlist, HC595_STOP, &[]);
        let latches = rises_of(&run.trace, "PB2");
        assert_eq!(latches.len(), 2, "{latches:?}");
        let found = undriven(run.diagnostics);
        let [Diagnostic::NetUndriven(warning)] = &found[..] else {
            panic!("{found:?}");
        };
        assert_eq!(warning.pin.to_string(), "#m0.pin.DIN");
        assert!((latches[0]..latches[1]).contains(&warning.at.as_ps()));
    }
}

/// Another chip that has no power runs no sketch, and drives nothing here.
#[test]
fn a_chip_that_is_off_does_not_hide_the_bits_another_clocks() {
    let mut other: serde_json::Value =
        serde_json::from_str(&rated_atmega_on("off", HC595)).unwrap();
    other["name"] = "u2".into();
    let mut nets = vec!["off".to_string()];
    for net in other["pins"].as_object_mut().unwrap().values_mut() {
        let name = net.as_str().unwrap();
        if name != "off" && name != "gnd" {
            let own = format!("u2_{name}");
            nets.push(own.clone());
            *net = own.into();
        }
    }
    let nets: Vec<&str> = nets.iter().map(String::as_str).collect();
    let parts = [other.to_string(), resistor("roff", "off", "gnd", 10e3)];
    let found = undriven_on(HC595_NO_SER, "pb4", &nets, &parts);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].rule(), Some("clocked_input"));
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

/// Each output of `levels` the same within 1 mV as in `edges`, every microsecond.
fn same_outputs(levels: &[Vec<f64>], edges: &[Vec<f64>]) {
    for (net, (a, b)) in OUTPUTS.iter().zip(levels.iter().zip(edges)) {
        for (k, (a, b)) in a.iter().zip(b).enumerate() {
            assert!(
                (a - b).abs() < 1e-3,
                "{net} at {} us: {a} V, {b} V on edges",
                k + 1
            );
        }
    }
}

/// The register's value at each microsecond of `levels`, an output above 4.5 V a 1.
fn register(levels: &[Vec<f64>]) -> Vec<u8> {
    (0..levels[0].len())
        .map(|k| {
            (levels.iter().enumerate())
                .filter(|(_, rows)| rows[k] > 4.5)
                .fold(0, |acc, (bit, _)| acc | 1 << bit)
        })
        .collect()
}

/// A 74HC595 on the SPI hardware's `SCK` and `MOSI`, which `SPI.transfer` drives, runs on its
/// edges, and none of its lines says it runs as records, before the module starts or after.
#[test]
fn a_74hc595_on_the_spi_hardware_runs_on_its_edges_and_says_so() {
    let netlist = hc595_running(HC595_SPI, HC595_SPI_STOP, "vcc", "pb5", "qhp", &[], &[]);
    let mut session = open(&netlist, Vec::new(), BUDGET);
    for until in [0, 5 * US, 200 * US, HC595_SPI_STOP] {
        session.advance_to(Time::from_ps(until));
        assert!(!session.bang_records_now(), "at {until} ps");
        for name in [
            "#u1.logic.PB5",
            "#u1.logic.PB3",
            "#sr.logic.SRCLK",
            "#sr.logic.SER",
        ] {
            let signal: Ref = name.parse().unwrap();
            let index = session.signals().iter().position(|s| *s == signal).unwrap();
            assert_eq!(session.runs_as_records(index), None, "{name} at {until} ps");
        }
    }
    assert!(!session.sent_bang_records());
    let (levels, diagnostics, trace) = outputs_to(&netlist, HC595_SPI_STOP);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    // At least eight bytes of eight clocks each.
    assert!(edge_count(&trace, "u1", "PB5") >= 128);
    let shown = register(&levels);
    let mut walked: Vec<u8> = shown.iter().copied().filter(|&v| v != 0).collect();
    walked.dedup();
    assert_eq!(
        walked[..8],
        [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80]
    );
}

/// The `net.slow_edge` each run gives, by net and time.
fn slow_edges(diagnostics: &[Diagnostic]) -> Vec<(String, Time, f64)> {
    (diagnostics.iter())
        .filter_map(|d| match d {
            Diagnostic::NetSlowEdge(edge) => Some((edge.net.to_string(), edge.at, edge.limit)),
            _ => None,
        })
        .collect()
}

/// A sketch that turns the data pin into an input with its pull-up between bytes gives the
/// line a slow rise, which the edge check judges against the clock's shortest gap. The records
/// carry that gap, so the run warns as on the edges, on the same net at the same time.
#[test]
fn a_data_line_a_pull_up_lifts_warns_against_the_clock_the_records_carry() {
    // 20 pF of wiring on the data line, which its driven stage settles within the rules.
    let run = |parts: &[String]| {
        let mut netlist = hc595_running(HC595_PULLUP, HC595_STOP, "vcc", "pb4", "qhp", &[], parts);
        let (data, _) = (netlist.nets())
            .find(|(_, name)| name.as_str() == "pb3")
            .unwrap();
        netlist.set_wiring(data, 20e-12);
        netlist
    };
    let (levels, diagnostics, trace) = outputs(&run(&[]));
    assert!(ran_as_records(&trace, "PB4"));
    let (on_edges, edge_diagnostics, trace) = outputs(&run(&[capacitor("cclk", "pb4", 1e-18)]));
    assert!(!ran_as_records(&trace, "PB4"));
    same_outputs(&levels, &on_edges);
    let [(net, at, limit)] = &slow_edges(&diagnostics)[..] else {
        panic!("one slow edge: {diagnostics:?}");
    };
    let [(edge_net, edge_at, edge_limit)] = &slow_edges(&edge_diagnostics)[..] else {
        panic!("one slow edge on the edges: {edge_diagnostics:?}");
    };
    assert_eq!((net, at), (edge_net, edge_at));
    assert!(net.contains("pb3"), "{net}");
    // A quarter of the two cycles between the clock's moves, within the time each edge takes
    // to cross on the edges.
    assert!(
        (limit - edge_limit).abs() < 0.02 * edge_limit,
        "{limit} s, {edge_limit} s"
    );
}

/// A clock set high after its pin becomes an output, as `digitalWrite` after `pinMode` does,
/// idles high. The run shows the host that level at the next drive change, and the part shifts
/// that rise's bit once. Turned into an input at that idle level and back into an output, the
/// clock runs on, and the outputs follow the edges throughout.
#[test]
fn a_clock_that_idles_high_after_it_became_an_output_reads_as_its_edges() {
    let records = hc595_running(HC595_IDLE_HIGH, HC595_STOP, "vcc", "pb4", "qhp", &[], &[]);
    let (levels, diagnostics, trace) = outputs(&records);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert!(
        edge_count(&trace, "u1", "PB4") < 8,
        "the bus ran on its edges"
    );
    let parts = [capacitor("cclk", "pb4", 1e-18)];
    let edges = hc595_running(
        HC595_IDLE_HIGH,
        HC595_STOP,
        "vcc",
        "pb4",
        "qhp",
        &[],
        &parts,
    );
    let (on_edges, _, trace) = outputs(&edges);
    assert!(edge_count(&trace, "u1", "PB4") > 16);
    same_outputs(&levels, &on_edges);
    let mut shown = register(&levels);
    shown.dedup();
    assert_eq!(shown, [0x00, 0x01, 0xA5, 0x4B, 0x0F]);
}

/// A 74HC595 gives each byte back on `QH'` while the next one shifts in. `QH'` answers a clock
/// rise 17 ns after it, less than a cycle. Modes 0 and 3 sample on the rise, before the answer,
/// so 0xC1 and 0x35 come back whole. Modes 1 and 2 sample on the fall, after it, so they read
/// from bit 6 on. The last bit of mode 1 is then bit 7 of the next byte sent, 0 both times. In
/// mode 2 `MOSI` moves to the next bit on the rise that shifts it in, so the register holds bit 0
/// twice, which is 1 both times. An unused diode on the clock is a part no fast path takes.
#[test]
fn hardware_spi_reads_a_74hc595_back_in_every_mode() {
    let diode = serde_json::json!({
        "name": "d1", "kind": "diode", "pins": { "anode": "gnd", "cathode": "pb5" },
        "saturation_current": { "value": 1e-14, "unit": "A" },
        "emission_coefficient": { "value": 1.0, "unit": "1" },
        "series_resistance": { "value": 1.0, "unit": "ohm" },
        "ratings": { "current": null, "power": null },
    });
    for parts in [vec![], vec![diode.to_string()]] {
        let netlist = hc595_running(HC595_READBACK, 600 * US, "vcc", "pb5", "pb4", &[], &parts);
        let mut session = open(&netlist, Vec::new(), BUDGET);
        session.advance_to(Time::from_ps(600 * US));
        let (bytes, _) = (session.serial_since(Default::default())).expect("no byte was dropped");
        let read: Vec<u8> = bytes.iter().map(|byte| byte.byte).collect();
        assert_eq!(
            read,
            [0xC1, 0x35, 0x82, 0x6A, 0x83, 0x6B, 0xC1, 0x35],
            "modes 0 to 3, with {} parts more",
            parts.len()
        );
    }
}
