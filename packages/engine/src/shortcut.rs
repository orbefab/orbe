//! The guarded ideal switch.
//!
//! A transistor driven hard from a pin is fully on or fully off for almost all of a run. In
//! either state its capacitances carry no current once its edge has settled, so its exact static
//! law alone gives every steady reading. A switch in [`Mode::On`] or [`Mode::Off`] keeps that
//! law, the Level-1 channel or the Ebers-Moll junctions, and stamps its own capacitances open.
//! An edge is then one restart solve, not the gate's charge and the drain's ringing. The edge's
//! shape and the heat inside it are what the switch leaves out, and the guards bound both.
//!
//! Which transistors may switch is fixed when the circuit is built, by [`Switches::new`]. Each
//! one's state is part of the accepted state, a [`Held`], so a rejected step, a probe locating a
//! chip event or a rewind never changes it, and one call, chunked calls and rewinds write the
//! same run. The operating point always runs full physics.
//!
//! A switch enters the shortcut at an accepted point where its driver is a powered push-pull
//! stage or a source, its drive is clearly on or off, and its own capacitances have settled.
//! Each guard that trips locks it, with the switches that share its drain or its gate, on full
//! physics for the rest of the run:
//!
//! 1. Drive. Off needs `vgs` at least 0.5 V under the threshold, or `vbe` at most 0.3 V. On
//!    needs `vgs` at least 3 V over it with `|vds|` at most 0.15 of the overdrive, or a BJT whose
//!    base-collector junction is forward biased by 0.4 V, which is saturation. A driver that
//!    leaves its rail level, a pin turned to an input or a chip whose supply gate releases,
//!    trips it, and so does a supply that sags the drive.
//! 2. Edge. Each flip, the first included, estimates how long the real edge takes from the
//!    gate charge: the delay to the Miller plateau, the Miller charge and the output charge the
//!    load current moves. It trips when an edge passes 1% of the span after it or of the
//!    shortest on or off span seen, or when the edges' delays move the switch's on-time by more
//!    than 0.1% of the run. In a bridge, three times the longer of the turning-on switch's edge
//!    and its partner's last turn-off edge must fit in the dead time between them, as this
//!    restart's flips have it.
//! 3. Heat and current. The current at 80% of its rating trips it. The power rating's filter
//!    takes only the heat the switch's static law carries, never an estimate of an edge's, so
//!    the shortcut cannot warn where full physics does not. The switch trips when the filter,
//!    with the most its edges' heat may be, reaches 80% of the rating, or an edge's peak power
//!    reaches 80% of an instant limit.
//! 4. Faults. Two switches on one drain both on, current back through an on switch past its
//!    body diode's drop, or a transistor that conducts backwards.
//! 5. Watching. A switch on a net a caller watches runs full physics while the watch lasts.
//! 6. ADC. A switch whose pins reach a chip's analog input through resistors alone never
//!    enters.
//! 7. Solve. A solve with capacitances open that does not converge locks every switch still in
//!    the shortcut, and the solve runs again on full physics.
//!
//! A switch's drain or collector must be held by resistors while every transistor on it is off,
//! or only the capacitances it drops would hold that net. So a switch never enters when that
//! net has no resistive path to a rail, counting each switch or relay contact at its open
//! resistance and each inductor as open, since an inductor holds its current through an edge,
//! or when an inductor there would ring against the dropped capacitance. The time the net
//! takes to settle through that path counts in each of its edges. Nor does a switch enter whose
//! drain or collector another transistor shares that is not a switch, since no guard sees that
//! one's edges.
//!
//! Unwired: only a test, or `orbe-run --shortcut` in a build with the `switch-shortcut`
//! feature, builds [`Switches`].

use orbe_model::{Drive, Time};

use crate::chip;
use crate::lte::Stores;
use crate::mna::{Node, Probe, Solution};
use crate::name::{Name, Quantity, Ref};
use crate::netlist::{Average, Basis, Model, NetId, Netlist, PartId, Rating};
use crate::newton::Circuit;
use crate::ratings::Ratings;
use crate::semiconductor::transistor::{self, Bjt, Mosfet};
use crate::world::Param;

use crate::active;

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
/// The edges' delays may move a switch's on-time by at most this share of the time it has run
/// the shortcut, plus [`DRIFT_GRACE`] of the time from its entry to the run's stop. The two make
/// the 0.1% of the run a mean may move.
const DRIFT_RATE: f64 = 5e-4;
const DRIFT_GRACE: f64 = 5e-4;
/// This many edges fit in a bridge's dead time.
const DEAD_EDGES: f64 = 3.0;
/// The share of a current or power rating at which a switch goes back to full physics.
const RATING_SHARE: f64 = 0.8;
/// A switch enters when each of its capacitances carries at most this, in ampere, plus
/// [`SETTLED_SHARE`] of its channel current, so dropping them moves nothing a reading shows.
const SETTLED_AMPS: f64 = 1e-6;
const SETTLED_SHARE: f64 = 1e-3;
/// A body diode's drop for a MOSFET whose part names none, in volt.
const BODY_DROP: f64 = 0.6;
/// The `vbe` a BJT's base sits at while on, in volt, for the current that pulls it off.
const BJT_ON_DROP: f64 = 0.7;

/// A restart that has locked switches this many times locks every switch still in the
/// shortcut.
pub(crate) const CHATTER_ROUNDS: u32 = 4;

/// Whether `x` is at most `limit`. NaN is not, so a guard written `!at_most(..)` trips on it.
fn at_most(x: f64, limit: f64) -> bool {
    x <= limit
}

/// Whether `x` is under `limit`. NaN is not.
fn under(x: f64, limit: f64) -> bool {
    x < limit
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

/// Why a switch went back to full physics for the rest of the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guard {
    /// Its driver left its rail level, or its drive left clearly on or off.
    Drive,
    /// An edge would take more than 1% of the span after it or of its shortest span, or the
    /// edges would move its on-time by more than 0.1% of the run.
    Edge,
    /// Its edge or its partner's last turn-off would not fit three times in a bridge's dead
    /// time.
    DeadTime,
    /// The power rating's filter, with the edges' heat at its most, at 80% of the rating.
    Heat,
    /// Its current at 80% of its current rating.
    Current,
    /// It and a switch on the same drain or collector both on.
    ShootThrough,
    /// Current back through it while on.
    BackFeed,
    /// A switch on its drain or its gate locked.
    Partner,
    /// A restart that kept locking switches.
    Chatter,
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
    #[cfg_attr(not(any(test, feature = "switch-shortcut")), allow(dead_code))]
    Watched,
    /// A guard took it back to full physics for the rest of the run.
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
    /// A voltage source, which is always a stiff rail.
    Source,
}

