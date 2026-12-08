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
//!    needs `vgs` at least 3 V over it with `|vds|` at most 0.15 of the overdrive, or a forced
//!    beta at most a third of `BF`. A driver that leaves its rail level, a pin turned to an input
//!    or a chip whose supply gate releases, trips it, and so does a supply that sags the drive.
//! 2. Edge. Each flip estimates how long the real edge takes from the gate charge, and trips
//!    when that passes 1% of the shortest on or off span seen, or a third of a bridge's dead
//!    time.
//! 3. Heat and current. The current at 80% of its rating trips it, and so does the conduction
//!    heat over the last period plus the edges' heat at that rate reaching 80% of the power
//!    rating. Each edge it leaves out adds its heat to the power rating's filter.
//! 4. Faults. Two switches on one drain both on, current back through an on switch past its
//!    body diode's drop, or a transistor that conducts backwards.
//! 5. Watching. A switch on a net a caller watches runs full physics while the watch lasts.
//! 6. ADC. A switch whose pins reach a chip's analog input through resistors alone never
//!    enters.
//!
//! Unwired: only a test, or `orbe-run --shortcut` in a build with the `switch-shortcut`
//! feature, builds [`Switches`].

use orbe_model::{Drive, Time};

use crate::chip;
use crate::lte::Stores;
use crate::mna::{Node, Probe, Solution};
use crate::name::{Name, Quantity, Ref};
use crate::netlist::{Model, NetId, Netlist, PartId};
use crate::newton::Circuit;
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
/// On needs the forced beta `ic / ib` at most this share of `BF`, deep in saturation.
const BJT_FORCED_SHARE: f64 = 1.0 / 3.0;
/// The edge may take at most this share of the shortest on or off span seen.
const EDGE_SHARE: f64 = 0.01;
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
    /// Its edge would take more than 1% of its shortest on or off span.
    Edge,
    /// Its edge would not fit three times in a bridge's dead time.
    DeadTime,
    /// Conduction and edge heat at 80% of its power rating.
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
    /// Each of its capacitances, by index in `Stores`.
    stores: Vec<usize>,
    /// The switches on its drain or collector.
    bridge: Vec<usize>,
    /// The switches it locks with: those on its drain or collector, and those sharing its gate.
    partners: Vec<usize>,
    max_current: Option<f64>,
    max_power: Option<f64>,
    /// Its power, `#<part>.p`.
    power: Ref,
}

/// Every transistor of a circuit that may run as a switch, found once when it is built.
pub(crate) struct Switches {
    list: Vec<Switch>,
    stores: usize,
}

/// One switch's state in an accepted point.
#[derive(Clone, Copy, Debug, PartialEq)]
struct State {
    mode: Mode,
    /// A caller watches one of its nets, so it runs full physics.
    watched: bool,
    /// When its mode last changed.
    since: Time,
    /// `since` was a flip, so the span from it is a whole on or off span.
    whole: bool,
    /// The shortest whole on or off span seen, in ps. `u64::MAX` before one.
    shortest: u64,
    /// The longest edge estimated at a flip, in seconds.
    edge: f64,
    /// The heat of its last turn-on and turn-off edges, in joule.
    edge_heat: [f64; 2],
    /// Its last turn-on and turn-off, in the shortcut.
    on_at: Option<Time>,
    off_at: Option<Time>,
    /// Conduction heat since its last turn-on, in joule, and its power at the last accepted
    /// point, in watt.
    heat: f64,
    power: f64,
}

impl State {
    const FULL: State = State {
        mode: Mode::Full,
        watched: false,
        since: Time::ZERO,
        whole: false,
        shortest: u64::MAX,
        edge: 0.0,
        edge_heat: [0.0; 2],
        on_at: None,
        off_at: None,
        heat: 0.0,
        power: 0.0,
    };

