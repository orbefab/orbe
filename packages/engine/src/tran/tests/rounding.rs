//! The debug check of a solve Newton stopped at, on two boards that hold each other through
//! `leak` ohm alone, where rounding moves one board against the other.

use super::active::{US, resistor, stepped};
use super::max7219_records::source;
use crate::mna::Solver;
use crate::newton::{Circuit, Conditions, History, Iterate, debug_check_settled};
use crate::power_on;

/// Each board is 5 V behind a diode onto 12 ohm. The second one's nets start with `two_`, its
/// ground too.
fn boards(leak: f64) -> Circuit {
    let value = |v: f64, unit: &str| serde_json::json!({ "value": v, "unit": unit });
    let mut parts = vec![resistor("leak", "gnd", "two_gnd", leak)];
    for (board, gnd) in [("one_", "gnd"), ("two_", "two_gnd")] {
        let [usb, vcc] = ["usb", "vcc"].map(|net| format!("{board}{net}"));
        let supply = source(&format!("{board}v1"), &usb, 5.0);
        parts.push(supply.replace(r#""n": "gnd""#, &format!(r#""n": "{gnd}""#)));
        let diode = serde_json::json!({
            "name": format!("{board}d1"), "kind": "diode",
            "pins": { "anode": usb, "cathode": vcc },
            "saturation_current": value(2.1308e-6, "A"),
            "emission_coefficient": value(0.97642, "1"),
            "series_resistance": value(0.091562, "ohm"),
            "ratings": { "current": null, "power": null },
        });
        parts.push(diode.to_string());
        parts.push(resistor(&format!("{board}load"), &vcc, gnd, 12.0));
    }
    let nets = ["one_usb", "one_vcc", "two_usb", "two_vcc", "two_gnd"];
    Circuit::new(stepped(US, US, &nets, &parts)).unwrap()
}

/// Checks the start the boards settle at, with `wrong` volts added to each net its name gives
/// them for.
fn check(leak: f64, wrong: impl Fn(&str) -> f64) {
    let circuit = boards(leak);
    let mut solver = Solver::new(&circuit.layout);
    let start = power_on::settle(&circuit, &mut solver, &[], History::Start).unwrap();
    let mut volts = start.iterate.solution.components().to_vec();
    for (row, volts) in volts.iter_mut().enumerate() {
        *volts += wrong(&circuit.layout.describe(&circuit.netlist, row).to_string());
    }
    let settled = Iterate {
        solution: volts.into(),
        junctions: start.iterate.junctions,
    };
    let conditions = Conditions {
        history: History::Start,
        ..Conditions::NOMINAL
    };
    debug_check_settled(&circuit, &solver, &conditions, &settled);
}

/// The whole second board, `volts` from where it settled.
fn board_moved(volts: f64) -> impl Fn(&str) -> f64 {
    move |net| {
        if net.starts_with("#net.two_") {
            volts
        } else {
            0.0
        }
    }
}

/// 0.36 A runs in each board, and 1e-16 of it, over what leaks between them, is what rounding
/// moves one against the other. Through 1 Gohm that is under a microvolt, and through 1 Tohm,
/// beside the 1 pS each net has to ground, about 100 uV.
#[test]
fn a_board_only_leakage_holds_may_move_as_far_as_rounding_moves_it() {
    for leak in [1.0, 1e6, 1e9, 1e12] {
        check(leak, |_| 0.0);
    }
    check(1e12, board_moved(1e-5));
}

#[test]
#[should_panic(expected = "debug check: skipped Newton iteration moved #net.two_")]
fn a_board_moved_further_than_rounding_moves_it_trips_the_check() {
    check(1e12, board_moved(0.1));
}

#[test]
#[should_panic(expected = "debug check: skipped Newton iteration moved #net.two_")]
fn a_board_a_real_leak_holds_trips_the_check_sooner() {
    check(1e6, board_moved(1e-5));
}

/// What holds inside a board is its own parts, however little holds the board.
#[test]
#[should_panic(expected = "debug check: skipped Newton iteration")]
fn a_wrong_net_inside_a_board_nothing_holds_trips_the_check() {
    check(1e12, |net| if net == "#net.two_vcc" { 0.01 } else { 0.0 });
}
