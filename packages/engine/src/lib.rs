//! The simulator: its data contracts and the solver that runs them.
//! `Junction::VT` is the one thermal voltage, shared by the value rule and the solver.

use crate::netlist::Analysis;
use crate::netlist::Netlist;

pub mod blob;
pub mod diagnostic;
pub mod display;
pub mod finite;
pub(crate) mod i2c;
pub(crate) mod leds;
pub(crate) mod link;
pub mod logic;
pub mod name;
pub mod netlist;
pub mod run_folder;
pub(crate) mod serial;
pub mod timestamp;
pub mod trace;

mod active;
mod air;
pub mod chip;
pub mod device;
mod element;
mod inputs;
#[cfg(feature = "rail-island")]
mod island;
mod ladder;
mod lte;
pub mod mcu;
mod mna;
mod newton;
mod observe;
mod op;
mod output_stage;
pub mod passive;
#[cfg(feature = "rail-island")]
mod rail;
mod ratings;
#[cfg(feature = "runner")]
pub mod runner;
pub mod semiconductor;
mod session;
mod shortcut;
mod sparse;
mod step;
mod topology;
mod tran;
mod watch;
pub mod world;

use crate::blob::Blobs;

use crate::run_folder::{Observations, Results, RunFolder};
use crate::timestamp::Timestamp;

use crate::tran::Rows;

pub use crate::ratings::SupplyMark;
pub use crate::serial::SerialByte;
pub use session::{
    Applied, DeviceEvent, Display, EdgeCursor, Input, Leds, MqttPublishReject, NetworkReject,
    NetworkRow, Planned, Probe, Refused, Rejected, Serial, SerialCursor, Session, Setting, Status,
    WorldApplied, WorldChange,
};
pub use shortcut::{Guard as SwitchGuard, Mode as SwitchMode, SwitchChange, SwitchEvent};
pub use topology::{Unsupplied, floating_nets, unsupplied_chips};

/// What a run's steps and solves cost, counted exactly. No number is written into the run
/// folder, and counting changes no result.
///
/// t = 0 is the operating point and is not a landing. A stop is counted on the accepted step
/// that reaches it, and two chips stopped on one landing count as two stops.
///
/// A try is one step attempt from the last accepted step. It is accepted as a landing, rejected
/// for its local truncation error, or stalls in Newton and is tried again at half the step, or
/// once at 1 ps with backward Euler. A stall is not a rejection.
///
/// A Newton iteration is one stamped system solved. `iterations` counts those on the run's
/// solver, and is the sum of the `*_iterations` before `row_iterations` once a run reaches its
/// stop. A row of the grid that no step lands on is solved on a copy of that solver and is
/// counted apart, in `row_probes` and `row_iterations`, and so is a row solved to find where a
/// rating turned, in `rating_probes` and `rating_iterations`. `iterations`, the kinds of solve and
/// the two lists of parts are read from the run when it ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunStats {
    pub landings: u64,
    pub stops: u64,
    /// Tries rejected for their error.
    pub rejections: u64,
    /// Tries whose Newton solve stalled, `euler_retries` among them.
    pub stalls: u64,
    /// Stalled 1 ps tries tried again with backward Euler.
    pub euler_retries: u64,
    /// Landings whose step the plan set: the error of the step before, a segment's first step
    /// or a stall's half.
    pub set_by_plan: u64,
    /// Landings at the transient's `max_step`.
    pub set_by_max_step: u64,
    /// Landings cut to a breakpoint: a contact's or a source's edge, a potentiometer move, a
    /// world change, 1 ns after any of those or t = 0, or `stop`.
    pub set_by_breakpoint: u64,
    /// Landings cut to an active chip's core's next stop.
    pub set_by_chip: u64,
    /// Landings a watch's threshold crossing cut short.
    pub set_by_watch: u64,
    /// Solves after a landing whose chips, sources or contacts changed.
    pub restarts: u64,
    /// Landings that take the first step of a segment a chip's or a core's edge started, whose
    /// plan is the time its stores take to move their tolerance at their slopes, and the tries
    /// before them rejected for their error.
    pub restart_estimates: u64,
    pub restart_estimate_rejections: u64,
    /// Landings whose error set the next step, by what held it: the growth cap, because the
    /// error was far under its tolerance, or the error.
    pub grown_at_cap: u64,
    pub error_limited: u64,
    pub iterations: u64,
    /// The operating point at t = 0.
    pub start_iterations: u64,
    /// The tries that landed.
    pub landing_iterations: u64,
    /// The tries rejected for their error.
    pub rejected_iterations: u64,
    /// The tries whose solve failed: every stall, and a singular or overflowing try that ends
    /// the run.
    pub failed_iterations: u64,
    /// Locating where a watch crossed its threshold inside a try.
    pub locate_iterations: u64,
    pub restart_iterations: u64,
    /// Restarts that started from the change the same image change made before, and those
    /// that converged from there.
    pub guesses: u64,
    pub guessed: u64,
    /// Grid rows solved inside a step, and their iterations.
    pub row_probes: u64,
    pub row_iterations: u64,
    /// Rows solved inside a step to find where a rating turned in it, and their iterations.
    pub rating_probes: u64,
    pub rating_iterations: u64,
    /// Rows solved inside a rail island's step for its readers, and their iterations.
    #[cfg(feature = "rail-island")]
    pub inside_probes: u64,
    #[cfg(feature = "rail-island")]
    pub inside_iterations: u64,
    /// Rows inside a rail island's step read from its closed form.
    #[cfg(feature = "rail-island")]
    pub inside_rows: u64,
    /// Steps the rail island took that landed, those that bent, and those whose integrals took
    /// the members' departure from their trapezoid.
    #[cfg(feature = "rail-island")]
    pub island_steps: u64,
    #[cfg(feature = "rail-island")]
    pub island_bent: u64,
    #[cfg(feature = "rail-island")]
    pub inside_corrected: u64,
    /// Rounds of rows halfway between the rows of a rail island's step whose departure the
    /// landing's linearized circuit could not carry to its integrals.
    #[cfg(feature = "rail-island")]
    pub inside_halved: u64,
    /// Steps the rail island took whose rows could not bring their trapezoid to the members'
    /// closed form, which were taken again in half, or at 1 ps with its stores on the formula.
    #[cfg(feature = "rail-island")]
    pub island_refused: u64,
    /// How each of `iterations` solved its system: the memo of a linear circuit held it, it
    /// was refactored on kept pivots, factored again with pivoting because a kept pivot failed,
    /// or factored on a fresh column order.
    pub memo_hits: u64,
    pub refactors: u64,
    pub repivots: u64,
    pub reorders: u64,
    /// The parts whose capacitance or inductance had the largest error on the most landings
    /// whose error set the next step, most first, at most five, with those counts.
    pub pacing: Vec<(String, u64)>,
    /// The parts whose capacitance or inductance had the largest error on the most rejected
    /// tries, most first, at most five, with those counts.
    pub rejecting: Vec<(String, u64)>,
    /// The parts whose capacitance or inductance set the first step of the most segments a
    /// chip's or a core's edge started, most first, at most five, with those counts.
    pub restart_pacing: Vec<(String, u64)>,
}

