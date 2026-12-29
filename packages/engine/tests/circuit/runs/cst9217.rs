//! A CST9217 touch controller beside an ESP32-S3, with the programs of
//! `packages/engine/tests/firmware/esp32s3/arduino/stock` that read it through SensorLib and
//! through Espressif's `esp_lcd_touch`. Each prints the finger's points, and each test reads what
//! a person at the serial monitor sees. The last tests give the part a supply that comes and goes.

use orbe_engine::blob::{Blobs, Sha256};
use orbe_engine::finite::Finite;
use orbe_engine::name::Name;
use orbe_engine::run_folder::RunFolder;
use orbe_engine::timestamp::Timestamp;
use orbe_engine::{DeviceEvent, Input, SerialCursor, Session, Setting, Status};
use orbe_model::{Time, Value as Field};
use serde_json::{Value, json};

use crate::runs::common;
use common::atmega::logic_edges;
use common::{read_vcd, repo};

const MS: u64 = 1_000_000_000;
const SENSOR_LIB: &str = "cst9217sensor";
const ESP_LCD: &str = "cst9217lcd";
/// What both sketches print when the driver's start fails.
const NOT_FOUND: &str = "no touch chip";

/// The part `name` of a netlist.
fn part<'n>(netlist: &'n mut Value, name: &str) -> &'n mut Value {
    (netlist["parts"].as_array_mut().unwrap().iter_mut())
        .find(|part| part["name"] == name)
        .unwrap()
}

fn volts(name: &str, net: &str, volts: f64) -> Value {
    json!({
        "name": name, "kind": "voltage_source", "pins": { "p": net, "n": "gnd" },
        "voltage": { "value": volts, "unit": "V" },
    })
}

fn ohms(name: &str, a: &str, b: &str, ohm: f64) -> Value {
    json!({
        "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
        "resistance": { "value": ohm, "unit": "ohm" }, "ratings": { "power": null },
    })
}

struct Board {
    session: Session,
    serial: SerialCursor,
    text: String,
}

impl Board {
    /// The board with `sketch` on it, once it has found the chip or given up. It reads the chip
    /// when `INT` falls, or all the time. `change` has the last word on the netlist.
    fn new(sketch: &str, by_interrupt: bool, change: impl FnOnce(&mut Value)) -> Board {
        let mut blobs = Blobs::new();
        let mut blob = |bytes: Vec<u8>| {
            let named = json!({ "sha256": Sha256::of(&bytes).to_string(), "bytes": bytes.len() });
            blobs.add(bytes.into());
            named
        };
        let fixtures = repo("packages/scene/tests/fixtures");
        let flash = [
            (0x8000, "esp32s3-stock-blink/partitions.bin".to_string()),
            (0x1_0000, format!("esp32s3-stock-{sketch}/app.bin")),
        ]
        .map(|(offset, file)| {
            let mut region = blob(orbe_scratch::program(&fixtures.join(file)));
            region["offset"] = json!(offset);
            region
        });
        let rom = blob(std::fs::read(repo("packages/scene/rom/esp32s3_rev0_rom.elf")).unwrap());

        let path = "packages/engine/tests/circuits/esp32s3-touch/netlist.json";
        let mut netlist: Value =
            serde_json::from_slice(&std::fs::read(repo(path)).unwrap()).unwrap();
        netlist["analysis"]["transient"]["stop_ps"] = json!(20_000 * MS);
        let chip = part(&mut netlist, "u1");
        chip["pins"]["GPIO4"] = json!("by_int");
        chip["pins"]["GPIO5"] = json!("awake");
        chip["rom"] = rom;
        chip["firmware"]["flash"] = json!(flash);
        chip.as_object_mut().unwrap().remove("console");
        let touch = part(&mut netlist, "u2");
        touch["kind"] = json!("cst9217");
        touch.as_object_mut().unwrap().remove("touches");
        for net in ["by_int", "awake"] {
            netlist["nets"].as_array_mut().unwrap().push(json!(net));
        }
        let parts = netlist["parts"].as_array_mut().unwrap();
        parts.retain(|part| part["name"] != "rkeep");
        parts.push(volts(
            "vint",
            "by_int",
            if by_interrupt { 3.3 } else { 0.0 },
        ));
        parts.push(volts("vawake", "awake", 3.3));
        // Neither driver turns the ESP32-S3's own pull-up on for INT.
        parts.push(ohms("rint", "v3v3", "tp_int", 1e4));
        change(&mut netlist);
        let json = serde_json::to_vec(&netlist).unwrap();
        let mut board = Board {
            session: Session::open_json(&json, &blobs).unwrap(),
            serial: SerialCursor::default(),
            text: String::new(),
        };
        while !(board.text.lines()).any(|line| line.starts_with("ready") || line == NOT_FOUND) {
            assert!(board.session.now().as_ps() < 5000 * MS, "{:?}", board.text);
            board.run(5);
        }
        board
    }

