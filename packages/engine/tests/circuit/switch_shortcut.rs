//! A transistor that is fully on or off runs as an exact switch in every `Session::open` and in
//! `simulate_shortcut`. Each test compares a run against full physics under vision rule 2:
//! the same warnings in the same order, of the same code on the same parts, the same
//! observations and logic changes, and each column's mean within 0.1% of its span. Every time
//! and value is exact, but where a test lists a move with its allowance: the time its analog
//! signal takes to change by 0.1% at its slope there. A switch that never enters runs full
//! physics bit for bit. The circuits are in `shortcut/<name>/netlist.json`, or in the hard-case
//! pack, `tests/pack/<name>/netlist.json`.

use orbe_model::Time;

use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::finite::Finite;
use orbe_engine::name::{Name, Quantity, Ref};
use orbe_engine::netlist::{self, Appended, Baud, Frame, Netlist};
use orbe_engine::run_folder::Results;
use orbe_engine::world::Quantity as World;
use orbe_engine::{
    Input, Planned, Rejected, Serial, Session, Setting, Status, SwitchChange, SwitchEvent,
    SwitchGuard, SwitchMode, WorldChange,
};

const END: Time = Time::from_ps(u64::MAX);

/// The share of its span a column's mean over the run may move.
const BAR: f64 = 1e-3;

/// A column whose span over the run is at most this share of the widest span of any column in
/// its unit holds only digits no reading shows: a gate's drive between edges, whose rows hold
/// what a capacitance carries once quiet, nanovolts beside a 5 V drive. Its share of its own
/// span says nothing.
const RESIDUE: f64 = 1e-6;

fn fixture(name: &str) -> Netlist {
    netlist::parse(&fixture_bytes(name)).unwrap()
}

/// A circuit in `shortcut/`, or one that moved to the hard-case pack in `tests/pack/`.
fn fixture_bytes(name: &str) -> Vec<u8> {
    let root = env!("CARGO_MANIFEST_DIR");
    let path = format!("{root}/tests/circuit/shortcut/{name}/netlist.json");
    std::fs::read(&path)
        .or_else(|_| std::fs::read(format!("{root}/tests/pack/{name}/netlist.json")))
        .unwrap_or_else(|error| panic!("{name}: {error}"))
}

/// `netlist` run with the shortcut, and the session's record of its switches.
fn shortcut(netlist: &Netlist) -> (Results, Vec<SwitchEvent>) {
    let results = orbe_engine::simulate_shortcut(netlist).0;
    let mut session = Session::open(netlist.clone()).unwrap();
    assert_eq!(session.advance_to(END), Status::Stopped);
    (results, session.switch_log().to_vec())
}

fn column<'r>(results: &'r Results, reference: &Ref) -> &'r [f64] {
    let trace = results.trace().unwrap();
    let k = trace.columns().iter().position(|c| c == reference);
    trace.column(k.unwrap_or_else(|| panic!("no column {reference}")))
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

fn span(values: &[f64]) -> f64 {
    values.iter().copied().fold(f64::MIN, f64::max)
        - values.iter().copied().fold(f64::MAX, f64::min)
}

/// A column's unit: volt, ampere or watt.
fn unit(reference: &Ref) -> char {
    match reference {
        Ref::Quantity(_, Quantity::V) => 'V',
        Ref::Quantity(_, Quantity::P) => 'W',
        Ref::Quantity(..) => 'A',
        _ => 'V',
    }
}

/// Every diagnostic but the trace's own note of an interpolated row, which says where the
/// solver stepped and nothing about the circuit.
fn warnings(results: &Results) -> Vec<Diagnostic> {
    results
        .diagnostics()
        .iter()
        .filter(|d| d.code() != "trace.row_interpolated")
        .cloned()
        .collect()
}

/// Each column's mean difference over the run as a share of its span in `full`, leaving out
/// the columns [`RESIDUE`] names.
fn means(full: &Results, short: &Results) -> Vec<(Ref, f64)> {
    let trace = full.trace().unwrap();
    assert_eq!(trace.time(), short.trace().unwrap().time(), "row times");
    let widest = |u: char| {
        trace
            .columns()
            .iter()
            .filter(|reference| unit(reference) == u)
            .map(|reference| span(column(full, reference)))
            .fold(0.0, f64::max)
    };
    let widest = ['V', 'A', 'W'].map(|u| (u, widest(u)));
    let mut out = Vec::new();
    for reference in trace.columns() {
        let (a, b) = (column(full, reference), column(short, reference));
        let scale = widest
            .iter()
            .find(|(u, _)| *u == unit(reference))
            .unwrap()
            .1;
        let span = span(a);
        if span <= RESIDUE * scale {
            continue;
        }
        out.push((reference.clone(), (mean(a) - mean(b)).abs() / span));
    }
    out
}

/// The two runs hold the same bits: every row, every column, every diagnostic and every
/// observation.
fn assert_same_bits(name: &str, full: &Results, short: &Results) {
    assert_eq!(
        full.diagnostics(),
        short.diagnostics(),
        "{name}: diagnostics"
    );
    assert_eq!(
        format!("{:?}", full.observations()),
        format!("{:?}", short.observations()),
        "{name}: observations"
    );
    let (a, b) = (full.trace().unwrap(), short.trace().unwrap());
    assert_eq!(a.time(), b.time(), "{name}: row times");
    assert_eq!(a.columns(), b.columns(), "{name}: columns");
    for (k, reference) in a.columns().iter().enumerate() {
        let bits = |column: &[f64]| column.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(a.column(k)), bits(b.column(k)), "{name}: {reference}");
    }
}

fn entered(log: &[SwitchEvent]) -> Vec<&str> {
    log.iter()
        .filter(|event| matches!(event.change, SwitchChange::Entered(_)))
        .map(|event| event.part.as_str())
        .collect()
}

fn locks(log: &[SwitchEvent]) -> Vec<(&str, SwitchGuard)> {
    log.iter()
        .filter_map(|event| match event.change {
            SwitchChange::Locked(guard) => Some((event.part.as_str(), guard)),
            _ => None,
        })
        .collect()
}

/// A time vision rule 2 lets the shortcut move: that of a warning whose first reference is
/// `reference`, or of a change of the logic signal `reference`, by at most `ps`. That is how long
/// the analog signal that sets it takes to change by 0.1% at its slope there. The values a
/// warning on it carries may move 0.1% of themselves.
struct Move {
    reference: String,
    ps: u64,
}

/// `seconds` as whole picoseconds, rounded down.
fn ps(seconds: f64) -> u64 {
    (seconds * 1e12) as u64
}

/// Whether `short` reads as `full` within `ps` for each number at a key ending in `_ps` and
/// within 0.1% of itself for every other number. A message, which writes out the numbers,
/// is left out.
fn within(full: &serde_json::Value, short: &serde_json::Value, key: &str, ps: u64) -> bool {
    use serde_json::Value;
    match (full, short) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(key, value)| {
                    key == "message"
                        || b.get(key)
                            .is_some_and(|other| within(value, other, key, ps))
                })
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| within(a, b, key, ps))
        }
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            match key.ends_with("_ps") {
                true => (a - b).abs() <= ps as f64,
                false => (a - b).abs() <= 1e-3 * a.abs(),
            }
        }
        _ => full == short,
    }
}

