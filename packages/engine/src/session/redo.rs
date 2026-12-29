//! Goes back to a copy of the session when what fed an I2C bus of whole bytes lets go.
//!
//! The build finds the regulators that must hold their rails for whole bytes to tell what the edges
//! would. Up to the step where one lets go, each reading and each warning is the edges'. From there
//! on the rail remembers each low for milliseconds, and the whole bytes gave it their mean. So the
//! session goes back to a copy from while the rail was held, and runs that stretch on the edges. A
//! held rail forgets a low in microseconds, so the copy is as the edges have it soon after.
//!
//! The copies are taken at accepted steps, whose times no call changes, so a session cut anywhere
//! goes back to the same ones.

use std::collections::VecDeque;

use orbe_model::Time;

use super::{Input, Session, State};
use crate::logic::Change;
use crate::serial::SerialByte;

/// Picoseconds from one copy to the next.
const EVERY_PS: u64 = 1_000_000_000;

/// Picoseconds before the rail is let go that a copy of whole bytes must be, for the edges to have
/// forgotten what the bytes left.
const FORGETS_PS: u64 = 100_000_000;

/// The least picoseconds past the step the rail was let go at that the bus stays on its edges.
const AFTER_PS: u64 = 200_000_000;

/// Microvolt. The most a low is taken to move anything but the lines.
const CLOSE_UV: u64 = 5_000;

/// The trial's knob: `name` from the environment, in ps, or `own`.
fn knob(name: &str, own: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(own)
}

/// The first time past `at` that a chip's cycle may start, since a window starts on a whole one.
fn after(at: Time) -> Time {
    Time::from_ps(at.as_ps() + 62_500)
}

/// The copies kept. The oldest that may be needed is one before the last [`FORGETS_PS`].
const KEPT: usize = 3;

/// A copy of the session at an accepted step, without its logs, which only grow.
#[derive(Clone)]
struct Copied {
    at: Time,
    /// The bus ran on its edges there, so the copy is as the edges have it.
    exact: bool,
    session: Box<Session>,
    edges: usize,
    serial: usize,
}

#[derive(Clone)]
pub(crate) struct Redo {
    copies: VecDeque<Copied>,
    /// The bus stays on its edges up to here.
    edges_to: Time,
    /// From when on that stretch is as the edges have it.
    exact_from: Time,
    /// The I2C lines, whose own levels and limits the build has seen to.
    lines: (Vec<usize>, Vec<crate::mna::Node>),
    /// Whether every rail was held at the last accepted step.
    held: bool,
    /// Whether a reading was close to turning a verdict or a level there.
    close: bool,
    /// The run at this time is as the edges have it, and no whole byte came since.
    exact: bool,
    pub(crate) count: u64,
    pub(crate) again_ps: u64,
    pub(crate) copied: u64,
}

impl Session {
    /// Follows `state`, just accepted, and goes back when it has to.
    pub(super) fn redo(&mut self, state: State) -> State {
        let Some(mut redo) = self.redo.take() else {
            return state;
        };
        let State::Running { accepted, .. } = &state else {
            self.redo = Some(redo);
            return state;
        };
        let at = accepted.at;
        let held = self.actives.i2c_rails_held();
        let mut extend = None;
        let whole = self.actives.runs_i2c_records();
        // Up to `edges_to` it ran on the edges already, so to go back would tell nothing new.
        let again = at < redo.edges_to;
        let volts = knob("CLOSE_UV", CLOSE_UV) as f64 * 1e-6;
        let row = accepted.restart_row.as_ref().unwrap_or(&accepted.row);
        let close = volts > 0.0
            && (self.ratings.close(row, &redo.lines.0, volts)
                || self.circuit.watches.close(&accepted.iterate.solution, &redo.lines.1, volts));
        let lets_go = (redo.held && !held || close) && !redo.exact && !again;
        redo.exact = again && at >= redo.exact_from || !whole && (!held || redo.exact);
        redo.held = held;
        redo.close = close;
        // While it stays close, so does the bus on its edges.
        if again && close && redo.edges_to.as_ps() < at.as_ps() + AFTER_PS {
            redo.edges_to = Time::from_ps(at.as_ps() + 2 * AFTER_PS);
            extend = Some(after(at)..redo.edges_to);
        }
        if lets_go && let Some(copy) = redo.back_to(at) {
            return self.go_back(redo, copy, at);
        }
        if let Some(window) = extend {
            self.actives.keep_i2c_on_edges(&window);
            self.redo = Some(redo);
            let State::Running { accepted, .. } = state else {
                unreachable!("it runs");
            };
            return self.solved(accepted, None);
        }
        let due = |copy: &Copied| at.as_ps() >= copy.at.as_ps() + knob("EVERY", EVERY_PS) || redo.exact && !copy.exact;
        if held && !close && !self.actives.i2c_open() && redo.copies.back().is_none_or(due) {
            self.state = state;
            let (edges, serial) = (std::mem::take(&mut self.edges), std::mem::take(&mut self.serial));
            let copy = Copied {
                at,
                exact: redo.exact,
                session: Box::new(self.clone()),
                edges: edges.len(),
                serial: serial.len(),
            };
            (self.edges, self.serial) = (edges, serial);
            redo.copies.push_back(copy);
            if redo.copies.len() > knob("KEPT", KEPT as u64) as usize {
                redo.copies.pop_front();
            }
            redo.copied += 1;
            self.redo = Some(redo);
            return std::mem::replace(&mut self.state, State::TAKEN);
        }
        self.redo = Some(redo);
        state
    }

