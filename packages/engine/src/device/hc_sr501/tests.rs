//! The module through the device contract: the warm-up, the delay, both trigger modes, the block
//! time, a power cycle, and a run split at any limit. A small host lands the device at each
//! `motion` change and at each limit, as the engine does.

use orbe_model::{Cx, Device, Drive, Fields, Inputs, Levels, Time, Value};

use super::model::{BLOCK_PS, DELAY_MIN_PS, HcSr501, WARMUP_PS};

const MS: u64 = 1_000_000_000;
const S: u64 = 1_000 * MS;

struct Host {
    device: HcSr501,
    motion: bool,
    now: u64,
    out: bool,
    /// Each time `OUT` changed, and its level after.
    edges: Vec<(u64, bool)>,
}

impl Host {
    /// A module powered at t = 0, with these params.
    fn new(params: &[(&str, Value)]) -> Host {
        let mut device = HcSr501::new(&Fields::new(params)).unwrap();
        device.supply_powered(Levels::from_slice(&[true]));
        let mut host = Host {
            device,
            motion: false,
            now: 0,
            out: false,
            edges: Vec::new(),
        };
        host.watch(0, true);
        host
    }

    fn cx(&self) -> Cx {
        Cx::default().with_inputs(Inputs::NONE.with(0, f64::from(u8::from(self.motion))))
    }

    /// Runs to `to` in one call's worth of stops.
    fn run(&mut self, to: u64) {
        assert!(to >= self.now, "time moves forward");
        loop {
            let mut cx = self.cx();
            let stop = self.device.run_until(&mut cx, Time::from_ps(to));
            let out = self.device.drive().get(0) == Drive::High;
            match stop {
                Some(stop) => {
                    if out != self.out {
                        self.edges.push((stop.at.as_ps(), out));
                        self.out = out;
                    }
                }
                None => {
                    assert_eq!(out, self.out, "only a stop changes the drive");
                    break;
                }
            }
        }
        self.now = to;
    }

    /// Runs to `to` in calls that end at each of `limits` on the way.
    fn run_in(&mut self, limits: &[u64], to: u64) {
        let now = self.now;
        for &limit in limits.iter().filter(|&&at| at > now && at < to) {
            self.run(limit);
        }
        self.run(to);
    }

    /// The sensor sees `motion` from `at` on.
    fn motion(&mut self, at: u64, motion: bool) {
        self.run(at);
        self.motion = motion;
    }

    /// The supply watch reads `high` from `at` on.
    fn watch(&mut self, at: u64, high: bool) {
        let mut cx = self.cx();
        let before = self.device.drive();
        self.device
            .input(&mut cx, Time::from_ps(at), Levels::from_slice(&[high]));
        assert_eq!(self.device.drive(), before, "input never changes the drive");
    }
}

