//! A transistor that is fully on or off runs as an exact switch behind `Session::open_shortcut`
//! and `simulate_shortcut`. Each test compares a run against full physics or against the guard
//! that should take it back there. The circuits are in `shortcut/<name>/netlist.json`.

use orbe_model::Time;

use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::finite::Finite;
use orbe_engine::name::{Name, Ref};
use orbe_engine::netlist::{self, Appended, Netlist};
use orbe_engine::run_folder::Results;
use orbe_engine::{
    Input, Session, Setting, Status, SwitchChange, SwitchEvent, SwitchGuard, SwitchMode,
};

const END: Time = Time::from_ps(u64::MAX);

/// How close a locked run's means are to full physics once its lock is half the rest of the
/// run behind it, as a share of each column's span. The lock started full physics from the
/// switch's state in the shortcut, which left out the charge its capacitances moved.
const AFTER_LOCK: f64 = 1e-3;

/// How close each of its rows is. An edge that starts a little apart is a large difference on
/// the rows inside it.
const AFTER_LOCK_ROW: f64 = 2e-2;

/// How close each column's mean over the whole run is, as a share of its span, apart from the
/// columns [`left_out`] names.
const WHOLE_RUN: f64 = 1e-3;

fn fixture(name: &str) -> Netlist {
    netlist::parse(&fixture_bytes(name)).unwrap()
}

fn fixture_bytes(name: &str) -> Vec<u8> {
    let path = format!(
        "{}/tests/circuit/shortcut/{name}/netlist.json",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read(path).unwrap()
}

/// `netlist` run with the shortcut, and the session's record of its switches.
fn shortcut(netlist: &Netlist) -> (Results, Vec<SwitchEvent>) {
    let results = orbe_engine::simulate_shortcut(netlist).0;
    let mut session = Session::open_shortcut(netlist.clone()).unwrap();
    assert_eq!(session.advance_to(END), Status::Stopped);
    (results, session.switch_log().to_vec())
}

fn column<'r>(results: &'r Results, reference: &str) -> &'r [f64] {
    let trace = results.trace().unwrap();
    let reference: Ref = reference.parse().unwrap();
    let k = trace.columns().iter().position(|c| *c == reference);
    trace.column(k.unwrap_or_else(|| panic!("no column {reference}")))
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

/// The largest difference of two runs of `reference` on rows at or after `from`, and the
/// difference of their means over those rows, each over the span of the full run's whole
/// column.
fn worst(full: &Results, short: &Results, reference: &str, from: Time) -> (f64, f64) {
    let time = full.trace().unwrap().time();
    assert_eq!(time, short.trace().unwrap().time(), "row times");
    let first = time.partition_point(|&t| t < from);
    let (a, b) = (column(full, reference), column(short, reference));
    let span =
        a.iter().cloned().fold(f64::MIN, f64::max) - a.iter().cloned().fold(f64::MAX, f64::min);
    let diff = a[first..]
        .iter()
        .zip(&b[first..])
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max);
    let means = (mean(&a[first..]) - mean(&b[first..])).abs();
    (diff / span, means / span)
}

/// Each diagnostic's code and refs, sorted. The shortcut may move a warning's time by an edge,
/// a step or a period, which can put two warnings an edge apart in the other order, never what
/// it warns about.
fn findings(results: &Results) -> Vec<(String, Vec<Ref>)> {
    let mut found: Vec<(String, Vec<Ref>)> = results
        .diagnostics()
        .iter()
        .filter(|d| d.code() != "trace.row_interpolated")
        .map(|d| (d.code().to_string(), d.refs()))
        .collect();
    found.sort();
    found
}

