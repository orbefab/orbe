//! A QMI8658 motion sensor beside an ESP32-S3, with the programs of
//! `packages/engine/tests/firmware/esp32s3/arduino/stock` that read it through SensorLib and through
//! Waveshare's component. Each prints the tilt and the turn, and each test reads what a person at the
//! serial monitor sees. The last tests give the part a supply that comes and goes.

use orbe_engine::blob::Blobs;
use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::finite::Finite;
use orbe_engine::timestamp::Timestamp;
use orbe_engine::{Session, Status, WorldChange};
use orbe_model::{Quantity, Time};
use serde_json::{Value, json};

use crate::runs::common;
use common::atmega::logic_edges;
use common::read_vcd;
use common::s3_board::{Board, MS, ohms, part, volts};

const SENSOR_LIB: &str = "qmi8658sensor";
const WAVESHARE: &str = "qmi8658idf";
/// The motion example of the ESP32-S3-Touch-AMOLED-1.75C, on the SensorLib that comes with it.
const BUNDLED: &str = "qmi8658accel";
/// What both sketches print when the driver's start fails.
const NOT_FOUND: &str = "no motion chip";
/// The gyroscope needs 150 ms.
const TURN_ON_MS: u64 = 170;

const AXES: [&str; 6] = [
    "accel_x", "accel_y", "accel_z", "gyro_x", "gyro_y", "gyro_z",
];

/// The part on nets of the touch circuit, with `INT2` on the wire that was the touch chip's `INT`.
fn sensor(vdd: &str) -> Value {
    let volt = |value: f64| json!({ "value": value, "unit": "V" });
    json!({
        "name": "u2", "kind": "qmi8658",
        "pins": {
            "VDD": vdd, "VDDIO": vdd, "GND": "gnd", "SCL": "scl", "SDA": "sda", "SA0": "gnd",
            "CS": vdd, "INT1": "int1", "INT2": "tp_int",
        },
        "low_resistance": { "value": 110.0, "unit": "ohm" },
        "input_threshold": {
            "low": { "value": 0.3, "unit": "1" }, "high": { "value": 0.7, "unit": "1" },
        },
        "ratings": {
            "supply_voltage": volt(3.6), "pin_margin": volt(0.3), "supply_min": volt(1.71),
            "io_supply_min": volt(1.71),
        },
    })
}

/// The board with `sketch` on it, whose `GPIO4` and `GPIO5` are at `modes`, at range 0.
fn board(sketch: &str, modes: [bool; 2], change: impl FnOnce(&mut Value)) -> Board {
    let [four, five] = modes.map(|high| if high { 3.3 } else { 0.0 });
    let pins = [
        ("GPIO1", 0.0),
        ("GPIO2", 0.0),
        ("GPIO3", 0.0),
        ("GPIO4", four),
        ("GPIO5", five),
    ];
    Board::new(sketch, NOT_FOUND, &pins, |netlist| {
        netlist["world"] = json!({ "temperature": { "value": 25.0, "unit": "degC" } });
        (netlist["nets"].as_array_mut().unwrap()).push(json!("int1"));
        *part(netlist, "u2") = sensor("v3v3");
        change(netlist);
    })
}

/// Tilts and turns the part: g along X, Y and Z, then degrees per second about them.
fn hold(board: &mut Board, axes: [f64; 6]) {
    for (field, value) in AXES.into_iter().zip(axes) {
        board.level("u2", field, value);
    }
}

/// Picks the sketch's range.
fn range(board: &mut Board, code: u8) {
    for (bit, pin) in ["vGPIO1", "vGPIO2", "vGPIO3"].into_iter().enumerate() {
        let level = if code >> bit & 1 == 1 { 3.3 } else { 0.0 };
        board.level(pin, "voltage", level);
    }
}

fn last(board: &mut Board) -> String {
    board.said().pop().unwrap_or_default()
}

