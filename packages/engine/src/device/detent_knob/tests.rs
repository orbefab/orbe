//! The knob driven directly: one contact a direction, the low time and the cadence, a target
//! that runs ahead of the knob, a reversal while a contact is closed and before one closes, the
//! start detent, and a run split at any limits.

use orbe_model::{Cx, Device, Drive, Fields, Inputs, Readings, Stop, Time, Value};

use super::model::DetentKnob;

/// 80 ms closed in a detent of 130 ms, so 50 ms open before each close.
const LOW_PS: u64 = 80_000_000_000;
const DETENT_PS: u64 = 130_000_000_000;
const OPEN_PS: u64 = DETENT_PS - LOW_PS;

fn knob(start: i64) -> DetentKnob {
    let params = [
        ("low_ps", Value::Int(LOW_PS as i64)),
        ("detent_ps", Value::Int(DETENT_PS as i64)),
        ("start", Value::Int(start)),
    ];
    DetentKnob::new(&Fields::new(&params)).unwrap()
}

fn cx(detents: f64) -> Cx {
    Cx::new(Readings::NONE).with_inputs(Inputs::NONE.with(0, detents))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Contacts {
    Open,
    A,
    B,
}

fn contacts(dev: &DetentKnob) -> Contacts {
    let drives = dev.drive();
    let closed = |k: usize| match drives.get(k) {
        Drive::Off => false,
        Drive::Low => true,
        other => panic!("a contact is open or closed, not {other:?}"),
    };
    match (closed(0), closed(1)) {
        (false, false) => Contacts::Open,
        (true, false) => Contacts::A,
        (false, true) => Contacts::B,
        (true, true) => panic!("both contacts closed"),
    }
}

/// Every stop up to `limit` with `detents` held, and the contacts after each.
fn run(dev: &mut DetentKnob, detents: f64, limit: u64) -> Vec<(u64, Contacts)> {
    let mut seen = Vec::new();
    while let Some(Stop { at, .. }) = dev.run_until(&mut cx(detents), Time::from_ps(limit)) {
        seen.push((at.as_ps(), contacts(dev)));
    }
    seen
}

/// The closes and opens of `n` detents on `contact` from rest at `from`.
fn detents(from: u64, n: u64, contact: Contacts) -> Vec<(u64, Contacts)> {
    (0..n)
        .flat_map(|k| {
            let start = from + k * DETENT_PS;
            [
                (start + OPEN_PS, contact),
                (start + DETENT_PS, Contacts::Open),
            ]
        })
        .collect()
}

#[test]
fn clockwise_closes_a_for_the_low_time_each_detent() {
    let mut dev = knob(0);
    assert_eq!(contacts(&dev), Contacts::Open);
    assert!(run(&mut dev, 0.0, 10 * DETENT_PS).is_empty());
    let from = 10 * DETENT_PS;
    let stops = run(&mut dev, 3.0, 100 * DETENT_PS);
    assert_eq!(stops, detents(from, 3, Contacts::A));
    for pair in stops.chunks(2) {
        assert_eq!(pair[1].0 - pair[0].0, LOW_PS);
    }
}

#[test]
fn counterclockwise_closes_b() {
    let mut dev = knob(0);
    run(&mut dev, 0.0, DETENT_PS);
    let stops = run(&mut dev, -2.0, 100 * DETENT_PS);
    assert_eq!(stops, detents(DETENT_PS, 2, Contacts::B));
}

#[test]
fn a_target_far_ahead_queues_at_the_knobs_cadence() {
    // Ten detents asked at once take ten detent times, each a full close and open.
    let mut dev = knob(0);
    let set_at = 3 * DETENT_PS + 123;
    run(&mut dev, 0.0, set_at);
    let stops = run(&mut dev, 10.0, 1000 * DETENT_PS);
    assert_eq!(stops, detents(set_at, 10, Contacts::A));
    assert_eq!(stops.last().unwrap().0, set_at + 10 * DETENT_PS);
}

#[test]
fn a_reversal_while_a_is_closed_lets_it_open_then_turns_back_on_b() {
    let mut dev = knob(0);
    run(&mut dev, 0.0, 1);
    // Toward detent 3. A closes at 1 + 50 ms.
    let first = run(&mut dev, 3.0, 1 + OPEN_PS + 10);
    assert_eq!(first, [(1 + OPEN_PS, Contacts::A)]);
    // Back to detent -1 while A is closed: A opens at its time, then two detents on B.
    let back = run(&mut dev, -1.0, 100 * DETENT_PS);
    let mut want = vec![(1 + DETENT_PS, Contacts::Open)];
    want.extend(detents(1 + DETENT_PS, 2, Contacts::B));
    assert_eq!(back, want);
}

#[test]
fn a_target_that_comes_back_before_a_close_turns_nothing() {
    let mut dev = knob(0);
    run(&mut dev, 0.0, 1);
    assert!(run(&mut dev, 1.0, 1 + OPEN_PS / 2).is_empty());
    assert!(run(&mut dev, 0.0, 100 * DETENT_PS).is_empty());
    assert_eq!(contacts(&dev), Contacts::Open);
    // A later turn starts from rest at its own change.
    let from = 100 * DETENT_PS;
    assert_eq!(
        run(&mut dev, 1.0, 200 * DETENT_PS),
        detents(from, 1, Contacts::A)
    );
}

#[test]
fn the_knob_starts_on_its_initial_detent_and_rounds_a_fraction() {
    let mut dev = knob(2);
    assert!(run(&mut dev, 2.4, DETENT_PS).is_empty());
    // 2.5 rounds half away from zero, to 3: one detent clockwise.
    assert_eq!(
        run(&mut dev, 2.5, 10 * DETENT_PS),
        detents(DETENT_PS, 1, Contacts::A)
    );
    // -0.5 rounds to -1, four detents back from 3.
    assert_eq!(
        run(&mut dev, -0.5, 100 * DETENT_PS),
        detents(10 * DETENT_PS, 4, Contacts::B)
    );
}

#[test]
fn a_run_split_at_any_limits_is_the_same_run() {
    let script = [
        (0.0, 2 * DETENT_PS),
        (4.0, 3 * DETENT_PS + OPEN_PS + 7),
        (-2.0, 3 * DETENT_PS + OPEN_PS + LOW_PS / 3),
        (0.0, 20 * DETENT_PS),
        (0.0, 21 * DETENT_PS),
    ];
    let mut whole = knob(0);
    let mut stops = Vec::new();
    for &(detents, until) in &script {
        stops.extend(run(&mut whole, detents, until));
    }
    let mut split = knob(0);
    let mut chunked = Vec::new();
    let mut from = 0;
    for &(detents, until) in &script {
        let mut t = from;
        while t < until {
            t = (t + 3_333_333_337).min(until);
            chunked.extend(run(&mut split, detents, t));
        }
        from = until;
    }
    assert_eq!(chunked, stops);
    assert_eq!(split, whole);
    // A then B, never both, and an open between any two closes.
    let closes: Vec<Contacts> = stops
        .iter()
        .map(|&(_, c)| c)
        .filter(|&c| c != Contacts::Open)
        .collect();
    assert_eq!(closes, [Contacts::A, Contacts::A, Contacts::B, Contacts::B]);
    for pair in stops.windows(2) {
        assert!(pair[0].1 == Contacts::Open || pair[1].1 == Contacts::Open);
    }
}

#[test]
fn a_detent_no_longer_than_its_low_time_is_refused() {
    for detent_ps in [LOW_PS, LOW_PS - 1] {
        let params = [
            ("low_ps", Value::Int(LOW_PS as i64)),
            ("detent_ps", Value::Int(detent_ps as i64)),
        ];
        assert!(DetentKnob::new(&Fields::new(&params)).is_err());
    }
}
