use std::collections::BTreeSet;

use orbe_model::Time;

use crate::netlist::{Contact, Model, NetId, Netlist, PartId, Schedule, Waveform};
use crate::package_diode::PackageDiode;

use crate::diagnostic::Diagnostic;
use crate::logic::Level;
use crate::name::{Name, Ref};

use crate::active::{self, SupplyGate};
use crate::chip;
use crate::element;
use crate::lte::{MAX_ORDER, Past};
use crate::mna::{GMIN, Layout, Probe, Solution, Solver, Stamp, System};
use crate::watch::{Levels, Watch, Watches};

pub(crate) const RELTOL: f64 = 1e-6;
pub(crate) const VNTOL: f64 = 1e-9;
pub(crate) const ABSTOL: f64 = 1e-12;

/// A netlist with its rows assigned and its chips' watches declared. Its schedules only grow,
/// and only past the furthest time a step attempt has reached.
pub(crate) struct Circuit {
    pub(crate) netlist: Netlist,
    pub(crate) layout: Layout,
    /// The netlist's chips' watches by slot, then each active chip's.
    pub(crate) watches: Watches,
    /// By active slot.
    pub(crate) actives: Vec<active::Chip>,
    /// The active slot of each chip whose outputs its supply powers, in active slot order. Gate
    /// `g`'s state follows the passive chips' in a solve's chip states, at `passives + g`.
    gates: Vec<usize>,
    /// By active slot, the index of its gate's state in a solve's chip states.
    gate_states: Vec<Option<usize>>,
    /// Every chip a netlist part builds, sorted by part, which is the order of the logic refs.
    logic: Vec<(PartId, Slot)>,
    /// Which nets something holds at a level, for the band check and the inputs that read
    /// against their guaranteed band while nothing does.
    pub(crate) drivers: crate::inputs::Drivers,
    /// Parts whose stamp reads the Newton iterate, in part order.
    nonlinear_parts: Vec<PartId>,
    /// Active slots whose device stamps a [`Draw`], or whose supply draws for the LED loads on
    /// the lines its core holds, in active slot order.
    draw_actives: Vec<usize>,
    /// No part's stamp reads the iterate, and no active chip draws through a [`Draw`] or for
    /// its held lines' LED loads, so one Newton call stamps one system.
    ///
    /// [`Draw`]: orbe_model::Draw
    pub(crate) linear: bool,
    /// Each chip's own diodes, from its ground to its supply and to its signal pins. Each is
    /// linearised at the solution itself, so it keeps no junction voltage.
    package_diodes: Vec<PackageDiode>,
}

#[derive(Clone, Copy, Debug)]
enum Slot {
    Passive(usize),
    Active(usize),
}

impl Circuit {
    /// Fails with `solver.too_large` before any system is allocated.
    pub(crate) fn new(netlist: Netlist) -> Result<Circuit, Diagnostic> {
        Circuit::with_actives(netlist, Vec::new())
    }

    /// The netlist's active chips, then `extra`, then the network when the netlist has one. Only
    /// a test passes `extra`, a script chip with no netlist kind. With the network, a chip with a
    /// radio is built with it.
    pub(crate) fn with_actives(
        netlist: Netlist,
        extra: Vec<active::Chip>,
    ) -> Result<Circuit, Diagnostic> {
        Circuit::build(netlist, extra, true)
    }

    /// The circuit with every I2C bus on its edges.
    pub(crate) fn on_edges(netlist: Netlist) -> Result<Circuit, Diagnostic> {
        Circuit::build(netlist, Vec::new(), false)
    }

