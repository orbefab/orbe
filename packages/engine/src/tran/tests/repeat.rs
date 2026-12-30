//! A stop that brings the circuit back to a known state lands on its solution with no solve. The
//! run with those landings has every byte, record, edge, warning, picture and reading of the run
//! without them, whatever keeps them out. `spi_ask.S` starts an SD card and asks it one question
//! over and over on an ATmega328P with an LED on `SCK`, and reads a block every 64 questions.

use orbe_model::Time;
use serde_json::Value;

use super::active::{US, capacitor, resistor};
use super::avr::{FUSES, MHZ_16, atmega, stepped_board};
use super::fixtures::{open, transient};
use super::flow::into;
use super::inputs::set;
use super::session::{Rng, assert_same_folder, finish};
use super::spi_records::led;
use crate::name::Name;
use crate::netlist::{Contact, Netlist};
use crate::run_folder::{self, Results};
use crate::session::{BUDGET, Session, State};
use crate::timestamp::Timestamp;
use crate::trace::{ANALOG, ENVELOPE};

const SPI_ASK: &str = include_str!("../../../tests/firmware/spi_ask.hex");
const MS: u64 = 1_000_000_000;
const STOP: u64 = 32 * MS;
/// The card has been ready for 2 ms, and the sketch has read a block.
const READY: u64 = 24 * MS;

/// `kind` on the supply `vcc` with its chip select on `cs`.
fn card(name: &str, vcc: &str, cs: &str) -> String {
    format!(
        r#"{{ "name": "{name}", "kind": "sd_card",
          "pins": {{ "VCC": "{vcc}", "GND": "gnd", "CS": "{cs}", "SCLK": "pb5",
                    "DI": "pb3", "DO": "pb4" }},
          "output": {{ "high_drop": {{ "value": 0.0, "unit": "V" }},
                      "high_resistance": {{ "value": 50.0, "unit": "ohm" }},
                      "low_drop": {{ "value": 0.0, "unit": "V" }},
                      "low_resistance": {{ "value": 50.0, "unit": "ohm" }} }},
          "input_threshold": {{ "low": {{ "value": 0.25, "unit": "1" }},
                               "high": {{ "value": 0.625, "unit": "1" }} }},
          "ratings": {{ "supply_min": {{ "value": 2.7, "unit": "V" }},
                       "supply_voltage": {{ "value": 3.6, "unit": "V" }},
                       "rail_margin": {{ "value": 0.3, "unit": "V" }} }},
          "blocks": 1024 }}"#
    )
}

/// The voltage source `name` from `net` to ground.
fn source(name: &str, net: &str, voltage: &str) -> String {
    format!(
        r#"{{ "name": "{name}", "kind": "voltage_source", "pins": {{ "p": "{net}", "n": "gnd" }},
          "voltage": {voltage} }}"#
    )
}

const V3_3: &str = r#"{ "value": 3.3, "unit": "V" }"#;

/// The board on 3.3 V with nothing more.
fn plain() -> Netlist {
    board("pb2", V3_3, STOP, &[], &[])
}

/// The chip with the L LED, a button on `PD2`, a card on 3.3 V over 1 ohm with its `CS` on `cs`,
/// and `parts` on the nets `more` as well.
fn board(cs: &str, supply: &str, stop: u64, more: &[&str], parts: &[String]) -> Netlist {
    let mut nets = vec!["l", "v33", "vsd"];
    nets.extend_from_slice(more);
    let mut all = vec![
        source("v2", "v33", supply),
        resistor("rs", "v33", "vsd", 1.0),
        card("sd1", "vsd", cs),
        resistor("rl", "pb5", "l", 1000.0),
        led("ledl", "l", "gnd"),
        r#"{ "name": "sw1", "kind": "switch", "pins": { "a": "pd2", "b": "gnd" },
          "on_resistance": { "value": 0.1, "unit": "ohm" },
          "off_resistance": { "value": 1e9, "unit": "ohm" },
          "initial": "open", "events": [], "bounce": null }"#
            .to_string(),
    ];
    all.extend_from_slice(parts);
    let mcu = atmega("vcc", SPI_ASK, MHZ_16, FUSES);
    stepped_board(stop, stop.min(10 * MS), &nets, &all, mcu)
}

/// `netlist` run to its stop, with `on` a stop landing on a known state's solution, and `input`
/// called at [`READY`]. Returns what it wrote and how many stops landed so by then and in all.
fn run(netlist: &Netlist, on: bool, input: impl Fn(&mut Session)) -> (Results, [u64; 2]) {
    let mut session = open(netlist, Vec::new(), BUDGET);
    session.repeats.off = !on;
    session.advance_to(Time::from_ps(READY).min(transient(netlist).stop));
    input(&mut session);
    let early = session.repeats.count;
    session.advance_to(transient(netlist).stop);
    let count = session.repeats.count;
    (finish(session), [early, count])
}

