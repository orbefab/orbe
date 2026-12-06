//! Two catalog parts that no board holds, each placed alone in a scene as a user would place
//! it: the 4-resistor array follows Ohm's law at the values the scene gives it, and the
//! ATmega16U2 stub drives its TX and DTR pins and refuses a wire to any other pin.

mod common;

use std::fs;

use orbe_engine::Session;
use orbe_engine::blob::Blobs;
use orbe_engine::name::Ref;
use orbe_model::Time;
use orbe_scene::{Diagnostic, Files, Netlist};

const MS: u64 = 1_000_000_000;

const SUPPLY: &str = r#"{
  "format": 1,
  "pins": { "pos": [1], "neg": [2] },
  "params": { "voltage": { "unit": "V", "required": true, "sets": "/voltage" } },
  "model": { "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" } }
}
"#;

/// The scene read from `parts` and `wires`, in a project holding the catalog parts `ids` and a
/// local supply at `./supply/part.jsonc`.
fn read(ids: &[&str], parts: &str, wires: &str, ground: &str) -> Result<Netlist, Vec<Diagnostic>> {
    let dir = tempfile::tempdir().unwrap();
    for id in ids {
        common::copy_dir(
            &common::repo().join("parts").join(id),
            &dir.path().join("parts").join(id),
        );
    }
    fs::create_dir_all(dir.path().join("supply")).unwrap();
    fs::write(dir.path().join("supply/part.jsonc"), SUPPLY).unwrap();
    let scene = format!(
        r#"{{ "format": 1, "parts": {{ {parts} }}, "wires": [{wires}], "ground": "{ground}" }}"#
    );
    fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
    orbe_scene::read(&Files::disk(), &dir.path().join("scene.jsonc"))
}

/// A session on `netlist`, run for 1 ms. A warning fails the test.
fn run(netlist: &Netlist) -> Session {
    let mut session = Session::open_json(netlist.json.as_bytes(), &Blobs::new()).unwrap();
    session.advance_to(Time::from_ps(MS));
    let found = session.diagnostics();
    assert!(found.is_empty(), "{found:?}");
    session
}

fn get(session: &Session, reference: &str) -> f64 {
    session
        .probe()
        .get(&reference.parse::<Ref>().unwrap())
        .unwrap_or_else(|| panic!("no {reference}"))
        .get()
}

fn close(found: f64, want: f64, what: &str) {
    assert!(
        (found - want).abs() <= 1e-6 * want.abs(),
        "{what}: {found} vs {want}"
    );
}

/// Resistor k joins lead k to lead 9-k. The four in series from 5 V, each a different value,
/// so a resistor on the wrong leads or with another's value moves every reading.
#[test]
fn each_resistor_of_the_array_follows_ohm_s_law_at_its_own_value() {
    let ohms = [("a", 100.0), ("b", 220.0), ("c", 1000.0), ("d", 4700.0)];
    let netlist = read(
        &["resistor-array-4x0603"],
        r#""v1": { "type": "./supply/part.jsonc", "voltage": "5" },
        "rn1": { "type": "resistor-array-4x0603", "resistance_a": "100", "resistance_b": "220",
                 "resistance_c": "1k", "resistance_d": "4.7k" }"#,
        r#"["v1.pos", "rn1.1"], ["rn1.8", "rn1.2"], ["rn1.7", "rn1.3"], ["rn1.6", "rn1.4"],
        ["rn1.5", "v1.neg"]"#,
        "v1.neg",
    )
    .unwrap_or_else(|found| panic!("{found:#?}"));
    let session = run(&netlist);
    let total: f64 = ohms.iter().map(|(_, r)| r).sum();
    let amps = 5.0 / total;
    for (name, r) in ohms {
        let v = get(&session, &format!("#rn1__{name}.v"));
        let i = get(&session, &format!("#rn1__{name}.i"));
        close(i, amps, &format!("{name} current"));
        close(v, amps * r, &format!("{name} voltage"));
        close(v / i, r, &format!("{name} resistance"));
    }
}

/// The card keeps the chip's TX (PD3) and DTR (PD7) as idle-high 5 V sources behind 80 ohm.
/// A 1 k load on each reads 5 V * 1000 / 1080.
#[test]
fn the_atmega16u2_holds_tx_and_dtr_high_behind_80_ohm() {
    let netlist = read(
        &["atmega16u2-qfn32", "resistor-axial"],
        r#""u1": { "type": "atmega16u2-qfn32" },
        "r1": { "type": "resistor-axial", "resistance": "1k" },
        "r2": { "type": "resistor-axial", "resistance": "1k" }"#,
        r#"["u1.PD3", "r1.a"], ["r1.b", "u1.GND"], ["u1.PD7", "r2.a"], ["r2.b", "u1.GND"]"#,
        "u1.GND",
    )
    .unwrap_or_else(|found| panic!("{found:#?}"));
    let session = run(&netlist);
    let volts = 5.0 * 1000.0 / 1080.0;
    for (load, source) in [("r1", "host_tx"), ("r2", "host_dtr")] {
        close(get(&session, &format!("#{load}.v")), volts, load);
        close(
            get(&session, &format!("#u1__{source}.i")).abs(),
            volts / 1000.0,
            source,
        );
    }
}

/// A wire to a pin the card lists as not simulated, such as VCC, is refused with the card's
/// reason.
#[test]
fn a_wire_to_the_atmega16u2_s_supply_pin_is_refused_with_the_card_s_reason() {
    let found = read(
        &["atmega16u2-qfn32"],
        r#""v1": { "type": "./supply/part.jsonc", "voltage": "5" },
        "u1": { "type": "atmega16u2-qfn32" }"#,
        r#"["v1.pos", "u1.VCC"], ["v1.neg", "u1.GND"]"#,
        "v1.neg",
    )
    .err()
    .expect("a wire to VCC is refused");
    let found: Vec<(&str, &str)> = found
        .iter()
        .map(|d| (d.code.as_str(), d.message.as_str()))
        .collect();
    assert_eq!(
        found,
        [(
            "not_simulated",
            "u1.VCC: The real ATmega16U2 bridges USB to serial, and the simulation keeps only its \
             TX and DTR outputs, so this pin does nothing."
        )]
    );
}
