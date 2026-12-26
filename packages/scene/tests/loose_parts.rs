//! Two catalog parts that no board holds, each placed alone in a scene as a user would place
//! it: each resistor of the 4-resistor array sits on the leads its card names and takes the
//! value the scene gives it, and the ATmega16U2 stub drives its TX and DTR pins and refuses a
//! wire to any other pin.

use crate::common;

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
        .unwrap()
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

/// Resistor k joins lead k to lead 9-k. Each lead is held at its own voltage from ground, and
/// no two pairs of leads differ by the same voltage, so a resistor's voltage tells which pair it
/// sits on and its current tells its value.
#[test]
fn each_resistor_of_the_array_sits_on_its_own_leads_at_its_own_value() {
    // Lead n is held at `lead_volts[n - 1]`. The marks of a Golomb ruler, so every pair of
    // leads differs by a voltage no other pair does. Lead 8 is ground.
    let lead_volts = [0.1, 0.4, 0.9, 1.5, 2.2, 3.2, 3.4, 0.0];
    let netlist = read(
        &["resistor-array-4x0603"],
        r#""v1": { "type": "./supply/part.jsonc", "voltage": "0.1" },
        "v2": { "type": "./supply/part.jsonc", "voltage": "0.4" },
        "v3": { "type": "./supply/part.jsonc", "voltage": "0.9" },
        "v4": { "type": "./supply/part.jsonc", "voltage": "1.5" },
        "v5": { "type": "./supply/part.jsonc", "voltage": "2.2" },
        "v6": { "type": "./supply/part.jsonc", "voltage": "3.2" },
        "v7": { "type": "./supply/part.jsonc", "voltage": "3.4" },
        "rn1": { "type": "resistor-array-4x0603", "resistance_a": "100", "resistance_b": "220",
                 "resistance_c": "1k", "resistance_d": "4.7k" }"#,
        r#"["v1.pos", "rn1.1"], ["v2.pos", "rn1.2"], ["v3.pos", "rn1.3"], ["v4.pos", "rn1.4"],
        ["v5.pos", "rn1.5"], ["v6.pos", "rn1.6"], ["v7.pos", "rn1.7"], ["rn1.8", "v1.neg"],
        ["v2.neg", "v1.neg"], ["v3.neg", "v1.neg"], ["v4.neg", "v1.neg"], ["v5.neg", "v1.neg"],
        ["v6.neg", "v1.neg"], ["v7.neg", "v1.neg"]"#,
        "v1.neg",
    )
    .unwrap_or_else(|found| panic!("{found:#?}"));
    let session = run(&netlist);
    // A on leads 1 and 8 sees 0.1 V, B on 2 and 7 sees 3.0 V, C on 3 and 6 sees 2.3 V, D on 4
    // and 5 sees 0.7 V.
    for (name, lead, ohms) in [
        ("a", 1, 100.0),
        ("b", 2, 220.0),
        ("c", 3, 1000.0),
        ("d", 4, 4700.0),
    ] {
        let volts: f64 = lead_volts[lead - 1] - lead_volts[8 - lead];
        let v = get(&session, &format!("#rn1__{name}.v"));
        let i = get(&session, &format!("#rn1__{name}.i"));
        close(v.abs(), volts.abs(), &format!("{name} voltage"));
        close(i.abs(), volts.abs() / ohms, &format!("{name} current"));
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
