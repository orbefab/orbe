//! The currents a reader follows, in circuits whose currents one can work out.

use orbe_model::Time;

use super::active::{US, capacitor, circuit, resistor};
use super::fixtures::open;
use crate::name::Name;
use crate::session::BUDGET;
use crate::{Entering, Following};

fn into(part: &str, net: &str) -> Vec<Entering> {
    vec![Entering {
        part: Name::new(part).unwrap(),
        net: Name::new(net).unwrap(),
        sign: 1.0,
    }]
}

/// `farad` from `top` to `gnd`, empty when the run starts.
fn empty(name: &str, farad: f64) -> String {
    capacitor(name, "top", farad).replace(
        "\"initial\": null",
        r#""initial": { "value": 0.0, "unit": "V" }"#,
    )
}

/// 1 kohm charges 0.1 uF and 0.3 uF side by side from 5 V, so 0.4 ms sets the pace. The charge
/// that went in is what the capacitors hold, each its own share, and the heat in the resistor
/// follows from the same exponential.
#[test]
fn the_charge_that_enters_a_part_is_the_charge_it_holds() {
    let parts = [
        resistor("r", "vcc", "top", 1e3),
        empty("c1", 1e-7),
        empty("c3", 3e-7),
    ];
    let mut session = open(&circuit(2000 * US, &["top"], &parts), Vec::new(), BUDGET);
    session.advance_to(Time::from_ps(100 * US));
    let before = session.probe().unwrap().at();
    assert!(session.follow(&[
        into("r", "vcc"),
        into("r", "top"),
        into("c1", "top"),
        into("c3", "top"),
        into("c3", "gnd"),
    ]));
    let from = session.followed().unwrap().from;
    assert!(from <= before);
    session.advance_to(Time::from_ps(900 * US));
    let Following {
        at, sums, passed, ..
    } = session.followed().unwrap();
    assert!(passed.is_empty());
    let tau = 4e8;
    let amps = |t: Time| 5e-3 * libm::exp(-(t.as_ps() as f64) / tau);
    let charge = tau * (amps(from) - amps(at));
    let square = tau / 2.0 * (amps(from) * amps(from) - amps(at) * amps(at));
    for (k, share) in [1.0, -1.0, 0.25, 0.75, -0.75].into_iter().enumerate() {
        let near = |got: f64, want: f64| (got - want).abs() <= 2e-3 * want.abs();
        let sum = sums[k];
        assert!(near(sum.integral, share * charge), "{k}: {sum:?}, {charge}");
        assert!(near(sum.square, share * share * square), "{k}: {sum:?}");
        assert!(near(sum.now, share * amps(at)), "{k}: {sum:?}");
    }
}

/// Following changes no step. A name the circuit lacks follows nothing, and neither does a
/// session that has ended.
#[test]
fn following_changes_no_step() {
    let parts = [
        resistor("r", "vcc", "top", 1e3),
        capacitor("c", "top", 1e-7),
    ];
    let netlist = circuit(2000 * US, &["top"], &parts);
    let [mut plain, mut watched] = [0, 1].map(|_| open(&netlist, Vec::new(), BUDGET));
    assert!(watched.follow(&[into("r", "top")]));
    for k in 1..20 {
        let to = Time::from_ps(k * 70 * US);
        plain.advance_to(to);
        watched.advance_to(to);
        let [plain, watched] = [&plain, &watched].map(|session| session.probe().unwrap());
        assert_eq!(plain.values(), watched.values());
        assert_eq!(plain.integrals(), watched.integrals());
    }
    assert!(!watched.follow(&[into("r", "nowhere")]));
    assert!(watched.followed().is_none());
    plain.advance_to(Time::from_ps(2000 * US));
    assert!(!plain.follow(&[into("r", "top")]));
}

/// Starting `follow()` in the middle of a run sets the first step's left end from the next
/// landing, as a stand-in. That stand-in must not enter the curve history, or steps 2 and 3 bend
/// through a false point.
#[test]
fn follow_mid_run_does_not_keep_the_stand_in_in_history() {
    let netlist = r#"{
      "version": 1,
      "seed": 0,
      "analysis": { "transient": { "stop_ps": 10000000000, "max_step_ps": 500000000, "grid_ps": 10000000 } },
      "ground": "gnd",
      "nets": ["gnd", "vin", "vsw", "vout"],
      "parts": [
        { "name": "v1", "kind": "voltage_source", "pins": { "p": "vin", "n": "gnd" }, "voltage": { "value": 5.0, "unit": "V" } },
        { "name": "sw1", "kind": "switch", "pins": { "a": "vin", "b": "vsw" },
          "on_resistance": { "value": 0.1, "unit": "ohm" }, "off_resistance": { "value": 1e9, "unit": "ohm" },
          "initial": "open", "events": [{ "t_ps": 1000000000, "state": "closed" }, { "t_ps": 6000000000, "state": "open" }], "bounce": null },
        { "name": "r1", "kind": "resistor", "pins": { "a": "vsw", "b": "vout" }, "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } },
        { "name": "c1", "kind": "capacitor", "pins": { "a": "vout", "b": "gnd" }, "capacitance": { "value": 1e-6, "unit": "F" }, "initial": { "value": 0.0, "unit": "V" } }
      ]
    }"#;
    let mut session =
        crate::Session::open_json(netlist.as_bytes(), &crate::Blobs::default()).unwrap();
    // Advance mid-charge so the solver is taking long steps before following starts.
    session.advance_to(Time::from_ps(2_000 * US));
    assert!(session.follow(&[into("r1", "vsw")]));
    let tau = 1000.1e6;
    let amps = |t: Time| (5.0 / 1000.1) * libm::exp(-((t.as_ps() - 1_000_000_000) as f64) / tau);
    let mut prev = session.followed().unwrap();
    for step in 1..=4 {
        let next = session.next_at().unwrap();
        session.advance_to(next);
        let cur = session.followed().unwrap();
        if step >= 2 {
            let got = cur.sums[0].integral - prev.sums[0].integral;
            let want = tau * (amps(prev.at) - amps(cur.at));
            let err = (got - want).abs() / want.abs();
            // Step 2 has no history yet, so it uses the trapezoid rule whose error is (h/tau)^2/12.
            // Steps 3 and 4 fit the quadratic and cubic through accepted points only.
            let h = (cur.at.as_ps() - prev.at.as_ps()) as f64;
            let r = h / tau;
            let bound = match step {
                2 => r * r / 12.0 * 1.1,
                3 => 1e-4,
                _ => 1e-5,
            };
            assert!(
                err < bound,
                "step {step} ({:?}..{:?}): got={got:.6e} want={want:.6e} err={err:.3e} bound={bound:.3e}",
                prev.at,
                cur.at
            );
        }
        prev = cur;
    }
}
