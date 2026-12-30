//! Landings that need no solve. A sketch that asks a part questions without a pause moves a chip
//! select, sends a byte or two and moves it back, over and over, and each time the circuit goes
//! back to a state it was in just before. A state is what every core drives, every level read and
//! what every capacitor and inductor holds. While the solver finds the same solution each time a
//! state comes back, a stop that brings one back lands on that solution. It goes to every core,
//! rating, check, trace and log as a solved one does, at its own time.
//!
//! It keeps out by itself. A state is known only once its solution stood still from its start to
//! its end, for [`STEADY_PS`] of returns, and it is solved again at least every step limit. So a
//! line that rises slowly, a supply that moves, or a part that times itself is solved at every
//! stop. A stop that samples, a frame on the air, a source's or a contact's edge, and an input
//! from outside land as they always do.
//!
//! What is known depends only on the landings and their order, so a session advanced in any chunks
//! lands as one advanced at once.

use orbe_model::Time;

use crate::active::{Checks, Image};
use crate::chip;
use crate::finite::Finite;
use crate::flow;
use crate::logic::Level;
use crate::lte::{self, Past};
use crate::newton::{Circuit, Conditions, Converged, History, Iterate};
use crate::ratings::{Picked, Reads, StepRows};
use crate::session::{Accepted, End, Landing, Limit, Session, State, trapezoid};
use crate::step::Plan;
use crate::watch::Levels;

/// How far a state's solution may move from one return to the next, or from its start to its end:
/// volts on a net, amperes in an inductor. A thousandth of the ADC bar in `docs/engine/bars.md`.
const STILL: f64 = 5e-9;

/// How long a state's solution stood still over its returns before a stop lands on it. What a
/// capacitor or an inductor holds moves no faster than [`STILL`] in this time, so it is within ten
/// times that at the step limit, however long each return lasts.
const STEADY_PS: u64 = 1_000_000_000;

/// The least such a move counts, for the last digits of two solves.
const LAST_DIGITS: f64 = 1e-12;

/// The states kept. A run that meets more forgets them and learns again.
const KEPT: usize = 16;

/// The longest gap between two stops of one run of traffic. A chip whose supply draws for the
/// lines it holds as records draws one mean share through such a run, and is solved anew where the
/// run ends.
const GAP_PS: u64 = 200_000_000;

/// How long a run of traffic lasts, and how many times it moves a pin, before its mean share holds.
const RUN_PS: u64 = 1_000_000_000;
const RUN_TURNS: u32 = 8;

/// How far the mean share of a run may move before a new one holds.
const SHARE_MOVE: f64 = 5e-3;

/// A state of the circuit and the solution it settles on.
struct Known {
    images: Vec<Image>,
    /// The same as the restarts' predictor keys them.
    key: Vec<u64>,
    chips: Vec<chip::State>,
    levels: Levels,
    logic: Vec<Level>,
    /// The solution where the state last ended, and its row.
    iterate: Iterate,
    row: Vec<Finite>,
    /// The step the solver planned when it last left the state.
    plan: Plan,
    /// From when to when it was solved with no move.
    since: Time,
    solved: Option<Time>,
    checks: Checks,
    /// What each rating reads on it.
    reads: Option<Reads>,
    /// What a [`flow::Flow`] reads on it, until another is followed.
    followed: Option<Vec<f64>>,
}

/// A run of traffic of a chip whose supply draws for lines it holds as records.
struct Traffic {
    slot: usize,
    /// Its start or the last look at its mean, and its last stop.
    from: Time,
    last: Time,
    /// The shares over that time, times ps.
    sum: [f64; 2],
    turns: u32,
    /// The mean share its supply draws, while one holds.
    held: Option<[f64; 2]>,
}

pub(crate) struct Repeats {
    known: Vec<Known>,
    /// The one the last accepted step left the circuit in.
    now: Option<usize>,
    /// When that state began, and the solution there when it was solved.
    since: Time,
    began: Option<Iterate>,
    /// Whether it began on the solution known of it, and not on the way there.
    settled: bool,
    traffic: Vec<Traffic>,
    /// The ratings to sample in the states whose readings are known, or `None` before it is worked
    /// out.
    picked: Option<Picked>,
    /// How far the cores have run from the accepted step, with no stop on the way.
    pub(crate) stop: Option<Time>,
    /// The last accepted step was one of these.
    pub(crate) landed: bool,
    /// Whether a test turned these landings off.
    #[cfg(test)]
    pub(crate) off: bool,
    /// How many stops landed so.
    #[cfg(test)]
    pub(crate) count: u64,
}

