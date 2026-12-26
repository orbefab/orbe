//! A part whose supply or ground runs through a push button, on a Nano fed over USB. Open, the
//! button leaks through 100 Mohm, so all that sets the part's supply is its own law, which is
//! flat while the part is off and flat again once it is on.

use orbe_engine::name::Ref;
use orbe_engine::netlist;
use serde_json::{Value, json};

const US: u64 = 1_000_000;
/// Ticks at which the button closes, opens and closes again, each with a bounce.
const EDGES: [u64; 9] = [20, 21, 22, 120, 121, 122, 220, 221, 222];
/// Just before each press and release, and at the end.
const OFF_ON_OFF_ON: [u64; 4] = [19, 119, 219, 319];

fn val(value: f64, unit: &str) -> Value {
    json!({ "value": value, "unit": unit })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    High,
    Low,
}

/// `net`'s voltage over the board's ground with the button open, closed, open and closed.
/// `part` stands between `vcc` and `ret`, and the button is on `side` of it. The board is a
/// Nano's 5 V rail: USB through its Schottky diode, and its own regulator with nothing on VIN.
fn read(side: Side, mut part: Value, others: &[Value], net: &str, tick_ps: u64) -> [f64; 4] {
    let (from, to) = match side {
        Side::High => ("five", "vcc"),
        Side::Low => ("ret", "gnd"),
    };
    let wire = |net: &str| match (side, net) {
        (Side::High, "ret") => json!("gnd"),
        (Side::Low, "vcc") => json!("five"),
        (_, net) => json!(net),
    };
    for pin in part["pins"].as_object_mut().unwrap().values_mut() {
        *pin = wire(pin.as_str().unwrap());
    }
    let events: Vec<Value> = (EDGES.iter().enumerate())
        .map(|(n, tick)| {
            let state = if n % 2 == 0 { "closed" } else { "open" };
            json!({ "t_ps": tick * tick_ps, "state": state })
        })
        .collect();
    let mut parts = vec![
        json!({
            "name": "usb", "kind": "voltage_source",
            "pins": { "p": "usb", "n": "gnd" }, "voltage": val(5.0, "V"),
        }),
        json!({
            "name": "d1", "kind": "diode", "pins": { "anode": "usb", "cathode": "five" },
            "saturation_current": val(2.1308e-6, "A"),
            "emission_coefficient": val(0.97642, "1"),
            "series_resistance": val(0.091562, "ohm"),
            "ratings": { "current": null, "power": null },
        }),
        json!({
            "name": "reg", "kind": "linear_regulator",
            "pins": { "in": "vin", "out": "five", "gnd": "gnd" },
            "output_voltage": val(5.0, "V"), "line_regulation": val(4.761904761904762e-5, "1"),
            "output_resistance": val(0.00625, "ohm"), "dropout_voltage": val(1.0992, "V"),
            "dropout_resistance": val(0.001, "ohm"), "current_limit": val(1.1, "A"),
            "quiescent_current": val(0.005, "A"), "ground_current_ratio": val(0.0, "1"),
            "ratings": { "current": null, "power": null },
        }),
        json!({
            "name": "k", "kind": "switch", "pins": { "a": from, "b": to },
            "on_resistance": val(0.1, "ohm"), "off_resistance": val(1e8, "ohm"),
            "initial": "open", "events": events, "bounce": null,
        }),
        part,
    ];
    parts.extend_from_slice(others);
    let nets: std::collections::BTreeSet<&str> = (parts.iter())
        .flat_map(|part| part["pins"].as_object().unwrap().values())
        .map(|net| net.as_str().unwrap())
        .collect();
    let doc = json!({
        "version": 1, "seed": 0,
        "analysis": { "transient": {
            "stop_ps": 319 * tick_ps, "max_step_ps": 10 * tick_ps, "grid_ps": tick_ps,
        } },
        "ground": "gnd", "nets": nets, "parts": parts,
    });
    let results = orbe_engine::simulate(&netlist::parse(doc.to_string().as_bytes()).unwrap());
    let stopped: Vec<_> = (results.diagnostics().iter())
        .filter(|found| found.code().starts_with("solver.") || found.code() == "chip.unsettled")
        .collect();
    assert!(stopped.is_empty(), "{side:?}: {stopped:?}");
    let trace = results.trace().unwrap();
    let net: Ref = format!("#net.{net}").parse().unwrap();
    let column = trace.columns().iter().position(|name| *name == net);
    let volts = trace.column(column.unwrap());
    OFF_ON_OFF_ON.map(|tick| {
        let row = (trace.time().iter()).position(|at| at.as_ps() == tick * tick_ps);
        volts[row.unwrap()]
    })
}

