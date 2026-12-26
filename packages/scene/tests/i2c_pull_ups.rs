//! Buses whose released line sits past or near a pin's ceiling keep their edges, since a line
//! that runs as records sits high through every transfer. The line's level counts the module's
//! pull-ups and the ATmega328P's own pull-ups to 5 V, which `Wire.begin()` turns on. Each case
//! is checked against the run on edges at the commit before the bus could run as records, with
//! the same cut.

use orbe_engine::coverage::{Covering, coverage};
use orbe_engine::netlist::parse;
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

/// A GY-BMP280's 10 kohm pull-ups to the Nano's 3.3 V and the Nano's own pull-ups to 5 V hold
/// the idle line at about 3.67 V, past the sensor's 3.6 V ceiling.
#[test]
fn a_nano_with_a_gy_bmp280_keeps_the_bus_on_its_edges() {
    let project = common::project("nano-gy-bmp280");
    std::fs::copy(
        common::repo().join("packages/engine/tests/firmware/sketch/bmp280.hex"),
        project.path().join("bmp280.hex"),
    )
    .unwrap();
    let scene = project.path().join("scene.jsonc");
    let read = orbe_scene::read(&Files::disk(), &scene).unwrap_or_else(|e| panic!("{e:#?}"));
    let mut json: serde_json::Value = serde_json::from_str(&read.json).unwrap();
    json["analysis"]["transient"]["stop_ps"] = 300_000_000_000u64.into();
    let netlist = parse(&serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(!armed(&netlist));
    let edges = [
        ("#bmp__u__sensor.pin.SDI", 66_544_187_500, 228_681_437_500.0),
        ("#bmp__u__sensor.pin.SCK", 66_547_812_500, 227_951_437_500.0),
    ];
    assert_edges(&over(&netlist), &edges);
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
