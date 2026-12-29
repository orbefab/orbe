//! An AXP2101 power chip that feeds an ESP32-S3, wired as on Waveshare's
//! ESP32-S3-Touch-AMOLED-1.75C, with a program of
//! `packages/engine/tests/firmware/esp32s3/arduino/stock` on the XPowersLib that comes with that
//! board. Each test reads what a person at the serial monitor sees as they plug a cable, connect a
//! battery and press PWR.

use orbe_engine::blob::Blobs;
use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::name::{Name, Ref};
use orbe_engine::netlist::Contact;
use orbe_engine::timestamp::Timestamp;
use orbe_engine::{Session, Setting, Status};
use orbe_model::Time;
use serde_json::{Value, json};

use crate::runs::common;
use common::s3_board::{Board, MS, ohms, part, volts};

const SKETCH: &str = "axp2101";
/// What the sketch prints once the chip answers.
const READY: &str = "ready, 3.3 V rails 3300 and 3300 mV";

fn unit(value: f64, unit: &str) -> Value {
    json!({ "value": value, "unit": unit })
}

/// A contact that a test opens and closes.
fn contact(name: &str, a: &str, b: &str, closed: bool) -> Value {
    json!({
        "name": name, "kind": "switch", "pins": { "a": a, "b": b },
        "on_resistance": unit(0.05, "ohm"), "off_resistance": unit(1e9, "ohm"),
        "initial": if closed { "closed" } else { "open" }, "events": [], "bounce": null,
    })
}

fn farads(name: &str, net: &str, farads: f64) -> Value {
    json!({
        "name": name, "kind": "capacitor", "pins": { "a": net, "b": "gnd" },
        "capacitance": unit(farads, "F"), "initial": null,
    })
}

/// What sets a rail's voltage: from the chip's switch to the board. `amps` is what the rail may
/// give for long, past the charge its capacitors take as it comes on.
fn regulator(name: &str, from: &str, to: &str, amps: f64) -> Value {
    json!({
        "name": name, "kind": "linear_regulator", "pins": { "in": from, "out": to, "gnd": "gnd" },
        "output_voltage": unit(3.3, "V"), "line_regulation": unit(0.0, "1"),
        "output_resistance": unit(0.01, "ohm"), "dropout_voltage": unit(0.05, "V"),
        "dropout_resistance": unit(0.1, "ohm"), "current_limit": unit(1.3 * amps, "A"),
        "quiescent_current": unit(1e-5, "A"), "ground_current_ratio": unit(0.0, "1"),
        // Through it and the chip's switch, which is at `GND` while the rail is off, the rail's
        // capacitors empty.
        "reverse_diode": {
            "saturation_current": unit(2e-6, "A"), "emission_coefficient": unit(1.0, "1"),
            "series_resistance": unit(0.1, "ohm"),
        },
        "ratings": {
            "current": {
                "value": amps, "unit": "A",
                "basis": { "sustained": { "average": "mean", "tau": unit(1e-3, "s") } },
            },
            "power": null,
        },
    })
}

/// The chip on nets of the touch circuit, with the rails the board starts with.
fn chip() -> Value {
    let rail = |volts: f64, on: bool| json!({ "voltage": unit(volts, "V"), "on": on });
    json!({
        "name": "u2", "kind": "axp2101",
        "pins": {
            "VBUS": "vbus", "BAT": "bat", "VSYS": "vsys", "GND": "gnd", "DCDC1": "dcdc1",
            "ALDO1": "aldo1", "SCK": "scl", "SDA": "sda", "IRQ": "irq", "PWROK": "chip_pu",
            "PWRON": "pwron",
        },
        "rails": { "DCDC1": rail(3.3, true), "ALDO1": rail(3.3, true), "ALDO2": rail(3.3, false) },
        "battery_charge": unit(0.8, "1"),
        "low_resistance": unit(80.0, "ohm"), "vbus_resistance": unit(0.1, "ohm"),
        "battery_resistance": unit(0.05, "ohm"),
        "ratings": {
            "vbus_voltage": unit(12.0, "V"), "pin_voltage": unit(7.0, "V"),
            "below_ground": unit(0.3, "V"), "vbus_max": unit(5.5, "V"),
        },
    })
}

