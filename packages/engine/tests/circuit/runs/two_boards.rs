//! Two boards on two supplies that share no ground. Only leakage holds the second one's ground, so
//! rounding of the currents inside it moves all of it by microvolts from one solve to the next.

use std::collections::BTreeMap;
use std::fs;

use crate::runs::common::repo;
use orbe_engine::diagnostic::Severity;
use orbe_engine::timestamp::Timestamp;
use serde_json::Value;

const MS: u64 = 1_000_000_000;

/// `atmega-button` for 5 ms, and a copy of it whose `PD2` is on the first one's `PD1`, as a
/// serial line runs between two boards.
#[test]
fn two_boards_with_no_ground_between_them_run() {
    let path = repo("packages/engine/tests/circuits/atmega-button/netlist.json");
    let mut netlist: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    netlist["analysis"]["transient"] = serde_json::json!({
        "stop_ps": 5 * MS, "max_step_ps": MS / 10, "grid_ps": MS / 10
    });
    let nets = netlist["nets"].as_array().unwrap().clone();
    let named: BTreeMap<String, String> = (nets.iter().map(|net| net.as_str().unwrap()))
        .map(|net| {
            let own = format!("two_{net}");
            (
                net.to_string(),
                if net == "pd2" { "pd1".into() } else { own },
            )
        })
        .collect();
    let more = named.values().filter(|net| *net != "pd1");
    let more: Vec<Value> = more.map(|net| net.as_str().into()).collect();
    netlist["nets"].as_array_mut().unwrap().extend(more);
    let parts = netlist["parts"].as_array_mut().unwrap();
    let copies: Vec<Value> = (parts.iter())
        .map(|part| {
            let mut copy = part.clone();
            copy["name"] = format!("two_{}", part["name"].as_str().unwrap()).into();
            for net in copy["pins"].as_object_mut().unwrap().values_mut() {
                *net = named[net.as_str().unwrap()].as_str().into();
            }
            copy
        })
        .collect();
    parts.extend(copies);
    let run = orbe_engine::run(
        netlist.to_string().as_bytes(),
        Timestamp::from_unix_seconds(0),
    );
    let found = run.results.diagnostics();
    assert!(
        found.iter().all(|d| d.severity() == Severity::Warning),
        "{found:?}"
    );
    let trace = run.results.trace().unwrap();
    let last = |net: &str| {
        let net = format!("#net.{net}").parse().unwrap();
        let k = trace.columns().iter().position(|c| *c == net).unwrap();
        *trace.column(k).last().unwrap()
    };
    let supply = last("two_vcc") - last("two_gnd");
    assert!((supply - 5.0).abs() < 0.01, "{supply} V");
}
