//! The `nano-oled` Block with its module's pull-ups moved to the Nano's 5 V, a 3.3 V target on
//! 5 V pull-ups. The rail is past the display's pin ceiling, so the bus keeps its edges, and
//! the time its pins sit past their rating is the time the edges give.

use orbe_engine::coverage::{Covering, coverage};
use orbe_engine::netlist::parse;
use orbe_scene::Files;

mod common;

/// The resolved scene cut at 300 ms, with `oled__r1` and `oled__r2` from the module's 3.3 V
/// regulator to `nano__5V` when `five_volt`.
fn netlist(five_volt: bool) -> orbe_engine::netlist::Netlist {
    let scene = common::repo().join("blocks/nano-oled/scene.jsonc");
    let read = orbe_scene::read(&Files::disk(), &scene).unwrap_or_else(|e| panic!("{e:#?}"));
    let mut json: serde_json::Value = serde_json::from_str(&read.json).unwrap();
    for part in json["parts"].as_array_mut().unwrap() {
        if five_volt && (part["name"] == "oled__r1" || part["name"] == "oled__r2") {
            assert_eq!(part["pins"]["a"], "oled__display__BS1");
            part["pins"]["a"] = "nano__5V".into();
        }
    }
    json["analysis"]["transient"]["stop_ps"] = 300_000_000_000u64.into();
    parse(&serde_json::to_vec(&json).unwrap()).unwrap()
}

fn armed(netlist: &orbe_engine::netlist::Netlist) -> bool {
    (coverage(netlist).iter()).any(|covered| covered.kind == Covering::I2cRecords)
}

#[test]
fn five_volt_pull_ups_on_a_3v3_display_keep_the_bus_on_its_edges() {
    assert!(armed(&netlist(false)));
    let five_volt = netlist(true);
    assert!(!armed(&five_volt));
    let results = orbe_engine::simulate(&five_volt);
    let over: Vec<(String, f64)> = (results.diagnostics().iter())
        .map(|d| serde_json::to_value(d).unwrap())
        .filter(|d| d["code"] == "rating.voltage")
        .map(|d| {
            let over = d["data"]["over_ps"].as_f64().unwrap();
            (d["refs"][0].as_str().unwrap().to_string(), over)
        })
        .collect();
    // The run on edges at the commit before the bus could run as records, with the same cut.
    let edges = [
        ("#oled__display.pin.SCL", 280_032_375_000.0),
        ("#oled__display.pin.SDA", 277_294_125_000.0),
    ];
    assert_eq!(over.len(), edges.len(), "{over:?}");
    for ((found_ref, found), (want_ref, want)) in over.iter().zip(edges) {
        assert_eq!(found_ref, want_ref);
        // 0.4%, the bar a decimal inside a warning keeps, as docs/engine/bars.md sets it.
        assert!(
            (found - want).abs() <= 0.004 * want,
            "{found_ref} {found} against {want}"
        );
    }
}
