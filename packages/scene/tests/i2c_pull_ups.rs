//! A bus whose released line sits past a pin's ceiling runs as records on an ATmega328P, on a board
//! with nothing more on it than sensors, capacitors and resistors to ground. Its warnings count the
//! time over as the edges do, without the lows the line no longer shows. In any other circuit it
//! keeps its edges. The line's level counts the module's pull-ups and the ATmega328P's own pull-ups to 5 V, which
//! `Wire.begin()` turns on. Each case is checked against the run on edges at a commit before that
//! bus could run as records, with the same cut.
//!
//! A module's bus runs as records whatever feeds the module, and one with no supply does not
//! answer there either.

use orbe_engine::Session;
use orbe_engine::coverage::{Covering, coverage};
use orbe_engine::display::lit_count;
use orbe_engine::name::{Name, Ref};
use orbe_engine::netlist::{parse, parse_with};
use orbe_model::Time;
use orbe_scene::Files;

use crate::common;

/// The `nano-oled` Block's resolved scene cut at 300 ms, with `edit` applied to each part.
fn nano_oled(edit: impl Fn(&mut serde_json::Value)) -> orbe_engine::netlist::Netlist {
    nano_oled_with(&[], edit)
}

/// [`nano_oled`] with `parts` beside the scene's own, whose nets join the scene's.
fn nano_oled_with(
    parts: &[serde_json::Value],
    edit: impl Fn(&mut serde_json::Value),
) -> orbe_engine::netlist::Netlist {
    let scene = common::repo().join("blocks/nano-oled/scene.jsonc");
    let read = orbe_scene::read(&Files::disk(), &scene).unwrap_or_else(|e| panic!("{e:#?}"));
    let mut json: serde_json::Value = serde_json::from_str(&read.json).unwrap();
    for part in json["parts"].as_array_mut().unwrap() {
        edit(part);
    }
    for part in parts {
        for net in part["pins"].as_object().unwrap().values() {
            let nets = json["nets"].as_array_mut().unwrap();
            if !nets.contains(net) {
                nets.push(net.clone());
            }
        }
        json["parts"].as_array_mut().unwrap().push(part.clone());
    }
    json["analysis"]["transient"]["stop_ps"] = 300_000_000_000u64.into();
    parse(&serde_json::to_vec(&json).unwrap()).unwrap()
}

pub(crate) fn armed(netlist: &orbe_engine::netlist::Netlist) -> bool {
    (coverage(netlist).iter()).any(|covered| covered.kind == Covering::I2cRecords)
}

/// Each `rating.voltage` warning of the run as its ref, its start and its time past the ceiling,
/// the "for" time its message gives.
fn over(netlist: &orbe_engine::netlist::Netlist) -> Vec<(String, u64, f64)> {
    let results = orbe_engine::simulate(netlist);
    (results.diagnostics().iter())
        .map(|d| serde_json::to_value(d).unwrap())
        .filter(|d| d["code"] == "rating.voltage")
        .map(|d| {
            let over = d["data"]["over_ps"].as_f64().unwrap();
            let start = d["t_ps"].as_u64().unwrap();
            (d["refs"][0].as_str().unwrap().to_string(), start, over)
        })
        .collect()
}

/// `found` against the run on edges, `(ref, start, over)`. A start keeps the 9 ns a warning's
/// time keeps, as docs/engine/bars.md sets it, and a time past the ceiling 0.01%.
fn assert_edges(found: &[(String, u64, f64)], edges: &[(&str, u64, f64)]) {
    assert_eq!(found.len(), edges.len(), "{found:?}");
    for ((found_ref, start, over), &(want_ref, want_start, want)) in found.iter().zip(edges) {
        assert_eq!(found_ref, want_ref);
        assert!(
            start.abs_diff(want_start) <= 9_000,
            "{found_ref} starts at {start} against {want_start}"
        );
        assert!(
            (over - want).abs() <= 1e-4 * want,
            "{found_ref} {over} against {want}"
        );
    }
}

/// The display's lines sit at 5 V, clearly over its limit whatever its own rail does.
#[test]
fn five_volt_pull_ups_on_a_3v3_display_warn_as_on_its_edges() {
    let scene = common::repo().join("blocks/nano-oled/scene.jsonc");
    let read = orbe_scene::read(&Files::disk(), &scene).unwrap_or_else(|e| panic!("{e:#?}"));
    let mut json: serde_json::Value = serde_json::from_str(&read.json).unwrap();
    for part in json["parts"].as_array_mut().unwrap() {
        if part["name"] == "oled__r1" || part["name"] == "oled__r2" {
            assert_eq!(part["pins"]["a"], "oled__display__BS1");
            part["pins"]["a"] = "nano__5V".into();
        }
    }
    json["analysis"]["transient"]["stop_ps"] = 300_000_000_000u64.into();
    told_as_on_the_edges_of(json, &read.blobs, ["nano__A4", "nano__A5"]);
}

/// The `nano-oled` Block with its module's pull-ups at 10 kohm and the bus at 800 kHz while the
/// display draws. The idle line sits at about 3.67 V, past the display's 3.6 V ceiling. The
/// module's regulator takes no current back, so before the display draws the lines lift its rail,
/// and the ceiling with it, and each low pulls them down again.
#[test]
fn ten_kohm_pull_ups_on_a_rail_nothing_loads_keep_the_bus_on_its_edges() {
    let firmware = std::fs::read_to_string(
        common::repo().join("packages/engine/tests/firmware/sketch/ssd1306_800k.hex"),
    )
    .unwrap();
    let netlist = nano_oled(|part| {
        if part["name"] == "oled__r1" || part["name"] == "oled__r2" {
            part["resistance"]["value"] = 10_000.into();
        }
        if part["name"] == "nano__mcu" {
            part["firmware"] = firmware.clone().into();
        }
    });
    assert!(!armed(&netlist));
    let edges = [
        ("#oled__display.pin.SCL", 188_302_875_000, 98_463_624_999.0),
        ("#oled__display.pin.SDA", 188_309_000_000, 99_788_312_499.0),
    ];
    assert_edges(&over(&netlist), &edges);
}