    fn shortcut(&self) -> bool {
        matches!(self.mode, Mode::On | Mode::Off) && !self.watched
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
    /// Its power.
    power: f64,
}

/// What [`Switches::flips`] made of a restart.
pub(crate) struct Flipped {
    pub(crate) held: Held,
    /// Each switch a guard tripped on, with the guard.
    pub(crate) trips: Vec<(usize, Guard)>,
    /// Each edge's heat, by the power it adds to: `(power ref, joules)`.
    pub(crate) heat: Vec<(Ref, f64)>,
}

impl Switches {
    /// The transistors of `circuit` that may run as a switch.
    ///
    /// An `nmos` or `pmos` whose source, or an `npn` or `pnp` whose emitter, sits on a fixed rail,
    /// and whose gate or base reaches through resistors alone exactly one driver: an active
    /// chip's output, or a voltage source to a fixed rail. A fixed rail is ground, or a net an
    /// ideal constant source holds over one. Pull resistors to fixed rails are allowed, and so
    /// are other MOSFET gates on an `nmos` or `pmos` gate's drive. Anything else there, a
    /// capacitor, a diode, an op-amp, a regulator, a potentiometer or a resistor a world quantity
    /// drives, keeps it out. So does an analog input of a chip that its pins reach through
    /// resistors alone.
    pub(crate) fn new(circuit: &Circuit, stores: &Stores) -> Switches {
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
                Model::Nmos(m) => ratings(&m.0.max_current, &m.0.max_power),
                Model::Pmos(m) => ratings(&m.0.max_current, &m.0.max_power),
                Model::Npn(b) => ratings(&b.0.max_current, &b.0.max_power),
                Model::Pnp(b) => ratings(&b.0.max_current, &b.0.max_power),
                _ => unreachable!("a switch is a transistor"),
            };
            list.push(Switch {
                part: id,
                kind,
                pins,
                driver: drive.driver,
                r_g: drive.r_g,
                c_iss: drive.c_iss,
                stores: (0..stores.len())
                    .filter(|&k| stores.part(k) == id.index())
                    .collect(),
                bridge: Vec::new(),
                partners: Vec::new(),
                max_current,
                max_power,
                power: Ref::Quantity(part.name.clone(), Quantity::P),
            });
            gates_of.push(drive.gates);
        }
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
            list[k].bridge = bridge;
            list[k].partners = partners;
        }
        Switches {
            list,
            stores: stores.len(),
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

    /// A switch's power reference and name, for the record.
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
            Model::Nmos(m) => self.read_mos(&m.0, s, [d, g, e], &probe),
            Model::Pmos(m) => self.read_mos(&m.0, s, [d, g, e], &probe),
            Model::Npn(b) => read_bjt(&b.0, s, [d, g, e], &probe),
            Model::Pnp(b) => read_bjt(&b.0, s, [d, g, e], &probe),
            _ => unreachable!("a switch is a transistor"),
        }
    }

    fn read_mos(&self, mosfet: &Mosfet, s: f64, [d, g, e]: [f64; 3], probe: &Probe<'_>) -> Reading {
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
            power: vds * id,
        }
    }

    /// The state the run starts the shortcut from: each switch that may enter at `at` does.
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
        let mut entered = false;
        for (k, switch) in self.list.iter().enumerate() {
            let state = &mut held.states[k];
            if state.mode != Mode::Full || state.watched {
                continue;
            }
            if self.stiff(switch, circuit, cores, chips).is_none() {
                continue;
            }
            let reading = self.read(switch, circuit, x);
            if !reading.settled || reading.back || self.over_current(switch, &reading) {
                continue;
            }
            let mode = match (reading.on, reading.off) {
                (true, _) => Mode::On,
                (_, true) => Mode::Off,
                _ => continue,
            };
            *state = State {
                mode,
                since: at,
                power: reading.power,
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
    /// across flips there, and the guards check the edge it left out.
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
    ) -> Flipped {
        let mut held = prior.clone();
        let mut trips = Vec::new();
        let mut heat = Vec::new();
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
            let next = &mut held.states[k];
            next.power = after.power;
            if mode == state.mode {
                continue;
            }
            let before = self.read(switch, circuit, step);
            let edge = self.edge(switch, circuit, mode, level, &before, &after);
            let span = at.as_ps() - state.since.as_ps();
            if state.whole {
                next.shortest = next.shortest.min(span);
            }
            next.mode = mode;
            next.since = at;
            next.whole = true;
            next.edge = next.edge.max(edge.seconds);
            let side = usize::from(mode == Mode::Off);
            next.edge_heat[side] = edge.joules;
            heat.push((switch.power.clone(), edge.joules));
            if next.edge > EDGE_SHARE * next.shortest as f64 / 1e12 {
                trips.push((k, Guard::Edge));
                continue;
            }
            match mode {
                Mode::On => {
                    // A bridge partner that turned off before this turn-on leaves a dead time.
                    let dead = switch
                        .bridge
                        .iter()
                        .filter_map(|&j| prior.states[j].off_at)
                        .map(|off| at.as_ps().saturating_sub(off.as_ps()))
                        .min();
                    if dead.is_some_and(|dead| DEAD_EDGES * edge.seconds > dead as f64 / 1e12) {
                        trips.push((k, Guard::DeadTime));
                        continue;
                    }
                    if let (Some(on_at), Some(max)) = (state.on_at, switch.max_power) {
                        let period = (at.as_ps() - on_at.as_ps()) as f64 / 1e12;
                        let mean = (state.heat + next.edge_heat[0] + next.edge_heat[1]) / period;
                        if mean >= RATING_SHARE * max {
                            trips.push((k, Guard::Heat));
                            continue;
                        }
                    }
                    next.on_at = Some(at);
                    next.heat = 0.0;
                }
                Mode::Off => next.off_at = Some(at),
                Mode::Full | Mode::Locked => unreachable!("a flip is on or off"),
            }
        }
        // Two switches on one drain or collector both on short the supply through them.
        for (k, switch) in self.list.iter().enumerate() {
            if held.states[k].mode != Mode::On || !held.states[k].shortcut() {
                continue;
            }
            if switch
                .bridge
                .iter()
                .any(|&j| held.states[j].mode == Mode::On && held.states[j].shortcut())
            {
                trips.push((k, Guard::ShootThrough));
            }
        }
        trips.sort_by_key(|&(k, _)| k);
        trips.dedup_by_key(|&mut (k, _)| k);
        Flipped { held, trips, heat }
    }

    /// Adds each switch's conduction heat over the step that ended at `x`, `seconds` long, as a
    /// trapezoid from its power at the point before.
    pub(crate) fn advance(&self, held: &mut Held, circuit: &Circuit, seconds: f64, x: &Solution) {
        for (k, switch) in self.list.iter().enumerate() {
            let state = &mut held.states[k];
            if !state.shortcut() {
                continue;
            }
            let power = self.read(switch, circuit, x).power;
            state.heat += (state.power + power) / 2.0 * seconds;
            state.power = power;
        }
    }

    /// Marks each switch with a pin on one of `nets` watched, and every other one not. A switch
    /// the watch takes out of the shortcut runs full physics from here, and one whose watch ended
    /// may enter again at the next accepted point where it may. Whether the solve changes.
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
        for (k, switch) in self.list.iter().enumerate() {
            let watched = switch.pins.iter().any(|net| nets.contains(net));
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

    /// How long the edge to `mode` takes, and its heat, from the gate charge.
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
        let r_g = switch.r_g[level];
        let seconds = match &circuit.netlist.part(switch.part).model {
            Model::Nmos(m) => mos_edge(&m.0, switch.c_iss, r_g, on, amps, volts, after),
            Model::Pmos(m) => mos_edge(&m.0, switch.c_iss, r_g, on, amps, volts, after),
            Model::Npn(b) => bjt_edge(&b.0, r_g, on, volts, after),
            Model::Pnp(b) => bjt_edge(&b.0, r_g, on, volts, after),
            _ => unreachable!("a switch is a transistor"),
        };
        Edge {
            seconds,
            joules: volts * amps * seconds / 2.0,
        }
    }
}