fn near(got: f64, want: f64, within: f64) -> bool {
    (got - want).abs() <= within
}

/// A TMP36 at 24 C, whose output is 0.74 V over its own ground pin.
#[test]
fn a_sensor_with_its_supply_or_ground_switched_reads_once_pressed() {
    let sensor = json!({
        "name": "u1", "kind": "analog_temp_sensor",
        "pins": { "vs": "vcc", "vout": "out", "gnd": "ret" },
        "output_voltage": val(0.74, "V"), "output_resistance": val(60.0, "ohm"),
        "quiescent_current": val(5e-5, "A"),
    });
    for side in [Side::High, Side::Low] {
        let [off, on, off_again, on_again] = read(side, sensor.clone(), &[], "out", US);
        for on in [on, on_again] {
            assert!(near(on, 0.74, 1e-3), "{side:?}: {on} V pressed");
        }
        // With its ground cut the whole sensor rises to the rail.
        for off in [off, off_again] {
            let rests = if side == Side::High {
                off < 0.01
            } else {
                off > 4.0
            };
            assert!(rests, "{side:?}: {off} V let go");
        }
    }
}

/// [`amplifier`] with the values of `parts/lmv358-msop8`, whose output rests within 51 mV of
/// `ret` and 2.5 mV of `vcc`.
fn rail_to_rail(in_p: &str, in_n: &str) -> Value {
    let mut part = amplifier(in_p, in_n);
    for (field, value) in [
        ("gain_bandwidth", val(1e6, "Hz")),
        ("slew_rate", val(1e6, "V/s")),
        ("input_bias_current", val(1.5e-8, "A")),
        ("swing_high", val(0.0025, "V")),
        ("swing_low", val(0.051, "V")),
        ("supply_current", val(1.05e-4, "A")),
        ("input_headroom", val(0.8, "V")),
        ("inputs_in_range", json!("both")),
    ] {
        part[field] = value;
    }
    part
}

/// One LM358 amplifier with the values of `parts/lm358-dip8`.
fn amplifier(in_p: &str, in_n: &str) -> Value {
    json!({
        "name": "u1", "kind": "op_amp",
        "pins": { "in_p": in_p, "in_n": in_n, "out": "out", "vcc": "vcc", "gnd": "ret" },
        "gain_bandwidth": val(7e5, "Hz"), "slew_rate": val(3e5, "V/s"),
        "open_loop_gain": val(1e5, "1"), "input_bias_current": val(2e-8, "A"),
        "swing_high": val(1.21, "V"), "swing_low": val(0.005, "V"),
        "output_resistance": val(30.0, "ohm"), "short_circuit_current": val(0.04, "A"),
        "supply_current": val(3.5e-4, "A"), "input_headroom": val(1.5, "V"),
        "inputs_in_range": "one",
    })
}

/// Off, the output rests on the amplifier's own ground pin, and never under it.
#[test]
fn an_op_amp_with_its_supply_or_ground_switched_follows_once_pressed() {
    let input = json!({
        "name": "vin", "kind": "voltage_source",
        "pins": { "p": "in", "n": "gnd" }, "voltage": val(2.0, "V"),
    });
    for side in [Side::High, Side::Low] {
        let [off, on, off_again, on_again] = read(
            side,
            amplifier("in", "out"),
            std::slice::from_ref(&input),
            "out",
            US,
        );
        for on in [on, on_again] {
            assert!(near(on, 2.0, 2e-3), "{side:?}: {on} V pressed");
        }
        for off in [off, off_again] {
            let rests = if side == Side::High {
                off.abs() < 0.01
            } else {
                off > 4.0
            };
            assert!(rests, "{side:?}: {off} V let go");
        }
    }
}