/// A switch's power rating, as its warnings read it.
#[derive(Clone, Debug)]
struct Heat {
    /// The sustained or peak limit, in watt.
    max: f64,
    /// The thermal filter's time constant, in seconds, when the limit is a mean through one.
    tau: Option<f64>,
    /// The most any one sample may take, in watt: the limit itself on a peak basis, or a
    /// peak beside a sustained one.
    instant: Option<f64>,
    /// Its watch in [`Ratings`], whose filter level the guard reads.
    filter: Option<usize>,
}

/// A transistor that may run as a switch, as the circuit was built.
#[derive(Clone, Debug)]
struct Switch {
    part: PartId,
    kind: Kind,
    /// Drain or collector, gate or base, source or emitter.
    pins: [NetId; 3],
    driver: Driver,
    /// Ohm from the gate or base back into its drive: with the driver high, then low.
    r_g: [f64; 2],
    /// The capacitance its gate charges through `r_g`, its own and that of every gate sharing
    /// its drive, in farad: `CGS + CGD` summed. 0 for a BJT, which uses its own.
    c_iss: f64,
    /// The capacitance on its drain or collector that the load current charges as it turns
    /// off, in farad: its own `CDS + CGD` or `CJC` and that of each switch on the same net.
    c_out: f64,
    /// The time its drain or collector takes to settle through the resistors that hold it,
    /// in seconds: their resistance times the capacitance the shortcut drops there.
    settle: f64,
    /// Each of its capacitances, by index in `Stores`.
    stores: Vec<usize>,
    /// The switches on its drain or collector, which enter and watch with it.
    bridge: Vec<usize>,
    /// The switches it locks with: those on its drain or collector, and those sharing its gate.
    partners: Vec<usize>,
    max_current: Option<f64>,
    heat: Option<Heat>,
}

/// Every transistor of a circuit that may run as a switch, found once when it is built.
pub(crate) struct Switches {
    list: Vec<Switch>,
    stores: usize,
    /// The run's stop.
    stop: Time,
}

/// One edge the shortcut leaves out, as [`Switches::edge`] estimates it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Edge {
    /// From the driver's step to the end of the drain's or collector's swing, and on through
    /// its settling on the resistors that hold it, in seconds. It is also how far the edge may
    /// move the switch's output from the driver's step, which the shortcut puts at the step.
    seconds: f64,
    /// The most its heat may be, in joule: `V * I` over the whole edge.
    bound: f64,
    /// The most its power may be, in watt.
    peak: f64,
}

/// One switch's state in an accepted point.
#[derive(Clone, Copy, Debug, PartialEq)]
struct State {
    mode: Mode,
    /// A caller watches one of its nets, so it runs full physics.
    watched: bool,
    /// When it entered the shortcut.
    entered: Time,
    /// When its mode last changed.
    since: Time,
    /// `since` was a flip, so the span from it is a whole on or off span.
    whole: bool,
    /// The shortest whole on or off span seen, in ps. `u64::MAX` before one.
    shortest: u64,
    /// Its last flip's edge.
    last: Option<Edge>,
    /// How far the edges left out may have moved its on-time, in seconds: each turn-off's
    /// length less each turn-on's.
    drift: f64,
    /// Its last turn-off in the shortcut, and how long that edge took, in seconds.
    off_at: Option<Time>,
    off_edge: f64,
    /// The most heat the edges it left out may have put in the power rating's filter, in
    /// watt, at `heat_at`. The filter holds none of it.
    heat_most: f64,
    heat_at: Time,
}

impl State {
    const FULL: State = State {
        mode: Mode::Full,
        watched: false,
        entered: Time::ZERO,
        since: Time::ZERO,
        whole: false,
        shortest: u64::MAX,
        last: None,
        drift: 0.0,
        off_at: None,
        off_edge: 0.0,
        heat_most: 0.0,
        heat_at: Time::ZERO,
    };

    fn shortcut(&self) -> bool {
        matches!(self.mode, Mode::On | Mode::Off) && !self.watched
    }

    /// The most heat the edges may have put in the filter, which it does not hold, in watt, at
    /// `at`.
    fn heat_margin(&self, tau: f64, at: Time) -> f64 {
        let seconds = (at.as_ps() - self.heat_at.as_ps()) as f64 / 1e12;
        self.heat_most * libm::exp(-seconds / tau)
    }
}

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
    /// The base current, 0 on a MOSFET.
    ib: f64,
    /// Current back through it.
    back: bool,
    /// Its own capacitances carry next to nothing.
    settled: bool,
}

/// What [`Switches::flips`] made of a restart.
pub(crate) struct Flipped {
    pub(crate) held: Held,
    /// Each switch a guard tripped on, with the guard.
    pub(crate) trips: Vec<(usize, Guard)>,
}

