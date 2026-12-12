//! A `quadrature_encoder` in a circuit: its contacts pull 10 kohm pull-ups low in Gray code
//! as a session turns its `detents`, a run split and rewound writes the batch's folder, a
//! contact past its current rating warns, and counts that leave a fraction of a quarter step
//! are refused.

use orbe_model::Time;

use super::active::{US, circuit, resistor};
use super::session::{assert_same_folder, finish};
use crate::diagnostic::{Diagnostic, ValueRule};
use crate::finite::Finite;
use crate::name::{Name, Ref};
use crate::netlist::Appended;
use crate::session::{Input, Session, Setting, Status};
use crate::tran::{self, Rows};

/// 20 us a detent, two quarter steps of 10 us on a 15-pulse, 30-detent shaft.
const DETENT: u64 = 20 * US;

fn encoder(detents_per_turn: u32, ratings: &str) -> String {
    format!(
        r#"{{ "name": "enc", "kind": "quadrature_encoder", "pins": {{ "A": "a", "B": "b", "C": "gnd" }},
          "detents": {{ "value": 0, "unit": "1" }},
          "detents_per_turn": {{ "value": {detents_per_turn}, "unit": "1" }},
          "pulses_per_turn": {{ "value": 15, "unit": "1" }},
          "detent_time": {{ "value": {DETENT}, "unit": "ps" }},
          "on_resistance": {{ "value": 0.2, "unit": "ohm" }}{ratings} }}"#
    )
}

fn netlist(stop_ps: u64, pull_up: f64, ratings: &str) -> crate::netlist::Netlist {
    circuit(
        stop_ps,
        &["a", "b"],
        &[
            resistor("ra", "vcc", "a", pull_up),
            resistor("rb", "vcc", "b", pull_up),
            encoder(30, ratings),
        ],
    )
}

fn turn(at_ps: u64, detents: f64) -> Input {
    Input {
        part: Name::new("enc").unwrap(),
        at: Time::from_ps(at_ps),
        setting: Setting::Level {
            field: "detents".to_string(),
            value: Finite::new(detents).unwrap(),
        },
    }
}

fn volts(session: &Session, net: &str) -> f64 {
    let r: Ref = format!("#net.{net}").parse().unwrap();
    session.probe().unwrap().get(&r).unwrap().get()
}

/// `a` and `b` read high, as (A, B).
fn lines(session: &Session) -> (bool, bool) {
    (volts(session, "a") > 2.5, volts(session, "b") > 2.5)
}

#[test]
fn a_session_turns_the_shaft_through_the_gray_code_on_its_pull_ups() {
    let mut session = Session::open(netlist(200 * US, 10_000.0, "")).unwrap();
    let enc = Name::new("enc").unwrap();
    let level = session.part_level(&enc, "detents").unwrap();
    assert_eq!((level.field, level.unit), ("detents", "1"));
    assert_eq!(session.advance_to(Time::from_ps(5 * US)), Status::Running);
    assert_eq!(lines(&session), (true, true));
    assert_eq!(session.angle(&enc), Some(0.0));

    session.apply(&turn(10 * US, 1.0)).unwrap();
    // The first quarter step lands at 20 us, the second, the detent, at 30 us.
    for (at, want, deg) in [
        (19, (true, true), 0.0),
        (21, (false, true), 6.0),
        (31, (false, false), 12.0),
    ] {
        assert_eq!(session.advance_to(Time::from_ps(at * US)), Status::Running);
        assert_eq!(lines(&session), want, "at {at} us");
        assert_eq!(session.angle(&enc), Some(deg), "at {at} us");
    }
    // A contact closed through 0.2 ohm under a 10 kohm pull-up sits near 0.1 mV.
    assert!(volts(&session, "a") < 1e-3);

    // Back two detents from both closed: B opens first, the code run backward.
    session.apply(&turn(40 * US, -1.0)).unwrap();
    for (at, want) in [
        (51, (false, true)),
        (61, (true, true)),
        (71, (true, false)),
        (81, (false, false)),
    ] {
        assert_eq!(session.advance_to(Time::from_ps(at * US)), Status::Running);
        assert_eq!(lines(&session), want, "at {at} us");
    }
    assert_eq!(session.angle(&enc), Some(-12.0));
    assert!(
        session.diagnostics().is_empty(),
        "{:?}",
        session.diagnostics()
    );
}

