//! The guarded ideal switch.
//!
//! A transistor driven hard from a pin is fully on or fully off for almost all of a run. In
//! either state its capacitances carry no current once its edge has settled, so its exact static
//! law alone gives every steady reading. A switch in [`Mode::On`] or [`Mode::Off`] keeps that
//! law, the Level-1 channel or the Ebers-Moll junctions, and stamps its own capacitances open.
//! An edge is then one restart solve, not the gate's charge and the drain's swing.
//!
//! Which transistors may switch is fixed when the circuit is built, by [`Switches::new`]. Each
//! one's state is part of the accepted state, a [`Held`], so a rejected step, a probe locating a
//! chip event or a rewind never changes it, and one call, chunked calls and rewinds write the
//! same run. The operating point always runs full physics.
//!
//! # Which transistor may switch
//!
//! A transistor's circuit is every net its drain, gate and source, or collector, base and
//! emitter, reach through parts other than itself, short of ground. A part joins all of its
//! pins, a relay its coil and its contacts apart, and an ideal voltage source ties its two nets
//! into one. So ground and every net an ideal source holds over it end the walk, and a
//! regulator, a diode, a chip or a source's series resistance does not.
//!
//! 1. Only a single switch qualifies. A transistor with another transistor anywhere on its
//!    circuit never enters: a bridge, a series pair, a load or a drive it shares. Nor does one
//!    that an ideal source feeds when that source feeds another transistor's circuit too: their
//!    edges meet on the source's readings, and a switch would measure the other's edges as its
//!    own and add their heat again at each flip.
//! 2. No coil on its circuit. A transistor never enters when an inductor or a relay coil has a
//!    pin on its circuit, through a resistor in parallel with it, on the supply, or behind a
//!    relay contact, open or closed, that may connect it later.
//! 3. Its source or emitter sits on ground or a net an ideal constant source holds, its gate or
//!    base reaches through resistors exactly one driver, a chip's push-pull output or a voltage
//!    source, and none of its pins reaches through resistors a net a chip samples as an analog
//!    input.
//!
//! # Sustained ratings
//!
//! A rating checked on a sustained average, a filter and an over-now average of its samples,
//! takes in every edge. Each edge measured on full physics records, for each such rating on the
//! switch's circuit or on a source that feeds it, the heat its filter took over the edge beyond
//! the edge's quiet value held from the driver's step. Each flip in the shortcut adds that heat
//! to the filter and the average at the flip, [`crate::ratings::Ratings::add_heat`], so they
//! read what full physics reads to the heat a later edge puts on them beyond the measured one.
//!
//! Vision rule 2 lets a crossing of such a filter move as far as the filter takes to change by
//! 0.1% of its limit. So the heat left wrong must stay under 0.1% of the limit. A flip that
//! matches its measured edge moves that edge's heat by at most 2.4% (an edge's heat goes with
//! about the 2.4th power of the supply, and a flip matches with the supply moved 1%), so the
//! heat is taken as wrong by [`BAND`], a twentieth, on every edge a filter still holds. A
//! switch whose edges could leave that much wrong locks, and so does one whose filter or
//! average comes within the band of its limit, so no crossing lands inside a left-out edge.
//!
//! # A level on the driver's net
//!
//! A level a chip reads on the net its driver holds, such as the pin that drives the switch,
//! turns at the driver's step, on full physics as in the shortcut, when the measured edges sit
//! clear of it on one side from their restart solve on. That level is no reading of the switch
//! and is not held to one side: a flip keeps it clear before and on the measured side after.
//! A level the switch's capacitances could move, at the gate's or base's own net, holds to its
//! side as every other level does.
//!
//! # When it enters
//!
//! The first edges always run on full physics. A switch enters only after one turn-on and one
//! turn-off have each run whole on full physics, from its driver's step until the switch reads
//! clearly in its new state with its own capacitances quiet, with no other restart inside.
//! Quiet is each capacitance carrying at most 1 nA plus a millionth of the most the edges'
//! capacitances carried. Each such edge records, for every reading a rating on its circuit or
//! on a source feeding it judges and every level a chip reads there, where it stood before and
//! after and the least and most it reached between, and for every column of a row the area the
//! edge put on it over its quiet value. It enters at the end of the second if every threshold
//! of those ratings and levels stays clear of where the edges took their readings by a
//! twentieth of the reading's range over the edges, and each edge took at most 1% of the span
//! between them. A switch that fails locks.
//!
//! The twentieth is measured. On full physics, every later edge of each circuit that enters
//! reaches within 9e-5 of its readings' range of the edge measured first. A supply moved 0.9%,
//! which a flip still matches, moves an edge's reach by 1.8% of the range, since power goes
//! with the square of the supply, so the margin is 2.5 times the most a matched edge moves.
//!
//! # The guards
//!
//! Each guard that trips locks the switch on full physics for the rest of the run:
//!
//! 1. Drive. Off needs `vgs` at least 0.5 V under the threshold, or `vbe` at most 0.3 V. On
//!    needs `vgs` at least 3 V over it with `|vds|` at most 0.15 of the overdrive, or a BJT whose
//!    base-collector junction is forward biased by 0.4 V, which is saturation. A driver that
//!    leaves its rail level, a pin turned to an input or a chip whose supply gate releases,
//!    trips it, and so does a supply that sags the drive.
//! 2. Edge. Each flip in the shortcut must be an edge it measured: the switch before and after
//!    within 1% of that edge's swing of where the measured one started and settled, and each
//!    sustained rating's reading within 1% of its range over the edges and 0.1% of its limit,
//!    since the heat added was measured on that reading. Its driver
//!    must have stepped. It may take at most 1% of the shortest span and of the span after it,
//!    and the areas the edges left out, summed, at most 0.1% of each column's range over the
//!    run. A restart it does not flip at must leave it where it was, by the same 1%, and not
//!    come within twice its last edge's length. A flip with a row, a chip's stop, a source's or
//!    a contact's edge or an input before its measured edge went quiet, or within twice its
//!    length, runs that edge on full physics instead: the switch steps out, measures the edge
//!    again in place of the one it had, and comes back once quiet. Every switch that would flip
//!    at the same restart steps out with it.
//! 3. Rating. At every step and every flip each threshold stays clear, by the same margin, of
//!    every reading, and at a flip of where the measured edge's excursions would take it. A
//!    sustained rating's filter and over-now average are readings, read with the edge's heat
//!    added. The heat the edges could leave wrong stays under 0.1% of each sustained limit. So
//!    nothing the shortcut leaves out can warn, nor move a level a chip reads, and a sustained
//!    crossing moves no further than vision rule 2 allows.
//! 4. Back feed. Current back through an on switch past its body diode's drop, or a transistor
//!    that conducts backwards.
//! 5. Watching. A switch on a net a caller watches runs full physics while the watch lasts, and
//!    enters again after it on the edges it measured. `step --until` watches the nets its
//!    condition reads.
//! 6. Solve. A solve with capacitances open that does not converge locks every switch still in
//!    the shortcut, and the solve runs again on full physics.
//!
//! # A call inside an edge
//!
//! A session that stops inside an edge the run left out, as `step --until` on the driver's
//! pin stops 1 ps after its edge, reads what full physics reads there. While a call stands
//! inside the edges a restart flipped through, the session holds that restart and accepts no
//! step after it. A reading there solves the edges on full physics from the restart, as a
//! [`LeftOut`] says, with the flipped switches' capacitances held where they stood before it.
//! Nothing else lands inside the edges, by guard 2. When that solve fails, the reading is its
//! fault, and the session runs on.
//!
//! An input, a world change, a serial send, a watch, or anything else a call does there solves
//! the restart again the way a run with that input inside the edges solves it: the edges run on
//! full physics from the restart, and the input lands where full physics lands it. When it lands
//! past the edges after all, the restart flips again, as that run flips. So a session split into
//! calls writes what one run with its inputs writes.
//!
//! # Where it runs
//!
//! Every session builds [`Switches`]. A batch run steps every transistor on full physics, so the
//! ngspice references check the exact models, unless a test or `orbe-run --shortcut` in a build
//! with the `switch-shortcut` feature asks for the shortcut.

use std::sync::Arc;

use orbe_model::{Drive, Time};

use crate::active;
use crate::chip;
use crate::element::Device;
use crate::finite::Finite;
use crate::lte::Stores;
use crate::mna::{Node, Probe, Solution};
use crate::name::{Name, Ref};
use crate::netlist::{Model, NetId, Netlist, PartId, Transient};
use crate::newton::{Circuit, Iterate};
use crate::ratings::{Ratings, Selected, Sustained, Threshold, Warns};
use crate::semiconductor::transistor::{self, Bjt, Mosfet};
use crate::watch::Signal;
use crate::world::Param;

/// Off needs the n-frame `vgs` this far under the threshold, in volt.
const OFF_MARGIN: f64 = 0.5;
/// On needs the n-frame `vgs` this far over the threshold, in volt.
const ON_OVERDRIVE: f64 = 3.0;
/// On needs `|vds|` at most this share of the overdrive, deep in the linear region.
const ON_VDS_SHARE: f64 = 0.15;
/// Off needs the n-frame `vbe` at most this, in volt.
const BJT_OFF_VBE: f64 = 0.3;
/// On needs the n-frame `vbe` at least this, in volt, so the base conducts.
const BJT_ON_VBE: f64 = 0.5;
/// On needs the internal base-collector junction forward biased by at least this, in volt:
/// both junctions conduct, so the load and not the base sets the collector current.
const BJT_SAT_VBC: f64 = 0.4;
/// An edge may take at most this share of the span after it, and of the shortest on or off
/// span seen.
const EDGE_SHARE: f64 = 0.01;
/// The areas the edges left out may reach this share of the time the switch has run the
/// shortcut, plus [`DRIFT_GRACE`] of the time from its entry to the run's stop, each times the
/// column's range. The two make the 0.1% of a column's span its mean may move.
const DRIFT_RATE: f64 = 5e-4;
const DRIFT_GRACE: f64 = 5e-4;
/// A switch has settled when each of its capacitances carries at most this, in ampere, plus
/// [`SETTLED_SHARE`] of its channel current. An edge's length runs to there.
const SETTLED_AMPS: f64 = 1e-6;
const SETTLED_SHARE: f64 = 1e-3;
/// A switch is quiet when each of its capacitances carries at most this, in ampere, plus
/// [`QUIET_SHARE`] of the most its edges' capacitances carried. Dropping the current left
/// moves a reading by a millionth of how far its edge moved it. It enters only quiet, and a
/// row may land after a flip only once the measured edge was quiet.
const QUIET_AMPS: f64 = 1e-9;
const QUIET_SHARE: f64 = 1e-6;
/// A BJT whose collector carries more than this into it, in ampere, is fed backward.
const BACK_AMPS: f64 = 1e-6;
/// A body diode's drop for a MOSFET whose part names none, in volt.
const BODY_DROP: f64 = 0.6;
/// A flip matches a measured edge when the switch's `v`, current and drive before and after
/// it are each within this share of the edge's swing of the measured edge's.
const EDGE_MATCH: f64 = 0.01;
/// A threshold stays clear of a reading by this share of the reading's range over the measured
/// edges, plus [`BAND_FLOOR`] of the threshold itself. An edge a flip matches to [`EDGE_MATCH`]
/// reaches within 1.8% of the range of the measured one, so the margin is 2.5 times that.
const BAND: f64 = 0.05;
const BAND_FLOOR: f64 = 1e-3;
/// Nothing else may land for this many edge lengths after a flip.
const LOOKAHEAD: f64 = 2.0;