/// Asserts that two runs wrote the same files, but for the last digits of what was solved: each
/// number of a warning the same to a part in a million, and each reading of the trace within a
/// millionth of its own size, or of 1.
fn assert_same_run(netlist: &Netlist, got: &Results, want: &Results) {
    let folder = |results| {
        let at = Timestamp::from_unix_seconds(0);
        run_folder::render(b"{}", Some(netlist), results, at)
    };
    let (a, b) = (folder(got), folder(want));
    for ((name, got), (other, want)) in a.files().zip(b.files()) {
        assert_eq!(name, other);
        match name {
            name if [ANALOG, ENVELOPE].iter().any(|file| name.ends_with(file)) => {
                let numbers = |bytes: &[u8]| -> Vec<f64> {
                    (bytes.as_chunks().0.iter().copied())
                        .map(f64::from_le_bytes)
                        .collect()
                };
                let (got, want) = (numbers(got), numbers(want));
                assert_eq!(got.len(), want.len(), "{name}");
                for (got, want) in got.iter().zip(&want) {
                    let off = (got - want).abs();
                    assert!(
                        off <= 1e-6 * want.abs().max(1.0),
                        "{name}: {got} and {want}"
                    );
                }
            }
            "diagnostics.json" | "observations.json" => {
                let parse = |bytes: &[u8]| serde_json::from_slice(bytes).unwrap();
                let (got, want): (Value, Value) = (parse(got), parse(want));
                if let Some((got, want)) = differs(&got, &want) {
                    panic!("{name}: {got:#}\nand {want:#}");
                }
            }
            _ => assert!(got == want, "{name} differs"),
        }
    }
}

/// Where two files say different things: a number that is no whole one is the same to a part in a
/// million. A peak whose top is a level the line came back to is at any one of those samples, as
/// the last digit of each has it, so its time is not compared.
fn differs<'a>(a: &'a Value, b: &'a Value) -> Option<(&'a Value, &'a Value)> {
    let same = match (a, b) {
        (Value::Number(x), Value::Number(y)) if x.is_f64() && y.is_f64() => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            (x - y).abs() <= 1e-6 * x.abs().max(y.abs())
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            return x.iter().zip(y).find_map(|(x, y)| differs(x, y));
        }
        (Value::Object(x), Value::Object(y)) if x.keys().eq(y.keys()) => {
            let kept = (x.iter().zip(y.values())).filter(|((key, _), _)| *key != "peak_ps");
            return { kept }.find_map(|((_, x), y)| differs(x, y));
        }
        _ => a == b,
    };
    (!same).then_some((a, b))
}

/// `netlist` both ways, which write the same. Returns the counts of the run that repeats.
fn both(netlist: &Netlist, input: impl Fn(&mut Session)) -> (Results, [u64; 2]) {
    let (got, count) = run(netlist, true, &input);
    let (want, none) = run(netlist, false, &input);
    assert_eq!(none, [0, 0]);
    assert_same_run(netlist, &got, &want);
    (got, count)
}

#[test]
fn a_question_asked_over_and_over_lands_without_a_solve_and_writes_the_same() {
    let netlist = plain();
    let (results, [early, all]) = both(&netlist, |_| {});
    assert!(
        early > 0 && all - early > 500,
        "{early} by 24 ms, {all} in all"
    );
    // The card draws 65 mA through 1 ohm while it reads a block.
    let trace = results.trace().unwrap();
    let vsd = (trace.columns().iter())
        .position(|column| column.to_string() == "#net.vsd")
        .unwrap();
    assert!(trace.column(vsd).iter().any(|&volts| volts < 3.24));
    // The 5 V highs pass the 3.3 V card's input rating, and the warnings say so both ways.
    assert!(!results.diagnostics().is_empty());
}

/// The same calls in small and large pieces, some of which end inside a transfer, write the same
/// bytes as one long call.
#[test]
fn a_run_in_pieces_repeats_as_one_in_a_single_call() {
    let netlist = plain();
    let (want, [_, count]) = run(&netlist, true, |_| {});
    for seed in [0x5eed_0101, 0x5eed_0102] {
        let mut session = open(&netlist, Vec::new(), BUDGET);
        let mut rng = Rng(seed);
        while let State::Running { now, next, .. } = &session.state {
            let (now, landing) = (now.as_ps(), next.at.as_ps());
            let to = match rng.below(6) {
                0 => landing,
                1 => landing - 1,
                2 => landing + 1,
                3 => now + 1 + rng.below(US),
                _ => now + 1 + rng.below(STOP / 160),
            };
            session.advance_to(Time::from_ps(to));
            assert!(session.probe().is_ok());
        }
        assert_eq!(session.repeats.count, count);
        assert_same_folder(b"{}", &netlist, &finish(session), &want);
    }
}

/// A press is an input from outside: every state is solved anew after it, and the sketch, which
/// reads the button at each question, toggles `PB0` from then on, which makes new states.
#[test]
fn a_press_between_two_questions_reads_the_same() {
    let netlist = plain();
    let press = |session: &mut Session| {
        let at = session.now().as_ps();
        session.apply(&set("sw1", at, Contact::Closed)).unwrap();
        assert!(session.repeats.known_states() <= 1, "a press forgets them");
    };
    let (_, [early, all]) = both(&netlist, press);
    assert!(early > 0 && all > early, "{early} by 24 ms, {all} in all");
}