struct Edge {
    seconds: f64,
    joules: f64,
}

/// A MOSFET edge: the gate runs between threshold and the Miller plateau `VTO + sqrt(2 I /
/// KP)` through `r_g C_iss`, then moves the Miller charge `CGD * V` at the plateau's gate
/// current, `(V_drive - V_pl) / r_g` on and `(V_pl - V_low) / r_g` off.
fn mos_edge(
    mosfet: &Mosfet,
    c_iss: f64,
    r_g: f64,
    on: bool,
    amps: f64,
    volts: f64,
    after: &Reading,
) -> f64 {
    let vto = mosfet.threshold_voltage.si.get();
    let kp = mosfet.transconductance_parameter.si.get();
    let cgd = mosfet.gate_drain_capacitance.si.get();
    let plateau = vto + (2.0 * amps / kp).sqrt();
    let drive = after.control;
    let tau = r_g * c_iss;
    match on {
        true => {
            if drive <= plateau {
                return f64::INFINITY;
            }
            tau * libm::log((drive - vto) / (drive - plateau))
                + r_g * cgd * volts / (drive - plateau)
        }
        false => {
            if drive >= vto {
                return f64::INFINITY;
            }
            tau * libm::log((plateau - drive) / (vto - drive))
                + r_g * cgd * volts / (plateau - drive)
        }
    }
}