/// The shortcut warns and observes as full physics does under vision rule 2: the same warnings
/// in the same order, each of the same code on the same parts, the same observations and the
/// same changes of every logic signal, and each column's mean within [`BAR`] of its span.
/// Each time and value is the same, but where `moves` lets one move by its allowance.
fn assert_rule_2(name: &str, full: &Results, short: &Results, moves: &[Move]) {
    let allowance = |reference: &str| {
        moves
            .iter()
            .find(|moved| moved.reference == reference)
            .map(|moved| moved.ps)
    };
    let (a, b) = (warnings(full), warnings(short));
    let kinds = |d: &[Diagnostic]| d.iter().map(|d| (d.code(), d.refs())).collect::<Vec<_>>();
    assert_eq!(kinds(&a), kinds(&b), "{name}: warnings in order");
    for (a, b) in a.iter().zip(&b) {
        let first = a
            .refs()
            .first()
            .map(ToString::to_string)
            .unwrap_or_default();
        match allowance(&first) {
            None => assert_eq!(a, b, "{name}: {first}"),
            Some(ps) => {
                let json = |d: &Diagnostic| serde_json::to_value(d).unwrap();
                assert!(
                    within(&json(a), &json(b), "", ps),
                    "{name}: {first} moved past {ps} ps or 0.1%:\n{a:?}\n{b:?}"
                );
            }
        }
    }
    let observed = |results: &Results| serde_json::to_value(results.observations()).unwrap();
    let (mut a, b) = (observed(full), observed(short));
    if let (Some(serde_json::Value::Object(logic)), Some(theirs)) =
        (a.get_mut("logic"), b.get("logic"))
    {
        for (signal, summary) in logic.iter_mut() {
            if let Some(ps) = allowance(signal) {
                let other = &theirs[signal.as_str()];
                assert!(
                    within(summary, other, "", ps),
                    "{name}: {signal} moved past {ps} ps"
                );
                *summary = other.clone();
            }
        }
    }
    assert_eq!(a, b, "{name}: observations");
    let (a, b) = (full.trace().unwrap(), short.trace().unwrap());
    if let (Some(a), Some(b)) = (a.logic(), b.logic()) {
        assert_eq!(a.signals(), b.signals(), "{name}: logic signals");
        assert_eq!(a.initial(), b.initial(), "{name}: logic levels at t = 0");
        let changes = |logic: &orbe_engine::logic::Logic| {
            logic
                .changes()
                .iter()
                .map(|change| (change.signal, change.level))
                .collect::<Vec<_>>()
        };
        assert_eq!(changes(a), changes(b), "{name}: logic changes in order");
        for (x, y) in a.changes().iter().zip(b.changes()) {
            let signal = a.signals()[x.signal].to_string();
            let ps = allowance(&signal).unwrap_or(0);
            assert!(
                x.at.as_ps().abs_diff(y.at.as_ps()) <= ps,
                "{name}: {signal} changes at {:?}, not {:?}",
                y.at,
                x.at
            );
        }
    } else {
        assert_eq!(a.logic().is_some(), b.logic().is_some(), "{name}: logic");
    }
    for (reference, share) in means(full, short) {
        assert!(
            share <= BAR,
            "{name}: mean {reference} moved {share:e} of its span"
        );
    }
}

/// `name` with the shortcut warns and observes as full physics does, exactly, and each
/// column's mean stays within [`BAR`] of its span. The record of its switches.
fn matches_full_physics(name: &str) -> Vec<SwitchEvent> {
    matches_within(name, &fixture(name), &[])
}

/// `netlist` with the shortcut reads as full physics does under vision rule 2, with `moves`.
/// The record of its switches.
fn matches_within(name: &str, netlist: &Netlist, moves: &[Move]) -> Vec<SwitchEvent> {
    let full = orbe_engine::simulate(netlist);
    let (short, log) = shortcut(netlist);
    assert_rule_2(name, &full, &short, moves);
    log
}

/// `name`'s switch never enters, so its run is full physics bit for bit. The record of its
/// switches, which holds at most a lock at its entry.
fn never_enters(name: &str) -> Vec<SwitchEvent> {
    let netlist = fixture(name);
    let full = orbe_engine::simulate(&netlist);
    let (short, log) = shortcut(&netlist);
    assert_eq!(entered(&log), [] as [&str; 0], "{name}");
    assert_same_bits(name, &full, &short);
    log
}

/// One transistor switching a resistive load, a buzzer's coil resistance or an LED from a
/// source runs the shortcut from the end of its second edge to the run's end.
#[test]
fn a_single_switch_matches_full_physics() {
    for name in ["bjt-buzzer", "rheostat-load", "bjt-led-pullup", "pwm-1khz"] {
        let log = matches_full_physics(name);
        assert_eq!(entered(&log), ["q1"], "{name}");
        assert_eq!(locks(&log), [], "{name}");
    }
}

/// Each 100 Hz edge lands 1 us before a 100 us row, so the row after each edge falls inside
/// it. That edge runs on full physics, and the switch comes back once it is quiet.
#[test]
fn a_row_inside_an_edge_runs_that_edge_on_full_physics() {
    let log = matches_full_physics("rows-inside-edges");
    assert_eq!(entered(&log), ["q1"]);
    assert_eq!(locks(&log), []);
}

/// An inductor or a relay's coil anywhere on the switch's circuit keeps it out: across the
/// load's resistor, behind it, on the supply, sharing a supply that has its own resistance, and
/// behind a relay's contact that connects it later. `pwm-1khz` is the same circuit without the
/// coil, and enters.
#[test]
fn a_coil_on_the_circuit_keeps_the_switch_out() {
    for name in [
        "coil-parallel-resistor",
        "coil-behind-resistor",
        "coil-on-supply",
        "relay-coil-shared-supply",
        "relay-adds-coil",
        "a1-rl-par-crit-rated",
        "k-damped-inductor-r220",
        "a5-relay-adds-L-630",
        "k-buzzer-magR-12w5",
        "inductive-single-off",
        "damped-inductor-off",
        "damped-inductor-rated",
        "pwm-miller-60v-inductive",
        "motor-pwm-490",
        "motor-pwm-490-damped",
        "motor-rheostat",
    ] {
        assert_eq!(never_enters(name), [], "{name}");
    }
}

/// A relay contact that connects a coil across the load later keeps the switch out, so the
/// contact moves when full physics moves it.
#[test]
fn a_contact_that_connects_a_coil_later_keeps_the_switch_out() {
    assert_eq!(never_enters("a5-relay-adds-L-100"), []);
}

/// A relay's coil on a loop of its own, which an ideal rail separates from the switch's, leaves
/// the switch free, and its contact closing inside the run is an edge like any other. The
/// contact closes where the coil's current crosses its 53.6 mA pull-in, rising at most 12 V
/// over its 0.505 H, so rule 2 lets that time move 0.1% of 53.6 mA at that slope: 2.2 us.
#[test]
fn a_relay_coil_on_another_loop_leaves_the_switch_free() {
    let name = "relay-coil-other-loop";
    let contact = Move {
        reference: "#k1.logic.contact".to_string(),
        ps: ps(1e-3 * 0.0536 * 0.505 / 12.0),
    };
    let log = matches_within(name, &fixture(name), &[contact]);
    assert_eq!(entered(&log), ["q1"]);
    assert_eq!(locks(&log), []);
}

/// A transistor with another transistor on its circuit never enters: a half bridge, with or
/// without dead time, with ratings on its supply and its diodes.
#[test]
fn a_half_bridge_never_enters() {
    for name in [
        "k-hb-asym-first-period",
        "hb-asymmetric-dead-time",
        "hb-zero-dead-time",
        "g-hb-vbus-peak-2a8",
        "g-hb-dls-15ma",
        "hb-nmos-high-side",
    ] {
        assert_eq!(never_enters(name), [], "{name}");
    }
}

#[test]
fn a_20khz_half_bridge_never_enters() {
    for name in [
        "hb-20k-resistive",
        "hb-20k-fast",
        "hb-20k-low-bus-shoot-through",
        "hb-20k-shoot-through",
        "hb-20k-slow-gate",
        "hb-20k-tight-dead-time",
    ] {
        assert_eq!(never_enters(name), [], "{name}");
    }
}

/// Nor does a series pair, a three-phase inverter, a cascode or a shared gate, nor a
/// transistor with no stiff driver of its own: an op-amp, a level shifter or a capacitor on the
/// gate.
#[test]
fn only_a_single_switch_enters() {
    for name in [
        "h-three-phase-resistive",
        "series-pair",
        "series-pair-bleed-100k",
        "series-pair-bleed-10m",
        "series-pair-open-relay",
        "series-pair-open-switch",
        "series-pair-switch-opens",
        "cascode",
        "chatter-cascade",
        "lm358-gate",
        "bss138-shifter",
        "gate-capacitor",
    ] {
        assert_eq!(never_enters(name), [], "{name}");
    }
}