/// Whether `x` is at most `limit`. NaN is not, so a guard written `!at_most(..)` trips on it.
fn at_most(x: f64, limit: f64) -> bool {
    x <= limit
}

/// Seconds from `from` to `to`.
fn seconds(from: Time, to: Time) -> f64 {
    (to.as_ps() as f64 - from.as_ps() as f64) / 1e12
}

/// What a switch runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Its full model, capacitances included. It may enter the shortcut.
    Full,
    /// Fully on, its capacitances open.
    On,
    /// Fully off, its capacitances open.
    Off,
    /// Its full model for the rest of the run, after a guard tripped.
    Locked,
}

/// Why a switch went back to, or stays on, full physics for the rest of the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guard {
    /// Its driver left its rail level, or its drive left clearly on or off.
    Drive,
    /// A flip that is not an edge it measured, one something else lands inside, or edges that
    /// take too long for their spans or would move a column's mean by more than 0.1%.
    Edge,
    /// A reading a rating judges, or a level a chip reads, near a threshold.
    Rating,
    /// Current back through it while on.
    BackFeed,
    /// A solve with capacitances open did not converge.
    Solve,
}

/// One change of a switch's mode, for the record of when each part ran the shortcut.
#[derive(Clone, Debug, PartialEq)]
pub struct SwitchEvent {
    pub at: Time,
    pub part: Name,
    pub change: SwitchChange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchChange {
    /// It entered the shortcut, on or off.
    Entered(Mode),
    /// A watch on one of its nets took it back to full physics until the watch ends.
    Watched,
    /// A guard took it back to full physics, or kept it there, for the rest of the run.
    Locked(Guard),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Nmos,
    Pmos,
    Npn,
    Pnp,
}

impl Kind {
    /// +1 for the n frame, -1 for the p frame.
    fn sign(self) -> f64 {
        match self {
            Kind::Nmos | Kind::Npn => 1.0,
            Kind::Pmos | Kind::Pnp => -1.0,
        }
    }
}

/// What drives a switch's gate or base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Driver {
    /// Output `output` of active chip `chip`.
    Output { chip: usize, output: usize },
    /// Voltage source `part`, which holds `net`.
    Source { part: PartId, net: NetId },
}

/// A transistor that may run as a switch, as the circuit was built.
#[derive(Clone, Debug)]
struct Switch {
    part: PartId,
    kind: Kind,
    /// Drain or collector, gate or base, source or emitter.
    pins: [NetId; 3],
    driver: Driver,
    /// Each of its capacitances, by index in `Stores`.
    stores: Vec<usize>,
    /// The readings the ratings of the parts on its circuit, and of the sources that feed it,
    /// judge.
    rated: Selected,
    /// Each form of each level a chip reads on its circuit, read after `rated`.
    levels: Vec<Signal>,
    /// Every threshold of `rated` and of `levels`, by reading in that order.
    thresholds: Vec<Threshold>,
    /// By threshold, whether it is a form of a level a chip reads on the net its driver holds.
    held: Vec<bool>,
}

/// Every transistor of a circuit that may run as a switch, found once when it is built.
pub(crate) struct Switches {
    list: Vec<Switch>,
    stores: usize,
    /// The run's stop and its rows.
    transient: Transient,
}

/// One edge measured on full physics.
#[derive(Debug, PartialEq)]
struct Edge {
    /// To on.
    on: bool,
    /// When the driver stepped.
    start: Time,
    /// From the driver's step until the switch settled, in seconds.
    seconds: f64,
    /// From the driver's step until the switch was quiet, in seconds.
    quiet: f64,
    /// The most any of its capacitances carried, in ampere.
    peak: f64,
    /// The switch's `v`, current and drive at the step before the driver's, and once quiet.
    from: [f64; 3],
    to: [f64; 3],
    /// The driver's level before its step and after.
    levels: [f64; 2],
    /// Each reading on the switch's circuit at the step before the driver's, once quiet, and
    /// the least and most it reached between, those two included.
    pre: Vec<f64>,
    post: Vec<f64>,
    lo: Vec<f64>,
    hi: Vec<f64>,
    /// The least and most each reading reached from the restart solve at the driver's step on.
    after_lo: Vec<f64>,
    after_hi: Vec<f64>,
    /// By sustained rating on its circuit, the heat its filter took over the edge beyond its
    /// quiet value held from the driver's step, in what the filter stores times seconds.
    heat: Vec<f64>,
    /// Each column of a row: the area the edge put on it over its quiet value, in its unit
    /// times seconds, and how far it ranged, at least 1e-9 of its size.
    areas: Vec<f64>,
    ranges: Vec<f64>,
}

/// An edge being measured.
#[derive(Clone, Debug, PartialEq)]
struct Measuring {
    on: bool,
    start: Time,
    /// When it settled, in seconds from `start`.
    settled: Option<f64>,
    /// The most any of the switch's capacitances carried so far, in ampere.
    peak: f64,
    from: [f64; 3],
    levels: [f64; 2],
    pre: Vec<f64>,
    lo: Vec<f64>,
    hi: Vec<f64>,
    after_lo: Vec<f64>,
    after_hi: Vec<f64>,
    /// By sustained rating, what its filter took since `start`, each sample held as the filter
    /// holds it, in what it stores times seconds, and the last sample it took. `None` before
    /// the first step after the restart, whose sample holds back to it.
    heat: Vec<f64>,
    heat_last: Option<Vec<f64>>,
    /// Each column at `start`, its integral from there over that value, and its least and
    /// most.
    base: Vec<f64>,
    integral: Vec<f64>,
    low: Vec<f64>,
    high: Vec<f64>,
    /// The last row, and its time.
    last: Vec<f64>,
    last_at: Time,
}

/// One switch's state in an accepted point.
#[derive(Clone, Debug, PartialEq)]
struct State {
    mode: Mode,
    /// A caller watches one of its nets, so it runs full physics.
    watched: bool,
    /// Its driver's level at the last accepted point, `None` while it holds none.
    level: Option<f64>,
    /// The edge being measured.
    measuring: Option<Box<Measuring>>,
    /// The last whole edge measured to off, and to on.
    edges: [Option<Arc<Edge>>; 2],
    /// In the shortcut: by threshold, +1 when its reading sat over it at entry and -1 under.
    sides: Option<Arc<[f64]>>,
    /// When it first entered the shortcut. `None` before it has.
    entered: Option<Time>,
    /// Out of the shortcut for one edge with a row inside, which runs on full physics.
    out: bool,
    /// When its driver last stepped.
    stepped: Time,
    /// When its mode last changed.
    since: Time,
    /// `since` was a flip, so the span from it is a whole on or off span.
    whole: bool,
    /// The shortest whole on or off span seen, in ps. `u64::MAX` before one.
    shortest: u64,
    /// By column of a row, the areas the edges it flipped through left out, summed since it
    /// first entered. `None` before its first flip.
    drift: Option<Arc<[f64]>>,
}

impl State {
    const FULL: State = State {
        mode: Mode::Full,
        watched: false,
        level: None,
        measuring: None,
        edges: [None, None],
        sides: None,
        entered: None,
        out: false,
        stepped: Time::ZERO,
        since: Time::ZERO,
        whole: false,
        shortest: u64::MAX,
        drift: None,
    };

    fn shortcut(&self) -> bool {
        matches!(self.mode, Mode::On | Mode::Off) && !self.watched
    }

    /// Runs full physics and may measure an edge or enter.
    fn open(&self) -> bool {
        self.mode == Mode::Full && !self.watched
    }

    /// Wants a sample of every step's end, to measure an edge or to enter.
    fn sampling(&self) -> bool {
        self.open()
    }

    /// The measured edge to `mode`.
    fn edge(&self, mode: Mode) -> Option<&Arc<Edge>> {
        self.edges[usize::from(mode == Mode::On)].as_ref()
    }
}

/// What [`Held`] holds where no transistor may run as a guarded switch.
pub(crate) static NONE_HELD: Held = Held {
    states: Vec::new(),
    dropped: Vec::new(),
    skip: Vec::new(),
};

/// Every switch's state at an accepted point, by switch, and what a solve from it reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Held {
    states: Vec<State>,
    /// The parts that stamp their capacitances open, sorted, for [`Conditions::dropped`].
    ///
    /// [`Conditions::dropped`]: crate::newton::Conditions::dropped
    pub(crate) dropped: Vec<PartId>,
    /// By store, whether it is an open capacitance, for [`crate::lte::error`].
    pub(crate) skip: Vec<bool>,
}