/// The spare half of a dual op-amp is often left open, and its bias current then has nowhere to
/// go but the leakage of the net.
#[test]
fn an_op_amp_with_open_inputs_starts_and_stops_with_its_supply() {
    for side in [Side::High, Side::Low] {
        read(side, amplifier("p", "n"), &[], "out", US);
    }
}

/// A pulse of 600 us sends the horn 81 degrees off center, so it still turns when the ground opens
/// 100 ms after it closed. The Nano's chip draws 11 mA beside it.
#[test]
fn a_moving_servo_with_its_ground_switched_stops_and_starts() {
    let servo = json!({
        "name": "u1", "kind": "sg90",
        "pins": { "VCC": "vcc", "GND": "ret", "SIGNAL": "sig" },
        "input_threshold": { "low": val(0.3, "1"), "high": val(0.5, "1") },
    });
    let events: Vec<Value> = (0..16)
        .flat_map(|n| [(20_000 * n + 1_000, 5.0), (20_000 * n + 1_600, 0.0)])
        .map(|(us, volts)| json!({ "t_ps": us * US, "level": val(volts, "V") }))
        .collect();
    let pulses = json!({
        "name": "pulses", "kind": "voltage_source", "pins": { "p": "sig", "n": "gnd" },
        "voltage": { "kind": "steps", "initial": val(0.0, "V"), "events": events },
    });
    let chip = json!({
        "name": "mcu", "kind": "resistor", "pins": { "a": "five", "b": "gnd" },
        "resistance": val(440.0, "ohm"), "ratings": { "power": null },
    });
    let others = [pulses, chip];
    let [off, on, off_again, on_again] = read(Side::Low, servo, &others, "ret", 1_000 * US);
    for (off, on) in [(off, on), (off_again, on_again)] {
        assert!((4.0..5.0).contains(&off), "{off} V let go");
        assert!(near(on, 0.0, 0.05), "{on} V pressed");
    }
}

fn capacitor(name: &str, a: &str, b: &str) -> Value {
    json!({
        "name": name, "kind": "capacitor", "pins": { "a": a, "b": b },
        "capacitance": val(1e-7, "F"), "initial": null,
    })
}

/// A capacitor on the output charges through the supply, so an output that moved with an
/// unpowered supply would swing it.
#[test]
fn an_op_amp_with_a_capacitor_on_its_output_and_its_ground_switched_follows_once_pressed() {
    let others = [
        json!({
            "name": "vin", "kind": "voltage_source",
            "pins": { "p": "in", "n": "gnd" }, "voltage": val(2.0, "V"),
        }),
        capacitor("co", "out", "ret"),
    ];
    let part = rail_to_rail("in", "out");
    let [off, on, off_again, on_again] = read(Side::Low, part, &others, "out", 100 * US);
    for on in [on, on_again] {
        assert!(near(on, 2.0, 2e-3), "{on} V pressed");
    }
    for off in [off, off_again] {
        assert!(off > 4.0, "{off} V let go");
    }
}

/// A servo and an op-amp with an open input share a switched ground and a bypass capacitor. With
/// the button open the board feeds only leakage, and the servo lands a step of 1 ps, where the last
/// digit of the capacitor's voltage is 100 times the tolerance on that current.
#[test]
fn a_servo_and_an_op_amp_with_a_bypass_capacitor_start_with_their_ground_open() {
    let others = [
        json!({
            "name": "u2", "kind": "sg90",
            "pins": { "VCC": "five", "GND": "ret", "SIGNAL": "gnd" },
            "input_threshold": { "low": val(0.3, "1"), "high": val(0.5, "1") },
        }),
        capacitor("cb", "five", "ret"),
    ];
    let [off, on, off_again, on_again] =
        read(Side::Low, amplifier("in", "out"), &others, "ret", US);
    for (off, on) in [(off, on), (off_again, on_again)] {
        assert!(off > 3.0, "{off} V let go");
        assert!(near(on, 0.0, 0.05), "{on} V pressed");
    }
}
