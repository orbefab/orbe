//! `esp32` parts, the classic ESP32, in circuits: what their pads give a net and read from it,
//! their supply and reset pins, and what ends their run.

use std::fs;

use serde_json::{Value, json};

use orbe_model::Time;

use crate::runs::common::repo;
use orbe_engine::blob::{Blobs, Sha256};
use orbe_engine::diagnostic::{Diagnostic, Group};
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

/// `0 V, 3.3 V` and so on at each time, in ms.
fn steps(initial: f64, events: &[(u64, f64)]) -> Value {
    let events: Vec<Value> = (events.iter())
        .map(|&(at, level)| json!({ "t_ps": at * 1_000_000_000, "level": volt(level) }))
        .collect();
    json!({ "kind": "steps", "initial": volt(initial), "events": events })
}

/// ESP32 Series Datasheet v5.3, Table 4-2: the least and the most of each range for no core and
/// both, and halfway for one. The 40 MHz row goes on from the 160 MHz and 80 MHz ones. The deep
/// sleep's row is the one with the RTC timer and memory on. The radio's rows are the peaks of the
/// ESP32-WROOM-32E datasheet v2.1, Table 16.
fn draw() -> Value {
    let amp = |value: f64| json!({ "value": value, "unit": "A" });
    let row = |idle: f64, one: f64, two: f64| json!({ "idle": amp(idle), "one_core": amp(one), "two_cores": amp(two) });
    json!({
        "off": amp(1e-6), "light_sleep": amp(800e-6), "deep_sleep": amp(10e-6), "wifi_rx": amp(0.112),
        "wifi_tx": { "dsss": amp(0.379), "ofdm": amp(0.276), "ht": amp(0.258) },
        "cpu": {
            "mhz_40": row(0.0165, 0.0205, 0.0245), "mhz_80": row(0.020, 0.0255, 0.031),
            "mhz_160": row(0.027, 0.0355, 0.044), "mhz_240": row(0.030, 0.049, 0.068),
        },
    })
}