/// What `orbe-run run` makes of netlist.json bytes: the results and the folder they render to.
pub struct Completed {
    pub results: Results,
    pub folder: RunFolder,
}

/// netlist.json bytes to a run folder, as `orbe-run run` writes it. Never fails. A rejected
/// netlist is a folder whose diagnostics say why.
pub fn run(input: &[u8], created_at: Timestamp) -> Completed {
    run_with(input, &Blobs::new(), created_at)
}

/// [`run`], finding each blob the netlist names in `blobs`.
pub fn run_with(input: &[u8], blobs: &Blobs, created_at: Timestamp) -> Completed {
    let (netlist, results) = match netlist::parse_with(input, blobs) {
        Ok(n) => {
            let r = simulate(&n);
            (Some(n), r)
        }
        Err(d) => (None, Results::rejected(d)),
    };
    let folder = run_folder::render(input, netlist.as_ref(), &results, created_at);
    Completed { results, folder }
}

/// Simulate a validated netlist. A transient writes its rows on the grid it sets.
/// A circuit the solver cannot handle comes back as an error diagnostic.
pub fn simulate(netlist: &Netlist) -> Results {
    simulate_stats(netlist).0
}

/// [`simulate`] plus what its steps and solves cost. The `Results` are the same bytes.
pub fn simulate_stats(netlist: &Netlist) -> (Results, RunStats) {
    simulate_with(netlist, Rows::Grid)
}

/// Tests only: the same steps as `simulate`, with a row at every accepted step. The solver's
/// own tests read every step through this. `Cargo.toml` turns the feature on through a
/// dev-dependency on this crate, so no build of `orbe-run` has it.
#[cfg(feature = "step-rows")]
pub fn simulate_steps(netlist: &Netlist) -> Results {
    simulate_with(netlist, Rows::Steps).0
}

/// Tests only: [`simulate_stats`] with every transistor that may run as a guarded switch doing
/// so, as a session runs it. A batch run leaves it off, so the ngspice references check full
/// physics.
#[cfg(feature = "switch-shortcut")]
pub fn simulate_shortcut(netlist: &Netlist) -> (Results, RunStats) {
    simulate_budget(
        netlist,
        Rows::Grid,
        session::Budget {
            shortcut: true,
            ..session::BUDGET
        },
    )
}

/// Tests only: [`run_with`] through [`simulate_shortcut`].
#[cfg(feature = "switch-shortcut")]
pub fn run_shortcut(input: &[u8], blobs: &Blobs, created_at: Timestamp) -> Completed {
    let (netlist, results) = match netlist::parse_with(input, blobs) {
        Ok(n) => {
            let r = simulate_shortcut(&n).0;
            (Some(n), r)
        }
        Err(d) => (None, Results::rejected(d)),
    };
    let folder = run_folder::render(input, netlist.as_ref(), &results, created_at);
    Completed { results, folder }
}

fn simulate_with(netlist: &Netlist, rows: Rows) -> (Results, RunStats) {
    simulate_budget(netlist, rows, session::BUDGET)
}

fn simulate_budget(netlist: &Netlist, rows: Rows, budget: session::Budget) -> (Results, RunStats) {
    match netlist.analysis() {
        Analysis::Op => {
            let mut diagnostics = topology::static_warnings(netlist);
            let observations = match op::run(netlist, &mut diagnostics) {
                Some(op) => Observations::Op(op),
                None => Observations::Nothing,
            };
            (
                Results::new(observations, None, diagnostics),
                RunStats::default(),
            )
        }
        Analysis::Transient(transient) => {
            let mut diagnostics = Vec::new();
            let outcome = tran::run_budget(netlist, transient, rows, budget, &mut diagnostics);
            (
                Results::new(outcome.observations, outcome.trace, diagnostics),
                outcome.stats,
            )
        }
    }
}