/// SensorLib at each of its ranges, which resets the chip in between.
fn sensorlib_reads(by_interrupt: bool) {
    let mut board = board(SENSOR_LIB, [by_interrupt, false], |_| {});
    board.run(TURN_ON_MS);
    let said = board.said();
    assert_eq!(said[0], "ready 0");
    assert_eq!(
        said.last().unwrap(),
        "0.00 0.00 1.00 g 0.0 0.0 0.0 dps",
        "level and still"
    );
    for (code, g, dps) in [
        (0, 2.0, 128.0),
        (1, 4.0, 256.0),
        (2, 8.0, 512.0),
        (3, 16.0, 1024.0),
        (4, 16.0, 2048.0),
    ] {
        range(&mut board, code);
        board.run(TURN_ON_MS + 30);
        // Its X axis up, then upside down and turning the other way, near both ends.
        hold(&mut board, [1.0, 0.25, -0.5, dps / 2.0, -dps / 4.0, 10.0]);
        board.run(12);
        let line = format!(
            "1.00 0.25 -0.50 g {:.1} {:.1} 10.0 dps",
            dps / 2.0,
            -dps / 4.0
        );
        assert_eq!(last(&mut board), line, "range {code}");
        hold(
            &mut board,
            [-0.75 * g, 0.0, 0.875 * g, 0.0, 0.0, -0.75 * dps],
        );
        board.run(12);
        let line = format!(
            "{:.2} 0.00 {:.2} g 0.0 0.0 {:.1} dps",
            -0.75 * g,
            0.875 * g,
            -0.75 * dps
        );
        assert_eq!(last(&mut board), line, "range {code}");
    }
    board.assert_no_warning();
}

#[test]
fn sensorlib_reads_tilt_and_turn_by_interrupt() {
    sensorlib_reads(true);
}

#[test]
fn sensorlib_reads_tilt_and_turn_by_asking() {
    sensorlib_reads(false);
}

/// SensorLib 0.3.3 asks for the result right after a reset, and gives up after a second if the chip
/// is still silent. The chip answers after the 200 us of its sheet, and has started 14 ms later.
#[test]
fn the_sensorlib_that_waveshare_bundles_starts_and_reads_tilt() {
    let mut board = board(BUNDLED, [false; 2], |_| {});
    let said = board.said();
    let took = said[0].strip_prefix("ready after ").unwrap();
    let took: u32 = took.strip_suffix(" ms").unwrap().parse().unwrap();
    assert!((14..40).contains(&took), "{took} ms");
    board.run(20);
    assert_eq!(last(&mut board), "0.00 0.00 1.00 g", "level");
    hold(&mut board, [-0.5, 0.25, -3.5, 0.0, 0.0, 0.0]);
    board.run(20);
    assert_eq!(last(&mut board), "-0.50 0.25 -3.50 g");
    board.assert_no_warning();
}

/// The component reads the time stamp, the six values and the temperature in three transfers.
#[test]
fn waveshares_component_reads_each_range() {
    let mut board = board(WAVESHARE, [false; 2], |_| {});
    board.run(TURN_ON_MS);
    assert_eq!(
        last(&mut board),
        "0 0 1000 mg 0.0 0.0 0.0 dps 25.0 C",
        "level and still"
    );
    for code in 0..8u8 {
        let dps = f64::from(16u32 << code);
        let g = f64::from(2u32 << (code & 3));
        hold(
            &mut board,
            [-0.5, 0.0, 0.75 * g, 0.5 * dps, 0.0, -0.75 * dps],
        );
        range(&mut board, code);
        board.run(10);
        let line = format!(
            "-500 0 {:.0} mg {:.1} 0.0 {:.1} dps 25.0 C",
            750.0 * g,
            0.5 * dps,
            -0.75 * dps
        );
        assert_eq!(last(&mut board), line, "range {code}");
    }
    let warmer = WorldChange {
        quantity: Quantity::Temperature,
        at: board.session.now(),
        value: Finite::new(-10.5).unwrap(),
    };
    board.session.set(&warmer).unwrap();
    board.run(140);
    assert!(last(&mut board).ends_with(" -10.5 C"));
    board.assert_no_warning();
}

/// Past the range a value stays at its end, as it does on the chip.
#[test]
fn a_reading_past_the_range_holds_at_its_end() {
    let mut board = board(WAVESHARE, [false; 2], |_| {});
    hold(&mut board, [5.0, -5.0, 1.0, 100.0, -100.0, 0.0]);
    board.run(TURN_ON_MS);
    assert_eq!(
        last(&mut board),
        "2000 -2000 1000 mg 16.0 -16.0 0.0 dps 25.0 C"
    );
}