/// The first turn-on and turn-off run on full physics. A gate pulse shorter than its edge
/// never turns the switch fully on, so no edge to on is measured and it never enters: one of
/// 50 ns, and 100 kHz at 0.5% duty. Nor does a switch that never reaches clearly on, or one
/// whose drive steps only once.
#[test]
fn the_first_edges_run_on_full_physics() {
    for name in [
        "glitch-50ns",
        "pwm-100khz-half-percent",
        "k-glitch-50ns-rated",
        "k-pwm-100k-0.5pct-rated",
        "bjt-high-injection",
        "bjt-linear-rb47k",
        "single-slow-flip",
        "switch-backfeed",
        "switch-supply-sag",
    ] {
        assert_eq!(never_enters(name), [], "{name}");
    }
}

/// The most column `reference` reaches between rows over the run.
fn most(results: &Results, reference: &str) -> f64 {
    let trace = results.trace().unwrap();
    let k = trace
        .columns()
        .iter()
        .position(|c| c.to_string() == reference);
    let k = k.unwrap_or_else(|| panic!("no column {reference}"));
    trace.max_column(k).iter().copied().fold(f64::MIN, f64::max)
}

/// How far rule 2 lets a crossing of `r_l`'s `limit` W rating with a 5 ms filter move in
/// `full`. The filter moves at most the load's most power over its time constant, so it takes
/// at least that long to move 0.1% of its limit.
fn load_rating_move(full: &Results, limit: f64) -> Move {
    Move {
        reference: "#r_l.p".to_string(),
        ps: ps(1e-3 * limit * 5e-3 / most(full, "#r_l.p")),
    }
}

/// `netlist` with the shortcut reads as full physics under rule 2, with a crossing of `r_l`'s
/// `limit` W rating moved at most as [`load_rating_move`] lets it. The record of its switches.
fn matches_with_load_rating(name: &str, netlist: &Netlist, limit: f64) -> Vec<SwitchEvent> {
    let full = orbe_engine::simulate(netlist);
    let (short, log) = shortcut(netlist);
    assert_rule_2(name, &full, &short, &[load_rating_move(&full, limit)]);
    log
}

/// A rating checked on a sustained average takes in each edge the shortcut leaves out: each
/// flip adds the heat its measured edge put on the filter beyond the samples. Here the supply
/// steps to 20 V at 30.037 ms, which locks the switch, and the load's 5 ms average crosses
/// 7 W at 35.6 ms on full physics. The heat the filter took wrong while the switch ran moves
/// that crossing, within what rule 2 allows.
#[test]
fn a_sustained_rating_takes_in_each_edge() {
    let name = "sustained-after-lock";
    let log = matches_with_load_rating(name, &fixture(name), 7.0);
    assert_eq!(entered(&log), ["q1"]);
    assert_eq!(locks(&log), [("q1", SwitchGuard::Edge)]);
    let full = orbe_engine::simulate(&fixture(name));
    let codes: Vec<&str> = warnings(&full).iter().map(Diagnostic::code).collect();
    assert_eq!(codes, ["rating.power"]);
}

/// A switch whose edges a sustained rating could not take in within rule 2, or whose edges are
/// long against the spans between them, locks where it would enter, so its run is full physics
/// bit for bit: a 1 ms filter on a 10 Hz switch, an edge that heats a rating in one step, slow
/// gates, a Miller plateau at 60 V, and a current over its rating. One whose on-state heat
/// alone nears its rating never measures its edges whole.
#[test]
fn a_rating_its_edges_could_move_keeps_the_switch_out() {
    for (name, guard) in [
        ("short-tau-power", Some(SwitchGuard::Rating)),
        ("heat-one-step", Some(SwitchGuard::Edge)),
        ("slow-gate-delay", Some(SwitchGuard::Edge)),
        ("slow-gate-490", Some(SwitchGuard::Edge)),
        ("pwm-miller-60v", Some(SwitchGuard::Edge)),
        ("switch-overcurrent", Some(SwitchGuard::Rating)),
        ("on-heat", None),
    ] {
        let log = never_enters(name);
        let want: Vec<(&str, SwitchGuard)> = guard.map(|guard| ("q1", guard)).into_iter().collect();
        assert_eq!(locks(&log), want, "{name}");
    }
}

/// How `sustained-after-lock`'s gate is driven: its source's wave and the gate resistor.
struct Drive {
    wave: serde_json::Value,
    gate_ohms: f64,
}

/// `sustained-after-lock` with the load's 5 ms rating at `limit` W, the gate driven by `drive`
/// in place of its 1 kHz pulse through 245 ohm, and the supply's step to 20 V kept or left out.
fn sustained_with(limit: f64, drive: Option<&Drive>, step: bool) -> Netlist {
    let mut json: serde_json::Value =
        serde_json::from_slice(&fixture_bytes("sustained-after-lock")).unwrap();
    for part in json["parts"].as_array_mut().unwrap() {
        match part["name"].as_str().unwrap() {
            "r_l" => part["ratings"]["power"]["value"] = limit.into(),
            "vpwm" => {
                if let Some(drive) = drive {
                    part["voltage"] = drive.wave.clone();
                }
            }
            "r_gate" => {
                if let Some(drive) = drive {
                    part["resistance"]["value"] = drive.gate_ohms.into();
                }
            }
            "v12" if !step => part["voltage"]["events"] = serde_json::json!([]),
            _ => {}
        }
    }
    netlist::parse(&serde_json::to_vec(&json).unwrap()).unwrap()
}

/// A 5 V pulse of `period_ps` at half duty from 100 us.
fn pulse(period_ps: u64) -> serde_json::Value {
    serde_json::json!({
        "kind": "pulse",
        "initial": { "value": 0.0, "unit": "V" },
        "pulsed": { "value": 5.0, "unit": "V" },
        "delay_ps": 100_000_000u64,
        "width_ps": period_ps / 2,
        "period_ps": period_ps,
    })
}

/// A 5 V 1 kHz pulse from 100 us at half duty, then at `duty` from `at_ps`, to 60 ms.
fn duty_step(at_ps: u64, duty: f64) -> serde_json::Value {
    let level = |volts: f64| serde_json::json!({ "value": volts, "unit": "V" });
    let mut events = Vec::new();
    for start in (100_000_000u64..60_000_000_000).step_by(1_000_000_000) {
        let width = match start < at_ps {
            true => 500_000_000,
            false => (duty * 1e9) as u64,
        };
        events.push(serde_json::json!({ "t_ps": start, "level": level(5.0) }));
        events.push(serde_json::json!({ "t_ps": start + width, "level": level(0.0) }));
    }
    serde_json::json!({ "kind": "steps", "initial": level(0.0), "events": events })
}

/// Limits for `r_l`'s 5 ms rating in `sustained-after-lock`, in W. Its filter rides between
/// about 3.0 and 3.14 W on 12 V and peaks at 8.72 W after the step to 20 V.
const LIMITS: [f64; 10] = [2.9, 3.1, 3.13, 3.135, 3.15, 3.2, 7.0, 8.7, 8.72, 8.75];

/// Near a sustained rating's limit the switch locks before its filter comes within 0.1% of the
/// limit, so a crossing lands on full physics, moved no more than rule 2 allows. The load's
/// 5 ms rating is swept across where its filter settles on 12 V and where it peaks after the
/// step to 20 V, with the step and without it.
#[test]
fn a_sustained_rating_near_its_limit_moves_within_rule_2() {
    for step in [false, true] {
        for limit in LIMITS {
            let name = format!("sustained-after-lock at {limit} W, step {step}");
            let netlist = sustained_with(limit, None, step);
            matches_with_load_rating(&name, &netlist, limit);
        }
    }
}

/// Each flip adds the heat its measured edge put on a filter at another edge rate, through a
/// change of duty after entry, and through a step of the supply: 1 kHz, 5 kHz through a gate
/// resistor a tenth as large, where the edges come five times as often, and 1 kHz at half duty
/// stepping to a fifth and to nine tenths at 20 ms. The switch enters in each, and the duty's
/// change locks it.
#[test]
fn heat_is_taken_in_at_any_edge_rate_and_duty() {
    let drive = |wave, gate_ohms| Drive { wave, gate_ohms };
    let drives = [
        ("1 kHz", drive(pulse(1_000_000_000), 245.0)),
        ("5 kHz", drive(pulse(200_000_000), 24.5)),
        ("duty 0.2", drive(duty_step(20_000_000_000, 0.2), 245.0)),
        ("duty 0.9", drive(duty_step(20_000_000_000, 0.9), 245.0)),
    ];
    for (label, drive) in &drives {
        for step in [false, true] {
            let name = format!("sustained-after-lock at {label}, step {step}");
            let netlist = sustained_with(7.0, Some(drive), step);
            let log = matches_with_load_rating(&name, &netlist, 7.0);
            assert_eq!(entered(&log), ["q1"], "{name}");
        }
    }
}

