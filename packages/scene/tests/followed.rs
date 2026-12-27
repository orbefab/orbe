//! The current [`Session::follow`] reads at a part's pins, against the one the engine reports for
//! that part over the same time, on whole Blocks: on every step, across each restart and through
//! each capacitor.

use crate::common;
use crate::records::{CASES, Case, on_edges};

use orbe_engine::blob::Blobs;
use orbe_engine::name::{Name, Quantity, Ref};
use orbe_engine::{Entering, Session};
use orbe_model::Time;
use orbe_scene::Files;
use serde_json::Value;

const MS: u64 = 1_000_000_000;

/// A button and an LED, and a motor whose diode carries its current each time the MOSFET opens.
const BLOCKS: [&str; 2] = ["nano-button-led", "nano-dc-motor-mosfet"];

#[test]
fn the_current_into_a_part_is_the_one_the_engine_reports() {
    for block in BLOCKS {
        agree(block);
    }
}

fn agree(block: &str) {
    let scene = (common::repo().join("blocks"))
        .join(block)
        .join("scene.jsonc");
    let netlist = orbe_scene::read(&Files::disk(), &scene).unwrap();
    let json: Value = serde_json::from_str(&netlist.json).unwrap();
    let mut session = Session::open_json(netlist.json.as_bytes(), &netlist.blobs).unwrap();
    let start = session.probe().unwrap();
    let column = |part: &Name| {
        let current = Ref::Quantity(part.clone(), Quantity::I);
        start.refs().iter().position(|r| *r == current)
    };
    // Each part of two pins on two nets, with the column of its current.
    let parts: Vec<(Name, [Name; 2], usize)> = (json["parts"].as_array().unwrap().iter())
        .filter_map(|part| {
            let nets: Vec<&str> = (part["pins"].as_object()?.values())
                .filter_map(Value::as_str)
                .collect();
            let name = Name::new(part["name"].as_str()?).unwrap();
            let [a, b] = nets[..] else { return None };
            let nets = [a, b].map(|net| Name::new(net).unwrap());
            Some((name.clone(), nets, column(&name).filter(|_| a != b)?))
        })
        .collect();
    assert!(!parts.is_empty(), "{block}");
    let sums: Vec<Vec<Entering>> = (parts.iter())
        .flat_map(|(part, nets, _)| {
            nets.clone().map(|net| {
                let part = part.clone();
                vec![Entering {
                    part,
                    net,
                    sign: 1.0,
                }]
            })
        })
        .collect();
    assert!(session.follow(&sums));
    session.advance_to(Time::from_ps(40 * MS));
    let (following, probe) = (session.followed().unwrap(), session.probe().unwrap());
    // The probe stands past the last step, by at most one.
    let past = (probe.at().as_ps() - following.at.as_ps()) as f64;
    // 1 nA over the run.
    let floor = 1e-9 * (40 * MS) as f64;
    for ((part, _, column), sums) in parts.iter().zip(following.sums.chunks(2)) {
        let want = probe.integrals()[*column] - past * probe.values()[*column].get();
        let [a, b] = [sums[0].integral, sums[1].integral];
        assert!(
            (a.abs() - want.abs()).abs() <= 1e-3 * want.abs() + floor,
            "{block} {part:?}: {a} is not {want}"
        );
        assert!(
            (a + b).abs() <= 1e-6 * a.abs() + floor,
            "{block} {part:?}: {a} enters and {b} leaves"
        );
    }
}

/// The lows of an I2C bus that runs as records count as they do on its edges, at each part and
/// each net. One Block writes to its display, and the other reads its sensor.
#[test]
fn a_bus_that_runs_as_records_takes_what_it_takes_on_its_edges() {
    let i2c = CASES.iter().filter(|case| case.clock == "SCL");
    for case in i2c {
        let block = case.block;
        let scene = (common::repo().join("blocks"))
            .join(block)
            .join("scene.jsonc");
        let read = orbe_scene::read(&Files::disk(), &scene).unwrap();
        let netlist: Value = serde_json::from_str(&read.json).unwrap();
        let parts = netlist["parts"].as_array().unwrap();
        let mut pins: Vec<(&str, &str)> = (parts.iter())
            .filter_map(|part| Some((part["name"].as_str()?, part["pins"].as_object()?)))
            .flat_map(|(name, pins)| {
                (pins.values().filter_map(Value::as_str)).map(move |net| (name, net))
            })
            .collect();
        pins.sort_unstable();
        pins.dedup();
        let bus = parts.iter().find(|part| part["name"] == case.part).unwrap();
        let bus = ["SCL", "SDA"].map(|pin| bus["pins"][pin].as_str().unwrap());
        let (records, sent) = taken(&netlist, &read.blobs, &pins, case);
        let (edges, kept) = taken(&on_edges(case, &netlist), &read.blobs, &pins, case);
        assert!(sent && !kept, "{block}: {sent} and {kept}");
        // What the module's own pull-ups give the two lines.
        let whole: f64 = (pins.iter().zip(&edges))
            .filter(|((part, net), _)| {
                let part = parts.iter().find(|p| p["name"] == *part).unwrap();
                part["kind"] == "resistor" && bus.contains(net)
            })
            .map(|(_, coulomb)| coulomb.abs())
            .sum();
        assert!(whole > 1e-6, "{block}: {whole}");
        for ((pin, records), edges) in pins.iter().zip(records).zip(edges) {
            assert!(
                (records - edges).abs() <= 0.03 * whole,
                "{block} {pin:?}: {records} C as records and {edges} C on edges, of {whole} C"
            );
        }
    }
}

/// Coulomb that enter each part at each net over the Block's run, and whether the bus sent records.
fn taken(netlist: &Value, blobs: &Blobs, pins: &[(&str, &str)], case: &Case) -> (Vec<f64>, bool) {
    let json = serde_json::to_vec(netlist).unwrap();
    let mut session = Session::open_json(&json, blobs).unwrap();
    let sums: Vec<Vec<Entering>> = (pins.iter())
        .map(|&(part, net)| {
            let [part, net] = [part, net].map(|name| Name::new(name).unwrap());
            vec![Entering {
                part,
                net,
                sign: 1.0,
            }]
        })
        .collect();
    assert!(session.follow(&sums));
    let end = Time::from_ps(case.stops[1] * MS);
    session.advance_to(end);
    let followed = session.followed().unwrap();
    // The two runs' last steps end at different times.
    let rest = (end.as_ps() - followed.at.as_ps()) as f64;
    let coulomb = (followed.sums.iter()).map(|sum| (sum.integral + rest * sum.now) * 1e-12);
    (coulomb.collect(), (case.sent)(&session))
}
