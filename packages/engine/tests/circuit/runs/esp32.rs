//! `esp32` parts, the classic ESP32, in circuits: what their pads give a net and read from it,
//! their supply and reset pins, and what ends their run.

use std::fs;

use serde_json::{Value, json};

use orbe_model::Time;

use crate::runs::common::repo;
use orbe_engine::blob::{Blobs, Sha256};
use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::name::Ref;
use orbe_engine::{Refused, SerialCursor, Session, Status};

const FIXTURES: &str = "packages/socs/espressif/tests/fixtures/esp32";
/// Revision 3's ROM, as `packages/engine/scripts/blobs.sh` files it.
const ROM: (&str, u64) = (
    "920b70635440517866aab2230964a570d2cf2b676658d93c52fbac108c1cca31",
    857_500,
);

fn volt(value: f64) -> Value {
    json!({ "value": value, "unit": "V" })
}

fn ohm(value: f64) -> Value {
    json!({ "value": value, "unit": "ohm" })
}

fn resistor(name: &str, a: &str, b: &str, resistance: f64) -> Value {
    json!({
        "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
        "resistance": ohm(resistance), "ratings": { "power": null },
    })
}

fn source(name: &str, net: &str, voltage: Value) -> Value {
    json!({
        "name": name, "kind": "voltage_source", "pins": { "p": net, "n": "gnd" },
        "voltage": voltage, "ratings": { "current": null },
    })
}

/// A circuit around one chip, `u1`, that runs a sketch of the chip crate's.
struct Board {
    netlist: Value,
    blobs: Blobs,
}

impl Board {
    /// `sketch` on a chip on 3.3 V, each of whose `pins` sits on a net of its own name.
    fn new(sketch: &str, pins: &[&str]) -> Board {
        let mut blobs = Blobs::new();
        let mut blob = |bytes: Vec<u8>| {
            let named = json!({ "sha256": Sha256::of(&bytes).to_string(), "bytes": bytes.len() });
            blobs.add(bytes.into());
            named
        };
        let fixture = |name: &str| fs::read(repo(FIXTURES).join(name)).unwrap();
        let mut flash = Vec::new();
        for (offset, file) in [
            (0x1000, "bootloader.bin".to_string()),
            (0x8000, "partitions.bin".to_string()),
            (0xe000, "boot_app0.bin".to_string()),
            (0x1_0000, format!("{sketch}/{sketch}.ino.bin")),
        ] {
            let mut region = blob(fixture(&file));
            region["offset"] = json!(offset);
            flash.push(region);
        }
        let rom = crate::common::examples::cache().join(ROM.0);
        let rom = fs::read(&rom).unwrap_or_else(|_| {
            panic!("no {}; run packages/engine/scripts/blobs.sh", rom.display())
        });
        let rom = blob(rom);
        let mut wired = json!({ "VCC": "vcc", "GND": "gnd" });
        for pin in pins {
            wired[pin] = json!(pin);
        }
        let mut nets = vec!["gnd", "vcc"];
        nets.extend(pins);
        // ESP32 Series Datasheet v5.3, Table 5-3, as docs/engine/netlist.md derives them.
        let chip = json!({
            "name": "u1", "kind": "esp32", "pins": wired, "rom": rom,
            "firmware": { "flash": flash },
            "output": {
                "high_drop": volt(0.0), "high_resistance": ohm(16.5),
                "low_drop": volt(0.0), "low_resistance": ohm(17.68),
            },
            "sdio_high_resistance": ohm(33.0),
            "pull_up_resistance": ohm(45_000.0), "pull_down_resistance": ohm(45_000.0),
            "leakage_resistance": ohm(66e6),
            "input_threshold": {
                "low": { "value": 0.25, "unit": "1" }, "high": { "value": 0.75, "unit": "1" },
            },
        });
        let netlist = json!({
            "version": 1, "seed": 0,
            "analysis": { "transient": {
                "stop_ps": 10_000_000_000_000u64, "max_step_ps": 100_000_000_000u64,
                "grid_ps": 1_000_000_000_000u64,
            } },
            "ground": "gnd", "nets": nets,
            "parts": [source("v1", "vcc", volt(3.3)), chip],
        });
        Board { netlist, blobs }
    }

    fn with(mut self, part: Value) -> Board {
        self.netlist["parts"].as_array_mut().unwrap().push(part);
        self
    }

