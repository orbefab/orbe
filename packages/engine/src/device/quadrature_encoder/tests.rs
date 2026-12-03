//! The shaft and its Gray code, driven directly: the code both ways, a reversal partway through
//! a detent, the step times, the angle between stops, and a run split at any limits.

use orbe_model::{Cx, Device, Drive, Fields, Inputs, Readings, Stop, Time, Value};

use super::model::QuadratureEncoder;

/// 20 ms a detent, as `parts/ec11-encoder` sets it.
const DETENT_PS: u64 = 20_000_000_000;

/// A 15-pulse, 30-detent shaft (Alps EC11E15244G1): two quarter steps a detent.
fn ec11(start: i64) -> QuadratureEncoder {
    encoder(15, 30, start)
}

fn encoder(pulses: i64, detents: i64, start: i64) -> QuadratureEncoder {
    let params = [
        ("pulses_per_turn", Value::Int(pulses)),
        ("detents_per_turn", Value::Int(detents)),
        ("detent_ps", Value::Int(DETENT_PS as i64)),
        ("start", Value::Int(start)),
    ];
    QuadratureEncoder::new(&Fields::new(&params)).unwrap()
}

fn cx(detents: f64) -> Cx {
    Cx::new(Readings::NONE).with_inputs(Inputs::NONE.with(0, detents))
}

/// Contact A and contact B, `true` while open.
fn contacts(dev: &QuadratureEncoder) -> (bool, bool) {
    let drives = dev.drive();
    let open = |k: usize| match drives.get(k) {
        Drive::Off => true,
        Drive::Low => false,
        other => panic!("a contact is open or closed, not {other:?}"),
    };
    (open(0), open(1))
}

/// Every stop up to `limit` with `detents` held, and the contacts after each.
fn run(dev: &mut QuadratureEncoder, detents: f64, limit: u64) -> Vec<(u64, (bool, bool))> {
    let mut seen = Vec::new();
    while let Some(Stop { at, .. }) = dev.run_until(&mut cx(detents), Time::from_ps(limit)) {
        seen.push((at.as_ps(), contacts(dev)));
    }
    seen
}

fn codes(stops: &[(u64, (bool, bool))]) -> Vec<(bool, bool)> {
    stops.iter().map(|&(_, code)| code).collect()
}

const OPEN: (bool, bool) = (true, true);
const A_CLOSED: (bool, bool) = (false, true);
const BOTH_CLOSED: (bool, bool) = (false, false);
const B_CLOSED: (bool, bool) = (true, false);

#[test]
fn clockwise_plays_the_gray_code_with_a_first() {
    let mut dev = ec11(0);
    assert_eq!(contacts(&dev), OPEN);
    assert!(run(&mut dev, 0.0, 10 * DETENT_PS).is_empty());
    let stops = run(&mut dev, 2.0, 20 * DETENT_PS);
    assert_eq!(
        codes(&stops),
        [A_CLOSED, BOTH_CLOSED, B_CLOSED, OPEN],
        "11, 01, 00, 10, 11 as (A, B) with 1 open"
    );
    // A detent rests on both open or both closed, the sheet's detent stability points.
    assert_eq!(stops[1].1, BOTH_CLOSED);
    assert_eq!(stops[3].1, OPEN);
}

#[test]
fn counterclockwise_plays_the_code_backward() {
    let mut dev = ec11(0);
    run(&mut dev, 0.0, DETENT_PS);
    let stops = run(&mut dev, -2.0, 20 * DETENT_PS);
    assert_eq!(codes(&stops), [B_CLOSED, BOTH_CLOSED, A_CLOSED, OPEN]);
}

#[test]
fn each_step_changes_one_contact_even_when_the_target_reverses_mid_detent() {
    let mut dev = ec11(0);
    run(&mut dev, 0.0, DETENT_PS);
    // Turn toward detent 3. The first quarter step lands half a detent later.
    let quarter = DETENT_PS / 2;
    let first = run(&mut dev, 3.0, DETENT_PS + quarter + quarter / 2);
    assert_eq!(first, [(DETENT_PS + quarter, A_CLOSED)]);
    // Partway to the next step, the target reverses to detent -1.
    let back = run(&mut dev, -1.0, 10 * DETENT_PS);
    let mut all = vec![OPEN];
    all.extend(codes(&first));
    all.extend(codes(&back));
    for pair in all.windows(2) {
        let changed = usize::from(pair[0].0 != pair[1].0) + usize::from(pair[0].1 != pair[1].1);
        assert_eq!(changed, 1, "{all:?}");
    }
    // The cadence holds: the reversal's first step comes a quarter step after the last one.
    assert_eq!(back[0], (DETENT_PS + 2 * quarter, OPEN));
    assert_eq!(codes(&back), [OPEN, B_CLOSED, BOTH_CLOSED]);
    assert_eq!(back.last().unwrap().0, DETENT_PS + 4 * quarter);
}

