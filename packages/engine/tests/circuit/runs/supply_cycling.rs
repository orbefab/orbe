//! A supply gate that turns off, on, and off again in under 10 us, sixteen times in a row, ends
//! the run with `chip.supply_cycling`. The count stays on the accepted step, so one step at a
//! time and any split close that cycle at the same time.

use std::time::Instant;

use orbe_engine::diagnostic::{Diagnostic, Severity};
use orbe_engine::name::Ref;
use orbe_engine::netlist::{self, Netlist};
use orbe_engine::{Session, Status};
use orbe_model::Time;

/// Far past sixteen cycles of 10 us. A run that misses the error and walks the whole stop is
/// the failure these tests exist to catch.
const STOP_PS: u64 = 1_000_000_000;
const SHORT_PS: u64 = 10_000_000;
const CYCLE_LIMIT: u64 = 16;

fn val(value: f64, unit: &str) -> serde_json::Value {
    serde_json::json!({ "value": value, "unit": unit })
}

/// 2.1 V through 100 ohm onto `vcc`, `farad` from 0 V, and a 74HC595 whose QA is held low
/// through 100 ohm from `vcc`. On, the supply sits near 1.17 V. Off, it rises toward 2.1 V.
fn netlist(farad: f64) -> Netlist {
    let doc = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": {
            "stop_ps": STOP_PS,
            "max_step_ps": 1_000_000u64,
            "grid_ps": STOP_PS,
        } },
        "ground": "gnd",
        "nets": ["gnd", "five", "src", "vcc", "q"],
        "parts": [
            {
                "name": "five", "kind": "voltage_source",
                "pins": { "p": "five", "n": "gnd" }, "voltage": val(5.0, "V"),
            },
            {
                "name": "src", "kind": "voltage_source",
                "pins": { "p": "src", "n": "gnd" }, "voltage": val(2.1, "V"),
            },
            {
                "name": "rs", "kind": "resistor", "pins": { "a": "src", "b": "vcc" },
                "resistance": val(100.0, "ohm"), "ratings": { "power": null },
            },
            {
                "name": "rq", "kind": "resistor", "pins": { "a": "vcc", "b": "q" },
                "resistance": val(100.0, "ohm"), "ratings": { "power": null },
            },
            {
                "name": "cv", "kind": "capacitor", "pins": { "a": "vcc", "b": "gnd" },
                "capacitance": val(farad, "F"), "initial": val(0.0, "V"),
            },
            {
                "name": "u1", "kind": "hc595",
                "pins": {
                    "QB": "gnd", "QC": "gnd", "QD": "gnd", "QE": "gnd", "QF": "gnd", "QG": "gnd",
                    "QH": "gnd", "GND": "gnd", "QHp": "gnd", "SRCLR": "five", "SRCLK": "gnd",
                    "RCLK": "gnd", "OE": "gnd", "SER": "gnd", "QA": "q", "VCC": "vcc",
                },
                "output": {
                    "high_drop": val(0.0, "V"), "high_resistance": val(25.0, "ohm"),
                    "low_drop": val(0.0, "V"), "low_resistance": val(25.0, "ohm"),
                },
                "serial_output": {
                    "high_drop": val(0.0, "V"), "high_resistance": val(50.0, "ohm"),
                    "low_drop": val(0.0, "V"), "low_resistance": val(50.0, "ohm"),
                },
                "input_threshold": { "low": val(0.3, "1"), "high": val(0.7, "1") },
                "ratings": {
                    "pin_current": null, "supply_current": null,
                    "input_margin": null, "output_margin": null,
                },
            },
        ],
    });
    netlist::parse(&serde_json::to_vec(&doc).unwrap()).unwrap()
}

fn open(farad: f64) -> Session {
    Session::open(netlist(farad)).unwrap()
}

fn vcc_bits(session: &Session) -> u64 {
    let vcc: Ref = "#net.vcc".parse().unwrap();
    session.probe().unwrap().get(&vcc).unwrap().get().to_bits()
}

fn fault_text(session: &Session) -> String {
    serde_json::to_string(session.fault().expect("the run faulted")).unwrap()
}