/// The columns the shortcut leaves out by design: the gate or base drive of each transistor,
/// the parts and nets a gate reaches through resistors and sources, whose currents are the gate
/// charge its dropped capacitances carried, and each transistor's own power, whose edge heat
/// goes to its power rating instead.
fn left_out(name: &str) -> Vec<String> {
    let json: serde_json::Value = serde_json::from_slice(&fixture_bytes(name)).unwrap();
    let parts = json["parts"].as_array().unwrap();
    let pins = |part: &serde_json::Value| -> Vec<String> {
        part["pins"]
            .as_object()
            .unwrap()
            .values()
            .map(|net| net.as_str().unwrap().to_string())
            .collect()
    };
    let mut nets: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for part in parts {
        let kind = part["kind"].as_str().unwrap();
        if ["nmos", "pmos", "npn", "pnp"].contains(&kind) {
            let gate = &part["pins"][if kind.ends_with("mos") {
                "gate"
            } else {
                "base"
            }];
            nets.push(gate.as_str().unwrap().to_string());
            out.push(format!("#{}.p", part["name"].as_str().unwrap()));
        }
    }
    let mut next = 0;
    while next < nets.len() {
        let net = nets[next].clone();
        next += 1;
        out.push(format!("#net.{net}"));
        for part in parts {
            let kind = part["kind"].as_str().unwrap();
            let on = pins(part);
            if !["resistor", "voltage_source"].contains(&kind) || !on.contains(&net) {
                continue;
            }
            let name = part["name"].as_str().unwrap();
            for quantity in ["i", "v", "p"] {
                out.push(format!("#{name}.{quantity}"));
            }
            for far in on {
                if far != "gnd" && !nets.contains(&far) {
                    nets.push(far);
                }
            }
        }
    }
    out
}

/// Each column's mean over the whole run within [`WHOLE_RUN`] of its span in `full`, apart
/// from the columns [`left_out`] names and those whose span is rounding.
fn whole_run_within_the_bar(name: &str, full: &Results, short: &Results) {
    let skip = left_out(name);
    let trace = full.trace().unwrap();
    for reference in trace.columns() {
        let reference = reference.to_string();
        if skip.contains(&reference) {
            continue;
        }
        let values = column(full, &reference);
        let top = values.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        let span = values.iter().cloned().fold(f64::MIN, f64::max)
            - values.iter().cloned().fold(f64::MAX, f64::min);
        if span <= 1e-9 * top {
            continue;
        }
        let (_, mean) = worst(full, short, &reference, Time::ZERO);
        assert!(
            mean <= WHOLE_RUN,
            "{name}: mean {reference} over the run {mean}"
        );
    }
}

/// The two runs hold the same bits: every row, every column, every diagnostic.
fn assert_same_bits(name: &str, full: &Results, short: &Results) {
    assert_eq!(
        full.diagnostics(),
        short.diagnostics(),
        "{name}: diagnostics"
    );
    let (a, b) = (full.trace().unwrap(), short.trace().unwrap());
    assert_eq!(a.time(), b.time(), "{name}: row times");
    assert_eq!(a.columns(), b.columns(), "{name}: columns");
    for (k, reference) in a.columns().iter().enumerate() {
        let bits = |column: &[f64]| column.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(a.column(k)), bits(b.column(k)), "{name}: {reference}");
    }
}

fn locks(log: &[SwitchEvent]) -> Vec<(Time, &str, SwitchGuard)> {
    log.iter()
        .filter_map(|event| match event.change {
            SwitchChange::Locked(guard) => Some((event.at, event.part.as_str(), guard)),
            _ => None,
        })
        .collect()
}

fn entered(log: &[SwitchEvent]) -> Vec<&str> {
    log.iter()
        .filter(|event| matches!(event.change, SwitchChange::Entered(_)))
        .map(|event| event.part.as_str())
        .collect()
}

/// A proxy runs the shortcut to its end with no lock, and matches full physics: each listed
/// column's mean within `share` of it, its load current within 0.5% of its span on every row,
/// and the same warnings about the same parts.
fn matches_full_physics(name: &str, switches: &[&str], load: &str, means: &[&str], share: f64) {
    let netlist = fixture(name);
    let full = orbe_engine::simulate(&netlist);
    let (short, log) = shortcut(&netlist);
    let mut ran = entered(&log);
    ran.sort_unstable();
    assert_eq!(ran, switches, "{name}: switches that entered");
    assert_eq!(locks(&log), [], "{name}: locks");
    for reference in means {
        let (a, b) = (
            mean(column(&full, reference)),
            mean(column(&short, reference)),
        );
        assert!(
            (a - b).abs() <= share * a.abs(),
            "{name}: mean {reference} {a} vs {b}"
        );
    }
    let load_worst = worst(&full, &short, load, Time::ZERO).0;
    assert!(load_worst <= 5e-3, "{name}: {load} {load_worst}");
    assert_eq!(findings(&full), findings(&short), "{name}: diagnostics");
    whole_run_within_the_bar(name, &full, &short);
}