/// A peak an edge puts over a rating keeps the switch out, on any part of its circuit and on
/// a source that feeds it: the gate resistor's power at each edge, and the supply's current
/// into a capacitor across the load. Both edges ran on full physics and warned there.
#[test]
fn a_peak_an_edge_reaches_keeps_the_switch_out() {
    for name in ["edge-peak-rated", "supply-peak-rated"] {
        let log = never_enters(name);
        assert_eq!(locks(&log), [("q1", SwitchGuard::Rating)], "{name}");
    }
}

/// `branches` IRLZ44Ns from `sustained-after-lock`, each switching its own 24 ohm load on one
/// ideal 12 V supply that steps to 60 V at 18.037 ms, each driven through 700 ohm by its own
/// 0/10 V source at 3 ms and half duty. The supply's current is rated 0.55 A per branch on a
/// mean with a `tau` s time constant. Each branch's edges start `stagger_ps` after the one
/// before. Rows every 500 us, to 22 ms.
fn shared_supply(branches: usize, tau: f64, stagger_ps: u64) -> Netlist {
    let fixture: serde_json::Value =
        serde_json::from_slice(&fixture_bytes("sustained-after-lock")).unwrap();
    let mut q1 = fixture["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["name"] == "q1")
        .unwrap()
        .clone();
    q1["ratings"] = serde_json::json!({ "current": null, "power": null });
    let level = |volts: f64| serde_json::json!({ "value": volts, "unit": "V" });
    let ohm = |ohms: f64| serde_json::json!({ "value": ohms, "unit": "ohm" });
    let mut nets = vec!["gnd".to_string(), "v12".to_string()];
    let mut parts = vec![serde_json::json!({
        "name": "v12", "kind": "voltage_source", "pins": { "p": "v12", "n": "gnd" },
        "voltage": {
            "kind": "steps", "initial": level(12.0),
            "events": [{ "t_ps": 18_037_000_000u64, "level": level(60.0) }],
        },
        "ratings": { "current": {
            "value": 0.55 * branches as f64, "unit": "A",
            "basis": { "sustained": { "average": "mean", "tau": { "value": tau, "unit": "s" } } },
        } },
    })];
    for b in 0..branches {
        let start = 100_000_000 + b as u64 * stagger_ps;
        let mut events = Vec::new();
        for on in (start..22_000_000_000).step_by(3_000_000_000) {
            events.push(serde_json::json!({ "t_ps": on, "level": level(10.0) }));
            events.push(serde_json::json!({ "t_ps": on + 1_500_000_000, "level": level(0.0) }));
        }
        let [pwm, g, d] = ["pwm", "g", "d"].map(|net| format!("{net}{b}"));
        nets.extend([pwm.clone(), g.clone(), d.clone()]);
        let mut q = q1.clone();
        q["name"] = format!("q{b}").into();
        q["pins"] = serde_json::json!({ "drain": d, "gate": g, "source": "gnd" });
        parts.extend([
            serde_json::json!({
                "name": format!("vpwm{b}"), "kind": "voltage_source",
                "pins": { "p": pwm, "n": "gnd" },
                "voltage": { "kind": "steps", "initial": level(0.0), "events": events },
            }),
            serde_json::json!({
                "name": format!("r_gate{b}"), "kind": "resistor", "pins": { "a": pwm, "b": g },
                "resistance": ohm(700.0), "ratings": { "power": null },
            }),
            serde_json::json!({
                "name": format!("r_l{b}"), "kind": "resistor", "pins": { "a": "v12", "b": d },
                "resistance": ohm(24.0), "ratings": { "power": null },
            }),
            q,
        ]);
    }
    let json = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": {
            "stop_ps": 22_000_000_000u64, "max_step_ps": 10_000_000u64, "grid_ps": 500_000_000u64,
        } },
        "ground": "gnd",
        "nets": nets,
        "parts": parts,
    });
    netlist::parse(&serde_json::to_vec(&json).unwrap()).unwrap()
}

/// `branches` switches on circuits of their own that one ideal supply feeds, each driven on
/// its own, never enter: each one's edges heat the supply's ratings, and switches that flip at
/// the same instant each measure the others' edges too. The supply's sustained current rating
/// crosses after its step to 60 V where full physics crosses it, and the run is full physics
/// bit for bit, with a 1 ms and a 5 ms filter and edges at the same instants or 150 us apart.
fn one_supply_feeds(branches: usize) {
    for tau in [1e-3, 5e-3] {
        for stagger_ps in [0, 150_000_000] {
            let name = format!("{branches} switches, tau {tau} s, stagger {stagger_ps} ps");
            let netlist = shared_supply(branches, tau, stagger_ps);
            let full = orbe_engine::simulate(&netlist);
            let codes: Vec<&str> = warnings(&full).iter().map(Diagnostic::code).collect();
            assert_eq!(codes, ["rating.current"], "{name}");
            // The filter moves at most the supply's most current over its time constant, so it
            // takes at least that long to move 0.1% of its limit.
            let trace = full.trace().unwrap();
            let k = trace
                .columns()
                .iter()
                .position(|c| c.to_string() == "#v12.i");
            let k = k.unwrap();
            let most = (trace.max_column(k).iter())
                .chain(trace.min_column(k))
                .fold(0.0, |most: f64, v| most.max(v.abs()));
            let crossing = Move {
                reference: "#v12.i".to_string(),
                ps: ps(1e-3 * 0.55 * branches as f64 * tau / most),
            };
            let short = orbe_engine::simulate_shortcut(&netlist).0;
            assert_rule_2(&name, &full, &short, &[crossing]);
            assert_same_bits(&name, &full, &short);
            let session = Session::open(netlist).unwrap();
            assert!(session.switch_modes().is_empty(), "{name}: no switch");
        }
    }
}

#[test]
fn four_switches_one_supply_feeds_never_enter() {
    one_supply_feeds(4);
}

#[test]
fn eight_switches_one_supply_feeds_never_enter() {
    one_supply_feeds(8);
}

#[test]
fn twelve_switches_one_supply_feeds_never_enter() {
    one_supply_feeds(12);
}

#[test]
fn sixteen_switches_one_supply_feeds_never_enter() {
    one_supply_feeds(16);
}

/// Each guard that trips after the switch entered hands the run back to full physics, which
/// then warns as full physics does: a drive that drops under the overdrive, current driven back
/// through the switch, an LED whose slow tail still moves the switch after its entry, an off
/// span too short for the edge, and a supply that has moved since the edges were measured.
#[test]
fn each_guard_locks_back_to_full_physics() {
    for (name, guard) in [
        ("drive-drops", SwitchGuard::Drive),
        ("backfeed-after-entry", SwitchGuard::BackFeed),
        ("bjt-led-series", SwitchGuard::Edge),
        ("pwm-100hz-98pct", SwitchGuard::Edge),
        ("supply-steps", SwitchGuard::Edge),
    ] {
        let log = matches_full_physics(name);
        assert_eq!(entered(&log), ["q1"], "{name}");
        assert_eq!(locks(&log), [("q1", guard)], "{name}");
    }
}