/// The chip with what the board puts around it: `usb` and `cell` are its cable and its 3.9 V
/// battery, `pwr` its key, `v3v3` and `a3v3` its two rails. `gpio4` to `gpio7` ask the sketch for
/// something.
fn power(netlist: &mut Value, usb: bool, cell: bool) {
    netlist["world"] = json!({ "temperature": unit(25.0, "degC") });
    let nets = [
        "supply", "vbus", "battery", "bat", "vsys", "dcdc1", "aldo1", "a3v3", "irq", "chip_pu",
        "pwron", "key",
    ];
    let asks = ["GPIO4", "GPIO5", "GPIO6", "GPIO7"];
    let all = netlist["nets"].as_array_mut().unwrap();
    all.retain(|net| net != "tp_int");
    all.extend(nets.iter().chain(&asks).map(|net| json!(net)));
    for net in asks {
        part(netlist, "u1")["pins"][net] = json!(net);
    }
    part(netlist, "u1")["pins"]["CHIP_PU"] = json!("chip_pu");
    *part(netlist, "u2") = chip();
    let parts = netlist["parts"].as_array_mut().unwrap();
    parts.retain(|part| part["name"] != "v1");
    parts.extend([
        volts("vusb", "supply", 5.0),
        contact("usb", "supply", "vbus", usb),
        volts("vcell", "battery", 3.9),
        contact("cell", "battery", "bat", cell),
        farads("cvbus", "vbus", 1e-6),
        farads("cbat", "bat", 2.2e-6),
        farads("cvsys", "vsys", 22e-6),
        regulator("dcdc", "dcdc1", "v3v3", 2.0),
        farads("c3v3", "v3v3", 22e-6),
        regulator("aldo", "aldo1", "a3v3", 0.3),
        farads("ca3v3", "a3v3", 1e-6),
        // The sound chip.
        ohms("ra3v3", "a3v3", "gnd", 1000.0),
        ohms("rirq", "v3v3", "irq", 10_000.0),
        ohms("rpu", "v3v3", "chip_pu", 10_000.0),
        farads("cpu", "chip_pu", 1e-7),
        ohms("rkey", "pwron", "key", 510.0),
        farads("ckey", "pwron", 1e-9),
        contact("pwr", "key", "gnd", false),
    ]);
    for net in asks {
        parts.push(contact(&net.to_lowercase(), "v3v3", net, false));
        parts.push(ohms(&format!("r{net}"), net, "gnd", 10_000.0));
    }
}

/// The board on its cable, with a battery, once the sketch has said what it reads.
fn board() -> Board {
    let mut board = Board::new(SKETCH, "no power chip", &[], |netlist| {
        power(netlist, true, true)
    });
    board.run(150);
    board
}

fn close(board: &mut Board, contact: &str, closed: bool) {
    board.apply(
        contact,
        Setting::Contact(if closed {
            Contact::Closed
        } else {
            Contact::Open
        }),
    );
}

fn press(board: &mut Board, contact: &str, ms: u64) {
    close(board, contact, true);
    board.run(ms);
    close(board, contact, false);
    board.run(40);
}

fn volt(board: &Board, net: &str) -> f64 {
    let net = Ref::Net(Name::new(net).unwrap());
    board.session.probe().unwrap().get(&net).unwrap().get()
}

fn last(board: &mut Board) -> String {
    board.said().pop().unwrap_or_default()
}

/// The lines it said besides what it measures.
fn events(board: &mut Board) -> Vec<String> {
    let mut said = board.said();
    said.retain(|line| !line.starts_with("battery "));
    said
}

#[test]
fn a_sketch_starts_the_chip_and_reads_battery_usb_and_charge() {
    let mut board = board();
    let said = board.said();
    assert_eq!(said[0], READY);
    let on_usb = said.last().unwrap();
    assert!(
        on_usb.starts_with("battery 3915 mV 80%, USB 4985 mV, system 498"),
        "{on_usb}"
    );
    assert!(
        on_usb.contains(" mV, constant current, 25 C, 38h 498"),
        "{on_usb}"
    );
    board.level("u2", "battery_charge", 0.42);
    board.run(150);
    assert!(last(&mut board).starts_with("battery 3915 mV 42%, "));
    // At its target the battery is full, and the charger rests until it sinks 0.1 V.
    board.level("vcell", "voltage", 4.2);
    board.run(300);
    let full = last(&mut board);
    assert!(
        full.starts_with("battery 4200 mV 42%, USB 5000 mV, "),
        "{full}"
    );
    assert!(full.contains(" mV, full, 25 C, "), "{full}");
    board.assert_no_warning();
}

