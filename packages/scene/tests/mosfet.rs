//! The IRF520 switching a load from a Nano. Pin D9 drives the gate directly
//! or through 100 ohm with 10k from the gate to GND. The drain sinks a red LED behind 220 ohm,
//! or 100 ohm, 10 ohm or 1 ohm, from 5V. The 5V pin sits a Schottky drop under USB, so a heavier
//! load pulls it lower, and D9's high, the gate, with it. The 1 ohm load wants 5 A, more than a
//! 4.5 V gate lets through, so the transistor holds the current at its own limit, about 1.2 A.
//! `gate_hold.hex` sets D9 high in setup and keeps it there, while D7 rises at 100 ms and D8
//! toggles every 200 ms.

use crate::common;

use std::fs;

use orbe_engine::RunStats;
use orbe_engine::diagnostic::Severity;
use orbe_engine::run_folder::Results;
use orbe_scene::Files;

const STOP_PS: u64 = 300_000_000_000;

/// Accepted steps over the 300 ms, 1.5 times the most any shape takes. The shapes take 1427 to
/// 2290. The 5V pin moves each time the sketch changes a pin's load, and D9's high and the gate
/// move with it, so the steps resolve more edges than on a fixed rail.
const MOST_STEPS: u64 = 2290 * 3 / 2;

/// The part's values, from `parts/nmos-irf520-to220/part.jsonc`.
const KP: f64 = 1.259;
const VTO: f64 = 3.18;
const LAMBDA: f64 = 0.0014;

#[derive(Clone, Copy, Debug)]
enum Drive {
    Direct,
    PulledDown,
}

