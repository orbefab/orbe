//! Buses whose released line sits past or near a pin's ceiling keep their edges, since a line
//! that runs as records sits high through every transfer. The line's level counts the module's
//! pull-ups and the ATmega328P's own pull-ups to 5 V, which `Wire.begin()` turns on. Each case
//! is checked against the run on edges at the commit before the bus could run as records, with
//! the same cut.
//!
//! On an ATmega328P a module's bus runs as records whatever feeds the module, and one with no
//! supply does not answer there either.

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

/// The `devkitc-oled-sh1106` Block without its wire to the module's `VCC`. No run can feed the
/// module, so the ESP32-S3's bus keeps its edges, whose lows hold the module's rail down. As
/// records the pull-ups alone lift that rail in a second, and the display then acknowledges. A
/// button on `VCC` can feed the module, so there the bus runs as records.
#[test]
fn an_esp32s3_keeps_its_edges_where_nothing_is_wired_to_the_modules_supply() {
    let path = common::repo().join("blocks/devkitc-oled-sh1106/scene.jsonc");
    let scene = std::fs::read_to_string(&path).unwrap();
    let wire = r##"["bb.j2", "bb.h29", { "color": "#d12b2b" }],"##;
    assert!(scene.contains(wire));
    let runs_as_records = |scene: String| {
        let files = Files::over_disk([(&path, scene.into_bytes().into())]);
        let read = orbe_scene::read(&files, &path).unwrap_or_else(|e| panic!("{e:#?}"));
        armed(&parse_with(read.json.as_bytes(), &read.blobs).unwrap())
    };
    assert!(!runs_as_records(scene.replace(wire, "")));
    let button = r#"["bb.j2", "k.a"], ["k.b", "bb.h29"],"#;
    let part = r#""parts": { "k": { "type": "tactile-switch-6mm" },"#;
    let scene = scene.replace(wire, button).replace(r#""parts": {"#, part);
    assert!(runs_as_records(scene));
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
        (r#""bb.b14""#, r#""nano.GND""#),
        (r#""bb.b12""#, r#""nano.5V""#),
        (r#""bb.b9""#, r#""nano.A5""#),
        (r#""bb.b8""#, r#""nano.A4""#),
    ] {
        assert!(uno.contains(nano), "{nano}");
        uno = uno.replace(nano, uno_has);
    }
    let wire = r#"["nano.5V", "bb.b21"],"#;
    let button = uno
        .replace(wire, r#"["nano.5V", "k.a"], ["k.b", "bb.b21"],"#)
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
    let sketch = format!("packages/engine/tests/firmware/sketch/{sketch}.hex");
    let block = common::repo().join("blocks/nano-oled");
    let comma = if wires.is_empty() { "" } else { "," };
    let scene = format!(
        r#"{{ "format": 4, "parts": {{
        "b": {{ "type": "uno-board", "firmware": "build/bmp280.hex" }},
        "usb": {{ "type": "usb-cable-b" }}, {parts} }},
        "layout": {{ "b": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "b.usb" }} }},
        "nets": {{ "GND": "b.GND" }},
        "wires": [["b.GND", "m.GND"], ["b.A5", "m.SCL"], ["b.A4", "m.SDA"]{comma} {wires}] }}"#
    );
    let path = block.join("scene.jsonc");
    let files = Files::over_disk([
        (&path, scene.into_bytes().into()),
        (
            &block.join("build/bmp280.hex"),
            std::fs::read(common::repo().join(sketch)).unwrap().into(),
        ),
    ]);
    let read = orbe_scene::read(&files, &path).unwrap_or_else(|e| panic!("{e:#?}"));
    let netlist = parse_with(read.json.as_bytes(), &read.blobs).unwrap();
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