/// The edges the switches flipped through at a restart, which the run leaves out. A reading
/// that stands inside them is solved on full physics from here, as `Session::probe` says, so a
/// stop inside an edge reads what full physics reads there.
pub(crate) struct LeftOut {
    /// The restart.
    pub(crate) at: Time,
    /// The step's end before the restart, whose capacitances full physics holds through it.
    pub(crate) step: Iterate,
    /// For a chip's or a core's edge, the accepted point before that step and the step's
    /// length in seconds, which set the first step after the restart. `None` for a source's or
    /// a contact's edge.
    pub(crate) before: Option<(Solution, f64)>,
    /// The parts whose capacitances stay open through the edges, of each switch in the
    /// shortcut that did not flip there, and by store whether it is one of theirs.
    pub(crate) dropped: Vec<PartId>,
    pub(crate) skip: Vec<bool>,
}

impl LeftOut {
    /// The capacitances open through the edges, as a solve inside them reads them.
    pub(crate) fn open(&self) -> Held {
        Held {
            dropped: self.dropped.clone(),
            skip: self.skip.clone(),
            ..Held::default()
        }
    }
}

impl Held {
    /// Each switch's mode, in part order.
    #[cfg_attr(not(any(test, feature = "switch-shortcut")), allow(dead_code))]
    pub(crate) fn modes(&self) -> impl Iterator<Item = Mode> + '_ {
        self.states.iter().map(|state| match state.watched {
            true if state.mode != Mode::Locked => Mode::Full,
            _ => state.mode,
        })
    }
}

/// A switch's drive and current at one solution, in its n frame.
#[derive(Clone, Copy, Debug)]
struct Reading {
    /// Clearly on, as guard 1 has it.
    on: bool,
    /// Clearly off.
    off: bool,
    /// `vds` or `vce`.
    v: f64,
    /// The drain or collector current.
    current: f64,
    /// The gate or base voltage over the source or emitter.
    control: f64,
    /// Current back through it.
    back: bool,
    /// Its own capacitances carry next to nothing.
    settled: bool,
    /// The most any of its capacitances carries, in ampere.
    caps: f64,
}

impl Reading {
    fn ends(&self) -> [f64; 3] {
        [self.v, self.current, self.control]
    }

    /// Whether its capacitances carry at most a millionth of `peak`, as [`QUIET_AMPS`] says.
    fn quiet(&self, peak: f64) -> bool {
        at_most(self.caps, QUIET_AMPS + QUIET_SHARE * peak)
    }

    fn mode(&self) -> Option<Mode> {
        match (self.on, self.off) {
            (true, _) => Some(Mode::On),
            (_, true) => Some(Mode::Off),
            _ => None,
        }
    }
}

/// Each switch's readings at one row, `None` for a switch that takes none there.
pub(crate) type Samples = Vec<Option<Vec<f64>>>;

/// What [`Switches::check`] made of a step's end.
pub(crate) struct Checked {
    /// Each switch a guard tripped on, with the guard.
    pub(crate) trips: Vec<(usize, Guard)>,
    /// The readings of each switch in the shortcut.
    pub(crate) samples: Samples,
}

/// What [`Switches::flips`] made of a restart.
pub(crate) struct Flipped {
    pub(crate) held: Held,
    /// Each switch whose edge runs on full physics, for something landing inside it.
    pub(crate) out: Vec<usize>,
    /// Each switch a guard tripped on, with the guard.
    pub(crate) trips: Vec<(usize, Guard)>,
    /// The heat each flip's measured edge put on each sustained rating, by rating watch, for
    /// [`Ratings::add_heat`].
    pub(crate) heat: Vec<(usize, f64)>,
    /// Each switch that flipped, and the last time inside their edges: where the longest of
    /// their measured edges went quiet, or twice its length after the restart when that is later.
    pub(crate) flipped: Vec<usize>,
    pub(crate) until: Time,
}

/// One restart as the switches see it.
pub(crate) struct Restart<'a> {
    pub(crate) at: Time,
    /// The step's end, its row and each switch's readings there.
    pub(crate) step: &'a Solution,
    pub(crate) step_row: &'a [Finite],
    pub(crate) ends: &'a Samples,
    /// The restart solve and its row.
    pub(crate) x: &'a Solution,
    pub(crate) row: &'a [Finite],
    /// The cores and chip states the restart was solved with.
    pub(crate) cores: &'a [active::Core],
    pub(crate) chips: &'a [chip::State],
    /// The earliest time after `at` anything else lands, as far as a look ahead sees: a chip's
    /// stop, a source's or a contact's edge.
    pub(crate) ahead: Time,
}

impl Switches {
    /// The transistors of `circuit` that may run as a switch, in a run of `transient`, as the
    /// module says.
    pub(crate) fn new(
        circuit: &Circuit,
        stores: &Stores,
        ratings: &Ratings,
        transient: Transient,
    ) -> Switches {
        let netlist = &circuit.netlist;
        let rails = fixed_rails(netlist);
        let sampled = sampled_nets(circuit);
        let ties = Ties::new(netlist);
        let transistors: Vec<(PartId, Kind, [NetId; 3])> = netlist
            .parts()
            .filter_map(|(id, part)| {
                let kind = match part.model {
                    Model::Nmos(_) => Kind::Nmos,
                    Model::Pmos(_) => Kind::Pmos,
                    Model::Npn(_) => Kind::Npn,
                    Model::Pnp(_) => Kind::Pnp,
                    _ => return None,
                };
                let pins = part.model.pins().try_into();
                Some((id, kind, pins.expect("a transistor has three pins")))
            })
            .collect();
        // The ideal sources each transistor's circuit draws on, through every part.
        let fed: Vec<Vec<PartId>> = transistors
            .iter()
            .map(|&(id, _, pins)| feeding(netlist, &reach(netlist, &ties, id, pins)))
            .collect();
        let mut list = Vec::new();
        for (t, &(id, kind, pins)) in transistors.iter().enumerate() {
            if !rails[pins[2].index()] || pins[0] == pins[1] || pins[1] == pins[2] {
                continue;
            }
            // Two transistors a source feeds each put their edges on its readings, and each
            // switch measures the other's edges that land inside its own.
            let shared = fed.iter().enumerate().any(|(other, sources)| {
                other != t && sources.iter().any(|source| fed[t].contains(source))
            });
            if shared {
                continue;
            }
            let Some(driver) = trace_drive(circuit, &rails, id, pins) else {
                continue;
            };
            let reached = pins
                .iter()
                .flat_map(|&net| through_resistors(netlist, &rails, net))
                .any(|net| sampled[net.index()]);
            if reached {
                continue;
            }
            let Some(on) = circuit_of(netlist, &ties, id, pins) else {
                continue;
            };
            let names: Vec<&Name> = on
                .parts
                .iter()
                .chain(&fed[t])
                .map(|&p| &netlist.part(p).name)
                .collect();
            let rated = ratings.select(|name| names.contains(&name));
            let nodes: Vec<Node> = on.nets.iter().map(|&net| Node::from(net)).collect();
            let levels = circuit.watches.reading(&nodes);
            let mut thresholds = rated.thresholds.clone();
            thresholds.extend((0..levels.len()).map(|k| Threshold {
                reading: rated.len() + k,
                value: 0.0,
                warns: Warns::Crossing,
            }));
            // A form of the level a chip reads on the pin that drives the switch crosses where
            // its driver steps, which is no reading of the switch's.
            let driven = Node::from(driver_net(circuit, driver));
            let mut held = vec![false; rated.thresholds.len()];
            held.extend(
                levels
                    .iter()
                    .map(|form| form.terms.contains(&(driven, 1.0))),
            );
            list.push(Switch {
                part: id,
                kind,
                pins,
                driver,
                stores: (0..stores.len())
                    .filter(|&k| stores.part(k) == id.index())
                    .collect(),
                rated,
                levels,
                thresholds,
                held,
            });
        }
        Switches {
            list,
            stores: stores.len(),
            transient,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Every switch on its full model, as at t = 0, each with its driver's level there.
    pub(crate) fn start(
        &self,
        circuit: &Circuit,
        cores: &[active::Core],
        chips: &[chip::State],
    ) -> Held {
        let mut held = Held {
            states: self
                .list
                .iter()
                .map(|switch| State {
                    level: self.level(switch, circuit, Time::ZERO, cores, chips),
                    ..State::FULL
                })
                .collect(),
            dropped: Vec::new(),
            skip: Vec::new(),
        };
        self.sync(&mut held);
        held
    }

    /// `dropped` and `skip` from the states.
    fn sync(&self, held: &mut Held) {
        held.dropped.clear();
        held.skip.clear();
        if !held.states.iter().any(State::shortcut) {
            return;
        }
        held.skip.resize(self.stores, false);
        for (switch, state) in self.list.iter().zip(&held.states) {
            if state.shortcut() {
                held.dropped.push(switch.part);
                for &k in &switch.stores {
                    held.skip[k] = true;
                }
            }
        }
        held.dropped.sort_unstable();
    }

    /// A switch's name, for the record.
    fn name<'n>(&self, netlist: &'n Netlist, k: usize) -> &'n Name {
        &netlist.part(self.list[k].part).name
    }

    /// Whether its driver holds a rail level: a push-pull output driven high or low, of a chip
    /// its supply gate has not released, or a source.
    fn stiff(
        &self,
        switch: &Switch,
        circuit: &Circuit,
        cores: &[active::Core],
        chips: &[chip::State],
    ) -> bool {
        self.level(switch, circuit, Time::ZERO, cores, chips)
            .is_some()
    }

    /// The level its driver holds from `at`: 1 high and 0 low for a chip's output, a source's
    /// volts. `None` while it holds none.
    fn level(
        &self,
        switch: &Switch,
        circuit: &Circuit,
        at: Time,
        cores: &[active::Core],
        chips: &[chip::State],
    ) -> Option<f64> {
        match switch.driver {
            Driver::Source { part, .. } => match &circuit.netlist.part(part).model {
                Model::VoltageSource(source) => Some(source.voltage.after(at)),
                _ => unreachable!("a source drives"),
            },
            Driver::Output { chip, output } => {
                if circuit.released(chips, chip) {
                    return None;
                }
                match cores.get(chip)?.drive().get(output)? {
                    Drive::High => Some(1.0),
                    Drive::Low => Some(0.0),
                    Drive::PullUp | Drive::Off => None,
                }
            }
        }
    }