#[test]
fn a_20khz_half_bridge_matches_full_physics() {
    matches_full_physics(
        "hb-20k-resistive",
        &["q_hs", "q_ls"],
        "#r_load.i",
        &["#r_load.i", "#q_hs.id", "#vbus.p", "#q_hs.p"],
        1e-3,
    );
}

#[test]
fn a_bjt_buzzer_driver_matches_full_physics() {
    matches_full_physics(
        "bjt-buzzer",
        &["q1"],
        "#bz1.i",
        &["#bz1.i", "#q1.p", "#v5.p"],
        1e-3,
    );
}

/// `name` locks the `expect` switches with their guards, all at one time. Once the lock is half
/// the rest of the run behind it, the run is full physics again: each column's mean within
/// [`AFTER_LOCK`] of its span of the full run's, and every row within [`AFTER_LOCK_ROW`], apart
/// from the columns [`left_out`] names, whose rows between edges hold the solver's last digits
/// of a gate current. Over the whole run, before the lock included, each mean is within
/// [`WHOLE_RUN`], and the run warns as full physics does.
fn locks_back_to_full_physics(name: &str, expect: &[(&str, SwitchGuard)]) {
    let netlist = fixture(name);
    let full = orbe_engine::simulate(&netlist);
    let (short, log) = shortcut(&netlist);
    let got = locks(&log);
    let at = got.first().map(|lock| lock.0).expect("a lock");
    assert!(got.iter().all(|lock| lock.0 == at), "{name}: {got:?}");
    let got: Vec<(&str, SwitchGuard)> = got.iter().map(|lock| (lock.1, lock.2)).collect();
    assert_eq!(got, expect, "{name}");
    let stop = full.trace().unwrap().time().last().copied().unwrap();
    let settled = Time::from_ps(at.as_ps() + (stop.as_ps() - at.as_ps()) / 2);
    let skip = left_out(name);
    let trace = full.trace().unwrap();
    for reference in trace.columns() {
        let reference = reference.to_string();
        if skip.contains(&reference) {
            continue;
        }
        if column(&full, &reference)
            .iter()
            .all(|&v| v == column(&full, &reference)[0])
        {
            continue;
        }
        let (row, mean) = worst(&full, &short, &reference, settled);
        assert!(
            mean <= AFTER_LOCK,
            "{name}: mean {reference} after the lock {mean}"
        );
        assert!(
            row <= AFTER_LOCK_ROW,
            "{name}: {reference} after the lock {row}"
        );
    }
    assert_eq!(findings(&full), findings(&short), "{name}: diagnostics");
    whole_run_within_the_bar(name, &full, &short);
}

/// Guard 1: a drive that leaves clearly on or off.
#[test]
fn a_drive_that_sags_locks_the_switch() {
    locks_back_to_full_physics("switch-supply-sag", &[("q1", SwitchGuard::Drive)]);
    locks_back_to_full_physics("bjt-linear-rb47k", &[("q1", SwitchGuard::Drive)]);
}

/// Guard 2: an edge longer than 1% of the shortest on or off span. Its bridge partner locks
/// with it.
#[test]
fn a_slow_gate_locks_the_bridge() {
    locks_back_to_full_physics(
        "hb-20k-slow-gate",
        &[("q_hs", SwitchGuard::Edge), ("q_ls", SwitchGuard::Partner)],
    );
}

/// Guard 2: an edge that does not fit three times in the bridge's dead time. The switch that
/// turns on locks, with its partner. The partner's own slow turn-off counts as much as the
/// fast turn-on, and two switches the same drive flips at once have no dead time at all.
#[test]
fn a_short_dead_time_locks_the_bridge() {
    let turning_on = [
        ("q_ls", SwitchGuard::DeadTime),
        ("q_hs", SwitchGuard::Partner),
    ];
    locks_back_to_full_physics("hb-20k-tight-dead-time", &turning_on);
    locks_back_to_full_physics("hb-asymmetric-dead-time", &turning_on);
    locks_back_to_full_physics("hb-zero-dead-time", &turning_on);
}

