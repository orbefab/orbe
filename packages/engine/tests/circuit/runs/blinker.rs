//! packages/engine/tests/circuits/npn-blinker. Two small-signal NPNs blink two LEDs.
//! The supply steps from 0 V to 5 V at 1 ns.

use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::netlist::{self, Analysis, Netlist};
use orbe_engine::run_folder::Results;

use crate::runs::common;

/// The first collector crosses this on the way down. It swings from about 0.08 V to about 3.9 V.
const CROSS_V: f64 = 2.5;

/// Falling edges of `v(c1)` through 2.5 V, from [`NGSPICE_DECK`].
/// Write that deck to a file, run `ngspice -b`, and take each falling crossing linear between
/// ngspice's points. The mean of the intervals after the first is [`NGSPICE_STEADY_PERIOD_S`].
const NGSPICE_EDGES_S: [f64; 5] = [
    0.021429111241055218,
    0.40573671089198204,
    0.8158691953753351,
    1.226022588025449,
    1.6361759653102375,
];

/// Mean spacing of [`NGSPICE_EDGES_S`] after the first interval.
const NGSPICE_STEADY_PERIOD_S: f64 = 0.4101464181394185;

/// The ngspice-42 run that produced [`NGSPICE_EDGES_S`]. 11958 points over 2 s.
/// The script's deck adds 0 V ammeters and sets `reltol` to 1e-9 and `vntol` to 1e-12, and
/// ngspice aborts that deck at the supply step.
const NGSPICE_DECK: &str = r#"* npn-blinker at reltol=1e-6. The supply steps from 0 V to 5 V at 1 ns. The script deck adds 0 V ammeters, sets reltol to 1e-9 and vntol to 1e-12, and ngspice aborts that deck.
.options temp=25 tnom=25 reltol=1e-6 abstol=1e-15 vntol=1e-9 gmin=1e-12
cca c1 b2 1e-05
ccb c2 b1 4.7e-06
dled1 a1 c1 dmod_led1
.model dmod_led1 d (is=6.711e-10 n=4.427 rs=2.115)
dled2 a2 c2 dmod_led2
.model dmod_led2 d (is=6.711e-10 n=4.427 rs=2.115)
qq1 c1 b1 0 qmod_q1
.model qmod_q1 npn (is=8.095e-15 bf=173.2 br=0.2704 nf=1.0 nr=1.0 vaf=100.0 rb=5.707 rc=1.531 re=0.867 cje=8e-12 cjc=4e-12 mje=0 mjc=0)
qq2 c2 b2 0 qmod_q2
.model qmod_q2 npn (is=8.095e-15 bf=173.2 br=0.2704 nf=1.0 nr=1.0 vaf=100.0 rb=5.707 rc=1.531 re=0.867 cje=8e-12 cjc=4e-12 mje=0 mjc=0)
rrb1 vcc b1 47000.0
rrb2 vcc b2 47000.0
rrc1 vcc a1 470.0
rrc2 vcc a2 470.0
vv1 vcc 0 pwl(0 0 1n 0 1.001n 5)
* The engine's gmin on every node, beside the gmin ngspice puts across each junction.
rx_gmin_a1 a1 0 1000000000000.0
rx_gmin_a2 a2 0 1000000000000.0
rx_gmin_b1 b1 0 1000000000000.0
rx_gmin_b2 b2 0 1000000000000.0
rx_gmin_c1 c1 0 1000000000000.0
rx_gmin_c2 c2 0 1000000000000.0
rx_gmin_vcc vcc 0 1000000000000.0
.control
save v(c1) v(c2)
tran 2000000000p 2000000000000p 0 200000000p
set filetype=ascii
write tran.raw
.endc
.end
"#;

struct Solved {
    diagnostics: Vec<Diagnostic>,
    times: Vec<u64>,
    c1: Vec<f64>,
}

fn example() -> serde_json::Value {
    serde_json::from_slice(
        &std::fs::read(common::repo(
            "packages/engine/tests/circuits/npn-blinker/netlist.json",
        ))
        .unwrap(),
    )
    .unwrap()
}

fn netlist_of(json: &serde_json::Value) -> Netlist {
    netlist::parse(&serde_json::to_vec(json).unwrap()).unwrap()
}

