//! One bridge of a motor driver, such as half an L298: two half bridges with one enable.
//!
//! Each half bridge has a stage from `vs` to its output and one from its output to `sense`.
//! The inputs pick which are on, and a stage follows its input after the sheet's delay. A stage
//! with a `drop` is bipolar and conducts one way. One without is a MOSFET channel and conducts
//! both ways. Either may have a clamp diode beside it.
//!
//! What it leaves out: the edges' slopes, the die's temperature with its thermal shutdown, and a
//! current limit.

use orbe_model::Time;
use serde::Deserialize;

use crate::diagnostic::{Diagnostic, ValueRule};
use crate::element::{Observed, OwnedCapacitor, OwnedInductor, Update};
use crate::inputs::Band;
use crate::logic::Level;
use crate::mna::{Node, Probe, Stamp, Unknowns};
use crate::name::{Quantity, Ref};
use crate::netlist::json::threshold::{WireThreshold, resolve_any_threshold};
use crate::netlist::json::{
    AMPERE, ParseCtx, PinMap, WireInt, WireRating, WireValue, bounded, resolve_int, resolve_limit,
    resolve_pins, resolve_rating, resolve_value,
};
use crate::netlist::{Conduction, IntValue, Kind, NetId, Rating, Threshold, Value};
use crate::newton::{Side, current_settled};
use crate::ratings::{Ceiling, SupplyMin};
use crate::semiconductor::junction::{KNEE_V, knee, knee_holds, mismatch};
use crate::watch::{Guaranteed, SUPPLY_BOUND_INSIDE_V, Signal, Watch};

/// The stages of a bridge, in the order of [`State::on`]. A stage's other one in its half bridge
/// is its index with the last bit turned.
const SOURCE_1: usize = 0;
const SINK_1: usize = 1;
const SOURCE_2: usize = 2;
const SINK_2: usize = 3;

/// The watches, in order: the logic inputs, then both supplies.
const ENABLE: usize = 0;
const IN1: usize = 1;
const IN2: usize = 2;
const STANDBY: usize = 3;
const VS_ON: usize = 4;
const VCC_ON: usize = 5;

/// The logic inputs, by the order of their watches.
const INPUT_PINS: [usize; 4] = [
    HBridge::ENABLE,
    HBridge::IN1,
    HBridge::IN2,
    HBridge::STANDBY,
];

pub(crate) const SIGNALS: [&str; 4] = ["enable", "in1", "in2", "standby"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct State {
    /// Whether both supplies are up.
    powered: bool,
    /// Whether each stage conducts.
    on: [bool; 4],
    /// When each stage that is to turn does.
    due: [Option<Time>; 4],
    /// The last time it lost a supply. It does not start again at that time, so a supply that
    /// carries it off and not on settles with it off.
    let_go: Option<Time>,
}

pub(crate) const POWER_ON: State = State {
    powered: false,
    on: [false; 4],
    due: [None; 4],
    let_go: None,
};

impl State {
    /// A number for what its stamp reads, under 32. The due times are no part of it.
    pub(crate) fn code(self) -> u64 {
        let on = self.on.iter().enumerate();
        on.fold(u64::from(self.powered), |code, (k, &on)| {
            code | u64::from(on) << (k + 1)
        })
    }

    /// When its next stage turns.
    pub(crate) fn next_due(self) -> Option<Time> {
        self.due.into_iter().flatten().min()
    }
}

/// How the inputs set the outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    /// Each output follows its own input while `enable` and `standby` are high, and both are off
    /// otherwise. The L298 (DS0218) and the L293D (SLRS008D).
    HalfBridges,
    /// `in1` and `in2` give the direction and `enable` is the PWM input. While it is low, and
    /// with both inputs high, both outputs are low, a short brake. With both inputs low, or
    /// `standby` low, both are off. The TB6612FNG's H-SW control function table.
    InInPwm,
}

/// What a logic input with no wire reads, when the sheet says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenInput {
    /// The chip has a pull-down, as the TB6612FNG's 200 kohm.
    Low,
    /// The input's own current runs out of the pin, as a TTL input's does. The L293D, whose
    /// SLRS008D figure 3 has the base of a PNP on the pin.
    High,
}