/// Guard 2 on the first flip: one slow turn-on through 1 Mohm, and gates whose turn-off delay
/// moves the on-time.
#[test]
fn a_slow_or_lone_edge_locks_the_switch() {
    for name in ["single-slow-flip", "slow-gate-delay", "slow-gate-490"] {
        locks_back_to_full_physics(name, &[("q1", SwitchGuard::Edge)]);
    }
}

/// Guard 4: both switches of a bridge on, and an overlap that pulls the on switch out of
/// fully on.
#[test]
fn an_overlap_locks_the_bridge() {
    locks_back_to_full_physics(
        "hb-20k-low-bus-shoot-through",
        &[
            ("q_hs", SwitchGuard::ShootThrough),
            ("q_ls", SwitchGuard::Partner),
        ],
    );
    locks_back_to_full_physics(
        "hb-20k-shoot-through",
        &[("q_hs", SwitchGuard::Drive), ("q_ls", SwitchGuard::Partner)],
    );
}

/// Guard 3: the power rating's filter, with the most the edges' heat may be, at 80% of the
/// rating, at a flip or at any accepted point. On a 1 ms filter and a 100 ms period, the
/// clamped inductive estimate of a resistive edge would have warned where full physics stays
/// quiet. A switch held on whose conduction heats the filter past 80% locks while it is on.
/// On `heat-one-step`, a 500 us pulse taken in one step locks at its end, and the slow
/// turn-off that full physics then runs takes the filter to 1.07 W, under the 1.1 W rating:
/// the filter holds no estimate of the turn-on's heat, so nothing there warns.
#[test]
fn edge_heat_near_the_rating_locks_the_switch() {
    locks_back_to_full_physics("pwm-miller-60v", &[("q1", SwitchGuard::Heat)]);
    locks_back_to_full_physics("short-tau-power", &[("q1", SwitchGuard::Heat)]);
    locks_back_to_full_physics("on-heat", &[("q1", SwitchGuard::Heat)]);
    locks_back_to_full_physics("heat-one-step", &[("q1", SwitchGuard::Heat)]);
}

/// Guard 1: a BJT whose high-injection roll-off keeps it in the forward-active region, its
/// base-collector junction reverse biased, is not on, however low its forced beta.
#[test]
fn a_bjt_out_of_saturation_locks_the_switch() {
    locks_back_to_full_physics("bjt-high-injection", &[("q1", SwitchGuard::Drive)]);
}

/// A restart that keeps locking switches: each lock holds a drain at its rail, which pulls the
/// next switch over its current guard. After four rounds the rest lock together.
#[test]
fn a_restart_that_keeps_locking_locks_the_rest() {
    locks_back_to_full_physics(
        "chatter-cascade",
        &[
            ("q1", SwitchGuard::Current),
            ("q2", SwitchGuard::Current),
            ("q3", SwitchGuard::Current),
            ("q4", SwitchGuard::Current),
            ("q5", SwitchGuard::Chatter),
            ("q6", SwitchGuard::Chatter),
        ],
    );
}

/// Guards 3 and 4: current at 80% of the current rating, and current back through an on switch.
#[test]
fn over_current_and_back_feed_lock_the_switch() {
    locks_back_to_full_physics("switch-overcurrent", &[("q1", SwitchGuard::Current)]);
    locks_back_to_full_physics("switch-backfeed", &[("q1", SwitchGuard::BackFeed)]);
}

/// `name` never enters, so its run is full physics bit for bit.
fn never_enters(name: &str) {
    let netlist = fixture(name);
    let full = orbe_engine::simulate(&netlist);
    let (short, log) = shortcut(&netlist);
    assert_eq!(log, [], "{name}");
    assert_same_bits(name, &full, &short);
}

/// A transistor with no stiff driver never enters, so its run is full physics bit for bit: an
/// op-amp on the gate, a level shifter's gate on a rail with its source driven, a capacitor on
/// the gate. Nor does one whose drain has no DC path to ground while the switches are off:
/// a load between a high-side and a low-side switch, or the node under a cascode.
#[test]
fn a_transistor_without_a_stiff_driver_runs_full_physics() {
    for name in [
        "lm358-gate",
        "bss138-shifter",
        "gate-capacitor",
        "series-pair",
        "cascode",
    ] {
        never_enters(name);
    }
}