    fn chip(mut self, field: &str, value: Value) -> Board {
        self.netlist["parts"][1][field] = value;
        self
    }

    fn open(&self) -> Session {
        let json = serde_json::to_vec(&self.netlist).unwrap();
        Session::open_json(&json, &self.blobs).unwrap_or_else(|refused| panic!("{refused:?}"))
    }

    /// What parse says of a netlist it refuses.
    fn refused(&self) -> Vec<Diagnostic> {
        let json = serde_json::to_vec(&self.netlist).unwrap();
        match Session::open_json(&json, &self.blobs) {
            Err(Refused::Invalid(found)) => found,
            _ => panic!("the netlist is valid"),
        }
    }
}

fn ms(time: u64) -> Time {
    Time::from_ps(time * 1_000_000_000)
}

fn volts(session: &Session, net: &str) -> f64 {
    let net: Ref = format!("#net.{net}").parse().unwrap();
    session.probe().unwrap().get(&net).unwrap().get()
}

/// What the chip has printed on `Serial` since its program started, after what its ROM and its
/// bootloader print.
fn printed(session: &Session) -> String {
    let (bytes, _) = session
        .serial_since(SerialCursor::default())
        .expect("no byte was forgotten");
    let text: Vec<u8> = bytes.iter().map(|byte| byte.byte).collect();
    let text = String::from_utf8_lossy(&text).into_owned();
    match text.rsplit_once("entry 0x400805b4\r\n") {
        Some((_, program)) => program.to_string(),
        None => text,
    }
}

fn message(diagnostic: &Diagnostic) -> String {
    let json = serde_json::to_value(diagnostic).unwrap();
    json["message"].as_str().unwrap().to_string()
}

/// Each pad at the load the datasheet gives its output or its pull at, ESP32 Series Datasheet
/// v5.3, Table 5-3: 40 mA out of a pin at 2.64 V, 20 mA out of GPIO16, 28 mA into one at 0.495 V,
/// and 45 kohm pulls. GPIO34 has no pull, so IDF refuses its sketch's `INPUT_PULLUP` and it stays on its
/// load.
#[test]
fn each_pad_gives_its_net_what_the_datasheet_says() {
    let pins = [
        "GPIO4", "GPIO5", "GPIO16", "GPIO18", "GPIO19", "GPIO21", "GPIO32", "GPIO34", "GPIO35",
    ];
    let board = Board::new("pads", &pins)
        .with(resistor("r1", "GPIO4", "gnd", 66.0))
        .with(resistor("r2", "GPIO5", "vcc", 2.805 / 0.028))
        .with(resistor("r3", "GPIO16", "gnd", 132.0))
        .with(resistor("r4", "GPIO18", "gnd", 45_000.0))
        .with(resistor("r5", "GPIO19", "vcc", 45_000.0))
        .with(resistor("r6", "GPIO34", "gnd", 45_000.0))
        .with(source("v2", "GPIO35", volt(2.6)))
        .with(source("v3", "GPIO32", volt(1.0)));
    let mut session = board.open();
    // Off until the program sets them, so each net sits where its load puts it.
    session.advance_to(ms(50));
    assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
    for (net, expected) in [("GPIO4", 0.0), ("GPIO16", 0.0), ("GPIO21", 1.65)] {
        let found = volts(&session, net);
        assert!((found - expected).abs() < 5e-3, "{net} at {found} V");
    }
    session.advance_to(ms(140));
    assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
    for (net, expected) in [
        ("GPIO4", 2.64),
        ("GPIO5", 0.495),
        ("GPIO16", 2.64),
        ("GPIO18", 1.65),
        ("GPIO19", 1.65),
        ("GPIO21", 1.65),
        ("GPIO34", 0.0),
    ] {
        let found = volts(&session, net);
        assert!((found - expected).abs() < 5e-3, "{net} at {found} V");
    }
    // 2.6 V is above 0.75 of the supply. The ADC reads the volt on GPIO32 through the calibration
    // of the chip's eFuses, within the 40 mV of Table 4-3's lowest range.
    let printed = printed(&session);
    let (level, volt) = printed
        .split_once(", 32 reads ")
        .unwrap_or_else(|| panic!("{printed}"));
    let (refusal, level) = level.split_once("\r\n").unwrap();
    assert!(
        refusal.ends_with("GPIO number error (input-only pad has no internal PU)"),
        "{refusal}"
    );
    assert_eq!(level, "35 reads 1");
    let read: f64 = volt.trim().strip_suffix(" mV").unwrap().parse().unwrap();
    assert!((read - 1000.0).abs() < 40.0, "{read} mV");
}