/// Which stages the inputs ask for, from the levels of its watches.
fn asked(control: Control, levels: &[bool]) -> [bool; 4] {
    let [enable, in1, in2, standby] = [ENABLE, IN1, IN2, STANDBY].map(|k| levels[k]);
    let mut on = [false; 4];
    let outputs = match control {
        Control::HalfBridges => (enable && standby).then_some([in1, in2]),
        Control::InInPwm => (standby && (in1 || in2)).then_some(match (enable, in1, in2) {
            (true, true, false) => [true, false],
            (true, false, true) => [false, true],
            _ => [false, false],
        }),
    };
    if let Some([out1, out2]) = outputs {
        on[SOURCE_1] = out1;
        on[SINK_1] = !out1;
        on[SOURCE_2] = out2;
        on[SINK_2] = !out2;
    }
    on
}

/// The next state from its watches just before and just after `at`. `None` is the operating
/// point, where every delay has passed.
///
/// A stage that is asked for turns on after its delay, and one that is not turns off after its
/// own. An input that comes back before then leaves the stage as it was. The delays from
/// `enable` count when it or `standby` moved, or the supply came up. A stage waits for the other
/// one of its half bridge to turn off: assumed, since the sheets give a dead time or delays that
/// leave one. A bridge that loses a supply is off at once.
pub(crate) fn react(
    bridge: &HBridge,
    state: State,
    at: Option<Time>,
    before: &[bool],
    after: &[bool],
) -> State {
    let now = at.unwrap_or(Time::ZERO);
    if !(after[VS_ON] && after[VCC_ON]) || !state.powered && state.let_go == Some(now) {
        return State {
            let_go: if state.powered {
                Some(now)
            } else {
                state.let_go
            },
            ..POWER_ON
        };
    }
    let moved = |k: usize| before[k] != after[k];
    let delays = if !state.powered || moved(ENABLE) || moved(STANDBY) {
        &bridge.enable_delays
    } else {
        &bridge.input_delays
    };
    let State {
        mut on, mut due, ..
    } = state;
    for (k, asked) in asked(bridge.control, after).into_iter().enumerate() {
        due[k] = if asked == on[k] {
            None
        } else {
            due[k].or(Some(match at {
                Some(at) => Time::from_ps(at.as_ps().saturating_add(delays.of(k, asked))),
                None => now,
            }))
        };
    }
    let passed = |due: Option<Time>| due.is_some_and(|due| due <= now);
    for k in 0..4 {
        if on[k] && passed(due[k]) {
            (on[k], due[k]) = (false, None);
        }
    }
    for k in 0..4 {
        if !on[k] && passed(due[k]) {
            match on[k ^ 1] {
                true => due[k] = due[k ^ 1],
                false => (on[k], due[k]) = (true, None),
            }
        }
    }
    State {
        powered: true,
        on,
        due,
        let_go: state.let_go,
    }
}

/// Each logic input's level, as its watch reads it.
pub(crate) fn levels(watched: &[bool]) -> [Level; 4] {
    [ENABLE, IN1, IN2, STANDBY].map(|k| Level::from_bool(watched[k]))
}

pub(crate) fn watches(bridge: &HBridge) -> Vec<Watch> {
    let [vs, vcc, gnd] = [HBridge::VS, HBridge::VCC, HBridge::GND].map(|k| bridge.pins[k]);
    // Volts over ground, or a fraction of the supply. A rising form sits just inside its level,
    // so an input exactly at it reads as at it.
    let form = |net: NetId, level: f64, inside: f64| {
        let share = if bridge.threshold_in_volts {
            0.0
        } else {
            level
        };
        Signal {
            terms: vec![
                (Node::from(net), 1.0),
                (Node::from(vcc), -share),
                (Node::from(gnd), share - 1.0),
            ],
            offset: if bridge.threshold_in_volts {
                level - inside
            } else {
                -inside
            },
        }
    };
    let forms = |net: NetId, low: f64, high: f64| {
        (form(net, high, SUPPLY_BOUND_INSIDE_V), form(net, low, 0.0))
    };
    let supply = |net: NetId, supply: &Supply| {
        Watch::supply(net, gnd, supply.min.si.get(), supply.release.si.get())
    };
    let vcc_on = supply(vcc, &bridge.vcc);
    let threshold = &bridge.input_threshold;
    let mut watches: Vec<Watch> = INPUT_PINS
        .into_iter()
        .map(|pin| {
            let net = bridge.pins[pin];
            let (rise, fall) = forms(net, threshold.fall(), threshold.rise());
            Watch {
                rise,
                fall,
                gate: Some(vec![vcc_on.fall.clone()]),
                guaranteed: Guaranteed::of(threshold, net, |low, high| forms(net, low, high)),
            }
        })
        .collect();
    watches.push(supply(vs, &bridge.vs));
    watches.push(vcc_on);
    debug_assert_eq!((watches.len(), VS_ON, VCC_ON), (6, 4, 5));
    watches
}