/// An inductor holds its current through an edge, so it holds no drain. A drain that only an
/// inductor and diodes reach, a winding with a flyback diode or a bridge's load, never enters,
/// and nor does one where a winding would ring against the dropped capacitance through the
/// resistor across it. Without its capacitance the damped winding's turn-off kicks its 1.2 A
/// into 2 kohm, where full physics rings below ground through the body diode.
#[test]
fn a_drain_an_inductor_holds_runs_full_physics() {
    for name in [
        "hb-20k-fast",
        "motor-pwm-490",
        "motor-pwm-490-damped",
        "motor-rheostat",
        "inductive-single-off",
        "pwm-miller-60v-inductive",
        "damped-inductor-off",
        "damped-inductor-rated",
    ] {
        never_enters(name);
    }
}

/// A switch whose drain another transistor shares that is not a switch never enters, since no
/// guard sees that one's edges: a bootstrapped high-side NMOS, whose source is the drain of
/// the low side, turns on 20 ns after the low side's slow turn-off and shoots 272 A through.
#[test]
fn a_switch_whose_partner_is_not_one_runs_full_physics() {
    never_enters("hb-nmos-high-side");
}

/// A drain that only a large resistor, an open switch or relay contact, or a switch that opens
/// later holds settles through it for longer than an edge may take, so both switches of the
/// series pair lock at their first flip, before full physics' charge lifts the drain past the
/// body diode.
#[test]
fn a_drain_a_weak_path_holds_locks_at_its_first_flip() {
    for name in [
        "series-pair-bleed-100k",
        "series-pair-bleed-10m",
        "series-pair-open-switch",
        "series-pair-open-relay",
        "series-pair-switch-opens",
    ] {
        locks_back_to_full_physics(
            name,
            &[("qn", SwitchGuard::Edge), ("qp", SwitchGuard::Edge)],
        );
    }
}

/// Guard 5: a watch on a switch's net runs it on full physics until the watch ends, and then
/// it enters again.
#[test]
fn a_watch_runs_the_switch_on_full_physics() {
    let netlist = fixture("rheostat-load");
    let mut session = Session::open_shortcut(netlist).unwrap();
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

/// `atmega-analog-serial` cut to 20 ms, with a switch from a pulse source pulling `load`
/// through 10 kohm toward its drain.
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
    let switch: serde_json::Value =
        serde_json::from_slice(&fixture_bytes("switch-overcurrent")).unwrap();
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

/// Guard 6: a switch a resistor ties to a net a chip samples stays on full physics.
#[test]
fn a_switch_tied_to_a_sampled_pin_runs_full_physics() {
    let run = |load: &str| {
        let mut session = Session::open_shortcut(chip_with_switch(load)).unwrap();
        assert_eq!(session.advance_to(END), Status::Stopped);
        entered(session.switch_log())
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(run("pc0"), [] as [String; 0]);
    assert_eq!(run("sw_free"), ["sw_q1"]);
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
    let mut session = Session::open_shortcut(netlist.clone()).unwrap();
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
        let probe = session.probe();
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
    let warnings: Vec<Diagnostic> = results
        .diagnostics()
        .iter()
        .filter(|d| d.code() != "trace.row_interpolated")
        .cloned()
        .collect();
    assert_eq!(session.diagnostics(), warnings, "seed {seed:#x}: warnings");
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
    let mut session = Session::open_shortcut(netlist).unwrap();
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
        let probe = session.probe();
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
    let warnings: Vec<Diagnostic> = results
        .diagnostics()
        .iter()
        .filter(|d| d.code() != "trace.row_interpolated")
        .cloned()
        .collect();
    assert_eq!(session.diagnostics(), warnings, "{name} seed {seed:#x}");
}

/// Chunked calls read the batch through each kind of lock: at a flip, at a restart that keeps
/// locking, and at an accepted point where conduction heats the rating.
#[test]
fn chunked_calls_read_the_batch_through_each_lock() {
    for (k, name) in [
        "hb-zero-dead-time",
        "series-pair-bleed-100k",
        "short-tau-power",
        "on-heat",
        "chatter-cascade",
        "slow-gate-490",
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
