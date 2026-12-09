//! A transistor that is fully on or off runs as an exact switch behind `Session::open_shortcut`
//! and `simulate_shortcut`. Each test compares a run against full physics: the same diagnostics
//! exactly, time and message included, and each column's mean within 0.1% of its span. A switch
//! that never enters runs full physics bit for bit. The circuits are in
//! `shortcut/<name>/netlist.json`.

use orbe_model::Time;

use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::finite::Finite;
use orbe_engine::name::{Name, Quantity, Ref};
use orbe_engine::netlist::{self, Appended, Netlist};
use orbe_engine::run_folder::Results;
use orbe_engine::{
    Input, Session, Setting, Status, SwitchChange, SwitchEvent, SwitchGuard, SwitchMode,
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

/// `name` with the shortcut warns as full physics does, exactly, and each column's mean stays
/// within [`BAR`] of its span. The record of its switches.
fn matches_full_physics(name: &str) -> Vec<SwitchEvent> {
    let netlist = fixture(name);
    let full = orbe_engine::simulate(&netlist);
    let (short, log) = shortcut(&netlist);
    assert_eq!(warnings(&full), warnings(&short), "{name}: diagnostics");
    for (reference, share) in means(&full, &short) {
        assert!(
            share <= BAR,
            "{name}: mean {reference} moved {share:e} of its span"
        );
    }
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
/// the switch free, and its contact closing inside the run is an edge like any other.
#[test]
fn a_relay_coil_on_another_loop_leaves_the_switch_free() {
    let log = matches_full_physics("relay-coil-other-loop");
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

/// A rating checked on a sustained average keeps the switch out: the filter takes in each edge
/// the shortcut leaves out, so once a lock hands the run back, it would cross at another time.
/// Here the supply steps to 20 V at 30 ms and the load's 5 ms average crosses 7 W at 35.6 ms.
/// The switch's own power and current, and a supply's current, are sustained by default.
#[test]
fn a_sustained_rating_keeps_the_switch_out() {
    for name in [
        "sustained-after-lock",
        "slow-gate-delay",
        "slow-gate-490",
        "short-tau-power",
        "heat-one-step",
        "on-heat",
        "pwm-miller-60v",
        "switch-overcurrent",
    ] {
        assert_eq!(never_enters(name), [], "{name}");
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
        assert_eq!(warnings(&full), warnings(&short), "{load}: diagnostics");
        log
    };
    assert_eq!(run("pc0"), []);
    assert_eq!(locks(&run("pd2")), [("sw_q1", SwitchGuard::Rating)]);
    assert_eq!(entered(&run("sw_free")), ["sw_q1"]);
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
