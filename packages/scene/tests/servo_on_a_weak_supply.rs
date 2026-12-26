//! The `nano-servo-sweep` Block with a resistor and a capacitor put in the servo's supply. The
//! servo cannot start on what the resistor passes, so its supply settles under 3.0 V, it warns, and
//! the run goes on.

use crate::common;

use orbe_engine::{Session, Status};
use orbe_model::Time;
use orbe_scene::Files;
use serde_json::{Value, json};

const STOP: Time = Time::from_ps(300_000_000_000);

/// The most steps the 300 ms may take. A servo that switches at every picosecond takes them all in
/// under a microsecond.
const STEPS: usize = 200_000;

#[test]
fn the_servo_sweep_runs_on_with_a_resistor_in_the_servos_supply() {
    let scene = common::repo().join("blocks/nano-servo-sweep/scene.jsonc");
    let read =
        orbe_scene::read(&Files::disk(), &scene).unwrap_or_else(|found| panic!("{found:#?}"));
    for ohm in [1e3, 1e4] {
        let mut netlist: Value = serde_json::from_str(&read.json).unwrap();
        netlist["nets"].as_array_mut().unwrap().push("weak".into());
        let parts = netlist["parts"].as_array_mut().unwrap();
        let servo = parts
            .iter_mut()
            .find(|part| part["kind"] == "sg90")
            .unwrap();
        let gnd = servo["pins"]["GND"].clone();
        let feed = std::mem::replace(&mut servo["pins"]["VCC"], "weak".into());
        parts.push(json!({
            "name": "r_weak", "kind": "resistor", "pins": { "a": feed, "b": "weak" },
            "resistance": { "value": ohm, "unit": "ohm" }, "ratings": { "power": null },
        }));
        parts.push(json!({
            "name": "c_weak", "kind": "capacitor", "pins": { "a": "weak", "b": gnd },
            "capacitance": { "value": 1e-6, "unit": "F" }, "initial": null,
        }));
        let mut session = Session::open_json(netlist.to_string().as_bytes(), &read.blobs).unwrap();
        let mut steps = 0;
        while let Some(at) = session.next_at().filter(|&at| at <= STOP) {
            session.advance_to(at);
            steps += 1;
            assert!(steps < STEPS, "{ohm} ohm: stuck at {:?}", session.now());
        }
        assert_ne!(session.status(), Status::Faulted, "{ohm} ohm");
        let found = session.diagnostics();
        assert!(
            found
                .iter()
                .any(|found| found.code() == "rating.supply_low"),
            "{ohm} ohm: {found:?}"
        );
    }
}