/// A watch on a switch's net runs it on full physics until the watch ends, and then it enters
/// again on the edges it measured.
#[test]
fn a_watch_runs_the_switch_on_full_physics() {
    let netlist = fixture("rheostat-load");
    let mut session = Session::open(netlist).unwrap();
    let q1 = Name::new("q1").unwrap();
    let mode = |session: &Session| {
        session
            .switch_modes()
            .into_iter()
            .find(|(part, _)| *part == q1)
            .unwrap()
            .1
    };
    assert_eq!(
        session.advance_to(Time::from_ps(5_000_000_000)),
        Status::Running
    );
    assert_ne!(mode(&session), SwitchMode::Full);
    assert_eq!(
        session.watch_switch_nets(&[Name::new("d").unwrap()]),
        Status::Running
    );
    assert_eq!(mode(&session), SwitchMode::Full);
    assert_eq!(
        session.advance_to(Time::from_ps(9_000_000_000)),
        Status::Running
    );
    assert_eq!(mode(&session), SwitchMode::Full);
    assert_eq!(session.watch_switch_nets(&[]), Status::Running);
    assert_eq!(
        session.advance_to(Time::from_ps(12_000_000_000)),
        Status::Running
    );
    assert_ne!(mode(&session), SwitchMode::Full);
    let changes: Vec<&SwitchChange> = session.switch_log().iter().map(|e| &e.change).collect();
    assert_eq!(changes.len(), 3, "{changes:?}");
    assert!(matches!(changes[0], SwitchChange::Entered(_)));
    assert_eq!(*changes[1], SwitchChange::Watched);
    assert!(matches!(changes[2], SwitchChange::Entered(_)));
}