/// Where [`Session::repeat`] stopped.
pub(crate) enum Repeated {
    /// At the accepted step, with the landing after it, which is past the call's target.
    Next(Accepted, Landing),
    /// At the accepted step, and the step after it is solved.
    Solve(Accepted),
    Ended(Box<State>),
}

/// A step over which nothing moves.
struct Standing<'a> {
    from: Time,
    row: &'a [Finite],
}

impl StepRows for Standing<'_> {
    fn start(&self) -> Time {
        self.from
    }

    fn start_row(&self) -> &[Finite] {
        self.row
    }

    fn row(&mut self, _at: Time) -> Option<&[Finite]> {
        Some(self.row)
    }
}

impl Repeats {
    pub(crate) fn new(holders: Vec<usize>) -> Repeats {
        let traffic = |slot| Traffic {
            slot,
            from: Time::ZERO,
            last: Time::ZERO,
            sum: [0.0; 2],
            turns: 0,
            held: None,
        };
        Repeats {
            known: Vec::new(),
            now: None,
            since: Time::ZERO,
            began: None,
            settled: false,
            traffic: holders.into_iter().map(traffic).collect(),
            picked: None,
            stop: None,
            landed: false,
            #[cfg(test)]
            off: false,
            #[cfg(test)]
            count: 0,
        }
    }

    /// The circuit changed from outside, or by its own clock.
    pub(crate) fn forget(&mut self) {
        self.known.clear();
        (self.now, self.began, self.stop) = (None, None, None);
    }

    /// Drops what a [`flow::Flow`] read.
    pub(crate) fn unfollow(&mut self) {
        self.known
            .iter_mut()
            .for_each(|known| known.followed = None);
    }

    /// When a run of traffic whose mean share holds is over, if no stop comes.
    pub(crate) fn run_ends(&self) -> Option<Time> {
        (self.traffic.iter())
            .filter(|traffic| traffic.held.is_some())
            .map(|traffic| Time::from_ps(traffic.last.as_ps() + GAP_PS))
            .min()
    }

    /// Whether a stop at `at` may land on the solution of state `k`.
    fn knows(&self, k: usize, at: Time, max_step: u64) -> bool {
        let known = &self.known[k];
        known.solved.is_some_and(|solved| {
            solved.as_ps() - known.since.as_ps() >= STEADY_PS
                && at.as_ps() - solved.as_ps() <= max_step
        })
    }
}

/// The furthest a net's voltage or an inductor's current is apart in `a` and `b`.
fn apart(circuit: &Circuit, stores: &lte::Stores, a: &Iterate, b: &Iterate) -> f64 {
    let nets = circuit.layout.net_rows();
    let (x, y) = (a.solution.components(), b.solution.components());
    let volts = x[..nets].iter().zip(&y[..nets]);
    volts
        .map(|(x, y)| (x - y).abs())
        .fold(stores.apart(&a.solution, &b.solution), f64::max)
}

impl Session {
    /// Adds what each chip with traffic held since its last stop, before the landing at `at`.
    pub(crate) fn tally_traffic(&mut self, at: Time) {
        for traffic in &mut self.repeats.traffic {
            if at.as_ps() - traffic.last.as_ps() > GAP_PS {
                (traffic.from, traffic.last) = (at, at);
                (traffic.sum, traffic.turns) = ([0.0; 2], 0);
            }
            let since = self.actives.held_since(traffic.slot, traffic.last, at);
            if let Some((shares, turns)) = since {
                let ps = (at.as_ps() - traffic.last.as_ps()) as f64;
                for (sum, share) in traffic.sum.iter_mut().zip(shares) {
                    *sum += share * ps;
                }
                traffic.turns += u32::from(turns);
                traffic.last = at;
            }
        }
    }