/// The cable comes out, and the chip runs on from the battery. XPowersLib says 0 mV then, and the
/// register it does not read then is near its top. The cable goes in again and the battery charges.
#[test]
fn a_cable_pulled_and_plugged_moves_the_board_to_its_battery_and_back() {
    let mut board = board();
    board.said();
    close(&mut board, "usb", false);
    board.run(250);
    let said = last(&mut board);
    assert!(said.contains("discharging, no charge"), "{said}");
    assert!(said.contains(", USB 0 mV, "), "{said}");
    assert!(said.ends_with(", 38h 16372"), "{said}");
    close(&mut board, "usb", true);
    board.run(250);
    let said = last(&mut board);
    assert!(said.contains(", constant current, "), "{said}");
    assert!(said.contains(", 38h 49"), "{said}");
    board.assert_no_warning();
}

/// A thin cable carries what the rails' capacitors take, since the rails come on softly.
#[test]
fn a_cable_of_two_ohm_starts_a_board_with_no_battery() {
    let mut board = Board::new(SKETCH, "no power chip", &[], |netlist| {
        power(netlist, true, false);
        part(netlist, "usb")["on_resistance"] = unit(2.0, "ohm");
    });
    assert!(board.session.now().as_ps() < 300 * MS);
    board.run(200);
    assert_eq!(events(&mut board), [READY]);
    board.assert_no_warning();
}

/// With no battery a pulled cable ends the run of the sketch, and it starts again with the cable.
#[test]
fn a_lost_supply_stops_the_board_until_it_is_back() {
    let mut board = board();
    close(&mut board, "cell", false);
    board.run(200);
    let said = last(&mut board);
    assert!(
        said.starts_with("battery 0 mV -1%, USB 5000 mV, "),
        "{said}"
    );
    assert!(said.contains(", no charge, "), "{said}");
    close(&mut board, "usb", false);
    board.run(300);
    board.said();
    assert!(volt(&board, "v3v3") < 1.0, "{}", volt(&board, "v3v3"));
    board.run(200);
    assert_eq!(board.said(), [""; 0]);
    close(&mut board, "usb", true);
    board.run(1000);
    assert_eq!(events(&mut board), [READY]);
}

#[test]
fn a_press_of_pwr_is_short_or_long() {
    let mut board = board();
    board.said();
    press(&mut board, "pwr", 200);
    assert_eq!(events(&mut board), ["PWR short"]);
    press(&mut board, "pwr", 1700);
    assert_eq!(events(&mut board), ["PWR long"]);
    board.assert_no_warning();
}

/// The sound chip's rail goes off and on, and the ESP32-S3's stays.
#[test]
fn a_rail_the_sketch_turns_off_loses_its_voltage() {
    let mut board = board();
    board.said();
    close(&mut board, "gpio4", true);
    board.run(50);
    assert_eq!(events(&mut board), ["sound off"]);
    assert!(volt(&board, "a3v3") < 0.01);
    assert!((volt(&board, "v3v3") - 3.3).abs() < 0.01);
    close(&mut board, "gpio4", false);
    board.run(50);
    assert_eq!(events(&mut board), ["sound on"]);
    assert!((volt(&board, "a3v3") - 3.3).abs() < 0.01);
    board.assert_no_warning();
}

/// `shutdown` takes the ESP32-S3's own supply away, and the key gives it back.
#[test]
fn a_shutdown_lasts_until_the_key_and_a_reset_starts_again() {
    let mut board = board();
    close(&mut board, "gpio5", true);
    board.run(50);
    close(&mut board, "gpio5", false);
    board.run(500);
    board.said();
    assert!(volt(&board, "v3v3") < 0.3, "{}", volt(&board, "v3v3"));
    board.run(500);
    assert_eq!(board.said(), [""; 0]);
    press(&mut board, "pwr", 600);
    board.run(1000);
    assert_eq!(events(&mut board), [READY]);
    close(&mut board, "gpio6", true);
    board.run(30);
    close(&mut board, "gpio6", false);
    board.run(1000);
    assert_eq!(events(&mut board), [READY]);
}