#[test]
fn a_flash_pin_put_to_another_use_ends_the_run_by_its_name() {
    let mut session = Board::new("pads", &["GPIO32"])
        .with(source("v2", "GPIO32", volt(1.0)))
        .open();
    session.advance_to(ms(300));
    assert_eq!(session.status(), Status::Faulted);
    let fault = session.fault().unwrap();
    assert_eq!(fault.code(), "chip.unsupported_setting");
    let message = message(fault);
    assert!(
        message.starts_with(
            "#u1 took GPIO6, a pin of the flash the sketch runs from, for another use at 0x"
        ),
        "{message}"
    );
}

#[test]
fn a_strapping_pin_that_stops_a_real_chip_ends_the_run_by_its_name() {
    for (pin, rail, level, then) in [
        (
            "GPIO12",
            "vcc",
            "high",
            "its flash gets 1.8 V in place of 3.3 V and the chip does not start",
        ),
        (
            "GPIO0",
            "gnd",
            "low",
            "it waits for a download over serial in place of starting the program in its flash",
        ),
    ] {
        let mut session = Board::new("blink", &[pin])
            .with(resistor("r1", pin, rail, 10_000.0))
            .open();
        session.advance_to(ms(200));
        assert_eq!(session.status(), Status::Faulted, "{pin}");
        let fault = session.fault().unwrap();
        assert_eq!(fault.code(), "chip.strap");
        let message = message(fault);
        let says =
            format!("#u1 came out of reset with its strapping pin {pin} {level}, so {then}, at ");
        assert!(message.starts_with(&says), "{message}");
    }
}

/// GPIO0 and GPIO12 on nets with nothing else sit at their own pulls' levels, and GPIO2 low is
/// what an LED on it gives.
#[test]
fn a_strapping_pin_at_its_own_pull_s_level_starts_the_chip() {
    let mut session = Board::new("blink", &["GPIO0", "GPIO2", "GPIO12"])
        .with(resistor("r1", "GPIO2", "gnd", 10_000.0))
        .open();
    session.advance_to(ms(200));
    assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
    assert!(volts(&session, "GPIO2") > 3.2);
}

/// What the netlist must give an `esp32`, each break by its rule.
#[test]
fn a_rom_or_a_flash_the_chip_cannot_start_from_is_refused() {
    let rule = |board: Board| {
        let found = board.refused();
        assert_eq!(found.len(), 1, "{found:?}");
        let json = serde_json::to_value(&found[0]).unwrap();
        assert_eq!(json["code"], "netlist.firmware");
        json["data"]["rule"].as_str().unwrap().to_string()
    };
    let board = || Board::new("blink", &[]);
    let regions = |keep: &[usize]| {
        let flash = &board().netlist["parts"][1]["firmware"]["flash"];
        json!({ "flash": keep.iter().map(|&k| flash[k].clone()).collect::<Vec<_>>() })
    };
    // No bootloader, then no partition table, then a region twice, then one past the end.
    assert_eq!(rule(board().chip("firmware", regions(&[1, 2, 3]))), "image");
    assert_eq!(rule(board().chip("firmware", regions(&[0, 3]))), "image");
    let twice = regions(&[0, 1, 2, 3, 3]);
    assert_eq!(rule(board().chip("firmware", twice)), "region");
    let mut past = regions(&[0, 1, 2, 3]);
    past["flash"][3]["offset"] = json!((4 << 20) - 16);
    assert_eq!(rule(board().chip("firmware", past)), "region");
    // The bootloader where the ROM should be, and an ELF in place of a flash.
    let bootloader = board().netlist["parts"][1]["firmware"]["flash"][0].clone();
    let blob = json!({ "sha256": bootloader["sha256"], "bytes": bootloader["bytes"] });
    assert_eq!(rule(board().chip("rom", blob.clone())), "rom");
    assert_eq!(
        rule(board().chip("firmware", json!({ "elf": blob }))),
        "rom"
    );
}