    fn go_back(&mut self, mut redo: Box<Redo>, copy: Copied, at: Time) -> State {
        let mut edges: Vec<Change> = std::mem::take(&mut self.edges);
        let mut serial: Vec<SerialByte> = std::mem::take(&mut self.serial);
        edges.truncate(copy.edges);
        serial.truncate(copy.serial);
        let (delivered, declared) = (self.delivered, std::mem::take(&mut self.declared));
        if std::env::var_os("REDO_SAYS").is_some() {
            eprintln!("back from {} to {} exact {} whole {} close {}", at.as_ps(), copy.at.as_ps(), copy.exact, copy.session.actives.runs_i2c_records(), redo.close);
        }
        redo.count += 1;
        redo.again_ps += at.as_ps() - copy.at.as_ps();
        // Twice as long as what it runs again, so a rail that is let go over and over costs at most
        // half as much again as the edges alone.
        let more = AFTER_PS.max(2 * (at.as_ps() - copy.at.as_ps()));
        redo.edges_to = Time::from_ps(at.as_ps() + more);
        let forgets = if copy.exact { 0 } else { FORGETS_PS };
        redo.exact_from = Time::from_ps(copy.at.as_ps() + forgets);
        (redo.exact, redo.held) = (copy.exact, true);
        *self = (*copy.session).clone();
        // An input a copy took handed on what came up to it.
        edges.append(&mut self.edges);
        serial.append(&mut self.serial);
        (self.edges, self.serial, self.declared) = (edges, serial, declared);
        let _ = delivered;
        let window = after(copy.at)..redo.edges_to;
        redo.copies.push_back(copy);
        self.redo = Some(redo);
        self.actives.keep_i2c_on_edges(&window);
        let State::Running { accepted, .. } = std::mem::replace(&mut self.state, State::TAKEN)
        else {
            unreachable!("a copy runs");
        };
        self.solved(accepted, None)
    }

    /// Has each copy take an input that just landed on the session.
    pub(super) fn redo_takes(&mut self, input: &Input, at: Time) {
        let Some(redo) = &mut self.redo else { return };
        let input = Input { at, ..input.clone() };
        for copy in &mut redo.copies {
            // A copy stands behind the session, so it takes the input where the session did.
            let applied = copy.session.apply(&input).expect("the session took it");
            debug_assert_eq!(applied.at, at);
        }
    }

    /// Has each copy take a world change the session just took.
    pub(super) fn redo_sets(&mut self, change: &super::WorldChange, at: Time) {
        let Some(redo) = &mut self.redo else { return };
        let change = super::WorldChange { at, ..*change };
        for copy in &mut redo.copies {
            // A copy that has the value already changes nothing.
            let _ = copy.session.set(&change);
        }
    }

    /// Whether an I2C bus here may have to.
    pub fn waits_for_rails(&self) -> bool {
        self.redo.is_some()
    }

    /// Never goes back, to show what that is for.
    pub fn never_redo(&mut self) {
        self.redo = None;
    }

    /// How often it went back, how many picoseconds it ran again, and how many copies it took.
    pub fn redone(&self) -> [u64; 3] {
        self.redo.as_ref().map_or([0; 3], |redo| [redo.count, redo.again_ps, redo.copied])
    }
}

impl Redo {
    pub(super) fn new(session: &Session) -> Redo {
        let nets: Vec<_> = (session.circuit.actives.iter())
            .flat_map(crate::mcu::i2c_records::armed_lines)
            .flatten()
            .map(crate::mna::Node::from)
            .collect();
        Redo {
            lines: (session.ratings.i2c_columns(), nets),
            ..Redo::default()
        }
    }
}

impl Default for Redo {
    fn default() -> Redo {
        Redo {
            copies: VecDeque::new(),
            edges_to: Time::ZERO,
            exact_from: Time::ZERO,
            lines: Default::default(),
            held: false,
            close: false,
            exact: false,
            count: 0,
            again_ps: 0,
            copied: 0,
        }
    }
}

impl Redo {
    /// The copy to run again from when a rail was let go at `at`, taken out with every later one.
    fn back_to(&mut self, at: Time) -> Option<Copied> {
        while let Some(copy) = self.copies.pop_back() {
            let old = copy.at.as_ps() + knob("FORGETS", FORGETS_PS) <= at.as_ps();
            if copy.exact || old || self.copies.is_empty() {
                return Some(copy);
            }
        }
        None
    }
}
