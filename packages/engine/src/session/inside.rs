//! A call that stands inside the edges a restart flipped the guarded switches through, as the
//! crate's `shortcut` module says.
//!
//! The session holds such a restart: it accepts no step after it until a call passes the edges,
//! and a reading there solves them on full physics. Whatever a call does there, an input, a
//! world change, a serial send, a network event or a watch, first solves the restart again the
//! way a run with something landing inside the edges solves it: each runs on full physics from
//! the restart, and every step that then lands by `now` is accepted. The call's own landing is
//! then where full physics has it. When that lands past the edges after all, or the call is
//! refused, the restart flips again, as a run with the call's input past the edges flips.
//!
//! Solving the restart again starts from what it was solved from the first time, kept here: the
//! step it landed on, and every part of the session the restart and the steps after it move.
//! The cores took the restart the first time and nothing since, since no chip stops inside the
//! edges, so they stay as they are. What they sent while the edges ran on full physics stays
//! delivered: they sent it from the same history either way.

use orbe_model::Time;

use super::{Accepted, Leaders, Restarting, Session, State};
use crate::RunStats;
use crate::chip;
use crate::inputs::Inputs;
use crate::mna::Solver;
use crate::op;
use crate::ratings::Ratings;
use crate::session::predict::Predictor;
use crate::shortcut::LeftOut;
use crate::step::Plan;
use crate::tran::Breakpoints;
use crate::watch::Levels;

/// What a restart started from: the step it landed on, and each part of the session that the
/// restart and the steps after it move, as they stood before it.
pub(super) struct Kept {
    accepted: Accepted,
    landing: Restarting,
    ratings: Ratings,
    inputs: Inputs,
    integrals: Vec<f64>,
    predictor: Predictor,
    stats: RunStats,
    leaders: Leaders,
    plan: Plan,
    estimated: bool,
    log: usize,
    breakpoints: Breakpoints,
    solver: Solver,
}

/// A restart whose edges a call stands inside.
pub(super) struct Inside {
    /// The restart, and the last time inside its edges.
    pub(super) at: Time,
    pub(super) until: Time,
    /// The session holds the restart, so it accepts no step after it. Not while a call runs the
    /// edges on full physics to find where its input lands.
    pub(super) holding: bool,
    /// The edges, as a reading inside them solves them.
    pub(super) left: LeftOut,
    kept: Kept,
    /// The chips and levels the restart left, which the cores took.
    chips: Vec<chip::State>,
    levels: Levels,
    /// How many chip-signal changes the session had made once it held the restart.
    pub(super) changes: u64,
}

/// A restart solved again: `cap` is the earliest time anything else lands, when that is
/// sooner than its look ahead sees, and the cores already took `chips` and `levels`.
pub(super) struct Again<'a> {
    pub(super) cap: Option<Time>,
    chips: &'a [chip::State],
    levels: &'a Levels,
}

impl Again<'_> {
    /// Whether the restart solved again left the chips and levels the cores took.
    pub(super) fn took(&self, held: &op::Settled) -> bool {
        held.chips == self.chips && held.levels == *self.levels
    }
}

impl Session {
    /// What a restart at `landing`, a step from `accepted`, starts from, when a call to `to` may
    /// stand inside the edges it flips the guarded switches through. A recorded run never
    /// stands there.
    #[cold]
    #[inline(never)]
    pub(super) fn keep_restart(
        &self,
        accepted: &Accepted,
        landing: &Restarting,
        to: Time,
    ) -> Option<Box<Kept>> {
        let reach = (self.switches.as_ref()?).reach(accepted.switches(), landing.at)?;
        if to >= reach || self.record.is_some() {
            return None;
        }
        Some(Box::new(Kept {
            accepted: accepted.clone(),
            landing: landing.clone(),
            ratings: self.ratings.clone(),
            inputs: self.inputs.clone(),
            integrals: self.integrals.clone(),
            predictor: self.predictor.clone(),
            stats: self.stats.clone(),
            leaders: self.leaders.clone(),
            plan: self.plan,
            estimated: self.estimated,
            log: self.switch_log.len(),
            breakpoints: self.breakpoints.clone(),
            solver: self.solver.clone(),
        }))
    }

