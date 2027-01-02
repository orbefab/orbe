use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::num::NonZeroU64;
use std::sync::Arc;

use orbe_model::{Drive, Time};

use crate::active::{self, Actives, Output, Stage};
use crate::netlist::{
    Average, Basis, Contact, Model, NetId, Netlist, PartId, Rating, RatingKind, Waveform,
};
use crate::semiconductor::{Bjt, Mosfet, Nmos, Npn, Pmos, Pnp};

use crate::chip::{
    self, HBridge, Relay,
    op_amp::InputsInRange,
    regulator::{
        LIMIT_HOLD_PS, LIMIT_KNEE_FRACTION, LIMIT_SAG_FRACTION, MIN_CHARGE_RATE, STALL_PS,
        limit_drop,
    },
};
use crate::curve::{Bend, Curve, KEPT};
use crate::diagnostic::{
    CurrentLimitExcursion, Diagnostic, Excursion, ReversedExcursion, SupplyExcursion, SupplyLoad,
    VoltageExcursion, VoltageLimit, exceeds_rounded, significant,
};
use crate::finite::Finite;
use crate::name::{Name, Quantity, Ref};
use crate::near::{Approach, Limit, Near, Reading};
use crate::newton::Side;
use crate::package_diode::{self, HARMLESS_C};
use crate::passive::voltage_source::supply_load;
use crate::passive::{ChangeoverSwitch, DRIVE_REST_PS};

use crate::observe::Columns;
use crate::topology::{Inflow, Inlet, scene_part};

mod lifted;
pub(crate) mod locate;
mod temperature;

pub(crate) use locate::StepRows;
use locate::{Flips, first_of, rounded_up};

/// Every rated quantity of a netlist, checked against each accepted row.
///
/// It reads the observed row, so a part's rating is checked against the number the run
/// writes. A chip's pin ratings read the row's net voltages and the drive its core and its
/// supply gate had in force for that row, and work out each pin's current the way
/// `active::stamp` stamps it.
///
/// Each current or power rating carries its datasheet's basis. A peak rating is checked on
/// each sample. A sustained rating bounds the heat a held value makes, so it is checked on a
/// first-order filter of the samples with the rating's time constant: of their squares for
/// [`Average::Rms`], read back as the root, and of their magnitudes for [`Average::Mean`]. A
/// pulse much shorter than the time constant counts by its share of it, a PWM load counts by
/// its period's average once the filter has settled, and a load held over the rating crosses
/// it within a few time constants. A rating with no basis takes its kind's: a power rating and
/// a supply source's current are sustained, with [`DEFAULT_TAU_PS`], RMS for the current and
/// mean for the power, and every other current rating is a peak. A chip pin's and a chip
/// supply's current are sustained RMS with that time constant unless the part says otherwise.
///
/// A sustained rating may also carry its sheet's peak limit, such as a diode's surge current or
/// an LED's pulsed forward current. That limit is a second watch on the same quantity, a peak
/// rating, so a sample over it warns at once while the filter still bounds the heat.
///
/// Each filter starts at zero, as a cold part does. The t = 0 solve holds each capacitor at its
/// `initial` voltage, and one held against a source there draws whatever its hold takes, which
/// is no current the circuit carries, so it is never a sample. The first accepted step is the
/// first sample. The restart solve at an edge holds each capacitor where the step left it, so it
/// reads the currents just after the edge. It lasts no time, so a rating judged on one instant
/// samples it, [`Self::sample_restart`], and one judged on a span does not. A restart where a
/// source jumped across a capacitance is no sample, since its hold carries that charge in 1 fs.
/// Each sample holds until the next, except after an edge, where the next sample holds back to
/// the edge, [`Self::restarted`]. A sustained rating with no
/// peak limit whose last sample is over is over now, [`Self::over_now`], before its filter
/// crosses. One with a peak limit is not: its sheet bounds a pulse by that limit and the filter,
/// so a pulse the sheet allows stays quiet throughout. A diode or zener power rating is never
/// over now: its current peak warns at once past the surge, and the power filter warns when the
/// heat crosses. An LED's power stays over now.
///
/// A rating that turns on an accepted step turned inside it. [`Self::sample_in`] finds the
/// picosecond in rows solved inside the step, or in a filter's closed form, so a finding's first
/// time and its time over do not depend on the steps the solver took.
#[derive(Clone)]
pub(crate) struct Ratings {
    timing: Timing,
    watches: Vec<Watch>,
    windows: Vec<Window>,
    /// The window of each pin's rated maximum, which [`Self::passed_highs`] looks up.
    rated: Arc<BTreeMap<Ref, usize>>,
    /// Each window a reversed supply may explain, with that supply's own.
    behind: Vec<Behind>,
    /// Each module's own rail, which pull-ups may lift past its windows.
    lifted: Vec<lifted::Lifted>,
    supplies: Vec<SupplyWatch>,
    limits: Vec<RegulatorLimit>,
    /// A resistor's operating voltage, checked on the peak of a drive that leaves zero.
    drives: Vec<CoilDrive>,
    /// A powered analog part's maximum operating supply voltage.
    supply_ceilings: Vec<SupplyCeiling>,
    chips: Vec<Gauge>,
    contacts: Vec<Pair>,
    /// Each part's operating temperature, read against the world's schedule rather than a row.
    temperatures: Vec<temperature::TemperatureWatch>,
    /// Current sums leaving each chipless polarized module's supply pin, read through `Flow`.
    module_sums: Arc<[Vec<crate::flow::Entering>]>,
    last: Option<Time>,
    /// The last sample was the restart at an edge, so the next sample holds back to it.
    restarted: bool,
    /// That restart's row gave each filter its input just after the edge.
    resumed: bool,
    /// The samples before the last one, which a filter's average over a step reads.
    curve: Curve,
    /// The filters' decays over the span to the sample being taken.
    decays: Decays,
}

/// Each filter's [`Decay`] over a span, worked out once per span and time constant. Sustained
/// ratings mostly share `DEFAULT_TAU_PS`, and every filter takes each sample over the same span,
/// so one sample's filters share a few.
#[derive(Clone, Default)]
struct Decays {
    /// The span in ps, the time constant's bits, and the decay.
    known: Vec<(i64, u64, Decay)>,
}

/// What a first-order filter keeps of its level over a span of `u` time constants.
#[derive(Clone, Copy)]
struct Decay {
    /// `exp(-u)`.
    kept: f64,
    /// The average of `exp(-t)` over 0 to `u`.
    mean: f64,
}

impl Decay {
    fn over(u: f64) -> Decay {
        let kept = libm::exp(-u);
        // `1 - kept` loses its digits on a short span, so there the average is its series, which
        // leaves out 1e-14 at most.
        let mean = if u < 1e-3 {
            1.0 - u / 2.0 * (1.0 - u / 3.0 * (1.0 - u / 4.0))
        } else {
            (1.0 - kept) / u
        };
        Decay { kept, mean }
    }

    /// The level at the end of the span, from `level`, of a filter whose input runs straight from
    /// `from` to `to`.
    fn level(self, level: f64, from: f64, to: f64) -> f64 {
        to + (level - from) * self.kept - (to - from) * self.mean
    }
}

impl Decays {
    fn get(&mut self, span: i64, tau_ps: f64) -> Decay {
        let tau = tau_ps.to_bits();
        if let Some(&(_, _, decay)) = self.known.iter().find(|k| (k.0, k.1) == (span, tau)) {
            return decay;
        }
        let decay = Decay::over(span as f64 / tau_ps);
        self.known.push((span, tau, decay));
        decay
    }
}

/// The time constant of a sustained rating whose netlist names no basis, 10.2 ms: five periods
/// of the slowest PWM an Arduino core makes by default, 490.2 Hz (16 MHz / (2 * 64 * 255),
/// 2.04 ms). A filter that slow reads a steady 490 Hz PWM within a few percent of its period's
/// RMS, and a capacitor's charging pulse through a pin, `I0^2 * tau / 2` of `i^2 * t`, stays
/// well under it.
pub(crate) const DEFAULT_TAU_PS: u64 = 10_200_000_000;

/// The time constant of a `dc_motor`'s operating voltage rating when it names no basis, 250 ms:
/// five periods of a 20 Hz software PWM (50 ms), and far below a small winding's thermal time
/// constant. Brief H-bridge flyback spikes (under 1 ms) stay quiet, while sustained overvoltage
/// or 12 V at half duty on a 6 V motor warns on its RMS heat.
pub(crate) const MOTOR_VOLTAGE_TAU_PS: u64 = 250_000_000_000;

/// The span a sustained rating also averages over to say whether it is over now, 2.04 ms: one
/// period of the 490.2 Hz PWM. A PWM load whose RMS is under the rating stays under it, though
/// each pulse is over, and so does a switching spike of a few hundred nanoseconds. A load held
/// over the rating crosses it within the span, or at once while the run is younger than it.
pub(crate) const RECENT_PS: u64 = 2_040_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Timing {
    /// One sample with no duration. `over_ps` is null.
    Point,
    /// Samples over a run. Each holds until the next.
    Run,
}

/// A supply pin at or below this voltage over ground is treated as unpowered (switched off or
/// disconnected) and stays silent. Anything strictly above it and below `min` is a brown-out
/// and warns `rating.supply_low`.
pub(crate) const SUPPLY_UNPOWERED_V: f64 = 0.1;

/// Volt. The least supply `rating.supply_low` stays quiet at for a part whose minimum is `min`.
/// It rounds both to 3 significant digits, as [`significant`] does, so a rail up to half of the
/// last digit under `min` counts as at it. Such a part starts from here, so every supply it does
/// not start at gives the warning.
pub(crate) fn least_quiet_supply(min: f64) -> f64 {
    debug_assert!(min > 0.0 && min.is_finite(), "a minimum supply is above 0");
    let rounded = significant(min);
    let digit = libm::exp10(libm::log10(rounded).floor() - 2.0);
    rounded - 0.5 * digit
}

/// Minimum picoseconds a low supply voltage must hold continuously to set `rating.supply_low`'s
/// reported voltage (1 us), matching [`LIMIT_HOLD_PS`]. Nanosecond single-clock or switching dips
/// inside a longer low-supply episode do not replace the voltage the rail held.
pub(crate) const SUPPLY_HOLD_PS: u64 = 1_000_000;

/// A probe to sample: its time, the row there, the cores and chip states the row was solved
/// with, active chips, and any currents leaving chipless modules' supply pins.
pub(crate) type Sample<'a> = (
    Time,
    &'a [Finite],
    &'a [active::Core],
    &'a [chip::State],
    Option<&'a Actives>,
    &'a [f64],
);

/// A chip's minimum operating supply voltage on one supply pin over its ground.
pub(crate) struct SupplyMin {
    pub(crate) pin: &'static str,
    pub(crate) net: NetId,
    pub(crate) gnd: NetId,
    /// Volt, greater than 0.
    pub(crate) min: f64,
    /// Clock frequency in Hz when `min` depends on the chip's clock.
    pub(crate) clock_hz: Option<u32>,
}

/// A chip's maximum operating supply voltage on one supply pin over its ground.
pub(crate) struct SupplyMax {
    pub(crate) pin: &'static str,
    pub(crate) net: NetId,
    pub(crate) gnd: NetId,
    /// Volt, greater than 0.
    pub(crate) max: f64,
    /// Optional absolute maximum voltage on the same pin; past it, the pin window warns instead.
    pub(crate) abs_max: Option<f64>,
}