/// `atmega-analog-serial` cut to 20 ms, with `pwm-1khz` beside it and a 10 kohm resistor from
/// its drain to `load`.
fn chip_with_switch(load: &str) -> Netlist {
    let path = format!(
        "{}/tests/circuits/atmega-analog-serial/netlist.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let transient = &mut json["analysis"]["transient"];
    transient["stop_ps"] = 20_000_000_000u64.into();
    transient["max_step_ps"] = 10_000_000u64.into();
    transient["grid_ps"] = 10_000_000u64.into();
    let switch: serde_json::Value = serde_json::from_slice(&fixture_bytes("pwm-1khz")).unwrap();
    let parts = json["parts"].as_array_mut().unwrap();
    let nets: Vec<String> = switch["nets"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|&net| net != "gnd")
        .map(|net| format!("sw_{}", net.as_str().unwrap()))
        .collect();
    for part in switch["parts"].as_array().unwrap() {
        let mut part = part.clone();
        for pin in part["pins"].as_object_mut().unwrap().values_mut() {
            let net = pin.as_str().unwrap();
            if net != "gnd" {
                *pin = format!("sw_{net}").into();
            }
        }
        part["name"] = format!("sw_{}", part["name"].as_str().unwrap()).into();
        parts.push(part);
    }
    parts.push(serde_json::json!({
        "name": "sw_rp", "kind": "resistor", "pins": { "a": "sw_d", "b": load },
        "resistance": { "value": 10000.0, "unit": "ohm" }, "ratings": { "power": null }
    }));
    let all = json["nets"].as_array_mut().unwrap();
    all.extend(nets.into_iter().map(Into::into));
    if !all.iter().any(|n| n == load) {
        all.push(load.into());
    }
    netlist::parse(&serde_json::to_vec(&json).unwrap()).unwrap()
}

/// A switch a resistor ties to a pin a chip samples as an analog input stays on full physics.
/// One tied to a pin the chip reads as a level locks at its entry, since its edges move that
/// level. One on a net of its own enters.
#[test]
fn a_switch_tied_to_a_chip_pin_runs_full_physics() {
    let run = |load: &str| {
        let netlist = chip_with_switch(load);
        let full = orbe_engine::simulate(&netlist);
        let (short, log) = shortcut(&netlist);
        assert_rule_2(load, &full, &short, &[]);
        log
    };
    assert_eq!(run("pc0"), []);
    assert_eq!(locks(&run("pd2")), [("sw_q1", SwitchGuard::Rating)]);
    assert_eq!(entered(&run("sw_free")), ["sw_q1"]);
}

/// The buzzer Block's circuit cut to 400 ms: a Nano's D8 drives a 2N2222's base through
/// 1 kohm, and the transistor switches the buzzer's 42 ohm coil resistance with a tone. The
/// level the chip reads at D8 sits on the net its own driver holds, so the switch enters with
/// that level unwatched, and every change of it lands where full physics puts it. A session
/// advanced in seeded calls, as `step --until` and `expect` advance one, reads the same chip
/// signal levels at each call and the same changes as one on full physics.
#[test]
fn a_pin_that_drives_the_switch_reads_as_full_physics() {
    let name = "nano-buzzer";
    let log = matches_full_physics(name);
    assert_eq!(entered(&log), ["q1"]);
    assert_eq!(locks(&log), []);
    let netlist = fixture(name);
    let mut full = Session::open_full(netlist.clone()).unwrap();
    let mut short = Session::open(netlist).unwrap();
    let d8 = full
        .signals()
        .iter()
        .position(|signal| signal.to_string() == "#nano__mcu.logic.PB0")
        .unwrap();
    let mut rng = Rng(0x5eed_7001);
    let (mut a, mut b) = (full.edge_cursor(), short.edge_cursor());
    let (mut changes, mut shortcut_changes) = (Vec::new(), Vec::new());
    loop {
        let to = Time::from_ps(full.now().as_ps() + 1 + rng.below(4_000_000_000));
        let status = full.advance_to(to);
        assert_eq!(short.advance_to(to), status, "status at {to:?}");
        assert_eq!(full.now(), short.now());
        assert_eq!(full.levels(), short.levels(), "levels at {to:?}");
        let (read, next) = full.edges_since(a).unwrap();
        changes.extend_from_slice(read);
        a = next;
        let (read, next) = short.edges_since(b).unwrap();
        shortcut_changes.extend_from_slice(read);
        b = next;
        if status != Status::Running {
            break;
        }
    }
    assert_eq!(changes, shortcut_changes, "{name}: changes");
    let tone = changes.iter().filter(|change| change.signal == d8).count();
    assert!(tone >= 100, "{name}: D8 changes {tone} times");
}

/// Advances `session` as `orbe step --until` does to the first change of chip signal `signal`
/// at or after `from`: landing by landing until the change is in, then to 1 ps after it. The
/// change's time, or `None` when the run ends first.
fn until_change(session: &mut Session, signal: usize, from: Time) -> Option<Time> {
    let cursor = session.edge_cursor();
    loop {
        let found = session.edges_since(cursor).and_then(|(changes, _)| {
            changes
                .iter()
                .find(|change| change.signal == signal && change.at >= from)
                .map(|change| change.at)
        });
        if let Some(at) = found {
            session.advance_to(Time::from_ps(at.as_ps() + 1));
            return Some(at);
        }
        session.advance_to(session.next_at()?);
    }
}

/// Every column of `short`'s probe within [`BAR`] of `full`'s at the same time, as a share of
/// how far the column ranged over the batch run `batch`, between rows included: a reading
/// inside an edge reaches the peaks the rows step over. The columns [`RESIDUE`] names are left
/// out.
fn probes_agree(label: &str, batch: &Results, full: &Session, short: &Session) {
    let trace = batch.trace().unwrap();
    let ranged = |k: usize| {
        let high = trace.max_column(k).iter().fold(f64::MIN, |a, &b| a.max(b));
        let low = trace.min_column(k).iter().fold(f64::MAX, |a, &b| a.min(b));
        high - low
    };
    let widest = |u: char| {
        (0..trace.columns().len())
            .filter(|&k| unit(&trace.columns()[k]) == u)
            .map(ranged)
            .fold(0.0, f64::max)
    };
    let (a, b) = (full.probe().unwrap(), short.probe().unwrap());
    assert_eq!(a.at(), b.at(), "{label}");
    for (reference, (x, y)) in a.refs().iter().zip(a.values().iter().zip(b.values())) {
        let k = trace.columns().iter().position(|c| c == reference).unwrap();
        let span = ranged(k);
        if span <= RESIDUE * widest(unit(reference)) {
            continue;
        }
        let share = (x.get() - y.get()).abs() / span;
        assert!(
            share <= BAR,
            "{label}: {reference} reads {} against {} on full physics, {share:e} of its range",
            y.get(),
            x.get()
        );
    }
}

/// `orbe step --until` on the pin that drives the switch stands 1 ps after the pin's edge,
/// where full physics has not yet moved the transistor. A `get` or `expect` there, or at a
/// later stop inside the edge, reads what full physics reads: the edge a stop lands inside
/// runs on full physics for that reading. On `nano-buzzer`, D8 drives the 2N2222's base and
/// its collector swings between about 5 V and 0.07 V.
#[test]
fn a_stop_inside_an_edge_reads_full_physics() {
    let name = "nano-buzzer";
    let netlist = fixture(name);
    let batch = orbe_engine::simulate(&netlist);
    let mut full = Session::open_full(netlist.clone()).unwrap();
    let mut short = Session::open(netlist).unwrap();
    let d8 = full
        .signals()
        .iter()
        .position(|signal| signal.to_string() == "#nano__mcu.logic.PB0")
        .unwrap();
    // The switch enters at 67.36 ms. An edge every 10 ms or so from 70 ms, each followed by
    // stops inside it.
    let collector: Ref = "#net.bz1__minus".parse().unwrap();
    let read = |session: &Session| session.probe().unwrap().get(&collector).unwrap().get();
    let mut from = Time::from_ps(70_000_000_000);
    let mut edges = 0;
    while let Some(at) = until_change(&mut full, d8, from) {
        assert_eq!(
            until_change(&mut short, d8, from),
            Some(at),
            "{name}: edge at {at:?}"
        );
        edges += 1;
        // `get` on the collector, and an `expect` that it sits within 5 mV of where full
        // physics has it: still where it stood before the edge.
        let (want, got) = (read(&full), read(&short));
        assert!(
            (want - got).abs() <= 5e-3,
            "{name}: collector 1 ps after {at:?} reads {got} V, full physics {want} V"
        );
        probes_agree(&format!("{name}: 1 ps after {at:?}"), &batch, &full, &short);
        for ps in [1_000, 30_000, 100_000, 300_000, 1_000_000, 3_000_000] {
            let to = Time::from_ps(at.as_ps() + ps);
            assert_eq!(full.advance_to(to), short.advance_to(to));
            probes_agree(
                &format!("{name}: {ps} ps after {at:?}"),
                &batch,
                &full,
                &short,
            );
        }
        from = Time::from_ps(at.as_ps() + 9_700_000_000);
    }
    assert!(edges >= 20, "{name}: {edges} edges");
    assert!(
        short
            .switch_log()
            .iter()
            .any(|event| matches!(event.change, SwitchChange::Entered(_))),
        "{name}: the switch entered"
    );
}

/// A seeded xorshift, so a failing run of calls replays.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// A session on `rheostat-load` advanced in seeded calls, with the rheostat moved at a seeded
/// time, reads what a batch run with that move appended holds: each row it stands on bit for
/// bit, its warnings, its last row and its record of the switch.
fn split_reads_the_batch(seed: u64) {
    let netlist = fixture("rheostat-load");
    let stop = 12_000_000_000u64;
    const ROW: u64 = 10_000_000;
    let mut rng = Rng(seed);
    let move_at = 2_000_000_000 + rng.below(8_000_000_000);
    let mut session = Session::open(netlist.clone()).unwrap();
    let rv1 = Name::new("rv1").unwrap();
    let mut landed = None;
    let mut stood = Vec::new();
    loop {
        let now = session.now().as_ps();
        let mut to = match rng.below(6) {
            0 => now + 1,
            1 => now + 1 + rng.below(20_000_000),
            // The next row, or one a few rows on.
            2 | 3 => (now / ROW + 1 + rng.below(4)) * ROW,
            _ => now + 1 + rng.below(stop / 10),
        };
        if landed.is_none() {
            to = to.min(move_at);
        }
        let status = session.advance_to(Time::from_ps(to));
        let probe = session.probe().unwrap();
        stood.push((
            probe.at(),
            probe.refs().to_vec(),
            probe
                .values()
                .iter()
                .map(|v| v.get().to_bits())
                .collect::<Vec<_>>(),
            probe.interpolated(),
        ));
        if status != Status::Running {
            break;
        }
        if landed.is_none() && session.now().as_ps() == move_at {
            let applied = session
                .apply(&Input {
                    part: rv1.clone(),
                    at: session.now(),
                    setting: Setting::Level {
                        field: "position".to_string(),
                        value: Finite::new(0.9).unwrap(),
                    },
                })
                .unwrap();
            landed = Some(applied.at);
        }
    }
    let landed = landed.expect("the move landed");
    let mut batch = netlist;
    let part = batch.part_id(&rv1).unwrap();
    batch.append(
        part,
        landed,
        Appended::Level {
            field: "position".to_string(),
            value: Finite::new(0.9).unwrap(),
        },
    );
    let (results, log) = shortcut(&batch);
    assert_eq!(session.switch_log(), log, "seed {seed:#x}: switch record");
    assert!(!entered(&log).is_empty());
    let trace = results.trace().unwrap();
    let mut on_rows = 0;
    for (at, refs, bits, interpolated) in stood {
        let Ok(row) = trace.time().binary_search(&at) else {
            continue;
        };
        if interpolated {
            continue;
        }
        on_rows += 1;
        for (reference, bits) in refs.iter().zip(bits) {
            let k = trace.columns().iter().position(|c| c == reference).unwrap();
            assert_eq!(
                trace.column(k)[row].to_bits(),
                bits,
                "seed {seed:#x}: {reference} at {at:?}"
            );
        }
    }
    assert!(on_rows >= 3, "seed {seed:#x}: {on_rows} rows");
    assert_eq!(
        session.diagnostics(),
        warnings(&results),
        "seed {seed:#x}: warnings"
    );
}

/// A session on `name` advanced in seeded calls reads what one batch run holds: each row it
/// stands on bit for bit, its warnings and its record of the switches.
fn chunked_reads_the_batch(name: &str, seed: u64) {
    let netlist = fixture(name);
    let netlist::Analysis::Transient(transient) = netlist.analysis() else {
        panic!("{name} is a transient");
    };
    let stop = transient.stop.as_ps();
    let (results, log) = shortcut(&netlist);
    let trace = results.trace().unwrap();
    let grid = trace.time()[1].as_ps();
    let mut rng = Rng(seed);
    let mut session = Session::open(netlist).unwrap();
    let mut on_rows = 0;
    loop {
        let now = session.now().as_ps();
        let to = match rng.below(5) {
            0 => now + 1,
            1 => now + 1 + rng.below(grid),
            2 | 3 => (now / grid + 1 + rng.below(4)) * grid,
            _ => now + 1 + rng.below(stop / 8),
        };
        let status = session.advance_to(Time::from_ps(to));
        let probe = session.probe().unwrap();
        if let (Ok(row), false) = (
            trace.time().binary_search(&probe.at()),
            probe.interpolated(),
        ) {
            on_rows += 1;
            for (reference, value) in probe.refs().iter().zip(probe.values()) {
                let k = trace.columns().iter().position(|c| c == reference).unwrap();
                assert_eq!(
                    trace.column(k)[row].to_bits(),
                    value.get().to_bits(),
                    "{name} seed {seed:#x}: {reference} at {:?}",
                    probe.at()
                );
            }
        }
        if status != Status::Running {
            break;
        }
    }
    assert!(on_rows >= 3, "{name} seed {seed:#x}: {on_rows} rows");
    assert_eq!(
        session.switch_log(),
        log,
        "{name} seed {seed:#x}: switch record"
    );
    assert_eq!(
        session.diagnostics(),
        warnings(&results),
        "{name} seed {seed:#x}"
    );
}

/// Chunked calls read the batch through an entry, through edges a row lands inside, and
/// through each lock after an entry.
#[test]
fn chunked_calls_read_the_batch() {
    for (k, name) in [
        "pwm-1khz",
        "rows-inside-edges",
        "drive-drops",
        "backfeed-after-entry",
        "bjt-led-series",
        "supply-steps",
        "sustained-after-lock",
        "nano-buzzer",
    ]
    .into_iter()
    .enumerate()
    {
        chunked_reads_the_batch(name, 0x5eed_6000 + k as u64);
    }
}

#[test]
fn a_split_run_with_a_move_reads_the_batch() {
    for seed in [0x5eed_5001, 0x5eed_5002, 0x5eed_5003] {
        split_reads_the_batch(seed);
    }
}

/// The parts a call inside an edge sets, beside `json`'s circuit on `ground`: a 5 V source on
/// `vx`, a 10 kohm potentiometer `rv_x` from it to ground with its wiper on `wx` over 10 kohm,
/// a light-dependent resistor `ldr_x` under 10 kohm from `vx`, and, with `serial`, a `serial`
/// source `v_s` over 10 kohm. The world's light starts at 300 lx.
fn with_parts_to_set(mut json: serde_json::Value, ground: &str, serial: bool) -> Netlist {
    use serde_json::json;
    let ohm = |value: f64| json!({ "value": value, "unit": "ohm" });
    let resistor = |name: &str, a: &str, b: &str| {
        json!({ "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
                "resistance": ohm(10_000.0), "ratings": { "power": null } })
    };
    let nets = json["nets"].as_array_mut().unwrap();
    nets.extend(["vx", "wx", "lm"].map(serde_json::Value::from));
    let mut parts = vec![
        json!({ "name": "v_x", "kind": "voltage_source", "pins": { "p": "vx", "n": ground },
                "voltage": { "value": 5.0, "unit": "V" } }),
        json!({ "name": "rv_x", "kind": "potentiometer",
                "pins": { "a": "vx", "wiper": "wx", "b": ground },
                "resistance": ohm(10_000.0), "position": { "value": 0.5, "unit": "1" } }),
        resistor("r_x", "wx", ground),
        resistor("r_l", "vx", "lm"),
        json!({ "name": "ldr_x", "kind": "resistor", "pins": { "a": "lm", "b": ground },
                "resistance": { "kind": "world", "quantity": "light", "curve": {
                    "kind": "power",
                    "x": { "value": 10.0, "unit": "lx" },
                    "y": { "value": 10_000.0, "unit": "ohm" },
                    "exponent": { "value": -1.0, "unit": "1" },
                    "max": { "value": 1_000_000.0, "unit": "ohm" } } },
                "ratings": { "power": null } }),
    ];
    if serial {
        nets.push("sx".into());
        parts.push(json!({ "name": "v_s", "kind": "voltage_source",
            "pins": { "p": "sx", "n": ground }, "series_resistance": ohm(300.0),
            "voltage": { "kind": "serial", "events": [],
                         "mark": { "value": 5.0, "unit": "V" },
                         "space": { "value": 0.0, "unit": "V" } } }));
        parts.push(resistor("r_s", "sx", ground));
    }
    json["parts"].as_array_mut().unwrap().extend(parts);
    json["world"] = json!({ "light": { "value": 300.0, "unit": "lx" } });
    netlist::parse(&serde_json::to_vec(&json).unwrap()).unwrap()
}

/// A circuit with a switch whose edges a call lands inside.
struct Bench {
    name: &'static str,
    netlist: Netlist,
    /// The potentiometer a position call moves to 0.9.
    pot: &'static str,
    /// The `serial` source a send goes out on.
    serial: &'static str,
    /// A net on the switch that a watch names.
    watched: &'static str,
    /// Restarts after the switch entered that flip it through an edge they leave out.
    edges: [Time; 2],
    /// How long after an edge a call stands: inside the edge each time but the last, which
    /// is after the edge went quiet.
    offsets: [u64; 4],
    /// The time between rows.
    grid: u64,
}

fn json_of(name: &str) -> serde_json::Value {
    serde_json::from_slice(&fixture_bytes(name)).unwrap()
}

/// `rheostat-load` with the parts to set. Its switch enters at 1.13 ms. The 490 Hz drive
/// falls at 3.16 ms and rises at 6.22 ms, and each restart there leaves out an edge of 8.4 us
/// and 5.7 us. A position call moves the rheostat on the switch's load.
fn rheostat_bench() -> Bench {
    let (delay, width, period) = (100_000_000, 1_020_408_164, 2_040_816_327);
    Bench {
        name: "rheostat-load",
        netlist: with_parts_to_set(json_of("rheostat-load"), "gnd", true),
        pot: "rv1",
        serial: "v_s",
        watched: "d",
        edges: [
            Time::from_ps(delay + width + period),
            Time::from_ps(delay + 3 * period),
        ],
        offsets: [1, 1_000, 2_000_000, 20_000_000],
        grid: 10_000_000,
    }
}

/// `nano-buzzer` cut to 80 ms with the parts to set. Its switch enters at 67.36 ms. D8
/// rises at 75.31 ms and falls at 76.44 ms, and each restart there leaves out an edge of
/// 34 ns and 522 ns. A send goes out on the USB bridge's line to the chip's RX pin.
fn nano_bench() -> Bench {
    let mut json = json_of("nano-buzzer");
    json["analysis"]["transient"]["stop_ps"] = 80_000_000_000u64.into();
    Bench {
        name: "nano-buzzer",
        netlist: with_parts_to_set(json, "GND", false),
        pot: "rv_x",
        serial: "nano__usb_serial__host_tx",
        watched: "bz1__minus",
        edges: [Time::from_ps(75_311_375_000), Time::from_ps(76_444_250_000)],
        offsets: [1, 1_000, 20_000, 1_000_000],
        grid: 1_000_000_000,
    }
}

/// What a caller does while it stands inside an edge.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Call {
    /// `set` the potentiometer's position.
    Position,
    /// `set` the potentiometer's position to the one it holds, which is refused.
    NoChange,
    /// A world `set` of the light.
    Light,
    /// A serial send.
    Send,
    /// A serial send while a byte sent before the edge is still on the wire, so it lands when
    /// the line is idle, after the edge.
    Queued,
    /// Declares a position, steps to where it lands, and sets it there.
    Declared,
    /// Sets a position declared at the open for the time it stands at.
    DeclaredBefore,
    /// Watches the switch's net, and later none.
    Watch,
}

