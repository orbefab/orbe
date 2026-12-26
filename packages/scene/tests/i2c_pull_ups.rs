//! Buses whose released line sits past or near a pin's ceiling keep their edges, since a line
//! that runs as records sits high through every transfer. The line's level counts the module's
//! pull-ups and the ATmega328P's own pull-ups to 5 V, which `Wire.begin()` turns on. Each case
//! is checked against the run on edges at the commit before the bus could run as records, with
//! the same cut.
//!
//! A module with its supply pin open keeps its edges too, since only its pull-ups hold it up.

use std::fs;

use orbe_engine::Session;
use orbe_engine::coverage::{Covering, coverage};
use orbe_engine::name::Ref;
use orbe_engine::netlist::parse;
use orbe_model::Time;
use orbe_scene::Files;

use crate::common;

/// The `nano-oled` Block's resolved scene cut at 300 ms, with `edit` applied to each part.
fn nano_oled(edit: impl Fn(&mut serde_json::Value)) -> orbe_engine::netlist::Netlist {
    let scene = common::repo().join("blocks/nano-oled/scene.jsonc");
    let read = orbe_scene::read(&Files::disk(), &scene).unwrap_or_else(|e| panic!("{e:#?}"));
    let mut json: serde_json::Value = serde_json::from_str(&read.json).unwrap();
    for part in json["parts"].as_array_mut().unwrap() {
        edit(part);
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

/// The `nano-oled` Block without its wire to the module's `VCC`. The Nano's pull-ups reach the
/// display through the module's own, and each low on the bus pulls it down again, so it stays
/// off, under the 1.65 V it needs. With the lines held high through each transfer it climbed
/// past 4 V.
#[test]
fn a_display_module_with_its_supply_open_stays_off() {
    let project = common::project("nano-button");
    let block = common::repo().join("blocks/nano-oled");
    let wire = "[\"bb.b12\", \"bb.b21\"], // 5V to VCC";
    let whole = fs::read_to_string(block.join("scene.jsonc")).unwrap();
    assert!(whole.contains(wire));
    let scene = project.path().join("scene.jsonc");
    fs::write(&scene, whole.replace(wire, "")).unwrap();
    let hex = "build/hello.ino.hex";
    fs::copy(block.join(hex), project.path().join(hex)).unwrap();
    let read = orbe_scene::read(&Files::disk(), &scene).unwrap_or_else(|e| panic!("{e:#?}"));
    assert!(!armed(&parse(read.json.as_bytes()).unwrap()));

    let mut session = Session::open_json(read.json.as_bytes(), &read.blobs).unwrap();
    session.advance_to(Time::from_ps(300_000_000_000));
    let supply: Ref = "#net.oled__display__BS1".parse().unwrap();
    let volts = session.probe().unwrap().get(&supply).unwrap().get();
    assert!(volts < 1.65, "the display's supply is at {volts} V");
}