#[expect(clippy::disallowed_methods, reason = "the clock is the measurement")]
fn assert_closed(label: &str, farad: f64) {
    let started = Instant::now();
    let (results, stats) = orbe_engine::simulate_stats(&netlist(farad));
    let wall = started.elapsed();
    let errors: Vec<_> = results
        .diagnostics()
        .iter()
        .filter(|found| found.severity() == Severity::Error)
        .collect();
    assert_eq!(errors.len(), 1, "{label}: {errors:?}");
    let Diagnostic::ChipSupplyCycling {
        part,
        net,
        at,
        period_ps,
    } = errors[0]
    else {
        panic!("{label}: {:?}", errors[0].code());
    };
    assert_eq!(part.to_string(), "#u1");
    assert_eq!(net.to_string(), "#net.vcc");
    assert_eq!(
        errors[0].message_with(&|reference| reference.to_string()),
        format!(
            "#u1 supply #net.vcc cycled with a {period_ps} ps period; add capacitance on the supply or make the supply stiffer"
        )
    );
    assert!(
        *period_ps > 0 && *period_ps < SHORT_PS,
        "{label}: period {period_ps}"
    );
    assert!(
        at.as_ps() < CYCLE_LIMIT * SHORT_PS,
        "{label}: closed at {} ps after {} landings, period {period_ps} ps, {wall:?}",
        at.as_ps(),
        stats.landings
    );
    assert!(
        at.as_ps() >= period_ps.saturating_mul(CYCLE_LIMIT),
        "{label}: closed at {} ps, under {} cycles of {period_ps} ps",
        at.as_ps(),
        CYCLE_LIMIT
    );
    assert!(
        at.as_ps() < period_ps.saturating_mul(24),
        "{label}: closed at {} ps, {} times the {period_ps} ps period",
        at.as_ps(),
        at.as_ps() as f64 / *period_ps as f64
    );
    assert!(
        stats.landings < 5_000,
        "{label}: {} landings",
        stats.landings
    );
    assert!(
        wall.as_secs() < 5,
        "{label}: {wall:?} for {} landings",
        stats.landings
    );
}

#[test]
fn fast_supply_cycles_end_the_run() {
    for (label, farad) in [("1 pF", 1e-12), ("100 pF", 100e-12), ("1 nF", 1e-9)] {
        assert_closed(label, farad);
    }
}

/// One call to the stop, the same run split around the closing step, and one accepted step per
/// call each end on the same error at the same time. The supply reads the same along the way.
#[test]
fn fast_supply_cycles_agree_across_splits_and_rewinds() {
    for (label, farad) in [("1 pF", 1e-12), ("100 pF", 100e-12), ("1 nF", 1e-9)] {
        let mut batch = open(farad);
        assert_eq!(
            batch.advance_to(Time::from_ps(STOP_PS)),
            Status::Faulted,
            "{label}"
        );
        let want = fault_text(&batch);
        let at = batch.now().as_ps();

        let mut stepped = open(farad);
        while let Some(next) = stepped.next_at() {
            let status = stepped.advance_to(next);
            if status == Status::Faulted {
                break;
            }
            assert_eq!(status, Status::Running, "{label}");
        }
        assert_eq!(stepped.status(), Status::Faulted, "{label}");
        assert_eq!(stepped.now().as_ps(), at, "{label}");
        assert_eq!(fault_text(&stepped), want, "{label}");

        let mut probes = vec![1, at / 4, at / 2, at.saturating_sub(1)];
        probes.retain(|point| *point > 0 && *point < at);
        probes.sort_unstable();
        probes.dedup();

        let mut split = open(farad);
        let mut along = open(farad);
        for point in probes {
            assert_eq!(
                split.advance_to(Time::from_ps(point)),
                Status::Running,
                "{label} at {point}"
            );
            loop {
                let next = along.next_at().expect("still running");
                if next >= Time::from_ps(point) {
                    break;
                }
                assert_eq!(along.advance_to(next), Status::Running, "{label}");
            }
            assert_eq!(
                along.advance_to(Time::from_ps(point)),
                Status::Running,
                "{label} at {point}"
            );
            let mut once = open(farad);
            assert_eq!(
                once.advance_to(Time::from_ps(point)),
                Status::Running,
                "{label} at {point}"
            );
            let bits = vcc_bits(&once);
            assert_eq!(vcc_bits(&split), bits, "{label} at {point}");
            assert_eq!(vcc_bits(&along), bits, "{label} at {point}");
        }
        for point in [at, at + 1000] {
            assert_eq!(
                split.advance_to(Time::from_ps(point)),
                Status::Faulted,
                "{label} at {point}"
            );
            assert_eq!(split.now().as_ps(), at, "{label}");
            assert_eq!(fault_text(&split), want, "{label}");
        }
        assert_eq!(along.advance_to(Time::from_ps(STOP_PS)), Status::Faulted);
        assert_eq!(along.now().as_ps(), at, "{label}");
        assert_eq!(fault_text(&along), want, "{label}");
    }
}