    /// After the landing at `at`, holds the mean share of each run of traffic, or lets it go where
    /// the run ended. Returns whether that changes what a supply draws.
    pub(crate) fn hold_traffic(&mut self, at: Time) -> bool {
        let mut changed = false;
        if self.repeats.is_off() {
            return false;
        }
        for traffic in &mut self.repeats.traffic {
            let ps = traffic.last.as_ps() - traffic.from.as_ps();
            let over = at.as_ps() - traffic.last.as_ps() >= GAP_PS;
            if traffic.held.is_some() && over {
                traffic.held = None;
                changed |= self.actives.settle(&self.circuit, traffic.slot, at);
                continue;
            }
            let due = match traffic.held {
                None => ps >= RUN_PS && traffic.turns >= RUN_TURNS,
                Some(_) => ps >= self.transient.max_step.max(RUN_PS),
            };
            if !due || traffic.last != at {
                continue;
            }
            let mean = traffic.sum.map(|sum| sum / ps as f64);
            let near = |held: [f64; 2]| {
                (held.iter().zip(mean)).all(|(held, mean)| (held - mean).abs() <= SHARE_MOVE)
            };
            if !traffic.held.is_some_and(near) {
                traffic.held = Some(mean);
                changed |= self.actives.hold(traffic.slot, at, mean);
            }
            (traffic.from, traffic.sum, traffic.turns) = (at, [0.0; 2], 0);
        }
        changed
    }

    /// The state in force ends at `at` on `end`, whose row is `row`, solved with `plan`.
    pub(crate) fn state_ends(&mut self, at: Time, end: &Iterate, row: &[Finite], plan: Plan) {
        let repeats = &mut self.repeats;
        let Some(k) = repeats.now.take() else {
            return;
        };
        let known = &mut repeats.known[k];
        let still = |from: &Iterate| apart(&self.circuit, &self.stores, from, end) <= STILL;
        let same = known.solved.is_some() && still(&known.iterate);
        let began = repeats.began.take();
        let start = began.as_ref().unwrap_or(&known.iterate);
        let share = (at.as_ps() - repeats.since.as_ps()) as f64 / STEADY_PS as f64;
        let stood = still(start)
            && self.stores.apart(&start.solution, &end.solution)
                <= (STILL * share).max(LAST_DIGITS);
        if !same || !stood {
            known.iterate.clone_from(end);
            known.row.clear();
            known.row.extend_from_slice(row);
            (known.since, known.followed) = (at, None);
            known.reads = None;
            known.checks.clear();
        }
        known.plan = plan;
        known.solved = stood.then_some(at);
    }

    /// The restart at `next` begins a state.
    pub(crate) fn state_begins(&mut self, next: &Accepted) {
        if self.repeats.is_off() {
            return;
        }
        let images = self.actives.images();
        let known = &mut self.repeats.known;
        let k = known.iter().position(|known| {
            known.images == images && known.levels == next.levels && known.chips == next.chips
        });
        let k = k.unwrap_or_else(|| {
            if known.len() == KEPT {
                known.clear();
            }
            known.push(Known {
                images,
                key: self.predictor.image().to_vec(),
                chips: next.chips.clone(),
                levels: next.levels.clone(),
                logic: self.circuit.logic_levels(&next.chips, &next.levels),
                iterate: next.iterate.clone(),
                row: next.row.clone(),
                plan: self.plan,
                since: next.at,
                solved: None,
                checks: Vec::new(),
                reads: None,
                followed: None,
            });
            known.len() - 1
        });
        let there = &self.repeats.known[k];
        self.repeats.settled =
            apart(&self.circuit, &self.stores, &next.iterate, &there.iterate) <= STILL;
        self.repeats.began = Some(next.iterate.clone());
        (self.repeats.now, self.repeats.since) = (Some(k), next.at);
    }

    /// Lands every stop up to `to` that brings back a known state, from `accepted`.
    pub(crate) fn repeat(&mut self, mut accepted: Accepted, to: Time) -> Repeated {
        let max_step = self.transient.max_step;
        while let Some(k) = self.repeats.now
            && self.repeats.settled
            && self.repeats.knows(k, accepted.at, max_step)
            && self.stats.landings < self.budget.steps
        {
            let from = accepted.at;
            if (self.actives.ramp_end_after(&self.circuit, from)).is_some() {
                break;
            }
            let bound = Time::from_ps(from.as_ps() + max_step).min(self.bound(&accepted));
            let limit = self.repeats.stop.map_or(bound, |stop| stop.min(bound));
            // No core runs past the first stop, so one that stops there costs no run again.
            let at = self.actives.near_horizon(
                &self.circuit,
                from,
                limit,
                accepted.reach,
                max_step,
                Some(to),
            );
            self.repeats.stop = Some(at);
            if at == bound || !self.actives.stops_plainly(at) {
                break;
            }
            if at > to || at == to && self.declared.contains_key(&to) {
                let landing = self.standing(k, &accepted, at);
                return Repeated::Next(accepted, landing);
            }
            match self.land_known(accepted, at, k) {
                Ok(next) => accepted = next,
                Err(ended) => return Repeated::Ended(ended),
            }
        }
        if std::mem::take(&mut self.repeats.landed)
            && let Some(k) = self.repeats.now
        {
            self.predictor.moved(&self.repeats.known[k].key);
        }
        Repeated::Solve(accepted)
    }