    fn build(
        netlist: Netlist,
        extra: Vec<active::Chip>,
        records: bool,
    ) -> Result<Circuit, Diagnostic> {
        let mut passives = Vec::new();
        let mut actives = Vec::new();
        let radio = netlist.network().is_some();
        for (id, part) in netlist.parts() {
            if chip::passive(&part.model).is_some() {
                passives.push(id);
            } else if let Model::Chip(chip) = &part.model
                && let chip::Kind::Active(kind) = chip::kind(chip)
            {
                actives.push(active::chip(id, kind, radio, &netlist));
            }
        }
        actives.extend(extra);
        let layout = Layout::new(&netlist, passives);
        if layout.size() > crate::sparse::MAX_UNKNOWNS {
            return Err(Diagnostic::SolverTooLarge {
                at: Time::ZERO,
                unknowns: layout.size(),
                limit: crate::sparse::MAX_UNKNOWNS,
            });
        }
        crate::mcu::atmega328p::hold_spi(&netlist, &mut actives);
        crate::mcu::i2c_records::take_i2c(&netlist, &mut actives);
        if records {
            crate::mcu::i2c_records::hold_i2c(&netlist, &layout, &mut actives);
        }
        crate::mcu::espressif::tell(&netlist, &mut actives);
        let pulses = active::route::pulse_chain(&netlist, &actives);
        active::route::link_pulses(&pulses, &mut actives);
        let link = netlist.link();
        actives.extend(
            netlist
                .network()
                .map(|config| crate::air::chip(config, link)),
        );
        let mut logic: Vec<(PartId, Slot)> = layout
            .chips()
            .iter()
            .enumerate()
            .map(|(slot, &id)| (id, Slot::Passive(slot)))
            .chain(
                actives
                    .iter()
                    .enumerate()
                    .filter_map(|(k, chip)| Some((chip.part?, Slot::Active(k)))),
            )
            .collect();
        logic.sort_unstable_by_key(|&(id, _)| id);
        let nonlinear_parts: Vec<PartId> = netlist
            .parts()
            .filter_map(|(id, part)| part.model.reads_iterate().then_some(id))
            .collect();
        let draw_actives: Vec<usize> = actives
            .iter()
            .enumerate()
            .filter_map(|(k, chip)| {
                let held = chip.supply.as_ref().is_some_and(|s| !s.held.is_empty());
                (chip.draw.is_some() || held).then_some(k)
            })
            .collect();
        let linear = nonlinear_parts.is_empty() && draw_actives.is_empty();
        let passives = layout.chips().len();
        let gated: Vec<(usize, Watch)> = actives
            .iter()
            .enumerate()
            .filter_map(|(k, chip)| Some((k, active::supply_watch(chip)?)))
            .collect();
        let mut gate_states = vec![None; actives.len()];
        for (g, &(k, _)) in gated.iter().enumerate() {
            gate_states[k] = Some(passives + g);
        }
        let drivers = crate::inputs::Drivers::new(&netlist, &actives, layout.chips());
        for chip in &mut actives {
            let asked = drivers.may_float(&netlist, chip);
            chip.core.reads_asked(&asked);
        }
        let package_diodes = crate::package_diode::of(&netlist);
        let mut circuit = Circuit {
            drivers,
            netlist,
            layout,
            watches: Watches::new(Vec::new()),
            actives,
            gates: gated.iter().map(|&(k, _)| k).collect(),
            gate_states,
            logic,
            nonlinear_parts,
            draw_actives,
            linear,
            package_diodes,
        };
        let watches = circuit
            .chips()
            .map(|(id, chip)| chip::watches(chip, id, &circuit.layout))
            .chain(circuit.actives.iter().map(|chip| chip.watches.clone()))
            .chain(gated.into_iter().map(|(_, watch)| vec![watch]))
            .collect();
        circuit.watches = Watches::new(watches);
        Ok(circuit)
    }