/// One bridge of a motor driver. Pins `vs` the motor's supply, `vcc` the logic's, `gnd`,
/// `enable`, `in1`, `in2`, `standby`, `out1`, `out2`, and `sense`, which the sink stages return
/// to. A part with no standby pin has `standby` on the net of `enable`.
///
/// While both supplies are up, `control` says which stages the inputs turn on, and `input_delays`
/// and `enable_delays` say how long each takes. A half bridge that is off, low or high takes its
/// own current from each supply. Below a supply's `min` the bridge does not start, and below its
/// `release` it lets go: its outputs drive nothing, and it draws a current that falls to nothing
/// with the supply.
#[derive(Clone, Debug, PartialEq)]
pub struct HBridge {
    pub pins: [NetId; 10],
    pub control: Control,
    /// From `vs` to an output.
    pub source: Stage,
    /// From an output to `sense`.
    pub sink: Stage,
    /// Each output's two diodes, from `sense` to it and from it to `vs`. `None` on a part that
    /// has none, such as an L298.
    pub clamps: Option<Clamp>,
    pub input_threshold: Threshold,
    /// Whether `input_threshold` is in volts over `gnd`, not in fractions of `vcc`.
    pub threshold_in_volts: bool,
    /// Ohm, greater than 0. From each logic input to `gnd`, or to `vcc` when an open one is high.
    pub input_resistance: Value,
    /// `None` when the sheet does not say. Only a pull-down holds a net with nothing else on it.
    pub open_input: Option<OpenInput>,
    pub input_delays: Delays,
    pub enable_delays: Delays,
    pub vs: Supply,
    pub vcc: Supply,
    pub ratings: Ratings,
}

/// One output transistor while it is on.
#[derive(Clone, Debug, PartialEq)]
pub struct Stage {
    /// Volt, greater than 0. A bipolar stage passes nothing back, and drops this much plus its
    /// resistance's share. `None` for a MOSFET, which is its resistance either way.
    pub drop: Option<Value>,
    /// Ohm, greater than 0.
    pub resistance: Value,
}

/// A clamp or body diode, by its line past the drop.
#[derive(Clone, Debug, PartialEq)]
pub struct Clamp {
    /// Volt, greater than 0.
    pub drop: Value,
    /// Ohm, greater than 0.
    pub resistance: Value,
}

/// Picoseconds from an input's threshold to each stage turning.
#[derive(Clone, Debug, PartialEq)]
pub struct Delays {
    pub source_on: IntValue,
    pub source_off: IntValue,
    pub sink_on: IntValue,
    pub sink_off: IntValue,
}

impl Delays {
    fn of(&self, stage: usize, on: bool) -> u64 {
        match (stage & 1 == SOURCE_1, on) {
            (true, true) => &self.source_on,
            (true, false) => &self.source_off,
            (false, true) => &self.sink_on,
            (false, false) => &self.sink_off,
        }
        .value
    }
}

/// One supply pin's levels over `gnd` and what a half bridge draws from it.
#[derive(Clone, Debug, PartialEq)]
pub struct Supply {
    /// Volt, greater than 0. The least operating supply, where the bridge starts.
    pub min: Value,
    /// Volt, greater than 0, at most `min`. Below it the bridge lets go.
    pub release: Value,
    /// Volt. The most operating supply. `None` when the part states none under its absolute one.
    pub max: Option<Value>,
    /// Ampere, at least 0, of one half bridge while it is off, low and high.
    pub off_current: Value,
    pub low_current: Value,
    pub high_current: Value,
}

/// Each is `None` when the part leaves it unrated.
#[derive(Clone, Debug, PartialEq)]
pub struct Ratings {
    /// Ampere through `out1`, and through `out2`.
    pub output_current: Option<Rating>,
    /// Watt the bridge turns to heat.
    pub power: Option<Rating>,
    /// Volt. The most `vs` may sit over `gnd`.
    pub vs_voltage: Option<Value>,
    /// Volt. The most `vcc` may sit over `gnd`.
    pub vcc_voltage: Option<Value>,
    /// Volt. The most a logic input may sit over `gnd`.
    pub input_voltage: Option<Value>,
    /// Volt. How far a logic input may sit under `gnd`.
    pub input_below_gnd: Option<Value>,
    /// Volt. How far an output may sit over `vs`, and under `gnd`.
    pub output_margin: Option<Value>,
    /// Volt. The most `sense` may sit over `gnd`.
    pub sense_voltage: Option<Value>,
    /// Volt. How far `sense` may sit under `gnd`.
    pub sense_below_gnd: Option<Value>,
}