/// A board on its battery alone does nothing until PWR is held.
#[test]
fn a_battery_alone_starts_the_board_once_pwr_is_held() {
    let mut board = Board::new(SKETCH, "no power chip", &[], |netlist| {
        power(netlist, false, true);
        part(netlist, "pwr")["events"] = json!([
            { "t_ps": 1000 * MS, "state": "closed" },
            { "t_ps": 1700 * MS, "state": "open" },
        ]);
    });
    assert!(board.session.now().as_ps() > 1500 * MS);
    board.run(150);
    let said = board.said();
    assert_eq!(said[0], READY);
    assert!(
        said.last().unwrap().contains("discharging, no charge"),
        "{said:?}"
    );
    board.assert_no_warning();
}

/// The sketch turns on a rail that has no pin here, and hears of it once.
#[test]
fn a_rail_with_no_pin_warns_once() {
    let mut board = board();
    for _ in 0..2 {
        close(&mut board, "gpio7", true);
        board.run(30);
        close(&mut board, "gpio7", false);
        board.run(30);
    }
    let found = board.session.diagnostics();
    assert!(
        matches!(&found[..], [Diagnostic::ChipUnmodeledFeature { .. }]),
        "{found:?}"
    );
}

/// The chip alone, on a cable that comes in at 10 ms through 1 ohm and goes at 160 ms.
fn on_a_slow_supply() -> Value {
    json!({
        "version": 1, "seed": 0,
        "analysis": { "transient": {
            "stop_ps": 350 * MS, "max_step_ps": 5 * MS, "grid_ps": MS / 20,
        } },
        "ground": "gnd",
        "nets": [
            "gnd", "vs", "vbus", "bat", "vsys", "dcdc1", "aldo1", "v3v3", "a3v3", "scl", "sda",
            "irq", "chip_pu", "pwron",
        ],
        "world": { "temperature": unit(25.0, "degC") },
        "parts": [
            {
                "name": "vs", "kind": "voltage_source", "pins": { "p": "vs", "n": "gnd" },
                "voltage": {
                    "kind": "pulse", "initial": unit(0.0, "V"), "pulsed": unit(5.0, "V"),
                    "delay_ps": 10 * MS, "width_ps": 150 * MS, "period_ps": 190 * MS,
                },
            },
            ohms("rs", "vs", "vbus", 1.0),
            farads("cvbus", "vbus", 1e-5),
            farads("cbat", "bat", 2.2e-6),
            ohms("rbat", "bat", "gnd", 1e6),
            farads("cvsys", "vsys", 22e-6),
            regulator("dcdc", "dcdc1", "v3v3", 2.0),
            regulator("aldo", "aldo1", "a3v3", 0.3),
            farads("c3v3", "v3v3", 1e-5),
            ohms("r3v3", "v3v3", "gnd", 330.0),
            ohms("ra3v3", "a3v3", "gnd", 1000.0),
            ohms("rscl", "v3v3", "scl", 2200.0),
            ohms("rsda", "v3v3", "sda", 2200.0),
            ohms("rirq", "v3v3", "irq", 1e4),
            ohms("rpu", "v3v3", "chip_pu", 1e4),
            chip(),
        ],
    })
}

#[test]
fn a_session_in_pieces_reads_what_a_batch_run_reads() {
    let json = serde_json::to_vec(&on_a_slow_supply()).unwrap();
    let done = orbe_engine::run(&json, Timestamp::from_unix_seconds(0));
    assert!(
        done.results.diagnostics().is_empty(),
        "{:?}",
        done.results.diagnostics()
    );
    let trace = done.results.trace().unwrap();
    let mut session = Session::open_json(&json, &Blobs::new()).unwrap();
    let step = MS / 20;
    for row in 0..trace.rows() {
        let at = row as u64 * step;
        for to in [at.saturating_sub(step / 3), at] {
            assert_ne!(session.advance_to(Time::from_ps(to)), Status::Faulted);
        }
        let probe = session.probe().unwrap();
        for (column, name) in trace.columns().iter().enumerate() {
            let read = probe.get(name).unwrap().get();
            assert_eq!(
                read.to_bits(),
                trace.column(column)[row].to_bits(),
                "{name} at {at} ps"
            );
        }
    }
}