    fn read(&self, switch: &Switch, circuit: &Circuit, x: &Solution) -> Reading {
        let probe = Probe {
            layout: &circuit.layout,
            part: switch.part,
            x,
        };
        let s = switch.kind.sign();
        let [d, g, e] = switch.pins.map(|net| x.node(Node::from(net)));
        let model = &circuit.netlist.part(switch.part).model;
        match model {
            Model::Nmos(m) => read_mos(&m.0, s, [d, g, e], &probe),
            Model::Pmos(m) => read_mos(&m.0, s, [d, g, e], &probe),
            Model::Npn(b) => read_bjt(&b.0, s, [d, g, e], &probe),
            Model::Pnp(b) => read_bjt(&b.0, s, [d, g, e], &probe),
            _ => unreachable!("a switch is a transistor"),
        }
    }

    /// Switch `k`'s readings on `row` and `x` at `at`: those its circuit's ratings judge, then
    /// the levels its chips read. `heat` is added to the sustained ratings' filters, as
    /// [`Ratings::read_selected`] adds it.
    #[allow(clippy::too_many_arguments)]
    fn sample(
        &self,
        k: usize,
        ratings: &Ratings,
        at: Time,
        row: &[Finite],
        x: &Solution,
        cores: &[active::Core],
        chips: &[chip::State],
        heat: Option<&[f64]>,
    ) -> Vec<f64> {
        let switch = &self.list[k];
        let mut out = Vec::with_capacity(switch.thresholds.len());
        ratings.read_selected(&switch.rated, at, row, cores, chips, heat, &mut out);
        out.extend(switch.levels.iter().map(|signal| signal.at(x)));
        out
    }

    /// The guards a step from `start` to `x` at `at` trips, from the state it started from: a
    /// drive that left clearly on or off, a switch the step moved, current back through an on
    /// switch, or a reading near a threshold. `row` is the step's end and `cores` and `chips`
    /// what it was solved with.
    #[allow(clippy::too_many_arguments)]
    #[cold]
    #[inline(never)]
    pub(crate) fn check(
        &self,
        held: &Held,
        circuit: &Circuit,
        ratings: &Ratings,
        at: Time,
        row: &[Finite],
        start: &Solution,
        x: &Solution,
        cores: &[active::Core],
        chips: &[chip::State],
    ) -> Checked {
        let mut trips = Vec::new();
        let mut samples = vec![None; self.list.len()];
        for (k, switch) in self.list.iter().enumerate() {
            let state = &held.states[k];
            if !state.shortcut() {
                continue;
            }
            if !self.stiff(switch, circuit, cores, chips) {
                trips.push((k, Guard::Drive));
                continue;
            }
            let reading = self.read(switch, circuit, x);
            if reading.mode() != Some(state.mode) {
                trips.push((k, Guard::Drive));
                continue;
            }
            if state.mode == Mode::On && reading.back {
                trips.push((k, Guard::BackFeed));
                continue;
            }
            // Between flips the switch follows the rest of the circuit slowly. A step that
            // moves it is one where the capacitances it dropped would have carried current, as
            // the first step after an entry its own tail still moved does.
            let before = self.read(switch, circuit, start);
            if !self.near(state, before.ends(), reading.ends(), 2) {
                trips.push((k, Guard::Edge));
                continue;
            }
            let sample = self.sample(k, ratings, at, row, x, cores, chips, None);
            if !self.clear(k, state, &sample) {
                trips.push((k, Guard::Rating));
                continue;
            }
            samples[k] = Some(sample);
        }
        Checked { trips, samples }
    }

    /// Each switch's readings at a step's end that is about to be accepted: those `checked`
    /// took of the switches in the shortcut, and new ones of each switch that measures or waits
    /// for an edge. `cores` and `chips` are what the step was solved with.
    #[allow(clippy::too_many_arguments)]
    #[cold]
    #[inline(never)]
    pub(crate) fn ends(
        &self,
        held: &Held,
        checked: Samples,
        ratings: &Ratings,
        at: Time,
        row: &[Finite],
        x: &Solution,
        cores: &[active::Core],
        chips: &[chip::State],
    ) -> Samples {
        let mut samples = checked;
        samples.resize(self.list.len(), None);
        for (k, state) in held.states.iter().enumerate() {
            if state.sampling() && samples[k].is_none() {
                samples[k] = Some(self.sample(k, ratings, at, row, x, cores, chips, None));
            }
        }
        samples
    }

    /// `held` after a step's end at `at` that is not a restart, as [`Self::step_end`] takes it.
    #[cold]
    #[inline(never)]
    pub(crate) fn stepped(
        &self,
        held: &Held,
        circuit: &Circuit,
        at: Time,
        x: &Solution,
        row: &[Finite],
        ends: &Samples,
    ) -> Held {
        let mut held = held.clone();
        self.step_end(&mut held, circuit, at, x, row, ends);
        held
    }

    /// Takes a step's end at `at` into each edge being measured, and ends an edge whose switch
    /// reads clearly in its new state with its capacitances quiet there.
    pub(crate) fn step_end(
        &self,
        held: &mut Held,
        circuit: &Circuit,
        at: Time,
        x: &Solution,
        row: &[Finite],
        ends: &Samples,
    ) {
        for (k, switch) in self.list.iter().enumerate() {
            let state = &mut held.states[k];
            let (Some(measuring), Some(sample)) = (state.measuring.as_mut(), &ends[k]) else {
                continue;
            };
            measuring.take(at, row, sample, Some(&switch.rated.heats));
            let reading = self.read(switch, circuit, x);
            measuring.peak = measuring.peak.max(reading.caps);
            let want = if measuring.on { Mode::On } else { Mode::Off };
            if reading.mode() != Some(want) || !reading.settled {
                continue;
            }
            if measuring.settled.is_none() {
                measuring.settled = Some(seconds(measuring.start, at));
            }
            if !reading.quiet(measuring.peak) {
                continue;
            }
            let measuring = state.measuring.take().expect("measuring");
            let edge = measuring.end(at, reading.ends(), sample, row, &switch.rated.heats);
            let to = usize::from(edge.on);
            state.edges[to] = Some(Arc::new(edge));
        }
    }

    /// At an accepted point `at` that is not a restart, each switch that holds a turn-on and a
    /// turn-off measured on full physics, and is clearly on or off with its capacitances
    /// quiet, enters the shortcut, or locks when its edges or its readings keep it out. One
    /// that ran an edge on full physics for a row inside it comes back the same way, with what
    /// it summed since it first entered.
    #[allow(clippy::too_many_arguments)]
    #[cold]
    #[inline(never)]
    pub(crate) fn enter(
        &self,
        held: &mut Held,
        circuit: &Circuit,
        at: Time,
        x: &Solution,
        ends: &Samples,
        events: &mut Vec<SwitchEvent>,
    ) {
        let mut changed = false;
        for (k, switch) in self.list.iter().enumerate() {
            let state = &held.states[k];
            if !state.open() || state.measuring.is_some() {
                continue;
            }
            let ([Some(off), Some(on)], Some(sample)) = (&state.edges, &ends[k]) else {
                continue;
            };
            let (off, on) = (Arc::clone(off), Arc::clone(on));
            let reading = self.read(switch, circuit, x);
            let Some(mode) = reading.mode() else { continue };
            let quiet = reading.settled && reading.quiet(off.peak.max(on.peak));
            if !quiet || (mode == Mode::On && reading.back) {
                continue;
            }
            let (first, last) = match on.start < off.start {
                true => (&on, &off),
                false => (&off, &on),
            };
            let span = seconds(first.start, last.start);
            let shortest = state.shortest.min(last.start.as_ps() - first.start.as_ps());
            let guard = if !self.sides_hold(k, sample) {
                Some(Guard::Rating)
            } else if !(at_most(on.seconds, EDGE_SHARE * span)
                && at_most(off.seconds, EDGE_SHARE * span))
            {
                Some(Guard::Edge)
            } else if !self.heat_clear(k, [&*off, &*on], shortest) {
                Some(Guard::Rating)
            } else {
                let sides = self.sides(k, sample);
                let state = State {
                    sides: Some(sides.clone()),
                    ..state.clone()
                };
                let clear = self.clear(k, &state, sample)
                    && [&off, &on]
                        .iter()
                        .all(|edge| self.hull_clear(k, &state, edge, &edge.pre, &edge.post));
                (!clear).then_some(Guard::Rating)
            };
            let state = &mut held.states[k];
            let back = state.out;
            let change = match guard {
                Some(guard) => {
                    *state = State {
                        mode: Mode::Locked,
                        since: at,
                        ..State::FULL
                    };
                    Some(SwitchChange::Locked(guard))
                }
                None => {
                    let sides = self.sides(k, sample);
                    *state = State {
                        mode,
                        sides: Some(sides),
                        entered: Some(state.entered.unwrap_or(at)),
                        out: false,
                        since: state.stepped,
                        whole: true,
                        shortest,
                        ..state.clone()
                    };
                    (!back).then_some(SwitchChange::Entered(mode))
                }
            };
            changed = true;
            if let Some(change) = change {
                events.push(SwitchEvent {
                    at,
                    part: self.name(&circuit.netlist, k).clone(),
                    change,
                });
            }
        }
        if changed {
            self.sync(held);
        }
    }

    /// The side of each threshold switch `k`'s readings sit on in `sample`: +1 over and -1
    /// under.
    fn sides(&self, k: usize, sample: &[f64]) -> Arc<[f64]> {
        self.list[k]
            .thresholds
            .iter()
            .map(|t| match sample[t.reading] > t.value {
                true => 1.0,
                false => -1.0,
            })
            .collect()
    }

    /// Whether each reading of `sample` sits on its thresholds' quiet sides: under where over
    /// warns, over where under warns, and off any it would cross.
    fn sides_hold(&self, k: usize, sample: &[f64]) -> bool {
        self.list[k].thresholds.iter().all(|t| {
            let v = sample[t.reading];
            match t.warns {
                Warns::Over => v < t.value,
                Warns::Under => v > t.value,
                Warns::Crossing => v != t.value,
                Warns::UnderWhenLoud { quiet } => v < quiet || v > t.value,
            }
        })
    }