/// A pin's rated window: its name, its net, the supply `above` may be over, and the bounds.
pub(crate) struct Rated {
    pub(crate) pin: &'static str,
    pub(crate) net: NetId,
    pub(crate) supply: NetId,
    pub(crate) below: Option<f64>,
    pub(crate) above: Option<Ceiling>,
}

/// The straight part of a law: a conductance and the current at 0 V.
#[derive(Clone, Copy)]
struct Line {
    siemens: f64,
    amps: f64,
}

impl HBridge {
    pub const PINS: [&'static str; 10] = [
        "vs", "vcc", "gnd", "enable", "in1", "in2", "standby", "out1", "out2", "sense",
    ];
    pub const VS: usize = 0;
    pub const VCC: usize = 1;
    pub const GND: usize = 2;
    pub const ENABLE: usize = 3;
    pub const IN1: usize = 4;
    pub const IN2: usize = 5;
    pub const STANDBY: usize = 6;
    pub const OUT1: usize = 7;
    pub const OUT2: usize = 8;
    pub const SENSE: usize = 9;

    /// Its output pins.
    pub(crate) const OUTPUTS: [usize; 2] = [HBridge::OUT1, HBridge::OUT2];

    /// The pins each stage goes between, by its index, with its diode the other way.
    const ENDS: [[usize; 2]; 4] = [
        [HBridge::VS, HBridge::OUT1],
        [HBridge::OUT1, HBridge::SENSE],
        [HBridge::VS, HBridge::OUT2],
        [HBridge::OUT2, HBridge::SENSE],
    ];

    fn stage(&self, k: usize) -> &Stage {
        match k & 1 == SOURCE_1 {
            true => &self.source,
            false => &self.sink,
        }
    }

    /// How far past the foot of its knee stage `k` is with `volts` across it, when it is bipolar
    /// and on. The foot sits half a knee under the drop, so the line past it is the drop plus the
    /// resistance.
    fn past(&self, k: usize, on: bool, volts: f64) -> Option<f64> {
        let drop = self.stage(k).drop.as_ref().filter(|_| on)?.si.get();
        Some(volts - foot(drop))
    }

    /// The same of its diode, which conducts the other way.
    fn clamp_past(&self, volts: f64) -> Option<f64> {
        Some(-volts - foot(self.clamps.as_ref()?.drop.si.get()))
    }

    /// What stage `k` and its diode pass at `volts` across them, linearised there.
    fn line(&self, k: usize, on: bool, volts: f64) -> Line {
        let (mut amps, mut siemens) = (0.0, 0.0);
        let slope = 1.0 / self.stage(k).resistance.si.get();
        if let Some(past) = self.past(k, on, volts) {
            (amps, siemens) = knee(past, slope);
        } else if on {
            (amps, siemens) = (slope * volts, slope);
        }
        if let (Some(past), Some(clamp)) = (self.clamp_past(volts), &self.clamps) {
            let (back, slope) = knee(past, 1.0 / clamp.resistance.si.get());
            amps -= back;
            siemens += slope;
        }
        Line {
            siemens,
            amps: amps - siemens * volts,
        }
    }

    /// Whether a solve that took stage `k` at `before` still holds at `after`.
    fn holds(&self, k: usize, on: bool, before: f64, after: f64) -> bool {
        let held = |past: [Option<f64>; 2]| match past {
            [Some(was), Some(is)] => knee_holds(was, is),
            _ => true,
        };
        held([before, after].map(|volts| self.past(k, on, volts)))
            && held([before, after].map(|volts| self.clamp_past(volts)))
    }