    /// The landing at `at` with state `k` in force up to it, for a reader before it.
    fn standing(&self, k: usize, accepted: &Accepted, at: Time) -> Landing {
        let known = &self.repeats.known[k];
        Landing {
            h: at.as_ps() - accepted.at.as_ps(),
            at,
            converged: Converged {
                iterate: known.iterate.clone(),
                iterations: 0,
                moved: vec![0.0; known.iterate.solution.components().len()],
            },
            levels: known.levels.clone(),
            cut: false,
            error: lte::Error {
                ratio: 0.0,
                worst: None,
                order: 1,
            },
            row: known.row.clone(),
            plan: self.plan,
            reach: accepted.reach.max(at),
            euler: false,
            limit: Limit::Chip,
            estimated: false,
            repeats: true,
        }
    }

    /// Works out which ratings the known states move, once state `k`, now in force, is read.
    fn pick_ratings(&mut self, at: Time, k: usize) {
        let repeats = &mut self.repeats;
        let known = &mut repeats.known[k];
        if known.reads.is_none() {
            let cores = self.actives.cores();
            known.reads = Some(self.ratings.reads(at, &known.row, cores, &known.chips));
            repeats.picked = None;
        }
        if repeats.picked.is_none() {
            let reads = repeats
                .known
                .iter()
                .filter_map(|known| known.reads.as_ref());
            let reads: Vec<&Reads> = reads.collect();
            repeats.picked = Some(Picked::of(&self.ratings, &reads));
        }
    }

    /// The known state that state `k` turned into at `at`, where the cores have landed.
    fn turned(&self, at: Time, k: usize) -> Option<usize> {
        let (circuit, known) = (&self.circuit, &self.repeats.known);
        let now = &known[k];
        let then = (known.iter())
            .position(|then| now.chips == then.chips && self.actives.show(&then.images))?;
        // A chip may answer the edge itself, such as a latch it clocks.
        let react = circuit.react(&now.chips, Some(at), &now.levels, &known[then].levels);
        // A supply that ramps draws more or less from step to step.
        let ramps = self.actives.ramp_end_after(circuit, at).is_some();
        // An edge leaves each capacitor's voltage and each inductor's current as they are.
        let (x, then_x) = (&now.iterate.solution, &known[then].iterate.solution);
        let stores = self.stores.apart(x, then_x) <= STILL;
        // A core that holds a value read from its samples keeps it on the state's solution.
        let holds = self.actives.margin(circuit, then_x) > 0.0;
        let knows = self.repeats.knows(then, at, self.transient.max_step);
        (react == now.chips && !ramps && stores && holds && knows).then_some(then)
    }