/// What keeps every stop solved: a chip select that rises slowly, a supply that comes up over
/// the whole run, and one that ripples.
#[test]
fn a_slow_line_or_a_supply_that_moves_is_solved_at_every_stop() {
    let slow = [
        resistor("rcs", "pb2", "cs", 1000.0),
        capacitor("ccs", "cs", 4.7e-9),
    ];
    let volts = r#""initial": { "value": 3.0, "unit": "V" }"#;
    let charging = [capacitor("cv", "vsd", 47e-3).replace(r#""initial": null"#, volts)];
    let steps: Vec<String> = (1..56)
        .map(|k| {
            let volts = if k % 2 == 0 { 3.3 } else { 3.31 };
            let at = k * 53 * US;
            format!(r#"{{ "t_ps": {at}, "level": {{ "value": {volts}, "unit": "V" }} }}"#)
        })
        .collect();
    let ripple = format!(
        r#"{{ "kind": "steps", "initial": {{ "value": 3.3, "unit": "V" }}, "events": [{}] }}"#,
        steps.join(", ")
    );
    for (label, netlist) in [
        ("a slow line", board("cs", V3_3, 3 * MS, &["cs"], &slow)),
        (
            "a supply coming up",
            board("pb2", V3_3, 3 * MS, &[], &charging),
        ),
        (
            "a supply that steps",
            board("pb2", &ripple, 3 * MS, &[], &[]),
        ),
    ] {
        let (_, count) = both(&netlist, |_| {});
        assert_eq!(count, [0, 0], "{label}");
    }
}

/// Two cards on one chip select that both answer, and a chip select whose high reads as neither
/// level, write the same. So does a capacitor beside the card, which the block's draw charges and
/// discharges across the next stops.
#[test]
fn a_second_part_a_weak_line_and_what_a_capacitor_holds_write_the_same() {
    let second = [card("sd2", "vsd", "pb2")];
    let weak = [
        resistor("rt", "pb2", "cs", 10e3),
        resistor("rb", "cs", "gnd", 5e3),
    ];
    let charged = [capacitor("cd", "vsd", 1e-6)];
    for (label, netlist) in [
        ("a second card", board("pb2", V3_3, READY, &[], &second)),
        ("a weak line", board("cs", V3_3, READY, &["cs"], &weak)),
        ("a capacitor", board("pb2", V3_3, STOP, &[], &charged)),
    ] {
        let (_, [_, count]) = both(&netlist, |_| {});
        assert!(count > 0, "{label}");
    }
}

/// While `PD2` reads low each question toggles `PB0`, and the 100 ms line on it moves by less than
/// 5 nV between two questions, up in one and down in the next. It would move on in a state that
/// lasts, so no stop lands there without a solve.
#[test]
fn a_line_that_drifts_within_each_state_is_solved() {
    let slow = [
        resistor("rlow", "pd2", "gnd", 0.1),
        resistor("rtap", "pb0", "tap", 100e3),
        resistor("rgnd", "tap", "gnd", 0.5),
        resistor("rslow", "tap", "slow", 10e3),
        capacitor("cslow", "slow", 10e-6),
    ];
    let netlist = board("pb2", V3_3, STOP, &["tap", "slow"], &slow);
    let (_, [early, all]) = both(&netlist, |_| {});
    assert!(early > 0 && all == early, "{early} by 24 ms, {all} in all");
}

/// A follower of a wire's current reads the charge that passed the same both ways, and so do the
/// integrals and an LED's voltages.
#[test]
fn a_followed_current_reads_the_same() {
    let netlist = plain();
    let charge = |on: bool| {
        let mut session = open(&netlist, Vec::new(), BUDGET);
        session.repeats.off = !on;
        assert!(session.follow(&[into("ledl", "l"), into("sd1", "vsd")]));
        session.advance_to(Time::from_ps(READY + 123));
        assert_eq!(session.repeats.count > 0, on);
        let volts = session.lamp_volts(&Name::new("ledl").unwrap()).unwrap();
        let integrals = [session.probe().unwrap().integrals(), &volts].concat();
        (session.followed().unwrap(), integrals)
    };
    let ((got, all), (want, every)) = (charge(true), charge(false));
    for (got, want) in all.iter().zip(&every) {
        assert!(
            (got - want).abs() <= 1e-6 * want.abs() + 1e-6,
            "{got} and {want}"
        );
    }
    for (got, want) in got.sums.iter().zip(&want.sums) {
        let near = |got: f64, want: f64| (got - want).abs() <= 1e-6 * want.abs();
        assert!(near(got.integral, want.integral), "{got:?} and {want:?}");
        assert!(near(got.square, want.square), "{got:?} and {want:?}");
    }
}