#[test]
fn a_split_and_rewound_session_writes_the_batch_folder() {
    let base = netlist(150 * US, 10_000.0, "");
    let crate::netlist::Analysis::Transient(transient) = *base.analysis() else {
        unreachable!();
    };
    let mut session = tran::record(base.clone(), &transient, Rows::Grid).unwrap();
    let mut batch = base;
    let enc = batch.part_id(&Name::new("enc").unwrap()).unwrap();
    let mut apply = |session: &mut Session, at_ps: u64, detents: f64| {
        let applied = session.apply(&turn(at_ps, detents)).unwrap();
        batch.append(
            enc,
            applied.at,
            Appended::Level {
                field: "detents".to_string(),
                value: Finite::new(detents).unwrap(),
            },
        );
    };
    assert_eq!(session.advance_to(Time::from_ps(3 * US)), Status::Running);
    apply(&mut session, 5 * US, 2.0);
    // Reverse partway through the second detent, inside a step already solved.
    assert_eq!(session.advance_to(Time::from_ps(42 * US)), Status::Running);
    apply(&mut session, 37 * US + 500, -1.0);
    for t in [43 * US, 61 * US + 7, 90 * US, 123_456_789] {
        assert_eq!(session.advance_to(Time::from_ps(t)), Status::Running);
    }
    apply(&mut session, 125 * US, 0.0);
    assert_eq!(session.advance_to(Time::from_ps(150 * US)), Status::Stopped);
    let streamed = finish(session);
    let reference = crate::simulate(&batch);
    assert_same_folder(&[], &batch, &reference, &streamed);
}

#[test]
fn a_contact_past_its_current_rating_warns() {
    let ratings = r#", "ratings": { "current": { "value": 0.01, "unit": "A" },
        "voltage": { "value": 5.0, "unit": "V" } }"#;
    // 5 V over 100 ohm is 50 mA through a closed contact, past the 10 mA rating.
    let mut session = Session::open(netlist(60 * US, 100.0, ratings)).unwrap();
    session.apply(&turn(2 * US, 1.0)).unwrap();
    assert_eq!(session.advance_to(Time::from_ps(60 * US)), Status::Stopped);
    let codes: Vec<&str> = session.diagnostics().iter().map(Diagnostic::code).collect();
    assert!(codes.contains(&"rating.current"), "{codes:?}");
    // At 10 kohm the contact passes 0.5 mA and nothing warns, and 5 V open is at its rating.
    let mut session = Session::open(netlist(60 * US, 10_000.0, ratings)).unwrap();
    session.apply(&turn(2 * US, 1.0)).unwrap();
    assert_eq!(session.advance_to(Time::from_ps(60 * US)), Status::Stopped);
    assert!(
        session.diagnostics().is_empty(),
        "{:?}",
        session.diagnostics()
    );
}

#[test]
fn counts_that_leave_a_fraction_of_a_quarter_step_are_refused() {
    let json = format!(
        r#"{{ "version": 1, "seed": 0,
          "analysis": {{ "transient": {{ "stop_ps": {US}, "max_step_ps": {US}, "grid_ps": {US} }} }},
          "ground": "gnd", "nets": ["gnd", "a", "b"],
          "parts": [{}] }}"#,
        encoder(40, "")
    );
    let errors = crate::netlist::parse(json.as_bytes()).unwrap_err();
    assert!(
        errors.iter().any(|error| matches!(
            error,
            Diagnostic::NetlistValue { field, rule: ValueRule::Detents, value, .. }
                if field == "detents_per_turn" && *value == 40.0
        )),
        "{errors:?}"
    );
}