    /// The circuit at `at`, on its `side`, with the drives `cores` hold and the chip states
    /// `chips`.
    pub(crate) fn moment<'a>(
        &'a self,
        at: Time,
        side: Side,
        cores: &'a [active::Core],
        chips: &'a [chip::State],
    ) -> crate::inputs::Moment<'a> {
        crate::inputs::Moment {
            at,
            side,
            netlist: &self.netlist,
            actives: &self.actives,
            cores,
            chips,
        }
    }

    pub(crate) fn active_watches(&self, k: usize) -> std::ops::Range<usize> {
        self.watches.of(self.layout.chips().len() + k)
    }

    pub(crate) fn logic_refs(&self) -> Vec<Ref> {
        let mut refs = Vec::new();
        for &(id, slot) in &self.logic {
            let part = &self.netlist.part(id).name;
            let signal =
                |name: &str| Ref::Logic(part.clone(), Name::new(name).expect("signal name"));
            match slot {
                Slot::Passive(slot) => {
                    let id = self.layout.chips()[slot];
                    refs.extend(
                        chip::signals(self.passive(id))
                            .iter()
                            .map(|name| signal(name)),
                    );
                }
                Slot::Active(k) => {
                    refs.extend(
                        self.actives[k]
                            .signals
                            .iter()
                            .map(|&(name, _)| signal(name)),
                    );
                }
            }
        }
        refs
    }

    pub(crate) fn logic_levels(&self, chips: &[chip::State], levels: &Levels) -> Vec<Level> {
        let mut now = Vec::new();
        for &(_, slot) in &self.logic {
            match slot {
                Slot::Passive(slot) => {
                    let id = self.layout.chips()[slot];
                    let chip = self.passive(id);
                    let watched = levels.of(self.watches.of(slot));
                    now.extend(chip::levels(chip, &chips[slot], watched));
                }
                Slot::Active(k) => {
                    let watched = levels.of(self.active_watches(k));
                    now.extend(
                        self.actives[k]
                            .signals
                            .iter()
                            .map(|&(_, watch)| Level::from_bool(watched[watch])),
                    );
                }
            }
        }
        now
    }

    /// The passive chips in slot order.
    pub(crate) fn chips(&self) -> impl Iterator<Item = (PartId, chip::Passive<'_>)> + '_ {
        self.layout.chips().iter().map(|&id| (id, self.passive(id)))
    }

    fn passive(&self, id: PartId) -> chip::Passive<'_> {
        chip::passive(&self.netlist.part(id).model).expect("a passive slot is a passive chip")
    }

    /// Every chip's state at power-on, in slot order, then each gate's, which is off.
    pub(crate) fn power_on(&self) -> Vec<chip::State> {
        self.chips()
            .map(|(_, chip)| chip::power_on(chip))
            .chain(
                self.gates
                    .iter()
                    .map(|_| chip::State::Supply(SupplyGate::OFF)),
            )
            .collect()
    }

    /// The part of each state in a solve's chip states: the passive chips', then the gated
    /// chips'.
    pub(crate) fn state_parts(&self) -> impl Iterator<Item = PartId> + '_ {
        self.layout.chips().iter().copied().chain(
            self.gates
                .iter()
                .map(|&k| self.actives[k].part.expect("a gated chip is a part")),
        )
    }

    /// Active chip `k`'s supply gate under `chips`, or `None` for a chip that has none.
    pub(crate) fn gate(&self, chips: &[chip::State], k: usize) -> Option<SupplyGate> {
        self.gate_states[k].map(|slot| gate(&chips[slot]))
    }

    /// Whether active chip `k`'s outputs are off under `chips`, because its gate is.
    pub(crate) fn released(&self, chips: &[chip::State], k: usize) -> bool {
        self.gate(chips, k).is_some_and(|gate| !gate.on)
    }

    /// Makes each gated chip that `switches` released twice at one time load its supply while
    /// off, from here on. Whether any did not before: a chip that already does cannot settle so.
    pub(crate) fn load_failed_starts(
        &self,
        chips: &mut [chip::State],
        switches: &[(usize, active::GateSwitch)],
    ) -> bool {
        let mut any = false;
        for &k in &self.gates {
            let released = |&&(slot, switch): &&(usize, active::GateSwitch)| {
                slot == k && switch == active::GateSwitch::Released
            };
            let Some(slot) = self.gate_states[k] else {
                continue;
            };
            let gate = gate(&chips[slot]);
            if self.actives[k].draw.is_some()
                && !gate.loads
                && switches.iter().filter(released).count() >= 2
            {
                chips[slot] = chip::State::Supply(SupplyGate {
                    loads: true,
                    ..gate
                });
                any = true;
            }
        }
        any
    }

    /// By active slot, the index of its gate's state in a solve's chip states.
    pub(crate) fn gate_states(&self) -> &[Option<usize>] {
        &self.gate_states
    }

    /// The active slots whose supply gate switched between `before` and `after`, paired with
    /// the transition (and the chip's watch levels on `levels` when powering up).
    pub(crate) fn switched_gates(
        &self,
        before: &[chip::State],
        after: &[chip::State],
        levels: &Levels,
    ) -> Vec<(usize, active::GateSwitch)> {
        let passives = self.layout.chips().len();
        self.gates
            .iter()
            .enumerate()
            .filter_map(|(g, &k)| {
                let slot = passives + g;
                match (gate(&before[slot]).on, gate(&after[slot]).on) {
                    (true, false) => Some((k, active::GateSwitch::Released)),
                    (false, true) => Some((
                        k,
                        active::GateSwitch::Powered(orbe_model::Levels::from_slice(
                            levels.of(self.active_watches(k)),
                        )),
                    )),
                    _ => None,
                }
            })
            .collect()
    }

    /// Every chip's next state, from the levels just before and just after `at`, or at the
    /// operating point with no `at`.
    pub(crate) fn react(
        &self,
        chips: &[chip::State],
        at: Option<Time>,
        before: &Levels,
        after: &Levels,
    ) -> Vec<chip::State> {
        let passives = self.layout.chips().len();
        let gates = passives + self.actives.len();
        self.chips()
            .zip(chips)
            .enumerate()
            .map(|(slot, ((_, chip), state))| {
                let watched = self.watches.of(slot);
                chip::react(
                    chip,
                    state,
                    at,
                    before.of(watched.clone()),
                    after.of(watched),
                )
            })
            .chain((0..self.gates.len()).map(|g| {
                let watched = self.watches.of(gates + g);
                chip::State::Supply(SupplyGate {
                    on: after.of(watched)[0],
                    ..gate(&chips[passives + g])
                })
            }))
            .collect()
    }
}

/// The supply gate a gated chip's state holds.
fn gate(state: &chip::State) -> SupplyGate {
    match *state {
        chip::State::Supply(gate) => gate,
        chip::State::Ne555(_) | chip::State::Relay(_) | chip::State::HBridge(_) => {
            unreachable!("a gated chip's state is its supply gate")
        }
    }
}

/// What varies between Newton calls on one circuit.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Conditions<'h> {
    /// Siemens to ground from every net row and each internal row that is not bare.
    pub(crate) gmin: f64,
    /// Multiplies every independent source.
    pub(crate) source_scale: f64,
    /// The time this solve is for.
    pub(crate) at: Time,
    pub(crate) history: History<'h>,
    /// Each chip's state, by slot. Only an accepted time changes it.
    pub(crate) chips: &'h [chip::State],
    /// Each active chip's core in force, by active slot.
    pub(crate) cores: &'h [active::Core],
    /// Whether [`tie`] holds each net near where the last iteration left it.
    pub(crate) damped: bool,
    /// What the solve has besides the circuit. Only [`crate::flow`] and the build of an I2C bus add
    /// any.
    pub(crate) extras: &'h [Extra],
}

/// A conductance the circuit has none of, from `a` to `b` through a chip.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Extra {
    pub(crate) part: Option<PartId>,
    pub(crate) a: NetId,
    pub(crate) b: NetId,
    pub(crate) siemens: f64,
    /// Ampere it passes from `a` to `b` at 0 V.
    pub(crate) amps: f64,
}

impl Extra {
    pub(crate) fn current(&self, x: &Solution) -> f64 {
        self.siemens * (x.voltage(self.a) - x.voltage(self.b)) + self.amps
    }
}