/// A BJT edge: its base moves the base-collector charge `CJC * V` and charges `CJE` across its
/// drop at the base current, `ib` on and `0.7 V / r_g` off.
fn bjt_edge(bjt: &Bjt, r_g: f64, on: bool, volts: f64, after: &Reading) -> f64 {
    let cjc = bjt.base_collector_capacitance.si.get();
    let cje = bjt.base_emitter_capacitance.si.get();
    let charge = cjc * volts + cje * BJT_ON_DROP;
    let ib = match on {
        true => after.ib,
        false => BJT_ON_DROP / r_g,
    };
    match ib > 0.0 {
        true => charge / ib,
        false => f64::INFINITY,
    }
}

fn read_bjt(bjt: &Bjt, s: f64, [c, b, e]: [f64; 3], probe: &Probe<'_>) -> Reading {
    let [ib, ic, power] = transistor::observe(bjt, probe);
    let (ib, ic) = (s * ib, s * ic);
    let vbe = s * (b - e);
    let vce = s * (c - e);
    let bf = bjt.forward_beta.si.get();
    let caps = [probe.branch(0), probe.branch(1)];
    let scale = ib.abs().min(ic.abs());
    let settled = caps
        .iter()
        .all(|i| i.abs() <= SETTLED_AMPS + SETTLED_SHARE * scale);
    Reading {
        on: vbe >= BJT_ON_VBE && ib > 0.0 && ic >= 0.0 && ic <= BJT_FORCED_SHARE * bf * ib,
        off: vbe <= BJT_OFF_VBE,
        v: vce,
        current: ic,
        control: vbe,
        ib,
        back: ic < -SETTLED_AMPS,
        settled,
        power,
    }
}

fn ratings(
    current: &Option<crate::netlist::Rating>,
    power: &Option<crate::netlist::Rating>,
) -> (Option<f64>, Option<f64>) {
    (
        current.as_ref().map(|r| r.si.get()),
        power.as_ref().map(|r| r.si.get()),
    )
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

    /// The heat of the edges the shortcut leaves out reaches the power rating's filter. On a
    /// clamped inductive load whose edges make nine tenths of the switch's heat, the filter
    /// ends within 10% of full physics'.
    #[test]
    fn edge_heat_reaches_the_power_rating() {
        use crate::session::{BUDGET, Budget, Session};
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/circuit/shortcut/pwm-miller-60v-inductive/netlist.json"
        );
        let netlist = crate::netlist::parse(&std::fs::read(path).unwrap()).unwrap();
        let power: Ref = "#q1.p".parse().unwrap();
        let end = Time::from_ps(u64::MAX);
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
        assert!((short - full).abs() <= 0.1 * full, "{short} vs {full}");
    }
}