    /// How far threshold `t` of switch `k` must stay from its reading: [`BAND`] of the reading's
    /// range over the measured edges and [`BAND_FLOOR`] of the threshold.
    fn band(&self, state: &State, t: &Threshold) -> f64 {
        let range = state
            .edges
            .iter()
            .flatten()
            .map(|edge| edge.hi[t.reading] - edge.lo[t.reading])
            .fold(0.0, f64::max);
        BAND * range + BAND_FLOOR * t.value.abs()
    }

    /// Whether every reading of `sample` stays clear of its thresholds on its side by the band,
    /// and a level on the driver's net on either side.
    fn clear(&self, k: usize, state: &State, sample: &[f64]) -> bool {
        let Some(sides) = &state.sides else {
            return false;
        };
        let switch = &self.list[k];
        switch
            .thresholds
            .iter()
            .zip(sides.iter())
            .zip(&switch.held)
            .all(|((t, &side), &held)| {
                let v = sample[t.reading];
                let band = self.band(state, t);
                match t.warns {
                    _ if held => (v - t.value).abs() > band,
                    Warns::UnderWhenLoud { quiet } => v < quiet || v - band > t.value,
                    _ => side * (v - t.value) > band,
                }
            })
    }

    /// Whether the heat the edges of switch `k` add to each sustained rating's filter, wrong by
    /// [`BAND`], stays within [`BAND_FLOOR`] of its limit: so a crossing moves no further than
    /// its signal takes to change that much. An on and an off edge land at most once per two
    /// of the `shortest` spans in ps, and a filter or an average holds at most one pair more.
    fn heat_clear(&self, k: usize, [off, on]: [&Edge; 2], shortest: u64) -> bool {
        let span = shortest as f64 / 1e12;
        self.list[k].rated.heats.iter().enumerate().all(|(j, h)| {
            let window = h.recent.map_or(h.tau, |recent| recent.min(h.tau));
            let pair = off.heat[j].abs() + on.heat[j].abs();
            let held = pair * (1.0 / (2.0 * span) + 1.0 / window);
            at_most(BAND * held, BAND_FLOOR * h.stored(h.limit))
        })
    }

    /// Whether a flip from `pre` to `post` starts and ends where `edge` did on each sustained
    /// rating's reading, within [`EDGE_MATCH`] of how far it ranged over the measured edges and
    /// [`BAND_FLOOR`] of its limit. The heat an edge adds is measured over that reading, so a
    /// rating the edge shares with another load, or one the restart left away from its quiet
    /// value, keeps the measured heat only when the reading does too.
    fn heat_matches(
        &self,
        k: usize,
        state: &State,
        edge: &Edge,
        pre: &[f64],
        post: &[f64],
    ) -> bool {
        self.list[k].rated.heats.iter().all(|h| {
            let r = h.reading;
            let range = state
                .edges
                .iter()
                .flatten()
                .map(|edge| edge.hi[r] - edge.lo[r])
                .fold(0.0, f64::max);
            let near = EDGE_MATCH * range + BAND_FLOOR * h.limit;
            at_most((pre[r] - edge.pre[r]).abs(), near)
                && at_most((post[r] - edge.post[r]).abs(), near)
        })
    }

    /// Whether a flip from `pre` to `post` stays clear of every threshold of switch `k`, with
    /// the excursions `edge` made past its own ends and the band.
    ///
    /// A level on the driver's net turns, if at all, at the driver's step: the measured edge
    /// sat clear of it on one side from its restart solve on, and the flip sits clear of it
    /// before and, on that side, after.
    fn hull_clear(&self, k: usize, state: &State, edge: &Edge, pre: &[f64], post: &[f64]) -> bool {
        let Some(sides) = &state.sides else {
            return false;
        };
        let switch = &self.list[k];
        switch
            .thresholds
            .iter()
            .zip(sides.iter())
            .zip(&switch.held)
            .all(|((t, &side), &held)| {
                let r = t.reading;
                let band = self.band(state, t);
                if held {
                    let after = if edge.after_lo[r] - band > t.value {
                        1.0
                    } else if edge.after_hi[r] + band < t.value {
                        -1.0
                    } else {
                        return false;
                    };
                    return (pre[r] - t.value).abs() > band && after * (post[r] - t.value) > band;
                }
                let up = (edge.hi[r] - edge.pre[r].max(edge.post[r])).max(0.0);
                let down = (edge.pre[r].min(edge.post[r]) - edge.lo[r]).max(0.0);
                let (p, q) = (pre[r], post[r]);
                let low = p.min(q) - down - band;
                let high = p.max(q) + up + band;
                match t.warns {
                    Warns::UnderWhenLoud { quiet } => {
                        let loud = |v: f64| v >= quiet;
                        let ends = [p, q].iter().all(|&v| !loud(v) || v - band > t.value);
                        let between = !(loud(p) && loud(q)) || low > t.value;
                        ends && between
                    }
                    _ if side > 0.0 => low > t.value,
                    _ => high < t.value,
                }
            })
    }

    /// The switches of a restart solve, from `prior`, the state the step before it ran on.
    /// A switch in the shortcut whose driver stepped flips, and the guards check the edge it
    /// leaves out against the one it measured. One that does not flip must stay where it was.
    /// When a row or anything else would land inside the edges the restart flips through, each
    /// runs its edge on full physics instead.
    pub(crate) fn flips(
        &self,
        prior: &Held,
        circuit: &Circuit,
        ratings: &Ratings,
        restart: &Restart<'_>,
    ) -> Flipped {
        let at = restart.at;
        let mut held = prior.clone();
        let mut trips = Vec::new();
        let mut heat = Vec::new();
        let mut flipped = Vec::new();
        let mut until = at;
        for (k, switch) in self.list.iter().enumerate() {
            let state = &prior.states[k];
            if !state.shortcut() {
                continue;
            }
            let Some(level) = self.level(switch, circuit, at, restart.cores, restart.chips) else {
                trips.push((k, Guard::Drive));
                continue;
            };
            let after = self.read(switch, circuit, restart.x);
            let Some(mode) = after.mode() else {
                trips.push((k, Guard::Drive));
                continue;
            };
            if mode == Mode::On && after.back {
                trips.push((k, Guard::BackFeed));
                continue;
            }
            let before = self.read(switch, circuit, restart.step);
            let pre = restart.ends[k]
                .as_ref()
                .expect("a switch in the shortcut was read");
            // A flip adds the heat its measured edge put on each sustained rating.
            let edge = state.edge(mode).filter(|_| mode != state.mode);
            let post = self.sample(
                k,
                ratings,
                at,
                restart.row,
                restart.x,
                restart.cores,
                restart.chips,
                edge.map(|edge| &edge.heat[..]),
            );
            let stepped = state.level.map(|from| [from, level]);
            if let Some(guard) = self.flip(state, mode, stepped, &before, &after, at) {
                trips.push((k, guard));
                continue;
            }
            let Some(edge) = edge else {
                if !self.clear(k, state, &post) {
                    trips.push((k, Guard::Rating));
                }
                held.states[k].level = Some(level);
                continue;
            };
            if !self.heat_matches(k, state, edge, pre, &post) {
                trips.push((k, Guard::Edge));
                continue;
            }
            let span = at.as_ps() - state.since.as_ps();
            let shortest = match state.whole {
                true => state.shortest.min(span),
                false => state.shortest,
            };
            let [Some(off), Some(on)] = &state.edges else {
                unreachable!("a switch in the shortcut measured each edge");
            };
            if !self.heat_clear(k, [&**off, &**on], shortest)
                || !self.hull_clear(k, state, edge, pre, &post)
                || !self.clear(k, state, &post)
            {
                trips.push((k, Guard::Rating));
                continue;
            }
            // The edge runs until it went quiet, and nothing else may land for twice its length.
            let quiet = (edge.quiet * 1e12).ceil() as u64;
            let twice = (LOOKAHEAD * edge.seconds * 1e12).ceil() as u64;
            until = until.max(Time::from_ps(at.as_ps().saturating_add(quiet.max(twice))));
            flipped.push(k);
            let next = &mut held.states[k];
            next.shortest = shortest;
            next.mode = mode;
            next.since = at;
            next.stepped = at;
            next.whole = true;
            next.level = Some(level);
            next.drift = Some(drifted(state, edge).into());
            heat.extend(
                switch
                    .rated
                    .heats
                    .iter()
                    .zip(&edge.heat)
                    .map(|(h, &joules)| (h.watch, joules)),
            );
        }
        // A row inside the edges would show the switches already flipped, while full physics
        // still ran their gates' or bases' charge there. So would a chip's stop, a source's or a
        // contact's edge, or an input. Each edge then runs on full physics, so one input inside
        // the edges puts all of them there, whichever switch's edge it lands inside.
        let inside = self.transient.next_row_after(at) <= until || restart.ahead <= until;
        let out = match !flipped.is_empty() && inside {
            true => {
                heat.clear();
                std::mem::take(&mut flipped)
            }
            false => Vec::new(),
        };
        trips.sort_by_key(|&(k, _)| k);
        trips.dedup_by_key(|&mut (k, _)| k);
        Flipped {
            held,
            trips,
            out,
            heat,
            flipped,
            until,
        }
    }

    /// Takes each switch of `out` out of the shortcut for the edge at its driver's step, which
    /// runs on full physics. It keeps its edges and what it summed, and comes back once quiet.
    pub(crate) fn step_out(&self, held: &mut Held, out: &[usize]) {
        for &k in out {
            let state = &mut held.states[k];
            *state = State {
                mode: Mode::Full,
                out: true,
                sides: None,
                measuring: None,
                ..state.clone()
            };
        }
        self.sync(held);
    }

