//! A `detent_knob` in a circuit: each detent pulls one 10 kohm pull-up low for the low time,
//! `A` clockwise and `B` counterclockwise, as a session turns its `detents`, a run split and
//! rewound writes the batch's folder, a contact past its current rating warns, and a detent no
//! longer than its low time is refused.

use orbe_model::Time;

use super::active::{US, circuit, resistor};
use super::session::{assert_same_folder, finish};
use crate::diagnostic::{Bounds, Diagnostic, ValueRule};
use crate::finite::Finite;
use crate::name::{Name, Ref};
use crate::netlist::Appended;
use crate::session::{Input, Session, Setting, Status};
use crate::tran::{self, Rows};

/// 8 us closed in a detent of 13 us, the knob's 80 ms and 130 ms scaled down, so 5 us open
/// before each close.
const LOW: u64 = 8 * US;
const DETENT: u64 = 13 * US;

fn knob(detent: u64, ratings: &str) -> String {
    format!(
        r#"{{ "name": "knob", "kind": "detent_knob", "pins": {{ "A": "a", "B": "b", "C": "gnd" }},
          "detents": {{ "value": 0, "unit": "1" }},
          "low_time": {{ "value": {LOW}, "unit": "ps" }},
          "detent_time": {{ "value": {detent}, "unit": "ps" }},
          "on_resistance": {{ "value": 0.1, "unit": "ohm" }}{ratings} }}"#
    )
}

fn netlist(stop_ps: u64, pull_up: f64, ratings: &str) -> crate::netlist::Netlist {
    circuit(
        stop_ps,
        &["a", "b"],
        &[
            resistor("ra", "vcc", "a", pull_up),
            resistor("rb", "vcc", "b", pull_up),
            knob(DETENT, ratings),
        ],
    )
}