/// At 28 samples a second a turn shows at the next sample, up to 36 ms later, however often the
/// sketch asks.
#[test]
fn a_slow_rate_shows_a_turn_at_the_next_sample() {
    for by_interrupt in [true, false] {
        let mut board = board(SENSOR_LIB, [by_interrupt, true], |_| {});
        board.run(300);
        board.said();
        let mut late = 0;
        for turn in 1..=8 {
            let z = if turn % 2 == 1 { -1.0 } else { 1.0 };
            board.level("u2", "accel_z", z);
            // A line takes 4 ms to print.
            board.run(14);
            late += u32::from(board.said().is_empty());
            board.run(30);
            board.said();
            board.run(34);
            assert_eq!(board.said(), [""; 0], "one line for one turn");
        }
        assert!((4..=7).contains(&late), "{late} of 8 came after 14 ms");
        board.assert_no_warning();
    }
}

/// `z` goes from 255 counts to 256, so its low byte goes from `FFh` to `00h` and its high byte from
/// `00h` to `01h`. A sketch that reads the high byte in one transfer and the low byte in the next
/// can take each from another sample, and prints a number the part was never at.
#[test]
fn bytes_read_in_two_transfers_can_be_of_two_samples() {
    let mut board = board(WAVESHARE, [true, false], |_| {});
    let counts = |counts: f64| counts / 16_384.0;
    board.level("u2", "accel_z", counts(255.0));
    board.run(TURN_ON_MS);
    board.said();
    let (mut whole, mut torn) = (0, 0);
    for turn in 0..60 {
        let to = if turn % 2 == 0 { 256 } else { 255 };
        board.level("u2", "accel_z", counts(f64::from(to)));
        board.run(3);
        let said = board.said();
        assert_eq!(said.last().unwrap(), &format!("z {to}"));
        match said.len() {
            1 => whole += 1,
            2 => {
                assert!(["z 0", "z 511"].contains(&said[0].as_str()), "{said:?}");
                torn += 1;
            }
            _ => panic!("{said:?}"),
        }
    }
    assert!(whole > 0 && torn > 0, "{whole} whole and {torn} torn");
    board.assert_no_warning();
}

/// `SA0` picks the address, and has a pull-up of its own. Both sketches ask at 6Bh.
#[test]
fn sa0_high_or_open_is_another_address() {
    for sketch in [SENSOR_LIB, WAVESHARE] {
        for sa0 in ["v3v3", "open"] {
            let mut board = board(sketch, [false; 2], |netlist| {
                if sa0 == "open" {
                    (netlist["nets"].as_array_mut().unwrap()).push(json!("open"));
                }
                part(netlist, "u2")["pins"]["SA0"] = json!(sa0);
            });
            assert_eq!(board.said().last().unwrap(), NOT_FOUND, "{sketch} {sa0}");
            board.assert_no_warning();
        }
    }
}

/// `CS` has a pull-up too, so open it is I2C. On `GND` it is SPI, and the run says so.
#[test]
fn cs_open_is_i2c_and_cs_low_is_spi() {
    for (cs, line) in [("open", "ready 0"), ("gnd", NOT_FOUND)] {
        let mut board = board(WAVESHARE, [false; 2], |netlist| {
            if cs == "open" {
                (netlist["nets"].as_array_mut().unwrap()).push(json!("open"));
            }
            part(netlist, "u2")["pins"]["CS"] = json!(cs);
        });
        assert_eq!(board.said().last().unwrap(), line, "CS {cs}");
        if cs == "open" {
            board.assert_no_warning();
        } else {
            let found = board.session.diagnostics();
            assert!(
                matches!(&found[..], [Diagnostic::ChipUnmodeledFeature { .. }]),
                "{found:?}"
            );
        }
    }
}

/// Espressif's bus leaves the pins' own pull-ups off unless a sketch asks for them, so the chip
/// is not found. `Wire` turns them on, 45 kohm each, and they carry a bus with nothing else on it.
#[test]
fn a_bus_with_no_pull_ups_works_only_on_the_pins_own() {
    for (sketch, line) in [(SENSOR_LIB, "ready 0"), (WAVESHARE, NOT_FOUND)] {
        let mut board = board(sketch, [false; 2], |netlist| {
            let parts = netlist["parts"].as_array_mut().unwrap();
            parts.retain(|part| part["name"] != "rscl" && part["name"] != "rsda");
        });
        assert_eq!(board.said().last().unwrap(), line, "{sketch}");
    }
}