    /// The Edge guard on a restart at `at` that leaves a switch in `mode`, from `state`.
    /// `levels` are its driver's before and after it.
    fn flip(
        &self,
        state: &State,
        mode: Mode,
        levels: Option<[f64; 2]>,
        before: &Reading,
        after: &Reading,
        at: Time,
    ) -> Option<Guard> {
        let [Some(off), Some(on)] = &state.edges else {
            return Some(Guard::Edge);
        };
        let near = |a: [f64; 3], b: [f64; 3], n: usize| self.near(state, a, b, n);
        let last = state.edge(state.mode).map_or(0.0, |edge| edge.seconds);
        let inside = !at_most(LOOKAHEAD * last, seconds(state.since, at));
        if mode == state.mode {
            // A restart inside the last edge, or one that moved the switch, would have met an
            // edge full physics was still running.
            return (inside || !near(before.ends(), after.ends(), 3)).then_some(Guard::Edge);
        }
        // The same edge: the driver stepped between the same levels, from the switch where the
        // measured one started, to where it settled. The drive itself is left out at the end,
        // where the measured edge still held the tail of its gate's or base's charge.
        let edge = state.edge(mode).expect("both edges measured");
        if levels != Some(edge.levels)
            || !near(before.ends(), edge.from, 3)
            || !near(after.ends(), edge.to, 2)
        {
            return Some(Guard::Edge);
        }
        // It and the last take at most their share of the spans around them.
        let span = at.as_ps() - state.since.as_ps();
        let shortest = match state.whole {
            true => state.shortest.min(span),
            false => state.shortest,
        };
        let long = !at_most(edge.seconds, EDGE_SHARE * shortest as f64 / 1e12)
            || (state.whole && !at_most(last, EDGE_SHARE * span as f64 / 1e12));
        if long {
            return Some(Guard::Edge);
        }
        // The areas the edges left out, this one included, within the share of the time since
        // it first entered.
        let entered = state.entered.expect("a switch in the shortcut entered");
        let bound = DRIFT_RATE * seconds(entered, at)
            + DRIFT_GRACE * seconds(entered, self.transient.stop.max(at));
        let drifts = drifted(state, edge).iter().enumerate().any(|(c, &area)| {
            let range = off.ranges[c].max(on.ranges[c]);
            area != 0.0 && !at_most(area.abs(), bound * range)
        });
        drifts.then_some(Guard::Edge)
    }