fn turn(at_ps: u64, detents: f64) -> Input {
    Input {
        part: Name::new("knob").unwrap(),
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
fn a_session_pulls_a_low_each_detent_clockwise_and_b_counterclockwise() {
    let mut session = Session::open(netlist(100 * US, 10_000.0, "")).unwrap();
    let knob = Name::new("knob").unwrap();
    let level = session.part_level(&knob, "detents").unwrap();
    assert_eq!((level.field, level.unit), ("detents", "1"));
    assert_eq!(session.advance_to(Time::from_ps(5 * US)), Status::Running);
    assert_eq!(lines(&session), (true, true));

    // Two detents clockwise at 10 us: A closes at 15 us and 28 us, each for 8 us.
    session.apply(&turn(10 * US, 2.0)).unwrap();
    let high = (true, true);
    let a = (false, true);
    for (at, want) in [
        (14, high),
        (16, a),
        (22, a),
        (24, high),
        (29, a),
        (35, a),
        (37, high),
    ] {
        assert_eq!(session.advance_to(Time::from_ps(at * US)), Status::Running);
        assert_eq!(lines(&session), want, "at {at} us");
    }

    // Back two detents at 40 us: B closes at 45 us and 58 us.
    session.apply(&turn(40 * US, 0.0)).unwrap();
    let b = (true, false);
    for (at, want) in [
        (44, high),
        (46, b),
        (52, b),
        (54, high),
        (59, b),
        (65, b),
        (67, high),
    ] {
        assert_eq!(session.advance_to(Time::from_ps(at * US)), Status::Running);
        assert_eq!(lines(&session), want, "at {at} us");
    }
    assert!(
        session.diagnostics().is_empty(),
        "{:?}",
        session.diagnostics()
    );
}

#[test]
fn a_closed_contact_holds_its_line_near_ground() {
    let mut session = Session::open(netlist(40 * US, 10_000.0, "")).unwrap();
    session.apply(&turn(US, 1.0)).unwrap();
    assert_eq!(session.advance_to(Time::from_ps(10 * US)), Status::Running);
    // 5 V over 10 kohm into 0.1 ohm is 50 uV.
    assert!(volts(&session, "a") < 1e-4, "{}", volts(&session, "a"));
    assert!(volts(&session, "b") > 4.99);
}

#[test]
fn a_split_and_rewound_session_writes_the_batch_folder() {
    let base = netlist(150 * US, 10_000.0, "");
    let crate::netlist::Analysis::Transient(transient) = *base.analysis() else {
        unreachable!();
    };
    let mut session = tran::record(base.clone(), &transient, Rows::Grid).unwrap();
    let mut batch = base;
    let knob = batch.part_id(&Name::new("knob").unwrap()).unwrap();
    let mut apply = |session: &mut Session, at_ps: u64, detents: f64| {
        let applied = session.apply(&turn(at_ps, detents)).unwrap();
        batch.append(
            knob,
            applied.at,
            Appended::Level {
                field: "detents".to_string(),
                value: Finite::new(detents).unwrap(),
            },
        );
    };
    assert_eq!(session.advance_to(Time::from_ps(3 * US)), Status::Running);
    apply(&mut session, 5 * US, 3.0);
    // Reverse while the second detent holds A closed, inside a step already solved.
    assert_eq!(session.advance_to(Time::from_ps(30 * US)), Status::Running);
    apply(&mut session, 25 * US + 500, -1.0);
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
    // A peak basis, since one 8 us close is too short to lift a sustained average past it.
    let ratings = r#", "ratings": { "current": { "value": 0.01, "unit": "A", "basis": "peak" },
        "voltage": { "value": 5.0, "unit": "V" } }"#;
    // 5 V over 100 ohm is 50 mA through a closed contact, past a 10 mA rating.
    let mut session = Session::open(netlist(40 * US, 100.0, ratings)).unwrap();
    session.apply(&turn(2 * US, 1.0)).unwrap();
    assert_eq!(session.advance_to(Time::from_ps(40 * US)), Status::Stopped);
    let codes: Vec<&str> = session.diagnostics().iter().map(Diagnostic::code).collect();
    assert!(codes.contains(&"rating.current"), "{codes:?}");
    // At 10 kohm the contact passes 0.5 mA and nothing warns, and 5 V open is at its rating.
    let mut session = Session::open(netlist(40 * US, 10_000.0, ratings)).unwrap();
    session.apply(&turn(2 * US, -1.0)).unwrap();
    assert_eq!(session.advance_to(Time::from_ps(40 * US)), Status::Stopped);
    assert!(
        session.diagnostics().is_empty(),
        "{:?}",
        session.diagnostics()
    );
}

#[test]
fn a_detent_no_longer_than_its_low_time_is_refused() {
    let json = format!(
        r#"{{ "version": 1, "seed": 0,
          "analysis": {{ "transient": {{ "stop_ps": {US}, "max_step_ps": {US}, "grid_ps": {US} }} }},
          "ground": "gnd", "nets": ["gnd", "a", "b"],
          "parts": [{}] }}"#,
        knob(LOW, "")
    );
    let errors = crate::netlist::parse(json.as_bytes()).unwrap_err();
    let want = ValueRule::Range(Bounds::Time {
        min_ps: LOW + 1,
        max_ps: i64::MAX as u64,
    });
    assert!(
        errors.iter().any(|error| matches!(
            error,
            Diagnostic::NetlistValue { field, rule, value, .. }
                if field == "detent_time" && *rule == want && *value == LOW as f64
        )),
        "{errors:?}"
    );
    let detent = errors
        .iter()
        .find(|error| matches!(error, Diagnostic::NetlistValue { field, .. } if field == "detent_time"))
        .unwrap();
    assert_eq!(
        detent.message_with(&|r| r.to_string()),
        "#knob detent_time is 8e-6 s; it must be from 8.000001e-6 s to 9223372.036854776 s, \
         in whole picoseconds"
    );
}