/// ESP32 Series Datasheet v5.3, Tables 5-1 to 5-3.
fn ratings() -> Value {
    json!({
        "pin_current": { "value": 0.04, "unit": "A", "characterized": true },
        "sdio_current": { "value": 0.02, "unit": "A", "characterized": true },
        "sink_current": { "value": 0.028, "unit": "A", "characterized": true },
        "supply_current": { "value": 1.2, "unit": "A" },
        "rail_margin": volt(0.3), "supply_voltage": volt(3.6), "supply_min": volt(3.0),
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

    /// A supply of `voltage` through `ohms`.
    fn supply(mut self, voltage: Value, ohms: f64) -> Board {
        self.netlist["parts"][0]["voltage"] = voltage;
        self.netlist["parts"][0]["series_resistance"] = ohm(ohms);
        self
    }

    fn chip(mut self, field: &str, value: Value) -> Board {
        self.netlist["parts"][1][field] = value;
        self
    }

    /// The WPA2 network the Wi-Fi sketches join.
    fn network(mut self) -> Board {
        self.netlist["network"] = json!({
            "ssid": "orbe", "bssid": "02:6f:72:62:65:01", "channel": 6,
            "passphrase": "orbe-password", "rssi_dbm": -61,
        });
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

/// Every byte the chip has sent on UART0.
fn all_printed(session: &Session) -> String {
    let (bytes, _) = session
        .serial_since(SerialCursor::default())
        .expect("no byte was forgotten");
    let text: Vec<u8> = bytes.iter().map(|byte| byte.byte).collect();
    String::from_utf8_lossy(&text).into_owned()
}

/// What the chip has printed on `Serial` since its program started, after what its ROM and its
/// bootloader print.
fn printed(session: &Session) -> String {
    let text = all_printed(session);
    match text.rsplit_once("entry 0x400805b4\r\n") {
        Some((_, program)) => program.to_string(),
        None => text,
    }
}

/// When the byte that ends each start of the ROM's banner was sent, in ps.
fn starts(session: &Session) -> Vec<u64> {
    let (bytes, _) = session
        .serial_since(SerialCursor::default())
        .expect("no byte was forgotten");
    let banner = b"ets Jul 29 2019";
    (bytes.windows(banner.len()))
        .filter(|bytes| bytes.iter().map(|byte| byte.byte).eq(*banner))
        .map(|bytes| bytes.last().unwrap().at.as_ps())
        .collect()
}

fn message(diagnostic: &Diagnostic) -> String {
    let json = serde_json::to_value(diagnostic).unwrap();
    json["message"].as_str().unwrap().to_string()
}

/// Each pad at the load the datasheet gives its output or its pull at. ESP32 Series Datasheet
/// v5.3, Table 5-3, has 40 mA out of a pin at 2.64 V, 20 mA out of GPIO16 and 28 mA into one at
/// 0.495 V, each at the most drive strength, and 45 kohm pulls. A pin starts one strength below,
/// which gives half the current. GPIO34 has no pull, so IDF refuses its sketch's `INPUT_PULLUP` and it stays on its
/// load.
#[test]
fn each_pad_gives_its_net_what_the_datasheet_says() {
    let pins = [
        "GPIO4", "GPIO5", "GPIO16", "GPIO18", "GPIO19", "GPIO21", "GPIO32", "GPIO34", "GPIO35",
    ];
    let board = Board::new("pads", &pins)
        .with(resistor("r1", "GPIO4", "gnd", 132.0))
        .with(resistor("r2", "GPIO5", "vcc", 2.805 / 0.014))
        .with(resistor("r3", "GPIO16", "gnd", 264.0))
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

/// ESP32 Series Datasheet v5.3, Section 2.2: GPIO34 to GPIO39 have no pull-up, so the warning on a
/// read one that nothing holds asks for a resistor and never for the pin's own pull-up.
#[test]
fn a_floating_input_only_pin_is_not_told_to_turn_on_a_pull_up() {
    let mut session = Board::new("pads", &["GPIO32", "GPIO35"])
        .with(source("v2", "GPIO32", volt(1.0)))
        .with(json!({
            "name": "c1", "kind": "capacitor", "pins": { "a": "GPIO35", "b": "gnd" },
            "capacitance": { "value": 1e-11, "unit": "F" }, "initial": null,
        }))
        .open();
    session.advance_to(ms(145));
    assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
    let diagnostics = session.diagnostics();
    let found: Vec<String> = (diagnostics.iter())
        .filter(|found| found.code() == "chip.floating_input")
        .map(message)
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].ends_with(
            "add a pull-up or a pull-down resistor, since this pin has no pull-up of its own"
        ),
        "{}",
        found[0]
    );
    assert!(!found[0].contains("with its pull-up off"), "{}", found[0]);
}

/// ESP32 Series Datasheet v5.3, Table IO_MUX's note 8: about 5, 10, 20 and 40 mA, 20 mA where
/// the sketch sets none.
#[test]
fn a_sketch_sets_how_strongly_a_pin_drives() {
    let pins = ["GPIO4", "GPIO16", "GPIO18"];
    let mut session = Board::new("strength", &pins)
        .with(resistor("r1", "GPIO4", "gnd", 66.0))
        .with(resistor("r2", "GPIO16", "gnd", 132.0))
        .with(resistor("r3", "GPIO18", "vcc", 2.805 / 0.028))
        .open();
    let mut found: Vec<[f64; 3]> = Vec::new();
    let mut last = [0.0; 3];
    for at in 100..300 {
        session.advance_to(ms(at));
        assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
        let now = pins.map(|pin| volts(&session, pin));
        let held = (now.iter().zip(last)).all(|(now, last)| (now - last).abs() < 1e-3);
        if held && now[0] > 0.1 && found.last() != Some(&now) {
            found.push(now);
        }
        last = now;
    }
    let of = |halvings: u32| {
        let ohms = |at_most: f64| at_most * f64::from(1 << halvings);
        let high = |load: f64, at_most| 3.3 * load / (load + ohms(at_most));
        let load = 2.805 / 0.028;
        let low = 3.3 * ohms(17.68) / (load + ohms(17.68));
        [high(66.0, 16.5), high(132.0, 33.0), low]
    };
    let expected = [1, 3, 2, 1, 0].map(of);
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for (found, expected) in found.iter().zip(&expected) {
        let close = found
            .iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-3);
        assert!(close, "{found:?} for {expected:?}");
    }
    assert!((found[4][0] - 2.64).abs() < 1e-3, "40 mA at 2.64 V");
}

/// ESP32 Series Datasheet v5.3, Table 5-3 characterizes 40 mA out of a pin but 20 mA out of
/// GPIO16 and GPIO17, and 28 mA into any. Each pin here passes less than the 40 mA.
#[test]
fn a_pin_is_rated_by_its_supply_and_by_which_way_its_current_goes() {
    let mut session = Board::new("pads", &["GPIO4", "GPIO5", "GPIO16", "GPIO32"])
        .chip("ratings", ratings())
        .with(resistor("r1", "GPIO4", "gnd", 66.0))
        .with(resistor("r2", "GPIO5", "vcc", 70.0))
        .with(resistor("r3", "GPIO16", "gnd", 66.0))
        .with(source("v2", "GPIO32", volt(1.0)))
        .open();
    session.advance_to(ms(140));
    assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
    let found: Vec<(String, f64)> = (session.diagnostics().iter())
        .map(|diagnostic| {
            assert_eq!(diagnostic.code(), "rating.current", "{diagnostic:?}");
            let json = serde_json::to_value(diagnostic).unwrap();
            let limit = json["data"]["limit"].as_f64().unwrap();
            (message(diagnostic), limit)
        })
        .collect();
    let expected = [("GPIO5", 0.028), ("GPIO16", 0.02)];
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for (pin, limit) in expected {
        let named = |(name, at): &(String, f64)| name.contains(pin) && *at == limit;
        assert!(found.iter().any(named), "{pin} in {found:?}");
    }
}

#[test]
fn a_flash_pin_put_to_another_use_ends_the_run_by_its_name() {
    let mut session = Board::new("pads", &["GPIO32"])
        .with(source("v2", "GPIO32", volt(1.0)))
        .open();
    session.advance_to(ms(300));
    assert_eq!(session.status(), Status::Faulted);
    let fault = session.fault().unwrap();
    assert_eq!(fault.code(), "chip.flash_pin");
    assert_eq!(fault.group(), Group::BuildProblem);
    let message = message(fault);
    assert!(
        message.starts_with(
            "#u1 took GPIO6, a pin of the flash the sketch runs from, for another use at 0x"
        ) && message.contains(" on the APP CPU, where a real chip crashes, at "),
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

/// `blink` waits in `delay` at 240 MHz, and the ROM runs one core on the 40 MHz crystal. The supply
/// comes through 1 ohm, so its drop is the current.
#[test]
fn the_chip_draws_the_current_of_what_it_does() {
    let mut session = Board::new("blink", &[])
        .supply(volt(3.3), 1.0)
        .chip("draw", draw())
        .open();
    for (at, row) in [(1, 0.0205), (900, 0.030)] {
        session.advance_to(ms(at));
        assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
        let vcc = volts(&session, "vcc");
        let drawn = 3.3 - vcc;
        // Its own draw is a conductance that takes the row's current at 3.3 V.
        let expected = row * vcc / 3.3;
        assert!((drawn - expected).abs() < 1e-5, "{drawn} A at {at} ms");
    }
}

/// A light sleep and a deep one each draw their row, and a pin's leakage beside it. A supply that
/// goes while the chip sleeps turns it off, and starts it anew once it is back.
#[test]
fn the_chip_draws_its_sleeps_rows_and_starts_anew_after_a_cut_in_one() {
    let drawn = |session: &mut Session, from: u64, row: f64| {
        let mut to = from;
        let sleeps = |session: &mut Session, at| {
            session.advance_to(ms(at));
            let vcc = volts(session, "vcc");
            (3.3 - vcc - row * vcc / 3.3).abs() < 1e-7
        };
        while !sleeps(session, to) {
            to += 1;
            assert!(to < from + 400, "{:?}", session.fault());
        }
    };
    let mut light = Board::new("lightsleep", &["GPIO4"])
        .supply(volt(3.3), 1.0)
        .chip("draw", draw())
        .network()
        .open();
    drawn(&mut light, 100, 800e-6);
    let supply = steps(3.3, &[(1000, 0.0), (1500, 3.3)]);
    let mut deep = Board::new("nightlight", &["GPIO18"])
        .supply(supply, 1.0)
        .chip("draw", draw())
        .with(resistor("r1", "GPIO18", "gnd", 100e3))
        .open();
    drawn(&mut deep, 100, 10e-6);
    deep.advance_to(ms(990));
    assert_eq!(starts(&deep).len(), 1);
    deep.advance_to(ms(1400));
    assert!(volts(&deep, "GPIO18") < 1e-3);
    deep.advance_to(ms(1900));
    assert_eq!(starts(&deep).len(), 2);
    assert_eq!(deep.status(), Status::Running, "{:?}", deep.fault());
    assert_eq!(printed(&deep), "power, light off\n");
}

/// 10 mF behind 1 ohm takes 24 ms to 3.0 V, and nothing warns on the way up or down.
#[test]
fn a_slow_supply_starts_the_chip_once_and_its_end_stops_it() {
    let mut session = Board::new("blink", &["GPIO2"])
        .supply(steps(0.0, &[(1, 3.3), (1050, 0.0)]), 1.0)
        .chip("draw", draw())
        .chip("ratings", ratings())
        .with(json!({
            "name": "c1", "kind": "capacitor", "pins": { "a": "vcc", "b": "gnd" },
            "capacitance": { "value": 10e-3, "unit": "F" },
            "initial": volt(0.0),
            "ratings": { "reverse_voltage": null },
        }))
        .open();
    session.advance_to(ms(20));
    assert!(starts(&session).is_empty());
    // Its leakage to each rail holds a pin of a chip in reset halfway.
    let half = volts(&session, "vcc") / 2.0;
    assert!((volts(&session, "GPIO2") - half).abs() < 1e-3);
    session.advance_to(ms(1000));
    assert_eq!(starts(&session).len(), 1);
    assert!(volts(&session, "GPIO2") > 3.0);
    session.advance_to(ms(1300));
    assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
    assert!(volts(&session, "GPIO2") < 0.01);
    assert_eq!(starts(&session).len(), 1);
    assert_eq!(session.diagnostics(), []);
}

/// The Arduino core's level 0 is 2.43 V. Its handler prints and restarts the chip, which it finds
/// too low again until the supply is back.
#[test]
fn a_sagging_supply_browns_the_chip_out_until_it_is_back() {
    let mut session = Board::new("blink", &["GPIO2"])
        .supply(steps(3.3, &[(900, 2.4), (1200, 3.3)]), 1e-3)
        .chip("ratings", ratings())
        .open();
    session.advance_to(ms(890));
    assert!(volts(&session, "GPIO2") > 3.2);
    session.advance_to(ms(1900));
    assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
    let starts = starts(&session);
    assert!(starts.len() >= 3, "{starts:?}");
    assert!(starts.last().unwrap() < &1_400_000_000_000, "{starts:?}");
    let text = all_printed(&session);
    let says = text.matches("Brownout detector was triggered").count();
    assert_eq!(says, starts.len() - 1, "{text}");
    assert!(volts(&session, "GPIO2") > 3.2, "blinks again");
    let found = session.diagnostics();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].code(), "rating.supply_low");
    let message = message(&found[0]);
    assert!(
        message.contains("2.4 V") && message.contains("3 V"),
        "{message}"
    );
}

/// Off in the middle of its run, the chip lets go of its pads, and starts anew as at first.
#[test]
fn a_supply_that_goes_and_returns_starts_the_chip_anew() {
    let mut session = Board::new("blink", &["GPIO2"])
        .supply(steps(3.3, &[(900, 0.0), (1100, 3.3)]), 1e-3)
        .chip("draw", draw())
        .chip("ratings", ratings())
        .open();
    session.advance_to(ms(890));
    assert!(volts(&session, "GPIO2") > 3.2);
    session.advance_to(ms(901));
    assert!(volts(&session, "GPIO2").abs() < 1e-3);
    session.advance_to(ms(1900));
    assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
    let starts = starts(&session);
    assert_eq!(starts.len(), 2, "{starts:?}");
    assert_eq!(starts[1] - starts[0], 1_100_000_000_000, "{starts:?}");
    assert!(volts(&session, "GPIO2") > 3.2, "blinks again");
    assert_eq!(session.diagnostics(), []);
}

/// The 10 kohm and 100 nF Espressif's boards put on EN: 0.75 of the supply after 1.386 ms, and a
/// press of the EN button holds the chip in reset.
#[test]
fn en_holds_the_chip_in_reset_through_its_pull_up_and_capacitor() {
    let mut alone = Board::new("blink", &[]).open();
    alone.advance_to(ms(50));
    let alone = starts(&alone)[0];
    let mut session = Board::new("blink", &["GPIO2", "CHIP_PU"])
        .with(resistor("r1", "vcc", "CHIP_PU", 10_000.0))
        .with(json!({
            "name": "c1", "kind": "capacitor", "pins": { "a": "CHIP_PU", "b": "gnd" },
            "capacitance": { "value": 100e-9, "unit": "F" },
            "initial": volt(0.0),
            "ratings": { "reverse_voltage": null },
        }))
        .with(json!({
            "name": "sw1", "kind": "switch", "pins": { "a": "CHIP_PU", "b": "gnd" },
            "on_resistance": ohm(1.0), "off_resistance": ohm(1e9), "initial": "open",
            "events": [
                { "t_ps": 900_000_000_000u64, "state": "closed" },
                { "t_ps": 950_000_000_000u64, "state": "open" },
            ],
            "bounce": null,
        }))
        .open();
    session.advance_to(ms(890));
    assert!(volts(&session, "GPIO2") > 3.2);
    session.advance_to(ms(910));
    assert!(
        (volts(&session, "GPIO2") - 1.65).abs() < 1e-3,
        "off while EN is low"
    );
    session.advance_to(ms(1300));
    assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
    let starts = starts(&session);
    assert_eq!(starts.len(), 2, "{starts:?}");
    let release = 1e9 * libm::log(4.0);
    for (start, from) in starts.iter().zip([0, 950_000_000_000]) {
        let waited = (start - from - alone) as f64;
        assert!((waited - release).abs() < 0.01 * release, "{waited} ps");
    }
}

/// The capacitor on EN keeps its charge a moment longer than a supply that is cut, and gives it
/// back through the pull-up. That is Espressif's own circuit, so nothing warns of it. A source of
/// its own that holds EN up without the supply does get the warning.
#[test]
fn en_outlives_a_cut_supply_with_no_warning() {
    let warned = |held: bool| {
        let mut board = Board::new("blink", &["GPIO2", "CHIP_PU"])
            .supply(steps(3.3, &[(300, 0.0), (400, 3.3)]), 0.1)
            .chip("ratings", ratings())
            .with(resistor("r1", "vcc", "CHIP_PU", 10_000.0))
            .with(json!({
                "name": "c1", "kind": "capacitor", "pins": { "a": "CHIP_PU", "b": "gnd" },
                "capacitance": { "value": 100e-9, "unit": "F" },
                "initial": null,
                "ratings": { "reverse_voltage": null },
            }));
        if held {
            board.netlist["nets"]
                .as_array_mut()
                .unwrap()
                .push(json!("own"));
            board = board
                .with(source("v2", "own", volt(3.3)))
                .with(resistor("r2", "own", "CHIP_PU", 1_000.0));
        }
        let mut session = board.open();
        session.advance_to(ms(700));
        assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
        assert_eq!(starts(&session).len(), 2);
        let found: Vec<_> = session.diagnostics().iter().map(message).collect();
        found
    };
    assert_eq!(warned(false), [""; 0]);
    let held = warned(true);
    assert!(
        held.iter().any(|found| found.contains("CHIP_PU")),
        "{held:?}"
    );
}

/// One call and calls at random times give one run.
#[test]
fn a_run_in_any_steps_is_the_same_run_over_a_brown_out_and_a_power_cycle() {
    let board = || {
        Board::new("blink", &["GPIO2", "GPIO1"])
            .supply(
                steps(3.3, &[(150, 2.4), (250, 3.3), (400, 0.0), (420, 3.3)]),
                0.5,
            )
            .chip("draw", draw())
            .chip("ratings", ratings())
    };
    let mut whole = board().open();
    whole.advance_to(ms(600));
    assert_eq!(whole.status(), Status::Running, "{:?}", whole.fault());
    assert!(starts(&whole).len() >= 3);
    let mut split = board().open();
    let mut step = 7_654_321;
    while split.now() < ms(600) {
        step = (step * 48_271) % 0x7fff_ffff;
        let to = split.now().as_ps() + step * 4;
        split.advance_to(Time::from_ps(to).min(ms(600)));
        let _ = split.probe();
    }
    assert_eq!(all_printed(&split), all_printed(&whole));
    assert_eq!(starts(&split), starts(&whole));
    assert_eq!(split.diagnostics(), whole.diagnostics());
    for net in ["vcc", "GPIO1", "GPIO2"] {
        assert_eq!(volts(&split, net), volts(&whole, net), "{net}");
    }
}

/// The chip joins the netlist's network and holds an address there, in one call as in many. An
/// access point that goes down takes the address with it.
#[test]
fn a_stock_station_joins_the_network() {
    let whole = std::thread::spawn(|| {
        let mut whole = Board::new("station", &["GPIO2"]).network().open();
        whole.advance_to(ms(5_000));
        whole
    });
    let mut split = Board::new("station", &["GPIO2"]).network().open();
    let mut step = 7_654_321;
    while split.now() < ms(5_000) {
        assert_eq!(split.status(), Status::Running, "{:?}", split.fault());
        step = (step * 48_271) % 0x7fff_ffff;
        let to = split.now().as_ps() + step * 16;
        split.advance_to(Time::from_ps(to).min(ms(5_000)));
    }
    let mut whole = whole.join().unwrap();
    assert_eq!(whole.status(), Status::Running, "{:?}", whole.fault());
    assert_eq!(whole.diagnostics(), []);
    let text = "ready\r\nmode 1\nscan 1\nap orbe ch 6 rssi -61 auth 3\nip 192.168.1.100\n";
    assert_eq!(printed(&whole), text);
    let ip = std::net::Ipv4Addr::new(192, 168, 1, 100);
    assert_eq!(whole.joined_ip("u1"), Some(ip));
    assert_eq!(all_printed(&split), all_printed(&whole));
    assert_eq!(split.network_since(0), whole.network_since(0));
    whole.set_network_up(false).unwrap();
    whole.advance_to(ms(5_100));
    assert_eq!(whole.joined_ip("u1"), None);
}

/// Without a network the chip has no radio.
#[test]
fn a_station_with_no_network_ends_at_the_radio() {
    let mut session = Board::new("station", &["GPIO2"]).open();
    session.advance_to(ms(600));
    let fault = session.fault().expect("the radio ends the run");
    let fault = format!("{fault:?}");
    assert!(fault.contains("peripheral: \"Wi-Fi\""), "{fault}");
}

/// Behind 1 ohm the supply of a chip with `draw` sags by the current of the row the station
/// stands in: a core at 240 MHz before the radio is on, then receiving, and a frame at 1 Mbps on
/// the air. The station joins and prints what it does with no `draw`, and a run in many calls is
/// the same.
#[test]
fn a_station_with_a_draw_joins_and_draws_the_radios_rows() {
    let open = || {
        let board = Board::new("station", &["GPIO2"]).network();
        let mut session = board.supply(volt(3.3), 1.0).chip("draw", draw()).open();
        session.advance_to(ms(400));
        session
    };
    let mut fine = open();
    let mut rows = std::collections::BTreeSet::new();
    let currents = [
        ("receive", 0.112),
        ("a frame at 1 Mbps", 0.379),
        ("one core", 0.049),
    ];
    // Finer than the 192 us preamble of a frame at 1 Mbps.
    while fine.now() < ms(1_700) {
        fine.advance_to(Time::from_ps(fine.now().as_ps() + 100_000_000));
        let sagged = volts(&fine, "vcc");
        // The draw is a conductance, so it follows the supply it sags.
        let row = currents.iter().find(|(_, amps)| {
            let expected = 3.3 / (1.0 + amps / 3.3);
            (sagged - expected).abs() < 2e-3
        });
        rows.extend(row.map(|(name, _)| *name));
    }
    assert_eq!(fine.status(), Status::Running, "{:?}", fine.fault());
    assert_eq!(rows.len(), currents.len(), "{rows:?}");
    let mut whole = open();
    whole.advance_to(ms(1_700));
    assert_eq!(volts(&fine, "vcc"), volts(&whole, "vcc"));
    assert_eq!(all_printed(&fine), all_printed(&whole));
    assert_eq!(fine.network_since(0), whole.network_since(0));
    whole.advance_to(ms(5_000));
    assert_eq!(whole.status(), Status::Running, "{:?}", whole.fault());
    assert_eq!(whole.diagnostics(), []);
    let text = "ready\r\nmode 1\nscan 1\nap orbe ch 6 rssi -61 auth 3\nip 192.168.1.100\n";
    assert_eq!(printed(&whole), text);
}