    /// At a restart that stands, each switch on full physics takes it: an edge being measured
    /// ends unmeasured, since something else landed inside it or the driver stepped again, and a
    /// driver that stepped from a switch clearly on or off and settled starts measuring one.
    /// Every switch takes its driver's level.
    pub(crate) fn restarted(
        &self,
        held: &mut Held,
        circuit: &Circuit,
        ratings: &Ratings,
        restart: &Restart<'_>,
    ) {
        let at = restart.at;
        for (k, switch) in self.list.iter().enumerate() {
            let state = &held.states[k];
            if state.mode == Mode::Locked {
                continue;
            }
            let level = self.level(switch, circuit, at, restart.cores, restart.chips);
            if level != state.level {
                held.states[k].stepped = at;
            }
            let state = &held.states[k];
            if !state.open() {
                held.states[k].level = level;
                continue;
            }
            let stepped = match (state.level, level) {
                (Some(from), Some(to)) if from != to => Some([from, to]),
                _ => None,
            };
            let measuring = match (stepped, &restart.ends[k]) {
                (Some(levels), Some(pre)) => {
                    let before = self.read(switch, circuit, restart.step);
                    match (before.mode(), before.settled) {
                        (Some(mode), true) => {
                            let post = self.sample(
                                k,
                                ratings,
                                at,
                                restart.row,
                                restart.x,
                                restart.cores,
                                restart.chips,
                                None,
                            );
                            // A switch on now turns off.
                            let mut measuring = Measuring::start(
                                mode == Mode::On,
                                at,
                                before.ends(),
                                levels,
                                (pre, restart.step_row),
                                (&post, restart.row),
                                switch.rated.heats.len(),
                            );
                            measuring.peak = self.read(switch, circuit, restart.x).caps;
                            Some(Box::new(measuring))
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            let state = &mut held.states[k];
            state.measuring = measuring;
            state.level = level;
        }
    }

    /// Whether the first `n` of `v`, current and drive differ between `a` and `b` by at most
    /// [`EDGE_MATCH`] of their swing over the edges `state` measured.
    fn near(&self, state: &State, a: [f64; 3], b: [f64; 3], n: usize) -> bool {
        let [Some(off), Some(on)] = &state.edges else {
            return false;
        };
        (0..n).all(|q| {
            let swing = (on.to[q] - on.from[q])
                .abs()
                .max((off.to[q] - off.from[q]).abs());
            at_most((a[q] - b[q]).abs(), EDGE_MATCH * swing)
        })
    }

    /// How far a look ahead from a restart at `at` must see, at the longest measured edge of a
    /// switch in the shortcut: twice its length, and to where it went quiet. `None` with no
    /// switch in the shortcut.
    pub(crate) fn reach(&self, held: &Held, at: Time) -> Option<Time> {
        let longest = held
            .states
            .iter()
            .filter(|state| state.shortcut())
            .flat_map(|state| state.edges.iter().flatten())
            .map(|edge| (LOOKAHEAD * edge.seconds).max(edge.quiet))
            .fold(None, |most: Option<f64>, s| {
                Some(most.map_or(s, |m| m.max(s)))
            })?;
        let ps = (longest * 1e12).ceil();
        Some(Time::from_ps(at.as_ps().saturating_add(ps as u64 + 1)))
    }

    /// The edges the switches `flipped` through at `at` left out, from the step's end `step`
    /// before it and the point `before` that step, in `held` as the restart leaves it.
    pub(crate) fn left_out(
        &self,
        held: &Held,
        (flipped, at): (&[usize], Time),
        step: Iterate,
        before: Option<(Solution, f64)>,
    ) -> LeftOut {
        let mut open = Held {
            states: held.states.clone(),
            ..Held::default()
        };
        for &k in flipped {
            open.states[k].mode = Mode::Full;
        }
        self.sync(&mut open);
        LeftOut {
            at,
            step,
            before,
            dropped: open.dropped,
            skip: open.skip,
        }
    }

    /// Locks each tripped switch, recording each at `at`.
    pub(crate) fn lock(
        &self,
        held: &mut Held,
        trips: &[(usize, Guard)],
        circuit: &Circuit,
        at: Time,
        events: &mut Vec<SwitchEvent>,
    ) {
        for &(k, guard) in trips {
            let state = &mut held.states[k];
            if state.mode == Mode::Locked {
                continue;
            }
            *state = State {
                mode: Mode::Locked,
                since: at,
                ..State::FULL
            };
            events.push(SwitchEvent {
                at,
                part: self.name(&circuit.netlist, k).clone(),
                change: SwitchChange::Locked(guard),
            });
        }
        self.sync(held);
    }

    /// Whether a watch on `nets` would mark any switch otherwise than `held` marks it.
    pub(crate) fn watch_moves(&self, held: &Held, nets: &[NetId]) -> bool {
        self.list.iter().zip(&held.states).any(|(switch, state)| {
            switch.pins.iter().any(|net| nets.contains(net)) != state.watched
        })
    }

    /// Marks each switch with a pin on one of `nets` watched, and every other one not. A switch
    /// the watch takes out of the shortcut runs full physics from here, and one whose watch
    /// ended may enter again, on the edges it measured, at the next accepted point where it
    /// may. Whether the solve changes.
    pub(crate) fn watch(
        &self,
        held: &mut Held,
        circuit: &Circuit,
        nets: &[NetId],
        at: Time,
        events: &mut Vec<SwitchEvent>,
    ) -> bool {
        let dropped = held.dropped.clone();
        for (k, switch) in self.list.iter().enumerate() {
            let watched = switch.pins.iter().any(|net| nets.contains(net));
            let state = &mut held.states[k];
            if watched && (state.shortcut() || state.out) {
                *state = State {
                    mode: Mode::Full,
                    watched: true,
                    out: false,
                    sides: None,
                    measuring: None,
                    ..state.clone()
                };
                events.push(SwitchEvent {
                    at,
                    part: self.name(&circuit.netlist, k).clone(),
                    change: SwitchChange::Watched,
                });
            } else {
                state.watched = watched;
                if watched {
                    state.measuring = None;
                }
            }
        }
        self.sync(held);
        held.dropped != dropped
    }

    /// Every switch still in the shortcut, each with `guard`.
    pub(crate) fn all_in(&self, held: &Held, guard: Guard) -> Vec<(usize, Guard)> {
        (0..self.list.len())
            .filter(|&k| held.states[k].shortcut())
            .map(|k| (k, guard))
            .collect()
    }

    /// Each switch's part, in switch order.
    #[cfg_attr(not(any(test, feature = "switch-shortcut")), allow(dead_code))]
    pub(crate) fn parts(&self) -> impl Iterator<Item = PartId> + '_ {
        self.list.iter().map(|switch| switch.part)
    }

    /// Each switch that touches a column of `columns`, by its part's name, in switch order, as
    /// `Session::shortcut_touching` says.
    pub(crate) fn touching(&self, netlist: &Netlist, columns: &[Ref]) -> Vec<Name> {
        let nets = self.nets_touching(netlist, columns);
        self.list
            .iter()
            .filter(|switch| switch.pins.iter().any(|own| nets.contains(own)))
            .map(|switch| netlist.part(switch.part).name.clone())
            .collect()
    }

    /// The nets through which a switch touches a column of `columns`: the net of a net or pin
    /// column, each pin's net of a part column, a switch's own pins for its own column. Ground
    /// and every net an ideal source holds over it are left out, since every part that draws
    /// touches them.
    pub(crate) fn nets_touching(&self, netlist: &Netlist, columns: &[Ref]) -> Vec<NetId> {
        let ties = Ties::new(netlist);
        let ground = ties.root(NetId::GROUND);
        let net_named = |name: &Name| netlist.nets().find(|(_, n)| *n == name).map(|(id, _)| id);
        let pin_net = |part: &Name, pin: &Name| {
            let model = &netlist.part(netlist.part_id(part)?).model;
            let k = model.pin_names().iter().position(|p| *p == pin.as_str())?;
            model.pins().get(k).copied()
        };
        let mut nets = Vec::new();
        for column in columns {
            match column {
                Ref::Net(name) => nets.extend(net_named(name)),
                Ref::Part(part) | Ref::Quantity(part, _) => nets.extend(
                    netlist
                        .part_id(part)
                        .into_iter()
                        .flat_map(|part| netlist.part(part).model.pins().iter().copied()),
                ),
                Ref::Pin(part, pin) | Ref::Logic(part, pin) => nets.extend(pin_net(part, pin)),
                Ref::World(_) => {}
            }
        }
        nets.retain(|&net| ties.root(net) != ground);
        nets.sort_unstable();
        nets.dedup();
        nets
    }
}

/// The areas the edges `state` flipped through left out, by column, with `edge`'s added.
fn drifted(state: &State, edge: &Edge) -> Vec<f64> {
    match &state.drift {
        None => edge.areas.clone(),
        Some(sum) => sum.iter().zip(&edge.areas).map(|(a, b)| a + b).collect(),
    }
}

impl Measuring {
    /// An edge to off, or to on, from the driver's step at `at` between `levels`, with the
    /// switch at `from`, its readings at `pre` and the row at `row`, all at the step's end
    /// before it, and its readings at `post` and the row at `restart` in the restart solve
    /// there. `heats` are the sustained ratings on its circuit.
    #[allow(clippy::too_many_arguments)]
    fn start(
        off: bool,
        at: Time,
        from: [f64; 3],
        levels: [f64; 2],
        (pre, row): (&[f64], &[Finite]),
        (post, restart): (&[f64], &[Finite]),
        heats: usize,
    ) -> Measuring {
        let row: Vec<f64> = row.iter().map(|v| v.get()).collect();
        let mut measuring = Measuring {
            on: !off,
            start: at,
            settled: None,
            peak: 0.0,
            from,
            levels,
            pre: pre.to_vec(),
            lo: pre.to_vec(),
            hi: pre.to_vec(),
            after_lo: post.to_vec(),
            after_hi: post.to_vec(),
            heat: vec![0.0; heats],
            heat_last: None,
            integral: vec![0.0; row.len()],
            base: row.clone(),
            low: row.clone(),
            high: row.clone(),
            last: row,
            last_at: at,
        };
        // The restart solve lasts no time, so it puts no heat in a sustained rating.
        measuring.take(at, restart, post, None);
        measuring
    }

    /// Takes the readings `sample` and the row `row` at `at`, the trapezoid from the row before.
    /// A step's end, which the ratings sample, comes with the sustained ratings `heats`.
    fn take(&mut self, at: Time, row: &[Finite], sample: &[f64], heats: Option<&[Sustained]>) {
        for (k, &v) in sample.iter().enumerate() {
            self.lo[k] = self.lo[k].min(v);
            self.hi[k] = self.hi[k].max(v);
            self.after_lo[k] = self.after_lo[k].min(v);
            self.after_hi[k] = self.after_hi[k].max(v);
        }
        let dt = seconds(self.last_at, at);
        if let Some(heats) = heats {
            // Each sample holds until the next, but the first after the restart holds back to
            // it, as `Ratings::sample_restart` has it.
            let now: Vec<f64> = heats.iter().map(|h| h.stored(sample[h.reading])).collect();
            let held = self.heat_last.as_ref().unwrap_or(&now);
            for (sum, &x) in self.heat.iter_mut().zip(held) {
                *sum += x * dt;
            }
            self.heat_last = Some(now);
        }
        for (c, v) in row.iter().enumerate() {
            let v = v.get();
            let base = self.base[c];
            self.integral[c] += dt * ((self.last[c] - base) + (v - base)) / 2.0;
            self.low[c] = self.low[c].min(v);
            self.high[c] = self.high[c].max(v);
            self.last[c] = v;
        }
        self.last_at = at;
    }

    /// The edge, quiet at `at` with the switch at `to`, its readings at `post` and the row at
    /// `row`, which it has taken. It has settled.
    fn end(
        self,
        at: Time,
        to: [f64; 3],
        post: &[f64],
        row: &[Finite],
        heats: &[Sustained],
    ) -> Edge {
        let length = seconds(self.start, at);
        // Left out, the edge holds its quiet value from the driver's step on.
        let heat = heats
            .iter()
            .zip(&self.heat)
            .map(|(h, sum)| sum - h.stored(post[h.reading]) * length)
            .collect();
        Edge {
            on: self.on,
            start: self.start,
            seconds: self.settled.expect("an edge settles before it is quiet"),
            quiet: length,
            peak: self.peak,
            from: self.from,
            to,
            levels: self.levels,
            pre: self.pre,
            post: post.to_vec(),
            lo: self.lo,
            hi: self.hi,
            after_lo: self.after_lo,
            after_hi: self.after_hi,
            heat,
            areas: self
                .integral
                .iter()
                .zip(row.iter().zip(&self.base))
                .map(|(integral, (v, base))| integral - (v.get() - base) * length)
                .collect(),
            // A range under 1e-9 of the column's size is rounding.
            ranges: self
                .high
                .iter()
                .zip(&self.low)
                .map(|(high, low)| (high - low).max(1e-9 * high.abs().max(low.abs())))
                .collect(),
        }
    }
}

fn read_mos(mosfet: &Mosfet, s: f64, [d, g, e]: [f64; 3], probe: &Probe<'_>) -> Reading {
    let vto = mosfet.threshold_voltage.si.get();
    let vgs = s * (g - e);
    let vds = s * (d - e);
    let id = transistor::channel_current(mosfet, vgs, vds);
    let vov = vgs - vto;
    let caps = [probe.branch(0), probe.branch(1), probe.branch(2)]
        .iter()
        .fold(0.0, |most: f64, i| most.max(i.abs()));
    let settled = at_most(caps, SETTLED_AMPS + SETTLED_SHARE * id.abs());
    let body = mosfet
        .body_diode_forward_voltage
        .as_ref()
        .map_or(BODY_DROP, |v| v.si.get());
    Reading {
        on: vgs >= vto + ON_OVERDRIVE && vds.abs() <= ON_VDS_SHARE * vov,
        off: vgs <= vto - OFF_MARGIN,
        v: vds,
        current: id,
        control: vgs,
        back: vds < -body,
        settled,
        caps,
    }
}

/// A BJT is on only in saturation: its base conducts and its internal base-collector junction,
/// past the drops on `RB` and `RC`, is forward biased by [`BJT_SAT_VBC`].
fn read_bjt(bjt: &Bjt, s: f64, [c, b, e]: [f64; 3], probe: &Probe<'_>) -> Reading {
    let [ib, ic, _] = transistor::observe(bjt, probe);
    let (ib, ic) = (s * ib, s * ic);
    let vbe = s * (b - e);
    let vce = s * (c - e);
    let rb = bjt.base_resistance.si.get();
    let rc = bjt.collector_resistance.si.get();
    let vbc = s * (b - c) - ib * rb + ic * rc;
    let caps = [probe.branch(0), probe.branch(1)]
        .iter()
        .fold(0.0, |most: f64, i| most.max(i.abs()));
    let scale = ib.abs().min(ic.abs());
    let settled = at_most(caps, SETTLED_AMPS + SETTLED_SHARE * scale);
    Reading {
        on: vbe >= BJT_ON_VBE && ib > 0.0 && ic >= 0.0 && vbc >= BJT_SAT_VBC,
        off: vbe <= BJT_OFF_VBE,
        v: vce,
        current: ic,
        control: vbe,
        back: ic < -BACK_AMPS,
        settled,
        caps,
    }
}

/// The nets an ideal voltage source ties: each net's class, whose root is the same for every
/// net a chain of ideal sources joins.
struct Ties {
    class: Vec<usize>,
}

impl Ties {
    fn new(netlist: &Netlist) -> Ties {
        let mut ties = Ties {
            class: (0..netlist.nets().len()).collect(),
        };
        for (_, part) in netlist.parts() {
            if let Model::VoltageSource(source) = &part.model
                && source.series_resistance.is_none()
            {
                let (a, b) = (ties.root(source.pins[0]), ties.root(source.pins[1]));
                ties.class[a] = b;
            }
        }
        ties
    }

    fn root(&self, net: NetId) -> usize {
        let mut k = net.index();
        while self.class[k] != k {
            k = self.class[k];
        }
        k
    }
}

/// A transistor's circuit, as the module says: its nets short of ground, and the parts with a
/// pin on one, itself included.
struct OnCircuit {
    nets: Vec<NetId>,
    parts: Vec<PartId>,
}

/// The circuit of transistor `id` on `pins`, or `None` when another transistor, an inductor or
/// a relay coil is on it.
fn circuit_of(netlist: &Netlist, ties: &Ties, id: PartId, pins: [NetId; 3]) -> Option<OnCircuit> {
    let on = reach(netlist, ties, id, pins);
    let reached = |nets: &[NetId]| nets.iter().any(|net| on.nets.contains(net));
    let kept_out = on.parts.iter().any(|&other| {
        let model = &netlist.part(other).model;
        match model {
            _ if other == id => false,
            Model::Npn(_) | Model::Pnp(_) | Model::Nmos(_) | Model::Pmos(_) => true,
            Model::Relay(_) => reached(&model.pins()[..2]),
            model => !model.inductors().is_empty(),
        }
    });
    (!kept_out).then_some(on)
}

/// Every net transistor `id` on `pins` reaches through parts other than itself, short of
/// ground, and the parts with a pin on one, itself included. A part joins all of its pins, a
/// relay its coil and its contacts apart.
fn reach(netlist: &Netlist, ties: &Ties, id: PartId, pins: [NetId; 3]) -> OnCircuit {
    let ground = ties.root(NetId::GROUND);
    let mut reached = vec![false; netlist.nets().len()];
    for net in pins {
        let class = ties.root(net);
        reached[class] = class != ground;
    }
    let mut parts = vec![id];
    loop {
        let mut grew = false;
        for (other, part) in netlist.parts() {
            let all = part.model.pins();
            let on =
                |reached: &[bool], nets: &[NetId]| nets.iter().any(|&net| reached[ties.root(net)]);
            // The pins the part joins, in groups that conduct between them.
            let groups: Vec<&[NetId]> = match &part.model {
                Model::Relay(_) => {
                    let (coil, contacts) = all.split_at(2);
                    vec![coil, contacts]
                }
                _ => vec![all],
            };
            for group in groups {
                if !on(&reached, group) {
                    continue;
                }
                if !parts.contains(&other) {
                    parts.push(other);
                    grew = true;
                }
                for &net in group {
                    let class = ties.root(net);
                    if class != ground && !reached[class] {
                        reached[class] = true;
                        grew = true;
                    }
                }
            }
        }
        if !grew {
            break;
        }
    }
    parts.sort_unstable();
    let nets = netlist
        .nets()
        .map(|(net, _)| net)
        .filter(|&net| reached[ties.root(net)])
        .collect();
    OnCircuit { nets, parts }
}

/// The ideal voltage sources that carry the current of circuit `on`: each with a pin on a net,
/// short of ground, a part of it touches, and each beyond those on the same chain.
fn feeding(netlist: &Netlist, on: &OnCircuit) -> Vec<PartId> {
    let mut touched = vec![false; netlist.nets().len()];
    let touch = |touched: &mut [bool], nets: &[NetId]| {
        for &net in nets {
            touched[net.index()] |= net != NetId::GROUND;
        }
    };
    for &part in &on.parts {
        touch(&mut touched, netlist.part(part).model.pins());
    }
    let mut sources = Vec::new();
    loop {
        let mut grew = false;
        for (id, part) in netlist.parts() {
            let Model::VoltageSource(source) = &part.model else {
                continue;
            };
            let feeds = source.series_resistance.is_none()
                && !sources.contains(&id)
                && !on.parts.contains(&id)
                && source.pins.iter().any(|net| touched[net.index()]);
            if feeds {
                sources.push(id);
                touch(&mut touched, &source.pins);
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    sources
}

/// By net, whether it is a fixed rail: ground, or a net an ideal constant voltage source holds
/// over a fixed rail.
fn fixed_rails(netlist: &Netlist) -> Vec<bool> {
    let mut rails = vec![false; netlist.nets().len()];
    rails[NetId::GROUND.index()] = true;
    loop {
        let mut grew = false;
        for (_, part) in netlist.parts() {
            let Model::VoltageSource(source) = &part.model else {
                continue;
            };
            if source.series_resistance.is_some()
                || source.voltage.next_change_after(Time::ZERO).is_some()
            {
                continue;
            }
            let [p, n] = source.pins;
            for (a, b) in [(p, n), (n, p)] {
                if rails[a.index()] && !rails[b.index()] {
                    rails[b.index()] = true;
                    grew = true;
                }
            }
        }
        if !grew {
            return rails;
        }
    }
}

/// By net, whether a chip reads it as an analog input. A sample on one of the chip's own
/// supply or ground nets is its reference, not an input.
fn sampled_nets(circuit: &Circuit) -> Vec<bool> {
    let nets: Vec<NetId> = circuit.netlist.nets().map(|(id, _)| id).collect();
    let mut sampled = vec![false; nets.len()];
    for chip in &circuit.actives {
        let own: Vec<NetId> = chip
            .outputs
            .iter()
            .flat_map(|output| [output.vcc, output.gnd])
            .collect();
        for signal in &chip.samples {
            for &(node, _) in &signal.terms {
                let Some(&net) = nets.iter().find(|&&net| Node::from(net) == node) else {
                    continue;
                };
                if !own.contains(&net) {
                    sampled[net.index()] = true;
                }
            }
        }
    }
    sampled
}

/// Every net `from` reaches through fixed resistors alone, `from` included, stopping at fixed
/// rails.
fn through_resistors(netlist: &Netlist, rails: &[bool], from: NetId) -> Vec<NetId> {
    let mut seen = vec![from];
    let mut next = 0;
    while next < seen.len() {
        let net = seen[next];
        next += 1;
        if rails[net.index()] {
            continue;
        }
        for (_, part) in netlist.parts() {
            let Model::Resistor(resistor) = &part.model else {
                continue;
            };
            let [a, b] = resistor.pins;
            let other = match (a == net, b == net) {
                (true, _) => b,
                (_, true) => a,
                _ => continue,
            };
            if !seen.contains(&other) {
                seen.push(other);
            }
        }
    }
    seen
}

/// The net a switch's driver holds: its chip's output pin, or its source's net.
fn driver_net(circuit: &Circuit, driver: Driver) -> NetId {
    match driver {
        Driver::Output { chip, output } => circuit.actives[chip].outputs[output].pin,
        Driver::Source { net, .. } => net,
    }
}

/// The driver of the transistor `id` on `pins`: the nets its gate or base reaches through
/// fixed resistors must hold exactly one, a chip's output or a voltage source to a fixed rail,
/// and nothing else but those resistors and pulls to fixed rails.
fn trace_drive(circuit: &Circuit, rails: &[bool], id: PartId, pins: [NetId; 3]) -> Option<Driver> {
    let netlist = &circuit.netlist;
    let mut nets = vec![pins[1]];
    let mut driver = None;
    let mut next = 0;
    while next < nets.len() {
        let net = nets[next];
        next += 1;
        if rails[net.index()] {
            return None;
        }
        for (other, part) in netlist.parts() {
            let on: Vec<usize> = part
                .model
                .pins()
                .iter()
                .enumerate()
                .filter(|&(_, &n)| n == net)
                .map(|(k, _)| k)
                .collect();
            if on.is_empty() {
                continue;
            }
            match &part.model {
                _ if other == id => {
                    if on != [1] {
                        return None;
                    }
                }
                Model::Resistor(resistor) => {
                    let Param::Fixed(_) = &resistor.resistance else {
                        return None;
                    };
                    let [a, b] = resistor.pins;
                    let far = if a == net { b } else { a };
                    if !rails[far.index()] && !nets.contains(&far) {
                        nets.push(far);
                    }
                }
                Model::VoltageSource(source) => {
                    let [p, n] = source.pins;
                    let far = if p == net { n } else { p };
                    if !rails[far.index()] || driver.is_some() {
                        return None;
                    }
                    driver = Some(Driver::Source { part: other, net });
                }
                Model::Chip(_) => {
                    let (chip, output) = circuit
                        .actives
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| c.part == Some(other))
                        .find_map(|(k, c)| {
                            let o = c.outputs.iter().position(|o| o.pin == net)?;
                            Some((k, o))
                        })?;
                    if on.len() != 1 || driver.is_some() {
                        return None;
                    }
                    driver = Some(Driver::Output { chip, output });
                }
                _ => return None,
            }
        }
    }
    driver
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Netlist {
        let path = format!(
            "{}/tests/circuit/shortcut/{name}/netlist.json",
            env!("CARGO_MANIFEST_DIR")
        );
        crate::netlist::parse(&std::fs::read(path).unwrap()).unwrap()
    }

    /// `name` run with the shortcut and `budget`, to its end, and its diagnostics.
    fn run_with(
        name: &str,
        budget: crate::session::Budget,
    ) -> (
        crate::session::Status,
        Vec<SwitchEvent>,
        Vec<crate::diagnostic::Diagnostic>,
    ) {
        use crate::session::Session;
        let mut session = Session::open_with(fixture(name), budget).unwrap();
        let status = session.advance_to(Time::from_ps(u64::MAX));
        (status, session.switch_log().to_vec(), session.diagnostics())
    }

    /// Guard 6: a restart with capacitances open that does not converge locks every switch in
    /// the shortcut, and is solved again on full physics, where it converges, so the run ends
    /// where full physics' does and warns as it does. A test budget of one Newton iteration
    /// for each rung of a restart with capacitances open makes the first flip in the shortcut
    /// fail: the turn-on 3 ms in, after the turn-on at 1 ms and the turn-off at 2 ms ran on
    /// full physics.
    #[test]
    fn a_restart_that_fails_with_capacitances_open_falls_back() {
        use crate::session::{BUDGET, Budget, Status};
        let full = run_with("bjt-buzzer", BUDGET);
        assert_eq!(full.0, Status::Stopped);
        let budget = Budget {
            shortcut: true,
            open_restart: Some(1),
            ..BUDGET
        };
        let (status, log, found) = run_with("bjt-buzzer", budget);
        assert_eq!(status, Status::Stopped);
        let changes: Vec<SwitchChange> = log.iter().map(|event| event.change).collect();
        assert_eq!(
            changes,
            [
                SwitchChange::Entered(Mode::Off),
                SwitchChange::Locked(Guard::Solve)
            ]
        );
        // It enters after its second edge, at 2.136 ms, and locks at the first edge after,
        // one 2.27 ms period after the first.
        assert!(log[0].at > Time::from_ps(2_136_363_636), "{log:?}");
        assert_eq!(log[1].at, Time::from_ps(3_272_727_273), "{log:?}");
        assert_eq!(found, full.2);
    }

    /// A probe inside the edges of a held restart solves them on full physics. On
    /// `rheostat-load` the gate falls at 3161224491 ps, and 2 us later the session still holds
    /// the restart there. With one Newton iteration for the restart solve at the edge, or for
    /// each step after it, that solve fails, and `probe` returns its fault, not the row the step
    /// after the edges lands on. The session runs on, and with the budget back the probe reads
    /// what it read before.
    #[test]
    fn a_probe_whose_edge_solve_fails_returns_the_fault() {
        use crate::diagnostic::{Diagnostic, Solve};
        use crate::session::{Budget, Session, Status};
        let mut session = Session::open(fixture("rheostat-load")).unwrap();
        let inside = Time::from_ps(3_161_224_491 + 2_000_000);
        assert_eq!(session.advance_to(inside), Status::Running);
        let probe = session.probe().unwrap();
        assert!(!probe.interpolated());
        let solved = probe.values().to_vec();
        let budget = session.budget;
        session.budget = Budget {
            restart: 1,
            ..budget
        };
        let fault = session.probe().unwrap_err();
        assert!(
            matches!(
                fault,
                Diagnostic::SolverConvergence {
                    solve: Solve::Ladder,
                    ..
                }
            ),
            "{fault:?}"
        );
        session.budget = Budget { step: 1, ..budget };
        let fault = session.probe().unwrap_err();
        assert!(
            matches!(
                fault,
                Diagnostic::SolverConvergence {
                    solve: Solve::Step { .. },
                    ..
                }
            ),
            "{fault:?}"
        );
        assert_eq!(session.status(), Status::Running);
        assert_eq!(session.now(), inside);
        session.budget = budget;
        assert_eq!(session.probe().unwrap().values(), solved);
    }
}
