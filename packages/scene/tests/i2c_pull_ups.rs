//! Buses whose released line sits past or near a pin's ceiling keep their edges, since a line
//! that runs as records sits high through every transfer. The line's level counts the module's
//! pull-ups and the ATmega328P's own pull-ups to 5 V, which `Wire.begin()` turns on. Each case
//! is checked against the run on edges at the commit before the bus could run as records, with
//! the same cut.
//!
//! A module's bus runs as records whatever feeds the module, and one with no supply does not
//! answer there either.

use orbe_engine::Session;
use orbe_engine::coverage::{Covering, coverage};
use orbe_engine::display::lit_count;
use orbe_engine::name::{Name, Ref};
use orbe_engine::netlist::parse;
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

fn armed(netlist: &orbe_engine::netlist::Netlist) -> bool {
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
/// time keeps, and a time past the ceiling the 0.4% a decimal inside a warning keeps, as
/// docs/engine/bars.md sets them.
fn assert_edges(found: &[(String, u64, f64)], edges: &[(&str, u64, f64)]) {
    assert_eq!(found.len(), edges.len(), "{found:?}");
    for ((found_ref, start, over), &(want_ref, want_start, want)) in found.iter().zip(edges) {
        assert_eq!(found_ref, want_ref);
        assert!(
            start.abs_diff(want_start) <= 9_000,
            "{found_ref} starts at {start} against {want_start}"
        );
        assert!(
            (over - want).abs() <= 0.004 * want,
            "{found_ref} {over} against {want}"
        );
    }
}

#[test]
fn five_volt_pull_ups_on_a_3v3_display_keep_the_bus_on_its_edges() {
    assert!(armed(&nano_oled(|_| {})));
    let five_volt = nano_oled(|part| {
        if part["name"] == "oled__r1" || part["name"] == "oled__r2" {
            assert_eq!(part["pins"]["a"], "oled__display__BS1");
            part["pins"]["a"] = "nano__5V".into();
        }
    });
    assert!(!armed(&five_volt));
    let found: Vec<(String, f64)> = (over(&five_volt).into_iter())
        .map(|(found, _, over)| (found, over))
        .collect();
    let edges = [
        ("#oled__display.pin.SCL", 280_032_375_000.0),
        ("#oled__display.pin.SDA", 277_294_125_000.0),
    ];
    assert_eq!(found.len(), edges.len(), "{found:?}");
    for ((found_ref, found), (want_ref, want)) in found.iter().zip(edges) {
        assert_eq!(found_ref, want_ref);
        assert!(
            (found - want).abs() <= 0.004 * want,
            "{found_ref} {found} against {want}"
        );
    }
}

/// The `nano-oled` Block with its module's pull-ups at 10 kohm and the bus at 800 kHz while the
/// display draws. The idle line sits at about 3.67 V, past the display's 3.6 V ceiling.
#[test]
fn ten_kohm_pull_ups_on_a_nano_keep_the_bus_on_its_edges() {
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
    let mut session = Session::open_json(json.to_string().as_bytes(), &read.blobs)
        .unwrap_or_else(|e| panic!("{e:?}"));
    session.advance_to(Time::from_ps(stop));
    assert!(session.sent_i2c_records());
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
/// picosecond inside a tick of the chip. Nothing the chip does there may land before it.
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
    let (ended, lit) = devkitc_switched("closed", &[(105_000_000_000, "open")], 230_000);
    assert_eq!(ended, [""; 0]);
    assert!(!lit);
}