    fn run(&mut self, ms: u64) {
        let to = Time::from_ps(self.session.now().as_ps() + ms * MS);
        let status = self.session.advance_to(to);
        assert_ne!(status, Status::Faulted, "{:?}", self.session.fault());
        let (bytes, cursor) = self.session.serial_since(self.serial).unwrap();
        self.text
            .extend(bytes.iter().map(|byte| char::from(byte.byte)));
        self.serial = cursor;
    }

    fn apply(&mut self, part: &str, setting: Setting) {
        let input = Input {
            part: Name::new(part).unwrap(),
            at: self.session.now(),
            setting,
        };
        self.session.apply(&input).unwrap();
    }

    /// Puts the finger at `at`, or lifts it, and runs for `ms`.
    fn finger(&mut self, at: Option<(i64, i64)>, ms: u64) {
        let (x, y) = at.unwrap_or_default();
        let fields = [
            ("x", Field::Int(x)),
            ("y", Field::Int(y)),
            ("down", Field::Bool(at.is_some())),
        ];
        let event = DeviceEvent {
            name: "touch".into(),
            fields: fields.map(|(name, value)| (name.into(), value)).into(),
        };
        self.apply("u2", Setting::Event(event));
        self.run(ms);
    }

    /// Asks the sketch to put the chip to sleep or in reset, or to wake it, and runs for `ms`.
    fn awake(&mut self, awake: bool, ms: u64) {
        let level = Setting::Level {
            field: "voltage".into(),
            value: Finite::new(if awake { 3.3 } else { 0.0 }).unwrap(),
        };
        self.apply("vawake", level);
        self.run(ms);
    }

    /// The lines since the last call.
    fn said(&mut self) -> Vec<String> {
        let text = std::mem::take(&mut self.text);
        text.lines().map(str::to_string).collect()
    }

    fn assert_no_warning(&self) {
        let found = self.session.diagnostics();
        assert!(found.is_empty(), "{found:?}");
    }
}

/// A press in the middle, a drag to each corner, and a lift.
fn drags(sketch: &str, by_interrupt: bool, ready: &str) {
    let mut board = Board::new(sketch, by_interrupt, |_| {});
    assert_eq!(board.said(), [ready]);
    // The chip starts within this, and calls once.
    board.run(100);
    assert_eq!(board.said(), [""; 0], "no finger, no line");
    for at in [(233, 233), (0, 0), (465, 0), (465, 465), (0, 465)] {
        board.finger(Some(at), 40);
        assert_eq!(board.said(), [format!("at {} {}", at.0, at.1)]);
    }
    board.finger(None, 40);
    assert_eq!(board.said(), ["up"]);
    // The shortest press a session makes.
    if by_interrupt {
        board.finger(Some((17, 300)), 10);
        board.finger(None, 40);
        assert_eq!(board.said(), ["at 17 300", "up"]);
    }
    board.assert_no_warning();
}

#[test]
fn sensorlib_reads_a_drag_by_interrupt() {
    drags(SENSOR_LIB, true, "ready CST9217");
}

#[test]
fn sensorlib_reads_a_drag_by_asking() {
    drags(SENSOR_LIB, false, "ready CST9217");
}

#[test]
fn esp_lcd_touch_reads_a_drag_by_interrupt() {
    drags(ESP_LCD, true, "ready");
}

#[test]
fn esp_lcd_touch_reads_a_drag_by_asking() {
    drags(ESP_LCD, false, "ready");
}