    /// The restart `kept` started from, held: it flipped the switches `flipped` through edges
    /// that end at `until` and left `next`.
    #[cold]
    #[inline(never)]
    pub(super) fn hold(
        &self,
        kept: Box<Kept>,
        next: &Accepted,
        flipped: &[usize],
        until: Time,
    ) -> Box<Inside> {
        let switches = (self.switches.as_ref()).expect("a session that runs guarded switches");
        let landing = &kept.landing;
        // After a chip's or a core's edge, the point before the step set the first step there.
        let before = (!landing.scheduled).then(|| {
            let landed = landing.at.as_ps() - kept.accepted.at.as_ps();
            (kept.accepted.iterate.solution.clone(), landed as f64 / 1e12)
        });
        let left = switches.left_out(
            next.switches(),
            (flipped, landing.at),
            landing.converged.iterate.clone(),
            before,
        );
        Box::new(Inside {
            at: landing.at,
            until,
            holding: true,
            left,
            chips: next.chips.clone(),
            levels: next.levels.clone(),
            kept: *kept,
            changes: 0,
        })
    }

    /// The restart the session holds, when it holds one.
    pub(super) fn held(&self) -> Option<&Inside> {
        let inside = self.inside.as_deref()?;
        match &self.state {
            State::Running { accepted, .. } if self.holds(accepted) => Some(inside),
            _ => None,
        }
    }

    /// Whether the session holds the restart at `accepted`.
    #[inline]
    pub(super) fn holds(&self, accepted: &Accepted) -> bool {
        (self.inside.as_ref()).is_some_and(|inside| inside.holding && inside.at == accepted.at)
    }

    /// How many chip-signal changes the session has made.
    pub(super) fn changes(&self) -> u64 {
        self.edges_forgotten + self.edges.len() as u64
    }

    /// Inside the edges of a held restart, runs them on full physics from the restart to `now`,
    /// as a run with something landing inside them does. Whether it held one. A call then lands
    /// what it does where full physics has it, and [`Self::settle_inside`] says where.
    pub(super) fn run_inside(&mut self) -> bool {
        let Some(inside) = self.held() else {
            return false;
        };
        let cap = Time::from_ps(inside.at.as_ps() + 1);
        self.solve_again(Some(cap));
        true
    }

    /// After [`Self::run_inside`] ran the edges on full physics, a call landed what it does at
    /// `landing`, or nothing. Inside the edges, they stay on full physics, as a run with that
    /// landing runs them. Past them, or with nothing landing, the restart flips again and the
    /// session holds it, unless something the session cannot take back happened since: a core
    /// took something, or a chip signal changed.
    pub(super) fn settle_inside(&mut self, ran: bool, landing: Option<Time>) {
        let Some(inside) = self.inside.as_deref().filter(|_| ran) else {
            return;
        };
        let past = landing.is_none_or(|landing| landing > inside.until);
        let untouched = matches!(self.state, State::Running { .. })
            && self.actives.kept().all(|kept| kept <= inside.at)
            && self.changes() == inside.changes;
        match past && untouched {
            true => self.solve_again(None),
            false => self.inside = None,
        }
    }

    /// Solves the kept restart again, from what it started from the first time, with `cap` the
    /// earliest time anything else lands after it, and accepts every step that then lands by
    /// `now`. With no cap it flips as it did the first time, and the session holds it again.
    #[cold]
    #[inline(never)]
    fn solve_again(&mut self, cap: Option<Time>) {
        let mut inside = self.inside.take().expect("a restart to solve again");
        let now = self.now();
        let kept = &inside.kept;
        self.ratings.clone_from(&kept.ratings);
        self.inputs.clone_from(&kept.inputs);
        self.integrals.clone_from(&kept.integrals);
        self.predictor.clone_from(&kept.predictor);
        self.stats.clone_from(&kept.stats);
        self.leaders.clone_from(&kept.leaders);
        self.plan = kept.plan;
        self.estimated = kept.estimated;
        self.switch_log.truncate(kept.log);
        self.breakpoints.clone_from(&kept.breakpoints);
        self.solver.clone_from(&kept.solver);
        let (accepted, landing) = (kept.accepted.clone(), kept.landing.clone());
        let again = Again {
            cap,
            chips: &inside.chips,
            levels: &inside.levels,
        };
        self.state = State::TAKEN;
        let state = match self.restart(accepted, landing, Some(&again), None) {
            Ok(restarted) => {
                debug_assert!(
                    cap.is_some() || restarted.until == Some(inside.until),
                    "a restart solved again with nothing inside its edges flips as it did"
                );
                inside.holding = restarted.until.is_some();
                self.solved(restarted.next, None)
            }
            Err(state) => *state,
        };
        self.state = state;
        self.inside = Some(inside);
        self.advance_to(now);
    }
}