fn position(bench: &Bench, at: Time, value: f64) -> Input {
    Input {
        part: Name::new(bench.pot).unwrap(),
        at,
        setting: Setting::Level {
            field: "position".to_string(),
            value: Finite::new(value).unwrap(),
        },
    }
}

const MOVED: f64 = 0.9;
const BAUD: u32 = 115_200;
const SENT: &[u8] = b"ok\n";
/// A byte whose frame holds the line low for 78 us: no source edge inside the switch's.
const LOW: &[u8] = &[0x00];
const DARK: f64 = 50.0;

fn send(bench: &Bench, at: Time, bytes: &[u8]) -> Input {
    Input {
        part: Name::new(bench.serial).unwrap(),
        at,
        setting: Setting::Serial(Serial {
            baud: Baud::new(BAUD).unwrap(),
            frame: Frame::EightN1,
            bytes: bytes.to_vec(),
        }),
    }
}

fn sent(bytes: &[u8]) -> Appended {
    Appended::Serial(netlist::SerialSend {
        baud: Baud::new(BAUD).unwrap(),
        frame: Frame::EightN1,
        bytes: bytes.to_vec(),
    })
}

/// Makes `call` on `session` where it stands, and returns where it landed.
fn make(session: &mut Session, bench: &Bench, call: Call) -> Option<Time> {
    let now = session.now();
    let applied = match call {
        Call::Position | Call::DeclaredBefore => session.apply(&position(bench, now, MOVED)),
        Call::NoChange => {
            let held = position(bench, now, 0.5);
            assert_eq!(session.apply(&held), Err(Rejected::NoChange));
            return None;
        }
        Call::Light => {
            let change = WorldChange {
                quantity: World::Light,
                at: now,
                value: Finite::new(DARK).unwrap(),
            };
            return Some(session.set(&change).unwrap().at);
        }
        Call::Send | Call::Queued => session.apply(&send(bench, now, SENT)),
        Call::Declared => {
            let planned = [Planned::Input(position(bench, now, MOVED))];
            let [Some(at)] = session.declare(&planned)[..] else {
                panic!("the position is declared");
            };
            session.advance_to(at);
            session.apply(&position(bench, at, MOVED))
        }
        Call::Watch => {
            session.watch_switch_nets(&[Name::new(bench.watched).unwrap()]);
            return None;
        }
    };
    Some(applied.unwrap().at)
}