/// The supply and pull-ups of a GY-BMP280 on a board's `3V3`.
pub(crate) const GY_BMP280: (&str, &str) =
    (r#""m": { "type": "gy-bmp280" }"#, r#"["b.3V3", "m.VCC"]"#);

/// A GY-BMP280 on a Nano's `3V3`, whose 10 kohm pull-ups and the chip's own to 5 V hold the idle
/// lines over the sensor's supply by more than its 0.3 V, with the stock Adafruit sketch. The
/// Nano's USB chip draws what the lines push into that rail. The warnings start when they do on
/// the edges and count the same time, though the bus sends whole bytes.
#[test]
fn a_gy_bmp280_on_a_nano_runs_as_records_and_warns_as_on_its_edges() {
    let netlist = module_on("nano", GY_BMP280.0, GY_BMP280.1, "bmp280", 100);
    assert!(armed(&netlist));
    let edges = [
        ("#m__u__sensor.pin.SDI", 66_544_187_500, 29_868_975_000.0),
        ("#m__u__sensor.pin.SCK", 66_547_812_500, 29_330_187_500.0),
    ];
    assert_edges(&over(&netlist), &edges);
}

/// A sketch turns the chip's pull-ups on while a line is low, so that line passes the ceiling in the
/// solution at once and warns only from its next rise: `SDA` in a byte's zeros, and `SCL` while the
/// sketch waits after an ACK, where the sensor has let `SDA` go and `SDA` alone is over.
#[test]
fn a_line_that_passes_the_ceiling_while_low_warns_from_its_next_rise() {
    // The sketch's first two transfers, the first with the pull-ups on in the byte, and the second
    // after it.
    let (mut json, blobs) = module_json("nano", GY_BMP280.0, GY_BMP280.1, "i2c_pull_ups_late");
    json["analysis"]["transient"]["stop_ps"] = 67_000_000_000u64.into();
    told_as_on_edges(json, &blobs);
}

/// A sketch at 400 kHz prints while each byte goes out, so the ends of printed bytes fall
/// between the lines' edges, some right before a message to the sensor ends.
#[test]
fn a_sketch_that_prints_while_the_bus_runs_counts_the_time_over_as_the_edges_do() {
    let netlist = module_on("nano", GY_BMP280.0, GY_BMP280.1, "i2c_by_hand", 68);
    assert!(armed(&netlist));
    let edges = [
        ("#m__u__sensor.pin.SDI", 66_166_375_000, 1_317_312_500.0),
        ("#m__u__sensor.pin.SCK", 66_169_625_000, 365_812_500.0),
    ];
    assert_edges(&over(&netlist), &edges);
}

/// What a run prints, and each warning's code, refs, start and time over.
pub(crate) type Told = (String, Vec<(String, serde_json::Value, u64, Option<f64>)>);

/// What the run of `json` tells, and whether its bus sent records.
pub(crate) fn told(json: &serde_json::Value, blobs: &orbe_engine::blob::Blobs) -> (Told, bool) {
    let (told, records, _) = told_and_ended(json, blobs);
    (told, records)
}

/// As [`told`], with what ended the run early.
pub(crate) fn told_and_ended(
    json: &serde_json::Value,
    blobs: &orbe_engine::blob::Blobs,
) -> (Told, bool, Option<serde_json::Value>) {
    let netlist =
        parse_with(json.to_string().as_bytes(), blobs).unwrap_or_else(|e| panic!("{e:?}"));
    let mut session = Session::open(netlist).unwrap_or_else(|e| panic!("{e:?}"));
    let stop = json["analysis"]["transient"]["stop_ps"].as_u64().unwrap();
    session.advance_to(Time::from_ps(stop));
    let (bytes, _) = session.serial_since(Default::default()).unwrap();
    let printed = bytes.iter().map(|sent| char::from(sent.byte)).collect();
    let warned = (session.diagnostics().iter())
        .map(|d| serde_json::to_value(d).unwrap())
        .map(|d| {
            let code = d["code"].as_str().unwrap().to_string();
            let start = d["t_ps"].as_u64().unwrap_or(0);
            let over = d["data"]["over_ps"].as_f64();
            (code, d["refs"].clone(), start, over)
        })
        .collect();
    let ended = session.fault().map(|d| serde_json::to_value(d).unwrap());
    ((printed, warned), session.sent_i2c_records(), ended)
}

/// Keeps the bus of `json` on its edges, by 10 Tohm to ground on each of `lines`.
pub(crate) fn keep_on_edges(json: &mut serde_json::Value, lines: [&str; 2]) {
    let parts = json["parts"].as_array_mut().unwrap();
    parts.extend(lines.map(|line| resistor(line, "GND", 1e13)));
}

/// How two runs differ, past the bars [`assert_edges`] keeps.
pub(crate) fn differ(found: &Told, edges: &Told) -> Option<String> {
    let same = found.0 == edges.0
        && found.1.len() == edges.1.len()
        && found.1.iter().zip(&edges.1).all(|(found, want)| {
            let (over, edge) = (found.3.unwrap_or(0.0), want.3.unwrap_or(0.0));
            (&found.0, &found.1) == (&want.0, &want.1)
                && found.2.abs_diff(want.2) <= 9_000
                && (over - edge).abs() <= 1e-4 * edge
        });
    (!same).then(|| format!("{found:?} against {edges:?}"))
}

/// `json` run as records, and again on its edges. Both print and warn the same, within the bars
/// [`assert_edges`] keeps. Gives what they print.
fn told_as_on_edges(json: serde_json::Value, blobs: &orbe_engine::blob::Blobs) -> String {
    told_as_on_the_edges_of(json, blobs, ["b__A4", "b__A5"])
}

fn told_as_on_the_edges_of(
    mut json: serde_json::Value,
    blobs: &orbe_engine::blob::Blobs,
    lines: [&str; 2],
) -> String {
    let (found, records) = told(&json, blobs);
    assert!(records);
    keep_on_edges(&mut json, lines);
    let (edges, records) = told(&json, blobs);
    assert!(!records);
    if let Some(apart) = differ(&found, &edges) {
        panic!("{apart}");
    }
    found.0
}

/// A sensor in the middle of a byte of zeros holds `SDA` low when the chip lets the bus go, by a
/// repeated START, a cleared `TWEN` or a watchdog reset, and it holds on until it has its clocks.
/// The next transfer then loses arbitration, 38, and the sketch reads no chip ID, on a bus past
/// the sensor's ceiling and on one inside it, on a Nano and an Uno.
#[test]
fn a_sensor_that_holds_sda_when_the_chip_lets_go_sticks_the_bus() {
    let five_volts = r#"["b.5V", "m.VCC"]"#;
    for (board, wire) in [
        ("nano", GY_BMP280.1),
        ("nano", five_volts),
        ("uno", five_volts),
    ] {
        let (mut json, blobs) = module_json(board, GY_BMP280.0, wire, "i2c_held");
        json["analysis"]["transient"]["stop_ps"] = 160_000_000_000u64.into();
        let printed = told_as_on_edges(json, &blobs);
        let id: Vec<bool> = printed.lines().map(|line| line.ends_with("58")).collect();
        assert_eq!(
            id,
            [true, false, false, true, false, true, false],
            "{printed}"
        );
    }
}

/// The reset button pressed while the sketch reads the sensor: the lines the chip holds low rise
/// where the reset moves its pads, one cycle after it, so the bus warns as on its edges.
#[test]
fn a_reset_button_in_a_transfer_warns_as_on_the_edges() {
    for us in [66_405_u64, 66_415, 66_440] {
        let (mut json, blobs) = module_json("nano", GY_BMP280.0, GY_BMP280.1, "i2c_by_hand");
        json["analysis"]["transient"]["stop_ps"] = 66_700_000_000u64.into();
        let parts = json["parts"].as_array_mut().unwrap();
        parts.push(press("b__RESET", us * 1000));
        told_as_on_edges(json, &blobs);
    }
}

/// The same on an ESP32-S3. In two of these the sensor is inside a byte and holds `SDA`, and what it
/// does with the lines the reset let go is a `chip.protocol` warning.
#[test]
fn a_reset_button_in_an_esp32s3s_transfer_warns_as_on_the_edges() {
    let (json, blobs) = two_buses_json(
        &[("m", "gy-521")],
        "b.GPIO9-m.SCL b.GPIO8-m.SDA b.3V3-m.VCC b.GND-m.GND",
    );
    for ns in [9_396_400, 9_440_000, 9_486_400] {
        let mut json = json.clone();
        json["analysis"]["transient"]["stop_ps"] = 10_000_000_000u64.into();
        json["parts"]
            .as_array_mut()
            .unwrap()
            .push(press("b__RST", ns));
        told_as_on_the_edges_of(json, &blobs, ["b__GPIO8", "b__GPIO9"]);
    }
}

/// A reset lets `SCL` rise in the middle of a bit, which makes its 100 kHz clock no faster. Lines that
/// rise in time for that clock, and not for a 400 kHz one, don't warn. Lines too slow for it still do.
#[test]
fn a_reset_in_the_middle_of_a_bit_does_not_make_the_clock_look_faster() {
    let s3 = two_buses_json(
        &[("m", "gy-521")],
        "b.GPIO9-m.SCL b.GPIO8-m.SDA b.3V3-m.VCC b.GND-m.GND",
    );
    let block = common::repo().join("blocks/esp32-bmp280-oled/scene.jsonc");
    let read = orbe_scene::read(&Files::disk(), &block).unwrap_or_else(|e| panic!("{e:#?}"));
    let esp32 = (serde_json::from_str(&read.json).unwrap(), read.blobs);
    let slow = |of: &(serde_json::Value, orbe_engine::blob::Blobs),
                lines: [&str; 2],
                farads: f64,
                (reset, ns): (&str, u64)| {
        let mut json = of.0.clone();
        for line in lines {
            json["wiring"][line] = farads.into();
        }
        json["analysis"]["transient"]["max_step_ps"] = 1_000_000_000u64.into();
        json["analysis"]["transient"]["stop_ps"] = ((ns + 100_000) * 1000).into();
        json["parts"].as_array_mut().unwrap().push(press(reset, ns));
        let mut edges = json.clone();
        keep_on_edges(&mut edges, lines);
        [json, edges].map(|json| {
            let ((_, warned), _) = told(&json, &of.1);
            let slow = warned.iter().filter(|warned| warned.0 == "net.slow_edge");
            slow.count()
        })
    };
    for after in [1_100, 3_300] {
        for (of, lines, reset, ns) in [
            (&s3, ["b__GPIO8", "b__GPIO9"], "b__RST", 9_400_000),
            (
                &esp32,
                ["board__GPIO32", "board__GPIO33"],
                "board__EN",
                206_060_000,
            ),
        ] {
            let slow = |farads| slow(of, lines, farads, (reset, ns + after));
            assert_eq!(slow(150e-12), [0, 0], "{reset}, {after} ns on");
            assert_eq!(slow(500e-12), [2, 2], "{reset}, {after} ns on");
        }
    }
}

/// A button to ground on `net`, pressed at `ns`.
fn press(net: &str, ns: u64) -> serde_json::Value {
    serde_json::json!({ "name": "press", "kind": "switch", "pins": { "a": net, "b": "GND" },
        "on_resistance": { "value": 0.1, "unit": "ohm" },
        "off_resistance": { "value": 1e9, "unit": "ohm" },
        "initial": "open", "bounce": null,
        "events": [{ "t_ps": ns * 1000, "state": "closed" }] })
}

/// A resistor of `ohms` from `a` to `b`.
pub(crate) fn resistor(a: &str, b: &str, ohms: f64) -> serde_json::Value {
    serde_json::json!({ "name": format!("r_{a}_{b}"), "kind": "resistor",
        "pins": { "a": a, "b": b }, "ratings": { "power": null },
        "resistance": { "value": ohms, "unit": "ohm" } })
}

/// The GY-BMP280 on the Nano's `3V3` with `parts` beside it, to 70 ms.
fn nano_beside(parts: &[serde_json::Value]) -> orbe_engine::netlist::Netlist {
    let (mut json, blobs) = module_json("nano", GY_BMP280.0, GY_BMP280.1, "bmp280");
    json["analysis"]["transient"]["stop_ps"] = 70_000_000_000u64.into();
    add(&mut json, parts);
    parse_with(json.to_string().as_bytes(), &blobs).unwrap()
}

/// Puts `parts` in `json`, and the nets they are on.
fn add(json: &mut serde_json::Value, parts: &[serde_json::Value]) {
    for part in parts {
        for net in part["pins"].as_object().unwrap().values() {
            let nets = json["nets"].as_array_mut().unwrap();
            if !nets.contains(net) {
                nets.push(net.clone());
            }
        }
        json["parts"].as_array_mut().unwrap().push(part.clone());
    }
}

/// A Nano on `volts` at its `VIN` with 60 ohm on its 5 V, and two modules on its bus. At 9 V its
/// regulator turns half a watt to heat, and at 24 V twice the 1.1 W it may. No whole byte shows what
/// each low adds, which decides whether and when the warning comes, so there the bus keeps its edges.
#[test]
fn a_regulator_near_its_power_keeps_the_bus_on_its_edges_and_warns() {
    let (json, blobs) = module_json(
        "nano",
        r#""m": { "type": "lcd1602-i2c" }, "n": { "type": "gy-521" }"#,
        r#"["b.5V", "m.VCC"], ["b.5V", "n.VCC"], ["b.GND", "n.GND"], ["b.A5", "n.SCL"], ["b.A4", "n.SDA"]"#,
        "i2c_display_and_sensor",
    );
    for (volts, warns) in [(9.0, false), (24.0, true)] {
        let mut json = json.clone();
        let parts = json["parts"].as_array_mut().unwrap();
        parts.retain(|part| part["name"] != "usb__host");
        add(&mut json, &[battery(volts), resistor("b__5V", "GND", 60.0)]);
        json["analysis"]["transient"]["stop_ps"] = 67_000_000_000u64.into();
        let netlist = parse_with(json.to_string().as_bytes(), &blobs).unwrap();
        assert_eq!(armed(&netlist), !warns);
        let ((_, warned), _) = told(&json, &blobs);
        let power = warned.iter().any(|(code, ..)| code == "rating.power");
        assert_eq!(power, warns, "{warned:?}");
    }
}

/// A battery of `volts` on the Nano's `VIN`.
fn battery(volts: f64) -> serde_json::Value {
    serde_json::json!({ "name": "battery", "kind": "voltage_source",
        "pins": { "p": "b__VIN", "n": "GND" }, "voltage": { "value": volts, "unit": "V" },
        "series_resistance": { "value": 1.7, "unit": "ohm" } })
}

/// A resistor on `3V3` that may take 0.1 W does nothing to the bus, and one that may take 0.2 mW
/// passes that at 0.2 mW. The limits come from the parts, so the bus keeps its edges there.
#[test]
fn any_part_near_its_own_limit_keeps_the_bus_on_its_edges() {
    let rated = |watts: f64| {
        let mut part = resistor("b__3V3", "GND", 47e3);
        part["ratings"]["power"] = serde_json::json!({ "value": watts, "unit": "W" });
        part
    };
    assert!(armed(&nano_beside(&[rated(0.1)])));
    assert!(!armed(&nano_beside(&[rated(0.2e-3)])));
}

/// A module behind a switch that opens in the middle of a transfer and closes again. While it has
/// no supply its lines hang between the levels, and what the sketch reads there and the warnings
/// come from the pads. With the switch closed for good the bus sends whole bytes.
#[test]
fn a_switch_in_a_modules_supply_tells_the_same_as_on_the_edges() {
    let (mut json, blobs) = module_json(
        "nano",
        r#""m": { "type": "gy-521" }, "k": { "type": "tactile-switch-6mm", "bounce": null }"#,
        r#"["b.5V", "k.a"], ["k.b", "m.VCC"]"#,
        "i2c_display_and_sensor",
    );
    json["analysis"]["transient"]["stop_ps"] = 95_000_000_000u64.into();
    turn(&mut json, "closed", &[]);
    assert!(told(&json, &blobs).1);
    turn(
        &mut json,
        "closed",
        &[(72_037_300, "open"), (81_013_000, "closed")],
    );
    told_as_on_edges(json, &blobs);
}

/// A supply that falls in the run leaves the lines weak, so the bus keeps its edges.
#[test]
fn a_falling_supply_keeps_the_bus_on_its_edges() {
    let module = (r#""m": { "type": "gy-521" }"#, r#"["b.5V", "m.VCC"]"#);
    let (mut json, blobs) = module_json("nano", module.0, module.1, "bmp280");
    let parts = json["parts"].as_array_mut().unwrap();
    parts.retain(|part| part["name"] != "usb__host");
    let mut vin = battery(9.0);
    let armed_on = |vin: &serde_json::Value| {
        let mut json = json.clone();
        add(&mut json, std::slice::from_ref(vin));
        armed(&parse_with(json.to_string().as_bytes(), &blobs).unwrap())
    };
    assert!(armed_on(&vin));
    let volts = |volts: f64| serde_json::json!({ "value": volts, "unit": "V" });
    vin["voltage"] = serde_json::json!({ "kind": "steps", "initial": volts(9.0),
        "events": [{ "t_ps": 72_000_000_000u64, "level": volts(0.0) }] });
    assert!(!armed_on(&vin));
}

/// Sets the switch `k` of `json`: how it starts, and each move, in nanoseconds.
pub(crate) fn turn(json: &mut serde_json::Value, initial: &str, moves: &[(u64, &str)]) {
    let parts = json["parts"].as_array_mut().unwrap().iter_mut();
    for part in parts.filter(|part| part["name"] == "k" && part["kind"] == "switch") {
        let event =
            |&(ns, state): &(u64, &str)| serde_json::json!({ "t_ps": ns * 1000, "state": state });
        part["initial"] = initial.into();
        part["events"] = moves.iter().map(event).collect();
    }
}

fn capacitor(net: &str, farads: f64) -> serde_json::Value {
    serde_json::json!({ "name": format!("c_{net}"), "kind": "capacitor",
        "pins": { "a": net, "b": "GND" }, "initial": null,
        "capacitance": { "value": farads, "unit": "F" } })
}

/// 100 uF on the 5 V beside a display and a sensor holds what a transfer's lows took until the
/// sketch reads an analog voltage against it, 0.8 mV off. 1 uF gives it back in time.
#[test]
fn a_large_capacitor_beside_two_modules_keeps_the_bus_on_its_edges() {
    let (json, blobs) = module_json(
        "nano",
        r#""m": { "type": "oled-ssd1306-128x64" }, "n": { "type": "gy-521" }"#,
        r#"["b.5V", "m.VCC"], ["b.5V", "n.VCC"], ["b.GND", "n.GND"], ["b.A5", "n.SCL"], ["b.A4", "n.SDA"]"#,
        "i2c_then_analog",
    );
    for (farads, records) in [(1e-6, true), (100e-6, false)] {
        let mut json = json.clone();
        add(&mut json, &[capacitor("b__5V", farads)]);
        let netlist = parse_with(json.to_string().as_bytes(), &blobs).unwrap();
        assert_eq!(armed(&netlist), records, "{farads} F");
    }
}

/// A timer starts conversions of the 1.1 V reference against the 5 V supply at any moment of a
/// transfer. Each low takes about 1 mV from that supply, which at 4.771 V turns some codes over, so
/// the bus moves its pads while the chip may measure.
#[test]
fn an_analog_reading_inside_a_transfer_is_the_one_the_edges_give() {
    let module = (r#""m": { "type": "gy-521" }"#, r#"["b.5V", "m.VCC"]"#);
    let (mut json, blobs) = module_json("nano", module.0, module.1, "i2c_while_analog");
    json["analysis"]["transient"]["stop_ps"] = 85_000_000_000u64.into();
    let mut parts = json["parts"].as_array_mut().unwrap().iter_mut();
    let host = parts.find(|part| part["name"] == "usb__host").unwrap();
    host["voltage"]["value"] = 4.771.into();
    told_as_on_edges(json, &blobs);
}

/// Capacitors and resistors on a rail or a pin may stand beside the module, up to what the rail's
/// regulator gives.
#[test]
fn capacitors_and_resistors_may_share_the_rails() {
    let on = |parts: &[serde_json::Value]| armed(&nano_beside(parts));
    // The CH340G behind a Nano's `3V3` gives 34.8 mA.
    assert!(on(&[resistor("b__3V3", "GND", 1000.0)]));
    assert!(!on(&[resistor("b__3V3", "GND", 100.0)]));
    assert!(on(&[capacitor("b__3V3", 100e-6), capacitor("b__5V", 1e-6)]));
    assert!(on(&[
        resistor("b__5V", "out", 47e3),
        capacitor("out", 470e-6)
    ]));
    for net in ["b__D9", "b__A0"] {
        assert!(on(&[resistor(net, "b__5V", 100e3)]), "{net}");
    }
}

/// 47 ohm on the Nano's 5 V pulls the idle lines down to 6 mV over the sensor's limit, 3.60 V both.
/// On the edges each low dips the sensor's supply by 0.4 mV, which takes the limit to 3.59 V, so
/// the lines are over. Nothing shows that dip as records, so the bus keeps its edges and warns. At
/// 94 ohm what the chip's pins leak, 5.5 Mohm to each rail, makes the difference.
#[test]
fn a_line_too_close_to_its_ceiling_to_tell_keeps_the_bus_on_its_edges_and_warns() {
    let netlist = nano_beside(&[resistor("b__5V", "GND", 47.0)]);
    assert!(!armed(&netlist));
    assert!(!armed(&nano_beside(&[resistor("b__5V", "GND", 94.0)])));
    let mut warned: Vec<String> = over(&netlist).into_iter().map(|(pin, ..)| pin).collect();
    warned.sort_unstable();
    assert_eq!(warned, ["#m__u__sensor.pin.SCK", "#m__u__sensor.pin.SDI"]);
}

/// A button moves a rail in the run, however little it loads it.
#[test]
fn a_load_that_switches_keeps_the_bus_on_its_edges() {
    let button = serde_json::json!({ "name": "k", "kind": "switch",
        "pins": { "a": "b__5V", "b": "load" },
        "on_resistance": { "value": 0.1, "unit": "ohm" },
        "off_resistance": { "value": 1e9, "unit": "ohm" },
        "initial": "open", "events": [{ "t_ps": 68_000_000_000u64, "state": "closed" }],
        "bounce": null });
    let parts = [button, resistor("load", "GND", 100e3)];
    assert!(!armed(&nano_beside(&parts)));
}

/// Pixels on `3V3` draw what the sketch lights, which the build doesn't know, so they are no load of
/// 0 A and the bus keeps its edges.
#[test]
fn a_part_whose_draw_the_build_cannot_name_keeps_the_bus_on_its_edges() {
    let parts = format!(r#"{}, "px": {{ "type": "neopixel-stick-8" }}"#, GY_BMP280.0);
    let pixels = r#"["b.3V3", "px.5V"], ["b.GND", "px.GND"], ["b.D6", "px.DIN"]"#;
    let wires = format!("{}, {pixels}", GY_BMP280.1);
    assert!(!armed(&module_on("nano", &parts, &wires, "bmp280", 100)));
}

/// With a second supply the bus tells what its edges do, wherever that supply is: behind a resistor
/// or a diode, far below ground, or hung from the 5 V rail.
#[test]
fn a_second_supply_tells_the_same_as_on_the_edges() {
    let source = |n: &str, volts: f64, ohms: f64| {
        serde_json::json!({ "name": "battery", "kind": "voltage_source",
            "pins": { "p": "pack", "n": n }, "voltage": { "value": volts, "unit": "V" },
            "series_resistance": { "value": ohms, "unit": "ohm" } })
    };
    let diode = serde_json::json!({ "name": "d", "kind": "diode",
        "pins": { "anode": "lift", "cathode": "b__3V3" },
        "saturation_current": { "value": 2.1308e-6, "unit": "A" },
        "emission_coefficient": { "value": 0.97642, "unit": "1" },
        "series_resistance": { "value": 0.091562, "unit": "ohm" },
        "ratings": { "current": null, "power": null } });
    for parts in [
        vec![source("GND", 3.7, 1.0), resistor("pack", "b__5V", 10.0)],
        vec![source("GND", 5.5, 1.0), resistor("pack", "b__5V", 10.0)],
        vec![source("GND", -300.0, 1.0), resistor("pack", "b__5V", 5.1e3)],
        vec![
            source("b__5V", -50.0, 100.0),
            resistor("pack", "GND", 100e3),
            resistor("b__5V", "GND", 47.0),
        ],
        vec![
            source("GND", 9.0, 1.7),
            resistor("pack", "lift", 640.0),
            capacitor("lift", 10e-6),
            diode,
        ],
    ] {
        let (mut json, blobs) = module_json("nano", GY_BMP280.0, GY_BMP280.1, "i2c_by_hand");
        json["analysis"]["transient"]["stop_ps"] = 66_900_000_000u64.into();
        add(&mut json, &parts);
        let (found, records) = told(&json, &blobs);
        println!("{records} {parts:?}");
        keep_on_edges(&mut json, ["b__A4", "b__A5"]);
        assert_eq!(differ(&found, &told(&json, &blobs).0), None, "{parts:?}");
    }
}

/// A 9 V battery on the Nano's `VIN` feeds the board, with nothing in its USB socket or beside it.
#[test]
fn a_nano_on_a_battery_sends_whole_bytes() {
    for usb in [false, true] {
        let (mut json, blobs) = module_json("nano", GY_BMP280.0, GY_BMP280.1, "i2c_by_hand");
        json["analysis"]["transient"]["stop_ps"] = 66_900_000_000u64.into();
        let parts = json["parts"].as_array_mut().unwrap();
        parts.retain(|part| usb || part["name"] != "usb__host");
        parts.push(battery(9.0));
        told_as_on_edges(json, &blobs);
    }
}

/// A sleeping OLED on a Nano's `3V3`, whose rail the chip's 5 V pull-ups lift over its regulator's
/// input, has its supply all the same, so its whole run is as records.
#[test]
fn a_rail_the_chips_pull_ups_lift_is_no_lost_supply() {
    let oled = r#""m": { "type": "oled-ssd1306-128x64" }"#;
    let wire = r#"["b.3V3", "m.VCC"]"#;
    let (json, blobs) = module_json("nano", oled, wire, "i2c_display_and_sensor");
    let steps = |edges: bool| {
        let mut json = json.clone();
        if edges {
            keep_on_edges(&mut json, ["b__A4", "b__A5"]);
        }
        steps_to(&json, &blobs, 69)
    };
    let (records, edges) = (steps(false), steps(true));
    assert!(records * 3 < edges, "{records} steps against {edges}");
}

/// How many steps the solver takes to `ms`.
fn steps_to(json: &serde_json::Value, blobs: &orbe_engine::blob::Blobs, ms: u64) -> usize {
    let netlist = parse_with(json.to_string().as_bytes(), blobs).unwrap();
    let mut session = Session::open(netlist).unwrap();
    let mut steps = 0;
    while let Some(at) = (session.next_at()).filter(|at| at.as_ps() < ms * 1_000_000_000) {
        session.advance_to(at);
        steps += 1;
    }
    steps
}

/// Module `a` of type `other` on a GY-521's bus, whose supplies are on 5 V and on `rail`, and `more`
/// parts and `wires` on `board`.
fn beside_a_gy_521(
    [board, other, rail]: [&str; 3],
    [more, wires]: [&str; 2],
    sketch: &str,
    hub: &str,
) -> (serde_json::Value, orbe_engine::blob::Blobs) {
    let parts = format!(r#""m": {{ "type": "gy-521" }}, "a": {{ "type": "{other}" }}{more}"#);
    let wires = format!(
        r#"["b.5V", "m.VCC"], ["{rail}", "a.VCC"], ["b.GND", "a.GND"], ["b.A5", "a.SCL"],
        ["b.A4", "a.SDA"]{wires}"#
    );
    module_json_with(board, &parts, &wires, sketch, hub)
}

/// Checks that reading `of` of that circuit at `ms` is within 0.1% of the one on its edges, and
/// gives the netlist.
fn assert_reads_as_on_the_edges(
    on: [&str; 3],
    more: [&str; 2],
    (sketch, ms): (&str, u64),
    hub: &str,
    of: &str,
) -> serde_json::Value {
    let (json, blobs) = beside_a_gy_521(on, more, sketch, hub);
    let mut whole = json.clone();
    whole["analysis"]["transient"]["stop_ps"] = (ms * 1_000_000_000).into();
    let mut edges = whole.clone();
    let chip = (json["parts"].as_array().unwrap().iter())
        .find(|part| part["kind"] == "atmega328p")
        .unwrap();
    let lines = ["PC4", "PC5"].map(|pin| chip["pins"][pin].as_str().unwrap());
    keep_on_edges(&mut edges, lines);
    let of: Ref = of.parse().unwrap();
    let [found, edges] = [(whole, true), (edges, false)].map(|(json, records)| {
        let netlist = parse_with(json.to_string().as_bytes(), &blobs).unwrap();
        assert_eq!(armed(&netlist), records, "{on:?}");
        let mut session = Session::open(netlist).unwrap();
        session.advance_to(Time::from_ps(ms * 1_000_000_000));
        session.probe().unwrap().get(&of).unwrap().get()
    });
    assert!(
        (found - edges).abs() < 1e-3 * edges,
        "{on:?} {sketch}: {of} is {found} against {edges}"
    );
    json
}

/// A sketch that keeps the bus busy and one that asks for a missing module every 3 ms, each with
/// the millisecond a test reads at.
const BUSY: (&str, u64) = ("i2c_display_and_sensor", 69);
const ASKS: (&str, u64) = ("i2c_missing", 80);

/// A sensor's 3.3 V rail beside a GY-521 on 5 V. The lines lift that rail and their lows pull it
/// back, so it reads as on its edges only when both count: 3.300 V on a busy bus, and more between
/// the calls of a quiet one. It is an Uno's `3V3`, or a regulator of its own on a Nano's 5 V.
#[test]
fn a_rail_two_modules_lift_reads_as_on_the_edges() {
    let own = [
        r#", "reg": { "type": "xc6206-sot23" }"#,
        r#", ["b.5V", "reg.VIN"], ["b.GND", "reg.VSS"]"#,
    ];
    for (on, more, sketch, rail) in [
        (["uno", "gy-bmp280", "b.3V3"], ["", ""], BUSY, "#net.a__VCC"),
        (["uno", "gy-bmp280", "b.3V3"], ["", ""], ASKS, "#net.a__VCC"),
        (["uno", "gy-bme280", "b.3V3"], ["", ""], ASKS, "#net.a__VCC"),
        (["nano", "gy-bmp280", "reg.VOUT"], own, ASKS, "#net.a__VCC"),
    ] {
        assert_reads_as_on_the_edges(on, more, sketch, "{}", rail);
    }
}

/// The same with the sensor inside a part of the user's own, whose name gives the net on that
/// part's pin the name of one inside it: an Uno's `3V3`, and a pin nothing is wired to, on the
/// regulator the part has for its sensor.
#[test]
fn a_pin_of_the_users_own_part_reads_as_on_the_edges_whatever_its_nets_name() {
    let hub = |parts: &str, wires: &str, pins: &str| {
        format!(
            r#"{{ "format": 7, "part": "hub", "version": "0.1.0", "title": "Hub",
            "summary": "A sensor in a part of its own.", "tags": [],
            "parts": {{ "BMP": {{ "type": "gy-bmp280" }}{parts} }}, "wires": [{wires}],
            "pins": {{ "GND": "BMP.GND", "SCL": "BMP.SCL", "SDA": "BMP.SDA", {pins} }} }}"#
        )
    };
    let wraps = hub("", "", r#""VCC": "BMP.VCC""#);
    let feeds = hub(
        r#", "reg": { "type": "xc6206-sot23" }"#,
        r#"["reg.VOUT", "BMP.VCC"], ["reg.VSS", "BMP.GND"]"#,
        r#""VCC": "reg.VIN", "V33": "BMP.VCC""#,
    );
    for (rail, hub) in [("b.3V3", wraps), ("b.5V", feeds)] {
        let on = ["uno", "./hub/part.jsonc", rail];
        let net = "a__BMP__VCC";
        let json = assert_reads_as_on_the_edges(on, ["", ""], ASKS, &hub, &format!("#net.{net}"));
        let pins = json["scene_pins"].as_array().unwrap();
        assert!(pins.contains(&net.into()), "{pins:?}");
    }
}

/// A blue LED behind 51 kohm on the same rail holds it so close to 3.3 V that the rail is within
/// its bar without the lows, and the LED's current isn't.
#[test]
fn a_current_two_modules_lift_reads_as_on_the_edges() {
    let led = [
        r#", "d": { "type": "led-3mm-blue" }, "r": { "type": "resistor-axial", "resistance": "51k" }"#,
        r#", ["b.3V3", "r.a"], ["r.b", "d.anode"], ["d.cathode", "b.GND"]"#,
    ];
    assert_reads_as_on_the_edges(["uno", "gy-bmp280", "b.3V3"], led, BUSY, "{}", "#d.i");
}

/// Counting the lows takes many steps on a rail with a capacitor. Where they move no reading by its
/// bar, a run leaves them out. The first two took 40,000 steps with them and the third 2,900, and
/// each takes about 1,000.
#[test]
fn two_modules_whose_rails_stay_put_take_few_steps() {
    for on in [
        ["uno", "gy-bme280", "b.5V"],
        ["nano", "gy-bmp280", "b.3V3"],
        ["uno", "oled-ssd1306-128x64", "b.5V"],
    ] {
        let (json, blobs) = beside_a_gy_521(on, ["", ""], "i2c_display_and_sensor", "{}");
        let steps = steps_to(&json, &blobs, 72);
        assert!(steps < 2_000, "{on:?}: {steps} steps");
    }
}

/// Nothing on an Uno loads its `3V3`, so the lines lift that rail between their lows, and it could
/// pass the sensor's own supply rating. That bus keeps its edges. One with 38 kohm to ground there
/// draws what the lines push, and runs as records, unless 10 kohm from 5 V pushes into it too.
#[test]
fn a_gy_bmp280_on_an_uno_keeps_its_edges_unless_its_rail_draws_what_is_pushed() {
    let on = |parts: &str, wires: &str| {
        let parts = format!("{}{parts}", GY_BMP280.0);
        let wires = format!("{}{wires}", GY_BMP280.1);
        armed(&module_on("uno", &parts, &wires, "bmp280", 100))
    };
    let load = r#", "load": { "type": "resistor-axial", "resistance": "38k" }"#;
    let push = r#", "push": { "type": "resistor-axial", "resistance": "10k" }"#;
    let to_ground = r#", ["b.3V3", "load.a"], ["load.b", "b.GND"]"#;
    let from_5v = r#", ["b.5V", "push.a"], ["push.b", "b.3V3"]"#;
    assert!(!on("", ""));
    assert!(on(load, to_ground));
    assert!(!on(
        &format!("{load}{push}"),
        &format!("{to_ground}{from_5v}")
    ));
}

/// The `nano-oled` Block with `feed` between the Nano's 5 V and the module's `VCC`, on net `vcc`,
/// and the bus on its edges where `edges` is set, by a 1 Gohm pull-down.
fn fed_by(feed: &[serde_json::Value], edges: bool) -> Session {
    let ohm = |value: f64| serde_json::json!({ "value": value, "unit": "ohm" });
    let mut parts = vec![serde_json::json!({ "name": "leak", "kind": "resistor",
        "pins": { "a": "vcc", "b": "GND" }, "resistance": ohm(1e6), "ratings": { "power": null } })];
    if edges {
        for line in ["nano__A4", "nano__A5"] {
            parts.push(
                serde_json::json!({ "name": format!("keep_{line}"), "kind": "resistor",
                "pins": { "a": line, "b": "GND" }, "resistance": ohm(1e9),
                "ratings": { "power": null } }),
            );
        }
    }
    parts.extend_from_slice(feed);
    let netlist = nano_oled_with(&parts, |part| {
        if part["name"] == "oled__u1" {
            assert_eq!(part["pins"]["in"], "nano__5V");
            part["pins"]["in"] = "vcc".into();
        }
    });
    assert_eq!(armed(&netlist), !edges);
    Session::open(netlist).unwrap_or_else(|e| panic!("{e:?}"))
}

/// The display's supply, and whether its glass shows anything.
fn shows(session: &Session) -> (f64, bool) {
    let supply: Ref = "#net.oled__display__BS1".parse().unwrap();
    let volts = session.probe().unwrap().get(&supply).unwrap().get();
    let display = session
        .display(&Name::new("oled__display").unwrap())
        .unwrap();
    (volts, lit_count(&display.panel(), &display.pixels()) > 0)
}

/// With `VCC` open, the pull-ups alone reach the display. On its edges the Nano's `SDA` low holds
/// the module's rail down, and as records it does the same. Before, the lines stayed high there
/// and the display climbed past 4 V and showed its picture.
#[test]
fn a_module_with_its_supply_open_stays_off_as_on_its_edges() {
    for edges in [false, true] {
        let mut session = fed_by(&[], edges);
        session.advance_to(Time::from_ps(290_000_000_000));
        let (volts, lit) = shows(&session);
        assert!(volts < 1.65 && !lit, "{volts} V, lit {lit}, edges {edges}");
    }
}

/// A switch that closes in the run, as a button in the module's supply does, brings the module up,
/// and the sketch that waited on the bus goes on and draws.
#[test]
fn a_supply_switched_on_in_the_run_brings_the_module_up() {
    let switch = serde_json::json!({ "name": "k", "kind": "switch",
        "pins": { "a": "nano__5V", "b": "vcc" },
        "on_resistance": { "value": 0.1, "unit": "ohm" },
        "off_resistance": { "value": 1e9, "unit": "ohm" },
        "initial": "open", "events": [{ "t_ps": 100_000_000_000u64, "state": "closed" }],
        "bounce": null });
    let mut session = fed_by(&[switch], false);
    session.advance_to(Time::from_ps(99_000_000_000));
    let (volts, lit) = shows(&session);
    assert!(volts < 1.65 && !lit, "{volts} V before the switch closes");
    session.advance_to(Time::from_ps(290_000_000_000));
    let (volts, lit) = shows(&session);
    assert!(volts > 3.0 && lit, "{volts} V, lit {lit}");
    assert!(session.sent_i2c_records());
}

/// A P-channel MOSFET in the module's supply, its gate held low, is a right build and keeps the
/// speed of records.
#[test]
fn a_module_fed_by_a_mosfet_runs_as_records() {
    let farad = |value: f64| serde_json::json!({ "value": value, "unit": "F" });
    // The values of `parts/pmos-fdn340p-sot23`.
    let mosfet = serde_json::json!({ "name": "q", "kind": "pmos",
        "pins": { "drain": "vcc", "gate": "GND", "source": "nano__5V" },
        "transconductance_parameter": { "value": 4.579, "unit": "A/V^2" },
        "threshold_voltage": { "value": 0.8, "unit": "V" },
        "channel_length_modulation": { "value": 0.0, "unit": "1/V" },
        "gate_source_capacitance": farad(7.23e-10),
        "gate_drain_capacitance": farad(5.6e-11),
        "drain_source_capacitance": farad(6.5e-11),
        "ratings": { "current": null, "power": null } });
    let mut session = fed_by(&[mosfet], false);
    session.advance_to(Time::from_ps(290_000_000_000));
    let (volts, lit) = shows(&session);
    assert!(volts > 3.0 && lit, "{volts} V, lit {lit}");
    assert!(session.sent_i2c_records());
}

/// The `devkitc-oled-sh1106` Block with a switch in the module's `VCC`, `initial` and then
/// toggled at each of `events`, run to `stop_us`. The diagnostics' codes that end a run, and
/// whether the glass shows anything.
fn devkitc_switched(initial: &str, events: &[(u64, &str)], stop_us: u64) -> (Vec<String>, bool) {
    let scene = common::repo().join("blocks/devkitc-oled-sh1106/scene.jsonc");
    let read = orbe_scene::read(&Files::disk(), &scene).unwrap_or_else(|e| panic!("{e:#?}"));
    let mut json: serde_json::Value = serde_json::from_str(&read.json).unwrap();
    let parts = json["parts"].as_array_mut().unwrap();
    let regulator = (parts.iter_mut())
        .find(|part| part["name"] == "oled__u1")
        .unwrap();
    let supply = std::mem::replace(&mut regulator["pins"]["in"], "vcc".into());
    let events: Vec<_> = (events.iter())
        .map(|(ps, state)| serde_json::json!({ "t_ps": ps, "state": state }))
        .collect();
    parts.push(serde_json::json!({ "name": "k", "kind": "switch",
        "pins": { "a": supply, "b": "vcc" },
        "on_resistance": { "value": 0.1, "unit": "ohm" },
        "off_resistance": { "value": 1e9, "unit": "ohm" },
        "initial": initial, "events": events, "bounce": null }));
    json["nets"].as_array_mut().unwrap().push("vcc".into());
    let stop = stop_us * 1_000_000;
    json["analysis"]["transient"]["stop_ps"] = stop.into();
    let netlist = parse_with(json.to_string().as_bytes(), &read.blobs).unwrap();
    assert!(armed(&netlist));
    let mut session = Session::open(netlist).unwrap_or_else(|e| panic!("{e:?}"));
    session.advance_to(Time::from_ps(stop));
    let ended = (session.diagnostics().iter())
        .map(|d| serde_json::to_value(d).unwrap()["code"].to_string())
        .filter(|code| code.contains("unsupported"))
        .collect();
    let display = session
        .display(&Name::new("oled__display").unwrap())
        .unwrap();
    let lit = lit_count(&display.panel(), &display.pixels()) > 0;
    (ended, lit)
}

/// An ESP32-S3's transfer waits on a module with no supply, and the supply comes up at a
/// picosecond inside a tick of the chip.
#[test]
fn a_supply_that_comes_up_inside_a_transfer_leaves_an_esp32s3_running() {
    for at in [119_580_000_100, 121_000_000_900, 122_345_678_901] {
        let (ended, _) = devkitc_switched("open", &[(at, "closed")], 125_000);
        assert_eq!(ended, [""; 0], "closed at {at} ps");
    }
}

/// A module that loses its supply while the sketch draws answers no more. Its reset capacitor
/// holds the pull-ups' rail up for a while, so the bus still clocks, as on its edges, and the
/// sketch gets errors and runs on.
#[test]
fn a_supply_lost_while_an_esp32s3_draws_gives_the_sketch_errors() {
    let (ended, lit) = devkitc_switched("closed", &[(130_000_000_000, "open")], 230_000);
    assert_eq!(ended, [""; 0]);
    assert!(!lit);
}

/// A DevKitC with `parts` beside it, each a name and a type or a switch, and `wires`, whose sketch
/// reads four modules on two buses, `GPIO9` and `GPIO8`, and `GPIO11` and `GPIO10`.
pub(crate) fn two_buses_json(
    beside: &[(&str, &str)],
    wires: &str,
) -> (serde_json::Value, orbe_engine::blob::Blobs) {
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    let block = dir.path().join("blocks/two-buses");
    std::fs::create_dir_all(&block).unwrap();
    let sheet = common::repo().join("blocks/devkitc-bme280/block.jsonc");
    std::fs::copy(sheet, block.join("block.jsonc")).unwrap();
    let app = orbe_scratch::program(&common::fixture("two-buses/app.bin"));
    std::fs::write(block.join("app.bin"), app).unwrap();
    let table = common::fixture("esp32s3-stock-blink/partitions.bin");
    std::fs::copy(table, block.join("partitions.bin")).unwrap();
    let mut parts = serde_json::json!({
        "b": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
        "usb": { "type": "usb-cable-micro-b" },
    });
    for &(name, id) in beside {
        parts[name] = serde_json::json!({ "type": id });
        if id.starts_with("tactile-switch") {
            parts[name]["bounce"] = serde_json::Value::Null;
        }
    }
    let wires: Vec<[&str; 2]> = (wires.split_whitespace())
        .map(|wire| wire.split_once('-').unwrap().into())
        .collect();
    let scene = serde_json::json!({ "format": 4, "parts": parts, "wires": wires,
        "nets": { "GND": "b.GND" },
        "layout": { "b": { "at": [0, 0, 0] }, "usb": { "mate": "b.j2" } } });
    let path = block.join("scene.jsonc");
    std::fs::write(&path, scene.to_string()).unwrap();
    let read = orbe_scene::read(&Files::disk(), &path).unwrap_or_else(|e| panic!("{e:#?}"));
    (serde_json::from_str(&read.json).unwrap(), read.blobs)
}

/// How often in a row `wiresupply.ino` prints each read of the module at `address` in 60 ms. It
/// reads an MPU-6050 at 0x68 and one at 0x69 on one bus, and at the same time a BME280 at 0x76 on
/// another. The first is on 5 V. The other two each sit behind a 3.3 V regulator of their own, and
/// the one the switch `off` feeds loses its supply for 8 ms at each of `at`, in microseconds. What
/// the tests expect is what both buses gave on their edges, kept there by a 1 Gohm pull-down.
fn two_buses<const N: usize>(
    off: &str,
    at: &[u64],
    addresses: [&str; N],
) -> [Vec<(String, usize)>; N] {
    let switch = "tactile-switch-6mm";
    let beside = [
        ("fed", "gy-521"),
        ("imu", "mpu6050"),
        ("bme", "gy-bme280"),
        ("imu_reg", "xc6206-sot23"),
        ("bme_reg", "xc6206-sot23"),
        ("imu_k", switch),
        ("bme_k", switch),
    ];
    let wires = "b.GPIO9-fed.SCL b.GPIO8-fed.SDA b.5V-fed.VCC b.GND-fed.GND \
        b.GPIO9-imu.SCL b.GPIO8-imu.SDA imu_reg.VOUT-imu.VDD imu_reg.VOUT-imu.VLOGIC \
        imu_reg.VOUT-imu.AD0 b.GND-imu.GND b.GPIO11-bme.SCL b.GPIO10-bme.SDA \
        bme_reg.VOUT-bme.VCC b.GND-bme.GND b.5V-imu_k.a imu_k.b-imu_reg.VIN \
        imu_reg.VSS-b.GND b.5V-bme_k.a bme_k.b-bme_reg.VIN bme_reg.VSS-b.GND";
    let (mut json, blobs) = two_buses_json(&beside, wires);
    for part in json["parts"].as_array_mut().unwrap() {
        let name = part["name"].as_str().unwrap().to_string();
        if ["imu_k", "bme_k"].contains(&name.as_str()) {
            part["initial"] = "closed".into();
        }
        if name == off {
            let event =
                |us: u64, state| serde_json::json!({ "t_ps": us * 1_000_000, "state": state });
            let events = at
                .iter()
                .flat_map(|&us| [event(us, "open"), event(us + 8_000, "closed")]);
            part["events"] = events.collect::<Vec<_>>().into();
        }
    }
    let stop = 60_000_000_000_u64;
    json["analysis"]["transient"]["stop_ps"] = stop.into();
    let mut session =
        Session::open_json(json.to_string().as_bytes(), &blobs).unwrap_or_else(|e| panic!("{e:?}"));
    session.advance_to(Time::from_ps(stop));
    assert!(session.sent_i2c_records());
    let (bytes, _) = session.serial_since(Default::default()).unwrap();
    let printed: String = bytes.iter().map(|sent| char::from(sent.byte)).collect();
    addresses.map(|address| {
        let mut reads: Vec<(String, usize)> = Vec::new();
        for line in printed.lines() {
            let Some(read) = line.strip_prefix(address) else {
                continue;
            };
            match reads.last_mut() {
                Some((last, times)) if last == read.trim() => *times += 1,
                _ => reads.push((read.trim().to_string(), 1)),
            }
        }
        reads
    })
}

fn reads(of: &[(&str, usize)]) -> Vec<(String, usize)> {
    (of.iter())
        .map(|&(read, times)| (read.to_string(), times))
        .collect()
}

/// A read of `WHO_AM_I`, and one nobody answers: its error, its bytes and their sum.
const IMU: &str = "0 1 00000068";
const QUIET: &str = "0 0 00000000";

/// The BME280 is switched off, and the two modules on the other bus lose nothing.
#[test]
fn a_supply_lost_on_one_bus_leaves_the_other_bus_alone() {
    let [low, high] = two_buses("bme_k", &[33_010, 47_000], ["68", "69"]);
    assert_eq!(low, reads(&[(IMU, 41)]));
    assert_eq!(high, reads(&[(IMU, 41)]));
}

/// The module at 0x69 is switched off, and the one at 0x68 beside it loses nothing.
#[test]
fn a_module_that_loses_its_supply_is_told_from_its_neighbor() {
    let [low, high] = two_buses("imu_k", &[34_300, 48_000], ["68", "69"]);
    assert_eq!(low, reads(&[(IMU, 45)]));
    let switched = [(IMU, 20), (QUIET, 9), (IMU, 4), (QUIET, 9), (IMU, 3)];
    assert_eq!(high, reads(&switched));
}

/// The capacitors behind the BME280's regulator hold it up through 8 ms with its supply switched
/// off, and each of its reads gives its 24 calibration bytes.
#[test]
fn a_module_its_capacitor_holds_up_loses_nothing() {
    let [bme] = two_buses("bme_k", &[30_000, 48_430], ["76"]);
    assert_eq!(bme, reads(&[("0 24 30c91cc5", 18)]));
}

/// The `nano-oled` Block with an Uno in the Nano's place. Its 5 V sits behind its USB fuse and
/// switch, and its bus runs as records as the Nano's does. The display comes up with its `VCC`
/// wired and stays off with the wire missing or an open button in it.
#[test]
fn an_uno_runs_its_bus_as_records_and_an_unfed_module_stays_off() {
    let path = common::repo().join("blocks/nano-oled/scene.jsonc");
    let mut uno = std::fs::read_to_string(&path).unwrap();
    for (nano, uno_has) in [
        ("nano-board", "uno-board"),
        ("usb-cable-mini-b", "usb-cable-b"),
        (
            r#"{ "on": { "D13": "bb.d1" } }"#,
            r#"{ "at": [-110, 0, 0] }"#,
        ),
        (r#""bb.a14""#, r#""nano.GND""#),
        (r#""bb.b12""#, r#""nano.5V""#),
        (r#""bb.c9""#, r#""nano.A5""#),
        (r#""bb.c8""#, r#""nano.A4""#),
    ] {
        assert!(uno.contains(nano), "{nano}");
        uno = uno.replace(nano, uno_has);
    }
    let wire = r##"["nano.5V", "bb.c21", { "color": "#d12b2b" }],"##;
    let button = uno
        .replace(wire, r#"["nano.5V", "k.a"], ["k.b", "bb.c21"],"#)
        .replacen(
            r#""parts": {"#,
            r#""parts": { "k": { "type": "tactile-switch-6mm" },"#,
            1,
        );
    for (scene, comes_up) in [
        (uno.clone(), true),
        (uno.replace(wire, ""), false),
        (button, false),
    ] {
        let files = Files::over_disk([(&path, scene.into_bytes().into())]);
        let read = orbe_scene::read(&files, &path).unwrap_or_else(|e| panic!("{e:#?}"));
        let netlist = parse_with(read.json.as_bytes(), &read.blobs).unwrap();
        assert!(armed(&netlist));
        let mut session = Session::open(netlist).unwrap_or_else(|e| panic!("{e:?}"));
        session.advance_to(Time::from_ps(290_000_000_000));
        let (volts, lit) = shows(&session);
        assert_eq!((volts > 3.0, lit), (comes_up, comes_up), "{volts} V");
    }
}

/// A GY-BMP280 on an Uno's `3V3` with a second pair of pull-ups there, wired right. The chip's
/// own pull-ups to 5 V push into that rail, which only the sleeping sensor loads, and the lows
/// of each transfer pull it back, so the sensor stays under its 4.25 V. So do those of a sketch
/// that asks for a missing module at 0x11 every 3 ms, whose address byte is mostly lows, just
/// under 4.25 V: the rail passes it if the pull-ups push through a low line. A transfer with no
/// STOP pulls only until the sketch turns the TWI off, and the rail then rises past the rating. Each is the run's answer on its edges too, however the run is split.
#[test]
fn an_unos_transfers_hold_a_lightly_loaded_3v3_down() {
    for (sketch, rises) in [
        ("bmp280", false),
        ("i2c_missing", false),
        ("i2c_cut_off", true),
    ] {
        let found = uno_warns(
            r#""m": { "type": "gy-bmp280" },
                "r1": { "type": "resistor-axial", "resistance": "4.7k" },
                "r2": { "type": "resistor-axial", "resistance": "4.7k" }"#,
            r#"["b.3V3", "m.VCC"], ["r1.a", "b.3V3"], ["r1.b", "b.A5"], ["r2.a", "b.3V3"],
                ["r2.b", "b.A4"]"#,
            sketch,
        );
        let over = |d: &String| d.contains("rating.voltage");
        assert_eq!(found.iter().any(over), rises, "{found:?}");
    }
}

/// A GY-521 with no supply on an Uno, and a scan whose first address starts with a 0. The rail in
/// the module follows the lines down, and `SDA` is low whenever `SCL` is, so `SCL` alone passes
/// that rail by more than its rating, as on the edges.
#[test]
fn an_unfed_modules_low_line_never_passes_its_rail_on_an_uno() {
    let found = uno_warns(r#""m": { "type": "gy-521" }"#, "", "i2c_scan");
    let over = |pin: &str| {
        let on = |d: &&String| d.contains("rating.voltage") && d.contains(pin);
        found.iter().filter(on).count()
    };
    assert_eq!((over("pin.SCL"), over("pin.SDA")), (1, 0), "{found:?}");
}

/// What a run of `sketch` on an Uno warns, the same in one call and in steps of 1 ms, with module
/// `m` among `parts` on its `GND`, `A4` and `A5`, and `wires` besides.
fn uno_warns(parts: &str, wires: &str, sketch: &str) -> Vec<String> {
    let netlist = module_on("uno", parts, wires, sketch, 250);
    assert!(armed(&netlist));
    let run = |step_ms: u64| {
        let mut session = Session::open(netlist.clone()).unwrap_or_else(|e| panic!("{e:?}"));
        for ms in (step_ms..=250).step_by(step_ms as usize) {
            session.advance_to(Time::from_ps(ms * 1_000_000_000));
        }
        (session.diagnostics().iter())
            .map(|d| serde_json::to_string(d).unwrap())
            .collect::<Vec<_>>()
    };
    let found = run(250);
    assert_eq!(run(1), found);
    found
}

/// `sketch` on `board`, an `uno` or a `nano`, with module `m` among `parts` on its `GND`, `A4` and
/// `A5`, and `wires` besides, cut at `stop_ms`.
fn module_on(
    board: &str,
    parts: &str,
    wires: &str,
    sketch: &str,
    stop_ms: u64,
) -> orbe_engine::netlist::Netlist {
    let (mut json, blobs) = module_json(board, parts, wires, sketch);
    json["analysis"]["transient"]["stop_ps"] = (stop_ms * 1_000_000_000).into();
    parse_with(json.to_string().as_bytes(), &blobs).unwrap()
}

/// [`module_on`]'s netlist as JSON, uncut, and its blobs.
pub(crate) fn module_json(
    board: &str,
    parts: &str,
    wires: &str,
    sketch: &str,
) -> (serde_json::Value, orbe_engine::blob::Blobs) {
    module_json_with(board, parts, wires, sketch, "{}")
}

/// [`module_json`], where a part of type `./hub/part.jsonc` is the user's own, `hub`.
fn module_json_with(
    board: &str,
    parts: &str,
    wires: &str,
    sketch: &str,
    hub: &str,
) -> (serde_json::Value, orbe_engine::blob::Blobs) {
    let cable = if board == "uno" { "b" } else { "mini-b" };
    let sketch = format!("packages/engine/tests/firmware/sketch/{sketch}.hex");
    let block = common::repo().join("blocks/nano-oled");
    let comma = if wires.is_empty() { "" } else { "," };
    let scene = format!(
        r#"{{ "format": 4, "parts": {{
        "b": {{ "type": "{board}-board", "firmware": "build/bmp280.hex" }},
        "usb": {{ "type": "usb-cable-{cable}" }}, {parts} }},
        "layout": {{ "b": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "b.usb" }} }},
        "nets": {{ "GND": "b.GND" }},
        "wires": [["b.GND", "m.GND"], ["b.A5", "m.SCL"], ["b.A4", "m.SDA"]{comma} {wires}] }}"#
    );
    let path = block.join("scene.jsonc");
    let files = Files::over_disk([
        (&path, scene.into_bytes().into()),
        (
            &block.join("hub/part.jsonc"),
            hub.as_bytes().to_vec().into(),
        ),
        (
            &block.join("build/bmp280.hex"),
            std::fs::read(common::repo().join(sketch)).unwrap().into(),
        ),
    ]);
    let read = orbe_scene::read(&files, &path).unwrap_or_else(|e| panic!("{e:#?}"));
    (serde_json::from_str(&read.json).unwrap(), read.blobs)
}

/// The plant light's clock and its LCD, each without its `SDA` or its `SCL` wire. The reader names
/// the wire, and the run takes no more steps than one with every wire, which is about 7000. On its
/// edges the bus took 490,000 in this time.
#[test]
fn a_part_without_its_sda_or_scl_wire_is_named_and_costs_no_steps() {
    let path = common::repo().join("blocks/nano-plant-light/scene.jsonc");
    let whole = std::fs::read_to_string(&path).unwrap();
    for (part, pin) in [
        ("clock", "SDA"),
        ("clock", "SCL"),
        ("lcd", "SDA"),
        ("lcd", "SCL"),
    ] {
        let wire =
            |line: &&str| line.contains("[\"bb.") && line.contains(&format!("\"{part}.{pin}\""));
        assert_eq!(whole.lines().filter(wire).count(), 1, "{part}.{pin}");
        let scene: Vec<&str> = whole.lines().filter(|line| !wire(line)).collect();
        let files = Files::over_disk([(&path, scene.join("\n").into_bytes().into())]);
        let read = orbe_scene::read(&files, &path).unwrap_or_else(|e| panic!("{e:#?}"));
        let open: Vec<&str> = read.open_lines.iter().map(|d| d.message.as_str()).collect();
        let want = format!("`{part}` has no wire on {pin}, so `{part}` never answers on I2C");
        assert_eq!(open, [want]);
        assert!(read.doubts.is_empty(), "{:?}", read.doubts);

        let mut json: serde_json::Value = serde_json::from_str(&read.json).unwrap();
        json["analysis"]["transient"]["stop_ps"] = 1_200_000_000_000u64.into();
        let json = serde_json::to_vec(&json).unwrap();
        let netlist = parse_with(&json, &read.blobs).unwrap();
        let (_, stats) = orbe_engine::simulate_stats(&netlist);
        assert!(stats.landings < 10_000, "{part}.{pin}: {}", stats.landings);
    }
}

/// An LCD without its `SDA` wire beside a clock on an Uno. With a switch, a diode or 100 ohm in its
/// ground the bus keeps its edges. With the open switch or 100 ohm, each low on `SCL` conducts
/// through the pin's ground diode and warns `rating.voltage` near -0.64 V; a single 1N4007 lifts
/// `GND` only to ~0.66 V against the Uno's ~0.06 V low (-0.604 V, ~1 nC per low), so it stays
/// quiet. With the switch in its supply the bus keeps its edges too.
#[test]
fn a_part_without_its_sda_wire_keeps_the_edges_unless_its_power_is_solid() {
    let parts = r#""m": { "type": "ds3231-module" }, "x": { "type": "lcd1602-i2c" }"#;
    let on = "[\"b.5V\", \"m.VCC\"], [\"b.A5\", \"x.SCL\"]";
    let supply = r#"["b.5V", "x.VCC"]"#;
    let ground = r#"["x.GND", "b.GND"]"#;
    let switch = r#", "s": { "type": "slide-switch-ss12d00", "position": 3 }"#;
    let diode = r#", "s": { "type": "diode-1n4007" }"#;
    let resistor = r#", "s": { "type": "resistor-axial", "resistance": "100" }"#;
    let cases = [
        ("", format!("{supply}, {ground}"), true, None),
        (
            switch,
            format!(r#"{supply}, ["x.GND", "s.1"], ["s.2", "b.GND"]"#),
            false,
            Some(-0.6),
        ),
        (
            diode,
            format!(r#"{supply}, ["x.GND", "s.anode"], ["s.cathode", "b.GND"]"#),
            false,
            None,
        ),
        (
            resistor,
            format!(r#"{supply}, ["x.GND", "s.a"], ["s.b", "b.GND"]"#),
            false,
            Some(-0.6),
        ),
        (
            switch,
            format!(r#"{ground}, ["b.5V", "s.1"], ["s.2", "x.VCC"]"#),
            false,
            None,
        ),
    ];
    for (part, power, records, under) in cases {
        let wires = format!("{on}, {power}");
        let netlist = module_on("uno", &format!("{parts}{part}"), &wires, "i2c_scan", 100);
        assert_eq!(armed(&netlist), records, "{wires}");
        let results = orbe_engine::simulate(&netlist);
        let lows: Vec<f64> = (results.diagnostics().iter())
            .map(|d| serde_json::to_value(d).unwrap())
            .filter(|d| {
                d["code"] == "rating.voltage" && d["refs"][0].as_str().unwrap().ends_with("pin.SCL")
            })
            .filter_map(|d| d["data"]["peak"].as_f64().filter(|&volts| volts < 0.0))
            .collect();
        match under {
            Some(under) => assert!(lows.iter().any(|&volts| volts < under), "{wires}: {lows:?}"),
            None => assert!(lows.is_empty(), "{wires}: {lows:?}"),
        }
    }
}

/// An SH1106 OLED on a Nano's `3V3` pin (CH340G 34.8 mA less 4.8 mA internal) stays armed as
/// records while lightly lit or dark, and switches to its pads once the panel draws enough that
/// I2C lows push the CH340G into its current limit, warning `regulator.current_limit`. On `5V`
/// the same full-white frame stays on records with no current-limit warning.
#[test]
fn a_lit_sh1106_on_nano_3v3_warns_regulator_limit_while_dark_and_5v_stay_records() {
    let sh1106 = r#""m": { "type": "oled-sh1106-128x64" }"#;

    let dark = module_on("nano", sh1106, r#"["b.3V3", "m.VCC"]"#, "i2c_scan", 100);
    assert!(armed(&dark));
    let (dark_run, dark_stats) = orbe_engine::simulate_stats(&dark);
    assert!(
        dark_run
            .diagnostics()
            .iter()
            .all(|d| d.code() != "regulator.current_limit"),
        "{:?}",
        dark_run.diagnostics()
    );
    assert!(dark_stats.landings < 5_000, "{}", dark_stats.landings);

    // `sh1106_frame` fills the panel once at 400 kHz and stops, reaching 98.4% lit on its last
    // transfer; a 3.3 kohm (1 mA) load beside it keeps the steady rail under 34.8 mA while making
    // the final I2C lows cross the CH340G's 34.8 mA limit.
    let with_load =
        format!(r#"{sh1106}, "rl": {{ "type": "resistor-axial", "resistance": "3.3k" }}"#);
    let lit_3v3 = module_on(
        "nano",
        &with_load,
        r#"["b.3V3", "m.VCC"], ["b.D2", "b.3V3"], ["b.3V3", "rl.a"], ["rl.b", "b.GND"]"#,
        "sh1106_frame",
        200,
    );
    assert!(armed(&lit_3v3));
    let lit_run = orbe_engine::simulate(&lit_3v3);
    assert!(
        lit_run
            .diagnostics()
            .iter()
            .any(|d| d.code() == "regulator.current_limit"),
        "{:?}",
        lit_run.diagnostics()
    );

    let lit_5v = module_on(
        "nano",
        sh1106,
        r#"["b.5V", "m.VCC"], ["b.D2", "b.5V"]"#,
        "sh1106_frame",
        200,
    );
    assert!(armed(&lit_5v));
    let (on_5v, on_5v_stats) = orbe_engine::simulate_stats(&lit_5v);
    assert!(
        on_5v
            .diagnostics()
            .iter()
            .all(|d| d.code() != "regulator.current_limit"),
        "{:?}",
        on_5v.diagnostics()
    );
    assert!(on_5v_stats.landings < 10_000, "{}", on_5v_stats.landings);
}

/// [`a_lit_sh1106_on_nano_3v3_warns_regulator_limit_while_dark_and_5v_stay_records`]'s lit screen
/// warns the same with a part between `3V3` and its `VCC`, and with a switch there that closes
/// before the frame and opens after it. A frame that stays under the limit runs as records.
#[test]
fn a_lit_sh1106_behind_a_part_in_its_supply_warns_regulator_limit() {
    use orbe_engine::finite::Finite;
    use orbe_engine::{Input, Setting};

    let sh1106 = r#""m": { "type": "oled-sh1106-128x64" }"#;
    let limited = |found: &[orbe_engine::diagnostic::Diagnostic]| {
        (found.iter()).any(|d| d.code() == "regulator.current_limit")
    };

    // The frame alone stays under the limit.
    let switch = r#""x": { "type": "slide-switch-ss12d00", "position": 3 }"#;
    let switch_wires = r#"["b.3V3", "x.2"], ["x.3", "m.VCC"]"#;
    let parts = format!("{sh1106}, {switch}");
    let under = module_on("nano", &parts, switch_wires, "sh1106_frame", 200);
    assert!(armed(&under));
    let (run, stats) = orbe_engine::simulate_stats(&under);
    assert!(!limited(run.diagnostics()), "{:?}", run.diagnostics());
    assert!(stats.landings < 60_000, "{}", stats.landings);

    let lit = |part: &str, wires: &str| {
        let parts = format!(
            r#"{sh1106}, {part}, "rl": {{ "type": "resistor-axial", "resistance": "3.3k" }}"#
        );
        let wires = format!(r#"{wires}, ["b.D2", "b.3V3"], ["b.3V3", "rl.a"], ["rl.b", "b.GND"]"#);
        let netlist = module_on("nano", &parts, &wires, "sh1106_frame", 200);
        assert!(armed(&netlist), "{part}");
        netlist
    };
    let cases = [
        (switch, switch_wires),
        (
            r#""x": { "type": "resistor-axial", "resistance": "1" }"#,
            r#"["b.3V3", "x.a"], ["x.b", "m.VCC"]"#,
        ),
        (
            r#""x": { "type": "diode-bat760-sod323" }"#,
            r#"["b.3V3", "x.anode"], ["x.cathode", "m.VCC"]"#,
        ),
        (
            r#""x": { "type": "pmos-fdn340p-sot23" }"#,
            r#"["b.3V3", "x.S"], ["x.D", "m.VCC"], ["x.G", "b.GND"]"#,
        ),
    ];
    for (part, wires) in cases {
        let run = orbe_engine::simulate(&lit(part, wires));
        assert!(
            limited(run.diagnostics()),
            "{part}: {:?}",
            run.diagnostics()
        );
    }

    let open = r#""x": { "type": "slide-switch-ss12d00", "position": 1 }"#;
    let mut session = Session::open(lit(open, switch_wires)).unwrap();
    for (ms, position) in [(5, 3.0), (150, 1.0)] {
        let at = Time::from_ps(ms * 1_000_000_000);
        session.advance_to(at);
        let setting = Setting::Level {
            field: "position".into(),
            value: Finite::new(position).unwrap(),
        };
        let part = Name::new("x").unwrap();
        session.apply(&Input { part, at, setting }).unwrap();
    }
    session.advance_to(Time::from_ps(200_000_000_000));
    let found = session.diagnostics();
    assert!(limited(&found), "{found:?}");
}