fn with_step(json: &serde_json::Value, max_step_ps: u64) -> Netlist {
    let mut json = json.clone();
    json["analysis"]["transient"]["max_step_ps"] = max_step_ps.into();
    netlist_of(&json)
}

fn column(results: &Results, key: &str) -> Vec<f64> {
    let trace = results.trace().unwrap();
    let index = trace
        .columns()
        .iter()
        .position(|reference| reference.to_string() == key)
        .unwrap_or_else(|| panic!("no column {key}"));
    trace.column(index).to_vec()
}

fn solve(netlist: &Netlist) -> Solved {
    let results = orbe_engine::simulate_steps(netlist);
    let diagnostics = results.diagnostics().to_vec();
    let Some(trace) = results.trace() else {
        return Solved {
            diagnostics,
            times: Vec::new(),
            c1: Vec::new(),
        };
    };
    let times = trace.time().iter().map(|time| time.as_ps()).collect();
    Solved {
        diagnostics,
        times,
        c1: column(&results, "#net.c1"),
    }
}

fn seconds(picoseconds: u64) -> f64 {
    picoseconds as f64 * 1e-12
}

fn falling_edges(times: &[u64], samples: &[f64]) -> Vec<f64> {
    let mut out = Vec::new();
    for index in 1..times.len() {
        let (before, after) = (samples[index - 1], samples[index]);
        if before >= CROSS_V && after < CROSS_V {
            let frac = (CROSS_V - before) / (after - before);
            let dt = (times[index] - times[index - 1]) as f64;
            out.push(seconds(times[index - 1]) + frac * dt * 1e-12);
        }
    }
    out
}

fn steady_period(edges: &[f64]) -> f64 {
    let intervals: Vec<f64> = edges.windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert!(
        intervals.len() >= 3,
        "need three intervals, got {intervals:?}"
    );
    let steady = &intervals[1..];
    steady.iter().sum::<f64>() / steady.len() as f64
}

fn assert_finished(solved: &Solved) {
    assert!(solved.diagnostics.is_empty(), "{:?}", solved.diagnostics);
    assert!(!solved.times.is_empty(), "the run wrote no trace");
}

fn assert_edges_close(left: &[f64], right: &[f64], scale: f64) {
    assert_eq!(left.len(), right.len(), "{left:?} vs {right:?}");
    for (earlier, later) in left.iter().zip(right) {
        let error = (earlier - later).abs() / scale;
        assert!(
            error <= 1e-4,
            "{earlier} s and {later} s differ by {error:e} of the {scale} s period"
        );
    }
}

#[test]
fn each_falling_edge_stays_within_1e_4_at_a_tenth_of_the_step() {
    let json = example();
    let netlist = netlist_of(&json);
    let &Analysis::Transient(transient) = netlist.analysis() else {
        panic!("npn-blinker is a transient");
    };
    let fine = with_step(&json, transient.max_step / 10);
    let (shipped, fine) = std::thread::scope(|scope| {
        let shipped = scope.spawn(|| solve(&netlist));
        let fine = scope.spawn(|| solve(&fine));
        (shipped.join().unwrap(), fine.join().unwrap())
    });
    assert_finished(&shipped);
    assert_finished(&fine);
    let coarse = falling_edges(&shipped.times, &shipped.c1);
    let fine = falling_edges(&fine.times, &fine.c1);
    assert_edges_close(&coarse, &fine, steady_period(&fine));
}

#[test]
fn each_falling_edge_matches_the_recorded_ngspice_run() {
    assert!(NGSPICE_DECK.contains("vv1 vcc 0 pwl(0 0 1n 0 1.001n 5)"));
    assert!(NGSPICE_DECK.contains("reltol=1e-6"));
    assert!(NGSPICE_DECK.contains("vntol=1e-9"));
    assert!(!NGSPICE_DECK.contains("vx_q"));
    let solved = solve(&netlist_of(&example()));
    assert_finished(&solved);
    let edges = falling_edges(&solved.times, &solved.c1);
    assert_edges_close(&edges, &NGSPICE_EDGES_S, NGSPICE_STEADY_PERIOD_S);
}