fn params(warmup_s: u64, delay_s: u64, retrigger: bool) -> [(&'static str, Value); 3] {
    [
        ("warmup_ps", Value::Int((warmup_s * S) as i64)),
        ("delay_ps", Value::Int((delay_s * S) as i64)),
        ("retrigger", Value::Bool(retrigger)),
    ]
}

#[test]
fn the_defaults_are_a_minute_of_warm_up_the_shortest_delay_and_retriggering() {
    let mut host = Host::new(&[]);
    host.motion(10 * S, true);
    host.run(59 * S);
    assert!(host.edges.is_empty(), "no output inside the warm-up");
    host.motion(59 * S, false);
    host.motion(70 * S, true);
    host.run(200 * S);
    assert_eq!(
        host.edges,
        [(70 * S + 1, true)],
        "retriggerable holds while motion lasts"
    );
    host.motion(200 * S, false);
    host.run(300 * S);
    assert_eq!(host.edges[1], (200 * S + 1 + DELAY_MIN_PS, false));
    assert_eq!(WARMUP_PS, 60 * S);
}

#[test]
fn motion_held_through_the_warm_up_triggers_when_it_ends() {
    let mut host = Host::new(&params(2, 5, true));
    host.motion(S, true);
    host.run(10 * S);
    assert_eq!(host.edges, [(2 * S, true)]);
}

#[test]
fn motion_that_ends_inside_the_warm_up_is_forgotten() {
    let mut host = Host::new(&params(2, 5, true));
    host.motion(S / 2, true);
    host.motion(S, false);
    host.run(10 * S);
    assert!(host.edges.is_empty(), "{:?}", host.edges);
}

#[test]
fn retriggerable_falls_the_delay_after_the_last_motion() {
    let mut host = Host::new(&params(0, 5, true));
    host.motion(S, true);
    host.motion(3 * S, false);
    // Motion again inside the delay holds OUT high and restarts the delay from its end.
    host.motion(5 * S, true);
    host.motion(6 * S, false);
    host.run(20 * S);
    assert_eq!(host.edges, [(S + 1, true), (6 * S + 1 + 5 * S, false)]);
}

#[test]
fn single_trigger_falls_the_delay_after_the_trigger_and_triggers_again_after_the_block() {
    let mut host = Host::new(&params(0, 5, false));
    host.motion(S, true);
    host.motion(20 * S, false);
    host.run(40 * S);
    let first = S + 1;
    let fall = first + 5 * S;
    let again = fall + BLOCK_PS;
    let fall2 = again + 5 * S;
    let again2 = fall2 + BLOCK_PS;
    assert_eq!(
        host.edges,
        [
            (first, true),
            (fall, false),
            (again, true),
            (fall2, false),
            (again2, true),
            (again2 + 5 * S, false),
        ]
    );
    assert!(
        again2 < 20 * S && again2 + 5 * S > 20 * S,
        "the motion ends inside the last pulse"
    );
}

#[test]
fn motion_inside_the_block_time_is_ignored() {
    let mut host = Host::new(&params(0, 5, true));
    host.motion(S, true);
    host.motion(2 * S, false);
    let fall = 2 * S + 1 + 5 * S;
    // A whole pulse of motion inside the 2.5 s block.
    host.motion(fall + S / 2, true);
    host.motion(fall + 2 * S, false);
    host.run(fall + 10 * S);
    assert_eq!(host.edges, [(S + 1, true), (fall, false)]);
    assert_eq!(BLOCK_PS, 2_500 * MS);
}

#[test]
fn motion_that_outlasts_the_block_triggers_when_it_ends() {
    let mut host = Host::new(&params(0, 5, true));
    host.motion(S, true);
    host.motion(2 * S, false);
    let fall = 2 * S + 1 + 5 * S;
    host.motion(fall + S, true);
    host.run(fall + 10 * S);
    assert_eq!(
        host.edges,
        [(S + 1, true), (fall, false), (fall + BLOCK_PS, true)]
    );
}

#[test]
fn a_power_cycle_drops_the_output_and_warms_up_again() {
    let mut host = Host::new(&params(2, 5, true));
    host.motion(S, true);
    host.run(5 * S);
    assert_eq!(host.edges, [(2 * S, true)]);
    // The supply falls below its release at 5 s, and returns at 8 s.
    host.device.supply_released();
    host.watch(5 * S, false);
    assert_eq!(host.device.drive().get(0), Drive::Low);
    host.out = false;
    host.run(8 * S);
    host.device.supply_powered(Levels::from_slice(&[true]));
    host.watch(8 * S, true);
    host.run(20 * S);
    assert_eq!(host.edges, [(2 * S, true), (10 * S, true)]);
}

#[test]
fn a_run_split_at_any_limit_is_the_same_run() {
    let script = |host: &mut Host, limits: &[u64]| {
        for (at, motion) in [
            (3 * S, true),
            (4 * S, false),
            (11 * S, true),
            (30 * S, false),
        ] {
            host.run_in(limits, at);
            host.motion = motion;
        }
        host.run_in(limits, 60 * S);
        host.edges.clone()
    };
    for retrigger in [true, false] {
        let whole = script(&mut Host::new(&params(2, 5, retrigger)), &[]);
        assert!(whole.len() >= 4, "{whole:?}");
        let limits: Vec<u64> = (1..600).map(|k| k * 97 * MS).collect();
        let split = script(&mut Host::new(&params(2, 5, retrigger)), &limits);
        assert_eq!(whole, split, "retrigger {retrigger}");
        // A limit on each edge and 1 ps either side.
        let edges: Vec<u64> = whole
            .iter()
            .flat_map(|&(at, _)| [at - 1, at, at + 1])
            .collect();
        let tight = script(&mut Host::new(&params(2, 5, retrigger)), &edges);
        assert_eq!(whole, tight, "retrigger {retrigger}");
    }
}

#[test]
fn params_out_of_range_are_refused() {
    assert!(HcSr501::new(&Fields::new(&[("warmup_ps", Value::Int(-1))])).is_err());
    assert!(HcSr501::new(&Fields::new(&[("delay_ps", Value::Int(0))])).is_err());
}