/// The sketch draws for 17 ms after each point, so its next read is running when a report lands,
/// one with the same point when the finger is still.
#[test]
fn a_sketch_that_draws_after_each_point_reads_a_drag_with_no_lift_in_it() {
    let mut board = Board::new(SENSOR_LIB, true, |_| {});
    board.run(100);
    board.said();
    for step in 0..6 {
        let at = (20 + 70 * step, 440 - 70 * step);
        board.finger(Some(at), 53);
        assert_eq!(board.said(), [format!("at {} {}", at.0, at.1)]);
    }
    board.finger(None, 40);
    assert_eq!(board.said(), ["up"]);
    board.assert_no_warning();
}

/// `RST` has a pull-up of its own, so a chip whose `RST` is wired to nothing starts too.
#[test]
fn an_open_rst_starts_the_chip() {
    for (sketch, ready) in [(SENSOR_LIB, "ready CST9217"), (ESP_LCD, "ready")] {
        let mut board = Board::new(sketch, true, |netlist| {
            (netlist["nets"].as_array_mut().unwrap()).push(json!("open"));
            part(netlist, "u2")["pins"]["RST"] = json!("open");
        });
        board.run(100);
        board.finger(Some((233, 100)), 40);
        assert_eq!(board.said(), [ready, "at 233 100"]);
        board.assert_no_warning();
    }
}

/// A tap of 100 us comes and goes between two scans, wherever it falls.
#[test]
fn a_press_shorter_than_a_scan_is_missed() {
    for by_interrupt in [true, false] {
        let mut board = Board::new(SENSOR_LIB, by_interrupt, |netlist| {
            let taps = (0..7).flat_map(|tap| {
                let at = 2000 * MS + tap * (31 * MS + 300_000_000);
                [(at, true), (at + MS / 10, false)]
            });
            part(netlist, "u2")["touches"] = taps
                .map(|(at, down)| json!({ "t_ps": at, "x": 50, "y": 60, "down": down }))
                .collect();
        });
        board.said();
        let left = 2300 - board.session.now().as_ps() / MS;
        board.run(left);
        assert_eq!(board.said(), [""; 0]);
        board.assert_no_warning();
    }
}

#[test]
fn sensorlib_puts_it_to_sleep_and_wakes_it_under_a_finger() {
    let mut board = Board::new(SENSOR_LIB, true, |_| {});
    board.run(100);
    board.finger(Some((100, 200)), 40);
    board.said();
    board.awake(false, 40);
    board.finger(Some((101, 201)), 60);
    assert_eq!(board.said(), ["asleep"]);
    board.awake(true, 200);
    // The call when it has started comes before its first scan.
    assert_eq!(board.said(), ["awake", "up", "at 101 201"]);
    board.finger(None, 40);
    assert_eq!(board.said(), ["up"]);
    board.assert_no_warning();
}

#[test]
fn a_reset_under_a_finger_finds_it_again() {
    let mut board = Board::new(ESP_LCD, false, |_| {});
    board.run(100);
    board.finger(Some((100, 200)), 40);
    board.said();
    board.awake(false, 40);
    board.finger(Some((101, 201)), 60);
    assert_eq!(board.said(), ["held"]);
    board.awake(true, 140);
    assert_eq!(board.said(), ["let go", "up", "at 101 201"]);
    board.assert_no_warning();
}

/// The call when the chip has started makes the sketch read, and it finds no finger.
#[test]
fn a_finger_that_lifts_during_a_reset_is_read_as_up() {
    let mut board = Board::new(ESP_LCD, true, |_| {});
    board.run(100);
    board.finger(Some((100, 200)), 40);
    assert_eq!(board.said(), ["ready", "at 100 200"]);
    board.awake(false, 20);
    board.finger(None, 20);
    board.awake(true, 140);
    assert_eq!(board.said(), ["held", "let go", "up"]);
    board.assert_no_warning();
}

/// The sketches ask at 5Ah. A CST816 has the same pins and answers at 15h.
#[test]
fn a_chip_at_another_address_is_not_found() {
    for sketch in [SENSOR_LIB, ESP_LCD] {
        let mut board = Board::new(sketch, true, |netlist| {
            part(netlist, "u2")["kind"] = json!("cst816");
        });
        assert_eq!(board.said().last().unwrap(), NOT_FOUND, "{sketch}");
        let found = board.session.diagnostics();
        assert!(found.is_empty(), "{sketch}: {found:?}");
    }
}