impl Conditions<'_> {
    pub(crate) fn side(&self) -> Side {
        match self.history {
            History::Restart { .. } => Side::After,
            History::Start | History::Leaky | History::Empty(_) | History::Step(_) => Side::Before,
        }
    }

    /// A source's netlist value in this solve, before `source_scale`.
    #[inline]
    pub(crate) fn level(&self, waveform: &Waveform) -> f64 {
        self.side().level(waveform, self.at)
    }
}

/// Which interval at a time a timed part is read on: the one that ends there or the one that
/// starts there.
#[derive(Clone, Copy)]
pub(crate) enum Side {
    Before,
    After,
}

impl Side {
    #[inline]
    pub(crate) fn level(self, waveform: &Waveform, at: Time) -> f64 {
        match self {
            Side::Before => waveform.before(at),
            Side::After => waveform.after(at),
        }
    }

    pub(crate) fn contact(self, schedule: &Schedule<Contact>, at: Time) -> Contact {
        *self.read(schedule, at)
    }

    pub(crate) fn read<T>(self, schedule: &Schedule<T>, at: Time) -> &T {
        match self {
            Side::Before => schedule.before(at),
            Side::After => schedule.after(at),
        }
    }
}

impl Conditions<'static> {
    pub(crate) const NOMINAL: Conditions<'static> = Conditions {
        gmin: GMIN,
        source_scale: 1.0,
        at: Time::ZERO,
        history: History::Start,
        chips: &[],
        cores: &[],
        damped: false,
        extras: &[],
    };
}