impl Switches {
    /// The transistors of `circuit` that may run as a switch, in a run that stops at `stop`.
    ///
    /// An `nmos` or `pmos` whose source, or an `npn` or `pnp` whose emitter, sits on a fixed rail,
    /// and whose gate or base reaches through resistors alone exactly one driver: an active
    /// chip's output, or a voltage source to a fixed rail. A fixed rail is ground, or a net an
    /// ideal constant source holds over one. Pull resistors to fixed rails are allowed, and so
    /// are other MOSFET gates on an `nmos` or `pmos` gate's drive. Anything else there, a
    /// capacitor, a diode, an op-amp, a regulator, a potentiometer or a resistor a world quantity
    /// drives, keeps it out. So does an analog input of a chip that its pins reach through
    /// resistors alone, a drain or collector that resistors do not hold while every transistor
    /// on it is off, as [`stiffness`] finds, and one another transistor shares that is not a
    /// switch.
    pub(crate) fn new(
        circuit: &Circuit,
        stores: &Stores,
        ratings: &Ratings,
        stop: Time,
    ) -> Switches {
        let netlist = &circuit.netlist;
        let rails = fixed_rails(netlist);
        let sampled = sampled_nets(circuit);
        let mut list = Vec::new();
        let mut gates_of: Vec<Vec<PartId>> = Vec::new();
        for (id, part) in netlist.parts() {
            let kind = match part.model {
                Model::Nmos(_) => Kind::Nmos,
                Model::Pmos(_) => Kind::Pmos,
                Model::Npn(_) => Kind::Npn,
                Model::Pnp(_) => Kind::Pnp,
                _ => continue,
            };
            let pins: [NetId; 3] = part
                .model
                .pins()
                .try_into()
                .expect("a transistor has three pins");
            if !rails[pins[2].index()] || pins[0] == pins[1] || pins[1] == pins[2] {
                continue;
            }
            let Some(drive) = trace_drive(circuit, &rails, id, kind, pins) else {
                continue;
            };
            let reached = pins
                .iter()
                .flat_map(|&net| through_resistors(netlist, &rails, net))
                .any(|net| sampled[net.index()]);
            if reached {
                continue;
            }
            let (max_current, max_power) = match &part.model {
                Model::Nmos(m) => (&m.0.max_current, &m.0.max_power),
                Model::Pmos(m) => (&m.0.max_current, &m.0.max_power),
                Model::Npn(b) => (&b.0.max_current, &b.0.max_power),
                Model::Pnp(b) => (&b.0.max_current, &b.0.max_power),
                _ => unreachable!("a switch is a transistor"),
            };
            let power = Ref::Quantity(part.name.clone(), Quantity::P);
            list.push(Switch {
                part: id,
                kind,
                pins,
                driver: drive.driver,
                r_g: drive.r_g,
                c_iss: drive.c_iss,
                c_out: 0.0,
                settle: 0.0,
                stores: (0..stores.len())
                    .filter(|&k| stores.part(k) == id.index())
                    .collect(),
                bridge: Vec::new(),
                partners: Vec::new(),
                max_current: max_current.as_ref().map(|r| r.si.get()),
                heat: max_power
                    .as_ref()
                    .map(|rating| heat(rating, ratings.heat_watch(&power))),
            });
            gates_of.push(drive.gates);
        }
        // Keep the switches whose drain or collector resistors hold, as their shortcut drops
        // the capacitances of every switch there, and no other transistor shares.
        let mut keep = vec![true; list.len()];
        loop {
            let parts: Vec<PartId> = (0..list.len())
                .filter(|&k| keep[k])
                .map(|k| list[k].part)
                .collect();
            let mut changed = false;
            for k in 0..list.len() {
                if !keep[k] {
                    continue;
                }
                let drain = list[k].pins[0];
                let shared = netlist.parts().any(|(other, part)| {
                    other != list[k].part
                        && channel(&part.model).is_some_and(|ends| ends.contains(&drain))
                        && !parts.contains(&other)
                });
                let held = !shared && {
                    let found = stiffness(netlist, drain);
                    let dropped: f64 = (0..list.len())
                        .filter(|&j| keep[j] && found.nets.contains(&list[j].pins[0]))
                        .map(|j| output_charge(&netlist.part(list[j].part).model))
                        .sum();
                    list[k].settle = found.ohms * dropped;
                    // A parallel RLC rings unless R < sqrt(L / C) / 2.
                    found.ohms.is_finite()
                        && found
                            .inductors
                            .iter()
                            .all(|&henry| under(2.0 * found.ohms, (henry / dropped).sqrt()))
                };
                if !held {
                    keep[k] = false;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let mut kept = keep.iter();
        list.retain(|_| *kept.next().expect("one flag a switch"));
        let mut kept = keep.iter();
        gates_of.retain(|_| *kept.next().expect("one flag a switch"));
        // The gates found on a drive are parts. Keep those that are switches, by index.
        let gates: Vec<Vec<usize>> = gates_of
            .iter()
            .map(|parts| {
                parts
                    .iter()
                    .filter_map(|&part| list.iter().position(|s| s.part == part))
                    .collect()
            })
            .collect();
        for (k, gates) in gates.into_iter().enumerate() {
            let bridge: Vec<usize> = (0..list.len())
                .filter(|&j| j != k && list[j].pins[0] == list[k].pins[0])
                .collect();
            let mut partners = bridge.clone();
            for g in gates {
                if !partners.contains(&g) {
                    partners.push(g);
                }
            }
            partners.sort_unstable();
            list[k].c_out = std::iter::once(k)
                .chain(bridge.iter().copied())
                .map(|j| output_charge(&netlist.part(list[j].part).model))
                .sum();
            list[k].bridge = bridge;
            list[k].partners = partners;
        }
        Switches {
            list,
            stores: stores.len(),
            stop,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Every switch on its full model, as at t = 0.
    pub(crate) fn start(&self) -> Held {
        let mut held = Held {
            states: vec![State::FULL; self.list.len()],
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

    /// The level its driver holds, 0 for high and 1 for low, or `None` while it holds none: a
    /// pin that is not a push-pull output, or a chip its supply gate has released.
    fn stiff(
        &self,
        switch: &Switch,
        circuit: &Circuit,
        cores: &[active::Core],
        chips: &[chip::State],
    ) -> Option<usize> {
        match switch.driver {
            Driver::Source => Some(0),
            Driver::Output { chip, output } => {
                if circuit.released(chips, chip) {
                    return None;
                }
                match cores.get(chip)?.drive().get(output)? {
                    Drive::High => Some(0),
                    Drive::Low => Some(1),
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

    /// The state the run starts the shortcut from: each switch that may enter at `at` does,
    /// with every switch on its drain or collector, so a guard sees both sides of a bridge.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn enter(
        &self,
        held: &mut Held,
        circuit: &Circuit,
        at: Time,
        x: &Solution,
        cores: &[active::Core],
        chips: &[chip::State],
        events: &mut Vec<SwitchEvent>,
    ) {
        let ready: Vec<Option<Mode>> = self
            .list
            .iter()
            .zip(&held.states)
            .map(|(switch, state)| {
                if state.mode != Mode::Full || state.watched {
                    return None;
                }
                self.stiff(switch, circuit, cores, chips)?;
                let reading = self.read(switch, circuit, x);
                if !reading.settled || reading.back || self.over_current(switch, &reading) {
                    return None;
                }
                match (reading.on, reading.off) {
                    (true, _) => Some(Mode::On),
                    (_, true) => Some(Mode::Off),
                    _ => None,
                }
            })
            .collect();
        let mut entered = false;
        for (k, switch) in self.list.iter().enumerate() {
            let Some(mode) = ready[k] else { continue };
            let together = switch
                .bridge
                .iter()
                .all(|&j| ready[j].is_some() || held.states[j].shortcut());
            if !together {
                continue;
            }
            let state = &mut held.states[k];
            *state = State {
                mode,
                entered: at,
                since: at,
                heat_at: at,
                ..State::FULL
            };
            entered = true;
            events.push(SwitchEvent {
                at,
                part: self.name(&circuit.netlist, k).clone(),
                change: SwitchChange::Entered(mode),
            });
        }
        if entered {
            self.sync(held);
        }
    }

    fn over_current(&self, switch: &Switch, reading: &Reading) -> bool {
        switch
            .max_current
            .is_some_and(|max| reading.current.abs() >= RATING_SHARE * max)
    }

    /// The guards a step's end trips, from the state it started from: a drive that left clearly
    /// on or off, current back through an on switch, or current at 80% of its rating.
    pub(crate) fn check(
        &self,
        held: &Held,
        circuit: &Circuit,
        x: &Solution,
        cores: &[active::Core],
        chips: &[chip::State],
    ) -> Vec<(usize, Guard)> {
        let mut trips = Vec::new();
        for (k, switch) in self.list.iter().enumerate() {
            let state = &held.states[k];
            if !state.shortcut() {
                continue;
            }
            if let Some(guard) = self.steady(switch, state.mode, circuit, x, cores, chips) {
                trips.push((k, guard));
            }
        }
        trips
    }

    /// The guard a switch in `mode` trips at `x`, if any.
    fn steady(
        &self,
        switch: &Switch,
        mode: Mode,
        circuit: &Circuit,
        x: &Solution,
        cores: &[active::Core],
        chips: &[chip::State],
    ) -> Option<Guard> {
        if self.stiff(switch, circuit, cores, chips).is_none() {
            return Some(Guard::Drive);
        }
        let reading = self.read(switch, circuit, x);
        let holds = match mode {
            Mode::On => reading.on,
            Mode::Off => reading.off,
            Mode::Full | Mode::Locked => true,
        };
        if !holds {
            return Some(Guard::Drive);
        }
        if mode == Mode::On && reading.back {
            return Some(Guard::BackFeed);
        }
        if self.over_current(switch, &reading) {
            return Some(Guard::Current);
        }
        None
    }

    /// The switches whose power rating's filter, with the most heat their edges may have put
    /// there, reaches 80% of the rating at an accepted point `at`.
    pub(crate) fn heat_trips(
        &self,
        held: &Held,
        at: Time,
        ratings: &Ratings,
    ) -> Vec<(usize, Guard)> {
        let mut trips = Vec::new();
        for (k, switch) in self.list.iter().enumerate() {
            let state = &held.states[k];
            if !state.shortcut() {
                continue;
            }
            let Some(Heat {
                max,
                tau: Some(tau),
                filter: Some(filter),
                ..
            }) = switch.heat
            else {
                continue;
            };
            let level = ratings.heat_at(filter) + state.heat_margin(tau, at);
            if !under(level, RATING_SHARE * max) {
                trips.push((k, Guard::Heat));
            }
        }
        trips
    }

    /// Locks each tripped switch and its partners, recording each at `at`.
    pub(crate) fn lock(
        &self,
        held: &mut Held,
        trips: &[(usize, Guard)],
        circuit: &Circuit,
        at: Time,
        events: &mut Vec<SwitchEvent>,
    ) {
        let mut locks: Vec<(usize, Guard)> = Vec::new();
        for &(k, guard) in trips {
            locks.push((k, guard));
            for &p in &self.list[k].partners {
                locks.push((p, Guard::Partner));
            }
        }
        for (k, guard) in locks {
            let state = &mut held.states[k];
            if state.mode == Mode::Locked {
                continue;
            }
            state.mode = Mode::Locked;
            state.since = at;
            events.push(SwitchEvent {
                at,
                part: self.name(&circuit.netlist, k).clone(),
                change: SwitchChange::Locked(guard),
            });
        }
        self.sync(held);
    }

    /// The switches of a restart solve at `at`, from `prior`, the state the step before it ran
    /// on. `step` is that step's end and `restart` the restart solve. A switch whose drive moved
    /// across flips there, and the guards check the edge it left out. `ratings` holds the power
    /// ratings' filters through the step.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn flips(
        &self,
        prior: &Held,
        circuit: &Circuit,
        at: Time,
        step: &Solution,
        restart: &Solution,
        cores: &[active::Core],
        chips: &[chip::State],
        ratings: &Ratings,
    ) -> Flipped {
        let mut held = prior.clone();
        let mut trips = Vec::new();
        // The edge of each switch that flips here.
        let mut flipped: Vec<Option<Edge>> = vec![None; self.list.len()];
        let seconds = |from: Time, to: Time| (to.as_ps() - from.as_ps()) as f64 / 1e12;
        for (k, switch) in self.list.iter().enumerate() {
            let state = prior.states[k];
            if !state.shortcut() {
                continue;
            }
            let Some(level) = self.stiff(switch, circuit, cores, chips) else {
                trips.push((k, Guard::Drive));
                continue;
            };
            let after = self.read(switch, circuit, restart);
            let mode = match (after.on, after.off) {
                (true, _) => Mode::On,
                (_, true) => Mode::Off,
                _ => {
                    trips.push((k, Guard::Drive));
                    continue;
                }
            };
            if mode == Mode::On && after.back {
                trips.push((k, Guard::BackFeed));
                continue;
            }
            if self.over_current(switch, &after) {
                trips.push((k, Guard::Current));
                continue;
            }
            if mode == state.mode {
                continue;
            }
            let before = self.read(switch, circuit, step);
            let edge = self.edge(switch, circuit, mode, level, &before, &after);
            let span = at.as_ps() - state.since.as_ps();
            let shortest = match state.whole {
                true => state.shortest.min(span),
                false => state.shortest,
            };
            // Each edge takes at most 1% of the shortest span seen, and of the span after it,
            // which holds the last edge once this one ends it. An edge moves the on-time by up
            // to its length, so the turn-offs' lengths less the turn-ons' stay within the rate
            // over the time run plus the grace over the run. That bounds a first or a lone flip
            // too, which has no span to compare.
            let mut long = !at_most(edge.seconds, EDGE_SHARE * shortest as f64 / 1e12);
            if let (true, Some(last)) = (state.whole, state.last) {
                long |= !at_most(last.seconds, EDGE_SHARE * span as f64 / 1e12);
            }
            let drift = match mode {
                Mode::On => state.drift - edge.seconds,
                _ => state.drift + edge.seconds,
            };
            let bound = DRIFT_RATE * seconds(state.entered, at)
                + DRIFT_GRACE * seconds(state.entered, self.stop.max(at));
            long |= !at_most(drift.abs(), bound);
            if long {
                trips.push((k, Guard::Edge));
                continue;
            }
            let next = &mut held.states[k];
            if let Some(rating) = &switch.heat {
                if rating
                    .instant
                    .is_some_and(|instant| !under(edge.peak, RATING_SHARE * instant))
                {
                    trips.push((k, Guard::Heat));
                    continue;
                }
                if let (Some(tau), Some(filter)) = (rating.tau, rating.filter) {
                    let decay = libm::exp(-seconds(state.heat_at, at) / tau);
                    let most = state.heat_most * decay + edge.bound / tau;
                    if !under(ratings.heat_at(filter) + most, RATING_SHARE * rating.max) {
                        trips.push((k, Guard::Heat));
                        continue;
                    }
                    next.heat_most = most;
                    next.heat_at = at;
                }
            }
            next.shortest = shortest;
            next.mode = mode;
            next.since = at;
            next.whole = true;
            next.last = Some(edge);
            next.drift = drift;
            if mode == Mode::Off {
                next.off_at = Some(at);
                next.off_edge = edge.seconds;
            }
            flipped[k] = Some(edge);
        }
        for (k, switch) in self.list.iter().enumerate() {
            let state = &held.states[k];
            if state.mode != Mode::On || !state.shortcut() {
                continue;
            }
            // Two switches on one drain or collector both on short the supply through them.
            let on = |j: usize| held.states[j].mode == Mode::On && held.states[j].shortcut();
            if switch.bridge.iter().any(|&j| on(j)) {
                trips.push((k, Guard::ShootThrough));
                continue;
            }
            // A switch that turned on here after a partner turned off, at this restart or
            // before, needs three of the longer of the two edges in the time between them.
            let Some(edge) = flipped[k] else { continue };
            let tight = switch.bridge.iter().any(|&j| {
                let partner = &held.states[j];
                let Some(off_at) = partner.off_at else {
                    return false;
                };
                let dead = seconds(off_at, at);
                !at_most(DEAD_EDGES * edge.seconds.max(partner.off_edge), dead)
            });
            if tight {
                trips.push((k, Guard::DeadTime));
            }
        }
        trips.sort_by_key(|&(k, _)| k);
        trips.dedup_by_key(|&mut (k, _)| k);
        Flipped { held, trips }
    }

    /// Marks each switch with a pin on one of `nets` watched, with the switches on its drain or
    /// collector, and every other one not. A switch the watch takes out of the shortcut runs
    /// full physics from here, and one whose watch ended may enter again at the next accepted
    /// point where it may. Whether the solve changes.
    #[cfg_attr(not(any(test, feature = "switch-shortcut")), allow(dead_code))]
    pub(crate) fn watch(
        &self,
        held: &mut Held,
        circuit: &Circuit,
        nets: &[NetId],
        at: Time,
        events: &mut Vec<SwitchEvent>,
    ) -> bool {
        let dropped = held.dropped.clone();
        let on = |k: usize| self.list[k].pins.iter().any(|net| nets.contains(net));
        for (k, switch) in self.list.iter().enumerate() {
            let watched = on(k) || switch.bridge.iter().any(|&j| on(j));
            let state = &mut held.states[k];
            if watched && state.shortcut() {
                *state = State {
                    watched: true,
                    since: at,
                    ..State::FULL
                };
                events.push(SwitchEvent {
                    at,
                    part: self.name(&circuit.netlist, k).clone(),
                    change: SwitchChange::Watched,
                });
            } else {
                state.watched = watched;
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

    /// The edge to `mode` that a flip leaves out, from the gate or base charge and the output
    /// charge. `before` is the switch at the step's end and `after` at the restart.
    fn edge(
        &self,
        switch: &Switch,
        circuit: &Circuit,
        mode: Mode,
        level: usize,
        before: &Reading,
        after: &Reading,
    ) -> Edge {
        let on = mode == Mode::On;
        // The current the edge carries and the voltage it blocks.
        let (amps, volts) = match on {
            true => (after.current.abs(), before.v.abs()),
            false => (before.current.abs(), after.v.abs()),
        };
        let drive = EdgeDrive {
            r_g: switch.r_g[level],
            c_out: switch.c_out,
            on,
            amps,
            volts,
            from: before.control,
            to: after.control,
        };
        let (delay, swing) = match &circuit.netlist.part(switch.part).model {
            Model::Nmos(m) => mos_edge(&m.0, switch.c_iss, &drive),
            Model::Pmos(m) => mos_edge(&m.0, switch.c_iss, &drive),
            Model::Npn(b) => bjt_edge(&b.0, &drive, after.ib),
            Model::Pnp(b) => bjt_edge(&b.0, &drive, after.ib),
            _ => unreachable!("a switch is a transistor"),
        };
        // The drain or collector settles through the resistors that hold it after the swing.
        let seconds = delay + swing + switch.settle;
        let peak = volts * amps;
        Edge {
            seconds,
            bound: peak * seconds,
            peak,
        }
    }
}

/// What an edge moves, for [`mos_edge`] and [`bjt_edge`].
struct EdgeDrive {
    /// Ohm into the gate or base.
    r_g: f64,
    /// Farad on the drain or collector.
    c_out: f64,
    /// A turn-on.
    on: bool,
    /// The current it switches, and the voltage it blocks.
    amps: f64,
    volts: f64,
    /// The n-frame `vgs` or `vbe` before the edge and the one the drive takes it to.
    from: f64,
    to: f64,
}

/// The time the load current takes to move `charge` coulomb, 0 when there is none to move.
fn by_load(charge: f64, amps: f64) -> f64 {
    match charge > 0.0 {
        true => charge / amps,
        false => 0.0,
    }
}

/// A MOSFET edge, as `(delay, swing)` in seconds. The gate charges through `r_g` across
/// `C_iss`, `tau = r_g * C_iss`, from where it stood to the drive. On, it waits to the threshold,
/// then the current rises to the Miller plateau `VTO + sqrt(2 I / KP)` and the drain falls as
/// the plateau's gate current `(V_drive - V_pl) / r_g` moves `CGD * V`. Off, it waits from the
/// on drive down to the plateau, the drain rises as the slower of the gate current at the
/// threshold, `(VTO - V_drive) / r_g`, moving `CGD * V`, and the load current moving
/// `C_out * V`, and then the current falls to the threshold.
fn mos_edge(mosfet: &Mosfet, c_iss: f64, drive: &EdgeDrive) -> (f64, f64) {
    let vto = mosfet.threshold_voltage.si.get();
    let kp = mosfet.transconductance_parameter.si.get();
    let cgd = mosfet.gate_drain_capacitance.si.get();
    let plateau = vto + (2.0 * drive.amps / kp).sqrt();
    let tau = drive.r_g * c_iss;
    // The time the gate takes from `a` to `b` toward the drive.
    let rc = |a: f64, b: f64| tau * libm::log((drive.to - a) / (drive.to - b));
    let miller = |gate_amps: f64| drive.r_g * cgd * drive.volts / gate_amps;
    match drive.on {
        true => {
            if !under(plateau, drive.to) {
                return (f64::INFINITY, f64::INFINITY);
            }
            let from = drive.from.min(vto);
            let delay = rc(from, vto);
            let rise = rc(vto, plateau);
            let fall = miller(drive.to - plateau);
            (delay, rise + fall)
        }
        false => {
            if !under(drive.to, vto) {
                return (f64::INFINITY, f64::INFINITY);
            }
            let from = drive.from.max(plateau);
            let delay = rc(from, plateau);
            let rise = miller(vto - drive.to).max(by_load(drive.c_out * drive.volts, drive.amps));
            let fall = rc(plateau, vto);
            (delay, rise + fall)
        }
    }
}

/// A BJT edge, as `(delay, swing)` in seconds. On, the base current `ib` charges `CJE` to
/// `BJT_ON_VBE`, then on to the on drop and the base-collector charge `CJC * V`. Off, the base
/// current out, `(V_be - V_drive) / r_g`, takes `CJE` down to `BJT_ON_VBE`, then the collector
/// rises as the slower of that current moving `CJC * V` and the load current moving
/// `C_out * V`.
fn bjt_edge(bjt: &Bjt, drive: &EdgeDrive, ib: f64) -> (f64, f64) {
    let cjc = bjt.base_collector_capacitance.si.get();
    let cje = bjt.base_emitter_capacitance.si.get();
    match drive.on {
        true => {
            if !under(0.0, ib) {
                return (f64::INFINITY, f64::INFINITY);
            }
            let delay = cje * (BJT_ON_VBE - drive.from).max(0.0) / ib;
            let swing = (cje * (BJT_ON_DROP - BJT_ON_VBE) + cjc * drive.volts) / ib;
            (delay, swing)
        }
        false => {
            let out = (drive.from.max(BJT_ON_VBE) - drive.to) / drive.r_g;
            if !under(0.0, out) {
                return (f64::INFINITY, f64::INFINITY);
            }
            let delay = cje * (drive.from - BJT_ON_VBE).max(0.0) / out;
            let swing =
                (cjc * drive.volts / out).max(by_load(drive.c_out * drive.volts, drive.amps));
            (delay, swing)
        }
    }
}

fn read_mos(mosfet: &Mosfet, s: f64, [d, g, e]: [f64; 3], probe: &Probe<'_>) -> Reading {
    let vto = mosfet.threshold_voltage.si.get();
    let vgs = s * (g - e);
    let vds = s * (d - e);
    let id = transistor::channel_current(mosfet, vgs, vds);
    let vov = vgs - vto;
    let caps = [probe.branch(0), probe.branch(1), probe.branch(2)];
    let settled = caps
        .iter()
        .all(|i| i.abs() <= SETTLED_AMPS + SETTLED_SHARE * id.abs());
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
        ib: 0.0,
        back: vds < -body,
        settled,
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
    let caps = [probe.branch(0), probe.branch(1)];
    let scale = ib.abs().min(ic.abs());
    let settled = caps
        .iter()
        .all(|i| i.abs() <= SETTLED_AMPS + SETTLED_SHARE * scale);
    Reading {
        on: vbe >= BJT_ON_VBE && ib > 0.0 && ic >= 0.0 && vbc >= BJT_SAT_VBC,
        off: vbe <= BJT_OFF_VBE,
        v: vce,
        current: ic,
        control: vbe,
        ib,
        back: ic < -SETTLED_AMPS,
        settled,
    }
}

/// A power rating as [`Ratings`] reads it, with `filter`, its mean filter's watch, if any.
fn heat(rating: &Rating, filter: Option<usize>) -> Heat {
    let max = rating.si.get();
    let peak = rating.peak.map(|peak| peak.get());
    match rating.basis.unwrap_or(Basis::Sustained {
        tau_ps: crate::ratings::DEFAULT_TAU_PS,
        average: Average::Mean,
    }) {
        Basis::Sustained {
            tau_ps,
            average: Average::Mean,
        } => Heat {
            max,
            tau: Some(tau_ps as f64 / 1e12),
            instant: peak,
            filter,
        },
        // A peak limit, or a filter that takes the square, bounds each edge's power instead.
        Basis::Peak
        | Basis::Sustained {
            average: Average::Rms,
            ..
        } => Heat {
            max,
            tau: None,
            instant: Some(peak.map_or(max, |peak| peak.min(max))),
            filter: None,
        },
    }
}

/// The capacitance a transistor holds on its drain or collector, in farad.
fn output_charge(model: &Model) -> f64 {
    match model {
        Model::Nmos(m) => mos_output(&m.0),
        Model::Pmos(m) => mos_output(&m.0),
        Model::Npn(b) => b.0.base_collector_capacitance.si.get(),
        Model::Pnp(b) => b.0.base_collector_capacitance.si.get(),
        _ => 0.0,
    }
}

fn mos_output(mosfet: &Mosfet) -> f64 {
    mosfet.drain_source_capacitance.si.get() + mosfet.gate_drain_capacitance.si.get()
}

/// A transistor's drain and source, or collector and emitter: the pins its channel joins.
fn channel(model: &Model) -> Option<[NetId; 2]> {
    match model {
        Model::Nmos(_) | Model::Pmos(_) | Model::Npn(_) | Model::Pnp(_) => {
            let pins = model.pins();
            Some([pins[0], pins[2]])
        }
        _ => None,
    }
}

/// How resistors hold a net while every transistor, capacitor, diode and chip pin on it
/// carries nothing, as [`stiffness`] finds.
struct Stiffness {
    /// Ohm from the net to the rails, every voltage source shorted. Infinite when it has no
    /// such path.
    ohms: f64,
    /// The nets it reaches through resistors and sources, short of a rail, itself included.
    nets: Vec<NetId>,
    /// The inductance of each inductor or relay coil on one of `nets`, in henry. An inductor
    /// holds its current through an edge, so it holds no net, and it rings against a
    /// capacitance that the resistors do not damp.
    inductors: Vec<f64>,
}

/// How `net` is held through an edge. Resistors, potentiometers, switches, relay contacts and
/// the series resistance of sources hold it, and ideal voltage sources tie their nets. Each
/// switch and relay contact counts at the larger of its open and closed resistance and each
/// potentiometer leg at the whole track, since either may be so at the edge. A resistor a
/// world quantity drives counts as open.
fn stiffness(netlist: &Netlist, net: NetId) -> Stiffness {
    let n = netlist.nets().len();
    // Nets an ideal source ties share a class. The class of ground is the rail.
    let mut class: Vec<usize> = (0..n).collect();
    fn root(class: &mut [usize], k: usize) -> usize {
        let mut k = k;
        while class[k] != k {
            class[k] = class[class[k]];
            k = class[k];
        }
        k
    }
    let mut resistors: Vec<(NetId, NetId, f64)> = Vec::new();
    let mut coils: Vec<([NetId; 2], f64)> = Vec::new();
    for (_, part) in netlist.parts() {
        match &part.model {
            Model::Resistor(r) => {
                if let Param::Fixed(value) = &r.resistance {
                    resistors.push((r.pins[0], r.pins[1], value.si.get()));
                }
            }
            Model::Potentiometer(p) => {
                let whole = p.resistance.si.get();
                resistors.push((p.pins[0], p.pins[1], whole));
                resistors.push((p.pins[1], p.pins[2], whole));
            }
            Model::Switch(s) => {
                let most = s.on_resistance.si.get().max(s.off_resistance.si.get());
                resistors.push((s.pins[0], s.pins[1], most));
            }
            Model::Relay(r) => {
                let most = r.on_resistance.si.get().max(r.off_resistance.si.get());
                resistors.push((r.pins[2], r.pins[3], most));
                resistors.push((r.pins[2], r.pins[4], most));
                coils.push(([r.pins[0], r.pins[1]], r.inductance.si.get()));
            }
            Model::VoltageSource(v) => match &v.series_resistance {
                Some(ohms) => resistors.push((v.pins[0], v.pins[1], ohms.si.get())),
                None => {
                    let (a, b) = (
                        root(&mut class, v.pins[0].index()),
                        root(&mut class, v.pins[1].index()),
                    );
                    class[a] = b;
                }
            },
            Model::Inductor(l) => coils.push((l.pins, l.inductance.si.get())),
            _ => {}
        }
    }
    let rail = root(&mut class, NetId::GROUND.index());
    let start = root(&mut class, net.index());
    let mut found = Stiffness {
        ohms: 0.0,
        nets: Vec::new(),
        inductors: Vec::new(),
    };
    if start == rail {
        return found;
    }
    // The classes `net` reaches through resistors, short of the rail, `start` first.
    let mut reached = vec![start];
    let mut branches: Vec<Branch> = Vec::new();
    let mut next = 0;
    while next < reached.len() {
        let here = reached[next];
        next += 1;
        for &(a, b, ohms) in &resistors {
            let (ra, rb) = (root(&mut class, a.index()), root(&mut class, b.index()));
            let far = match (ra == here, rb == here) {
                (true, false) => rb,
                (false, true) => ra,
                _ => continue,
            };
            // Each branch is listed once, from the class met first.
            if reached[..next - 1].contains(&far) {
                continue;
            }
            let b = match far == rail {
                true => None,
                false => Some(reached.iter().position(|&c| c == far).unwrap_or_else(|| {
                    reached.push(far);
                    reached.len() - 1
                })),
            };
            branches.push(Branch {
                a: next - 1,
                b,
                g: [1.0 / ohms; 2],
            });
        }
    }
    for (id, _) in netlist.nets() {
        if reached.contains(&root(&mut class, id.index())) {
            found.nets.push(id);
        }
    }
    for (pins, henry) in coils {
        if pins.iter().any(|pin| found.nets.contains(pin)) {
            found.inductors.push(henry);
        }
    }
    found.ohms = thevenin(reached.len(), &branches, 0);
    found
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

/// A switch's drive as [`trace_drive`] found it.
struct Traced {
    driver: Driver,
    r_g: [f64; 2],
    c_iss: f64,
    /// The other MOSFETs whose gates share it.
    gates: Vec<PartId>,
}

/// One conductance of a drive: between two of its nets, or from one to a fixed rail.
struct Branch {
    a: usize,
    b: Option<usize>,
    g: [f64; 2],
}

/// The drive of the transistor `id` on `pins`: the nets its gate or base reaches through
/// fixed resistors, which must hold exactly one driver and nothing but resistors, pull
/// resistors to fixed rails and, for a MOSFET, other MOSFET gates.
fn trace_drive(
    circuit: &Circuit,
    rails: &[bool],
    id: PartId,
    kind: Kind,
    pins: [NetId; 3],
) -> Option<Traced> {
    let netlist = &circuit.netlist;
    let mos = matches!(kind, Kind::Nmos | Kind::Pmos);
    let mut nets = vec![pins[1]];
    let mut branches: Vec<Branch> = Vec::new();
    let mut driver = None;
    let mut gates = Vec::new();
    let mut c_iss = 0.0;
    let mut next = 0;
    let at = |nets: &[NetId], net: NetId| nets.iter().position(|&n| n == net);
    while next < nets.len() {
        let net = nets[next];
        let here = next;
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
                    if let Some(m) = mosfet(&part.model) {
                        c_iss += gate_charge(m);
                    }
                }
                Model::Nmos(_) | Model::Pmos(_) if mos && on == [1] => {
                    c_iss += gate_charge(mosfet(&part.model).expect("a MOSFET"));
                    gates.push(other);
                }
                Model::Resistor(resistor) => {
                    let Param::Fixed(value) = &resistor.resistance else {
                        return None;
                    };
                    let g = 1.0 / value.si.get();
                    let [a, b] = resistor.pins;
                    let far = if a == net { b } else { a };
                    if far == net {
                        continue;
                    }
                    // Each branch is listed once, from the net met first.
                    if at(&nets[..here], far).is_some() {
                        continue;
                    }
                    let b = match rails[far.index()] {
                        true => None,
                        false => Some(at(&nets, far).unwrap_or_else(|| {
                            nets.push(far);
                            nets.len() - 1
                        })),
                    };
                    branches.push(Branch {
                        a: here,
                        b,
                        g: [g; 2],
                    });
                }
                Model::VoltageSource(source) => {
                    let [p, n] = source.pins;
                    let far = if p == net { n } else { p };
                    if !rails[far.index()] || driver.is_some() {
                        return None;
                    }
                    driver = Some(Driver::Source);
                    let g = source
                        .series_resistance
                        .as_ref()
                        .map_or(f64::INFINITY, |r| 1.0 / r.si.get());
                    branches.push(Branch {
                        a: here,
                        b: None,
                        g: [g; 2],
                    });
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
                    let stage = &circuit.actives[chip].outputs[output];
                    driver = Some(Driver::Output { chip, output });
                    branches.push(Branch {
                        a: here,
                        b: None,
                        g: [1.0 / stage.high.resistance, 1.0 / stage.low.resistance],
                    });
                }
                _ => return None,
            }
        }
    }
    let driver = driver?;
    let r_g = [0, 1].map(|level| thevenin(nets.len(), &branches, level));
    if !r_g.iter().all(|r| r.is_finite()) {
        return None;
    }
    if !mos {
        c_iss = 0.0;
    }
    Some(Traced {
        driver,
        r_g,
        c_iss,
        gates,
    })
}

fn mosfet(model: &Model) -> Option<&Mosfet> {
    match model {
        Model::Nmos(m) => Some(&m.0),
        Model::Pmos(m) => Some(&m.0),
        _ => None,
    }
}

fn gate_charge(mosfet: &Mosfet) -> f64 {
    mosfet.gate_source_capacitance.si.get() + mosfet.gate_drain_capacitance.si.get()
}

/// The resistance into net 0 of `n` nets joined by `branches`, every fixed rail and every
/// stiff source at 0 V, with the driver at `level`. Infinite when net 0 has no path to a rail.
fn thevenin(n: usize, branches: &[Branch], level: usize) -> f64 {
    // A branch of infinite conductance ties its net to the rail, so that net is a rail.
    let held: Vec<bool> = (0..n)
        .map(|k| {
            branches
                .iter()
                .any(|br| br.a == k && br.b.is_none() && br.g[level].is_infinite())
        })
        .collect();
    if held[0] {
        return 0.0;
    }
    let mut m = vec![vec![0.0; n + 1]; n];
    for br in branches {
        let g = br.g[level];
        match br.b {
            None => {
                if !held[br.a] {
                    m[br.a][br.a] += g;
                }
            }
            Some(b) => {
                for (x, y) in [(br.a, b), (b, br.a)] {
                    if !held[x] {
                        m[x][x] += g;
                        if !held[y] {
                            m[x][y] -= g;
                        }
                    }
                }
            }
        }
    }
    for (k, row) in m.iter_mut().enumerate() {
        if held[k] {
            row[k] = 1.0;
        }
    }
    m[0][n] = 1.0;
    // Gaussian elimination with partial pivoting on this small dense system.
    for col in 0..n {
        let pivot = (col..n)
            .max_by(|&a, &b| m[a][col].abs().total_cmp(&m[b][col].abs()))
            .expect("a column has rows");
        if m[pivot][col].abs() < 1e-300 {
            return f64::INFINITY;
        }
        m.swap(col, pivot);
        let pivot_row = m[col].clone();
        for (k, row) in m.iter_mut().enumerate() {
            if k == col {
                continue;
            }
            let f = row[col] / pivot_row[col];
            if f != 0.0 {
                for (value, &p) in row[col..].iter_mut().zip(&pivot_row[col..]) {
                    *value -= f * p;
                }
            }
        }
    }
    m[0][n] / m[0][0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thevenin_of_a_divider_is_the_parallel_resistance() {
        // Net 0 through 1 kohm to net 1, which a 100 ohm stage drives, and 10 kohm to a rail.
        let branches = [
            Branch {
                a: 0,
                b: Some(1),
                g: [1e-3; 2],
            },
            Branch {
                a: 0,
                b: None,
                g: [1e-4; 2],
            },
            Branch {
                a: 1,
                b: None,
                g: [1e-2, 1e-1],
            },
        ];
        let high = thevenin(2, &branches, 0);
        let low = thevenin(2, &branches, 1);
        let parallel = |a: f64, b: f64| a * b / (a + b);
        assert!((high - parallel(1100.0, 10_000.0)).abs() < 1e-9);
        assert!((low - parallel(1010.0, 10_000.0)).abs() < 1e-9);
    }

    #[test]
    fn a_stiff_source_ties_its_net_to_the_rail() {
        let branches = [
            Branch {
                a: 0,
                b: Some(1),
                g: [1e-3; 2],
            },
            Branch {
                a: 1,
                b: None,
                g: [f64::INFINITY; 2],
            },
        ];
        assert!((thevenin(2, &branches, 0) - 1000.0).abs() < 1e-9);
    }

    /// The power rating's filter holds only heat full physics also has. On a resistive load
    /// whose slow edges make most of the switch's heat, the filter stands at 3 ms, before the
    /// heat guard locks the switch, below full physics' level, and the edges the guard counts
    /// cover the gap.
    #[test]
    fn the_power_rating_holds_no_edge_estimate() {
        use crate::session::{BUDGET, Budget, Session};
        let netlist = fixture("pwm-miller-60v");
        let power: Ref = "#q1.p".parse().unwrap();
        let end = Time::from_ps(3_000_000_000);
        let mut full = Session::open(netlist.clone()).unwrap();
        full.advance_to(end);
        let budget = Budget {
            shortcut: true,
            ..BUDGET
        };
        let mut short = Session::open_with(netlist, budget).unwrap();
        short.advance_to(end);
        assert!(
            !short.switch_log().is_empty()
                && short
                    .switch_log()
                    .iter()
                    .all(|event| matches!(event.change, SwitchChange::Entered(_)))
        );
        let (full, short) = (
            full.heat_level(&power).unwrap(),
            short.heat_level(&power).unwrap(),
        );
        assert!(short < full, "{short} vs {full}");
    }

    fn fixture(name: &str) -> Netlist {
        let path = format!(
            "{}/tests/circuit/shortcut/{name}/netlist.json",
            env!("CARGO_MANIFEST_DIR")
        );
        crate::netlist::parse(&std::fs::read(path).unwrap()).unwrap()
    }

    /// Each diagnostic's code and parts, sorted.
    type Findings = Vec<(String, Vec<Ref>)>;

    /// `name` run with the shortcut and `budget`, to its end, and its findings.
    fn run_with(
        name: &str,
        budget: crate::session::Budget,
    ) -> (crate::session::Status, Vec<SwitchEvent>, Findings) {
        use crate::session::Session;
        let mut session = Session::open_with(fixture(name), budget).unwrap();
        let status = session.advance_to(Time::from_ps(u64::MAX));
        let mut found: Findings = session
            .diagnostics()
            .iter()
            .map(|d| (d.code().to_string(), d.refs()))
            .collect();
        found.sort();
        (status, session.switch_log().to_vec(), found)
    }

    /// Guard 7: a restart with capacitances open that does not converge locks every switch in
    /// the shortcut, and is solved again on full physics, where it converges, so the run ends
    /// where full physics' does and warns as it does. A test budget of one Newton iteration
    /// for each rung of a restart with capacitances open makes the restart at the first
    /// turn-on, 1 ms in, fail.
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
        let changes: Vec<(Time, SwitchChange)> =
            log.iter().map(|event| (event.at, event.change)).collect();
        assert_eq!(
            changes,
            [
                (Time::ZERO, SwitchChange::Entered(Mode::Off)),
                (
                    Time::from_ps(1_000_000_000),
                    SwitchChange::Locked(Guard::Solve)
                ),
            ]
        );
        assert_eq!(found, full.2);
    }
}