#[derive(Clone, Copy, Debug)]
enum Load {
    Led,
    Ohms(&'static str),
}

const DRIVES: [Drive; 2] = [Drive::Direct, Drive::PulledDown];
const LOADS: [Load; 4] = [
    Load::Led,
    Load::Ohms("100"),
    Load::Ohms("10"),
    Load::Ohms("1"),
];

fn scene(drive: Drive, load: Load) -> String {
    let mut parts = vec![
        r#""nano": { "type": "nano-board", "firmware": "build/gate_hold.hex" }"#.to_string(),
        r#""usb": { "type": "usb-cable-mini-b" }"#.to_string(),
        r#""m1": { "type": "nmos-irf520-to220" }"#.to_string(),
    ];
    let mut wires = vec![r#"["m1.source", "nano.GND"]"#.to_string()];
    match drive {
        Drive::Direct => wires.push(r#"["nano.D9", "m1.gate"]"#.into()),
        Drive::PulledDown => {
            parts.push(r#""rg": { "type": "resistor-axial", "resistance": "100" }"#.into());
            wires.push(r#"["nano.D9", "rg.a"]"#.into());
            wires.push(r#"["rg.b", "m1.gate"]"#.into());
            parts.push(r#""rpd": { "type": "resistor-axial", "resistance": "10k" }"#.into());
            wires.push(r#"["m1.gate", "rpd.a"]"#.into());
            wires.push(r#"["rpd.b", "nano.GND"]"#.into());
        }
    }
    match load {
        Load::Led => {
            parts.push(r#""rl": { "type": "resistor-axial", "resistance": "220" }"#.into());
            parts.push(r#""led1": { "type": "led-3mm" }"#.into());
            wires.push(r#"["nano.5V", "rl.a"]"#.into());
            wires.push(r#"["rl.b", "led1.anode"]"#.into());
            wires.push(r#"["led1.cathode", "m1.drain"]"#.into());
        }
        Load::Ohms(ohms) => {
            parts.push(format!(
                r#""rl": {{ "type": "resistor-axial", "resistance": "{ohms}" }}"#
            ));
            wires.push(r#"["nano.5V", "rl.a"]"#.into());
            wires.push(r#"["rl.b", "m1.drain"]"#.into());
        }
    }
    format!(
        r#"{{ "format": 4, "parts": {{ {} }}, "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }}, "wires": [{}], "nets": {{ "GND": "nano.GND", "gate": "m1.gate", "drain": "m1.drain" }} }}"#,
        parts.join(", "),
        wires.join(", ")
    )
}

/// The shape's netlist, cut to `STOP_PS`, run to its end.
fn run(drive: Drive, load: Load) -> (Results, RunStats) {
    let project = common::project("nano-button");
    fs::copy(
        common::repo().join("packages/engine/tests/firmware/sketch/gate_hold.hex"),
        project.path().join("build/gate_hold.hex"),
    )
    .unwrap();
    let path = project.path().join("mosfet.jsonc");
    fs::write(&path, scene(drive, load)).unwrap();
    let netlist = orbe_scene::read(&Files::disk(), &path).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&netlist.json).unwrap();
    json["analysis"]["transient"]["stop_ps"] = STOP_PS.into();
    let netlist = orbe_engine::netlist::parse(json.to_string().as_bytes()).unwrap();
    orbe_engine::simulate_stats(&netlist)
}

/// The value of `key` on the last row.
fn last(results: &Results, key: &str) -> f64 {
    let trace = results.trace().unwrap();
    let index = trace
        .columns()
        .iter()
        .position(|column| column.to_string() == key)
        .unwrap_or_else(|| panic!("no column {key}"));
    *trace.column(index).last().unwrap()
}

/// Level 1's drain current at `vgs` and `vds`, both positive.
fn square_law(vgs: f64, vds: f64) -> f64 {
    let vov = vgs - VTO;
    let k = 1.0 + LAMBDA * vds;
    if vds >= vov {
        KP / 2.0 * vov * vov * k
    } else {
        KP * vds * (vov - vds / 2.0) * k
    }
}

fn switches_on(drive: Drive, load: Load) {
    let label = format!("{drive:?} {load:?}");
    let (results, stats) = run(drive, load);
    assert_eq!(
        results.count(Severity::Error),
        0,
        "{label}: {:?}",
        results.diagnostics()
    );
    assert!(
        results
            .diagnostics()
            .iter()
            .all(|d| d.code() != "mosfet.body_diode"),
        "{label}: unexpected body diode warning: {:?}",
        results.diagnostics()
    );
    assert!(
        stats.landings <= MOST_STEPS,
        "{label}: {} steps, bound {MOST_STEPS}",
        stats.landings
    );
    let (vgs, vds, id) = (
        last(&results, "#net.gate"),
        last(&results, "#net.drain"),
        last(&results, "#m1.id"),
    );
    let law = square_law(vgs, vds);
    assert!(
        (id - law).abs() <= 1e-6 * law,
        "{label}: id {id} A at vgs {vgs} V and vds {vds} V, where the square law gives {law} A"
    );
    let wanted = match load {
        Load::Led => (0.0125, 0.0130),
        Load::Ohms("100") => (0.0465, 0.0475),
        Load::Ohms("10") => (0.43, 0.445),
        // The USB port holds 1 A, and the board takes the rest.
        Load::Ohms(_) => (0.95, 0.98),
    };
    assert!(
        (wanted.0..=wanted.1).contains(&id),
        "{label}: id {id} A, outside {wanted:?}"
    );
}

#[test]
fn every_gate_drive_switches_every_load_within_the_step_bound() {
    for drive in DRIVES {
        for load in LOADS {
            switches_on(drive, load);
        }
    }
}

/// Every catalog MOSFET carries its datasheet `body_diode_forward_voltage`: reverse-biasing an off
/// device warns `mosfet.body_diode` with its threshold, while a normally wired P-channel high-side
/// switch (`pmos-irf9540n-to220`) stays quiet.
#[test]
fn catalog_mosfets_warn_when_reverse_biased_and_stay_quiet_in_normal_switching() {
    let cases = [
        ("nmos-bss138-sot23", "nmos", "S", "G", "D", 0.8),
        ("nmos-irf520-to220", "nmos", "source", "gate", "drain", 0.67),
        ("pmos-fdn340p-sot23", "pmos", "D", "G", "S", 0.7),
        (
            "pmos-irf9540n-to220",
            "pmos",
            "drain",
            "gate",
            "source",
            0.67,
        ),
    ];
    for (part_id, channel, high_pin, gate_pin, low_pin, vf) in cases {
        let off_gate_net = if channel == "nmos" {
            "psu.center"
        } else {
            "psu.sleeve"
        };
        let scene_text = format!(
            r#"{{
              "format": 1,
              "parts": {{
                "psu": {{ "type": "barrel-jack-dc21", "voltage": "5" }},
                "m1": {{ "type": "{part_id}" }}
              }},
              "wires": [
                ["psu.center", "m1.{high_pin}"],
                ["psu.sleeve", "m1.{low_pin}"],
                ["{off_gate_net}", "m1.{gate_pin}"]
              ],
              "ground": "psu.sleeve"
            }}"#
        );
        let project = common::project("nano-button");
        let path = project.path().join("rev.jsonc");
        fs::write(&path, scene_text).unwrap();
        let netlist = orbe_scene::read(&Files::disk(), &path).unwrap();
        let mut json: serde_json::Value = serde_json::from_str(&netlist.json).unwrap();
        json["analysis"] = serde_json::json!({ "op": {} });
        let parsed = orbe_engine::netlist::parse(json.to_string().as_bytes()).unwrap();
        let results = orbe_engine::simulate(&parsed);
        let found: Vec<_> = results
            .diagnostics()
            .iter()
            .filter(|d| d.code() == "mosfet.body_diode")
            .collect();
        assert_eq!(found.len(), 1, "{part_id}: {:?}", results.diagnostics());
        let doc = serde_json::to_value(found[0]).unwrap();
        assert_eq!(doc["refs"], serde_json::json!(["#m1"]));
        assert_eq!(doc["data"]["channel"], channel);
        assert_eq!(doc["data"]["forward_voltage"], vf);
    }

    // Normal high-side PMOS switch (IRF9540N: source at 12 V, gate at 0 V, drain through 1k to GND).
    let normal_pmos = r#"{
      "format": 1,
      "parts": {
        "psu": { "type": "barrel-jack-dc21", "voltage": "12" },
        "m1": { "type": "pmos-irf9540n-to220" },
        "rl": { "type": "resistor-axial", "resistance": "1k" }
      },
      "wires": [
        ["psu.center", "m1.source"],
        ["psu.sleeve", "m1.gate"],
        ["m1.drain", "rl.a"],
        ["rl.b", "psu.sleeve"]
      ],
      "ground": "psu.sleeve"
    }"#;
    let project = common::project("nano-button");
    let path = project.path().join("pmos_ok.jsonc");
    fs::write(&path, normal_pmos).unwrap();
    let netlist = orbe_scene::read(&Files::disk(), &path).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&netlist.json).unwrap();
    json["analysis"]["transient"]["stop_ps"] = 20_000_000_000u64.into();
    let parsed = orbe_engine::netlist::parse(json.to_string().as_bytes()).unwrap();
    let results = orbe_engine::simulate(&parsed);
    assert_eq!(
        results.diagnostics(),
        [],
        "normal IRF9540N switch must stay quiet"
    );
}

/// A high-side switch whose gate falls through 47k and 100 nF charges 1000 uF within 10 ms. The
/// pulse is over the P-channel part's continuous power, and inside the pulse curves of its sheet.
#[test]
fn a_soft_start_into_a_large_capacitor_is_inside_the_sheets_pulse_curves() {
    for (id, volts, source, gate, drain) in [
        ("pmos-fdn340p-sot23", "5", "S", "G", "D"),
        ("pmos-irf9540n-to220", "12", "source", "gate", "drain"),
    ] {
        let scene = format!(
            r#"{{
              "format": 1,
              "parts": {{
                "psu": {{ "type": "barrel-jack-dc21", "voltage": "{volts}" }},
                "m1": {{ "type": "{id}" }},
                "rg": {{ "type": "resistor-axial", "resistance": "47k" }},
                "cg": {{ "type": "capacitor-ceramic-disc", "capacitance": "100n", "initial": "0V" }},
                "c1": {{ "type": "capacitor-electrolytic-radial", "capacitance": "1000u", "initial": "0V" }},
                "rl": {{ "type": "resistor-axial", "resistance": "1k" }}
              }},
              "wires": [
                ["psu.center", "m1.{source}"], ["psu.center", "cg.a"],
                ["cg.b", "m1.{gate}"], ["m1.{gate}", "rg.a"], ["rg.b", "psu.sleeve"],
                ["m1.{drain}", "c1.pos"], ["c1.pos", "rl.a"],
                ["rl.b", "psu.sleeve"], ["c1.neg", "psu.sleeve"]
              ],
              "ground": "psu.sleeve"
            }}"#
        );
        let project = common::project("nano-button");
        let path = project.path().join("soft.jsonc");
        fs::write(&path, scene).unwrap();
        let netlist = orbe_scene::read(&Files::disk(), &path).unwrap();
        let mut json: serde_json::Value = serde_json::from_str(&netlist.json).unwrap();
        json["analysis"]["transient"]["stop_ps"] = 50_000_000_000u64.into();
        let parsed = orbe_engine::netlist::parse(json.to_string().as_bytes()).unwrap();
        assert_eq!(orbe_engine::simulate(&parsed).diagnostics(), [], "{id}");
    }
}