/// Espressif's bus leaves the pins' own pull-ups off unless a sketch asks for them, so the chip
/// is not found. `Wire` turns them on, 45 kohm each, and they carry a bus with nothing else on it.
#[test]
fn a_bus_with_no_pull_ups_works_only_on_the_pins_own() {
    for (sketch, line) in [(SENSOR_LIB, "ready CST9217"), (ESP_LCD, NOT_FOUND)] {
        let mut board = Board::new(sketch, true, |netlist| {
            let parts = netlist["parts"].as_array_mut().unwrap();
            parts.retain(|part| part["name"] != "rscl" && part["name"] != "rsda");
        });
        assert_eq!(board.said().last().unwrap(), line, "{sketch}");
    }
}

/// A chip alone under a finger that stays down, on a supply that steps to 3.3 V and back through
/// 1 kohm onto 10 uF: up at 10 ms, down at 160 ms, up at 200 ms.
fn on_a_slow_supply(max_step_ps: u64) -> Value {
    let volt = |value: f64| json!({ "value": value, "unit": "V" });
    json!({
        "version": 1, "seed": 0,
        "analysis": { "transient": {
            "stop_ps": 350 * MS, "max_step_ps": max_step_ps, "grid_ps": MS / 20,
        } },
        "ground": "gnd",
        "nets": ["gnd", "vs", "vcc", "int", "scl", "sda"],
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
            ohms("rint", "vcc", "int", 1e5),
            ohms("rscl", "vcc", "scl", 1e5),
            ohms("rsda", "vcc", "sda", 1e5),
            {
                "name": "u2", "kind": "cst9217",
                "pins": {
                    "VCC": "vcc", "GND": "gnd", "SCL": "scl", "SDA": "sda", "INT": "int",
                    "RST": "vcc",
                },
                "low_drop": volt(0.0),
                "low_resistance": { "value": 133.3, "unit": "ohm" },
                "input_threshold": {
                    "low": { "value": 0.3, "unit": "1" }, "high": { "value": 0.7, "unit": "1" },
                },
                "touches": [{ "t_ps": MS, "x": 1, "y": 2, "down": true }],
            },
        ],
    })
}

fn rendered(netlist: &Value) -> RunFolder {
    let json = serde_json::to_vec(netlist).unwrap();
    let parsed = orbe_engine::netlist::parse(&json).unwrap();
    let results = orbe_engine::simulate(&parsed);
    let found = results.diagnostics();
    assert!(found.is_empty(), "{found:?}");
    let at = Timestamp::from_unix_seconds(0);
    orbe_engine::run_folder::render(&json, Some(&parsed), &results, at)
}

/// 3.3 V through 1 kohm and 10 uF passes 2.8 V 19 ms after its step, and falls under 2.52 V 3 ms
/// after the step down. The chip calls 100 ms after the first and reports every 10 ms until the
/// second, once more after the new supply, with no warning.
#[test]
fn a_slow_supply_starts_and_stops_it_at_a_fine_and_a_coarse_step() {
    for max_step_ps in [MS / 20, 5 * MS] {
        let folder = rendered(&on_a_slow_supply(max_step_ps));
        let vcd = read_vcd(std::str::from_utf8(folder.file("traces/logic.vcd").unwrap()).unwrap());
        let falls: Vec<u64> = (logic_edges(&vcd, "#u2.logic.INT").into_iter())
            .filter(|&(at, high)| !high && at > 0)
            .map(|(at, _)| at / MS)
            .collect();
        assert_eq!(
            falls,
            [128, 138, 148, 158, 318, 328, 338, 348],
            "{max_step_ps}"
        );
    }
}

#[test]
fn a_session_in_pieces_reads_what_a_batch_run_reads() {
    let netlist = on_a_slow_supply(5 * MS);
    let json = serde_json::to_vec(&netlist).unwrap();
    let done = orbe_engine::run(&json, Timestamp::from_unix_seconds(0));
    let trace = done.results.trace().unwrap();
    let mut session = Session::open_json(&json, &Blobs::new()).unwrap();
    let step = MS / 20;
    for row in 0..trace.rows() {
        let at = row as u64 * step;
        // Stops off the grid too, some inside a pulse of INT.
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