#[test]
fn a_turn_of_n_detents_takes_n_detent_times() {
    let mut dev = ec11(0);
    let set_at = 3 * DETENT_PS + 123;
    run(&mut dev, 0.0, set_at);
    let stops = run(&mut dev, 5.0, 100 * DETENT_PS);
    assert_eq!(stops.len(), 10);
    let quarter = DETENT_PS / 2;
    for (k, &(at, _)) in stops.iter().enumerate() {
        assert_eq!(at, set_at + (k as u64 + 1) * quarter);
    }
    assert_eq!(stops.last().unwrap().0, set_at + 5 * DETENT_PS);
    // A 20-pulse, 20-detent shaft makes four quarter steps a detent in the same detent time.
    let mut full = encoder(20, 20, 0);
    run(&mut full, 0.0, set_at);
    let stops = run(&mut full, 1.0, 100 * DETENT_PS);
    assert_eq!(codes(&stops), [A_CLOSED, BOTH_CLOSED, B_CLOSED, OPEN]);
    assert_eq!(stops.last().unwrap().0, set_at + DETENT_PS);
}

#[test]
fn the_shaft_starts_on_its_initial_detent_and_rounds_a_fraction() {
    // Detent 1 on a 30-detent shaft is two quarter steps, both closed.
    let dev = ec11(2);
    assert_eq!(contacts(&dev), BOTH_CLOSED);
    assert_eq!(dev.angle_at(Time::ZERO), Some(12_000));
    // 0.3 detents is 0.6 quarter steps, which rounds to one.
    let mut dev = ec11(0);
    run(&mut dev, 0.0, 1);
    assert_eq!(codes(&run(&mut dev, 0.3, 10 * DETENT_PS)), [A_CLOSED]);
}

#[test]
fn the_angle_follows_each_quarter_step_between_stops() {
    let mut dev = ec11(0);
    run(&mut dev, 0.0, DETENT_PS);
    // The last call reached DETENT_PS with the shaft still and saw detent 0.
    assert_eq!(
        dev.run_until(&mut cx(-3.0), Time::from_ps(DETENT_PS + 1)),
        None
    );
    let quarter = DETENT_PS / 2;
    // 6 degrees a quarter step on 15 pulses a turn, counterclockwise negative.
    assert_eq!(
        dev.angle_at(Time::from_ps(DETENT_PS + quarter - 1)),
        Some(0)
    );
    assert_eq!(
        dev.angle_at(Time::from_ps(DETENT_PS + quarter)),
        Some(-6_000)
    );
    assert_eq!(
        dev.angle_at(Time::from_ps(DETENT_PS + 5 * quarter)),
        Some(-30_000)
    );
    assert_eq!(
        dev.angle_at(Time::from_ps(DETENT_PS + 60 * quarter)),
        Some(-36_000)
    );
    run(&mut dev, -3.0, 100 * DETENT_PS);
    assert_eq!(dev.view(), orbe_model::View::Degrees(-36_000));
}

#[test]
fn a_run_split_at_any_limits_is_the_same_run() {
    let script = [
        (0.0, 2 * DETENT_PS),
        (4.0, 3 * DETENT_PS + 7),
        (-2.0, 20 * DETENT_PS),
    ];
    let mut whole = ec11(0);
    let mut stops = Vec::new();
    for &(detents, until) in &script {
        stops.extend(run(&mut whole, detents, until));
    }
    let mut split = ec11(0);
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
}

#[test]
fn counts_that_leave_a_fraction_of_a_quarter_step_are_refused() {
    let params = [
        // 60 quarter steps a turn over 40 detents is a step and a half a detent.
        ("pulses_per_turn", Value::Int(15)),
        ("detents_per_turn", Value::Int(40)),
        ("detent_ps", Value::Int(DETENT_PS as i64)),
    ];
    assert!(QuadratureEncoder::new(&Fields::new(&params)).is_err());
}