/// How capacitors, inductors and contacts see the past.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum History<'h> {
    /// t = 0. A capacitor with `initial` is held there, and any other is open. An inductor is a
    /// short.
    Start,
    /// [`Start`](Self::Start) with every open contact passing nothing, and
    /// [`BLEED`](crate::power_on::BLEED) across each [`Capacitor`](crate::passive::Capacitor)
    /// with no `initial`. It shows which of them only leakage charges.
    Leaky,
    /// [`Start`](Self::Start) with each of these capacitors held at 0 V.
    Empty(&'h BTreeSet<PartId>),
    /// Just after a switch edge, a source jump or a chip drive change at `at`. Every capacitor is
    /// held at its voltage in `previous`, every inductor at its current there, and every contact
    /// and source is after the changes at or before `at`. The solve is algebraic. Its capacitor
    /// currents and inductor voltages are the post-edge values the next step starts from.
    Restart { previous: &'h Solution },
    /// A time step from the last accepted solution.
    Step(Integration<'h>),
}

/// One time step's view of the past: the accepted solution it starts from, and the accepted
/// points before that which its formula reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Integration<'h> {
    pub(crate) h_ps: u64,
    /// A store's slope at the step's end is `(c[0] * x + c[1] * x0 + c[2] * x1 + ...) / h`, with
    /// `x` its state there, `x0` in `previous` and `x1` on in `before`.
    pub(crate) coefficients: [f64; MAX_ORDER + 1],
    pub(crate) previous: &'h Solution,
    /// The newest first. None for backward Euler.
    pub(crate) before: &'h [(Time, Solution)],
}

impl<'h> Integration<'h> {
    /// Backward Euler for a step of `h_ps` from `previous`.
    pub(crate) fn euler(h_ps: u64, previous: &'h Solution) -> Integration<'h> {
        Past::START.integration(Time::ZERO, previous, h_ps)
    }

    /// The step in seconds.
    pub(crate) fn h(&self) -> f64 {
        self.h_ps as f64 / 1e12
    }

    /// The companion of a store of `size`, a capacitance or an inductance, whose state is
    /// read from a solution by `state`: its slope times `size` at the step's end is
    /// `g * x + rhs`, as `(g, rhs)`. That is a capacitor's current from its voltage, and an
    /// inductor's voltage from its current.
    #[inline]
    pub(crate) fn companion(&self, size: f64, state: impl Fn(&Solution) -> f64) -> (f64, f64) {
        let [c0, c1, c2, c3, c4] = self.coefficients;
        let k = size / self.h();
        let held = match self.before {
            [] => c1 * state(self.previous),
            [(_, p1)] => c1 * state(self.previous) + c2 * state(p1),
            [(_, p1), (_, p2)] => c1 * state(self.previous) + c2 * state(p1) + c3 * state(p2),
            [(_, p1), (_, p2), (_, p3), ..] => {
                c1 * state(self.previous) + c2 * state(p1) + c3 * state(p2) + c4 * state(p3)
            }
        };
        (k * c0, k * held)
    }
}

/// All of Newton's state. A value: passed in, returned, or dropped.
#[derive(Clone, Debug)]
pub(crate) struct Iterate {
    pub(crate) solution: Solution,
    /// The limited voltage per junction slot, which the next step limits against.
    pub(crate) junctions: Vec<f64>,
}

impl Iterate {
    /// Every unknown at 0 and every junction at its element's start voltage.
    pub(crate) fn initial(circuit: &Circuit) -> Iterate {
        let layout = &circuit.layout;
        let mut junctions = vec![0.0; layout.junctions()];
        for (id, part) in circuit.netlist.parts() {
            part.model
                .initial(&mut junctions[layout.junction_slots(id)]);
        }
        Iterate {
            solution: Solution::zeros(layout.size()),
            junctions,
        }
    }
}

/// Where a solve starts.
enum Start {
    /// A solution of the circuit, or a guess at one.
    Solved(Iterate),
    /// Where the last points of a run lead.
    Predicted(Iterate),
}

#[derive(Clone, Debug)]
pub(crate) struct Converged {
    pub(crate) iterate: Iterate,
    pub(crate) iterations: u32,
    /// How far each unknown moved on the last iteration, which is how closely the solve has
    /// settled it. 0 on a linear circuit, which one solve settles exactly.
    pub(crate) moved: Vec<f64>,
}

#[derive(Debug)]
pub(crate) enum Failure {
    /// No pivot for the unknown at `row`: every entry left in its column is zero, or within
    /// the rounding of the sums that made it. No change of conditions fixes it.
    Singular {
        row: usize,
    },
    /// A stamped value, a factor or the solution overflowed, at `row`. The circuit's values are
    /// past what a double holds, and no change of conditions fixes that either.
    NonFinite {
        row: usize,
    },
    Stalled(Stall),
}

#[derive(Debug)]
pub(crate) struct Stall {
    pub(crate) iterations: u32,
    pub(crate) offender: Offender,
}

/// What failed worst in the last iteration of a stalled call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Offender {
    /// Limited, or its current check failed.
    Junction(PartId),
    /// Moved more than its tolerance.
    Row(usize),
}

impl Offender {
    pub(crate) fn describe(self, circuit: &Circuit) -> Ref {
        match self {
            Offender::Junction(part) => Ref::Part(circuit.netlist.part(part).name.clone()),
            Offender::Row(row) => circuit.layout.describe(&circuit.netlist, row),
        }
    }
}

/// Newton with junction limiting, at most `budget` solves, each on `solver`. On a linear
/// circuit the solver's memo answers a system it kept.
///
/// Converged means four checks pass in one iteration: no unknown moved more
/// than its tolerance, every junction's current check passed, no junction
/// was limited, and every chip's own diode held. A capacitor's current is not one of those
/// unknowns, as `worst_row` says. The last solve of the budget also takes an answer that only
/// rounding still moves.
///
/// On a linear circuit, or on a step whose every nonlinear device's linearisation point stayed
/// within Newton's tolerance and passed its device-equation check, the second iteration would
/// stamp the first one's system and reproduce its solution within tolerance, so the call returns
/// after one solve with that iteration's count.
pub(crate) fn newton(
    circuit: &Circuit,
    solver: &mut Solver,
    conditions: &Conditions,
    start: Iterate,
    budget: u32,
) -> Result<Converged, Failure> {
    crate::profile::timed(crate::profile::Part::Solve, || {
        solve(circuit, solver, conditions, Start::Solved(start), budget)
    })
}

/// [`newton`] from `ahead`, where the last points of a run lead, with `last` the last of them,
/// whose junction voltages the first ones are limited against.
///
/// How far the first solve moves `ahead` is the prediction's error and says nothing about the
/// solve's. So that solve counts only when every device's linearisation point stayed where it
/// was, or its laws hold at the solution to [`SETTLED`] of their tolerance and no unknown moved
/// more than [`SETTLED_MOVE`] times its own.
pub(crate) fn newton_from_prediction(
    circuit: &Circuit,
    solver: &mut Solver,
    conditions: &Conditions,
    ahead: Solution,
    last: &Iterate,
    budget: u32,
) -> Result<Converged, Failure> {
    crate::profile::timed(crate::profile::Part::Solve, || {
        let start = linearised_at(circuit, conditions, ahead, &last.junctions);
        solve(circuit, solver, conditions, Start::Predicted(start), budget)
    })
}

/// [`newton`] and [`newton_from_prediction`], untimed.
fn solve(
    circuit: &Circuit,
    solver: &mut Solver,
    conditions: &Conditions,
    start: Start,
    budget: u32,
) -> Result<Converged, Failure> {
    let layout = &circuit.layout;
    let (mut iterate, predicted) = match start {
        Start::Solved(iterate) => (iterate, false),
        Start::Predicted(iterate) => (iterate, true),
    };
    let mut offender = None;
    // The junction voltages of the iterate before last, whose space the next ones reuse.
    let mut spare = Vec::new();
    for iteration in 1..=budget {
        let system = solver.reset(layout, conditions.gmin);
        stamp(circuit, system, conditions, &iterate);
        let tie = if conditions.damped {
            tie(iteration, budget)
        } else {
            0.0
        };
        if tie > 0.0 {
            system.anchor(layout, tie, &iterate.solution);
        }
        // A linear circuit's systems repeat whenever its sources, contacts, drives, step and
        // held voltages do. With a junction they seldom repeat, and a miss copies the system.
        let solution = solver
            .solve(circuit.linear)
            .map_err(|failure| match failure {
                crate::sparse::Failure::Singular { col } => Failure::Singular { row: col },
                crate::sparse::Failure::NonFinite { col } => Failure::NonFinite { row: col },
            })?;

        let mut junctions: Vec<f64> = std::mem::take(&mut spare);
        junctions.clear();
        junctions.resize(layout.junctions(), 0.0);
        let mut worst_junction: Option<(f64, PartId)> = None;
        // On the first solve from a prediction a part's laws may settle it where its
        // linearisation does not. `by_law` is that some part needed its laws.
        let first_predicted = predicted && iteration == 1;
        let mut parts_settled = true;
        let mut by_law = false;
        for &id in &circuit.nonlinear_parts {
            let part = circuit.netlist.part(id);
            let slots = layout.junction_slots(id);
            let probe = Probe {
                layout,
                part: id,
                x: &solution,
                chips: conditions.chips,
            };
            let update = part.model.update(
                &probe,
                conditions.at,
                conditions.side(),
                &iterate.junctions[slots.clone()],
                &mut junctions[slots.clone()],
            );
            if first_predicted && parts_settled {
                let prior = Probe {
                    x: &iterate.solution,
                    ..probe
                };
                let stamps = part.model.stamp_settled(
                    &prior,
                    &probe,
                    &iterate.junctions[slots.clone()],
                    &junctions[slots],
                );
                by_law |= !stamps;
                parts_settled = stamps || update.settled;
            }
            let score = if update.limited {
                f64::INFINITY
            } else {
                update.mismatch
            };
            if score > 1.0 && worst_junction.is_none_or(|(worst, _)| score > worst) {
                worst_junction = Some((score, id));
            }
        }
        let (worst_row, row_ratio) = worst_row(layout, iterate.solution.components(), &solution);
        let before = std::mem::replace(
            &mut iterate,
            Iterate {
                solution,
                junctions,
            },
        );
        let diodes_settled = (circuit.package_diodes.iter())
            .all(|diode| diode.settled(&before.solution, &iterate.solution));
        let settled = tie == 0.0
            && worst_junction.is_none()
            && (row_ratio > 1.0 || first_predicted)
            && (row_ratio <= SETTLED_MOVE || !by_law)
            && iteration < budget
            && diodes_settled
            && match first_predicted {
                true => parts_settled,
                false => stamps_settled(circuit, conditions, &before, &iterate),
            }
            && draws_settled(circuit, conditions, &before.solution, &iterate.solution);
        offender = Some(match worst_junction {
            Some((_, part)) => Offender::Junction(part),
            None if tie > 0.0 => Offender::Row(worst_row),
            None if diodes_settled
                && !first_predicted
                && (row_ratio <= 1.0
                    || iteration == budget
                        && only_rounding(circuit, solver, conditions, &before, &iterate)) =>
            {
                let moved = match circuit.linear {
                    true => vec![0.0; layout.size()],
                    false => (before.solution.components().iter())
                        .zip(iterate.solution.components())
                        .map(|(before, after)| (after - before).abs())
                        .collect(),
                };
                return Ok(Converged {
                    iterate,
                    iterations: iteration,
                    moved,
                });
            }
            None if settled => {
                #[cfg(debug_assertions)]
                if !circuit.linear {
                    debug_check_settled(circuit, solver, conditions, &iterate);
                }
                return Ok(Converged {
                    iterate,
                    iterations: iteration + 1,
                    moved: vec![0.0; layout.size()],
                });
            }
            None => Offender::Row(worst_row),
        });
        spare = before.junctions;
    }
    Err(Failure::Stalled(Stall {
        iterations: budget,
        offender: offender.expect("budget is at least one iteration"),
    }))
}

/// The conductance that ties each net to where the last iteration left it, on `iteration` of a
/// damped solve's `budget`: from 1e-2 S down ten decades, then none for the last three tenths.
///
/// A law that is flat on both sides of a narrow rise, such as a part's supply current as it
/// powers on, sends a full step past the rise from either side. Behind an open switch or on an
/// open input nothing else holds the net, so full steps swing over the rise for ever. Tied, a net
/// moves the way it would charging a capacitor, in ever longer steps, and comes to rest on it. An
/// answer counts only once the tie is gone, so it passes the same checks as any other.
fn tie(iteration: u32, budget: u32) -> f64 {
    let done = f64::from(iteration - 1) / (0.7 * f64::from(budget));
    if done < 1.0 {
        1e-2 * libm::exp10(-10.0 * done)
    } else {
        0.0
    }
}

/// Tight "stamp unchanged" tolerances for skipping the confirmation solve. Tighter than
/// `RELTOL`/`VNTOL`/`ABSTOL` so an actively moving exponential junction (e.g. a BJT moving by
/// 0.5 mV on an oscillator edge) still runs its confirmation solve, while a device whose bias
/// did not move (quadratic error below `1e-13`) skips it.
const STAMP_RELTOL: f64 = 1e-8;
const STAMP_VNTOL: f64 = 1e-11;
const STAMP_ABSTOL: f64 = 1e-15;

/// The share of its tolerance a device equation may be off by on the first solve from a
/// prediction for that solve to stand: `STAMP_RELTOL` of a current.
pub(crate) const SETTLED: f64 = 1e-2;

/// How many times its tolerance an unknown may move on such a solve. What is left of Newton's
/// error is the square of the move over twice a junction's `n * VT`, so 50 uV at 5 V leaves
/// 0.05 uV, a hundredth of the tolerance. It guards a net that so little current holds that a
/// device's own check passes it anywhere.
const SETTLED_MOVE: f64 = 10.0;

#[inline]
pub(crate) fn voltage_settled(old: f64, new: f64) -> bool {
    (new - old).abs() <= STAMP_RELTOL * old.abs().max(new.abs()) + STAMP_VNTOL
}

#[inline]
pub(crate) fn current_settled(old: f64, new: f64) -> bool {
    (new - old).abs() <= STAMP_RELTOL * old.abs().max(new.abs()) + STAMP_ABSTOL
}

/// Whether every nonlinear part's linearisation inputs stayed settled from `before` to `after`,
/// after every part's [`update`](crate::netlist::Model::update) already passed.
fn stamps_settled(
    circuit: &Circuit,
    conditions: &Conditions,
    before: &Iterate,
    after: &Iterate,
) -> bool {
    circuit.nonlinear_parts.iter().all(|&id| {
        let slots = circuit.layout.junction_slots(id);
        let probe = |x| Probe {
            layout: &circuit.layout,
            part: id,
            x,
            chips: conditions.chips,
        };
        circuit.netlist.part(id).model.stamp_settled(
            &probe(&before.solution),
            &probe(&after.solution),
            &before.junctions[slots.clone()],
            &after.junctions[slots],
        )
    })
}

/// Whether every active chip's [`Draw`](active::Draw) stayed settled from `before` to `after`.
fn draws_settled(
    circuit: &Circuit,
    conditions: &Conditions,
    before: &Solution,
    after: &Solution,
) -> bool {
    circuit.draw_actives.iter().all(|&k| {
        active::draw_settled(
            &circuit.actives[k],
            &conditions.cores[k],
            circuit.gate(conditions.chips, k),
            before,
            after,
        )
    })
}

/// `solution` as an iterate, each junction at its voltage there, limited against `last`.
fn linearised_at(
    circuit: &Circuit,
    conditions: &Conditions,
    solution: Solution,
    last: &[f64],
) -> Iterate {
    let layout = &circuit.layout;
    let mut junctions = vec![0.0; layout.junctions()];
    for &id in &circuit.nonlinear_parts {
        let slots = layout.junction_slots(id);
        if slots.is_empty() {
            continue;
        }
        let probe = Probe {
            layout,
            part: id,
            x: &solution,
            chips: conditions.chips,
        };
        let model = &circuit.netlist.part(id).model;
        model.linearise(&probe, &last[slots.clone()], &mut junctions[slots.clone()]);
        #[cfg(debug_assertions)]
        {
            let mut exact = vec![0.0; slots.len()];
            let _ = model.update(
                &probe,
                conditions.at,
                conditions.side(),
                &last[slots.clone()],
                &mut exact,
            );
            for (&fast, &want) in junctions[slots].iter().zip(&exact) {
                assert_eq!(
                    fast.to_bits(),
                    want.to_bits(),
                    "linearise must match update's junctions"
                );
            }
        }
    }
    Iterate {
        solution,
        junctions,
    }
}

/// Confirms in debug builds that the skipped confirmation solve would have converged immediately
/// with every nonlinear device equation and every unknown within tolerance.
#[cfg(debug_assertions)]
pub(crate) fn debug_check_settled(
    circuit: &Circuit,
    solver: &Solver,
    conditions: &Conditions,
    settled: &Iterate,
) {
    #[cfg(test)]
    let saved_solves = crate::mna::SOLVES.with(std::cell::Cell::get);
    let mut check = solver.scratch();
    let layout = &circuit.layout;
    let system = check.reset(layout, conditions.gmin);
    stamp(circuit, system, conditions, settled);
    let solution = check
        .solve(false)
        .expect("debug check: settled linear step must solve cleanly");
    #[cfg(test)]
    crate::mna::SOLVES.with(|solves| solves.set(saved_solves));
    let mut next_junctions = vec![0.0; layout.junctions()];
    for &id in &circuit.nonlinear_parts {
        let part = circuit.netlist.part(id);
        let slots = layout.junction_slots(id);
        let probe = Probe {
            layout,
            part: id,
            x: &solution,
            chips: conditions.chips,
        };
        let update = part.model.update(
            &probe,
            conditions.at,
            conditions.side(),
            &settled.junctions[slots.clone()],
            &mut next_junctions[slots],
        );
        assert!(
            !update.limited && update.mismatch <= 1.0,
            "debug check: skipped Newton iteration had mismatch {update:?} on {:?}",
            part.name
        );
    }
    let old = settled.solution.components();
    let over: Vec<(usize, f64)> = row_ratios(layout, old, &solution)
        .filter(|&(_, ratio)| ratio > 1.0)
        .collect();
    if over.is_empty() {
        return;
    }
    let rounded = rounded(circuit, solver, conditions, settled, &solution);
    for (row, ratio) in over {
        assert!(
            rounded[row],
            "debug check: skipped Newton iteration moved {} by ratio {ratio}",
            layout.describe(&circuit.netlist, row)
        );
    }
}

/// Whether each unknown that moved more than its tolerance from `before` to `after` did so by
/// rounding alone, as next to a MOSFET whose gate a coil kicks hundreds of volts past its source.
fn only_rounding(
    circuit: &Circuit,
    solver: &Solver,
    conditions: &Conditions,
    before: &Iterate,
    after: &Iterate,
) -> bool {
    let rounded = rounded(circuit, solver, conditions, before, &after.solution);
    row_ratios(
        &circuit.layout,
        before.solution.components(),
        &after.solution,
    )
    .all(|(row, ratio)| ratio <= 1.0 || rounded[row])
}

/// Whether rounding alone can move each unknown from `settled` to `solution`, the next solve.
///
/// A double holds each current that meets at a net to 1 part in 2^53 of its size, and a solve
/// rounds each row at most once for each unknown it eliminates. So a net may be left with that
/// much current that belongs nowhere, and an unknown may move as far as that much into every net
/// at once moves it. On a net a circuit holds that is far below a tolerance. Two boards that
/// share no ground hold each other through leakage alone, and there the last digit of the
/// currents inside one board moves all of it by microvolts, which no iteration settles closer.
///
/// Such a board moves as one. So the move may push no more through what meets at a net than a
/// tolerance at each of its ends does, and a net that is wrong inside its board pushes more.
fn rounded(
    circuit: &Circuit,
    solver: &Solver,
    conditions: &Conditions,
    settled: &Iterate,
    solution: &Solution,
) -> Vec<bool> {
    let layout = &circuit.layout;
    let old = settled.solution.components();
    let mut check = solver.scratch();
    let system = check.reset(layout, conditions.gmin);
    stamp(circuit, system, conditions, settled);

    let moved: Vec<f64> = (old.iter().zip(solution.components()))
        .map(|(old, new)| new - old)
        .collect();
    // A capacitor's current has no tolerance, so it may move as it did.
    let tolerances: Vec<f64> = (old.iter().zip(&moved).zip(layout.floors()))
        .map(|((old, moved), floor)| floor.map_or(moved.abs(), |floor| RELTOL * old.abs() + floor))
        .collect();
    let share = layout.size() as f64 * (f64::EPSILON / 2.0);
    let left: Vec<f64> = (system.summed(layout, old).into_iter())
        .map(|size| size * share)
        .collect();
    let pushed = system.terms(&moved);
    let allowed = system.terms(&tolerances);

    system.set_rhs(left.clone());
    #[cfg(test)]
    let saved_solves = crate::mna::SOLVES.with(std::cell::Cell::get);
    let reach = check.solve(false);
    #[cfg(test)]
    crate::mna::SOLVES.with(|solves| solves.set(saved_solves));
    let Ok(reach) = reach else {
        return vec![false; layout.size()];
    };
    (0..layout.size())
        .map(|row| {
            moved[row].abs() <= reach.get(row).abs()
                && pushed[row].0.abs() <= allowed[row].1 + left[row]
        })
        .collect()
}

/// Stamps every part and every active chip into `system`, linearised at `iterate`.
// Always, as `active::stamp` says.
#[inline(always)]
pub(crate) fn stamp(
    circuit: &Circuit,
    system: &mut System,
    conditions: &Conditions,
    iterate: &Iterate,
) {
    stamp_parts(circuit, system, conditions, iterate);
    for diode in &circuit.package_diodes {
        diode.stamp(system, &iterate.solution);
    }
    for extra in conditions.extras {
        system.conductance(extra.a, extra.b, extra.siemens);
        system.current(extra.a, extra.b, extra.amps);
    }
    for (k, chip) in circuit.actives.iter().enumerate() {
        active::stamp(
            chip,
            &conditions.cores[k],
            circuit.gate(conditions.chips, k),
            system,
            &iterate.solution,
            conditions.source_scale,
            conditions.at,
        );
    }
}

/// Stamps every netlist part into `system`, linearised at `iterate`.
fn stamp_parts(circuit: &Circuit, system: &mut System, conditions: &Conditions, iterate: &Iterate) {
    for (id, part) in circuit.netlist.parts() {
        element::Device::stamp(
            &part.model,
            &mut Stamp::new(system, &circuit.layout, id, iterate, conditions),
        );
    }
}

/// The row whose step is largest against its tolerance, and that ratio. Every capacitor's
/// current is left out. Each solve gives it as the voltage across the capacitor times a fixed
/// conductance, `C / h` on a step and C / 1 fs on a hold, so it has settled once the voltages
/// at its ends have. Its own 1 pA floor would need them to agree to `1e-12 * h / C` V, 1e-19 V
/// for 10 uF at 1 ps, far below one ulp of a volt.
fn worst_row(layout: &Layout, old: &[f64], new: &Solution) -> (usize, f64) {
    let mut worst = (0, 0.0);
    for (row, ratio) in row_ratios(layout, old, new) {
        if ratio > worst.1 {
            worst = (row, ratio);
        }
    }
    worst
}

/// Each row with a tolerance, and how far `new` moved it from `old` over that tolerance.
#[inline]
fn row_ratios<'r>(
    layout: &'r Layout,
    old: &'r [f64],
    new: &'r Solution,
) -> impl Iterator<Item = (usize, f64)> + 'r {
    let rows = old.iter().zip(new.components()).zip(layout.floors());
    rows.enumerate()
        .filter_map(|(row, ((&before, &after), &floor))| {
            let tolerance = RELTOL * before.abs().max(after.abs()) + floor?;
            Some((row, (after - before).abs() / tolerance))
        })
}