    /// The ampere it draws from `vs` and from `vcc` for itself in `state`, as a fixed current, or
    /// as siemens while it is off for want of a supply.
    fn own_draw(&self, state: &State) -> [Line; 2] {
        [&self.vs, &self.vcc].map(|supply| {
            if !state.powered {
                return Line {
                    siemens: 2.0 * supply.off_current.si.get() / supply.min.si.get(),
                    amps: 0.0,
                };
            }
            let halves = [[SOURCE_1, SINK_1], [SOURCE_2, SINK_2]].map(|[source, sink]| {
                match (state.on[source], state.on[sink]) {
                    (true, _) => &supply.high_current,
                    (_, true) => &supply.low_current,
                    _ => &supply.off_current,
                }
                .si
                .get()
            });
            Line {
                siemens: 0.0,
                amps: halves.iter().sum(),
            }
        })
    }

    /// The logic inputs that load their nets. A `standby` on the net of `enable` is no pin.
    fn loading(&self) -> impl Iterator<Item = usize> + '_ {
        let same = self.pins[HBridge::STANDBY] == self.pins[HBridge::ENABLE];
        (INPUT_PINS.into_iter()).filter(move |&pin| pin != HBridge::STANDBY || !same)
    }

    /// The pin each logic input's resistance goes to.
    fn input_rail(&self) -> usize {
        match self.open_input {
            Some(OpenInput::High) => HBridge::VCC,
            Some(OpenInput::Low) | None => HBridge::GND,
        }
    }

    /// The ampere out of `out1` or `out2` in `state`, with each pin of the bridge at `volts`.
    pub(crate) fn output_current(
        &self,
        state: &State,
        k: usize,
        volts: impl Fn(usize) -> f64,
    ) -> f64 {
        let through = |stage: usize| {
            let [from, to] = HBridge::ENDS[stage];
            let across = volts(from) - volts(to);
            let line = self.line(stage, state.on[stage], across);
            line.siemens * across + line.amps
        };
        through(2 * k) - through(2 * k + 1)
    }

    /// The watt it turns to heat in `state`, with each pin at `volts`.
    fn heat(&self, state: &State, volts: impl Fn(usize) -> f64) -> f64 {
        let watt = |from: usize, to: usize, line: Line| {
            let across = volts(from) - volts(to);
            across * (line.siemens * across + line.amps)
        };
        let stages = (0..4).map(|k| {
            let [from, to] = HBridge::ENDS[k];
            watt(from, to, self.line(k, state.on[k], volts(from) - volts(to)))
        });
        let [vs, vcc] = self.own_draw(state);
        let siemens = 1.0 / self.input_resistance.si.get();
        let inputs = (self.loading()).map(|pin| {
            let line = Line { siemens, amps: 0.0 };
            watt(pin, self.input_rail(), line)
        });
        stages.sum::<f64>()
            + watt(HBridge::VS, HBridge::GND, vs)
            + watt(HBridge::VCC, HBridge::GND, vcc)
            + inputs.sum::<f64>()
    }

    /// Its supply pins, each by index with its levels.
    pub(crate) fn supplies(&self) -> [(usize, &Supply); 2] {
        [(HBridge::VS, &self.vs), (HBridge::VCC, &self.vcc)]
    }

    /// The least operating voltage of each supply.
    pub(crate) fn supply_mins(&self) -> Vec<SupplyMin> {
        (self.supplies().into_iter())
            .map(|(pin, supply)| SupplyMin {
                pin: HBridge::PINS[pin],
                net: self.pins[pin],
                gnd: self.pins[HBridge::GND],
                min: supply.min.si.get(),
                clock_hz: None,
            })
            .collect()
    }

    /// Each logic input whose threshold gives where a typical part switches.
    pub(crate) fn input_bands(&self) -> Vec<Band> {
        let mut bands = Band::of(
            INPUT_PINS.map(|pin| (HBridge::PINS[pin], self.pins[pin])),
            self.pins[HBridge::VCC],
            self.pins[HBridge::GND],
            &self.input_threshold,
            self.threshold_in_volts,
        );
        let loading: Vec<&str> = self.loading().map(|pin| HBridge::PINS[pin]).collect();
        bands.retain(|band| loading.contains(&band.pin));
        bands
    }

    /// The window each rated pin has.
    pub(crate) fn windows(&self) -> Vec<Rated> {
        let volts = |value: &Option<Value>| value.as_ref().map(|value| value.si.get());
        let fixed = |value: &Option<Value>| volts(value).map(Ceiling::Fixed);
        let ratings = &self.ratings;
        let margin = volts(&ratings.output_margin);
        let input = (
            volts(&ratings.input_below_gnd),
            fixed(&ratings.input_voltage),
        );
        let out = (margin, margin.map(Ceiling::OverSupply));
        let sense = (
            volts(&ratings.sense_below_gnd),
            fixed(&ratings.sense_voltage),
        );
        let mut rated = vec![
            (HBridge::VS, (None, fixed(&ratings.vs_voltage))),
            (HBridge::VCC, (None, fixed(&ratings.vcc_voltage))),
            (HBridge::OUT1, out),
            (HBridge::OUT2, out),
            (HBridge::SENSE, sense),
        ];
        rated.extend(self.loading().map(|pin| (pin, input)));
        (rated.into_iter())
            .filter(|(_, (below, above))| below.is_some() || above.is_some())
            .map(|(pin, (below, above))| Rated {
                pin: HBridge::PINS[pin],
                net: self.pins[pin],
                supply: self.pins[HBridge::VS],
                below,
                above,
            })
            .collect()
    }
}