/// The chip loses its supply and gets it back while the ESP32-S3 runs on. It starts from its reset
/// values, with both sensors off, until the sketch sets it up again.
#[test]
fn a_lost_supply_ends_the_readings_until_the_sketch_sets_it_up_again() {
    let mut board = board(SENSOR_LIB, [true, false], |netlist| {
        (netlist["nets"].as_array_mut().unwrap()).push(json!("vimu"));
        *part(netlist, "u2") = sensor("vimu");
        // The pull-ups go to the chip's own supply, as on a module.
        for pull in ["rscl", "rsda"] {
            part(netlist, pull)["pins"]["a"] = json!("vimu");
        }
        (netlist["parts"].as_array_mut().unwrap()).push(volts("vimu", "vimu", 3.3));
    });
    board.run(TURN_ON_MS);
    board.said();
    board.level("vimu", "voltage", 0.0);
    board.run(50);
    board.level("vimu", "voltage", 3.3);
    board.run(50);
    board.said();
    board.level("u2", "accel_z", -1.0);
    // `Wire` can take a second to give up on a read that the supply cut off, and then reads zeros.
    board.run(1000);
    let zeros = "0.00 0.00 0.00 g 0.0 0.0 0.0 dps";
    let said = board.said();
    assert!(
        said.len() <= 1 && said.iter().all(|line| line == zeros),
        "both sensors are off: {said:?}"
    );
    range(&mut board, 1);
    board.run(TURN_ON_MS + 30);
    assert_eq!(last(&mut board), "0.00 0.00 -1.00 g 0.0 0.0 0.0 dps");
}

/// A chip alone on a supply that steps to 3.3 V and back through 1 kohm onto 10 uF: up at 10 ms,
/// down at 160 ms, up at 200 ms.
fn on_a_slow_supply(max_step_ps: u64) -> Value {
    let volt = |value: f64| json!({ "value": value, "unit": "V" });
    json!({
        "version": 1, "seed": 0,
        "analysis": { "transient": {
            "stop_ps": 350 * MS, "max_step_ps": max_step_ps, "grid_ps": MS / 20,
        } },
        "ground": "gnd",
        "nets": ["gnd", "vs", "vcc", "int1", "tp_int", "scl", "sda"],
        "world": { "temperature": { "value": 25.0, "unit": "degC" } },
        "parts": [
            {
                "name": "vs", "kind": "voltage_source", "pins": { "p": "vs", "n": "gnd" },
                "voltage": {
                    "kind": "pulse", "initial": volt(0.0), "pulsed": volt(3.3),
                    "delay_ps": 10 * MS, "width_ps": 150 * MS, "period_ps": 190 * MS,
                },
            },
            ohms("rs", "vs", "vcc", 1000.0),
            {
                "name": "cv", "kind": "capacitor", "pins": { "a": "vcc", "b": "gnd" },
                "capacitance": { "value": 1e-5, "unit": "F" }, "initial": null,
            },
            ohms("rint1", "vcc", "int1", 1e5),
            ohms("rint2", "vcc", "tp_int", 1e5),
            ohms("rscl", "vcc", "scl", 1e5),
            ohms("rsda", "vcc", "sda", 1e5),
            sensor("vcc"),
        ],
    })
}

/// It starts and stops with no warning, and `INT2` stays off and follows the pull-up beside it.
#[test]
fn a_slow_supply_starts_and_stops_it_at_a_fine_and_a_coarse_step() {
    for max_step_ps in [MS / 20, 5 * MS] {
        let json = serde_json::to_vec(&on_a_slow_supply(max_step_ps)).unwrap();
        let parsed = orbe_engine::netlist::parse(&json).unwrap();
        let results = orbe_engine::simulate(&parsed);
        assert!(
            results.diagnostics().is_empty(),
            "{:?}",
            results.diagnostics()
        );
        let at = Timestamp::from_unix_seconds(0);
        let folder = orbe_engine::run_folder::render(&json, Some(&parsed), &results, at);
        let vcd = read_vcd(std::str::from_utf8(folder.file("traces/logic.vcd").unwrap()).unwrap());
        assert!(!logic_edges(&vcd, "#u2.logic.CS").is_empty());
    }
}

#[test]
fn a_session_in_pieces_reads_what_a_batch_run_reads() {
    let json = serde_json::to_vec(&on_a_slow_supply(5 * MS)).unwrap();
    let done = orbe_engine::run(&json, Timestamp::from_unix_seconds(0));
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