    /// [`Session::accept`] of the stop at `at` that ends state `k`. Where that begins no state it
    /// knows, the restart there is solved.
    fn land_known(
        &mut self,
        mut accepted: Accepted,
        at: Time,
        k: usize,
    ) -> Result<Accepted, Box<State>> {
        let from = accepted.at;
        self.tally_traffic(at);
        self.pick_ratings(at, k);
        let circuit = &self.circuit;
        let mut checks = std::mem::take(&mut self.repeats.known[k].checks);
        let known = &self.repeats.known[k];
        if let Some(record) = &mut self.record
            && let Err(fault) = record.stood(from, at, &known.row)
        {
            return Err(Box::new(self.ended(from, accepted.row, End::Fault(fault))));
        }
        let mut rows = Standing {
            from,
            row: &known.row,
        };
        crate::profile::timed(crate::profile::Part::Ratings, || {
            let world = circuit.netlist.world();
            self.ratings
                .sample_temperatures(at, &known.row, world, Some(&mut rows));
            self.ratings.sample_picked(
                self.repeats.picked.as_ref().expect("worked out above"),
                at,
                &known.row,
                self.actives.cores(),
                &known.chips,
                &self.actives,
                Some(&mut rows),
            );
        });
        let step = super::undriven_step(circuit, &self.actives, &accepted, at, &known.row);
        self.inputs.sample(
            &step.now,
            &known.row,
            &known.iterate.solution,
            &circuit.drivers,
            |k, output| self.actives.read(k, output),
            &mut rows,
        );
        self.unheld.sample(&step);
        trapezoid(&mut self.integrals, (from, &known.row), (at, &known.row));
        if let Some(flow) = &mut self.flow {
            let cores = self.actives.cores();
            let now = follow(&mut self.repeats.known[k], flow, circuit, cores, at);
            flow.step(at, now);
        }
        self.stats.landings += 1;
        self.stats.set_by_chip += 1;
        let known = &self.repeats.known[k];
        let (turned, stopped) = self.actives.land(
            circuit,
            at,
            &known.iterate.solution,
            &known.levels,
            &known.levels,
            Some(&mut checks),
        );
        self.stats.stops += stopped;
        self.repeats.known[k].checks = checks;
        self.repeats.stop = None;
        // A draw that moves too little for a restart is another state all the same.
        let same = !turned && self.actives.show(&self.repeats.known[k].images);
        let then = match same {
            true => Some(k),
            false => self.turned(at, k),
        };
        let Some(then) = then else {
            let landing = self.standing(k, &accepted, at);
            if std::mem::take(&mut self.repeats.landed) {
                self.predictor.moved(&self.repeats.known[k].key);
            }
            (self.repeats.now, self.repeats.began) = (None, None);
            return self.finish_step(accepted, landing, turned, &[]);
        };
        (accepted.at, accepted.reach) = (at, accepted.reach.max(at));
        accepted.past = Past::Start;
        accepted.restart_row = None;
        accepted.row.clone_from(&self.repeats.known[k].row);
        if k != then {
            self.turn(&mut accepted, at, k, then);
        }
        self.estimated = false;
        self.plan = self.repeats.known[then].plan;
        self.note_records(&[]);
        let circuit = &self.circuit;
        (self.unheld).clock(at, &circuit.netlist, self.actives.cores());
        if k != then {
            let logic = self.repeats.known[then].logic.clone();
            self.log_levels(at, logic, &accepted.iterate.solution);
        }
        if k != then {
            (self.repeats.now, self.repeats.began) = (Some(then), None);
            (self.repeats.since, self.repeats.settled) = (at, true);
        }
        debug_assert!(self.actives.show(&self.repeats.known[then].images));
        self.repeats.landed = true;
        #[cfg(test)]
        {
            self.repeats.count += 1;
        }
        match self.actives.fault(&self.circuit) {
            Some(fault) => Err(Box::new(self.ended(at, accepted.row, End::Fault(fault)))),
            None => Ok(accepted),
        }
    }

    /// The restart at `at` that takes state `k` to state `then`.
    fn turn(&mut self, accepted: &mut Accepted, at: Time, k: usize, then: usize) {
        let circuit = &self.circuit;
        self.stats.restarts += 1;
        self.ratings.restarted(&circuit.netlist, at);
        self.pick_ratings(at, then);
        let circuit = &self.circuit;
        let (known, next) = (&self.repeats.known[k], &self.repeats.known[then]);
        self.ratings.sample_picked(
            self.repeats.picked.as_ref().expect("worked out above"),
            at,
            &next.row,
            self.actives.cores(),
            &next.chips,
            &self.actives,
            None,
        );
        if let Some(record) = &mut self.record {
            record.restarted(at, &next.row);
        }
        self.actives.input(
            circuit,
            at,
            &next.iterate.solution,
            &known.levels,
            &next.levels,
            &[],
        );
        accepted.iterate.clone_from(&next.iterate);
        accepted.restart_row = Some(next.row.clone());
        accepted.levels.clone_from(&next.levels);
        if let Some(flow) = &mut self.flow {
            let cores = self.actives.cores();
            let after = follow(&mut self.repeats.known[then], flow, circuit, cores, at);
            flow.stands(after);
        }
    }
}

/// What `flow` reads on `known` with `cores` in force, read once.
fn follow(
    known: &mut Known,
    flow: &mut flow::Flow,
    circuit: &Circuit,
    cores: &[crate::active::Core],
    at: Time,
) -> Vec<f64> {
    if known.followed.is_none() {
        let conditions = Conditions {
            at,
            history: History::Restart {
                previous: &known.iterate.solution,
            },
            chips: &known.chips,
            cores,
            ..Conditions::NOMINAL
        };
        known.followed = Some(flow.read(circuit, &conditions, &known.iterate));
    }
    known.followed.clone().unwrap_or_default()
}

impl Repeats {
    #[cfg(test)]
    fn is_off(&self) -> bool {
        self.off
    }

    #[cfg(test)]
    pub(crate) fn known_states(&self) -> usize {
        self.known.len()
    }

    #[cfg(not(test))]
    fn is_off(&self) -> bool {
        false
    }
}