/// Where the knee of a one-way law with this drop starts.
fn foot(drop: f64) -> f64 {
    drop - (KNEE_V / 2.0).min(drop / 2.0)
}

pub(crate) fn stamp(bridge: &HBridge, state: &State, stamp: &mut Stamp<'_>) {
    let pin = |k: usize| bridge.pins[k];
    for k in 0..4 {
        let line = bridge.line(k, state.on[k], stamp.junction(k));
        let [from, to] = HBridge::ENDS[k].map(pin);
        if line.siemens > 0.0 {
            stamp.conductance(from, to, line.siemens);
            stamp.current(from, to, line.amps);
        }
    }
    let (gnd, scale) = (pin(HBridge::GND), stamp.conditions.source_scale);
    let own = [HBridge::VS, HBridge::VCC].map(pin);
    for (net, line) in own.into_iter().zip(bridge.own_draw(state)) {
        stamp.conductance(net, gnd, line.siemens);
        stamp.current(net, gnd, line.amps * scale);
    }
    let input = 1.0 / bridge.input_resistance.si.get();
    for k in bridge.loading() {
        stamp.conductance(pin(k), pin(bridge.input_rail()), input);
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireHBridge {
    pub(crate) name: String,
    pins: PinMap,
    control: Control,
    source: WireStage,
    sink: WireStage,
    #[serde(default)]
    clamps: Option<WireClamp>,
    input_threshold: WireThreshold,
    input_resistance: WireValue,
    #[serde(default)]
    open_input: Option<OpenInput>,
    input_delays: WireDelays,
    enable_delays: WireDelays,
    vs: WireSupply,
    vcc: WireSupply,
    #[serde(default)]
    ratings: WireRatings,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireStage {
    #[serde(default)]
    drop: Option<WireValue>,
    resistance: WireValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireClamp {
    drop: WireValue,
    resistance: WireValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireDelays {
    source_on: WireInt<u64>,
    source_off: WireInt<u64>,
    sink_on: WireInt<u64>,
    sink_off: WireInt<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireSupply {
    min: WireValue,
    release: WireValue,
    #[serde(default)]
    max: Option<WireValue>,
    off_current: WireValue,
    low_current: WireValue,
    high_current: WireValue,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct WireRatings {
    output_current: Option<WireRating>,
    power: Option<WireRating>,
    vs_voltage: Option<WireValue>,
    vcc_voltage: Option<WireValue>,
    input_voltage: Option<WireValue>,
    input_below_gnd: Option<WireValue>,
    output_margin: Option<WireValue>,
    sense_voltage: Option<WireValue>,
    sense_below_gnd: Option<WireValue>,
}

fn resolve_stage(
    part: &Ref,
    [drop, resistance]: [&'static str; 2],
    wire: WireStage,
    out: &mut Vec<Diagnostic>,
) -> Option<Stage> {
    let drop = resolve_limit(part, drop, "V", wire.drop, out);
    let resistance = resolve_value(part, resistance, "ohm", true, wire.resistance, out);
    Some(Stage {
        drop: drop?,
        resistance: resistance?,
    })
}

fn resolve_delays(
    part: &Ref,
    field: &str,
    wire: WireDelays,
    out: &mut Vec<Diagnostic>,
) -> Option<Delays> {
    let mut ps = |name: &str, value| resolve_int(part, format!("{field}.{name}"), "ps", value, out);
    let source_on = ps("source_on", wire.source_on);
    let source_off = ps("source_off", wire.source_off);
    let sink_on = ps("sink_on", wire.sink_on);
    let sink_off = ps("sink_off", wire.sink_off);
    Some(Delays {
        source_on: source_on?,
        source_off: source_off?,
        sink_on: sink_on?,
        sink_off: sink_off?,
    })
}

fn resolve_supply(
    part: &Ref,
    pin: &str,
    wire: WireSupply,
    out: &mut Vec<Diagnostic>,
) -> Option<Supply> {
    let field = |name: &str| format!("{pin}.{name}");
    let mut volts = |name: &str, value| resolve_value(part, field(name), "V", true, value, out);
    let min = volts("min", wire.min);
    let release = volts("release", wire.release);
    let max = match wire.max {
        None => Some(None),
        Some(max) => volts("max", max).map(Some),
    };
    let mut draw = |name: &str, value| {
        let below = |amps: f64| (amps < 0.0).then_some(ValueRule::NonNegative);
        bounded(part, field(name), AMPERE, value, below, out)
    };
    let off_current = draw("off_current", wire.off_current);
    let low_current = draw("low_current", wire.low_current);
    let high_current = draw("high_current", wire.high_current);
    let (min, release) = (min?, release?);
    if release.si.get() > min.si.get() {
        out.push(Diagnostic::NetlistValue {
            part: part.clone(),
            field: field("release").into(),
            value: release.si.get(),
            rule: ValueRule::AboveHigh,
        });
        return None;
    }
    Some(Supply {
        min,
        release,
        max: max?,
        off_current: off_current?,
        low_current: low_current?,
        high_current: high_current?,
    })
}

fn resolve_ratings(part: &Ref, wire: WireRatings, out: &mut Vec<Diagnostic>) -> Option<Ratings> {
    let current = "ratings.output_current";
    let output_current = resolve_rating(part, current, AMPERE, wire.output_current, out);
    let power = resolve_rating(part, "ratings.power", "W", wire.power, out);
    let mut volts = |field: &'static str, value| resolve_limit(part, field, "V", value, out);
    let vs_voltage = volts("ratings.vs_voltage", wire.vs_voltage);
    let vcc_voltage = volts("ratings.vcc_voltage", wire.vcc_voltage);
    let input_voltage = volts("ratings.input_voltage", wire.input_voltage);
    let input_below_gnd = volts("ratings.input_below_gnd", wire.input_below_gnd);
    let output_margin = volts("ratings.output_margin", wire.output_margin);
    let sense_voltage = volts("ratings.sense_voltage", wire.sense_voltage);
    let sense_below_gnd = volts("ratings.sense_below_gnd", wire.sense_below_gnd);
    Some(Ratings {
        output_current: output_current?,
        power: power?,
        vs_voltage: vs_voltage?,
        vcc_voltage: vcc_voltage?,
        input_voltage: input_voltage?,
        input_below_gnd: input_below_gnd?,
        output_margin: output_margin?,
        sense_voltage: sense_voltage?,
        sense_below_gnd: sense_below_gnd?,
    })
}

pub(crate) fn resolve_h_bridge(ctx: ParseCtx<'_>, wire: WireHBridge) -> Option<HBridge> {
    let ParseCtx {
        name,
        part,
        nets,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, HBridge::PINS, &wire.pins.0, nets, out);
    let source = resolve_stage(part, ["source.drop", "source.resistance"], wire.source, out);
    let sink = resolve_stage(part, ["sink.drop", "sink.resistance"], wire.sink, out);
    let clamps = match wire.clamps {
        None => Some(None),
        Some(clamp) => {
            let drop = resolve_value(part, "clamps.drop", "V", true, clamp.drop, out);
            let ohm = resolve_value(
                part,
                "clamps.resistance",
                "ohm",
                true,
                clamp.resistance,
                out,
            );
            drop.zip(ohm)
                .map(|(drop, resistance)| Some(Clamp { drop, resistance }))
        }
    };
    let threshold = resolve_any_threshold(
        part,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        out,
    );
    let ohm = wire.input_resistance;
    let input_resistance = resolve_value(part, "input_resistance", "ohm", true, ohm, out);
    let input_delays = resolve_delays(part, "input_delays", wire.input_delays, out);
    let enable_delays = resolve_delays(part, "enable_delays", wire.enable_delays, out);
    let vs = resolve_supply(part, "vs", wire.vs, out);
    let vcc = resolve_supply(part, "vcc", wire.vcc, out);
    let ratings = resolve_ratings(part, wire.ratings, out);
    let (input_threshold, threshold_in_volts) = threshold?;
    Some(HBridge {
        pins: pins?,
        control: wire.control,
        source: source?,
        sink: sink?,
        clamps: clamps?,
        input_threshold,
        threshold_in_volts,
        input_resistance: input_resistance?,
        open_input: wire.open_input,
        input_delays: input_delays?,
        enable_delays: enable_delays?,
        vs: vs?,
        vcc: vcc?,
        ratings: ratings?,
    })
}

fn state(probe: &Probe<'_>) -> State {
    match probe.chip() {
        crate::chip::State::HBridge(state) => *state,
        other => unreachable!("a bridge's state is its own kind's, not {other:?}"),
    }
}

impl Kind for HBridge {
    fn pins(&self) -> &[NetId] {
        &self.pins
    }
    /// A slot for the voltage across each stage.
    fn unknowns(&self) -> Unknowns {
        Unknowns {
            junctions: 4,
            ..Unknowns::default()
        }
    }
    fn charges(&self) -> Vec<OwnedCapacitor> {
        Vec::new()
    }
    fn inductors(&self) -> Vec<OwnedInductor> {
        Vec::new()
    }
    #[inline]
    fn stamp(&self, stamp: &mut Stamp<'_>) {
        crate::chip::stamp(crate::chip::Passive::HBridge(self), *stamp.chip(), stamp);
    }
    fn reads_iterate(&self) -> bool {
        true
    }
    fn initial(&self, out: &mut [f64]) {
        out.fill(0.0);
    }
    fn update(&self, probe: &Probe<'_>, prior: &[f64], next: &mut [f64]) -> Update {
        let state = state(probe);
        let (mut limited, mut worst) = (false, 0.0f64);
        for (k, ends) in HBridge::ENDS.iter().enumerate() {
            let [from, to] = ends.map(|pin| probe.v(self.pins[pin]));
            let volts = from - to;
            next[k] = volts;
            let amps = |at: f64| {
                let line = self.line(k, state.on[k], at);
                line.siemens * volts + line.amps
            };
            limited |= !self.holds(k, state.on[k], prior[k], volts);
            worst = worst.max(mismatch(amps(prior[k]), amps(volts)));
        }
        Update::whole(limited, worst)
    }
    fn linearise(&self, probe: &Probe<'_>, _prior: &[f64], next: &mut [f64]) {
        for (k, ends) in HBridge::ENDS.iter().enumerate() {
            let [from, to] = ends.map(|pin| probe.v(self.pins[pin]));
            next[k] = from - to;
        }
    }
    /// A stage off its knee stamps the same line wherever it is.
    fn stamp_settled(
        &self,
        _before: &Probe<'_>,
        after: &Probe<'_>,
        prior: &[f64],
        next: &[f64],
    ) -> bool {
        let state = state(after);
        (0..4).all(|k| {
            let [was, is] = [prior[k], next[k]].map(|volts| self.line(k, state.on[k], volts));
            was.siemens == is.siemens && current_settled(was.amps, is.amps)
        })
    }
    /// An input joins ground only through a pull-down. The input current of a part without one
    /// holds no level against noise.
    fn dc_paths(&self) -> &'static [(usize, usize)] {
        const PATHS: [(usize, usize); 10] = [
            (HBridge::VS, HBridge::OUT1),
            (HBridge::OUT1, HBridge::SENSE),
            (HBridge::VS, HBridge::OUT2),
            (HBridge::OUT2, HBridge::SENSE),
            (HBridge::VS, HBridge::GND),
            (HBridge::VCC, HBridge::GND),
            (HBridge::ENABLE, HBridge::GND),
            (HBridge::IN1, HBridge::GND),
            (HBridge::IN2, HBridge::GND),
            (HBridge::STANDBY, HBridge::GND),
        ];
        match self.open_input {
            Some(OpenInput::Low) => &PATHS,
            Some(OpenInput::High) | None => PATHS.split_at(6).0,
        }
    }
    /// The heat in it.
    fn quantities(&self) -> &'static [Quantity] {
        &[Quantity::P]
    }
    fn ratings(&self) -> (Option<(Quantity, &Rating)>, Option<&Rating>) {
        (None, self.ratings.power.as_ref())
    }
    fn observe(&self, probe: &Probe<'_>, _at: Time, _side: Side) -> Option<Observed> {
        let heat = self.heat(&state(probe), |pin| probe.v(self.pins[pin]));
        Some(Observed::values([heat], 1))
    }
    fn conduction(&self) -> Conduction {
        Conduction::Other
    }
}