/// `netlist` with what `call` landed at `at` scheduled there, as a batch run takes it.
fn scheduled(mut netlist: Netlist, bench: &Bench, call: Call, at: Time) -> Netlist {
    let (part, appended) = match call {
        Call::Position | Call::Declared | Call::DeclaredBefore => (
            bench.pot,
            Appended::Level {
                field: "position".to_string(),
                value: Finite::new(MOVED).unwrap(),
            },
        ),
        Call::Send | Call::Queued => (bench.serial, sent(SENT)),
        Call::Light => {
            netlist.append_world(World::Light, at, Finite::new(DARK).unwrap());
            return netlist;
        }
        Call::NoChange | Call::Watch => unreachable!("{call:?} lands nothing"),
    };
    let part = netlist.part_id(&Name::new(part).unwrap()).unwrap();
    netlist.append(part, at, appended);
    netlist
}

/// A probe's time, columns, bits and whether it sits between rows.
type Stand = (Time, Vec<Ref>, Vec<u64>, bool);

fn stand(session: &Session) -> Stand {
    let probe = session.probe().unwrap();
    (
        probe.at(),
        probe.refs().to_vec(),
        probe.values().iter().map(|v| v.get().to_bits()).collect(),
        probe.interpolated(),
    )
}

/// The stands that sit on a row of `results` hold its bits. Returns how many did.
fn stands_on_rows(label: &str, results: &Results, stood: &[Stand]) -> usize {
    let trace = results.trace().unwrap();
    let mut on_rows = 0;
    for (at, refs, bits, interpolated) in stood {
        let (Ok(row), false) = (trace.time().binary_search(at), interpolated) else {
            continue;
        };
        on_rows += 1;
        for (reference, bits) in refs.iter().zip(bits) {
            let k = trace.columns().iter().position(|c| c == reference).unwrap();
            assert_eq!(
                trace.column(k)[row].to_bits(),
                *bits,
                "{label}: {reference} at {at:?}"
            );
        }
    }
    on_rows
}

/// A session with the shortcut stands at each of `bench`'s offsets after each of its edges,
/// and `call` lands there. The call lands where it lands on full physics, and every reading
/// after it agrees with full physics under vision rule 2. The session read in those calls and
/// then run to its end reads the batch run with what landed scheduled where it landed: each
/// row it stood on bit for bit, its warnings and its record of the switch. A watch has no
/// batch.
fn a_call_inside_an_edge(bench: &Bench, call: Call) {
    for edge in bench.edges {
        for offset in bench.offsets {
            let at = Time::from_ps(edge.as_ps() + offset);
            let label = format!("{}: {call:?} {offset} ps after {edge:?}", bench.name);
            let mut full = Session::open_full(bench.netlist.clone()).unwrap();
            let mut short = Session::open(bench.netlist.clone()).unwrap();
            let mut netlist = bench.netlist.clone();
            if call == Call::DeclaredBefore {
                for session in [&mut full, &mut short] {
                    let planned = [Planned::Input(position(bench, at, MOVED))];
                    assert_eq!(session.declare(&planned), [Some(at)], "{label}");
                }
            }
            if call == Call::Queued {
                let before = Time::from_ps(edge.as_ps() - 20_000_000);
                let mut first = None;
                for session in [&mut full, &mut short] {
                    assert_eq!(session.advance_to(before), Status::Running);
                    let landed = session.apply(&send(bench, before, LOW)).unwrap().at;
                    assert_eq!(*first.get_or_insert(landed), landed, "{label}");
                }
                netlist = scheduled_low(netlist, bench, first.unwrap());
            }
            assert_eq!(full.advance_to(at), Status::Running, "{label}");
            assert_eq!(short.advance_to(at), Status::Running, "{label}");
            if call != Call::DeclaredBefore {
                let modes = short.switch_modes();
                assert!(
                    modes.iter().all(|(_, mode)| *mode != SwitchMode::Full),
                    "{label}: the switch is flipped there, {modes:?}"
                );
            }
            let landed = make(&mut full, bench, call);
            assert_eq!(
                make(&mut short, bench, call),
                landed,
                "{label}: lands where full physics lands"
            );
            let netlist = match (call, landed) {
                (Call::Watch, _) => None,
                (_, None) => Some(netlist),
                (_, Some(landed)) => Some(scheduled(netlist, bench, call, landed)),
            };
            let batch = orbe_engine::simulate(netlist.as_ref().unwrap_or(&bench.netlist));
            let mut stood = vec![stand(&short)];
            let from = short.now().as_ps();
            for ps in [
                1,
                1_000,
                30_000,
                300_000,
                3_000_000,
                30_000_000,
                300_000_000,
            ] {
                let to = Time::from_ps(from + ps);
                assert_eq!(full.advance_to(to), short.advance_to(to), "{label}");
                probes_agree(&format!("{label}: {ps} ps on"), &batch, &full, &short);
                stood.push(stand(&short));
            }
            let Some(netlist) = netlist else {
                assert_eq!(full.watch_switch_nets(&[]), short.watch_switch_nets(&[]));
                let to = Time::from_ps(from + 3_000_000_000);
                assert_eq!(full.advance_to(to), short.advance_to(to), "{label}");
                probes_agree(&format!("{label}: after the watch"), &batch, &full, &short);
                continue;
            };
            let now = short.now().as_ps();
            for k in 1..=3 {
                short.advance_to(Time::from_ps((now / bench.grid + k) * bench.grid));
                stood.push(stand(&short));
            }
            assert_eq!(short.advance_to(END), Status::Stopped, "{label}");
            stood.push(stand(&short));
            let (results, log) = shortcut(&netlist);
            assert_eq!(short.switch_log(), log, "{label}: switch record");
            assert!(!entered(&log).is_empty(), "{label}: the switch entered");
            let on_rows = stands_on_rows(&label, &results, &stood);
            assert!(on_rows >= 3, "{label}: {on_rows} rows");
            assert_eq!(short.diagnostics(), warnings(&results), "{label}: warnings");
        }
    }
}

/// `netlist` with the byte a queued send waits behind scheduled at `at`.
fn scheduled_low(mut netlist: Netlist, bench: &Bench, at: Time) -> Netlist {
    let part = netlist.part_id(&Name::new(bench.serial).unwrap()).unwrap();
    netlist.append(part, at, sent(LOW));
    netlist
}

#[test]
fn a_set_inside_an_edge_lands_as_on_full_physics() {
    a_call_inside_an_edge(&rheostat_bench(), Call::Position);
    a_call_inside_an_edge(&nano_bench(), Call::Position);
}

#[test]
fn a_refused_set_inside_an_edge_leaves_the_batch_run() {
    a_call_inside_an_edge(&rheostat_bench(), Call::NoChange);
    a_call_inside_an_edge(&nano_bench(), Call::NoChange);
}

#[test]
fn a_world_set_inside_an_edge_lands_as_on_full_physics() {
    a_call_inside_an_edge(&rheostat_bench(), Call::Light);
    a_call_inside_an_edge(&nano_bench(), Call::Light);
}

#[test]
fn a_serial_send_inside_an_edge_lands_as_on_full_physics() {
    a_call_inside_an_edge(&rheostat_bench(), Call::Send);
    a_call_inside_an_edge(&nano_bench(), Call::Send);
}

#[test]
fn a_send_inside_an_edge_that_lands_after_it_lands_as_on_full_physics() {
    a_call_inside_an_edge(&rheostat_bench(), Call::Queued);
    a_call_inside_an_edge(&nano_bench(), Call::Queued);
}

#[test]
fn a_declare_inside_an_edge_lands_as_on_full_physics() {
    a_call_inside_an_edge(&rheostat_bench(), Call::Declared);
    a_call_inside_an_edge(&nano_bench(), Call::Declared);
}

#[test]
fn an_input_declared_inside_an_edge_lands_as_on_full_physics() {
    a_call_inside_an_edge(&rheostat_bench(), Call::DeclaredBefore);
    a_call_inside_an_edge(&nano_bench(), Call::DeclaredBefore);
}

#[test]
fn a_watch_inside_an_edge_reads_full_physics() {
    a_call_inside_an_edge(&rheostat_bench(), Call::Watch);
    a_call_inside_an_edge(&nano_bench(), Call::Watch);
}
