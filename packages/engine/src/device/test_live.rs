//! Test-only dummy device that declares three live inputs (`distance`, `motion`, `angle`) to
//! exercise the live-input contract end to end in `orbe-engine` unit tests without wiring any
//! production part or catalog kind.

use orbe_model::{Cx, Device, Drive, Drives, Error, Levels, Params, State, Stop, Time};

use super::{InputKind, InputSpec, LiveInputs, Row};
use crate::active::native::{Native, Quiet};
use crate::active::{Chip, Core, Output, Stage, Takes};
use crate::mna::Node;
use crate::netlist::{NetId, PartId};
use crate::watch::{Signal, Watch};

const VCC: usize = 0;
const GND: usize = 1;
const OUT0: usize = 2;
const OUT1: usize = 3;
const IN: usize = 4;

pub(crate) const DISTANCE: InputSpec = InputSpec {
    name: "distance",
    initial_field: "distance.initial",
    events_field: "distance.events",
    unit: "m",
    kind: InputKind::Range {
        min: Some(0.02),
        max: Some(4.0),
    },
};

pub(crate) const MOTION: InputSpec = InputSpec {
    name: "motion",
    initial_field: "motion.initial",
    events_field: "motion.events",
    unit: "1",
    kind: InputKind::Bool,
};

pub(crate) const ANGLE: InputSpec = InputSpec {
    name: "angle",
    initial_field: "angle.initial",
    events_field: "angle.events",
    unit: "deg",
    kind: InputKind::Range {
        min: Some(-180.0),
        max: Some(180.0),
    },
};

pub(crate) const INPUTS: [InputSpec; 3] = [DISTANCE, MOTION, ANGLE];
pub(crate) const ROW: Row = Row::with_inputs(&[], &INPUTS);

const _: () = ROW.check_inputs(TestLiveDevice::INPUTS);

pub(crate) const DC_PATHS: [(usize, usize); 2] = [(OUT0, GND), (OUT1, GND)];

#[derive(Clone, Debug, PartialEq)]
pub struct TestLive {
    pub pins: [NetId; 5],
    pub inputs: LiveInputs,
}

impl TestLive {
    pub const PINS: [&'static str; 5] = ["VCC", "GND", "OUT0", "OUT1", "IN"];
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TestLiveDevice {
    reached: Time,
    applied: [f64; 3],
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) changes: Vec<(Time, [f64; 3])>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) watch_reads: Vec<(Time, bool, [f64; 3])>,
}

impl TestLiveDevice {
    fn from_initial(initial: [f64; 3]) -> TestLiveDevice {
        TestLiveDevice {
            reached: Time::ZERO,
            applied: initial,
            changes: Vec::new(),
            watch_reads: Vec::new(),
        }
    }
}

impl State for TestLiveDevice {}

impl Device for TestLiveDevice {
    const INPUTS: &'static [&'static str] = &["distance", "motion", "angle"];

    fn new(_params: &Params<'_>) -> Result<Self, Error> {
        Ok(TestLiveDevice::from_initial([0.5, 0.0, 0.0]))
    }

    fn run_until(&mut self, cx: &mut Cx, limit: Time) -> Option<Stop> {
        let cur = [cx.input(0), cx.input(1), cx.input(2)];
        if cur != self.applied {
            let at = Time::from_ps(self.reached.as_ps() + 1);
            assert!(
                at <= limit,
                "a live-input change lands on the first picosecond after reached"
            );
            self.applied = cur;
            self.reached = at;
            self.changes.push((at, cur));
            return Some(Stop {
                at,
                sample: false,
                record: false,
            });
        }
        self.reached = limit;
        None
    }

    fn drive(&self) -> Drives {
        let out0 = if self.applied[0] >= 1.0 && self.applied[1] != 0.0 {
            Drive::High
        } else {
            Drive::Low
        };
        let out1 = if self.applied[2] > 0.0 {
            Drive::High
        } else {
            Drive::Low
        };
        Drives::new([out0, out1])
    }

    fn input(&mut self, cx: &mut Cx, at: Time, levels: Levels) {
        let cur = [cx.input(0), cx.input(1), cx.input(2)];
        self.watch_reads.push((at, levels.high(0), cur));
    }
}

pub(crate) fn chip(part: PartId, dev: &TestLive) -> Chip {
    let pins = dev.pins;
    let stage = Stage {
        drop: 0.0,
        resistance: 50.0,
    };
    let output = |pin| Output {
        pin,
        vcc: pins[VCC],
        gnd: pins[GND],
        high: stage,
        low: stage,
        pull_up: None,
        strong_pull_up: None,
        pull_down: None,
        leakage: None,
    };
    let against = |fraction: f64| Signal {
        terms: vec![
            (Node::from(pins[IN]), 1.0),
            (Node::from(pins[VCC]), -fraction),
            (Node::from(pins[GND]), fraction - 1.0),
        ],
        offset: 0.0,
    };
    let initial = [
        dev.inputs.schedule(0).initial().si.get(),
        dev.inputs.schedule(1).initial().si.get(),
        dev.inputs.schedule(2).initial().si.get(),
    ];
    Chip {
        part: Some(part),
        outputs: vec![output(pins[OUT0]), output(pins[OUT1])],
        watches: vec![Watch {
            rise: against(0.7),
            fall: against(0.3),
            gate: None,
            guaranteed: None,
        }],
        signals: vec![(TestLive::PINS[IN], 0)],
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: None,
        takes: Takes::default(),
        core: Core::Device(Box::new(Native::new(
            TestLiveDevice::from_initial(initial),
            Quiet,
            2,
        ))),
    }
}

#[cfg(feature = "test-live")]
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireTestLive {
    pub(crate) name: String,
    pins: crate::netlist::json::PinMap,
    #[serde(default)]
    distance: Option<crate::netlist::json::waveform::WirePosition>,
    #[serde(default)]
    motion: Option<crate::netlist::json::waveform::WirePosition>,
    #[serde(default)]
    angle: Option<crate::netlist::json::waveform::WirePosition>,
}

#[cfg(feature = "test-live")]
fn default_schedule(si: f64) -> crate::netlist::Schedule<crate::netlist::Value> {
    crate::netlist::Schedule {
        initial: crate::netlist::Value {
            si: crate::finite::Finite::new(si).expect("finite default"),
        },
        events: Vec::new(),
    }
}

#[cfg(feature = "test-live")]
pub(crate) fn resolve_test_live(
    ctx: crate::netlist::json::ParseCtx<'_>,
    wire: WireTestLive,
) -> Option<TestLive> {
    let pins = crate::netlist::json::resolve_pins(
        ctx.name,
        TestLive::PINS,
        &wire.pins.0,
        ctx.nets,
        ctx.out,
    );
    let distance = match wire.distance {
        Some(wire) => super::resolve_live_input(ctx.part, &DISTANCE, wire, ctx.out),
        None => Some(default_schedule(0.5)),
    };
    let motion = match wire.motion {
        Some(wire) => super::resolve_live_input(ctx.part, &MOTION, wire, ctx.out),
        None => Some(default_schedule(0.0)),
    };
    let angle = match wire.angle {
        Some(wire) => super::resolve_live_input(ctx.part, &ANGLE, wire, ctx.out),
        None => Some(default_schedule(0.0)),
    };
    Some(TestLive {
        pins: pins?,
        inputs: LiveInputs::new(vec![distance?, motion?, angle?]),
    })
}