/// Windows over ground for one supply pin and its signal pins.
///
/// The supply window is `-rail_margin` to `supply_voltage` when either is set. Each signal
/// pin is `-rail_margin` to the supply plus `rail_margin`, and only when `rail_margin` is set.
/// `supply_min` is one minimum on the supply pin. There is no current rating.
pub(crate) fn rail_margin_pins(
    vcc: (&'static str, NetId),
    gnd: (&'static str, NetId),
    signals: impl IntoIterator<Item = (&'static str, NetId)>,
    rail_margin: Option<f64>,
    supply_voltage: Option<f64>,
    supply_min: Option<f64>,
) -> PinRatings {
    let mut windows = Vec::new();
    if rail_margin.is_some() || supply_voltage.is_some() {
        windows.push(PinWindow {
            pin: vcc.0,
            net: vcc.1,
            below: rail_margin,
            above: supply_voltage.map(Ceiling::Fixed),
        });
    }
    if let Some(margin) = rail_margin {
        for (pin, net) in signals {
            windows.push(PinWindow {
                pin,
                net,
                below: Some(margin),
                above: Some(Ceiling::OverSupply(margin)),
            });
        }
    }
    let supply_mins = supply_min
        .map(|min| SupplyMin {
            pin: vcc.0,
            net: vcc.1,
            gnd: gnd.1,
            min,
            clock_hz: None,
        })
        .into_iter()
        .collect();
    PinRatings {
        outputs: Vec::new(),
        pin_current: None,
        supply_current: None,
        vcc,
        gnd,
        windows,
        supply_mins,
        supply_max: None,
    }
}

/// A chip's ratings on its package pins, which its adapter builds from its part.
pub(crate) struct PinRatings {
    /// Each output's package pin, in the order of the chip's outputs.
    pub(crate) outputs: Vec<&'static str>,
    pub(crate) pin_current: Option<PinCurrent>,
    /// Ampere, through the supply pin and through the ground pin. Every output draws its high
    /// side, its pull-up and its leakage from the one and sinks its low side and its leakage
    /// into the other, and the chip's own draw passes through both.
    pub(crate) supply_current: Option<Rating>,
    /// The supply pin and its net.
    pub(crate) vcc: (&'static str, NetId),
    /// The ground pin and its net. Every window is over it.
    pub(crate) gnd: (&'static str, NetId),
    pub(crate) windows: Vec<PinWindow>,
    pub(crate) supply_mins: Vec<SupplyMin>,
    pub(crate) supply_max: Option<SupplyMax>,
}

/// Ampere, the most each output may pass.
pub(crate) enum PinCurrent {
    /// Through any one output, either way.
    Each(Rating),
    /// What each output may source and what it may sink, in the order of the outputs. `None`
    /// leaves that way unrated.
    Ways(Vec<[Option<Rating>; 2]>),
}

/// The voltage a pin may take over the chip's ground.
pub(crate) struct PinWindow {
    pub(crate) pin: &'static str,
    pub(crate) net: NetId,
    /// Volt below ground, or `None` for no floor.
    pub(crate) below: Option<f64>,
    pub(crate) above: Option<Ceiling>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Ceiling {
    /// Volt above the chip's supply pin.
    OverSupply(f64),
    /// Volt above the chip's ground.
    Fixed(f64),
}

#[derive(Clone)]
struct Watch {
    kind: RatingKind,
    quantity: Ref,
    read: Read,
    limit: f64,
    /// [`significant`] of `limit`, compared on each sample so the limit is not formatted again.
    limit_rounded: f64,
    basis: Basis,
    characterized: bool,
    /// The voltage column and level of a voltage source that has a `current_limit`.
    source: Option<(usize, Waveform)>,
    /// `Some` for a sustained rating.
    heat: Option<Heat>,
    /// Whether the last reading was over.
    over: bool,
    excursion: Option<Excursion>,
    /// The last sample's own magnitude.
    last: f64,
    /// When the samples that have each been over, through the last one, went over.
    since: Option<Time>,
    flips: Flips,
    near: Approach,
}

/// A sustained rating's readings of the same samples.
#[derive(Clone)]
struct Heat {
    /// The rating's thermal filter. It warns when it crosses.
    filter: Filter,
    /// Over [`RECENT_PS`]. With the last sample over, it says the rating is over now. `None`
    /// when the rating has a peak limit, which bounds a pulse in its place, or on a diode or
    /// zener power rating.
    recent: Option<Recent>,
}

/// What a filter or an average stores of a sample, and how it reads the store back.
fn stored(average: Average, magnitude: f64) -> f64 {
    match average {
        Average::Rms => magnitude * magnitude,
        Average::Mean => magnitude,
    }
}

fn root(average: Average, store: f64) -> f64 {
    let store = store.max(0.0);
    match average {
        Average::Rms => store.sqrt(),
        Average::Mean => store,
    }
}

/// A first-order filter with time constant `tau_ps`, whose input runs straight over the span to
/// each sample, at the slope between the two samples and with the average of the [`Curve`] through
/// them and the ones before. It holds 0 before its first sample, so it starts cold. An input that
/// runs from `x` at a slope `k` moves the level `y` over `t` to `x + k * t - k * tau + (y - x +
/// k * tau) * exp(-t / tau)`, exactly.
#[derive(Clone)]
struct Filter {
    average: Average,
    tau_ps: f64,
    level: f64,
    /// The last sample's time and stored value.
    held: Option<(i64, f64)>,
    /// The stored values at the samples before it, the newest first.
    before: [f64; KEPT],
    /// `held` was read just after an edge, on its restart solve.
    edge: bool,
}

/// A [`Filter`]'s input and level over the span to a sample.
struct Ramp {
    /// ps, the sample before.
    start: i64,
    /// ps, above 0.
    span: u64,
    tau_ps: f64,
    /// The stored input at each end of its line.
    from: f64,
    to: f64,
    /// The level at `start`.
    level: f64,
}

impl Ramp {
    /// The level `t` ps into the span.
    fn at(&self, t: u64) -> f64 {
        let to = self.from + (self.to - self.from) * (t as f64 / self.span as f64);
        Decay::over(t as f64 / self.tau_ps).level(self.level, self.from, to)
    }

    /// The highest level strictly inside the span, and its time, when the level rises from the
    /// start and is falling at the end. The level turns where the input, on its way down, meets it.
    fn crest(&self, end: f64) -> Option<(Time, f64)> {
        if !(self.from > self.level && self.to < end) {
            return None;
        }
        let fall = (self.from - self.to) * self.tau_ps / self.span as f64;
        let t = self.tau_ps * libm::log1p((self.from - self.level) / fall);
        let level = self.from - fall * (t / self.tau_ps);
        let at = self.start as u64 + (libm::round(t) as u64).clamp(1, self.span);
        Some((Time::from_ps(at), level.max(end)))
    }
}

/// The average over the last `length` ps, from the first sample on, the input over the span to each
/// sample that of a [`Filter`].
#[derive(Clone)]
struct Recent {
    average: Average,
    length: i64,
    /// Spans `(from_ps, to_ps, stored)`, `stored` the span's average, oldest first, which tile the
    /// span from the first sample on.
    spans: VecDeque<(i64, i64, f64)>,
    /// `stored * t` over the spans.
    sum: f64,
    /// The last sample's time and stored value.
    held: Option<(i64, f64)>,
    /// The first sample's time.
    origin: Option<i64>,
}

/// Where a watch reads its value.
#[derive(Clone, Copy)]
enum Read {
    /// A column of the row.
    Column(usize),
    /// A regulator's `iout` column, for the current it gives. What flows back into it is no load.
    Given(usize),
    /// Entry `k` of a gauge's currents.
    Gauge { gauge: usize, k: usize },
    /// The current from `com` into contact `k` of the [`Pair`] at index `pair`, or out of output
    /// `k` of a bridge.
    Contact { pair: usize, k: usize },
}

/// The two currents a part's own state decides, which [`Read::Contact`] reads.
#[derive(Clone)]
enum Pair {
    Contacts(Contacts),
    Outputs(Outputs),
}

/// The two outputs of a motor driver's bridge.
#[derive(Clone)]
struct Outputs {
    bridge: Arc<HBridge>,
    /// Its index in a row's chip states.
    slot: usize,
    /// The column of each of its pins.
    pins: [usize; 10],
    state: chip::h_bridge::State,
}

/// The two contacts of a relay or a changeover switch, and which one is closed.
#[derive(Clone)]
struct Contacts {
    part: PartId,
    /// A relay's index in a row's chip states.
    slot: Option<usize>,
    /// The columns of `com` and of each contact, in the order of [`contact_pins`].
    nets: [usize; 3],
    /// Ohm, a closed contact and an open one.
    ohms: [f64; 2],
    /// `None` while both are open.
    closed: Option<usize>,
}

/// The contacts that meet `com` in a relay, `no` and `nc`, or in a changeover switch, `a` and `b`.
fn contact_pins(model: &Model) -> Option<[usize; 2]> {
    match model {
        Model::Relay(_) => Some([Relay::NO, Relay::NC]),
        Model::ChangeoverSwitch(_) => Some([ChangeoverSwitch::A, ChangeoverSwitch::B]),
        _ => None,
    }
}

/// One rated chip's currents, worked out from each row.
#[derive(Clone)]
struct Gauge {
    /// Its index among the circuit's active chips, which is its core's index.
    active: usize,
    /// The index of its supply gate's state in a row's chip states, when it has one.
    gate: Option<usize>,
    /// Shared with every copy, so a copy that reads a row copies only `currents`.
    outputs: Arc<[Pin]>,
    /// The columns of its supply and ground nets and its own draw.
    supply: Option<(usize, usize, active::Supply)>,
    /// The columns of its supply and ground nets for a device's `Draw`.
    draw: Option<(usize, usize)>,
    /// Each output's current out of its pin, then the current into the supply pin, then the
    /// current out of the ground pin, then what each output sources and what it sinks where
    /// those are rated apart. Set by the last sample.
    currents: Vec<f64>,
    /// The outputs alone on their nets, each with its pin current rating in ampere. They have
    /// no watch, since such a pin passes only Newton's residual. A debug build checks that each
    /// stays under its rating.
    alone: Arc<[(usize, f64)]>,
    /// A peak watch reads it, so [`Ratings::sample_restart`] does too.
    instant: bool,
}

/// Below this absolute voltage the coil is between pulses. A peak that then sits outside
/// `[min, max]` is a drive outside its operating voltage.
const DRIVE_QUIET_V: f64 = 0.2;

/// The peak voltage of a sounding drive across a resistor that rates an operating window.
#[derive(Clone)]
struct CoilDrive {
    quantity: Ref,
    column: usize,
    min: f64,
    max: f64,
    /// `max` rounded as [`significant`] rounds it, for [`exceeds_rounded`].
    max_rounded: f64,
    /// Highest `|v|` since the coil was last near zero.
    peak: f64,
    /// The sample before this pulse left zero. `None` while the coil is quiet.
    pulse_from: Option<Time>,
    /// The last sample the coil was driven.
    loud_at: Option<Time>,
    /// The last judged pulse sat outside the window and the drive has not rested since.
    over: bool,
    /// How far `over_ps` has counted. A quiet gap shorter than a rest counts once the next
    /// pulse arrives, so a tone counts both its half-cycles and its rest counts nothing.
    counted_to: Time,
    /// How far past the window the excursion's peak was.
    worst: f64,
    excursion: Option<VoltageExcursion>,
    flips: Flips,
}

/// An output's stage and the columns of its nets.
#[derive(Clone)]
struct Pin {
    pin: usize,
    vcc: usize,
    gnd: usize,
    high: Stage,
    low: Stage,
    pull_up: Option<f64>,
    strong_pull_up: Option<f64>,
    pull_down: Option<f64>,
    leakage: Option<f64>,
}

#[derive(Clone)]
struct SupplyCeiling {
    pin: Ref,
    vs: usize,
    gnd: usize,
    max: f64,
    max_rounded: f64,
    /// Absolute maximum supply ceiling, rounded. When `v` exceeds it, the abs-max `Window` warns
    /// instead so a steady over-voltage does not emit two `rating.voltage` warnings.
    abs_max_rounded: Option<f64>,
    worst: f64,
    over: bool,
    excursion: Option<VoltageExcursion>,
    flips: Flips,
    near: Approach,
}

/// The least current at an operating point, or as a run starts from one, that counts, in ampere.
const DIODE_STEADY_A: f64 = 1e-6;

/// Assumed: how far a supply behind a series diode goes under its ground before it counts as
/// reversed. A transistor that lets go of a module leaves such a supply up to 1.8 V under, and a
/// module wired backwards on the lowest common rail sits at 3.3 V.
const BLOCKED_REVERSED_V: f64 = 2.5;

#[derive(Clone)]
struct Window {
    pin: Ref,
    column: usize,
    vcc: usize,
    gnd: usize,
    below: Option<f64>,
    above: Option<Ceiling>,
    /// How far past the window the excursion's peak was.
    worst: f64,
    over: bool,
    excursion: Option<VoltageExcursion>,
    flips: Flips,
    role: Role,
    /// The floor is printed beside the ceiling and a [`Role::Reversed`] window on the same pin
    /// judges it, so one reversed supply gives one warning.
    floor_elsewhere: bool,
    /// What it reads.
    volts: f64,
    /// When its present spell outside began, or its last one.
    began: Time,
    /// When it was last outside.
    until: Time,
    /// The last sample ended a spell outside.
    ended: bool,
    /// It was once over its ceiling and its ground, or outside while its chip had its supply,
    /// which no reversed supply causes.
    own_fault: bool,
    /// What a clamped pin's ground diode (or a chipless module's supply pin) carries while under
    /// its floor.
    diode: DiodeLoad,
    /// How a dip under the floor is judged for charge.
    clamp: FloorClamp,
    /// A [`Role::Reversed`] window's supply under its ground, whether past its floor or not.
    under: Under,
    /// How long the voltage stays outside before it counts, 0 to count at once.
    hold_ps: u64,
    /// The spell outside not yet held for `hold_ps`.
    spell: Option<Spell>,
    near: WindowNear,
    /// The active chip that may run the pin's line as an I2C bus of records, and whether the line
    /// is `SCL` or `SDA`, 0 or 1. The line then stays high in the solution.
    line: Option<(usize, usize)>,
    /// The solution puts that line outside at the last sample, and it has been low on its edges
    /// since it went there, so it is not outside yet.
    waits: bool,
}

/// A supply's spells under its ground. One starts past the band around 0 V where a supply is off,
/// so before the supply reaches its floor, and holds each pin that the supply takes with it.
#[derive(Clone)]
struct Under {
    now: bool,
    /// When the present spell began, or the last one.
    began: Time,
    /// When the last spell ended.
    until: Time,
    /// The last sample ended a spell.
    ended: bool,
    flips: Flips,
}

/// A window that a supply under its ground takes outside with it, and how far it followed that
/// supply. Each spell outside is judged on its own, so it does not matter how often the supply
/// went under.
#[derive(Clone)]
struct Behind {
    /// The window's index.
    window: usize,
    /// The index of the supply's [`Role::Reversed`] window.
    supply: usize,
    /// How far past its supply the window's own part lets it sit, in volts.
    margin: f64,
    /// The most volts the supply read in its present spell, as a magnitude.
    dip: f64,
    /// The most volts the window read in that spell, as a magnitude.
    most: f64,
    /// The window was once outside while the supply was not under its ground.
    apart: bool,
    /// The window once went further past the supply than `margin` in the same spell.
    past: bool,
}

impl Behind {
    fn went_past(&self) -> bool {
        exceeds_rounded(self.most, significant(self.dip + self.margin))
    }

    /// Follows both windows through the sample they just took.
    fn follow(&mut self, windows: &[Window]) {
        let [window, supply] = [&windows[self.window], &windows[self.supply]];
        let under = &supply.under;
        // A spell of the window starts and ends within one of the supply.
        if window.over {
            self.apart |= !under.now || window.began < under.began;
            self.most = self.most.max(window.volts.abs());
        } else if window.ended {
            let within = under.now || under.ended && window.until <= under.until;
            self.apart |= !within || window.began < under.began;
        }
        if under.now {
            self.dip = self.dip.max(supply.volts.abs());
        } else if under.ended {
            self.past |= self.went_past();
            self.most = 0.0;
            self.dip = 0.0;
        }
    }
}

/// What a chip's own diode (or a chipless module's supply pin) carries while under its floor.
#[derive(Clone, Default)]
struct DiodeLoad {
    /// Its current at the last sample, positive leaving the pin into the external circuit.
    amps: f64,
    /// What it carried since the pin went under its floor.
    coulombs: f64,
    /// Its currents at the samples of the present spell before the last one, the newest first.
    before: [f64; KEPT],
    /// How many samples `before` holds.
    known: usize,
    /// Whether the previous sample sat under the floor on this clamp.
    under: bool,
    /// Whether the present spell under the floor crossed its harm threshold.
    spell_harmed: bool,
    /// At least one spell crossed its harm threshold.
    harmed: bool,
}

/// How a window judges a dip under its floor.
#[derive(Clone, Default)]
enum FloorClamp {
    /// Every sample below the floor counts at once.
    #[default]
    None,
    /// A chip's ground-to-pin diode (supply or signal pin): counts diode charge against
    /// [`HARMLESS_C`], or conduction at the operating point.
    Diode { blocked: bool },
    /// A board with no chip: index into `Step::module_currents`, which holds the current coming
    /// back out of its supply pin from every part inside the module that touches it.
    Module(usize),
}

/// What a window's voltage is, which its warning says.
#[derive(Clone)]
enum Role {
    /// A rated maximum, over the chip's ground or across the part.
    Rated,
    /// An op-amp input past the top of its input range, where the sheet does not define the
    /// output. It is not a maximum.
    InputRange {
        /// The part's other input and its net, when one input in range is enough. The voltage
        /// is then the lower input's.
        with: Option<(Ref, usize)>,
        /// The supply the range is judged from. Below it the part has no output to be wrong.
        powered: f64,
    },
    /// A rated maximum between two pins of a part with no ground of its own.
    Between {
        /// The pin the voltage is over.
        over: Ref,
        /// A transistor's collector or drain, which breaks down past its limit. The model does
        /// not, so what the transistor's other pins read from then on is not the circuit's.
        breaks_down: bool,
        /// A relay's or a changeover switch's contact, which switches another circuit than the
        /// part's own.
        contact: bool,
        /// A regulator's output counts only while another supply feeds it.
        feed: Option<Arc<Feed>>,
    },
    /// A supply pin under its ground.
    Reversed {
        /// The part has a diode in series with its supply pin.
        blocked: bool,
        /// The floor is the part's own, not [`REVERSED_SUPPLY_V`].
        rated: bool,
        /// The pin's net and those it feeds inside its scene part, as through a module's
        /// regulator.
        feeds: Arc<[usize]>,
    },
}

/// The ways another supply's current may come to a regulator's output, past its input.
struct Feed {
    output: usize,
    /// The nets a source feeds.
    sources: Vec<usize>,
    steps: Vec<FeedStep>,
}

/// One part on such a way, and where its current reads. `None` for a part with no switch in it
/// and no current of its own, such as a potentiometer.
struct FeedStep {
    from: usize,
    to: usize,
    read: Option<Read>,
    /// 1 when the current read enters at `from`, and -1 when it enters at `to`.
    sign: f64,
}

/// The least current that feeds a regulator's output (1 uA). An open button leaks 50 nA at 5 V.
const FEED_A: f64 = 1e-6;

impl Feed {
    fn new(netlist: &Netlist, columns: &Columns, output: NetId, inflow: Inflow) -> Feed {
        let step = |inlet: Inlet| {
            let part = netlist.part(inlet.part);
            let [enters, leaves] = inlet.pins;
            let column = |quantity| {
                let quantity = Ref::Quantity(part.name.clone(), quantity);
                columns.index(&quantity).map(Read::Column)
            };
            let (read, enters_first) = match &part.model {
                model if let Some(pins) = contact_pins(model) => {
                    let before = netlist.parts().take_while(|&(id, _)| id != inlet.part);
                    let pair = before.filter(|(_, p)| contact_pins(&p.model).is_some());
                    let pair = pair.count();
                    let k = pins
                        .iter()
                        .position(|pin| inlet.pins.contains(pin))
                        .expect("a way through a relay or a switch is one of its contacts");
                    (Some(Read::Contact { pair, k }), enters != pins[k])
                }
                Model::LinearRegulator(_) => (column(Quantity::Iout), false),
                Model::Nmos(_) | Model::Pmos(_) => (column(Quantity::Id), enters < leaves),
                Model::Npn(_) | Model::Pnp(_) => (column(Quantity::Ic), enters < leaves),
                _ => (column(Quantity::I), enters < leaves),
            };
            FeedStep {
                from: columns.net(inlet.from),
                to: columns.net(inlet.to),
                read,
                sign: if enters_first { 1.0 } else { -1.0 },
            }
        };
        Feed {
            output: columns.net(output),
            sources: (inflow.sources.iter())
                .map(|&net| columns.net(net))
                .collect(),
            steps: inflow.steps.into_iter().map(step).collect(),
        }
    }

    /// Whether a source's current comes to the output in `row`, through parts that each carry it.
    fn on(&self, row: &[Finite], contacts: &[Pair]) -> bool {
        let carries = |step: &FeedStep| {
            let amps = match step.read {
                Some(Read::Contact { pair, k }) => contacts[pair].current(k, row),
                Some(Read::Column(column)) => row[column].get(),
                _ => return true,
            };
            amps * step.sign > FEED_A
        };
        let mut seen = vec![self.output];
        let mut next = 0;
        while let Some(&net) = seen.get(next) {
            if self.sources.contains(&net) {
                return true;
            }
            for step in self.steps.iter().filter(|step| step.to == net) {
                if !seen.contains(&step.from) && carries(step) {
                    seen.push(step.from);
                }
            }
            next += 1;
        }
        false
    }
}

/// A spell outside a window with a `hold_ps`, not yet held that long.
#[derive(Clone)]
struct Spell {
    excursion: VoltageExcursion,
    worst: f64,
}

/// How far under its ground a supply pin may sit when its part rates no floor of its own, the
/// usual absolute minimum of a CMOS part's sheet.
const REVERSED_SUPPLY_V: f64 = 0.3;

/// How long an open contact holds a voltage before it counts (1 ms). A contact that opens on a
/// coil's current arcs, and the model has no arc, so the kick it reads there is not the contact's.
const CONTACT_HOLD_PS: u64 = 1_000_000_000;

/// How long a regulator's output stays over its input before it counts (1 ms). A dip of the input
/// that its capacitors carry the output through is over sooner.
const REVERSE_HOLD_PS: u64 = 1_000_000_000;

/// A window's closest held approach to its floor and to its ceiling.
#[derive(Clone, Default)]
struct WindowNear {
    low: Approach,
    high: Approach,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SupplyBand {
    /// At or below `SUPPLY_UNPOWERED_V` (0.1 V): switched off or disconnected.
    Off,
    /// Strictly above `SUPPLY_UNPOWERED_V` and below the rounded minimum.
    Low,
    /// At or above the rounded minimum.
    On,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SupplyEntry {
    /// Already in the low band on the first sample of the run (or operating point).
    Start,
    /// Entered the low band from `Off`.
    Off,
    /// Entered the low band from `On`.
    On,
}

#[derive(Clone, Copy)]
struct SupplySample {
    at: Time,
    v: f64,
}

#[derive(Clone, Copy)]
struct SupplySpan {
    from: Time,
    to: Time,
    v_from: f64,
    v_to: f64,
    /// Whether `v_from` is the rail's row at `from`. An episode's first span holds its first row
    /// back to where the rail entered the band, and a restart holds its row back to the edge.
    from_row: bool,
}

#[derive(Clone)]
struct SupplyEpisode {
    entry: SupplyEntry,
    first: Time,
    /// When this continuous low-band episode began, for measuring [`SUPPLY_HOLD_PS`].
    hold_since: Time,
    /// Previous sample in this continuous low-band episode.
    last: SupplySample,
    /// Steps intersecting the trailing [`SUPPLY_HOLD_PS`] window, oldest first. Only the front
    /// span can straddle `at - SUPPLY_HOLD_PS`.
    spans: VecDeque<SupplySpan>,
    /// Monotone non-decreasing queue of `(span_end, min_sample)` for spans in the trailing
    /// window. Equal samples all stay, so the front is the earliest row at the minimum.
    min_q: VecDeque<(Time, SupplySample)>,
    /// Monotone non-increasing queue of `(span_end, max_sample)` for spans in the trailing
    /// window, whose front is the earliest row at the maximum.
    max_q: VecDeque<(Time, SupplySample)>,
    /// The latest row's voltage, at the earliest row the rail has held it exactly since.
    plateau: SupplySample,
    /// Level held continuously for at least [`SUPPLY_HOLD_PS`] most recently in this episode.
    held: Option<f64>,
    /// Each row until the first hold, then the row of each new held level, which the held
    /// reading names.
    levels: SupplyLevels,
    /// Each new highest row until the first hold, which the reading of a shorter episode names.
    top: SupplyLevels,
    over_ps: Option<u64>,
}

#[derive(Clone)]
struct SupplyWatch {
    pin: Ref,
    column: usize,
    gnd: usize,
    min: f64,
    min_rounded: f64,
    clock_hz: Option<u32>,
    last_band: Option<SupplyBand>,
    episode: Option<SupplyEpisode>,
    excursion: Option<SupplyExcursion>,
    /// Whether `excursion`'s reported voltage came from a continuous hold of at least
    /// [`SUPPLY_HOLD_PS`] rather than a shorter episode.
    excursion_held: bool,
    /// Episodes begun, power cycles included.
    began: u32,
    /// Episodes closed into `excursion`, which leaves out power cycles.
    closed: u32,
    flips: Flips,
    near: Approach,
}

/// One chip supply pin's visits below its minimum through a probe, which tell a step which
/// episode it has not yet listed. The pin's [`SupplyExcursion`] merges every episode, so its
/// numbers do not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SupplyMark {
    /// `#<part>.pin.<pin>`.
    pub pin: Ref,
    /// Episodes begun, power cycles included. The open one, if any, is the last.
    pub began: u32,
    /// Episodes closed with a warning. A power cycle closes without one.
    pub closed: u32,
    /// Whether the last episode is still open.
    pub open: bool,
}

#[derive(Clone)]
struct RegulatorLimit {
    pin: Ref,
    pin_in: usize,
    pin_out: usize,
    pin_gnd: usize,
    iout: usize,
    reg: crate::chip::LinearRegulator,
    /// `V(out) - V(gnd)` on the last sample clear of the current-limit knee.
    baseline_vo: Option<f64>,
    /// Start of the current continuous clamped spell.
    clamped_since: Option<Time>,
    /// Previous sample in the current continuous clamped spell.
    last_clamped: Option<ClampedSample>,
    /// Monotone decreasing queue of `(span_end, peak_sample)` over the last [`LIMIT_HOLD_PS`],
    /// where `peak_sample` is the higher-voltage endpoint of each clamped step. Once the spell
    /// reaches [`LIMIT_HOLD_PS`], the front is the lowest voltage bound that held across it.
    hold: VecDeque<(Time, ClampedSample)>,
    /// A clamped rail starting below target (such as capacitor charging) that stays quiet while
    /// its output keeps rising toward target.
    pending: Option<PendingLimit>,
    excursion: Option<CurrentLimitExcursion>,
    flips: Flips,
}

#[derive(Clone, Copy)]
struct ClampedSample {
    at: Time,
    vo: f64,
    current: f64,
}

#[derive(Clone)]
struct PendingLimit {
    first: Time,
    over_ps: Option<u64>,
    pulled_since: Option<Time>,
    progress_vo: f64,
    progress_at: Time,
}

/// The basis a sustained rating with no basis of its own takes.
const fn sustained(average: Average) -> Basis {
    Basis::Sustained {
        tau_ps: DEFAULT_TAU_PS,
        average,
    }
}

/// Records `drive.peak`, judged at `at`, when it sits outside the operating window. A peak
/// inside clears `over` and leaves an earlier finding in place. A drive that turns `over` counts
/// from the start of this pulse, and a first finding says it began at `first`.
fn judge_drive(drive: &mut CoilDrive, at: Time, first: Time, over_ps: Option<u64>) {
    let peak = drive.peak;
    let (below, above) = drive.outside(peak);
    if !below && !above {
        drive.over = false;
        return;
    }
    if !drive.over {
        drive.over = true;
        drive.counted_to = drive.pulse_from.unwrap_or(at);
    }
    let past = if below {
        drive.min - peak
    } else {
        peak - drive.max
    };
    let reading = VoltageExcursion {
        pin: drive.quantity.clone(),
        low: Some(drive.min),
        high: Some(drive.max),
        peak,
        peak_at: at,
        first,
        over_ps,
        limit: VoltageLimit::Operating,
        over: None,
    };
    match &mut drive.excursion {
        None => {
            drive.worst = past;
            drive.excursion = Some(reading);
        }
        Some(excursion) if past > drive.worst => {
            drive.worst = past;
            excursion.low = reading.low;
            excursion.high = reading.high;
            excursion.peak = peak;
            excursion.peak_at = at;
        }
        Some(_) => {}
    }
}

/// Each warning a rating of `netlist` can raise, by its code and the ref it would be about, as a
/// session opened on it watches them: one per rated quantity, pin, supply or part, whether or
/// not a run raises it. Nothing is solved, so a netlist with no operating point lists them too.
/// `Err` when the engine cannot build its chips.
pub fn rated(netlist: Netlist) -> Result<Vec<(&'static str, Ref)>, Diagnostic> {
    let columns = Columns::new(&netlist);
    let circuit = crate::newton::Circuit::with_actives(netlist, Vec::new())?;
    Ok(Ratings::new(
        &circuit.netlist,
        &circuit.actives,
        circuit.gate_states(),
        &columns,
        Timing::Run,
    )
    .subjects())
}

/// Each quantity of `netlist`'s parts a rating watches, with the code of the warning it raises,
/// such as `rating.voltage` on a potentiometer's `v` or `rating.current` on an LED's `i`: the
/// quantities [`rated`] lists, with no chip built.
pub fn rated_quantities(netlist: &Netlist) -> Vec<(&'static str, Ref)> {
    let columns = Columns::new(netlist);
    Ratings::new(netlist, &[], &[], &columns, Timing::Point)
        .subjects()
        .into_iter()
        .filter(|(_, r)| matches!(r, Ref::Quantity(..)))
        .collect()
}

/// A part's supply pins, each with its net and its ground's, and its ground net.
pub(crate) struct PowerPins {
    pub(crate) supplies: Vec<(&'static str, NetId, NetId)>,
    pub(crate) ground: NetId,
}

/// The supply and ground pins of a chip, an op-amp, a motor driver's bridge, a temperature sensor
/// or a linear regulator. `None` for a part with no ground. A pin that shares its ground's net is no supply.
pub(crate) fn power_pins(model: &Model) -> Option<PowerPins> {
    let (mut supplies, ground) = match model {
        Model::Chip(chip) => {
            let Some(rated) = chip::pin_ratings(chip) else {
                return unrated_power_pins(model);
            };
            let mut supplies = vec![(rated.vcc.0, rated.vcc.1, rated.gnd.1)];
            for min in rated.supply_mins {
                if supplies.iter().all(|(name, ..)| *name != min.pin) {
                    supplies.push((min.pin, min.net, min.gnd));
                }
            }
            (supplies, rated.gnd.1)
        }
        Model::OpAmp(op) => {
            let (_, vcc, gnd) = op.common_mode();
            (vec![("vcc", vcc, gnd)], gnd)
        }
        Model::HBridge(bridge) => {
            let gnd = bridge.pins[HBridge::GND];
            let supplies = bridge.supplies();
            let pin = |(pin, _)| (HBridge::PINS[pin], bridge.pins[pin], gnd);
            (supplies.map(pin).into(), gnd)
        }
        Model::AnalogTempSensor(sensor) => {
            let gnd = sensor.pins[2];
            (vec![("vs", sensor.pins[0], gnd)], gnd)
        }
        Model::LinearRegulator(reg) => {
            let gnd = reg.pins[2];
            (vec![("in", reg.pins[0], gnd)], gnd)
        }
        _ => return None,
    };
    supplies.retain(|&(_, net, gnd)| net != gnd);
    Some(PowerPins { supplies, ground })
}

/// [`power_pins`] of a chip whose part rates nothing, by its kind's own names for them.
fn unrated_power_pins(model: &Model) -> Option<PowerPins> {
    let on = |names: &[&str]| -> Vec<(&'static str, NetId)> {
        let pins = model.pin_names().iter().zip(model.pins());
        pins.filter(|(name, _)| names.contains(*name))
            .map(|(&name, &net)| (name, net))
            .collect()
    };
    let &(_, ground) = on(GROUND_PINS).first()?;
    let supplies: Vec<_> = on(&["VCC", "VDD", "VDDIO", "VLOGIC", "DVDD", "vcc"])
        .into_iter()
        .filter(|&(_, net)| net != ground)
        .map(|(name, net)| (name, net, ground))
        .collect();
    Some(PowerPins { supplies, ground })
}

/// Every supply pin and every ground pin of `netlist`'s parts, each as `#<part>.pin.<pin>`.
pub fn power_refs(netlist: &Netlist) -> [BTreeSet<String>; 2] {
    let mut refs = [BTreeSet::new(), BTreeSet::new()];
    for (_, part) in netlist.parts() {
        let Some(power) = power_pins(&part.model) else {
            continue;
        };
        let ground = part.model.pin_names().iter().zip(part.model.pins());
        let ground =
            ground.filter(|&(name, &net)| net == power.ground && GROUND_PINS.contains(name));
        let supplies = power.supplies.iter().map(|(name, ..)| *name);
        refs[0].extend(supplies.map(|name| format!("#{}.pin.{name}", part.name.as_str())));
        refs[1].extend(ground.map(|(name, _)| format!("#{}.pin.{name}", part.name.as_str())));
    }
    for (part, module) in netlist.modules() {
        let pin = |name: &str| format!("#{}.pin.{name}", part.as_str());
        let supplies = module.supplies.iter().flatten();
        refs[0].extend(supplies.map(|(name, _)| pin(name.as_str())));
        refs[1].extend(GROUND_PINS.iter().map(|name| pin(name)));
    }
    refs
}

/// The names a chip kind gives its ground pin.
const GROUND_PINS: &[&str] = &["GND", "VSS", "GND_8", "AGND", "gnd"];

/// Whether a part of `kind` answers for its own power: it has a ground pin, or it is a source.
/// [`power_pins`] finds those of the first.
pub(crate) fn kind_states_power(kind: &str, pins: &[&str]) -> bool {
    matches!(kind, "voltage_source" | "current_source")
        || pins.iter().any(|pin| GROUND_PINS.contains(pin))
}

/// Whether current passes the part one way only, so a supply wired backwards changes what it
/// does.
fn polarized(model: &Model) -> bool {
    matches!(
        model,
        Model::Diode(_)
            | Model::Led(_)
            | Model::Zener(_)
            | Model::Npn(_)
            | Model::Pnp(_)
            | Model::Nmos(_)
            | Model::Pmos(_)
    )
}

/// A window on each supply pin that warns when the pin sits under its ground. The floor is the
/// pin's own where `windows` rates one, which then leaves the floor to this window, and
/// [`REVERSED_SUPPLY_V`] elsewhere. A module with no chip is judged by its own pins, when a part
/// of it works one way round only. Resistors, pots and switches work either way.
///
/// Returns one [`crate::flow::Entering`] sum per chipless module supply pin (current leaving the
/// module into its supply net), indexed by [`FloorClamp::Module`].
fn reversed_supplies(
    netlist: &Netlist,
    columns: &Columns,
    windows: &mut Vec<Window>,
) -> Vec<Vec<crate::flow::Entering>> {
    let mut module_sums = Vec::new();
    let fed_inside = crate::topology::fed_inside(netlist);
    let feeds = |part: &str, net| -> Arc<[usize]> {
        let fed = fed_inside(part, net).into_iter();
        fed.map(|net| columns.net(net)).collect()
    };
    let rated = |op: &chip::OpAmp| op.max_supply.is_some() || op.min_supply.is_some();
    for (_, part) in netlist.parts() {
        let Some(power) = power_pins(&part.model) else {
            continue;
        };
        // A dual op-amp is two of these on one pair of supply pins. The one that rates the supply
        // warns for both.
        if let Model::OpAmp(op) = &part.model
            && !rated(op)
            && netlist.parts().any(|(_, other)| {
                matches!(&other.model, Model::OpAmp(half)
                    if rated(half) && half.pins[3..] == op.pins[3..])
            })
        {
            continue;
        }
        let blocked =
            matches!(&part.model, Model::Chip(model) if chip::blocks_reversed_supply(model));
        for (name, net, gnd) in power.supplies {
            let pin = Ref::Pin(part.name.clone(), Name::new(name).expect("a pin name"));
            let rated = windows
                .iter_mut()
                .find(|window| window.pin == pin && window.below.is_some());
            let own = rated.is_some();
            let floor = rated.map_or(REVERSED_SUPPLY_V, |window| {
                window.floor_elsewhere = true;
                window.clamp = FloorClamp::None;
                window.below.expect("the window has a floor")
            });
            let role = Role::Reversed {
                blocked,
                rated: own,
                feeds: feeds(scene_part(&part.name), net),
            };
            let [net, gnd] = [net, gnd].map(|net| columns.net(net));
            windows.push(Window {
                role,
                clamp: FloorClamp::Diode { blocked },
                ..Window::new(pin, [net, gnd, gnd], Some(floor), None)
            });
        }
    }
    for (name, module) in netlist.modules() {
        let Some(ground) = module.ground else {
            continue;
        };
        if !netlist
            .parts()
            .any(|(_, part)| scene_part(&part.name) == name.as_str() && polarized(&part.model))
        {
            continue;
        }
        for (pin, net) in module.supplies.iter().flatten() {
            if *net == ground {
                continue;
            }
            let gnd = columns.net(ground);
            let net_name = netlist.net_name(*net);
            let terms: Vec<crate::flow::Entering> = netlist
                .parts()
                .filter(|(_, part)| {
                    scene_part(&part.name) == name.as_str() && part.model.pins().contains(net)
                })
                .map(|(_, part)| crate::flow::Entering {
                    part: part.name.clone(),
                    net: net_name.clone(),
                    sign: -1.0,
                })
                .collect();
            let slot = module_sums.len();
            module_sums.push(terms);
            windows.push(Window {
                role: Role::Reversed {
                    blocked: false,
                    rated: false,
                    feeds: feeds(name.as_str(), *net),
                },
                clamp: FloorClamp::Module(slot),
                ..Window::new(
                    Ref::Pin(name.clone(), pin.clone()),
                    [columns.net(*net), gnd, gnd],
                    Some(REVERSED_SUPPLY_V),
                    None,
                )
            });
        }
    }
    // A window left with neither side to judge.
    windows.retain(|window| !window.floor_elsewhere || window.above.is_some());
    module_sums
}

/// Each window with each reversed supply that takes it outside too: on the same chip or behind the
/// same input of its scene part, another supply pin, a pin or a pair of a transistor's pins.
fn behind(windows: &[Window]) -> Vec<Behind> {
    let mut found = Vec::new();
    for (supply, reversed) in windows.iter().enumerate() {
        let (Role::Reversed { feeds, .. }, Ref::Pin(chip, _)) = (&reversed.role, &reversed.pin)
        else {
            continue;
        };
        for (k, window) in windows.iter().enumerate() {
            let Ref::Pin(part, _) = &window.pin else {
                continue;
            };
            if k == supply || scene_part(chip) != scene_part(part) {
                continue;
            }
            // A capacitor across the supply has no supply of its own.
            let across = feeds.contains(&window.column) && window.gnd == reversed.gnd;
            let reached = match &window.role {
                Role::Reversed { .. } => reversed.takes_down(window) || window.takes_down(reversed),
                Role::Rated | Role::InputRange { .. } => {
                    chip == part || feeds.contains(&window.vcc) || across
                }
                // A relay's contacts switch another circuit.
                Role::Between { contact, .. } => {
                    !contact
                        && [window.column, window.gnd]
                            .iter()
                            .any(|net| feeds.contains(net) || *net == reversed.gnd)
                }
            };
            // A sheet lets a pin sit so far past the rails, and a supply under its ground is the
            // lower rail. A capacitor and a pair of a transistor's pins rate the voltage across
            // them, which no rail moves, so they get no margin.
            let margin = match &window.role {
                Role::Rated if window.vcc != window.gnd => window.below.unwrap_or(0.0),
                _ => 0.0,
            };
            if reached {
                found.push(Behind {
                    window: k,
                    supply,
                    margin,
                    dip: 0.0,
                    most: 0.0,
                    apart: false,
                    past: false,
                });
            }
        }
    }
    found
}

impl Ratings {
    /// `gates` is, by active slot, the index of its supply gate's state in a row's chip states.
    pub(crate) fn new(
        netlist: &Netlist,
        actives: &[active::Chip],
        gates: &[Option<usize>],
        columns: &Columns,
        timing: Timing,
    ) -> Ratings {
        let buses: Vec<(usize, [NetId; 2])> = (actives.iter().enumerate())
            .flat_map(|(slot, chip)| {
                let lines = crate::mcu::i2c_records::armed_lines(chip);
                lines.into_iter().map(move |lines| (slot, lines))
            })
            .collect();
        let mut watches = Vec::new();
        let mut drives = Vec::new();
        for (_, part) in netlist.parts() {
            // A supply source's current rating is the most it delivers steadily. Every power
            // rating, on every kind, is the heat the part sheds.
            let supply = matches!(part.model, Model::VoltageSource(_));
            let surge = matches!(part.model, Model::Diode(_) | Model::Zener(_));
            for (kind, quantity, rating) in part.model.ratings() {
                let quantity = Ref::Quantity(part.name.clone(), quantity);
                let column = columns
                    .index(&quantity)
                    .expect("every part quantity is a column");
                let default = match kind {
                    RatingKind::Power => sustained(Average::Mean),
                    RatingKind::Current if supply => sustained(Average::Rms),
                    RatingKind::Current => Basis::Peak,
                    RatingKind::Voltage => Basis::Sustained {
                        tau_ps: MOTOR_VOLTAGE_TAU_PS,
                        average: Average::Rms,
                    },
                };
                // A diode or zener power rating is never over now; an LED's stays over now.
                let early = !(kind == RatingKind::Power && surge);
                let first = watches.len();
                watch(
                    &mut watches,
                    kind,
                    quantity,
                    match part.model {
                        Model::LinearRegulator(_) if kind == RatingKind::Current => {
                            Read::Given(column)
                        }
                        _ => Read::Column(column),
                    },
                    rating,
                    default,
                    early,
                );
                if let Model::VoltageSource(source) = &part.model
                    && source.current_limit.is_some()
                {
                    let v = Ref::Quantity(part.name.clone(), Quantity::V);
                    let v = columns.index(&v).expect("a source has a voltage");
                    for watch in &mut watches[first..] {
                        watch.source = Some((v, source.voltage.clone()));
                    }
                }
            }
        }
        let mut windows = Vec::new();
        let mut chips = Vec::new();
        // How many part pins each net has. A chip's output alone on its net passes only
        // Newton's residual, so no current rating of it can be over.
        let mut terminals = vec![0u32; netlist.nets().len()];
        for (_, part) in netlist.parts() {
            for net in part.model.pins() {
                terminals[net.index()] += 1;
            }
        }
        for (active, chip) in actives.iter().enumerate() {
            let Some(id) = chip.part else { continue };
            let part = netlist.part(id);
            let Model::Chip(model) = &part.model else {
                continue;
            };
            let Some(rated) = crate::chip::pin_ratings(model) else {
                continue;
            };
            let pin =
                |name: &str| Ref::Pin(part.name.clone(), Name::new(name).expect("a pin name"));
            let net = |id: NetId| columns.net(id);
            if rated.pin_current.is_some() || rated.supply_current.is_some() {
                debug_assert_eq!(rated.outputs.len(), chip.outputs.len());
                let gauge = chips.len();
                let default = sustained(Average::Rms);
                let mut alone = Vec::new();
                let outputs = chip.outputs.len();
                if let Some(limits) = &rated.pin_current {
                    for (k, &name) in rated.outputs.iter().enumerate() {
                        let limits = match limits {
                            PinCurrent::Each(rating) => vec![(k, rating)],
                            PinCurrent::Ways(limits) => (limits[k].iter().enumerate())
                                .filter_map(|(way, rating)| {
                                    Some((outputs + 2 + 2 * k + way, rating.as_ref()?))
                                })
                                .collect(),
                        };
                        if terminals[chip.outputs[k].pin.index()] == 1 {
                            alone.extend(limits.iter().map(|(_, rating)| (k, rating.si.get())));
                            continue;
                        }
                        for (k, rating) in limits {
                            watch(
                                &mut watches,
                                RatingKind::Current,
                                pin(name),
                                Read::Gauge { gauge, k },
                                rating,
                                default,
                                true,
                            );
                        }
                    }
                }
                let ways = match rated.pin_current {
                    Some(PinCurrent::Ways(_)) => 2 * outputs,
                    Some(PinCurrent::Each(_)) | None => 0,
                };
                if let Some(rating) = &rated.supply_current {
                    for (k, name) in [(outputs, rated.vcc.0), (outputs + 1, rated.gnd.0)] {
                        watch(
                            &mut watches,
                            RatingKind::Current,
                            pin(name),
                            Read::Gauge { gauge, k },
                            rating,
                            default,
                            true,
                        );
                    }
                }
                chips.push(Gauge {
                    active,
                    gate: gates.get(active).copied().flatten(),
                    outputs: chip
                        .outputs
                        .iter()
                        .map(|output| Pin::new(output, columns))
                        .collect(),
                    supply: chip.supply.as_ref().map(|supply| {
                        (
                            columns.net(supply.vcc),
                            columns.net(supply.gnd),
                            supply.clone(),
                        )
                    }),
                    draw: chip
                        .draw
                        .map(|(vcc, gnd)| (columns.net(vcc), columns.net(gnd))),
                    currents: vec![0.0; outputs + 2 + ways],
                    alone: alone.into(),
                    instant: false,
                });
            }
            let delayed = crate::mcu::delayed_reset(netlist, id);
            for window in &rated.windows {
                let above = (window.above).filter(|_| !(delayed && window.pin == "CHIP_PU"));
                let line = buses.iter().find_map(|&(slot, lines)| {
                    let line = lines.iter().position(|&line| line == window.net)?;
                    Some((slot, line))
                });
                let clamp = if window.below.is_some() {
                    FloorClamp::Diode { blocked: false }
                } else {
                    FloorClamp::None
                };
                windows.push(Window {
                    line,
                    clamp,
                    ..Window::new(
                        pin(window.pin),
                        [net(window.net), net(rated.vcc.1), net(rated.gnd.1)],
                        window.below,
                        above,
                    )
                });
            }
        }
        // An input below `gnd` past `input_below_gnd` is a window like a chip pin below its
        // floor, and one above `max_input` like a pin above a fixed ceiling. An input above
        // `vcc - input_headroom` is out of its input range, and where one input in range is
        // enough, the lower of the two is judged. The range has its own window, since its top is
        // no rating and its time is not the floor's. The differential stage reads none of them. A
        // headroom of zero gives the range no top: the law examples use that, and a step can
        // carry a node a little past the supply. The supply's own rating is a window on `vcc`.
        for (_, part) in netlist.parts() {
            let Model::OpAmp(op) = &part.model else {
                continue;
            };
            let pin =
                |name: &str| Ref::Pin(part.name.clone(), Name::new(name).expect("a pin name"));
            let (inputs, vcc, gnd) = op.common_mode();
            let headroom = op.input_headroom.si.get();
            let range = (headroom > 0.0).then_some(Ceiling::OverSupply(-headroom));
            let below = op.input_below_gnd.as_ref().map(|floor| floor.si.get());
            let most = (op.max_input.as_ref()).map(|max| Ceiling::Fixed(max.si.get()));
            let mut window = |name, net, below, above, role| {
                windows.push(Window {
                    role,
                    ..Window::new(
                        pin(name),
                        [columns.net(net), columns.net(vcc), columns.net(gnd)],
                        below,
                        above,
                    )
                });
            };
            for (name, net) in inputs {
                if below.is_some() || most.is_some() {
                    window(name, net, below, most, Role::Rated);
                }
            }
            match op.inputs_in_range {
                _ if range.is_none() => {}
                InputsInRange::Both => {
                    for (name, net) in inputs {
                        let role = Role::InputRange {
                            with: None,
                            powered: f64::NEG_INFINITY,
                        };
                        window(name, net, None, range, role);
                    }
                }
                InputsInRange::One => {
                    let [(name, net), (other, other_net)] = inputs;
                    let with = Some((pin(other), columns.net(other_net)));
                    // A dual part states its supply minimum on one of its two amplifiers.
                    let powered = (netlist.parts())
                        .filter_map(|(_, other)| match &other.model {
                            Model::OpAmp(half) if half.pins[3..] == op.pins[3..] => {
                                Some(half.min_supply.as_ref()?.si.get())
                            }
                            _ => None,
                        })
                        .fold(headroom, f64::max);
                    window(name, net, None, range, Role::InputRange { with, powered });
                }
            }
            if let Some(supply) = &op.max_supply {
                let most = Some(Ceiling::Fixed(supply.si.get()));
                window("vcc", vcc, None, most, Role::Rated);
            }
        }
        for (_, part) in netlist.parts() {
            let Model::HBridge(bridge) = &part.model else {
                continue;
            };
            let gnd = columns.net(bridge.pins[HBridge::GND]);
            for rated in bridge.windows() {
                windows.push(Window::new(
                    Ref::Pin(part.name.clone(), Name::new(rated.pin).expect("a pin name")),
                    [columns.net(rated.net), columns.net(rated.supply), gnd],
                    rated.below,
                    rated.above,
                ));
            }
        }
        // A polarized capacitor and a regulator input use the same window. `vcc` is unread,
        // since `above` is `None` or fixed. Pin `b`, and the regulator's `gnd`, are the window's ground.
        for (_, part) in netlist.parts() {
            let (pin_name, column, ground, below) = match &part.model {
                Model::Capacitor(cap) => {
                    let Some(limit) = &cap.reverse_voltage else {
                        continue;
                    };
                    (
                        "a",
                        columns.net(cap.pins[0]),
                        columns.net(cap.pins[1]),
                        limit.si.get(),
                    )
                }
                Model::LinearRegulator(reg) => (
                    "in",
                    columns.net(reg.pins[0]),
                    columns.net(reg.pins[2]),
                    crate::chip::regulator::INPUT_FLOOR_V,
                ),
                _ => continue,
            };
            let above = match &part.model {
                Model::LinearRegulator(reg) => reg
                    .max_input
                    .as_ref()
                    .map(|max| Ceiling::Fixed(max.si.get())),
                _ => None,
            };
            windows.push(Window::new(
                Ref::Pin(part.name.clone(), Name::new(pin_name).expect("a pin name")),
                [column, ground, ground],
                Some(below),
                above,
            ));
        }
        // The pairs of a transistor's pins, an open relay contact, and a regulator's output over
        // its input. The last counts only while a supply feeds the output. On a module that is off,
        // the pull-ups push a harmless fraction of a milliamp back through the regulator.
        for (_, part) in netlist.parts() {
            let pin =
                |name: &str| Ref::Pin(part.name.clone(), Name::new(name).expect("a pin name"));
            let mut between =
                |names: [&str; 2], nets: [NetId; 2], low, high: Option<f64>, hold_ps, feed| {
                    let [a, b] = nets.map(|net| columns.net(net));
                    windows.push(Window {
                        role: Role::Between {
                            over: pin(names[1]),
                            breaks_down: ["collector", "drain"].contains(&names[0]),
                            contact: [
                                Relay::PINS[Relay::COM],
                                ChangeoverSwitch::PINS[ChangeoverSwitch::COM],
                            ]
                            .contains(&names[1]),
                            feed,
                        },
                        hold_ps,
                        ..Window::new(pin(names[0]), [a, b, b], low, high.map(Ceiling::Fixed))
                    });
                };
            match &part.model {
                Model::Npn(Npn(bjt)) | Model::Pnp(Pnp(bjt)) => {
                    let npn = matches!(part.model, Model::Npn(_));
                    for ((a, b, _), limit) in Bjt::PAIRS.into_iter().zip(&bjt.pair_limits) {
                        let Some(limit) = limit.as_ref().map(|limit| limit.si.get()) else {
                            continue;
                        };
                        let (low, high) = if npn {
                            (None, Some(limit))
                        } else {
                            (Some(limit), None)
                        };
                        let names = [Bjt::PINS[a], Bjt::PINS[b]];
                        between(names, [bjt.pins[a], bjt.pins[b]], low, high, 0, None);
                    }
                }
                Model::Nmos(Nmos(fet)) | Model::Pmos(Pmos(fet)) => {
                    let nmos = matches!(part.model, Model::Nmos(_));
                    for ((a, b, _), limit) in Mosfet::PAIRS.into_iter().zip(&fet.pair_limits) {
                        let Some(limit) = limit.as_ref().map(|limit| limit.si.get()) else {
                            continue;
                        };
                        let (low, high) = if Mosfet::PINS[a] == "gate" {
                            (Some(limit), Some(limit))
                        } else if nmos {
                            (None, Some(limit))
                        } else {
                            (Some(limit), None)
                        };
                        let names = [Mosfet::PINS[a], Mosfet::PINS[b]];
                        between(names, [fet.pins[a], fet.pins[b]], low, high, 0, None);
                    }
                }
                Model::LinearRegulator(reg) => {
                    let [input, output, _] = reg.pins;
                    if let Some(limit) = &reg.reverse_voltage
                        && let Some(inflow) = crate::topology::feeds_past(netlist, input, output)
                    {
                        let most = Some(limit.si.get());
                        let feed = Some(Arc::new(Feed::new(netlist, columns, output, inflow)));
                        let nets = [output, input];
                        between(["out", "in"], nets, None, most, REVERSE_HOLD_PS, feed);
                    }
                }
                Model::Relay(relay) => {
                    let Some(limit) = &relay.max_contact_voltage else {
                        continue;
                    };
                    let limit = Some(limit.si.get());
                    for k in [Relay::NO, Relay::NC] {
                        let ends = [k, Relay::COM];
                        between(
                            ends.map(|k| Relay::PINS[k]),
                            ends.map(|k| relay.pins[k]),
                            limit,
                            limit,
                            CONTACT_HOLD_PS,
                            None,
                        );
                    }
                }
                Model::ChangeoverSwitch(switch) => {
                    let limit = switch.max_voltage.as_ref().map(|limit| limit.si.get());
                    for k in [ChangeoverSwitch::A, ChangeoverSwitch::B] {
                        let ends = [k, ChangeoverSwitch::COM];
                        if limit.is_some() {
                            between(
                                ends.map(|k| ChangeoverSwitch::PINS[k]),
                                ends.map(|k| switch.pins[k]),
                                limit,
                                limit,
                                CONTACT_HOLD_PS,
                                None,
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        let mut contacts = Vec::new();
        let mut slots = 0..;
        for (id, part) in netlist.parts() {
            let slot = chip::passive(&part.model).and_then(|_| slots.next());
            let Some(pins) = contact_pins(&part.model) else {
                continue;
            };
            let (slot, com, nets, on, off) = match &part.model {
                Model::Relay(relay) => {
                    if let Some(rating) = &relay.max_contact_current {
                        for (k, pin) in pins.into_iter().enumerate() {
                            let pin = Name::new(Relay::PINS[pin]).expect("a pin name");
                            watch(
                                &mut watches,
                                RatingKind::Current,
                                Ref::Pin(part.name.clone(), pin),
                                Read::Contact {
                                    pair: contacts.len(),
                                    k,
                                },
                                rating,
                                sustained(Average::Rms),
                                true,
                            );
                        }
                    }
                    let (on, off) = (&relay.on_resistance, &relay.off_resistance);
                    (slot, Relay::COM, &relay.pins[..], on, off)
                }
                Model::ChangeoverSwitch(switch) => {
                    let (on, off) = (&switch.on_resistance, &switch.off_resistance);
                    (None, ChangeoverSwitch::COM, &switch.pins[..], on, off)
                }
                _ => unreachable!("only these two have contacts"),
            };
            let mut pair = Contacts {
                part: id,
                slot,
                nets: [com, pins[0], pins[1]].map(|k| columns.net(nets[k])),
                ohms: [on, off].map(|ohms| ohms.si.get()),
                closed: None,
            };
            pair.slide(netlist, Time::ZERO);
            contacts.push(Pair::Contacts(pair));
        }
        let mut slots = 0..;
        for (_, part) in netlist.parts() {
            let slot = chip::passive(&part.model).and_then(|_| slots.next());
            let (Model::HBridge(bridge), Some(slot)) = (&part.model, slot) else {
                continue;
            };
            let Some(rating) = &bridge.ratings.output_current else {
                continue;
            };
            for (k, pin) in HBridge::OUTPUTS.into_iter().enumerate() {
                let pin = Name::new(HBridge::PINS[pin]).expect("a pin name");
                watch(
                    &mut watches,
                    RatingKind::Current,
                    Ref::Pin(part.name.clone(), pin),
                    Read::Contact {
                        pair: contacts.len(),
                        k,
                    },
                    rating,
                    sustained(Average::Rms),
                    true,
                );
            }
            contacts.push(Pair::Outputs(Outputs {
                bridge: Arc::new(bridge.clone()),
                slot,
                pins: bridge.pins.map(|net| columns.net(net)),
                state: chip::h_bridge::POWER_ON,
            }));
        }
        let module_sums = reversed_supplies(netlist, columns, &mut windows);
        let mut limits = Vec::new();
        for (_, part) in netlist.parts() {
            let Model::LinearRegulator(reg) = &part.model else {
                continue;
            };
            let iout_ref = Ref::Quantity(part.name.clone(), Quantity::Iout);
            let iout = columns
                .index(&iout_ref)
                .expect("every linear regulator has an iout column");
            limits.push(RegulatorLimit {
                pin: Ref::Pin(part.name.clone(), Name::new("out").expect("a pin name")),
                pin_in: columns.net(reg.pins[0]),
                pin_out: columns.net(reg.pins[1]),
                pin_gnd: columns.net(reg.pins[2]),
                iout,
                reg: reg.clone(),
                baseline_vo: None,
                clamped_since: None,
                last_clamped: None,
                hold: VecDeque::new(),
                pending: None,
                excursion: None,
                flips: Flips::default(),
            });
        }
        for (_, part) in netlist.parts() {
            match &part.model {
                Model::Diode(junction) | Model::Led(junction) => {
                    if let Some(limit) = &junction.reverse_voltage {
                        let ground = columns.net(junction.pins[1]);
                        windows.push(Window::new(
                            Ref::Quantity(part.name.clone(), Quantity::V),
                            [columns.net(junction.pins[0]), ground, ground],
                            Some(limit.si.get()),
                            None,
                        ));
                    }
                }
                Model::Potentiometer(pot) => {
                    if let Some(max) = &pot.max_voltage {
                        let limit = max.si.get();
                        let ground = columns.net(pot.pins[0]);
                        windows.push(Window::new(
                            Ref::Quantity(part.name.clone(), Quantity::V),
                            [columns.net(pot.pins[2]), ground, ground],
                            Some(limit),
                            Some(Ceiling::Fixed(limit)),
                        ));
                    }
                }
                Model::LoadCell(cell) => {
                    if let Some(max) = &cell.max_voltage {
                        let limit = max.si.get();
                        let ground = columns.net(cell.pins[1]);
                        windows.push(Window::new(
                            Ref::Quantity(part.name.clone(), Quantity::V),
                            [columns.net(cell.pins[0]), ground, ground],
                            Some(limit),
                            Some(Ceiling::Fixed(limit)),
                        ));
                    }
                }
                Model::Switch(switch) => {
                    if let Some(max) = &switch.max_voltage {
                        let limit = max.si.get();
                        let ground = columns.net(switch.pins[1]);
                        windows.push(Window::new(
                            Ref::Quantity(part.name.clone(), Quantity::V),
                            [columns.net(switch.pins[0]), ground, ground],
                            Some(limit),
                            Some(Ceiling::Fixed(limit)),
                        ));
                    }
                }
                Model::DcMotor(motor) => {
                    if let Some(max) = &motor.max_voltage {
                        let quantity = Ref::Quantity(part.name.clone(), Quantity::V);
                        let column = columns
                            .index(&quantity)
                            .expect("a motor's voltage is a column");
                        watch(
                            &mut watches,
                            RatingKind::Voltage,
                            quantity,
                            Read::Column(column),
                            max,
                            Basis::Sustained {
                                tau_ps: MOTOR_VOLTAGE_TAU_PS,
                                average: Average::Rms,
                            },
                            true,
                        );
                    }
                }
                Model::Resistor(resistor) => {
                    if let Some(max) = &resistor.max_voltage {
                        let limit = max.si.get();
                        let ground = columns.net(resistor.pins[1]);
                        windows.push(Window::new(
                            Ref::Quantity(part.name.clone(), Quantity::V),
                            [columns.net(resistor.pins[0]), ground, ground],
                            Some(limit),
                            Some(Ceiling::Fixed(limit)),
                        ));
                    }
                    let Some((min, max)) = resistor.operating else {
                        continue;
                    };
                    let quantity = Ref::Quantity(part.name.clone(), Quantity::V);
                    let column = columns
                        .index(&quantity)
                        .expect("a resistor's voltage is a column");
                    drives.push(CoilDrive {
                        quantity,
                        column,
                        min,
                        max,
                        max_rounded: significant(max),
                        peak: 0.0,
                        pulse_from: None,
                        loud_at: None,
                        over: false,
                        counted_to: Time::ZERO,
                        worst: 0.0,
                        excursion: None,
                        flips: Flips::default(),
                    });
                }
                _ => {}
            }
        }
        let mut supplies = Vec::new();
        let mut supply_ceilings = Vec::new();
        for (_, part) in netlist.parts() {
            let pin =
                |name: &str| Ref::Pin(part.name.clone(), Name::new(name).expect("a pin name"));
            match &part.model {
                Model::Chip(model) => {
                    let Some(rated) = crate::chip::pin_ratings(model) else {
                        continue;
                    };
                    for min in rated.supply_mins {
                        supplies.push(SupplyWatch {
                            near: Default::default(),
                            pin: pin(min.pin),
                            column: columns.net(min.net),
                            gnd: columns.net(min.gnd),
                            min: min.min,
                            min_rounded: significant(min.min),
                            clock_hz: min.clock_hz,
                            last_band: None,
                            episode: None,
                            excursion: None,
                            excursion_held: false,
                            began: 0,
                            closed: 0,
                            flips: Flips::default(),
                        });
                    }
                    if let Some(max) = rated.supply_max {
                        supply_ceilings.push(SupplyCeiling::new(
                            pin(max.pin),
                            [columns.net(max.net), columns.net(max.gnd)],
                            max.max,
                            max.abs_max,
                        ));
                    }
                }
                Model::OpAmp(op) => {
                    if let Some(min) = &op.min_supply {
                        let (_, vcc, gnd) = op.common_mode();
                        let min = min.si.get();
                        supplies.push(SupplyWatch {
                            near: Default::default(),
                            pin: pin("vcc"),
                            column: columns.net(vcc),
                            gnd: columns.net(gnd),
                            min,
                            min_rounded: significant(min),
                            clock_hz: None,
                            last_band: None,
                            episode: None,
                            excursion: None,
                            excursion_held: false,
                            began: 0,
                            closed: 0,
                            flips: Flips::default(),
                        });
                    }
                }
                Model::HBridge(bridge) => {
                    for min in bridge.supply_mins() {
                        supplies.push(SupplyWatch {
                            near: Default::default(),
                            pin: pin(min.pin),
                            column: columns.net(min.net),
                            gnd: columns.net(min.gnd),
                            min: min.min,
                            min_rounded: significant(min.min),
                            clock_hz: None,
                            last_band: None,
                            episode: None,
                            excursion: None,
                            excursion_held: false,
                            began: 0,
                            closed: 0,
                            flips: Flips::default(),
                        });
                    }
                    let most = [&bridge.ratings.vs_voltage, &bridge.ratings.vcc_voltage];
                    for ((k, supply), abs) in bridge.supplies().into_iter().zip(most) {
                        let Some(max) = &supply.max else { continue };
                        let nets = [bridge.pins[k], bridge.pins[HBridge::GND]];
                        supply_ceilings.push(SupplyCeiling::new(
                            pin(HBridge::PINS[k]),
                            nets.map(|net| columns.net(net)),
                            max.si.get(),
                            abs.as_ref().map(|abs| abs.si.get()),
                        ));
                    }
                }
                Model::AnalogTempSensor(sensor) => {
                    let vs = columns.net(sensor.pins[0]);
                    let gnd = columns.net(sensor.pins[2]);
                    if let Some(min) = &sensor.supply_min {
                        let min = min.si.get();
                        supplies.push(SupplyWatch {
                            near: Default::default(),
                            pin: pin("vs"),
                            column: vs,
                            gnd,
                            min,
                            min_rounded: significant(min),
                            clock_hz: None,
                            last_band: None,
                            episode: None,
                            excursion: None,
                            excursion_held: false,
                            began: 0,
                            closed: 0,
                            flips: Flips::default(),
                        });
                    }
                    if let Some(max) = &sensor.max_supply {
                        windows.push(Window::new(
                            pin("vs"),
                            [vs, gnd, gnd],
                            None,
                            Some(Ceiling::Fixed(max.si.get())),
                        ));
                    }
                    if let Some(max) = &sensor.supply_max {
                        supply_ceilings.push(SupplyCeiling::new(
                            pin("vs"),
                            [vs, gnd],
                            max.si.get(),
                            sensor.max_supply.as_ref().map(|abs| abs.si.get()),
                        ));
                    }
                }
                Model::LinearRegulator(reg) => {
                    if let Some(max) = &reg.operating_input {
                        supply_ceilings.push(SupplyCeiling::new(
                            pin("in"),
                            [columns.net(reg.pins[0]), columns.net(reg.pins[2])],
                            max.si.get(),
                            reg.max_input.as_ref().map(|abs| abs.si.get()),
                        ));
                    }
                }
                _ => {}
            }
        }
        for watch in &watches {
            if let Read::Gauge { gauge, .. } = watch.read {
                chips[gauge].instant = true;
            }
        }
        let rated = (windows.iter().enumerate())
            .filter(|(_, window)| matches!(window.role, Role::Rated) && window.above.is_some())
            .map(|(k, window)| (window.pin.clone(), k))
            .collect();
        Ratings {
            timing,
            watches,
            behind: behind(&windows),
            lifted: lifted::rails(netlist, actives, gates, columns, &windows),
            windows,
            rated: Arc::new(rated),
            supplies,
            limits,
            drives,
            supply_ceilings,
            chips,
            contacts,
            temperatures: temperature::watches(netlist, columns),
            module_sums: module_sums.into(),
            last: None,
            restarted: false,
            resumed: false,
            curve: Curve::default(),
            decays: Decays::default(),
        }
    }

    /// Seeds each supply watch's initial band from the t = 0 operating point when the rail starts
    /// cleanly off (<= 0.1 V) or in range (>= min), without recording a sample. A rail already in
    /// the low band at t = 0 leaves `last_band` unset so the first accepted sample warns as `Start`.
    pub(crate) fn seed_supplies(&mut self, row: &[Finite]) {
        for supply in &mut self.supplies {
            let (_, band) = supply.read(row);
            if matches!(band, SupplyBand::Off | SupplyBand::On) {
                supply.last_band = Some(band);
            }
        }
    }

    /// The step sampled last restarted at an edge at `at`. Its row holds the state before the edge,
    /// so the next sample holds back to the edge in each filter that [`Self::sample_restart`] gives
    /// no value just after it. A changeover switch of `netlist`
    /// moves at such an edge alone, so every row until the next one reads the contact it has now.
    pub(crate) fn restarted(&mut self, netlist: &Netlist, at: Time) {
        self.restarted = true;
        self.curve.restarted();
        for contacts in &mut self.contacts {
            contacts.slide(netlist, at);
        }
    }

    /// The current sums leaving each chipless polarized module's supply pin, to evaluate through
    /// `Flow` whenever [`Self::reads_module_flow`] is true. Empty when the netlist has none.
    pub(crate) fn module_supply_sums(&self) -> &[Vec<crate::flow::Entering>] {
        &self.module_sums
    }

    /// Whether any chipless polarized module's supply pin sits below its floor at `row` (or did
    /// on the previous sample) and therefore needs its reverse current from `Flow`.
    pub(crate) fn reads_module_flow(&self, row: &[Finite]) -> bool {
        self.windows.iter().any(|window| {
            matches!(window.clamp, FloorClamp::Module(_))
                && (window.diode.under || window.read(row, &self.contacts).below)
        })
    }

    /// The restart solve's `row` at an edge at `at`, the step sampled last, after
    /// [`Self::restarted`]. It reads the state just after the edge, which the step's own row,
    /// from before it, does not. It lasts no time, so only a rating judged on one instant reads
    /// it. That is a peak current or power, and a voltage window, on a pin, on a resistor's drive
    /// or at a supply's operating ceiling. A peak there counts, and one that goes over there went
    /// over at the edge. A sustained rating's filter, a supply episode and a regulator's limit each
    /// need a span, so none reads it as a sample. A filter's input runs on from it.
    pub(crate) fn sample_restart(
        &mut self,
        at: Time,
        row: &[Finite],
        cores: &[active::Core],
        states: &[chip::State],
        actives: Option<&Actives>,
        module_currents: &[f64],
    ) {
        debug_assert!(
            self.restarted && self.last == Some(at),
            "a restart follows the step it is at"
        );
        self.resumed = true;
        for gauge in self.chips.iter_mut().filter(|gauge| gauge.instant) {
            gauge.read(at, row, &cores[gauge.active], states);
        }
        for contacts in &mut self.contacts {
            contacts.read(states);
        }
        let (families, mut step) = self.families_mut(at, None, module_currents);
        step.actives = actives;
        for family in families {
            family.sample_restart(&mut step, row);
        }
        let outside = step.outside;
        self.follow(outside);
        self.follow_rails(row, cores, states);
    }

    /// The highs a record put on a pin, judged by the pin's window.
    pub(crate) fn passed_highs(&mut self, highs: &active::PassedHighs) {
        if let Some(&k) = self.rated.get(&highs.pin) {
            self.windows[k].passed(highs);
        }
    }

    /// Over means a magnitude above the limit, a sustained rating's filter reading above it, or
    /// a voltage outside its window. Each side is compared after both are rounded to 3 significant
    /// digits. The first time over stays; the peak rises. A sample over adds the time until the
    /// next to `over_ps`. `cores` are the active chips' cores whose drive was in force for `row`,
    /// and `states` the chip states. An operating point, [`Timing::Point`], has no duration, so
    /// its DC value fills each filter.
    ///
    /// A sample with no [`StepRows`] counts a change at the sample itself. [`Self::sample_in`] finds
    /// where inside the step it happened.
    pub(crate) fn sample(
        &mut self,
        at: Time,
        row: &[Finite],
        cores: &[active::Core],
        states: &[chip::State],
    ) {
        self.take(at, row, cores, states, None, &[], None);
    }

    /// [`Self::sample`] of the row at the end of an accepted step, whose `rows` solve the step
    /// inside. A rating that goes over or back under, or opens or closes an episode, in the
    /// step changed at the first picosecond its own test reads the change in a row solved there,
    /// and a filter's reading at the picosecond its closed form crosses. So when it went over and
    /// for how long do not depend on the steps the solver took.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sample_in(
        &mut self,
        at: Time,
        row: &[Finite],
        cores: &[active::Core],
        states: &[chip::State],
        actives: &Actives,
        module_currents: &[f64],
        rows: &mut dyn StepRows,
    ) {
        self.take(
            at,
            row,
            cores,
            states,
            Some(actives),
            module_currents,
            Some(rows),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn take(
        &mut self,
        at: Time,
        row: &[Finite],
        cores: &[active::Core],
        states: &[chip::State],
        actives: Option<&Actives>,
        module_currents: &[f64],
        rows: Option<&mut dyn StepRows>,
    ) {
        for gauge in &mut self.chips {
            gauge.read(at, row, &cores[gauge.active], states);
        }
        for contacts in &mut self.contacts {
            contacts.read(states);
        }
        self.decays.known.clear();
        let inside = rows.map(|rows| Inside {
            rows,
            cores,
            states,
        });
        let (families, mut step) = self.families_mut(at, inside, module_currents);
        step.actives = actives;
        for family in families {
            family.sample(&mut step, row);
        }
        let outside = step.outside;
        self.follow(outside);
        self.follow_rails(row, cores, states);
        // Back to a restart that gave no filter its input just after the edge, the inputs there
        // are not known.
        if let Some(last) = self.last.filter(|_| !self.restarted || self.resumed) {
            self.curve.passed(last);
        }
        self.last = Some(at);
        self.restarted = false;
        self.resumed = false;
    }

    /// Follows each window behind a reversed supply, when [`Step::outside`] says one may have moved.
    fn follow(&mut self, outside: bool) {
        if outside {
            for behind in &mut self.behind {
                behind.follow(&self.windows);
            }
        }
    }

    /// Follows each module's own rail, which pull-ups may lift.
    fn follow_rails(&mut self, row: &[Finite], cores: &[active::Core], states: &[chip::State]) {
        for lifted in &mut self.lifted {
            lifted.follow(row, cores, states, &self.windows);
        }
    }

    /// Each family [`Self::sample`] checks on a row, and the step they share. A new field of
    /// [`Ratings`] does not compile until it is named here and in [`Self::families`].
    fn families_mut<'a>(
        &'a mut self,
        at: Time,
        inside: Option<Inside<'a>>,
        module_currents: &'a [f64],
    ) -> ([&'a mut dyn Family; FAMILIES], Step<'a>) {
        let Ratings {
            timing,
            watches,
            windows,
            behind: _,
            lifted: _,
            supplies,
            limits,
            drives,
            supply_ceilings,
            chips,
            contacts,
            temperatures: _,
            module_sums: _,
            rated: _,
            last,
            restarted,
            resumed: _,
            curve,
            decays,
        } = self;
        let step = Step {
            at,
            last: *last,
            restarted: *restarted,
            timing: *timing,
            chips,
            contacts,
            module_currents,
            bend: last.map_or(Bend::default(), |last| curve.bend(last, at)),
            decays,
            actives: None,
            inside,
            outside: false,
        };
        (
            [watches, windows, supplies, limits, drives, supply_ceilings],
            step,
        )
    }

    /// The families of [`Self::families_mut`], to read.
    fn families(&self) -> [&dyn Family; FAMILIES] {
        let Ratings {
            watches,
            windows,
            behind: _,
            lifted: _,
            supplies,
            limits,
            drives,
            supply_ceilings,
            timing: _,
            chips: _,
            contacts: _,
            temperatures: _,
            module_sums: _,
            rated: _,
            last: _,
            restarted: _,
            resumed: _,
            curve: _,
            decays: _,
        } = self;
        [watches, windows, supplies, limits, drives, supply_ceilings]
    }

    /// Each warning a rating here can raise, by its code and the ref it would be about, whether
    /// or not a run raises it.
    pub(crate) fn subjects(&self) -> Vec<(&'static str, Ref)> {
        let mut subjects: Vec<(&'static str, Ref)> = self
            .families()
            .into_iter()
            .flat_map(|family| family.subjects())
            .collect();
        subjects.extend(self.temperatures.iter().map(|watch| watch.subject()));
        subjects
    }

    /// One `rating.*` diagnostic per quantity that went over, plus one `regulator.current_limit`
    /// per regulator held at its current limit, through the last sample.
    pub(crate) fn findings(&self) -> Vec<Diagnostic> {
        let currents = self.watches.iter().filter_map(|watch| {
            let excursion = watch.excursion.clone()?;
            Some(match watch.kind {
                RatingKind::Current => Diagnostic::RatingCurrent(Box::new(excursion)),
                RatingKind::Power => Diagnostic::RatingPower(Box::new(excursion)),
                RatingKind::Voltage => {
                    Diagnostic::RatingVoltage(Box::new(voltage_excursion(excursion)))
                }
            })
        });
        let voltages = self
            .windows
            .iter()
            .enumerate()
            .filter(|&(k, window)| {
                !self.after_breakdown(window)
                    && !self.behind_reversal(k)
                    && !self.said_by_another_supply_pin(k)
            })
            .filter_map(|(k, window)| {
                let mut found = window.finding()?;
                if let Diagnostic::RatingVoltage(excursion) = &mut found
                    && self.lifted.iter().any(|rail| rail.explains(k))
                {
                    excursion.limit = VoltageLimit::PulledUp;
                }
                Some(found)
            });
        let supplies = self
            .supplies
            .iter()
            .filter_map(|supply| Some(Diagnostic::RatingSupplyLow(supply.finding()?)));
        let limits = self
            .limits
            .iter()
            .filter_map(|limit| Some(Diagnostic::RegulatorCurrentLimit(limit.excursion.clone()?)));
        let drives = self.drives.iter().filter_map(|drive| {
            Some(Diagnostic::RatingVoltage(Box::new(
                drive.excursion.clone()?,
            )))
        });
        let ceilings = self.supply_ceilings.iter().filter_map(|ceiling| {
            Some(Diagnostic::RatingVoltage(Box::new(
                ceiling.excursion.clone()?,
            )))
        });
        currents
            .chain(voltages)
            .chain(supplies)
            .chain(limits)
            .chain(drives)
            .chain(ceilings)
            .collect()
    }

    /// Whether window `k` is a supply pin of a chip that has another one, before it here, on the
    /// same net with the same limits, such as a sensor's core and I/O supplies on one rail. The
    /// two read alike, and one warning says it.
    fn said_by_another_supply_pin(&self, k: usize) -> bool {
        let window = &self.windows[k];
        let Ref::Pin(part, _) = &window.pin else {
            return false;
        };
        let supply = |w: &Window| w.column == w.vcc && matches!(w.role, Role::Rated);
        supply(window)
            && self.windows[..k].iter().any(|other| {
                supply(other)
                    && matches!(&other.pin, Ref::Pin(name, _) if name == part)
                    && (other.column, other.gnd) == (window.column, window.gnd)
                    && (other.below, other.above) == (window.below, window.above)
            })
    }

    /// Whether `window` is a transistor's pair that went over after its collector or drain did.
    fn after_breakdown(&self, window: &Window) -> bool {
        let (Role::Between { .. }, Some(own), Ref::Pin(part, _)) =
            (&window.role, &window.excursion, &window.pin)
        else {
            return false;
        };
        self.windows.iter().any(|other| {
            matches!(
                &other.role,
                Role::Between {
                    breaks_down: true,
                    ..
                }
            ) && matches!(&other.pin, Ref::Pin(name, _) if name == part)
                && other
                    .excursion
                    .as_ref()
                    .is_some_and(|broken| broken.first < own.first)
        })
    }

    /// Whether window `k` was outside only because a supply is reversed, which that supply's own
    /// warning says. Each of its spells outside fell within one where the supply was under its
    /// ground, and it read what a reversal causes: another supply pin reversed with it, a pin
    /// under the ground of a chip with no supply, or a pair of a transistor's pins no further
    /// apart than the reversal. One window that saw more than that is not silenced.
    fn behind_reversal(&self, k: usize) -> bool {
        let window = &self.windows[k];
        if window.excursion.is_none() {
            return false;
        }
        let explained = |b: &&Behind| !b.apart;
        self.behind.iter().filter(explained).any(|b| {
            if b.window != k {
                return false;
            }
            let past = b.past || b.went_past();
            let harmed = self.windows[b.supply].diode.harmed;
            match &window.role {
                // Of two reversed together the lower one warns, since each part between them and
                // the supply takes them closer to ground. Of two at one voltage the first one warns.
                Role::Reversed { .. } => {
                    let reversed = &self.windows[b.supply];
                    let together = (self.behind.iter().filter(explained))
                        .any(|back| (back.window, back.supply) == (b.supply, k));
                    let peak = |w: &Window| w.excursion.as_ref().map_or(0.0, |found| found.peak);
                    harmed
                        && match together {
                            true => (peak(reversed), b.supply) < (peak(window), k),
                            false => reversed.takes_down(window),
                        }
                }
                // One that only a dip caused went no further past the dip than its part allows.
                Role::Rated => !window.own_fault && (harmed || !past),
                Role::InputRange { .. } => !window.own_fault,
                Role::Between { .. } => !past,
            }
        })
    }

    /// Each held reading within the near band of its limit, on its safe side, through the last
    /// sample of a run.
    pub(crate) fn near(&self) -> Vec<Near> {
        let watches = self.watches.iter().filter_map(|watch| {
            let limit = match watch.kind {
                RatingKind::Current => Limit::Current,
                RatingKind::Power => Limit::Power,
                RatingKind::Voltage => Limit::OperatingHigh,
            };
            watch.near.near(limit, (&watch.quantity, None))
        });
        // A pin's floors and ceilings, which split a window whose near bands overlap.
        let mut limits: Vec<(Limit, Reading, &Approach)> = Vec::new();
        for window in &self.windows {
            let (high, over) = match &window.role {
                Role::InputRange { .. } => (Limit::OperatingHigh, None),
                Role::Between { over, .. } => (Limit::VoltageHigh, Some(over)),
                Role::Rated | Role::Reversed { .. } => (Limit::VoltageHigh, None),
            };
            let reading = (&window.pin, over);
            limits.push((Limit::VoltageLow, reading, &window.near.low));
            limits.push((high, reading, &window.near.high));
        }
        for supply in &self.supplies {
            limits.push((Limit::SupplyMin, (&supply.pin, None), &supply.near));
        }
        for ceiling in &self.supply_ceilings {
            limits.push((Limit::OperatingHigh, (&ceiling.pin, None), &ceiling.near));
        }
        watches.chain(crate::near::split(&limits)).collect()
    }

    /// Each sustained rating with no peak limit over now, through the last sample: that sample
    /// is over the rating, the average over [`RECENT_PS`] is over it too, and the filter has not
    /// crossed, so no finding names the rating yet. While the run is younger than
    /// [`RECENT_PS`] that average runs from the first sample, and at the first sample it is
    /// that sample. A diode or zener power rating is never over now: its current peak warns at
    /// once past the surge, and the power filter warns when the heat crosses.
    fn over_now(&self) -> impl Iterator<Item = Diagnostic> + '_ {
        self.watches.iter().filter_map(|watch| {
            let heat = watch.heat.as_ref()?;
            let recent = heat.recent.as_ref()?;
            let since = watch.since?;
            let at = self.last?;
            if watch.excursion.is_some()
                || !exceeds_rounded(recent.since_origin(), watch.limit_rounded)
            {
                return None;
            }
            let held = heat.filter.held_ps(watch.limit)?;
            let excursion = Excursion {
                quantity: watch.quantity.clone(),
                limit: watch.limit,
                peak: heat.filter.reading(),
                peak_at: at,
                first: since,
                over_ps: Some(at.as_ps() - since.as_ps()),
                basis: watch.basis,
                sample: watch.last,
                held_ps: NonZeroU64::new(held.max(1)),
                characterized: watch.characterized,
                supply: None,
            };
            Some(match watch.kind {
                RatingKind::Current => Diagnostic::RatingCurrent(Box::new(excursion)),
                RatingKind::Power => Diagnostic::RatingPower(Box::new(excursion)),
                RatingKind::Voltage => {
                    Diagnostic::RatingVoltage(Box::new(voltage_excursion(excursion)))
                }
            })
        })
    }

    /// [`Self::findings`] and each rating [`Self::over_now`], through `probe` when it is after
    /// the last sample: the time, the row there, and the cores whose drive the row was solved
    /// with. A probe is not kept, so the next accepted step samples as though it had not run.
    pub(crate) fn now(
        &self,
        probe: Option<Sample>,
        rows: Option<&mut dyn StepRows>,
    ) -> Vec<Diagnostic> {
        match self.through(probe, rows) {
            Through::Last => self.found(),
            Through::Probed(ratings) => ratings.found(),
            Through::Quiet => Vec::new(),
        }
    }

    /// Each supply pin's [`SupplyMark`], through `probe` as [`Self::now`] reads it.
    pub(crate) fn supply_marks(
        &self,
        probe: Option<Sample>,
        rows: Option<&mut dyn StepRows>,
    ) -> Vec<SupplyMark> {
        match self.through(probe, rows) {
            Through::Last | Through::Quiet => self.marks(),
            Through::Probed(ratings) => ratings.marks(),
        }
    }

    fn found(&self) -> Vec<Diagnostic> {
        let mut found = self.findings();
        found.extend(self.over_now());
        found
    }

    fn marks(&self) -> Vec<SupplyMark> {
        self.supplies
            .iter()
            .map(|supply| SupplyMark {
                pin: supply.pin.clone(),
                began: supply.began,
                closed: supply.closed,
                open: supply.episode.is_some(),
            })
            .collect()
    }

    /// The ratings through `probe`. A probe that is not after the last sample reads them as
    /// they are. When [`Self::quiet_after`] says a sample there would find nothing, nothing is
    /// copied. Otherwise a copy samples it, inside `rows` when given.
    fn through(&self, probe: Option<Sample>, rows: Option<&mut dyn StepRows>) -> Through {
        let Some((at, row, cores, states, actives, module_currents)) =
            probe.filter(|&(at, ..)| self.last.is_none_or(|last| at > last))
        else {
            return Through::Last;
        };
        let quiet = self.quiet_after(at, row, cores, states);
        if quiet && !cfg!(debug_assertions) {
            return Through::Quiet;
        }
        let mut ratings = self.clone();
        ratings.take(at, row, cores, states, actives, module_currents, rows);
        if !quiet {
            return Through::Probed(Box::new(ratings));
        }
        // Only a debug build gets here. It samples the copy anyway, to check the quiet answer.
        let found = ratings.found();
        assert!(found.is_empty(), "a quiet probe found {found:?}");
        assert_eq!(
            ratings.marks(),
            self.marks(),
            "a quiet probe moved a supply mark"
        );
        Through::Quiet
    }

    /// Nothing is over now, and a sample of `row` at `at` would leave nothing over and open no
    /// supply episode: each family is [`Family::quiet`] there. It changes nothing.
    fn quiet_after(
        &self,
        at: Time,
        row: &[Finite],
        cores: &[active::Core],
        states: &[chip::State],
    ) -> bool {
        let mut chips = self.chips.clone();
        for gauge in &mut chips {
            gauge.read(at, row, &cores[gauge.active], states);
        }
        let mut contacts = self.contacts.clone();
        for contacts in &mut contacts {
            contacts.read(states);
        }
        let mut step = Step {
            at,
            last: self.last,
            restarted: self.restarted,
            timing: self.timing,
            chips: &chips,
            contacts: &contacts,
            module_currents: &[],
            bend: (self.last).map_or(Bend::default(), |last| self.curve.bend(last, at)),
            decays: &mut Decays::default(),
            actives: None,
            inside: None,
            outside: false,
        };
        self.families()
            .into_iter()
            .all(|family| family.quiet(&mut step, row))
    }
}

/// What [`Ratings::through`] found at a probe.
enum Through {
    /// The probe is not after the last sample, so the ratings read as they are.
    Last,
    /// A copy that sampled the probe.
    Probed(Box<Ratings>),
    /// A sample at the probe finds nothing over and moves no supply mark.
    Quiet,
}

/// How many families [`Ratings::families`] lists.
const FAMILIES: usize = 6;

/// What one sample's families read besides the row.
struct Step<'a> {
    at: Time,
    /// The sample before, if any.
    last: Option<Time>,
    /// The sample before restarted at an edge, so this one holds back to it.
    restarted: bool,
    timing: Timing,
    /// Each rated chip's currents in the row.
    chips: &'a [Gauge],
    /// Each relay's and changeover switch's contacts at the row.
    contacts: &'a [Pair],
    /// Current coming back out of each chipless polarized module's supply pin, from `Flow`.
    module_currents: &'a [f64],
    /// How each filter's input and each clamp's current bends in the step to this sample.
    bend: Bend,
    decays: &'a mut Decays,
    /// The active chips, which tell a window when its line of an I2C bus of records would be low.
    /// `None` in a quiet check.
    actives: Option<&'a Actives>,
    /// The rows inside the step. `None` at an operating point, in a quiet check, and for a
    /// sample with nothing to solve them on.
    inside: Option<Inside<'a>>,
    /// A window is outside at this sample, or a supply under its ground, or was at the one before.
    outside: bool,
}

/// The rows inside a step, and the cores and chip states a gauge reads them with.
struct Inside<'a> {
    rows: &'a mut dyn StepRows,
    cores: &'a [active::Core],
    states: &'a [chip::State],
}

/// What a gauge reads a row with: the gauges, the cores and the chip states.
#[derive(Clone, Copy)]
struct Gauges<'a> {
    chips: &'a [Gauge],
    contacts: &'a [Pair],
    cores: &'a [active::Core],
    states: &'a [chip::State],
}

impl<'a> Step<'a> {
    /// The sample before when it restarted, which this one holds back to.
    fn back(&self) -> Option<Time> {
        self.restarted.then_some(self.last).flatten()
    }

    /// What a gauge reads a row inside the step with.
    fn gauges(&self) -> Option<Gauges<'a>> {
        self.inside.as_ref().map(|inside| Gauges {
            chips: self.chips,
            contacts: self.contacts,
            cores: inside.cores,
            states: inside.states,
        })
    }

    /// Where inside the step `test` turns to `want`, which it reads on `row` and did not at the
    /// sample before: [`locate::cross`]. The row before a run's first sample is the operating
    /// point's, which holds each capacitor, so that step starts as one after a restart does.
    /// `None` with no rows to solve.
    fn cross(
        &mut self,
        flips: &mut Flips,
        row: &[Finite],
        want: bool,
        test: impl FnMut(Time, &[Finite]) -> (bool, f64),
    ) -> Option<Time> {
        if self.timing == Timing::Point {
            return None;
        }
        let edge = self.restarted || self.last.is_none();
        let inside = self.inside.as_mut()?;
        debug_assert_eq!(
            self.last.unwrap_or(Time::ZERO),
            inside.rows.start(),
            "a step's rows start at the sample before"
        );
        Some(locate::cross(
            &mut *inside.rows,
            flips,
            self.at,
            row,
            edge,
            want,
            test,
        ))
    }

    /// Adds the time over inside this step to `over_ps`, for a rating that was over at the
    /// sample before, `was`, and is `over` now. When the two differ it changed at `change`, or
    /// at this sample when that is `None`, as though each sample held until the next. Returns
    /// when the time over in this step began: `change` for a rating that went over in it, and
    /// this sample otherwise.
    fn count(
        &self,
        was: bool,
        over: bool,
        change: Option<Time>,
        over_ps: Option<&mut u64>,
    ) -> Time {
        if let (Some((from, to)), Some(over_ps)) = (self.span(was, over, change), over_ps) {
            *over_ps += to.as_ps().saturating_sub(from.as_ps());
        }
        match change {
            Some(change) if over && !was => change,
            _ => self.at,
        }
    }

    /// From when to when it was over in this step, as [`Self::count`] says.
    fn span(&self, was: bool, over: bool, change: Option<Time>) -> Option<(Time, Time)> {
        let change = change.unwrap_or(self.at);
        match (was, over) {
            (true, true) => Some((self.last?, self.at)),
            (false, true) => Some((change, self.at)),
            (true, false) => Some((self.last?, change)),
            (false, false) => None,
        }
    }
}

/// One rated thing a sample checks on its row.
trait Rated {
    fn sample(&mut self, step: &mut Step, row: &[Finite]);

    /// [`Self::sample`] of a restart row, [`Ratings::sample_restart`], for a rating judged on
    /// one instant. One judged on a span does nothing.
    fn sample_restart(&mut self, step: &mut Step, row: &[Finite]);

    /// It has nothing to report and no supply episode open, and a sample of `row` would leave
    /// it so. It reads `row` through the same method [`Self::sample`] reads it with, and
    /// changes nothing.
    fn quiet(&self, step: &mut Step, row: &[Finite]) -> bool;

    /// The code of the warning it raises, and the ref that warning is about.
    fn subject(&self) -> (&'static str, Ref);
}

/// Every rated thing of one kind.
trait Family {
    fn sample(&mut self, step: &mut Step, row: &[Finite]);
    fn sample_restart(&mut self, step: &mut Step, row: &[Finite]);
    fn quiet(&self, step: &mut Step, row: &[Finite]) -> bool;
    fn subjects(&self) -> Vec<(&'static str, Ref)>;
    #[cfg(test)]
    fn len(&self) -> usize;
}

impl<T: Rated> Family for Vec<T> {
    fn sample(&mut self, step: &mut Step, row: &[Finite]) {
        for rated in self {
            rated.sample(step, row);
        }
    }

    fn sample_restart(&mut self, step: &mut Step, row: &[Finite]) {
        for rated in self {
            rated.sample_restart(step, row);
        }
    }

    fn quiet(&self, step: &mut Step, row: &[Finite]) -> bool {
        self.iter().all(|rated| rated.quiet(step, row))
    }

    fn subjects(&self) -> Vec<(&'static str, Ref)> {
        self.iter().map(Rated::subject).collect()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        Vec::len(self)
    }
}

/// What a watch reads in one row without mutating it.
struct WatchReading {
    /// `reading` is over the rating.
    over: bool,
    /// `sample` is over the rating.
    sample_over: bool,
}

impl Watch {
    fn read(&self, step: &mut Step, row: &[Finite]) -> WatchReading {
        let sample = magnitude(self, step, row);
        let back = step.back().is_some();
        let reading = match (&self.heat, step.timing) {
            (Some(heat), Timing::Run) => {
                let value = stored(heat.filter.average, sample);
                let ramp = heat.filter.ramp_stored(step.at, value, back, step.bend);
                let mut filter = heat.filter.clone();
                filter.take_stored(step.at, value, ramp.as_ref(), step.decays)
            }
            _ => sample,
        };
        WatchReading {
            over: exceeds_rounded(reading, self.limit_rounded),
            sample_over: exceeds_rounded(sample, self.limit_rounded),
        }
    }
}

impl Watch {
    /// Where inside the step this watch's sample turns to `want` against its limit.
    fn cross_sample(&mut self, step: &mut Step, row: &[Finite], want: bool) -> Option<Time> {
        let gauges = step.gauges();
        let (read, limit) = (self.read, self.limit_rounded);
        let edge = rounded_up(limit);
        step.cross(&mut self.flips, row, want, |at, row| {
            let magnitude = match read {
                Read::Column(column) => row[column].get().abs(),
                Read::Given(column) => (-row[column].get()).max(0.0),
                Read::Gauge { gauge, k } => {
                    gauges.map_or(0.0, |gauges| gauges.current(gauge, k, at, row))
                }
                Read::Contact { pair, k } => {
                    gauges.map_or(0.0, |gauges| gauges.contacts[pair].current(k, row).abs())
                }
            };
            (exceeds_rounded(magnitude, limit), magnitude - edge)
        })
    }
}

impl Rated for Watch {
    fn subject(&self) -> (&'static str, Ref) {
        let code = match self.kind {
            RatingKind::Current => "rating.current",
            RatingKind::Power => "rating.power",
            RatingKind::Voltage => "rating.voltage",
        };
        (code, self.quantity.clone())
    }

    fn sample(&mut self, step: &mut Step, row: &[Finite]) {
        let was = self.over;
        let sample = magnitude(self, step, row);
        let back = step.back().is_some();
        let (reading, ramp) = match (&mut self.heat, step.timing) {
            (Some(heat), Timing::Run) => {
                let value = stored(heat.filter.average, sample);
                let ramp = heat.filter.ramp_stored(step.at, value, back, step.bend);
                let reading = heat
                    .filter
                    .take_stored(step.at, value, ramp.as_ref(), step.decays);
                if let Some(recent) = &mut heat.recent {
                    recent.take(step.at, sample, ramp.as_ref());
                }
                (reading, ramp)
            }
            _ => (sample, None),
        };
        let over = exceeds_rounded(reading, self.limit_rounded);
        let sample_over = exceeds_rounded(sample, self.limit_rounded);
        if step.timing == Timing::Run {
            self.near
                .sample(step.at, sample, self.limit, self.limit - sample, self.limit);
        }
        // A sustained rating's reading is its filter's, whose closed form says when it crossed.
        let change = match (&self.heat, &ramp) {
            _ if was == over => None,
            (Some(heat), Some(ramp)) => Some(heat.filter.cross(ramp, self.limit_rounded, over)),
            (Some(_), None) => None,
            (None, _) => self.cross_sample(step, row, over),
        };
        let first = step.count(
            was,
            over,
            change,
            self.excursion.as_mut().and_then(|e| e.over_ps.as_mut()),
        );
        self.last = sample;
        if !sample_over {
            self.since = None;
        } else if self.since.is_none() {
            // Only a rating that can be over now, [`Ratings::over_now`], reads `since`.
            let early = self.excursion.is_none()
                && self.heat.as_ref().is_some_and(|heat| heat.recent.is_some());
            let crossed = if early {
                self.cross_sample(step, row, true)
            } else {
                None
            };
            let held = step
                .back()
                .filter(|_| self.heat.is_some())
                .unwrap_or(step.at);
            self.since = Some(crossed.unwrap_or(held));
        }
        self.over = over;
        let crest = match &self.heat {
            Some(heat) if over || (was && self.excursion.is_some()) => {
                heat.filter.crest(ramp.as_ref())
            }
            _ => None,
        };
        // A filter's reading peaks where the quantity, on its way down, meets it, so there the
        // quantity's own value is the reading.
        let (peak_at, reading, sample) = match crest {
            Some((at, crest)) => (at, crest, crest),
            None => (step.at, reading, sample),
        };
        if !over {
            if let Some(excursion) = &mut self.excursion
                && was
                && reading > excursion.peak
            {
                excursion.peak = reading;
                excursion.peak_at = peak_at;
                excursion.sample = sample;
            }
            return;
        }
        let supply = match (&self.source, self.read) {
            (Some((v, level)), Read::Column(i)) => {
                let level = Side::Before.level(level, step.at);
                Some(supply_load(level, row[*v].get(), row[i].get()))
            }
            _ => None,
        };
        // A limit that takes time to act peaks before the voltage falls, and the fall is the news.
        if let Some(excursion) = &mut self.excursion
            && supply == Some(SupplyLoad::AtLimit)
        {
            excursion.supply = supply;
        }
        match &mut self.excursion {
            None => {
                self.excursion = Some(Excursion {
                    quantity: self.quantity.clone(),
                    limit: self.limit,
                    peak: reading,
                    peak_at,
                    first,
                    over_ps: step
                        .timing
                        .over_ps()
                        .map(|_| step.at.as_ps() - first.as_ps()),
                    basis: self.basis,
                    sample,
                    held_ps: None,
                    characterized: self.characterized,
                    supply,
                });
            }
            Some(excursion) if reading > excursion.peak => {
                excursion.peak = reading;
                excursion.peak_at = peak_at;
                excursion.sample = sample;
                if excursion.supply != Some(SupplyLoad::AtLimit) {
                    excursion.supply = supply;
                }
            }
            Some(_) => {}
        }
    }

    /// A sustained rating's filter takes no time here. The row says where its input starts from
    /// after the edge.
    fn sample_restart(&mut self, step: &mut Step, row: &[Finite]) {
        if self.heat.is_none() {
            self.sample(step, row);
            return;
        }
        let magnitude = magnitude(self, step, row);
        if let Some(heat) = &mut self.heat {
            heat.filter.after_edge(magnitude);
            if let Some(recent) = &mut heat.recent {
                recent.after_edge(magnitude);
            }
        }
    }

    /// A sample over the rating is not quiet on a watch with an over-now average, which may be
    /// over too, [`Ratings::over_now`].
    fn quiet(&self, step: &mut Step, row: &[Finite]) -> bool {
        if self.excursion.is_some() {
            return false;
        }
        let reading = self.read(step, row);
        let early = self.heat.as_ref().is_some_and(|heat| heat.recent.is_some());
        !reading.over && !(early && reading.sample_over)
    }
}

impl DiodeLoad {
    /// Integrates current through a pin's ground diode (or out of a chipless module's supply pin)
    /// over this step while `under` its floor. `change` is the located crossing when `under`
    /// flipped inside the step. Returns whether the spell under the floor crossed the harm bar.
    fn sample(
        &mut self,
        step: &Step,
        volts: f64,
        under: bool,
        change: Option<Time>,
        clamp: &FloorClamp,
    ) -> bool {
        // Above its floor on both ends a clamp has no charge to add and none to drop.
        if !under && !self.under && step.last.is_some() {
            return false;
        }
        let amps = match clamp {
            FloorClamp::None => return under,
            FloorClamp::Diode { .. } => package_diode::amps(volts),
            FloorClamp::Module(slot) => step
                .module_currents
                .get(*slot)
                .copied()
                .unwrap_or(0.0)
                .max(0.0),
        };
        let was_under = self.under;
        let before = std::mem::replace(&mut self.amps, amps);
        let span = step.span(was_under, under, change);
        if let Some((from, to)) = span {
            let ps = to.as_ps().saturating_sub(from.as_ps());
            let a = if was_under { before } else { 0.0 };
            let b = if under { amps } else { 0.0 };
            // The average a sustained rating's filter takes. A sample from before the spell is
            // past the corner where the current began, so the curve reads none.
            let bend = if was_under && under && step.bend.within(self.known) {
                step.bend.of(&self.before, a, b)
            } else {
                0.0
            };
            self.coulombs += ((a + b) / 2.0 + bend) * ps as f64 / 1e12;
        }
        if !under {
            self.known = 0;
        } else if was_under && step.last.is_some_and(|last| step.at > last) {
            let [first, second, _] = self.before;
            self.before = [before, first, second];
            self.known = (self.known + 1).min(KEPT);
        }
        let crossed = match clamp {
            FloorClamp::None => under,
            FloorClamp::Diode { blocked: true } => under && volts < -BLOCKED_REVERSED_V,
            FloorClamp::Diode { blocked: false } => {
                // The first sample reads the operating point, whose current is steady.
                self.coulombs > HARMLESS_C || step.last.is_none() && self.amps > DIODE_STEADY_A
            }
            FloorClamp::Module(_) => {
                // A chipless board may block reverse current (e.g. an LED or transistor), so a
                // reversed supply at the operating point or past `BLOCKED_REVERSED_V` counts at
                // once; a shallower dip counts once 10 nC has come back out of its supply pin.
                self.coulombs > HARMLESS_C
                    || under && volts < -BLOCKED_REVERSED_V
                    || step.last.is_none() && under
            }
        };
        let harmed = self.spell_harmed || crossed;
        self.harmed |= harmed;
        self.under = under;
        if under {
            self.spell_harmed = harmed;
        } else {
            self.coulombs = 0.0;
            self.spell_harmed = false;
        }
        harmed
    }
}

impl Window {
    /// `nets` are the columns of the pin, of the supply [`Ceiling::OverSupply`] reads, and of
    /// the pin the voltage is over.
    fn new(pin: Ref, nets: [usize; 3], below: Option<f64>, above: Option<Ceiling>) -> Window {
        let [column, vcc, gnd] = nets;
        Window {
            pin,
            column,
            vcc,
            gnd,
            below,
            above,
            worst: 0.0,
            over: false,
            excursion: None,
            flips: Flips::default(),
            role: Role::Rated,
            floor_elsewhere: false,
            volts: 0.0,
            began: Time::ZERO,
            until: Time::ZERO,
            ended: false,
            own_fault: false,
            diode: DiodeLoad::default(),
            clamp: FloorClamp::None,
            under: Under {
                now: false,
                began: Time::ZERO,
                until: Time::ZERO,
                ended: false,
                flips: Flips::default(),
            },
            hold_ps: 0,
            spell: None,
            near: WindowNear::default(),
            line: None,
            waits: false,
        }
    }

    fn finding(&self) -> Option<Diagnostic> {
        let excursion = self.excursion.clone()?;
        Some(match self.role {
            Role::Reversed { .. } if !self.diode.harmed => return None,
            Role::Reversed { blocked, rated, .. } => {
                Diagnostic::RatingSupplyReversed(ReversedExcursion {
                    pin: excursion.pin,
                    floor: excursion.low.expect("a reversed supply has a floor"),
                    voltage: excursion.peak,
                    peak_at: excursion.peak_at,
                    first: excursion.first,
                    over_ps: excursion.over_ps,
                    rated,
                    blocked,
                })
            }
            _ => Diagnostic::RatingVoltage(Box::new(excursion)),
        })
    }

    fn sample_near(&mut self, at: Time, reading: &WindowReading) {
        if matches!(self.role, Role::Reversed { .. }) {
            return;
        }
        // A floor and a ceiling over the supply take the share of the rail margin, and a
        // fixed ceiling the share of itself.
        if let (Some(low), Some(margin)) = (reading.low, self.below) {
            self.near
                .low
                .sample(at, reading.v, low, reading.v - low, margin);
        }
        if let (Some(high), Some(ceiling)) = (reading.high, self.above) {
            let scale = match ceiling {
                Ceiling::OverSupply(margin) => margin,
                Ceiling::Fixed(volts) => volts,
            };
            self.near
                .high
                .sample(at, reading.v, high, high - reading.v, scale);
        }
    }

    /// Whether a `reading` outside is this pin's own fault, with its part's supply at `supply`.
    fn blame(&mut self, reading: &WindowReading, supply: f64) {
        // A ceiling set over the supply falls under ground with it, which is no over-voltage.
        let over_ground = match self.above {
            Some(Ceiling::OverSupply(margin)) => exceeds_rounded(reading.v, margin.max(0.0)),
            _ => reading.above,
        };
        self.own_fault |= over_ground || supply > SUPPLY_UNPOWERED_V;
    }

    /// The highs a record put on the pin, which no row shows, as the samples of their edges
    /// would count them.
    fn passed(&mut self, highs: &active::PassedHighs) {
        let reading = self.judge(highs.volts, highs.supply, true, true);
        self.sample_near(highs.first, &reading);
        if !reading.above {
            // The rows between hold the line's low, and a high inside the window ends that.
            if self.over
                && !reading.below
                && let Some(over_ps) = self.excursion.as_mut().and_then(|e| e.over_ps.as_mut())
            {
                *over_ps = over_ps.saturating_sub(highs.width_ps);
            }
            return;
        }
        self.until = self.until.max(highs.last);
        self.blame(&reading, highs.supply);
        if let Some(excursion) = &mut self.excursion {
            excursion.first = excursion.first.min(highs.first);
            if let Some(over_ps) = &mut excursion.over_ps {
                *over_ps += highs.width_ps;
            }
        }
        let found = VoltageExcursion {
            pin: self.pin.clone(),
            over: None,
            low: reading.low,
            high: reading.high,
            peak: reading.v,
            peak_at: highs.first,
            first: highs.first,
            over_ps: Some(highs.width_ps),
            limit: VoltageLimit::Rated,
        };
        merge(
            &mut self.excursion,
            &mut self.worst,
            found,
            reading.margin(),
        );
    }

    /// Follows the supply's spells under its ground, at `volts` in `row`.
    fn sample_under(&mut self, step: &mut Step, row: &[Finite], volts: f64) {
        let past = |volts: f64| -SUPPLY_UNPOWERED_V - volts;
        let was = self.under.now;
        let now = past(volts) > 0.0;
        self.under.now = now;
        self.under.ended = was && !now;
        step.outside |= was || now;
        if was == now {
            return;
        }
        let contacts = step.contacts;
        let mut flips = self.under.flips;
        let change = step.cross(&mut flips, row, now, |_, row| {
            let past = past(self.read(row, contacts).v);
            (past > 0.0, past)
        });
        self.under.flips = flips;
        let change = change.unwrap_or(step.at);
        if now {
            self.under.began = change;
        } else {
            self.under.until = change;
        }
    }

    /// Whether this supply takes `other` under ground with it: a supply pin of the same chip, or
    /// one it feeds inside its scene part.
    fn takes_down(&self, other: &Window) -> bool {
        let same_chip = match (&self.pin, &other.pin) {
            (Ref::Pin(own, _), Ref::Pin(part, _)) => own == part,
            _ => false,
        };
        let feeds =
            matches!(&self.role, Role::Reversed { feeds, .. } if feeds.contains(&other.column));
        self.gnd == other.gnd && (same_chip || feeds)
    }

    /// Ends the spell not yet held, and keeps it when it held for `hold_ps` by `at` or when a
    /// clamped spell crossed its charge limit.
    fn settle(&mut self, at: Time, clamped_harmed: bool) {
        let ready = |spell: &mut Spell| match self.clamp {
            FloorClamp::None => {
                at.as_ps().saturating_sub(spell.excursion.first.as_ps()) >= self.hold_ps
            }
            _ => clamped_harmed,
        };
        let Some(spell) = self.spell.take_if(ready) else {
            return;
        };
        if let (Some(over_ps), Some(more)) = (
            self.excursion.as_mut().and_then(|e| e.over_ps.as_mut()),
            spell.excursion.over_ps,
        ) {
            *over_ps += more;
        }
        merge(
            &mut self.excursion,
            &mut self.worst,
            spell.excursion,
            spell.worst,
        );
    }
}

/// Keeps the reading farther outside its window, `past` it by the most, with the earlier start.
fn merge(
    into: &mut Option<VoltageExcursion>,
    worst: &mut f64,
    reading: VoltageExcursion,
    past: f64,
) {
    match into {
        None => {
            *worst = past;
            *into = Some(reading);
        }
        Some(excursion) if past > *worst => {
            *worst = past;
            excursion.low = reading.low;
            excursion.high = reading.high;
            excursion.peak = reading.peak;
            excursion.peak_at = reading.peak_at;
        }
        Some(_) => {}
    }
}

impl Rated for Window {
    fn subject(&self) -> (&'static str, Ref) {
        let code = match self.role {
            Role::Reversed { .. } => "rating.supply_reversed",
            _ => "rating.voltage",
        };
        (code, self.pin.clone())
    }

    fn sample(&mut self, step: &mut Step, row: &[Finite]) {
        let was = self.over;
        let contacts = step.contacts;
        let reading = self.read(row, contacts);
        if step.timing == Timing::Run {
            self.sample_near(step.at, &reading);
        }
        let mut over = reading.over();
        let waits = std::mem::take(&mut self.waits);
        let mut change = if (was || waits) == over {
            None
        } else {
            let mut flips = self.flips;
            let change = step.cross(&mut flips, row, over, |_, row| {
                let reading = self.read(row, contacts);
                (reading.over(), reading.margin())
            });
            self.flips = flips;
            change
        };
        // A line that runs as records stays outside in the solution through its lows, which are no
        // time over. One that goes outside in a low does so at its next rise.
        let last = step.last.unwrap_or(step.at);
        let lows = (self.line.zip(step.actives))
            .filter(|_| was || over)
            .map(|((slot, line), actives)| {
                let [scl, sda] = actives.i2c_low_spans(slot, last, step.at);
                if line == 0 { scl } else { sda }
            })
            .unwrap_or_default();
        if over && !was {
            let from = if waits {
                last
            } else {
                change.unwrap_or(step.at)
            };
            let low = (lows.iter()).find(|&&(start, end)| start <= from && from < end);
            let rise = low.map_or(from, |&(_, end)| end);
            self.waits = rise > step.at;
            over = !self.waits;
            change = Some(rise);
        }
        let low_ps = |from, to| crate::mcu::low_ps(&lows, from, to);
        let counted = match &mut self.spell {
            Some(spell) => Some(&mut spell.excursion),
            None => self.excursion.as_mut(),
        };
        let mut over_ps = counted.and_then(|excursion| excursion.over_ps.as_mut());
        let first = step.count(was, over, change, over_ps.as_deref_mut());
        if let (Some(over_ps), Some((from, to))) = (over_ps, step.span(was, over, change)) {
            *over_ps -= low_ps(from, to);
        }
        self.over = over;
        self.ended = was && !over;
        self.volts = reading.v;
        step.outside |= was || over;
        if over && !was {
            self.began = first;
        }
        let below_clamped = !matches!(self.clamp, FloorClamp::None) && reading.below;
        let clamped_harmed = if matches!(self.clamp, FloorClamp::None) {
            false
        } else {
            self.diode
                .sample(step, reading.v, below_clamped, change, &self.clamp)
        };
        if matches!(self.role, Role::Reversed { .. }) {
            self.sample_under(step, row, reading.v);
        }
        if over {
            self.until = step.at;
            let supply = row[self.vcc].get() - row[self.gnd].get();
            self.blame(&reading, supply);
        } else if was {
            self.until = change.unwrap_or(step.at);
        }
        if !over {
            self.settle(change.unwrap_or(step.at), clamped_harmed);
            self.spell = None;
            return;
        }
        // If a pin jumped straight from a harmless below-ground spell to above its ceiling, drop
        // the unharmed below-ground spell before recording the positive over-voltage.
        if !below_clamped && !matches!(self.clamp, FloorClamp::None) {
            self.settle(change.unwrap_or(step.at), clamped_harmed);
            self.spell = None;
        }
        let past = reading.margin();
        let found = VoltageExcursion {
            pin: self.pin.clone(),
            over: match &self.role {
                Role::Between { over, .. } => Some(over.clone()),
                _ => None,
            },
            low: reading.low,
            high: reading.high,
            peak: reading.v,
            peak_at: step.at,
            first,
            over_ps: step
                .timing
                .over_ps()
                .map(|_| step.at.as_ps() - first.as_ps() - low_ps(first, step.at)),
            limit: match &self.role {
                Role::InputRange { with, .. } => VoltageLimit::InputRange {
                    with: with.as_ref().map(|(pin, _)| pin.clone()),
                },
                _ => VoltageLimit::Rated,
            },
        };
        let holds =
            self.hold_ps > 0 && step.timing == Timing::Run || below_clamped && !clamped_harmed;
        match &mut self.spell {
            None if holds && (!was || below_clamped) => {
                self.spell = Some(Spell {
                    excursion: found,
                    worst: past,
                });
            }
            None => merge(&mut self.excursion, &mut self.worst, found, past),
            Some(spell) => {
                let mut kept = Some(spell.excursion.clone());
                merge(&mut kept, &mut spell.worst, found, past);
                spell.excursion = kept.expect("a spell has a reading");
            }
        }
        self.settle(step.at, clamped_harmed);
    }

    fn sample_restart(&mut self, step: &mut Step, row: &[Finite]) {
        self.sample(step, row);
    }

    /// A spell not yet held is not quiet: a sample that ends it may find it held long enough.
    fn quiet(&self, step: &mut Step, row: &[Finite]) -> bool {
        let over = || self.read(row, step.contacts).over();
        let idle = self.excursion.is_none() && self.spell.is_none() && !self.waits;
        idle && !over()
    }
}

impl Rated for SupplyWatch {
    fn subject(&self) -> (&'static str, Ref) {
        ("rating.supply_low", self.pin.clone())
    }

    fn sample(&mut self, step: &mut Step, row: &[Finite]) {
        let (v, band) = self.read(row);
        if step.timing == Timing::Run {
            if band == SupplyBand::On {
                self.near
                    .sample(step.at, v, self.min, v - self.min, self.min);
            } else {
                self.near.break_span();
            }
        }
        match band {
            SupplyBand::Low => {
                if let Some(ep) = &mut self.episode {
                    if let (Some(last), Some(over_ps)) = (step.last, &mut ep.over_ps) {
                        *over_ps += step.at.as_ps() - last.as_ps();
                    }
                    ep.push(step.at, v, step.restarted);
                } else {
                    let entry = match self.last_band {
                        None => SupplyEntry::Start,
                        Some(SupplyBand::Off) => SupplyEntry::Off,
                        Some(SupplyBand::On) => SupplyEntry::On,
                        Some(SupplyBand::Low) => unreachable!("episode is open while Low"),
                    };
                    let (start, entered) = match (step.timing, entry) {
                        (Timing::Run, SupplyEntry::Start) if step.last.is_none() => {
                            (Time::ZERO, None)
                        }
                        (Timing::Run, _) => self
                            .cross_low(step, row, true)
                            .unwrap_or((step.back().unwrap_or(step.at), None)),
                        (Timing::Point, _) => (step.at, None),
                    };
                    self.episode = Some(match entered {
                        // The rail's own voltage where it entered the band opens the episode.
                        Some(entered) => {
                            let mut ep =
                                SupplyEpisode::start(entry, start, start, entered, step.timing);
                            ep.push(step.at, v, false);
                            ep.over_ps = ep.over_ps.map(|_| step.at.as_ps() - start.as_ps());
                            ep
                        }
                        None => SupplyEpisode::start(entry, start, step.at, v, step.timing),
                    });
                    self.began += 1;
                }
            }
            SupplyBand::On | SupplyBand::Off => {
                if let Some(mut ep) = self.episode.take() {
                    let power_cycle = matches!(
                        (ep.entry, band),
                        (SupplyEntry::Off, SupplyBand::On) | (SupplyEntry::On, SupplyBand::Off)
                    );
                    // A power cycle is not reported, so it needs no time.
                    if !power_cycle
                        && let (Some(last), Some(over_ps)) = (step.last, &mut ep.over_ps)
                    {
                        let held = if step.restarted { last } else { step.at };
                        let (left, volts) =
                            self.cross_low(step, row, false).unwrap_or((held, None));
                        *over_ps += left.as_ps() - last.as_ps();
                        // The rail held its level up to where it left the band.
                        if let Some(volts) = volts {
                            ep.push(left, volts, step.restarted);
                        }
                    }
                    if !power_cycle {
                        self.merge(ep);
                        self.closed += 1;
                    }
                }
            }
        }
        self.last_band = Some(band);
    }

    fn sample_restart(&mut self, _: &mut Step, _: &[Finite]) {}

    fn quiet(&self, _: &mut Step, row: &[Finite]) -> bool {
        self.excursion.is_none() && self.episode.is_none() && self.read(row).1 != SupplyBand::Low
    }
}

impl RegulatorLimit {
    /// Where inside the step the regulator turns to its current limit, `want`, or off it.
    fn cross_limit(&mut self, step: &mut Step, row: &[Finite], want: bool) -> Option<Time> {
        let mut flips = self.flips;
        let change = step.cross(&mut flips, row, want, |_, row| {
            let clamp = self.read(row);
            (clamp.clamped, clamp.margin())
        });
        self.flips = flips;
        change
    }
}

impl Rated for RegulatorLimit {
    fn subject(&self) -> (&'static str, Ref) {
        ("regulator.current_limit", self.pin.clone())
    }

    fn sample(&mut self, step: &mut Step, row: &[Finite]) {
        let at = step.at;
        let clamp = self.read(row);
        if self.clamped_since.is_some()
            && let Some(last) = step.last
        {
            let to = if clamp.clamped {
                at
            } else {
                self.cross_limit(step, row, false).unwrap_or(at)
            };
            let dt = to.as_ps() - last.as_ps();
            if let Some(excursion) = &mut self.excursion {
                if let Some(over_ps) = &mut excursion.over_ps {
                    *over_ps += dt;
                }
            } else if let Some(pending) = &mut self.pending
                && let Some(over_ps) = &mut pending.over_ps
            {
                *over_ps += dt;
            }
        }
        let Clamp {
            vo,
            current: i,
            vout,
            drop,
            sag,
            clamped,
            ..
        } = clamp;
        if !clamped {
            self.clamped_since = None;
            self.last_clamped = None;
            self.hold.clear();
            self.pending = None;
            if drop < LIMIT_KNEE_FRACTION * vout {
                self.baseline_vo = Some(vo);
            }
            return;
        }
        let sample = ClampedSample { at, vo, current: i };
        // When the regulator reached its limit, when that was inside this step.
        let mut entered = None;
        let since = match self.clamped_since {
            Some(since) => since,
            None => {
                let change = self.cross_limit(step, row, true).unwrap_or(at);
                if let Some(over_ps) = self.excursion.as_mut().and_then(|e| e.over_ps.as_mut()) {
                    *over_ps += at.as_ps() - change.as_ps();
                }
                entered = Some(change);
                *self.clamped_since.insert(at)
            }
        };
        if let Some(prev) = self.last_clamped.replace(sample) {
            let high = if sample.vo >= prev.vo { sample } else { prev };
            while self.hold.back().is_some_and(|(_, back)| back.vo <= high.vo) {
                self.hold.pop_back();
            }
            self.hold.push_back((at, high));
            let cutoff = at.as_ps().saturating_sub(LIMIT_HOLD_PS);
            while self
                .hold
                .front()
                .is_some_and(|(to, _)| to.as_ps() <= cutoff)
            {
                self.hold.pop_front();
            }
        }
        let held = (at.as_ps() - since.as_ps() >= LIMIT_HOLD_PS)
            .then(|| self.hold.front().map(|(_, s)| *s))
            .flatten();
        if let Some(excursion) = &mut self.excursion {
            if let Some(peak) = held
                && peak.vo < excursion.voltage
            {
                excursion.voltage = peak.vo;
                excursion.current = peak.current;
                excursion.peak_at = peak.at;
            }
            return;
        }
        let pulled = self.baseline_vo.is_some_and(|before| before - vo >= sag);
        let warn = if step.timing == Timing::Point {
            true
        } else if let Some(pending) = &mut self.pending {
            if pulled {
                let since = *pending.pulled_since.get_or_insert(at);
                at.as_ps() - since.as_ps() >= LIMIT_HOLD_PS
            } else {
                pending.pulled_since = None;
                let dt_ps = at.as_ps() - pending.progress_at.as_ps();
                if dt_ps >= STALL_PS {
                    if vo - pending.progress_vo >= MIN_CHARGE_RATE * drop * (dt_ps as f64 * 1e-12) {
                        pending.progress_vo = vo;
                        pending.progress_at = at;
                        false
                    } else {
                        true
                    }
                } else {
                    false
                }
            }
        } else {
            let first = entered.unwrap_or(at);
            self.pending = Some(PendingLimit {
                first,
                over_ps: step.timing.over_ps().map(|_| at.as_ps() - first.as_ps()),
                pulled_since: pulled.then_some(at),
                progress_vo: vo,
                progress_at: at,
            });
            false
        };
        if warn {
            let (first, over_ps) = match self.pending.take() {
                Some(pending) => (pending.first, pending.over_ps),
                None => (at, step.timing.over_ps()),
            };
            let peak = held.unwrap_or(sample);
            self.excursion = Some(CurrentLimitExcursion {
                pin: self.pin.clone(),
                limit: self.reg.current_limit.si.get(),
                target: vout,
                voltage: peak.vo,
                current: peak.current,
                peak_at: peak.at,
                first,
                over_ps,
            });
        }
    }

    fn sample_restart(&mut self, _: &mut Step, _: &[Finite]) {}

    /// A clamped regulator is not quiet even before it warns: whether it ever does depends on
    /// the samples after.
    fn quiet(&self, _: &mut Step, row: &[Finite]) -> bool {
        self.excursion.is_none() && !self.read(row).clamped
    }
}

impl CoilDrive {
    /// Whether `peak` sits below the window and above it, each side compared as the message
    /// prints it, to 3 significant digits.
    fn outside(&self, peak: f64) -> (bool, bool) {
        (
            exceeds_rounded(self.min, significant(peak)),
            exceeds_rounded(peak, self.max_rounded),
        )
    }

    /// Where inside the step `test` of the drive's `|v|` turns to `want`.
    fn cross(
        &mut self,
        step: &mut Step,
        row: &[Finite],
        want: bool,
        test: impl Fn(f64) -> (bool, f64),
    ) -> Option<Time> {
        let column = self.column;
        step.cross(&mut self.flips, row, want, |_, row| {
            test(row[column].get().abs())
        })
    }

    /// Whether a sample at `volts` judges the pulse: a peak that rises past the window's top, or
    /// a quiet sample that ends the pulse.
    fn judges(&self, volts: f64) -> bool {
        if volts >= DRIVE_QUIET_V {
            volts > self.peak && exceeds_rounded(volts, self.max_rounded)
        } else {
            self.peak >= DRIVE_QUIET_V
        }
    }
}

impl Rated for CoilDrive {
    fn subject(&self) -> (&'static str, Ref) {
        ("rating.voltage", self.quantity.clone())
    }

    fn sample(&mut self, step: &mut Step, row: &[Finite]) {
        let at = step.at;
        let volts = row[self.column].get().abs();
        let loud = volts >= DRIVE_QUIET_V;
        let judges = self.judges(volts);
        // A quiet sample judges exactly when it ends a pulse.
        let ended = !loud && judges;
        let quiet = |v: f64| (v >= DRIVE_QUIET_V, v - DRIVE_QUIET_V);
        // When a first finding began: when the drive rose past the window's top, or when a
        // pulse that ends below its bottom ended.
        let mut first = at;
        // When a pulse that ends here went quiet.
        let mut end = None;
        if loud {
            if self.pulse_from.is_none() {
                // A drive already over counts on from its last pulse, so needs no start.
                let rose = if self.over {
                    None
                } else {
                    self.cross(step, row, true, quiet)
                };
                self.pulse_from = Some(rose.or(step.last).unwrap_or(at));
            }
            if judges && self.excursion.is_none() {
                let (max, edge) = (self.max_rounded, rounded_up(self.max_rounded));
                first = self
                    .cross(step, row, true, |v| (exceeds_rounded(v, max), v - edge))
                    .unwrap_or(at);
            }
            self.loud_at = Some(at);
            self.peak = self.peak.max(volts);
        } else if ended && (self.over || self.outside(self.peak) != (false, false)) {
            end = self.cross(step, row, false, quiet);
            first = end.unwrap_or(at);
        }
        if judges {
            judge_drive(self, at, first, step.timing.over_ps());
        }
        // A pulse that ends counts to when it went quiet, or else to its last loud sample: the
        // quiet sample after it can come a whole step later.
        let through = if loud { Some(at) } else { end.or(self.loud_at) };
        if self.over
            && (loud || ended)
            && let Some(through) = through
        {
            if let Some(over_ps) = self.excursion.as_mut().and_then(|e| e.over_ps.as_mut()) {
                *over_ps += through.as_ps().saturating_sub(self.counted_to.as_ps());
            }
            self.counted_to = self.counted_to.max(through);
        }
        if !loud {
            self.peak = 0.0;
            self.pulse_from = None;
            let rested = self
                .loud_at
                .is_none_or(|loud_at| at.as_ps() - loud_at.as_ps() > DRIVE_REST_PS);
            if rested {
                self.over = false;
            }
        }
    }

    fn sample_restart(&mut self, step: &mut Step, row: &[Finite]) {
        self.sample(step, row);
    }

    fn quiet(&self, _: &mut Step, row: &[Finite]) -> bool {
        self.excursion.is_none() && !self.judges(row[self.column].get().abs())
    }
}

impl SupplyCeiling {
    /// `pin`, on the columns `[supply, ground]`, held to `max` V up to `abs_max`.
    fn new(pin: Ref, [vs, gnd]: [usize; 2], max: f64, abs_max: Option<f64>) -> SupplyCeiling {
        SupplyCeiling {
            pin,
            vs,
            gnd,
            max,
            max_rounded: significant(max),
            abs_max_rounded: abs_max.map(significant),
            worst: 0.0,
            over: false,
            excursion: None,
            flips: Flips::default(),
            near: Default::default(),
        }
    }

    /// The supply over ground in `row`, and whether it is over the operating ceiling but not
    /// past the absolute maximum, where the window warns instead.
    fn read(&self, row: &[Finite]) -> (f64, bool) {
        let v = row[self.vs].get() - row[self.gnd].get();
        let over_operating = exceeds_rounded(v, self.max_rounded);
        let over_abs = self
            .abs_max_rounded
            .is_some_and(|abs| exceeds_rounded(v, abs));
        (v, over_operating && !over_abs)
    }
}

impl Rated for SupplyCeiling {
    fn subject(&self) -> (&'static str, Ref) {
        ("rating.voltage", self.pin.clone())
    }

    fn sample(&mut self, step: &mut Step, row: &[Finite]) {
        let was = self.over;
        let (v, over) = self.read(row);
        if step.timing == Timing::Run {
            self.near
                .sample(step.at, v, self.max, self.max - v, self.max);
        }
        let change = if was == over {
            None
        } else {
            let mut flips = self.flips;
            let change = step.cross(&mut flips, row, over, |_, row| {
                let (v, over) = self.read(row);
                let above = v - self.max;
                let margin = self.abs_max_rounded.map_or(above, |abs| above.min(abs - v));
                (over, margin)
            });
            self.flips = flips;
            change
        };
        let first = step.count(
            was,
            over,
            change,
            self.excursion.as_mut().and_then(|e| e.over_ps.as_mut()),
        );
        self.over = over;
        if !over {
            return;
        }
        let past = v - self.max;
        match &mut self.excursion {
            None => {
                self.worst = past;
                self.excursion = Some(VoltageExcursion {
                    pin: self.pin.clone(),
                    low: None,
                    high: Some(self.max),
                    peak: v,
                    peak_at: step.at,
                    first,
                    over_ps: step
                        .timing
                        .over_ps()
                        .map(|_| step.at.as_ps() - first.as_ps()),
                    limit: if self.abs_max_rounded.is_some() {
                        VoltageLimit::OperatingSupply
                    } else {
                        VoltageLimit::Operating
                    },
                    over: None,
                });
            }
            Some(excursion) if past > self.worst => {
                self.worst = past;
                excursion.peak = v;
                excursion.peak_at = step.at;
            }
            Some(_) => {}
        }
    }

    fn sample_restart(&mut self, step: &mut Step, row: &[Finite]) {
        self.sample(step, row);
    }

    fn quiet(&self, _: &mut Step, row: &[Finite]) -> bool {
        self.excursion.is_none() && !self.read(row).1
    }
}

impl Timing {
    fn over_ps(self) -> Option<u64> {
        match self {
            Timing::Point => None,
            Timing::Run => Some(0),
        }
    }
}

/// Turns a motor operating-voltage `Watch` excursion into a `rating.voltage` diagnostic payload.
fn voltage_excursion(excursion: Excursion) -> VoltageExcursion {
    let limit = match (excursion.basis, excursion.held_ps) {
        (Basis::Peak, None) => VoltageLimit::Operating,
        (basis, held_ps) => VoltageLimit::OperatingSustained {
            basis,
            sample: excursion.sample,
            held_ps,
        },
    };
    VoltageExcursion {
        pin: excursion.quantity,
        over: None,
        low: Some(-excursion.limit),
        high: Some(excursion.limit),
        peak: excursion.peak,
        peak_at: excursion.peak_at,
        first: excursion.first,
        over_ps: excursion.over_ps,
        limit,
    }
}

/// Pushes `rating`'s watch on `quantity`, with `default` as its basis when it names none, and a
/// peak watch beside it when it carries a peak limit.
fn watch(
    watches: &mut Vec<Watch>,
    kind: RatingKind,
    quantity: Ref,
    read: Read,
    rating: &Rating,
    default: Basis,
    early: bool,
) {
    let peak = rating.peak.map(Finite::get);
    let basis = rating.basis.unwrap_or(default);
    watches.push(Watch::new(
        kind,
        quantity.clone(),
        read,
        rating.si.get(),
        basis,
        early && peak.is_none(),
        rating.characterized,
    ));
    if let Some(peak) = peak {
        watches.push(Watch::new(
            kind,
            quantity,
            read,
            peak,
            Basis::Peak,
            false,
            rating.characterized,
        ));
    }
}

impl Watch {
    /// `early` gives a sustained rating its over-now average.
    fn new(
        kind: RatingKind,
        quantity: Ref,
        read: Read,
        limit: f64,
        basis: Basis,
        early: bool,
        characterized: bool,
    ) -> Watch {
        Watch {
            near: Default::default(),
            kind,
            quantity,
            read,
            limit,
            limit_rounded: significant(limit),
            basis,
            characterized,
            source: None,
            heat: match basis {
                Basis::Peak => None,
                Basis::Sustained { tau_ps, average } => Some(Heat {
                    filter: Filter::new(average, tau_ps),
                    recent: early.then(|| {
                        let recent_ps = match kind {
                            RatingKind::Voltage => (tau_ps / 5).max(1),
                            _ => RECENT_PS,
                        };
                        Recent::new(average, recent_ps)
                    }),
                }),
            },
            over: false,
            excursion: None,
            last: 0.0,
            since: None,
            flips: Flips::default(),
        }
    }

    /// Points the watch at another rating. The rounded limit moves with it, so a later
    /// sample still compares against this rating.
    #[cfg(test)]
    fn set_limit(&mut self, limit: f64) {
        self.limit_rounded = significant(limit);
        self.limit = limit;
    }
}

fn magnitude(watch: &Watch, step: &Step, row: &[Finite]) -> f64 {
    match watch.read {
        Read::Column(column) => row[column].get(),
        Read::Given(column) => row[column].get().min(0.0),
        Read::Gauge { gauge, k } => step.chips[gauge].currents[k],
        Read::Contact { pair, k } => step.contacts[pair].current(k, row),
    }
    .abs()
}

/// Picoseconds as an `i64`, which every run's time fits.
fn ps(at: Time) -> i64 {
    i64::try_from(at.as_ps()).expect("a run's time fits in i64 ps")
}

impl Filter {
    fn new(average: Average, tau_ps: u64) -> Filter {
        Filter {
            average,
            tau_ps: tau_ps as f64,
            level: 0.0,
            held: None,
            before: [0.0; KEPT],
            edge: false,
        }
    }

    /// The input just after the edge the last sample was at, from which the next one runs.
    fn after_edge(&mut self, magnitude: f64) {
        if let Some((_, held)) = &mut self.held {
            *held = stored(self.average, magnitude);
            self.edge = true;
        }
    }

    /// The span from the last sample to a stored input `to` at `at`. With `back` the input before
    /// `at` is not known, as after an edge whose restart solve is no sample, so it is this one's.
    #[inline]
    fn ramp_stored(&self, at: Time, to: f64, back: bool, bend: Bend) -> Option<Ramp> {
        let (start, held) = self.held?;
        let span = u64::try_from(ps(at) - start)
            .ok()
            .filter(|&span| span > 0)?;
        let from = if back && !self.edge { to } else { held };
        let bend = bend.of(&self.before, from, to);
        Some(Ramp {
            start,
            span,
            tau_ps: self.tau_ps,
            from: from + bend,
            to: to + bend,
            level: self.level,
        })
    }

    /// Takes `magnitude` at `at`, and returns the reading there. [`Self::ramp_stored`] says what
    /// fills the time up to `at`.
    #[cfg(test)]
    fn take(&mut self, at: Time, magnitude: f64, back: bool) -> f64 {
        let to = stored(self.average, magnitude);
        let ramp = self.ramp_stored(at, to, back, Bend::default());
        self.take_stored(at, to, ramp.as_ref(), &mut Decays::default())
    }

    /// `take`, with the stored input `to` and the decay from `decays`.
    #[inline]
    fn take_stored(&mut self, at: Time, to: f64, ramp: Option<&Ramp>, decays: &mut Decays) -> f64 {
        if let Some(ramp) = ramp {
            let decay = decays.get(ramp.span as i64, self.tau_ps);
            self.level = decay.level(ramp.level, ramp.from, ramp.to);
        }
        if let Some((_, held)) = self.held {
            let [first, second, _] = self.before;
            self.before = [held, first, second];
        }
        self.held = Some((ps(at), to));
        self.edge = false;
        self.reading()
    }

    fn reading(&self) -> f64 {
        root(self.average, self.level)
    }

    /// How long the last sample would have to hold for the reading to pass `limit`, or `None`
    /// when it never would.
    fn held_ps(&self, limit: f64) -> Option<u64> {
        let (_, x) = self.held?;
        let target = stored(self.average, limit);
        if self.level >= target {
            return Some(0);
        }
        (x > target)
            .then(|| (self.tau_ps * libm::log((x - self.level) / (x - target))).ceil() as u64)
    }

    /// When the reading turns `over` against `limit`, rounded as [`significant`] rounds it, inside
    /// `ramp`, the span to a sample that turns it. The level moves as a closed form that rises and then falls, or
    /// falls and then rises, so a reading that turned between the two ends turned once. Its
    /// crossing is the first picosecond the reading there turns.
    fn cross(&self, ramp: &Ramp, limit: f64, over: bool) -> Time {
        // The same sum `take_in` makes, so the search turns where the sample did.
        let reads = |t: u64| exceeds_rounded(root(self.average, ramp.at(t)), limit) == over;
        // The search starts where the input held at its middle would cross, as
        // [`Self::held_ps`] works it out.
        let target = stored(self.average, rounded_up(limit));
        let x = (ramp.from + ramp.to) / 2.0;
        let ratio = (x - ramp.level) / (x - target);
        let guess = (ratio > 1.0 && ratio.is_finite())
            .then(|| libm::round(self.tau_ps * libm::log(ratio)) as u64);
        let t = first_of(ramp.span, guess, reads);
        Time::from_ps(ramp.start as u64 + t)
    }

    /// The highest reading strictly inside `ramp`, which it took last, and its time, when the
    /// reading turned down there.
    fn crest(&self, ramp: Option<&Ramp>) -> Option<(Time, f64)> {
        let (at, level) = ramp?.crest(self.level)?;
        Some((at, root(self.average, level)))
    }
}

impl Recent {
    fn new(average: Average, length: u64) -> Recent {
        Recent {
            average,
            length: i64::try_from(length).expect("a span fits in i64 ps"),
            spans: VecDeque::new(),
            sum: 0.0,
            held: None,
            origin: None,
        }
    }

    /// [`Filter::after_edge`].
    fn after_edge(&mut self, magnitude: f64) {
        if let Some((_, held)) = &mut self.held {
            *held = stored(self.average, magnitude);
        }
    }

    /// Takes `magnitude` at `at`, with `ramp` the span to it that the rating's [`Filter`] took.
    fn take(&mut self, at: Time, magnitude: f64, ramp: Option<&Ramp>) {
        let at = ps(at);
        let sample = stored(self.average, magnitude);
        if let Some(ramp) = ramp {
            let last = ramp.start;
            let held = match ramp.from == ramp.to {
                true => ramp.to,
                false => (ramp.from + ramp.to) / 2.0,
            };
            match self.spans.back_mut() {
                Some((_, to, back)) if *to == last && *back == held => *to = at,
                _ => self.spans.push_back((last, at, held)),
            }
            self.sum += held * (at - last) as f64;
            let start = at - self.length;
            while let Some((from, to, stored)) = self.spans.front_mut() {
                if *to <= start {
                    self.sum -= *stored * (*to - *from) as f64;
                    self.spans.pop_front();
                } else {
                    if *from < start {
                        self.sum -= *stored * (start - *from) as f64;
                        *from = start;
                    }
                    break;
                }
            }
            // One span left is a steady sample, whose sum is exact again.
            if let (1, Some(&(from, to, stored))) = (self.spans.len(), self.spans.front()) {
                self.sum = stored * (to - from) as f64;
            }
        }
        self.origin.get_or_insert(at);
        self.held = Some((at, sample));
    }

    /// The average over the time since the first sample while that is shorter than the
    /// length, and the first sample itself until time has passed.
    fn since_origin(&self) -> f64 {
        let (Some((at, sample)), Some(origin)) = (self.held, self.origin) else {
            return 0.0;
        };
        match (at - origin).min(self.length) {
            0 => root(self.average, sample),
            filled => root(self.average, self.sum / filled as f64),
        }
    }
}

impl Pin {
    fn new(output: &Output, columns: &Columns) -> Pin {
        Pin {
            pin: columns.net(output.pin),
            vcc: columns.net(output.vcc),
            gnd: columns.net(output.gnd),
            high: output.high,
            low: output.low,
            pull_up: output.pull_up,
            strong_pull_up: output.strong_pull_up,
            pull_down: output.pull_down,
            leakage: output.leakage,
        }
    }
}

/// A pin's voltage over its chip's ground in one row, the window there, and which side of it
/// the voltage is past, each compared after rounding to 3 significant digits.
struct WindowReading {
    v: f64,
    low: Option<f64>,
    high: Option<f64>,
    below: bool,
    above: bool,
    /// Another window judges the floor.
    floor_elsewhere: bool,
}

impl WindowReading {
    fn over(&self) -> bool {
        self.below || self.above
    }

    /// How far past the nearer side of the window the voltage sits, negative inside it.
    fn margin(&self) -> f64 {
        let below = self
            .low
            .filter(|_| !self.floor_elsewhere)
            .map_or(f64::NEG_INFINITY, |low| low - self.v);
        let above = self.high.map_or(f64::NEG_INFINITY, |high| self.v - high);
        below.max(above)
    }
}

impl Window {
    /// `contacts` do not move inside a step.
    fn read(&self, row: &[Finite], contacts: &[Pair]) -> WindowReading {
        let ground = row[self.gnd].get();
        let mut v = row[self.column].get() - ground;
        if let Role::InputRange {
            with: Some((_, other)),
            ..
        } = self.role
        {
            v = v.min(row[other].get() - ground);
        }
        // A regulator's output has no ceiling over its input while nothing else feeds it.
        let fed = match &self.role {
            Role::Between {
                feed: Some(feed), ..
            } => v > 0.0 && feed.on(row, contacts),
            _ => true,
        };
        let real = match &self.role {
            Role::InputRange { powered, .. } => row[self.vcc].get() - ground >= *powered,
            _ => true,
        };
        self.judge(v, row[self.vcc].get() - ground, real, fed)
    }

    /// `v` against the window of a part whose supply is `supply`, both over its ground. Not
    /// `real` where the part has nothing to go wrong, and with no ceiling where it is not `fed`.
    fn judge(&self, v: f64, supply: f64, real: bool, fed: bool) -> WindowReading {
        let low = self.below.map(|margin| -margin);
        let high = self.above.filter(|_| fed).map(|ceiling| match ceiling {
            Ceiling::OverSupply(margin) => supply + margin,
            Ceiling::Fixed(volts) => volts,
        });
        let below = real
            && !self.floor_elsewhere
            && low.is_some_and(|low| v < low && exceeds_rounded(-v, -significant(low)));
        let above =
            real && high.is_some_and(|high| v > high && exceeds_rounded(v, significant(high)));
        WindowReading {
            floor_elsewhere: self.floor_elsewhere,
            v,
            low,
            high,
            below,
            above,
        }
    }
}

/// Last places a supply row may sit from the level the rail holds and still read as that level.
///
/// A settled DevKitC LED rail sits on a value and the place on either side of it, two places
/// from edge to edge. Two places reach across that band from any of its values. With one, a row
/// on one edge does not read as a level held on the other, so the reported time follows the
/// steps.
const VOLTAGE_TIE_ULPS: u32 = 2;

/// The last place of a voltage whose magnitude is `scale`.
fn voltage_ulp(scale: f64) -> f64 {
    let scale = scale.abs();
    if scale == 0.0 {
        return f64::MIN_POSITIVE;
    }
    let up = scale.next_up();
    if up.is_finite() {
        up - scale
    } else {
        scale - scale.next_down()
    }
}

fn tie_gap(a: f64, b: f64) -> f64 {
    f64::from(VOLTAGE_TIE_ULPS) * voltage_ulp(a.abs().max(b.abs()))
}

/// Whether the row voltage `a` reads as the level `b`.
fn same_voltage(a: f64, b: f64) -> bool {
    (a - b).abs() <= tie_gap(a, b)
}

/// Rows a supply episode can report, in the order they came, for naming when the rail settled.
///
/// The reading is the row that came after the last one more than [`same_voltage`] from the latest
/// row. Every row is compared with that latest row and never with a neighbour, so steps of one
/// place cannot chain the reading back across a real change, and how finely the steps sample a
/// level does not move it.
#[derive(Clone, Default)]
struct SupplyLevels {
    /// Rows pushed so far, which numbers each row.
    pushed: u64,
    /// The earliest row a reading may name.
    floor: Option<(u64, SupplySample)>,
    /// Each voltage among the recent rows, with the row that came after its last visit. The
    /// latest row's voltage has none.
    levels: Vec<(f64, Option<(u64, SupplySample)>)>,
}

impl SupplyLevels {
    fn latest(&self) -> Option<f64> {
        self.levels
            .iter()
            .find_map(|&(v, next)| next.is_none().then_some(v))
    }

    fn clear(&mut self) {
        self.floor = None;
        self.levels.clear();
    }

    fn push(&mut self, row: SupplySample) {
        let numbered = (self.pushed, row);
        self.pushed += 1;
        for (_, next) in &mut self.levels {
            if next.is_none() {
                *next = Some(numbered);
            }
        }
        // A later reading reaches back past this row only if this row reads as the latest one.
        // A voltage more than four roundings from this row is then more than one rounding from
        // that latest row, even where the two sit across a binade edge and the last place
        // doubles, so the reading never reaches back past its visits. Forgetting it keeps the
        // list to the few voltages within a handful of places.
        let mut floor = self.floor.unwrap_or(numbered);
        self.levels.retain(|&(v, next)| {
            let near = (v - row.v).abs() <= 4.0 * tie_gap(v, row.v);
            if !near
                && let Some(next) = next
                && next.0 > floor.0
            {
                floor = next;
            }
            near
        });
        self.floor = Some(floor);
        match self.levels.iter_mut().find(|(v, _)| *v == row.v) {
            Some(level) => level.1 = None,
            None => self.levels.push((row.v, None)),
        }
    }

    /// The row after the last one more than the rounding from the latest row.
    fn reading(&self) -> Option<SupplySample> {
        let latest = self.latest()?;
        let mut first = self.floor?;
        for &(v, next) in &self.levels {
            if let Some(next) = next
                && !same_voltage(v, latest)
                && next.0 > first.0
            {
                first = next;
            }
        }
        Some(first.1)
    }
}

impl SupplySpan {
    /// The rail at `t` ps, inside the span, straight between its ends.
    fn volts(&self, t: u64) -> f64 {
        let dt = (self.to.as_ps() - self.from.as_ps()) as f64;
        let rem = (self.to.as_ps() - t) as f64;
        self.v_to - (self.v_to - self.v_from) * (rem / dt)
    }

    /// Min and max samples of this span over `[from.max(cutoff), to]`, linearly interpolating at
    /// `cutoff` when the span straddles it. Ends of one voltage are the earlier row. The start is
    /// not a row when it is the cutoff or a value held back, so then they are the end.
    fn bounds_since(&self, cutoff: u64) -> (SupplySample, SupplySample) {
        let straddles = self.from.as_ps() < cutoff;
        let (left_at, v_left) = if straddles {
            (Time::from_ps(cutoff), self.volts(cutoff))
        } else {
            (self.from, self.v_from)
        };
        let left = SupplySample {
            at: left_at,
            v: v_left,
        };
        let right = SupplySample {
            at: self.to,
            v: self.v_to,
        };
        if v_left < self.v_to {
            (left, right)
        } else if v_left > self.v_to {
            (right, left)
        } else if self.from_row && !straddles {
            (left, left)
        } else {
            (right, right)
        }
    }
}

impl SupplyEpisode {
    fn start(entry: SupplyEntry, start: Time, at: Time, v: f64, timing: Timing) -> SupplyEpisode {
        let row = SupplySample { at, v };
        let mut ep = SupplyEpisode {
            entry,
            first: start,
            hold_since: start,
            last: row,
            spans: VecDeque::new(),
            min_q: VecDeque::new(),
            max_q: VecDeque::new(),
            plateau: row,
            held: None,
            levels: SupplyLevels::default(),
            top: SupplyLevels::default(),
            over_ps: timing.over_ps().map(|_| at.as_ps() - start.as_ps()),
        };
        ep.levels.push(row);
        ep.top.push(row);
        if at > start {
            ep.record_span(SupplySpan {
                from: start,
                to: at,
                v_from: v,
                v_to: v,
                from_row: false,
            });
        }
        ep
    }

    fn push(&mut self, at: Time, v: f64, restarted: bool) {
        let prev = self.last;
        self.last = SupplySample { at, v };
        if v != self.plateau.v {
            self.plateau = self.last;
        }
        if self.held.is_none() && at >= prev.at {
            self.levels.push(self.last);
        }
        if at <= prev.at {
            return;
        }
        let v_from = if restarted { v } else { prev.v };
        self.record_span(SupplySpan {
            from: prev.at,
            to: at,
            v_from,
            v_to: v,
            from_row: !restarted,
        });
    }

    fn record_span(&mut self, span: SupplySpan) {
        self.turn(&span);
        let (s_lo, s_hi) = span.bounds_since(span.from.as_ps());
        self.spans.push_back(span);
        while self.min_q.back().is_some_and(|(_, back)| back.v > s_lo.v) {
            self.min_q.pop_back();
        }
        self.min_q.push_back((span.to, s_lo));
        while self.max_q.back().is_some_and(|(_, back)| back.v < s_hi.v) {
            self.max_q.pop_back();
        }
        self.max_q.push_back((span.to, s_hi));
        if self.held.is_none() && self.top.latest().is_none_or(|top| s_hi.v > top) {
            self.top.push(s_hi);
        }

        let cutoff = span.to.as_ps().saturating_sub(SUPPLY_HOLD_PS);
        self.open_at(cutoff);
        if self.full(span.to.as_ps())
            && let Some((lo, hi)) = self.window_bounds(cutoff)
        {
            self.hold(cutoff, lo, hi, |_, _| true);
        }
    }

    /// The hold window ending at `at` lies inside the episode.
    fn full(&self, at: u64) -> bool {
        at - self.hold_since.as_ps() >= SUPPLY_HOLD_PS
    }

    /// Drops what the window that opens at `cutoff` no longer holds.
    fn open_at(&mut self, cutoff: u64) {
        while self.spans.front().is_some_and(|s| s.to.as_ps() <= cutoff) {
            self.spans.pop_front();
        }
        let drop_to = match self.spans.front() {
            Some(front) if front.from.as_ps() < cutoff => front.to.as_ps(),
            _ => cutoff,
        };
        for queue in [&mut self.min_q, &mut self.max_q] {
            while queue.front().is_some_and(|(to, _)| to.as_ps() <= drop_to) {
                queue.pop_front();
            }
        }
    }

    /// Moves the held level to the bounds of the window that opens at `cutoff`, when `moves`
    /// says the level is far enough from the one held.
    fn hold(
        &mut self,
        cutoff: u64,
        lo: SupplySample,
        hi: SupplySample,
        moves: impl Fn(Option<f64>, f64) -> bool,
    ) {
        let moved = match self.held {
            None => Some(hi),
            Some(cur) if hi.v < cur => Some(hi),
            Some(cur) if lo.v > cur => Some(lo),
            Some(_) => None,
        };
        let Some(level) = moved.filter(|level| moves(self.held, level.v)) else {
            return;
        };
        self.held = Some(level.v);
        self.top.clear();
        let mut row = level;
        // A level the window opened on partway along a span is the rail's there. One within
        // rounding of the span's end row is that row.
        if let Some(front) = self.spans.front()
            && front.from.as_ps() < cutoff
            && row.at.as_ps() == cutoff
            && same_voltage(row.v, front.v_to)
        {
            row = SupplySample {
                at: front.to,
                v: front.v_to,
            };
        }
        // The rail may have sat on this exact voltage since before the window opened.
        if row.v == self.plateau.v && self.plateau.at < row.at {
            row = self.plateau;
        }
        self.levels.push(row);
    }

    /// Takes the hold window at each time inside `span`, the newest, where its bounds may turn:
    /// when it first fits the episode, when a row leaves it, and where the rail passes the voltage
    /// it had when the window opened. Between two such times each bound only rises or only falls,
    /// so how long the steps are does not move the level.
    fn turn(&mut self, span: &SupplySpan) {
        let end = span.to.as_ps();
        let mut t = span.from.as_ps();
        while t < end {
            let fits = self.hold_since.as_ps() + SUPPLY_HOLD_PS;
            let opens = self.spans.front().copied().unwrap_or(*span);
            let leaves = opens.to.as_ps() + SUPPLY_HOLD_PS;
            let mut next = end;
            for turn in [fits, leaves] {
                if turn > t {
                    next = next.min(turn);
                }
            }
            if t >= fits {
                // How far the rail sits above the voltage the window opened on.
                let over = |t: u64| span.volts(t) - opens.volts(t - SUPPLY_HOLD_PS);
                let (from, to) = (over(t), over(next));
                if from * to < 0.0 {
                    let part = libm::round((next - t) as f64 * (from / (from - to))) as u64;
                    let meets = t + part;
                    if t < meets && meets < next {
                        self.hold_inside(meets, span);
                    }
                }
            }
            if next < end && next >= fits {
                self.hold_inside(next, span);
            }
            // A window longer than the span before it opens inside the next one.
            self.open_at(next.saturating_sub(SUPPLY_HOLD_PS));
            t = next;
        }
    }

    /// Takes the hold window that ends at `at`, inside `span`, the newest.
    fn hold_inside(&mut self, at: u64, span: &SupplySpan) {
        let cutoff = at - SUPPLY_HOLD_PS;
        self.open_at(cutoff);
        let part = SupplySpan {
            to: Time::from_ps(at),
            v_to: span.volts(at),
            ..*span
        };
        let (mut lo, mut hi) = part.bounds_since(cutoff);
        if let Some((past_lo, past_hi)) = self.window_bounds(cutoff) {
            if past_lo.v <= lo.v {
                lo = past_lo;
            }
            if past_hi.v >= hi.v {
                hi = past_hi;
            }
        }
        // The next row takes a level within rounding of the one held, and names it.
        self.hold(cutoff, lo, hi, |held, level| {
            !same_voltage(level, held.unwrap_or(span.v_to))
        });
    }

    /// Min and max samples across `[at - SUPPLY_HOLD_PS, at]` (`cutoff = at - SUPPLY_HOLD_PS`).
    /// Of equal samples, each is the earliest row.
    fn window_bounds(&self, cutoff: u64) -> Option<(SupplySample, SupplySample)> {
        let front = self.spans.front()?;
        if front.from.as_ps() < cutoff {
            let (mut lo, mut hi) = front.bounds_since(cutoff);
            // The front span's end comes before every queued row. Its value at the cutoff is
            // interpolated and is not a row, so a queued row of the same voltage replaces it.
            let opened = |s: SupplySample| s.at.as_ps() == cutoff;
            if let Some(&(_, q_lo)) = self.min_q.front()
                && (q_lo.v < lo.v || (q_lo.v == lo.v && opened(lo)))
            {
                lo = q_lo;
            }
            if let Some(&(_, q_hi)) = self.max_q.front()
                && (q_hi.v > hi.v || (q_hi.v == hi.v && opened(hi)))
            {
                hi = q_hi;
            }
            Some((lo, hi))
        } else {
            Some((self.min_q.front()?.1, self.max_q.front()?.1))
        }
    }

    fn reading(&self) -> (SupplySample, bool) {
        match self.held {
            Some(_) => (self.levels.reading().unwrap_or(self.last), true),
            None if self.max_q.is_empty() => (self.last, false),
            None => (self.top.reading().unwrap_or(self.last), false),
        }
    }
}

/// Whether a newer `rating.supply_low` reading replaces the existing one: any reading held for at
/// least [`SUPPLY_HOLD_PS`] beats an unheld shorter-episode reading, and ties take the newer
/// reading.
fn replaces_supply_voltage(cur_held: bool, new_held: bool) -> bool {
    !cur_held || new_held
}

impl SupplyWatch {
    /// Where inside the step the supply turns to the low band, `want`, or out of it, and its
    /// voltage in the row solved there, when one was.
    fn cross_low(
        &mut self,
        step: &mut Step,
        row: &[Finite],
        want: bool,
    ) -> Option<(Time, Option<f64>)> {
        let mut flips = self.flips;
        let start = step.last;
        let mut turned = None;
        let change = step.cross(&mut flips, row, want, |at, row| {
            let (v, band) = self.read(row);
            if (band == SupplyBand::Low) == want {
                turned = Some((at, v));
            }
            let margin = (v - SUPPLY_UNPOWERED_V).min(self.min - v);
            (band == SupplyBand::Low, margin)
        });
        self.flips = flips;
        let change = change?;
        // An edge that changed the band is at the step's start, whose row is from before it.
        let volts = turned
            .filter(|&(at, _)| at == change && Some(at) != start)
            .map(|(_, v)| v);
        Some((change, volts))
    }

    fn read(&self, row: &[Finite]) -> (f64, SupplyBand) {
        let v = row[self.column].get() - row[self.gnd].get();
        let band = if v <= SUPPLY_UNPOWERED_V {
            SupplyBand::Off
        } else if v < self.min && (v < self.min * 0.99 || significant(v) < self.min_rounded) {
            SupplyBand::Low
        } else {
            SupplyBand::On
        };
        (v, band)
    }

    fn excursion_from(&self, ep: &SupplyEpisode) -> (SupplyExcursion, bool) {
        let (reading, held) = ep.reading();
        (
            SupplyExcursion {
                pin: self.pin.clone(),
                min: self.min,
                clock_hz: self.clock_hz,
                voltage: reading.v,
                peak_at: reading.at,
                first: ep.first,
                over_ps: ep.over_ps,
            },
            held,
        )
    }

    fn merge(&mut self, ep: SupplyEpisode) {
        let (reading, held) = ep.reading();
        match &mut self.excursion {
            None => {
                let (excursion, held) = self.excursion_from(&ep);
                self.excursion = Some(excursion);
                self.excursion_held = held;
            }
            Some(existing) => {
                if replaces_supply_voltage(self.excursion_held, held) {
                    existing.voltage = reading.v;
                    existing.peak_at = reading.at;
                    self.excursion_held = held;
                }
                if let (Some(total), Some(add)) = (&mut existing.over_ps, ep.over_ps) {
                    *total += add;
                }
            }
        }
    }

    fn finding(&self) -> Option<SupplyExcursion> {
        match (&self.excursion, &self.episode) {
            (None, None) => None,
            (Some(ex), None) => Some(ex.clone()),
            (None, Some(ep)) => Some(self.excursion_from(ep).0),
            (Some(ex), Some(ep)) => {
                let mut merged = ex.clone();
                let (reading, held) = ep.reading();
                if replaces_supply_voltage(self.excursion_held, held) {
                    merged.voltage = reading.v;
                    merged.peak_at = reading.at;
                }
                if let (Some(total), Some(add)) = (&mut merged.over_ps, ep.over_ps) {
                    *total += add;
                }
                Some(merged)
            }
        }
    }
}

/// A regulator's output over its ground and its load current in one row, its target, how far
/// the output sits under what the input allows, and whether that holds it at its current limit.
struct Clamp {
    vo: f64,
    current: f64,
    vout: f64,
    /// The least output the limit allows, which is above zero while it holds the output.
    vo_min: f64,
    drop: f64,
    sag: f64,
    clamped: bool,
}

impl Clamp {
    /// How far into its limit the regulator sits, negative off it.
    fn margin(&self) -> f64 {
        (self.drop - self.sag).min(self.vo_min)
    }
}

impl RegulatorLimit {
    fn read(&self, row: &[Finite]) -> Clamp {
        let ground = row[self.pin_gnd].get();
        let vi = row[self.pin_in].get() - ground;
        let vo = row[self.pin_out].get() - ground;
        let current = -row[self.iout].get();
        let vout = self.reg.output_voltage.si.get();
        let (vo_min, drop) = limit_drop(&self.reg, current, vi);
        let sag = LIMIT_SAG_FRACTION * vout;
        Clamp {
            vo,
            current,
            vout,
            vo_min,
            drop,
            sag,
            clamped: vo_min > 0.0 && drop >= sag,
        }
    }
}

impl Gauges<'_> {
    /// Entry `k` of gauge `gauge`'s currents in `row`, as [`Gauge::read`] works it out.
    fn current(&self, gauge: usize, k: usize, at: Time, row: &[Finite]) -> f64 {
        let mut gauge = self.chips[gauge].clone();
        gauge.read(at, row, &self.cores[gauge.active], self.states);
        gauge.currents[k].abs()
    }
}

impl Pair {
    /// Takes what decides the currents from the chip states of a row.
    fn read(&mut self, states: &[chip::State]) {
        match self {
            Pair::Contacts(contacts) => contacts.read(states),
            Pair::Outputs(outputs) => {
                if let Some(&chip::State::HBridge(state)) = states.get(outputs.slot) {
                    outputs.state = state;
                }
            }
        }
    }

    /// Takes a changeover switch's contact from its schedule, from `at` on.
    fn slide(&mut self, netlist: &Netlist, at: Time) {
        if let Pair::Contacts(contacts) = self {
            contacts.slide(netlist, at);
        }
    }

    /// Current `k` in `row`.
    fn current(&self, k: usize, row: &[Finite]) -> f64 {
        match self {
            Pair::Contacts(contacts) => contacts.current(k, row),
            Pair::Outputs(outputs) => {
                let volts = |pin: usize| row[outputs.pins[pin]].get();
                outputs.bridge.output_current(&outputs.state, k, volts)
            }
        }
    }
}

impl Contacts {
    /// Takes a relay's contact from the chip states of a row.
    fn read(&mut self, states: &[chip::State]) {
        if let Some(chip::State::Relay(state)) = self.slot.and_then(|slot| states.get(slot)) {
            self.closed = Some(usize::from(state.contact == Contact::Open));
        }
    }

    /// Takes a changeover switch's contact from its schedule, from `at` on.
    fn slide(&mut self, netlist: &Netlist, at: Time) {
        if let Model::ChangeoverSwitch(switch) = &netlist.part(self.part).model {
            let joined = switch.joined.after(at);
            self.closed = joined.map(|pin| usize::from(pin == ChangeoverSwitch::B));
        }
    }

    /// The current from `com` into contact `k` in `row`. An open one passes only its leakage.
    fn current(&self, k: usize, row: &[Finite]) -> f64 {
        let [on, off] = self.ohms;
        let volts = row[self.nets[0]].get() - row[self.nets[k + 1]].get();
        volts / if self.closed == Some(k) { on } else { off }
    }
}

impl Gauge {
    /// Each output's current under `drive`, as `active::stamp` stamps its stage at nominal
    /// sources with its gate's state in `states`, and the sums through the supply and ground
    /// pins, at `at`.
    fn read(&mut self, at: Time, row: &[Finite], core: &active::Core, states: &[chip::State]) {
        let gate = self.gate.and_then(|slot| match states[slot] {
            chip::State::Supply(gate) => Some(gate),
            chip::State::Ne555(_) | chip::State::Relay(_) | chip::State::HBridge(_) => None,
        });
        let released = gate.is_some_and(|gate| !gate.on);
        let drive = core.drive();
        debug_assert_eq!(drive.len(), self.outputs.len());
        let (mut supply, mut ground) = (0.0, 0.0);
        for (n, ((pin, &drive), current)) in self
            .outputs
            .iter()
            .zip(drive)
            .zip(&mut self.currents)
            .enumerate()
        {
            let v = |column: usize| row[column].get();
            let (vp, vcc, gnd) = (v(pin.pin), v(pin.vcc), v(pin.gnd));
            // From VCC into the pin's node, and from the node into GND.
            let (mut from_vcc, mut into_gnd) = (0.0, 0.0);
            if let Some(ohm) = pin.leakage {
                from_vcc += (vcc - vp) / ohm;
                into_gnd += (vp - gnd) / ohm;
            }
            let passive_pull_up = core.ir_receiver().then_some(pin.pull_up).flatten();
            if let Some(ohm) = passive_pull_up {
                from_vcc += (vcc - vp) / ohm;
            }
            // The same release as `active::stamp`: with its gate off the stage is off.
            let drive = if released { Drive::Off } else { drive };
            match drive {
                Drive::High => {
                    let ohm = core.weakened(n, pin.high.resistance);
                    from_vcc += (vcc - pin.high.drop - vp) / ohm;
                }
                Drive::Low => {
                    let ohm = core.weakened(n, pin.low.resistance);
                    into_gnd += (vp - gnd - pin.low.drop) / ohm;
                }
                Drive::PullUp if passive_pull_up.is_none() => {
                    let ohm = if core.pulls_up_strong(n) {
                        pin.strong_pull_up
                            .expect("a strong pull-up drive on a pin that has one")
                    } else {
                        pin.pull_up.expect("a pull-up drive on a pin that has one")
                    };
                    from_vcc += (vcc - vp) / ohm;
                }
                Drive::PullUp | Drive::Off => {}
            }
            if !released
                && let Some(ohm) = pin.pull_down
                && core.pulls_down(n)
            {
                into_gnd += (vp - gnd) / ohm;
            }
            *current = from_vcc - into_gnd;
            supply += from_vcc;
            ground += into_gnd;
        }
        if let Some((vcc, gnd, own)) = &self.supply {
            let (vcc, gnd) = (*vcc, *gnd);
            let own = (row[vcc].get() - row[gnd].get()) * own.conductance(core, at);
            supply += own;
            ground += own;
        }
        if let Some((vcc, gnd)) = self.draw {
            let draw = core.gated_draw(gate);
            let (amps, _) = draw.at(row[vcc].get() - row[gnd].get());
            supply += amps;
            ground += amps;
        }
        let outputs = self.outputs.len();
        self.currents[outputs] = supply;
        self.currents[outputs + 1] = ground;
        let (all, ways) = self.currents.split_at_mut(outputs + 2);
        for (way, current) in ways.as_chunks_mut::<2>().0.iter_mut().zip(all) {
            *way = [current.max(0.0), (-*current).max(0.0)];
        }
        for &(k, rating) in self.alone.iter() {
            debug_assert!(
                self.currents[k].abs() < rating,
                "output {k}, alone on its net, passes {} A",
                self.currents[k]
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn netlist() -> Netlist {
        crate::netlist::parse(
            br#"{
          "version": 1,
          "seed": 0,
          "analysis": { "op": {} },
          "ground": "gnd",
          "nets": ["gnd", "a"],
          "parts": [
            {
              "name": "d1",
              "kind": "diode",
              "pins": { "anode": "a", "cathode": "gnd" },
              "saturation_current": { "value": 1e-14, "unit": "A" },
              "emission_coefficient": { "value": 1.0, "unit": "1" },
              "series_resistance": { "value": 1.0, "unit": "ohm" },
              "ratings": {
                "current": { "value": 0.03, "unit": "A" },
                "power": null
              }
            },
            {
              "name": "r1",
              "kind": "resistor",
              "pins": { "a": "a", "b": "gnd" },
              "resistance": { "value": 10.0, "unit": "ohm" },
              "ratings": { "power": null }
            }
          ]
        }"#,
        )
        .unwrap()
    }

    /// A row with `#d1.i` set and every other column 0.
    fn row(columns: &Columns, current: f64) -> Vec<Finite> {
        let mut row = vec![Finite::new(0.0).unwrap(); columns.refs().len()];
        row[columns.index(&"#d1.i".parse().unwrap()).unwrap()] = Finite::new(current).unwrap();
        row
    }

    fn ratings(timing: Timing) -> (Ratings, Columns) {
        let netlist = netlist();
        let columns = Columns::new(&netlist);
        (Ratings::new(&netlist, &[], &[], &columns, timing), columns)
    }

    const TAU: f64 = DEFAULT_TAU_PS as f64;

    #[test]
    fn a_reverse_current_counts_by_magnitude_and_the_peak_follows_later_samples() {
        let (mut ratings, columns) = ratings(Timing::Point);
        let values = |current| row(&columns, current);
        ratings.sample(Time::ZERO, &values(0.01), &[], &[]);
        ratings.sample(Time::from_ps(10), &values(-0.04), &[], &[]);
        ratings.sample(Time::from_ps(20), &values(0.05), &[], &[]);
        ratings.sample(Time::from_ps(30), &values(0.045), &[], &[]);
        let found = ratings.findings();
        assert_eq!(
            found,
            [Diagnostic::RatingCurrent(Box::new(Excursion {
                quantity: "#d1.i".parse().unwrap(),
                limit: 0.03,
                peak: 0.05,
                peak_at: Time::from_ps(20),
                first: Time::from_ps(10),
                over_ps: None,
                basis: Basis::Peak,
                sample: 0.05,
                held_ps: None,
                characterized: false,
                supply: None,
            }))]
        );
    }

    #[test]
    fn each_sample_over_the_limit_holds_until_the_next() {
        let (mut ratings, columns) = ratings(Timing::Run);
        let values = |current| row(&columns, current);
        ratings.sample(Time::ZERO, &values(0.01), &[], &[]);
        ratings.sample(Time::from_ps(10), &values(0.04), &[], &[]);
        ratings.sample(Time::from_ps(25), &values(0.05), &[], &[]);
        ratings.sample(Time::from_ps(30), &values(0.02), &[], &[]);
        ratings.sample(Time::from_ps(70), &values(0.035), &[], &[]);
        ratings.sample(Time::from_ps(75), &values(0.031), &[], &[]);
        let found = ratings.findings();
        let [Diagnostic::RatingCurrent(excursion)] = found.as_slice() else {
            panic!("not one current finding");
        };
        assert_eq!(excursion.first, Time::from_ps(10));
        assert_eq!(excursion.peak_at, Time::from_ps(25));
        assert_eq!(excursion.over_ps, Some(15 + 5 + 5));
    }

    /// `ratings` with its one watch, `#d1.i`, sustained with `average`, as a supply's is.
    fn sustained_as(average: Average) -> (Ratings, Columns) {
        let (mut ratings, columns) = ratings(Timing::Run);
        ratings.watches[0] = Watch::new(
            RatingKind::Current,
            ratings.watches[0].quantity.clone(),
            ratings.watches[0].read,
            ratings.watches[0].limit,
            sustained(average),
            true,
            false,
        );
        (ratings, columns)
    }

    fn rms() -> (Ratings, Columns) {
        sustained_as(Average::Rms)
    }

    /// An edge at `at` ps, whose step ends on `before` and whose restart solve reads `after`.
    fn jump(ratings: &mut Ratings, at: u64, before: &[Finite], after: &[Finite]) {
        let at = Time::from_ps(at);
        ratings.sample(at, before, &[], &[]);
        ratings.restarted(&netlist(), at);
        ratings.sample_restart(at, after, &[], &[], None, &[]);
    }

    fn close(got: f64, want: f64) {
        assert!(
            (got - want).abs() <= 1e-9 * want.abs().max(1e-12),
            "{got} against {want}"
        );
    }

    /// The filter holds 0 before its first sample, as a cold part does, and a held sample
    /// moves it by `1 - exp(-t / tau)` of the way.
    #[test]
    fn a_shared_decay_is_the_one_each_filter_would_work_out() {
        let mut decays = Decays::default();
        let taus = [DEFAULT_TAU_PS as f64, 1e6, DEFAULT_TAU_PS as f64];
        for span in [1, 1_000, 1_000, 7_777_777, 1] {
            for tau in taus {
                let (shared, u) = (decays.get(span, tau), span as f64 / tau);
                assert_eq!(shared.kept.to_bits(), libm::exp(-u).to_bits());
                close(shared.mean, -libm::expm1(-u) / u);
            }
        }
        assert_eq!(decays.known.len(), 6);
    }

    /// A pin into 100 pF carries about 0.2 A for 4 ns, which reads 0.2 * sqrt(4 ns / 10.2 ms),
    /// 0.13 mA RMS, and then decays.
    #[test]
    fn a_short_pulse_counts_by_its_share_of_the_time_constant() {
        let mut filter = Filter::new(Average::Rms, DEFAULT_TAU_PS);
        filter.take(Time::ZERO, 0.0, false);
        filter.take(Time::from_ps(1_000), 0.0, false);
        filter.after_edge(0.2);
        let rms = filter.take(Time::from_ps(5_000), 0.2, false);
        close(rms, (0.04 * -libm::expm1(-4_000.0 / TAU)).sqrt());
        assert!((rms / (0.2 * (4_000.0 / TAU).sqrt()) - 1.0).abs() < 1e-6);
        filter.after_edge(0.0);
        let later = filter.take(Time::from_ps(5_000 + DEFAULT_TAU_PS), 0.0, false);
        close(later, rms * libm::exp(-0.5f64));
    }

    /// The same load on steps of a fifth of its 1 ms. Straight lines between the samples read it
    /// 0.33% high, and the curve through them 0.05%.
    #[test]
    fn a_decaying_load_s_average_reads_the_curve_through_long_steps() {
        let load = |at: u64| 0.5 * libm::exp(-(at as f64) / 1e9);
        let (mut ratings, columns) = sustained_as(Average::Mean);
        let (before, after) = (row(&columns, 0.0), row(&columns, load(0)));
        jump(&mut ratings, 0, &before, &after);
        let mut straight = Filter::new(Average::Mean, DEFAULT_TAU_PS);
        straight.take(Time::ZERO, load(0), false);
        for at in (1..=20).map(|k| k * MS / 5) {
            ratings.sample(Time::from_ps(at), &row(&columns, load(at)), &[], &[]);
            straight.take(Time::from_ps(at), load(at), false);
        }
        let left = |tau: f64| libm::exp(-4e9 / tau);
        let want = 0.5 * (left(TAU) - left(1e9)) / (TAU / 1e9 - 1.0);
        let heat = ratings.watches[0].heat.as_ref().unwrap();
        let off = |filter: &Filter| (filter.reading() / want - 1.0).abs();
        assert!(off(&straight) > 2.5e-3, "{}", off(&straight));
        assert!(off(&heat.filter) < 6e-4, "{}", off(&heat.filter));
    }

    /// A load that dies away over 1 ms, under the 10.2 ms filter. The reading peaks where the load
    /// has fallen to it, and is the same whatever steps sample it.
    #[test]
    fn a_decaying_load_s_average_peaks_where_the_load_meets_it_on_any_steps() {
        let load = |at: u64| 0.5 * libm::exp(-(at as f64) / 1e9);
        let peak = |step: u64| {
            let (mut ratings, columns) = sustained_as(Average::Mean);
            jump(
                &mut ratings,
                0,
                &row(&columns, 0.0),
                &row(&columns, load(0)),
            );
            for k in 1..=8 * MS / step {
                let at = k * step;
                ratings.sample(Time::from_ps(at), &row(&columns, load(at)), &[], &[]);
            }
            let found = ratings.findings();
            let [Diagnostic::RatingCurrent(excursion)] = found.as_slice() else {
                panic!("not one current finding: {found:?}");
            };
            assert_eq!(excursion.sample.to_bits(), excursion.peak.to_bits());
            (
                excursion.peak,
                excursion.peak_at.as_ps(),
                excursion.first.as_ps(),
            )
        };
        // Both exponentials, `exp(-t / 1 ms)` and `exp(-t / 10.2 ms)`, fall alike at the peak.
        let ratio = TAU / 1e9;
        let at = TAU * libm::log(ratio) / (ratio - 1.0);
        let want = load(at as u64);
        for step in [MS / 1_000, MS / 100, MS / 40] {
            let (got, got_at, first) = peak(step);
            assert!(
                (got / want - 1.0).abs() < 1e-3,
                "{step}: {got} against {want}"
            );
            assert!(
                (got_at as f64 / at - 1.0).abs() < 1e-2,
                "{step}: {got_at} against {at}"
            );
            let fine = peak(MS / 10_000).2;
            assert!(
                first.abs_diff(fine) < fine / 1_000,
                "{step}: {first} against {fine}"
            );
        }
    }

    /// A steady 69 mA from 0 crosses 30 mA RMS at `tau * ln(x^2 / (x^2 - L^2))`. The rating
    /// rounds to 0.03 A, and the reading is over once it rounds above that.
    #[test]
    fn a_steady_overload_crosses_its_rating_after_its_share_of_the_time_constant() {
        let (mut ratings, columns) = rms();
        let values = |current| row(&columns, current);
        ratings.sample(Time::ZERO, &values(0.0), &[], &[]);
        ratings.sample(Time::from_ps(1), &values(0.069), &[], &[]);
        let step = DEFAULT_TAU_PS / 1_000;
        for k in 1..=5_000 {
            ratings.sample(Time::from_ps(1 + k * step), &values(0.069), &[], &[]);
        }
        let found = ratings.findings();
        let [Diagnostic::RatingCurrent(excursion)] = found.as_slice() else {
            panic!("not one current finding: {found:?}");
        };
        let (x, limit) = (0.069f64 * 0.069, 0.03005f64 * 0.03005);
        let crossing = TAU * libm::log(x / (x - limit));
        assert!(
            excursion.first.as_ps().abs_diff(crossing as u64) <= step,
            "{:?} against {crossing}",
            excursion.first
        );
        assert!((excursion.peak / 0.069 - 1.0).abs() < 1e-2);
        assert_eq!(excursion.basis, sustained(Average::Rms));
        assert_eq!(
            excursion.over_ps,
            Some(1 + 5_000 * step - excursion.first.as_ps())
        );
    }

    /// A filter's reading moves in closed form between samples, so a held overload crosses at
    /// the same picosecond, and is over as long, whatever steps sample it.
    #[test]
    fn the_step_sizes_do_not_move_a_filter_s_crossing() {
        let found = |step: u64| {
            let (mut ratings, columns) = rms();
            ratings.sample(Time::ZERO, &row(&columns, 0.0), &[], &[]);
            ratings.sample(Time::from_ps(1), &row(&columns, 0.069), &[], &[]);
            let mut at = 1;
            while at < 30_000_000_000 {
                at = (at + step).min(30_000_000_001);
                ratings.sample(Time::from_ps(at), &row(&columns, 0.069), &[], &[]);
            }
            let found = ratings.findings();
            let [Diagnostic::RatingCurrent(excursion)] = found.as_slice() else {
                panic!("not one current finding: {found:?}");
            };
            (excursion.first, excursion.over_ps)
        };
        let (first, over_ps) = found(DEFAULT_TAU_PS / 1_000);
        assert_eq!(found(DEFAULT_TAU_PS / 333), (first, over_ps));
        assert_eq!(found(7_777_777), (first, over_ps));
        // 69 mA held from cold crosses 30 mA RMS, rounded, after tau * ln(x / (x - limit)).
        let (x, limit) = (0.069f64 * 0.069, 0.03005f64 * 0.03005);
        let crossing = TAU * libm::log(x / (x - limit));
        assert!(
            first.as_ps().abs_diff(1 + crossing as u64) <= 1,
            "{first:?} {crossing}"
        );
    }

    /// A load that ran under its rating for a while and then rises over it crosses from the
    /// level it had, not from cold: 20 mA for 50 ms, then 50 mA, against 30 mA mean.
    #[test]
    fn a_mid_run_overload_crosses_from_the_level_it_had() {
        let (mut ratings, columns) = sustained_as(Average::Mean);
        let values = |current| row(&columns, current);
        let step = DEFAULT_TAU_PS / 1_000;
        ratings.sample(Time::ZERO, &values(0.0), &[], &[]);
        let start = 5 * DEFAULT_TAU_PS;
        let mut at = 1;
        while at < start {
            ratings.sample(Time::from_ps(at), &values(0.02), &[], &[]);
            at += step;
        }
        let level = 0.02 * -libm::expm1(-((start - 1) as f64) / TAU);
        jump(&mut ratings, start, &values(0.02), &values(0.05));
        // Once the last 2.04 ms average is over too, 1 ms on, the rating is over now.
        for k in 1..=100 {
            ratings.sample(Time::from_ps(start + k * step), &values(0.05), &[], &[]);
        }
        assert!(ratings.findings().is_empty());
        let [excursion] = over_now(&ratings).try_into().unwrap();
        let now = 0.05 + (level - 0.05) * libm::exp(-0.1f64);
        let held = TAU * libm::log((0.05 - now) / (0.05 - 0.03));
        let got = excursion.held_ps.unwrap().get() as f64;
        assert!((got / held - 1.0).abs() < 1e-3, "{got} against {held}");
        for k in 101..=2_000 {
            ratings.sample(Time::from_ps(start + k * step), &values(0.05), &[], &[]);
        }
        let found = ratings.findings();
        let [Diagnostic::RatingCurrent(excursion)] = found.as_slice() else {
            panic!("not one current finding: {found:?}");
        };
        let crossing = start as f64 + TAU * libm::log((0.05 - level) / (0.05 - 0.03005));
        assert!(
            excursion.first.as_ps().abs_diff(crossing as u64) <= step,
            "{:?} against {crossing}",
            excursion.first
        );
    }

    /// Arduino's default PWM on D3, D9, D10 and D11 is phase correct at 16 MHz / (2 * 64 *
    /// 255), 490.2 Hz: 2.04 ms a period, high for `duty / 255` of it.
    const PWM_490_PS: u64 = 2_040_000_000;

    /// `ratings` with its one watch a 40 mA DC rating, a port pin's, sampled at each edge of
    /// a PWM of `period` ps, high at `peak` amperes for `high` ps of each period, until `stop`
    /// ps.
    fn pwm(peak: f64, period: u64, high: u64, stop: u64) -> Vec<Diagnostic> {
        let (mut ratings, columns) = rms();
        ratings.watches[0].set_limit(0.04);
        let values = |current| row(&columns, current);
        ratings.sample(Time::ZERO, &values(0.0), &[], &[]);
        let mut start = 1;
        while start + period <= stop {
            jump(&mut ratings, start, &values(0.0), &values(peak));
            jump(&mut ratings, start + high, &values(peak), &values(0.0));
            start += period;
        }
        ratings.sample(Time::from_ps(start), &values(0.0), &[], &[]);
        ratings.findings()
    }

    /// Timer0's fast PWM on D5 and D6, 16 MHz / (64 * 256), is 976.6 Hz, high for
    /// `(duty + 1) / 256` of each 1.024 ms. Its reading is within 2% of the period's RMS.
    #[test]
    fn a_980_hz_pwm_reads_within_two_percent_of_its_period_rms() {
        let period = 1_024_000_000;
        let high = period * 129 / 256;
        let found = pwm(0.0694, period, high, 200 * period);
        let [Diagnostic::RatingCurrent(excursion)] = found.as_slice() else {
            panic!("not one current finding: {found:?}");
        };
        let rms = 0.0694 * (129.0f64 / 256.0).sqrt();
        let ratio = excursion.peak / rms;
        assert!((1.0..1.02).contains(&ratio), "{}", excursion.peak);
        assert_eq!(pwm(0.05, period, high, 200 * period), []);
    }

    /// A resistor rated `limit` watts. The watch reads `#r1.p`, which the tests set directly.
    fn power_ratings(limit: f64) -> (Ratings, Columns) {
        let netlist = crate::netlist::parse(
            format!(
                r#"{{
              "version": 1,
              "seed": 0,
              "analysis": {{ "op": {{}} }},
              "ground": "gnd",
              "nets": ["gnd", "a"],
              "parts": [{{
                "name": "r1",
                "kind": "resistor",
                "pins": {{ "a": "a", "b": "gnd" }},
                "resistance": {{ "value": 10.0, "unit": "ohm" }},
                "ratings": {{ "power": {{ "value": {limit}, "unit": "W" }} }}
              }}]
            }}"#
            )
            .as_bytes(),
        )
        .unwrap();
        let columns = Columns::new(&netlist);
        (
            Ratings::new(&netlist, &[], &[], &columns, Timing::Run),
            columns,
        )
    }

    fn row_power(columns: &Columns, power: f64) -> Vec<Finite> {
        let mut row = vec![Finite::new(0.0).unwrap(); columns.refs().len()];
        row[columns.index(&"#r1.p".parse().unwrap()).unwrap()] = Finite::new(power).unwrap();
        row
    }

    /// The one rating over now, through the last sample.
    fn over_now(ratings: &Ratings) -> Vec<Excursion> {
        ratings
            .over_now()
            .map(|diagnostic| match diagnostic {
                Diagnostic::RatingCurrent(excursion) | Diagnostic::RatingPower(excursion) => {
                    *excursion
                }
                other => panic!("not a rating: {other:?}"),
            })
            .collect()
    }

    const MS: u64 = 1_000_000_000;

    /// 0.989 W into a 0.25 W resistor from 50 ms on. 2 ms later the filter reads
    /// `0.989 * (1 - exp(-2 / 10.2))`, 0.176 W, under the rating, so it does not warn, and the
    /// rating is over now. Held, the sample lifts it past 0.25 W after
    /// `tau * ln((0.989 - 0.176) / (0.989 - 0.25))` more.
    #[test]
    fn a_fresh_overload_is_over_now_before_its_filter_crosses() {
        let (mut ratings, columns) = power_ratings(0.25);
        let values = |power| row_power(&columns, power);
        for k in 0..50 {
            ratings.sample(Time::from_ps(k * MS), &values(0.0), &[], &[]);
        }
        let start = 50 * MS;
        jump(&mut ratings, start, &values(0.0), &values(0.989));
        for k in 1..=20 {
            ratings.sample(Time::from_ps(start + k * MS / 10), &values(0.989), &[], &[]);
        }
        assert!(ratings.findings().is_empty());
        let [excursion] = over_now(&ratings).try_into().unwrap();
        assert_eq!(excursion.first, Time::from_ps(start));
        assert_eq!(excursion.over_ps, Some(2 * MS));
        close(excursion.sample, 0.989);
        let level = 0.989 * -libm::expm1(-2.0 * MS as f64 / TAU);
        assert!((excursion.peak / level - 1.0).abs() < 1e-9);
        let held = excursion.held_ps.unwrap().get() as f64;
        let want = TAU * libm::log((0.989 - level) / (0.989 - 0.25));
        assert!((held / want - 1.0).abs() < 1e-6, "{held} against {want}");
        assert_eq!(excursion.basis, sustained(Average::Mean));
    }

    /// 3 W for 136 ns, over a 2.419 W rating, stays under the average over the last 2.04 ms,
    /// so a probe inside the spike is not over now.
    #[test]
    fn a_switching_spike_is_not_over_now() {
        let (mut ratings, columns) = power_ratings(2.419);
        let values = |power| row_power(&columns, power);
        for k in 0..=10 {
            ratings.sample(Time::from_ps(k * MS), &values(0.0), &[], &[]);
        }
        ratings.sample(Time::from_ps(10 * MS + 2_000), &values(3.008), &[], &[]);
        let inside = values(3.0);
        let probe = Some((
            Time::from_ps(10 * MS + 70_000),
            inside.as_slice(),
            &[][..],
            &[][..],
            None,
            &[][..],
        ));
        assert_eq!(ratings.now(probe, None), []);
        assert_eq!(ratings.now(None, None), []);
    }

    /// `analogWrite` at 128 / 255 into a pin rated 40 mA, 50 mA a pulse, from 10.2 ms on. Each
    /// pulse is over and the RMS of each period, 35.4 mA, is under, so no sample is over now.
    #[test]
    fn a_pwm_whose_rms_is_under_is_never_over_now() {
        let (mut ratings, columns) = rms();
        ratings.watches[0].set_limit(0.04);
        let values = |current| row(&columns, current);
        let high = PWM_490_PS * 128 / 255;
        ratings.sample(Time::ZERO, &values(0.0), &[], &[]);
        let mut start = DEFAULT_TAU_PS;
        for _ in 0..20 {
            jump(&mut ratings, start, &values(0.0), &values(0.05));
            for k in 1..=10 {
                ratings.sample(
                    Time::from_ps(start + k * high / 10),
                    &values(0.05),
                    &[],
                    &[],
                );
                assert!(over_now(&ratings).is_empty(), "at {start} + {k}");
            }
            jump(&mut ratings, start + high, &values(0.05), &values(0.0));
            start += PWM_490_PS;
        }
        assert_eq!(ratings.findings(), []);
    }

    /// A load switched on at an edge, 50 ms in. The step's row holds the state before the edge,
    /// 0 W, the restart's row the 0.989 W after it, and the next step, 1 ms later, reads 0.989 W
    /// too. The restart moves no filter, and the filter's input runs on from it, so the filter
    /// holds 1 ms of the load and the rating is over now from the edge.
    #[test]
    fn after_an_edge_the_next_sample_holds_back_to_it() {
        let (mut ratings, columns) = power_ratings(0.25);
        let values = |power| row_power(&columns, power);
        for k in 0..=50 {
            ratings.sample(Time::from_ps(k * MS), &values(0.0), &[], &[]);
        }
        ratings.restarted(&netlist(), Time::from_ps(50 * MS));
        ratings.sample_restart(Time::from_ps(50 * MS), &values(0.989), &[], &[], None, &[]);
        assert!(
            over_now(&ratings).is_empty(),
            "the restart alone lasts no time"
        );
        ratings.sample(Time::from_ps(51 * MS), &values(0.989), &[], &[]);
        let [excursion] = over_now(&ratings).try_into().unwrap();
        assert_eq!(excursion.first, Time::from_ps(50 * MS));
        let rise = |ms: f64| 0.989 * -libm::expm1(-ms * MS as f64 / TAU);
        assert!((excursion.peak / rise(1.0) - 1.0).abs() < 1e-9);
        ratings.sample(Time::from_ps(52 * MS), &values(0.989), &[], &[]);
        let [excursion] = over_now(&ratings).try_into().unwrap();
        assert!((excursion.peak / rise(2.0) - 1.0).abs() < 1e-9);
    }

    /// The same edge with its restart left unsampled, as after a source's jump across a
    /// capacitance. The next step still holds back to the edge.
    #[test]
    fn after_an_unsampled_restart_the_next_sample_still_holds_back_to_the_edge() {
        let (mut ratings, columns) = power_ratings(0.25);
        let values = |power| row_power(&columns, power);
        for k in 0..=50 {
            ratings.sample(Time::from_ps(k * MS), &values(0.0), &[], &[]);
        }
        ratings.restarted(&netlist(), Time::from_ps(50 * MS));
        ratings.sample(Time::from_ps(51 * MS), &values(0.989), &[], &[]);
        let [excursion] = over_now(&ratings).try_into().unwrap();
        assert_eq!(excursion.first, Time::from_ps(50 * MS));
        let rise = 0.989 * -libm::expm1(-(MS as f64) / TAU);
        assert!((excursion.peak / rise - 1.0).abs() < 1e-9);
    }

    /// A diode rated 30 mA as a mean with a 1 ms time constant and 160 mA peak, as an LED's
    /// sheet gives its DC and pulsed forward currents.
    fn with_peak() -> (Ratings, Columns) {
        let netlist = crate::netlist::parse(
            br#"{
          "version": 1,
          "seed": 0,
          "analysis": { "op": {} },
          "ground": "gnd",
          "nets": ["gnd", "a"],
          "parts": [{
            "name": "d1",
            "kind": "diode",
            "pins": { "anode": "a", "cathode": "gnd" },
            "saturation_current": { "value": 1e-14, "unit": "A" },
            "emission_coefficient": { "value": 1.0, "unit": "1" },
            "series_resistance": { "value": 1.0, "unit": "ohm" },
            "ratings": {
              "current": { "value": 0.03, "unit": "A", "basis": { "sustained": {
                "average": "mean", "tau": { "value": 0.001, "unit": "s" },
                "peak": { "value": 0.16, "unit": "A" } } } },
              "power": null
            }
          }]
        }"#,
        )
        .unwrap();
        let columns = Columns::new(&netlist);
        (
            Ratings::new(&netlist, &[], &[], &columns, Timing::Run),
            columns,
        )
    }

    /// The sheet's pulse, 0.1 ms at 1/10 duty, at its 160 mA peak, and a held 2 ms pulse at
    /// 100 mA, each over the 30 mA rating: no sample is over now and nothing warns, since the
    /// peak limit bounds a pulse in place of over now.
    #[test]
    fn a_pulse_under_its_peak_limit_is_never_over_now() {
        let (mut ratings, columns) = with_peak();
        let values = |current| row(&columns, current);
        ratings.sample(Time::ZERO, &values(0.0), &[], &[]);
        let tenth = MS / 10;
        for period in 1..=30 {
            let start = period * MS;
            jump(&mut ratings, start, &values(0.0), &values(0.16));
            ratings.sample(Time::from_ps(start + tenth / 2), &values(0.16), &[], &[]);
            assert!(over_now(&ratings).is_empty(), "period {period}");
            jump(&mut ratings, start + tenth, &values(0.16), &values(0.0));
        }
        assert_eq!(ratings.findings(), []);
        let (mut ratings, columns) = with_peak();
        let values = |current| row(&columns, current);
        ratings.sample(Time::ZERO, &values(0.0), &[], &[]);
        jump(&mut ratings, MS, &values(0.0), &values(0.1));
        for k in 1..=20 {
            ratings.sample(Time::from_ps(MS + k * tenth), &values(0.1), &[], &[]);
            assert!(over_now(&ratings).is_empty(), "at {k}");
        }
    }

    /// A sample over the peak limit warns at once on its peak basis. A held load under it still
    /// warns when the filter crosses, `tau * ln(50 / 20)` after it starts.
    #[test]
    fn a_rating_with_a_peak_limit_warns_on_either() {
        let (mut ratings, columns) = with_peak();
        let values = |current| row(&columns, current);
        ratings.sample(Time::ZERO, &values(0.0), &[], &[]);
        jump(&mut ratings, MS, &values(0.0), &values(0.2));
        let found = ratings.findings();
        let [Diagnostic::RatingCurrent(peak)] = found.as_slice() else {
            panic!("not one current finding: {found:?}");
        };
        assert_eq!(peak.basis, Basis::Peak);
        assert_eq!(peak.limit, 0.16);
        close(peak.peak, 0.2);

        let (mut ratings, columns) = with_peak();
        let values = |current| row(&columns, current);
        ratings.sample(Time::ZERO, &values(0.0), &[], &[]);
        let step = MS / 100;
        jump(&mut ratings, MS, &values(0.0), &values(0.05));
        for k in 1..=300 {
            ratings.sample(Time::from_ps(MS + k * step), &values(0.05), &[], &[]);
            assert!(over_now(&ratings).is_empty(), "at {k}");
        }
        let found = ratings.findings();
        let [Diagnostic::RatingCurrent(held)] = found.as_slice() else {
            panic!("not one current finding: {found:?}");
        };
        assert!(matches!(held.basis, Basis::Sustained { .. }));
        let crossing = MS as f64 * (1.0 + libm::log(0.05f64 / (0.05 - 0.03005)));
        assert!(
            held.first.as_ps().abs_diff(crossing as u64) <= step,
            "{:?} against {crossing}",
            held.first
        );
    }

    /// A peak rating has no filter and is never over now: it warns on the sample.
    #[test]
    fn a_peak_rating_warns_on_its_first_sample_over() {
        let (mut ratings, columns) = ratings(Timing::Run);
        ratings.sample(Time::ZERO, &row(&columns, 0.0), &[], &[]);
        ratings.sample(Time::from_ps(MS), &row(&columns, 0.031), &[], &[]);
        assert!(over_now(&ratings).is_empty());
        let found = ratings.findings();
        let [Diagnostic::RatingCurrent(excursion)] = found.as_slice() else {
            panic!("not one current finding: {found:?}");
        };
        assert_eq!(excursion.basis, Basis::Peak);
        close(excursion.peak, 0.031);
    }

    /// A diode whose current rating names a surge peak. Power has no peak of its own.
    fn diode_power() -> (Ratings, Columns) {
        let netlist = crate::netlist::parse(
            br#"{
          "version": 1,
          "seed": 0,
          "analysis": { "op": {} },
          "ground": "gnd",
          "nets": ["gnd", "a"],
          "parts": [{
            "name": "d1",
            "kind": "diode",
            "pins": { "anode": "a", "cathode": "gnd" },
            "saturation_current": { "value": 1e-12, "unit": "A" },
            "emission_coefficient": { "value": 1.0, "unit": "1" },
            "series_resistance": { "value": 1.0, "unit": "ohm" },
            "ratings": {
              "current": { "value": 0.15, "unit": "A", "basis": { "sustained": {
                "average": "mean", "tau": { "value": 0.0102, "unit": "s" },
                "peak": { "value": 4.0, "unit": "A" } } } },
              "power": { "value": 0.4, "unit": "W", "basis": { "sustained": {
                "average": "mean", "tau": { "value": 0.0102, "unit": "s" } } } }
            }
          }]
        }"#,
        )
        .unwrap();
        let columns = Columns::new(&netlist);
        (
            Ratings::new(&netlist, &[], &[], &columns, Timing::Run),
            columns,
        )
    }

    fn row_at(columns: &Columns, current: f64, power: f64) -> Vec<Finite> {
        let mut row = vec![Finite::new(0.0).unwrap(); columns.refs().len()];
        row[columns.index(&"#d1.i".parse().unwrap()).unwrap()] = Finite::new(current).unwrap();
        row[columns.index(&"#d1.p".parse().unwrap()).unwrap()] = Finite::new(power).unwrap();
        row
    }

    /// 4 A and 16 W is inside the CD1206's surge peak and far over its 0.4 W power rating.
    /// A diode's power is never over now. 5 A is past the peak, so the current warns at once
    /// and power still is not. 0.5 A stays inside the peak and the power filter still warns
    /// when held.
    #[test]
    fn power_inside_a_current_peak_is_not_over_now_and_a_held_overload_still_warns() {
        let (mut ratings, columns) = diode_power();
        let values = |current, power| row_at(&columns, current, power);
        ratings.sample(Time::ZERO, &values(0.0, 0.0), &[], &[]);
        jump(&mut ratings, MS, &values(0.0, 0.0), &values(4.0, 16.1));
        ratings.sample(Time::from_ps(MS + 50_000_000), &values(4.0, 16.1), &[], &[]);
        assert!(over_now(&ratings).is_empty(), "{:?}", over_now(&ratings));
        assert!(ratings.findings().is_empty());

        let (mut ratings, columns) = diode_power();
        let values = |current, power| row_at(&columns, current, power);
        ratings.sample(Time::ZERO, &values(0.0, 0.0), &[], &[]);
        jump(&mut ratings, MS, &values(0.0, 0.0), &values(5.0, 20.0));
        // 100 us later the recent average is over and the 10.2 ms filter has not crossed.
        // The current peak has already warned, so power is still not over now.
        ratings.sample(
            Time::from_ps(MS + 100_000_000),
            &values(5.0, 20.0),
            &[],
            &[],
        );
        assert!(
            over_now(&ratings).is_empty(),
            "past the peak, power is not over now: {:?}",
            over_now(&ratings)
        );
        let found = ratings.findings();
        assert!(
            found.iter().any(|d| {
                matches!(d, Diagnostic::RatingCurrent(excursion) if excursion.basis == Basis::Peak)
            }),
            "the current peak warns at once: {found:?}"
        );

        let (mut ratings, columns) = diode_power();
        let values = |current, power| row_at(&columns, current, power);
        ratings.sample(Time::ZERO, &values(0.0, 0.0), &[], &[]);
        let step = MS / 10;
        jump(&mut ratings, MS, &values(0.0, 0.0), &values(0.5, 0.664));
        for k in 1..=200 {
            ratings.sample(Time::from_ps(MS + k * step), &values(0.5, 0.664), &[], &[]);
            assert!(
                over_now(&ratings)
                    .iter()
                    .all(|e| e.quantity.to_string() != "#d1.p"),
                "at {k}"
            );
        }
        let found = ratings.findings();
        assert!(
            found
                .iter()
                .any(|d| matches!(d, Diagnostic::RatingPower(_))),
            "a held overload warns on the filter: {found:?}"
        );
    }

    #[test]
    fn voltage_window_compares_after_rounding_to_three_significant_digits() {
        let netlist = crate::netlist::parse(
            br#"{
          "version": 1,
          "seed": 0,
          "analysis": { "op": {} },
          "ground": "gnd",
          "nets": ["gnd", "vin", "vout"],
          "parts": [{
            "name": "u1",
            "kind": "linear_regulator",
            "pins": { "in": "vin", "out": "vout", "gnd": "gnd" },
            "output_voltage": { "value": 3.3, "unit": "V" },
            "output_resistance": { "value": 0.1, "unit": "ohm" },
            "dropout_voltage": { "value": 0.2, "unit": "V" },
            "dropout_resistance": { "value": 1.0, "unit": "ohm" },
            "current_limit": { "value": 1.0, "unit": "A" },
            "quiescent_current": { "value": 1e-4, "unit": "A" },
            "ground_current_ratio": { "value": 0.0, "unit": "1" },
            "line_regulation": { "value": 0.0, "unit": "1" },
            "ratings": {
              "current": null,
              "power": null,
              "input_voltage": { "value": 3.600019, "unit": "V" }
            }
          }]
        }"#,
        )
        .unwrap();
        let columns = Columns::new(&netlist);
        let row_vin = |volts: f64| {
            let mut row = vec![Finite::new(0.0).unwrap(); columns.refs().len()];
            row[columns.index(&"#net.vin".parse().unwrap()).unwrap()] = Finite::new(volts).unwrap();
            row
        };

        // 3.604 V rounds to 3.6 V, same as the 3.600019 V ceiling: stays quiet.
        // -0.3004 V rounds to -0.3 V, same as the -0.3 V floor: stays quiet.
        let mut quiet = Ratings::new(&netlist, &[], &[], &columns, Timing::Point);
        quiet.sample(Time::ZERO, &row_vin(3.604), &[], &[]);
        quiet.sample(Time::ZERO, &row_vin(-0.3004), &[], &[]);
        assert!(quiet.findings().is_empty(), "{:?}", quiet.findings());

        // 3.606 V rounds to 3.61 V > 3.6 V: warns, with unrounded data and rounded message.
        let mut over = Ratings::new(&netlist, &[], &[], &columns, Timing::Point);
        over.sample(Time::ZERO, &row_vin(3.606), &[], &[]);
        let found = over.findings();
        assert_eq!(found.len(), 1, "{found:?}");
        let json = serde_json::to_value(&found[0]).unwrap();
        assert_eq!(
            json["message"],
            "#u1.pin.in reaches 3.61 V over the chip's ground, outside its -0.3 V to 3.6 V rating"
        );
        assert_eq!(json["data"]["peak"], 3.606);
        assert_eq!(json["data"]["high"], 3.600019);

        // -0.301 V rounds to -0.301 V < -0.3 V: under the floor, where the supply's own diode
        // passes nothing yet and harms nothing. It conducts at -0.7 V, and then the floor warns.
        let mut under = Ratings::new(&netlist, &[], &[], &columns, Timing::Point);
        under.sample(Time::ZERO, &row_vin(-0.301), &[], &[]);
        assert_eq!(under.findings(), []);
        let mut under = Ratings::new(&netlist, &[], &[], &columns, Timing::Point);
        under.sample(Time::ZERO, &row_vin(-0.7), &[], &[]);
        let found = under.findings();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            serde_json::to_value(&found[0]).unwrap()["message"],
            "#u1.pin.in supply is reversed, at -0.7 V over its ground, below its -0.3 V floor"
        );
    }

    /// A part in every family: a diode's peak current and a resistor's sustained power are
    /// watches, that resistor's maximum voltage is a window, then a sensor's supply minimum, a
    /// regulator's current limit, a coil's operating drive, and the sensor's operating ceiling.
    fn every_family() -> (Ratings, Columns) {
        let netlist = crate::netlist::parse(
            br#"{
          "version": 1,
          "seed": 0,
          "analysis": { "op": {} },
          "ground": "gnd",
          "nets": ["gnd", "a", "c", "vin", "vout", "vs", "sense", "md", "ms"],
          "world": { "temperature": { "value": 25.0, "unit": "degC" } },
          "parts": [
            {
              "name": "d1",
              "kind": "diode",
              "pins": { "anode": "a", "cathode": "gnd" },
              "saturation_current": { "value": 1e-14, "unit": "A" },
              "emission_coefficient": { "value": 1.0, "unit": "1" },
              "series_resistance": { "value": 1.0, "unit": "ohm" },
              "ratings": { "current": { "value": 0.03, "unit": "A" }, "power": null }
            },
            {
              "name": "r1",
              "kind": "resistor",
              "pins": { "a": "a", "b": "gnd" },
              "resistance": { "value": 10.0, "unit": "ohm" },
              "ratings": {
                "power": { "value": 0.25, "unit": "W" },
                "voltage": { "value": 10.0, "unit": "V" }
              }
            },
            {
              "name": "r2",
              "kind": "resistor",
              "pins": { "a": "c", "b": "gnd" },
              "resistance": { "value": 42.0, "unit": "ohm" },
              "ratings": { "power": null, "voltage": {
                "min": { "value": 3.0, "unit": "V" },
                "max": { "value": 5.0, "unit": "V" } } }
            },
            {
              "name": "u1",
              "kind": "linear_regulator",
              "pins": { "in": "vin", "out": "vout", "gnd": "gnd" },
              "output_voltage": { "value": 3.3, "unit": "V" },
              "output_resistance": { "value": 0.1, "unit": "ohm" },
              "dropout_voltage": { "value": 0.2, "unit": "V" },
              "dropout_resistance": { "value": 1.0, "unit": "ohm" },
              "current_limit": { "value": 1.0, "unit": "A" },
              "quiescent_current": { "value": 1e-4, "unit": "A" },
              "ground_current_ratio": { "value": 0.0, "unit": "1" },
              "line_regulation": { "value": 0.0, "unit": "1" },
              "ratings": { "current": null, "power": null }
            },
            {
              "name": "s1",
              "kind": "analog_temp_sensor",
              "pins": { "vs": "vs", "vout": "sense", "gnd": "gnd" },
              "output_voltage": { "value": 0.75, "unit": "V" },
              "output_resistance": { "value": 60.0, "unit": "ohm" },
              "quiescent_current": { "value": 5e-5, "unit": "A" },
              "ratings": {
                "supply_min": { "value": 2.7, "unit": "V" },
                "supply_max": { "value": 5.5, "unit": "V" },
                "supply_voltage": { "value": 7.0, "unit": "V" }
              }
            }
          ]
        }"#,
        )
        .unwrap();
        let columns = Columns::new(&netlist);
        (
            Ratings::new(&netlist, &[], &[], &columns, Timing::Run),
            columns,
        )
    }

    /// A row with each named column set and every other column 0, which is quiet in every
    /// family.
    fn row_of(columns: &Columns, set: &[(&str, f64)]) -> Vec<Finite> {
        let mut row = vec![Finite::new(0.0).unwrap(); columns.refs().len()];
        for &(name, value) in set {
            row[columns.index(&name.parse().unwrap()).unwrap()] = Finite::new(value).unwrap();
        }
        row
    }

    /// Takes `rows` 1 us apart. Before each, a probe of it must read as a copy that samples it:
    /// the same warnings from `now` and the same supply marks. Returns each probe's warnings.
    fn probe_each(ratings: &mut Ratings, rows: &[Vec<Finite>]) -> Vec<Vec<Diagnostic>> {
        let mut found = Vec::new();
        for (k, row) in rows.iter().enumerate() {
            let at = Time::from_ps((k as u64 + 1) * 1_000_000);
            let mut copy = ratings.clone();
            copy.sample(at, row, &[], &[]);
            let probe = Some((at, row.as_slice(), &[][..], &[][..], None, &[][..]));
            let now = ratings.now(probe, None);
            assert_eq!(now, copy.found(), "warnings at row {k}");
            assert_eq!(
                ratings.supply_marks(probe, None),
                copy.marks(),
                "marks at row {k}"
            );
            ratings.sample(at, row, &[], &[]);
            found.push(now);
        }
        found
    }

    /// In every family, a live probe reads as a sample: while all is quiet, when the family goes
    /// over, and as it recovers. A release build answers a quiet probe without sampling, so a
    /// family the quiet check skipped would lose its warning here, and a debug build fails its
    /// own check of the quiet answer.
    #[test]
    fn a_probe_reads_as_a_sample_in_every_family() {
        let (ratings, columns) = every_family();
        for (k, family) in ratings.families().iter().enumerate() {
            assert!(family.len() > 0, "family {k} has no part here");
        }
        let row = |set: &[(&str, f64)]| row_of(&columns, set);
        let idle = row(&[]);
        let held = [("#net.vin", 5.0), ("#net.vout", 3.3), ("#u1.iout", -0.01)];
        let clamped = [("#net.vin", 5.0), ("#net.vout", 1.0), ("#u1.iout", -2.0)];
        // Each family's index in `families`, its rows, and the ref its warning names.
        let scenarios: [(usize, Vec<Vec<Finite>>, &str); 7] = [
            (0, vec![row(&[("#d1.i", 0.05)]), idle.clone()], "#d1.i"),
            (
                0,
                vec![row(&[("#r1.p", 1.0)]), row(&[("#r1.p", 1.0)]), idle.clone()],
                "#r1.p",
            ),
            (1, vec![row(&[("#net.a", 20.0)]), idle.clone()], "#r1.v"),
            (
                2,
                vec![
                    row(&[("#net.vs", 5.0)]),
                    row(&[("#net.vs", 2.0)]),
                    row(&[("#net.vs", 2.0)]),
                    row(&[("#net.vs", 5.0)]),
                ],
                "#s1.pin.vs",
            ),
            (
                3,
                vec![
                    row(&held),
                    row(&clamped),
                    row(&clamped),
                    row(&clamped),
                    row(&held),
                ],
                "#u1.pin.out",
            ),
            (
                4,
                vec![row(&[("#r2.v", 6.0)]), idle.clone(), idle.clone()],
                "#r2.v",
            ),
            (
                5,
                vec![row(&[("#net.vs", 6.0)]), idle.clone()],
                "#s1.pin.vs",
            ),
        ];
        let covered: std::collections::BTreeSet<usize> =
            scenarios.iter().map(|(family, ..)| *family).collect();
        assert_eq!(covered, (0..FAMILIES).collect(), "a family has no scenario");
        for (family, rows, named) in scenarios {
            let (mut ratings, _) = every_family();
            let mut rows = rows;
            rows.insert(0, idle.clone());
            rows.push(idle.clone());
            let found = probe_each(&mut ratings, &rows);
            assert!(
                found[0].is_empty(),
                "family {family} starts quiet: {:?}",
                found[0]
            );
            assert!(
                found
                    .iter()
                    .flatten()
                    .any(|d| d.refs().iter().any(|r| r.to_string() == named)),
                "family {family} names {named}: {found:?}"
            );
        }
    }

    /// What a clamp carried over `samples` of a pin that sits under its floor from the first on,
    /// each a time in ps and the amperes, with the curve of the run or on straight lines.
    fn clamp_charge(samples: &[(u64, f64)], curved: bool) -> f64 {
        let clamp = FloorClamp::Module(0);
        let mut load = DiodeLoad::default();
        let mut curve = Curve::default();
        let mut last = None;
        for &(at, amps) in samples {
            let at = Time::from_ps(at);
            let step = Step {
                at,
                last,
                restarted: false,
                timing: Timing::Run,
                chips: &[],
                contacts: &[],
                module_currents: &[amps],
                bend: (last.filter(|_| curved))
                    .map_or(Bend::default(), |last| curve.bend(last, at)),
                decays: &mut Decays::default(),
                actives: None,
                inside: None,
                outside: false,
            };
            load.sample(&step, -1.0, true, None, &clamp);
            if let Some(last) = last {
                curve.passed(last);
            }
            last = Some(at);
        }
        load.coulombs
    }

    /// A rail's charge that runs out through a module over 1 ms, on steps of a fifth of it.
    #[test]
    fn a_clamp_s_charge_reads_the_curve_through_long_steps() {
        let amps = |at: u64| 10e-6 * libm::exp(-(at as f64) / 1e9);
        let samples: Vec<_> = (0..=20)
            .map(|k| k * MS / 5)
            .map(|at| (at, amps(at)))
            .collect();
        let want = 10e-6 * 1e-3 * (1.0 - libm::exp(-4.0));
        let off = |curved| (clamp_charge(&samples, curved) / want - 1.0).abs();
        assert!(off(false) > 3e-3, "{}", off(false));
        assert!(off(true) < 1e-3, "{}", off(true));
    }

    /// `samples` of one supply pin, already in the low band: the warning's `peak_ps` and `voltage`.
    fn supply_reading(samples: &[(u64, f64)]) -> (u64, f64) {
        let mut watch = SupplyWatch {
            near: Default::default(),
            pin: "#u1.pin.VCC".parse().unwrap(),
            column: 0,
            gnd: 1,
            min: 3.3,
            min_rounded: significant(3.3),
            clock_hz: None,
            last_band: None,
            episode: None,
            excursion: None,
            excursion_held: false,
            began: 0,
            closed: 0,
            flips: Flips::default(),
        };
        let mut decays = Decays::default();
        let chips: &[Gauge] = &[];
        let mut row = [Finite::new(0.0).unwrap(), Finite::new(0.0).unwrap()];
        let mut last = None;
        for &(at, volts) in samples {
            row[0] = Finite::new(volts).unwrap();
            let mut step = Step {
                at: Time::from_ps(at),
                last,
                restarted: false,
                timing: Timing::Run,
                chips,
                contacts: &[],
                module_currents: &[],
                bend: Bend::default(),
                decays: &mut decays,
                actives: None,
                inside: None,
                outside: false,
            };
            Rated::sample(&mut watch, &mut step, &row);
            last = Some(Time::from_ps(at));
        }
        let found = watch.finding().expect("a low supply");
        (found.peak_at.as_ps(), found.voltage)
    }

    /// Voltage of the piecewise-linear `samples` at `t`.
    fn voltage_at(samples: &[(u64, f64)], t: u64) -> f64 {
        if t <= samples[0].0 {
            return samples[0].1;
        }
        for pair in samples.windows(2) {
            let (t0, v0) = pair[0];
            let (t1, v1) = pair[1];
            if t > t1 {
                continue;
            }
            if t == t1 || t1 == t0 {
                return v1;
            }
            // The interpolation the hold window does at its cutoff, so the two agree bit for bit.
            let rem = (t1 - t) as f64 / (t1 - t0) as f64;
            return v1 - (v1 - v0) * rem;
        }
        samples.last().unwrap().1
    }

    /// Samples of `at` from 0 to `end` on a mesh that repeats `steps`. The end is always a sample.
    fn on_steps(steps: &[u64], end: u64, at: &impl Fn(u64) -> f64) -> Vec<(u64, f64)> {
        let mut samples = vec![(0, at(0))];
        let mut t = 0u64;
        let mut i = 0usize;
        while t < end {
            t = t.saturating_add(steps[i % steps.len()]);
            i += 1;
            if t > end {
                t = end;
            }
            samples.push((t, at(t)));
        }
        samples
    }

    /// `base` moved by `ulps` last places, down when `ulps` is positive.
    fn places_from(base: f64, ulps: i64) -> f64 {
        let bits = i64::try_from(base.to_bits()).unwrap() - ulps;
        f64::from_bits(u64::try_from(bits).unwrap())
    }

    /// One reading per mesh. `flat` requires one `peak_ps`. A signal that moves may differ by one
    /// step of the coarsest mesh. The warning voltage is the voltage at `peak_ps`.
    fn assert_peak_meshes(
        what: &str,
        end: u64,
        steps: &[&[u64]],
        at: impl Fn(u64) -> f64,
        flat: bool,
    ) {
        let mut peaks = Vec::new();
        let mut max_step = 0u64;
        for mesh in steps {
            max_step = max_step.max(*mesh.iter().max().unwrap());
            let samples = on_steps(mesh, end, &at);
            let (peak, voltage) = supply_reading(&samples);
            let want = voltage_at(&samples, peak);
            assert_eq!(
                voltage.to_bits(),
                want.to_bits(),
                "{what}: voltage {voltage} at {peak} ps on {mesh:?}, signal {want}"
            );
            peaks.push(peak);
        }
        let lo = *peaks.iter().min().unwrap();
        let hi = *peaks.iter().max().unwrap();
        if flat {
            assert_eq!(lo, hi, "{what}: flat sag peaks {peaks:?}");
        } else {
            assert!(
                hi - lo <= max_step,
                "{what}: peaks {peaks:?} differ by {} ps, one step is {max_step}",
                hi - lo
            );
        }
    }

    /// Two step meshes of one flat sag, including samples one last place apart, report one
    /// `peak_ps`. A drop past that place still moves it. A drift, a rise after a dip, and an
    /// irregular mesh keep the warning voltage at that time.
    #[test]
    fn a_flat_supply_sag_reports_the_same_peak_on_every_step_mesh() {
        let volts = 3.0_f64;
        let near = volts.next_down();
        let (fine, fine_v) = supply_reading(&[
            (0, volts),
            (1_000_000, volts),
            (2_000_000, volts),
            (3_000_000, volts),
        ]);
        let (coarse, _) = supply_reading(&[(0, volts), (2_000_000, volts), (4_000_000, volts)]);
        let (rounded, rounded_v) = supply_reading(&[
            (0, volts),
            (1_000_000, volts),
            (2_000_000, near),
            (3_000_000, near),
        ]);
        assert_eq!(fine, coarse);
        assert_eq!(rounded, fine);
        assert_eq!(fine, 0);
        assert_eq!(fine_v.to_bits(), volts.to_bits());
        assert_eq!(rounded_v.to_bits(), volts.to_bits());

        let (dropped, dropped_v) = supply_reading(&[
            (0, volts),
            (1_000_000, volts),
            (2_000_000, 2.0),
            (3_000_000, 2.0),
        ]);
        assert_eq!(dropped, 2_000_000);
        assert_eq!(dropped_v.to_bits(), 2.0_f64.to_bits());

        let flat_steps: &[&[u64]] = &[
            &[100_000],
            &[300_000],
            &[400_000],
            &[700_000],
            &[900_000],
            &[1_000_000],
            &[1_300_000],
            &[1_700_000],
            &[2_000_000],
            &[2_500_000],
            &[3_100_000, 200_000],
            &[400_000, 1_700_000, 900_000],
        ];
        let end = 20_000_000;
        assert_peak_meshes("flat", end, flat_steps, |_| volts, true);
        let (irregular, _) =
            supply_reading(&on_steps(&[400_000, 1_700_000, 900_000], end, &|_| volts));
        assert_eq!(irregular, 0);

        let moving: &[&[u64]] = &[
            &[1_000_000],
            &[2_000_000],
            &[4_000_000],
            &[400_000, 1_700_000, 900_000],
        ];
        let drift_end = 200_000_000;
        for (num, den) in [(1, 1), (1, 2), (2, 1), (3, 1)] {
            assert_peak_meshes(
                "drift",
                drift_end,
                moving,
                |t| {
                    let ulps = i64::try_from(t / 1_000_000).unwrap() * num / den;
                    places_from(volts, ulps)
                },
                false,
            );
            let (peak, _) = supply_reading(&on_steps(&[1_000_000], drift_end, &|t| {
                let ulps = i64::try_from(t / 1_000_000).unwrap() * num / den;
                places_from(volts, ulps)
            }));
            assert!(
                peak + 8_000_000 >= drift_end,
                "{num}/{den} ulp per us peaked at {peak}, {drift_end} expected near the end"
            );
        }

        let dip = 2.9_f64;
        let dip_for = 5_000_000_000u64;
        let rise_for = 30_000_000u64;
        assert_peak_meshes(
            "rise after a dip",
            dip_for + rise_for,
            moving,
            |t| {
                if t <= dip_for {
                    dip
                } else {
                    places_from(dip, -i64::try_from((t - dip_for) / 1_000_000).unwrap())
                }
            },
            false,
        );
    }

    /// Noise of `-amp` to `amp` last places for quantum `q` of signal `seed`.
    fn noise_places(seed: u64, q: u64, amp: u64) -> i64 {
        let mut x = ((seed << 32) | q).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        x ^= x >> 31;
        x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x ^= x >> 29;
        i64::try_from(x % (2 * amp + 1)).unwrap() - i64::try_from(amp).unwrap()
    }

    /// Meshes that step at most about 1 us, so each sees every level a 4 us noise quantum holds.
    const FINE_MESHES: &[&[u64]] = &[
        &[1_000_000],
        &[1_001_000],
        &[999_000],
        &[400_000],
        &[500_000],
        &[100_000],
        &[300_000, 1_000],
        &[700_000, 50_000],
        &[250_000, 900_000],
    ];

    /// A rail that sinks one last place every 40 us under noise of one or two places, each noise
    /// level held for 4 us, reports one `peak_ps` to within a step on every mesh that sees each
    /// level, at the voltage the rail had then.
    #[test]
    fn a_noisy_slow_supply_drift_reports_one_peak_on_every_fine_mesh() {
        for amp in [1, 2] {
            for seed in 0..6 {
                assert_peak_meshes(
                    &format!("noise of {amp} places, seed {seed}"),
                    400_000_000,
                    FINE_MESHES,
                    |t| {
                        let drift = i64::try_from(t / 40_000_000).unwrap();
                        places_from(3.0, drift + noise_places(seed, t / 4_000_000, amp))
                    },
                    false,
                );
            }
        }
    }

    /// A rail that holds one level under noise of one place, or steps two places, reads as that
    /// level throughout, so every mesh reports the sag's first row.
    #[test]
    fn a_supply_sag_within_rounding_of_its_level_reports_its_first_row() {
        let volts = 3.0_f64;
        let meshes: &[&[u64]] = &[
            &[1_000_000],
            &[2_000_000],
            &[400_000],
            &[999_000],
            &[1_001_000],
            &[3_100_000, 200_000],
            &[400_000, 1_700_000, 900_000],
            &[10_000_000],
        ];
        let end = 60_000_000;
        for every in [50_000, 500_000, 3_000_000] {
            assert_peak_meshes(
                &format!("one place each way every {every} ps"),
                end,
                meshes,
                |t| places_from(volts, noise_places(7, t / every, 1)),
                true,
            );
            assert_peak_meshes(
                &format!("two places apart every {every} ps"),
                end,
                meshes,
                |t| places_from(volts, 2 * i64::try_from((t / every) % 2).unwrap()),
                true,
            );
        }
        for places in [-2, 2] {
            let (peak, voltage) = supply_reading(&on_steps(&[1_000_000], end, &|t| {
                if t < 20_000_000 {
                    volts
                } else {
                    places_from(volts, places)
                }
            }));
            assert_eq!((peak, voltage.to_bits()), (0, volts.to_bits()));
        }
    }

    /// An episode shorter than the hold reports from its highest row by the same rule: the
    /// earliest row within rounding of it, at that row's own voltage.
    #[test]
    fn a_supply_episode_shorter_than_the_hold_reports_its_earliest_top_row() {
        let volts = 3.0_f64;
        let end = 800_000;
        let meshes: &[&[u64]] = &[
            &[100_000],
            &[30_000],
            &[45_000],
            &[70_000, 5_000],
            &[200_000, 10_000],
        ];
        assert_peak_meshes("short and flat", end, meshes, |_| volts, true);
        assert_peak_meshes(
            "short, rising one place every 0.3 us",
            end,
            meshes,
            |t| places_from(volts, -i64::try_from(t / 300_000).unwrap()),
            true,
        );
        let (first, first_v) = supply_reading(&on_steps(&[45_000], end, &|t| {
            places_from(volts, -i64::try_from(t / 300_000).unwrap())
        }));
        assert_eq!((first, first_v.to_bits()), (0, volts.to_bits()));
        assert_peak_meshes(
            "short, stepping up 1 mV at 0.5 us",
            end,
            meshes,
            |t| if t < 500_000 { volts } else { volts + 1e-3 },
            false,
        );
        assert_peak_meshes(
            "short, rising one place every 10 ns",
            end,
            meshes,
            |t| places_from(volts, -i64::try_from(t / 10_000).unwrap()),
            false,
        );
        let (dipped, dipped_v) = supply_reading(&[
            (0, volts),
            (200_000, 2.9),
            (400_000, places_from(volts, -1)),
            (600_000, 2.95),
        ]);
        assert_eq!((dipped, dipped_v.to_bits()), (0, volts.to_bits()));
    }

    /// A dip's level is the lowest the rail stayed under for 1 us, wherever the samples land. On a
    /// fall and a rise at 0.5 V/us it is a quarter volt over the bottom.
    #[test]
    fn a_supply_dip_reads_one_level_on_every_step_mesh() {
        let dip = |t: u64| 3.0 - (t.min(4_000_000 - t) as f64) / 2e6;
        for mesh in [&[10_000][..], &[70_000], &[130_000, 40_000], &[400_000]] {
            let (at, volts) = supply_reading(&on_steps(mesh, 2_900_000, &dip));
            assert!(
                (volts - 2.25).abs() < 1e-6,
                "{mesh:?}: {volts} V at {at} ps"
            );
        }
    }

    /// The hold window's min and max are the extremes of the rows inside it and of the rail where
    /// the window opens, exactly, and of rows at one voltage they name the earliest.
    #[test]
    fn the_supply_hold_window_bounds_are_its_true_extremes() {
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut windows = 0;
        for sequence in 0..300u64 {
            let start = 3.0_f64;
            let mut rows = vec![(0u64, start)];
            let mut ep = SupplyEpisode::start(
                SupplyEntry::Start,
                Time::ZERO,
                Time::ZERO,
                start,
                Timing::Run,
            );
            let mut walk = 0i64;
            for _ in 0..60 {
                let step = match next() % 4 {
                    0 => 1 + next() % 1_000,
                    1 => 900_000 + next() % 200_000,
                    _ => 1 + next() % 2_000_000,
                };
                let r = i64::try_from(next() % 7).unwrap();
                let v = match sequence % 4 {
                    0 => places_from(start, r - 3),
                    1 => {
                        walk += r % 3 - 1;
                        places_from(start, walk)
                    }
                    2 => [2.9, 2.95, 3.0, 3.05][usize::try_from(r % 4).unwrap()],
                    _ => start - 1e-4 * f64::from(u8::try_from(r).unwrap()),
                };
                let at = rows.last().unwrap().0 + step;
                rows.push((at, v));
                ep.push(Time::from_ps(at), v, false);
                let cutoff = at.saturating_sub(SUPPLY_HOLD_PS);
                let (lo, hi) = ep.window_bounds(cutoff).unwrap();
                let inside: Vec<(u64, f64)> =
                    rows.iter().copied().filter(|&(t, _)| t >= cutoff).collect();
                let opens_on_a_row = inside.first().is_some_and(|&(t, _)| t == cutoff);
                let opening = (!opens_on_a_row).then(|| (cutoff, voltage_at(&rows, cutoff)));
                let values = inside.iter().chain(opening.iter()).map(|&(_, v)| v);
                let want_lo = values.clone().fold(f64::INFINITY, f64::min);
                let want_hi = values.fold(f64::NEG_INFINITY, f64::max);
                for (got, want) in [(lo, want_lo), (hi, want_hi)] {
                    let earliest = rows
                        .iter()
                        .find(|&&(t, v)| t >= cutoff && v == want)
                        .map_or(cutoff, |&(t, _)| t);
                    assert_eq!(
                        (got.at.as_ps(), got.v.to_bits()),
                        (earliest, want.to_bits()),
                        "sequence {sequence} at {at} ps: got {} V at {} ps, want {want} V at \
                         {earliest} ps",
                        got.v,
                        got.at.as_ps()
                    );
                }
                windows += 1;
            }
        }
        assert_eq!(windows, 18_000);
    }
}
