use orbe_model::Time;

use crate::netlist::{Analysis, Model, Netlist, PartId, Transient};

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::mem::size_of;
use std::sync::Arc;

use crate::blob::Blobs;
use crate::diagnostic::{Diagnostic, Solve};
use crate::display::{Displays, Panel, Rectangle};
use crate::finite::Finite;
use crate::i2c::{I2c, I2cRow};
use crate::leds::{Latch, Leds as LedTrace};
use crate::link::{Link, LinkRow};
use crate::logic::{Change, Level};
use crate::name::{Name, Ref};

use crate::run_folder::Observations;
use crate::serial::{Serial as Delivered, SerialByte};

use crate::RunStats;
use crate::active::native::Hosted;
use crate::active::{self, Actives};
use crate::chip;
use crate::inputs::Inputs;
use crate::lte::{self, Past, Ranges, Stores};
use crate::mna::Solver;
use crate::newton::{Circuit, Conditions, Converged, Failure, History, Iterate, Side, newton};
use crate::observe::{self, Columns};
use crate::op;
#[cfg(feature = "rail-island")]
use crate::rail;
use crate::ratings::{Ratings, Sample, StepRows, SupplyMark, Timing};
use crate::shortcut;
use crate::step::Plan;
use crate::tran::{Breakpoints, Outcome, Record, Rows};
use crate::watch::{self, Levels};

#[cfg(feature = "island-check")]
mod check;
mod input;
mod inside;
#[cfg(feature = "rail-island")]
mod island_rows;
pub(crate) mod predict;

#[cfg(test)]
pub(crate) use input::NetworkSendRejected;
pub use input::{
    Applied, DeviceEvent, Input, Planned, Rejected, Serial, Setting, WorldApplied, WorldChange,
};

/// One JSON line per network row, with `part` when the row names a station a part's radio
/// holds.
fn network_log(rows: &[NetworkRow]) -> Vec<u8> {
    let mut out = Vec::new();
    for NetworkRow { row, part } in rows {
        let mut line = row.json();
        if let Some(part) = part {
            line.pop();
            line.push_str(",\"part\":\"");
            line.push_str(part.as_str());
            line.push_str("\"}");
        }
        out.extend(line.as_bytes());
        out.push(b'\n');
    }
    out
}

/// A row the network made, with the part whose radio held the row's station then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkRow {
    pub row: orbe_net::Row,
    /// The part whose chip's radio held the row's station address when the network made the
    /// row: the one whose authentication or association the access point last accepted on
    /// that address. The access point sees one station per address, so a later radio on an
    /// address takes it over. `None` when the row names no station or no radio joined on its
    /// address.
    pub part: Option<Name>,
}

/// Why [`Session::set_network_up`] or [`Session::set_network_rssi`] changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkReject {
    /// The session has ended.
    Ended,
    /// The netlist has no `network`.
    NoNetwork,
    /// The signal is outside -100 to -20 dBm.
    Rssi,
}

/// Why [`Session::mqtt_publish`] did not publish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MqttPublishReject {
    /// The session has ended.
    Ended,
    /// The netlist has no `network`.
    NoNetwork,
    /// The broker refused the topic or the time.
    Broker(orbe_net::MqttPublishError),
}

/// IEEE 802.11-2020 Table 9-49 reason 15, the 4-way handshake timed out. A station sends it
/// when message 3 does not come, and the access point when its last message 1 or 3 got no
/// answer with a good MIC. Either way, the station's answers carried no MIC under the
/// network's passphrase.
const FOURWAY_HANDSHAKE_TIMEOUT: u16 = 15;

const STEP_BUDGET: u32 = 50;

/// The multiply-adds the linear solves toward one step may take: every try, retry and probe
/// between two accepted steps. About a second of solving on one core. A circuit too large or
/// too stiff to step within it ends the run with `solver.step_work` at the last accepted step.
const STEP_WORK: u64 = 1 << 30;

/// Accepted steps one transient run may take. The operating point at t = 0 is not one of
/// them. A dense switch or source schedule spends them on landings, and reaching the limit
/// before `stop` ends the run with `solver.step_limit`.
///
/// 100000000 sits far above the steps a run whose rows fit needs on ordinary circuits.
/// At this step policy a 1 MHz pin into a 10 ns load costs about 850000 steps per
/// simulated ms, so the limit allows about 117 ms of it. The step policy, not this limit,
/// bounds an MCU-rate run.
const MAX_STEPS: u64 = 100_000_000;

/// Newton's budget for each step, each probe locating a chip event, each solve of a row, and
/// each rung of a restart's ladder, plus the accepted steps one run may take and the work one
/// step may take. A test lowers one to make that solve fail, `steps` to end a dense schedule at
/// the step limit, or `work` to end a run at the work limit.
///
/// `shortcut` lets transistors run as a guarded switch, as [`crate::shortcut`] says. A session
/// sets it, through [`SESSION_BUDGET`]. A batch run leaves it off, so the ngspice references
/// check full physics, unless a test or `orbe-run --shortcut` in a build with the
/// `switch-shortcut` feature sets it. A test sets `open_restart` to give each rung of a restart
/// solve with a switch's capacitances open its own budget, so that solve alone fails.
#[derive(Clone, Copy)]
pub(crate) struct Budget {
    pub(crate) step: u32,
    pub(crate) probe: u32,
    pub(crate) row: u32,
    pub(crate) restart: u32,
    pub(crate) steps: u64,
    pub(crate) work: u64,
    pub(crate) shortcut: bool,
    pub(crate) open_restart: Option<u32>,
}

impl Budget {
    /// The budget of each rung of a restart solve with `dropped` capacitances open.
    fn restart_with(&self, dropped: &[PartId]) -> u32 {
        match dropped.is_empty() {
            true => self.restart,
            false => self.open_restart.unwrap_or(self.restart),
        }
    }
}

pub(crate) const BUDGET: Budget = Budget {
    step: STEP_BUDGET,
    probe: STEP_BUDGET,
    row: STEP_BUDGET,
    restart: op::OP_BUDGET,
    steps: MAX_STEPS,
    work: STEP_WORK,
    shortcut: false,
    open_restart: None,
};

/// A session's budget: [`BUDGET`] with every transistor that may run as a guarded switch doing so.
pub(crate) const SESSION_BUDGET: Budget = Budget {
    shortcut: true,
    ..BUDGET
};

/// The whole state a step starts from. Replaced, never mutated, on accept. A retry, a
/// rejected step or a probe only reads it.
#[derive(Clone)]
pub(crate) struct Accepted {
    pub(crate) at: Time,
    /// After a restart, the restart solve at `at`, not the row at `at`.
    pub(crate) iterate: Iterate,
    /// The row at `at`, read before any restart there.
    pub(crate) row: Vec<Finite>,
    /// After a restart, `iterate` read on the interval that starts at `at`.
    pub(crate) restart_row: Option<Vec<Finite>>,
    /// The accepted points before this one that the next step reads.
    pub(crate) past: Past,
    /// Each store's range since t = 0, this step included.
    ranges: Ranges,
    /// Each chip's state, by slot.
    chips: Vec<chip::State>,
    /// Each watch's level at `at`.
    levels: Levels,
    /// The furthest end of any attempt toward this step or one before it, rejected, stalled
    /// or cut by a watch. An edge there or later cuts none of them.
    pub(crate) reach: Time,
    /// Supply-gate cycles closed by this step. A rejected step leaves the count here.
    cycles: active::SupplyCycles,
    /// Each guarded switch's state, `None` when no transistor may run as one. Boxed, so a step
    /// of a session that runs none moves no more than it did before the switches.
    switches: Option<Box<shortcut::Held>>,
    /// What the rail island's next step reads: its fit here and the points before.
    #[cfg(feature = "rail-island")]
    island: rail::Past,
}

impl Accepted {
    /// Each guarded switch's state, empty when no transistor may run as one.
    #[inline]
    pub(crate) fn switches(&self) -> &shortcut::Held {
        self.switches.as_deref().unwrap_or(&shortcut::NONE_HELD)
    }
}

/// A step from an accepted one that converged, passed its error check, is located at its
/// first watch flip, and is not yet accepted.
pub(crate) struct Landing {
    /// The step attempted, before a watch cut it.
    h: u64,
    pub(crate) at: Time,
    pub(crate) converged: Converged,
    /// Each watch's level at `at`.
    levels: Levels,
    /// Whether a watch cut the step.
    pub(crate) cut: bool,
    error: lte::Error,
    /// The row at `at`, read on `converged`.
    pub(crate) row: Vec<Finite>,
    /// The plan the step was attempted with, after any reject or stall.
    pub(crate) plan: Plan,
    /// The accepted step's reach, or the furthest end of an attempt toward this landing when
    /// that is later.
    pub(crate) reach: Time,
    /// The 1 ps step converged only as backward Euler. The multistep formula stalled on it, so
    /// the segment starts again here.
    euler: bool,
    /// What set the step.
    limit: Limit,
    /// The step was the first of a segment a chip's or a core's edge started, planned from its
    /// stores' slopes.
    estimated: bool,
    /// What the guards of a session that runs guarded switches made of the step. `None` in one
    /// that runs none.
    guarded: Option<Box<Guarded>>,
    /// The rail island's stores took the formula, since the island refused the step.
    #[cfg(feature = "rail-island")]
    plain: bool,
    /// The rail island's own error ratio and order, when it took the step.
    #[cfg(feature = "rail-island")]
    island: Option<(f64, u32)>,
    /// The rail island's admittance, refitted on the landing's solve.
    #[cfg(feature = "rail-island")]
    y: Option<Vec<f64>>,
    /// The rows inside the rail island's step its readers take, [`crate::rail::Rail::inside`],
    /// and whether it bent, when they were solved before it landed.
    #[cfg(feature = "rail-island")]
    inside: Option<RowsInside>,
}

#[cfg(feature = "rail-island")]
use island_rows::RowsInside;

/// What the guards on the switches made of a step.
pub(crate) struct Guarded {
    /// The accepted point the step was solved from instead of the one it followed, when a guard
    /// locked a switch on the step and the step was solved again from a restart there with full
    /// physics. The lock is the landing's, so a rewind that solves the step again checks it again.
    from: Option<Box<Accepted>>,
    /// The switch changes that restart made, recorded when the landing is accepted.
    events: Vec<shortcut::SwitchEvent>,
    /// The readings of each switch in the shortcut at `at`, which its guards checked.
    samples: shortcut::Samples,
}

impl Guarded {
    /// The readings the guards took, with the switch changes added to `log`, and `accepted`
    /// replaced by the point a guard solved again in its place, when one did.
    #[cold]
    #[inline(never)]
    fn take(
        self,
        accepted: &mut Accepted,
        log: &mut Vec<shortcut::SwitchEvent>,
    ) -> shortcut::Samples {
        let Guarded {
            from,
            mut events,
            samples,
        } = self;
        log.append(&mut events);
        if let Some(from) = from {
            *accepted = *from;
        }
        samples
    }
}

impl Landing {
    /// The accepted point the step was solved from, when a guard solved it again from there.
    fn from(&self) -> Option<&Accepted> {
        self.guarded.as_ref()?.from.as_deref()
    }
}

/// A landing that restarts, as its restart reads it.
#[derive(Clone)]
struct Restarting {
    at: Time,
    converged: Converged,
    /// The row at `at`, read on `converged`.
    row: Vec<Finite>,
    /// Each watch's level at `at`.
    levels: Levels,
    /// The chips as they reacted to the landing.
    chips: Vec<chip::State>,
    /// The supply gates the landing switched.
    switched: Vec<(usize, active::GateSwitch)>,
    /// Each guarded switch's readings at `at`.
    ends: shortcut::Samples,
    /// Each store's range through `at`.
    ranges: Ranges,
    /// A source's or a contact's edge falls at `at`.
    scheduled: bool,
    /// The step attempted, the plan it was attempted with, and its error.
    h: u64,
    plan: Plan,
    error: lte::Error,
    /// A watch cut the step.
    cut: bool,
    /// The step converged only as backward Euler.
    euler: bool,
    reach: Time,
    /// The rail island's own error ratio and order, and its admittance at the landing.
    #[cfg(feature = "rail-island")]
    island: Option<(f64, u32)>,
    #[cfg(feature = "rail-island")]
    y: Option<Vec<f64>>,
}

/// What a restart left: the point the next step starts from, each watch's level before the
/// landing and at it, and the last time inside the edges it flipped the guarded switches
/// through, when it flipped any. A call that stands inside them holds the restart there.
struct Restarted {
    next: Accepted,
    before: Levels,
    levels: Levels,
    until: Option<Time>,
    inside: Option<Box<inside::Inside>>,
}

/// A guarded restart that stands: its solve and row, each switch's state after it, and the
/// switches that flipped there with the last time inside their edges, when any did.
struct GuardedRestart {
    held: op::Settled,
    restart_row: Vec<Finite>,
    state: shortcut::Held,
    edges: Option<(Vec<usize>, Time)>,
}

/// What set a landing's step, for [`RunStats`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Limit {
    Plan,
    MaxStep,
    Breakpoint,
    Chip,
    Watch,
}

/// Per store, in `Stores` order: on how many landings whose error set the next step, and on
/// how many tries rejected for their error, it had the largest error.
#[derive(Clone)]
struct Leaders {
    pacing: Vec<u64>,
    rejecting: Vec<u64>,
    /// On how many segments a chip's or a core's edge started its slope set the first step.
    restart_pacing: Vec<u64>,
}

impl Leaders {
    fn new(stores: &Stores) -> Leaders {
        Leaders {
            pacing: vec![0; stores.len()],
            rejecting: vec![0; stores.len()],
            restart_pacing: vec![0; stores.len()],
        }
    }

    /// The five parts with the most counts in `by_store`, most first, then in netlist order.
    fn top(by_store: &[u64], stores: &Stores, netlist: &Netlist) -> Vec<(String, u64)> {
        let mut by_part = vec![0u64; netlist.parts().count()];
        for (k, &count) in by_store.iter().enumerate() {
            by_part[stores.part(k)] += count;
        }
        let mut top: Vec<(usize, u64)> = by_part
            .into_iter()
            .enumerate()
            .filter(|&(_, count)| count > 0)
            .collect();
        top.sort_by_key(|&(part, count)| (std::cmp::Reverse(count), part));
        top.truncate(5);
        let names: Vec<String> = netlist
            .parts()
            .map(|(_, part)| part.name.as_str().to_string())
            .collect();
        top.into_iter()
            .map(|(part, count)| (names[part].clone(), count))
            .collect()
    }
}

/// A display part's state, read from a session.
pub struct Display<'s> {
    screen: &'s dyn Hosted,
}

/// An LED chain's colours, read from a session.
pub struct Leds<'s> {
    chain: &'s dyn Hosted,
}

impl Leds<'_> {
    /// Its colours, as one `observations.json` `leds` entry.
    pub fn chain(&self) -> crate::leds::Chain {
        crate::leds::Chain::shown(self.chain.shows(), self.chain.view())
    }

    /// When its colours last latched, which is when [`chain`](Self::chain) took them. `None`
    /// before its first latch, or after power loss cleared them, while every LED shows black.
    pub fn latched(&self) -> Option<Time> {
        self.chain.latched()
    }
}

impl Display<'_> {
    /// Its flags, registers and brightness.
    pub fn panel(&self) -> Panel {
        crate::display::panel(self.screen.shows(), self.screen.view())
    }

    /// Its frame memory, as `traces/display-<part>.<format>` holds it.
    pub fn image(&self) -> Vec<u8> {
        crate::display::frame(self.screen.view()).to_vec()
    }

    /// What its glass shows, as [`glass`](crate::display::glass) draws its panel and frame
    /// memory.
    pub fn pixels(&self) -> Vec<u8> {
        crate::display::glass(&self.panel(), crate::display::frame(self.screen.view()))
    }

    /// Its frame memory's generation: a count that moves with each write to the frame memory
    /// and with nothing else, so two reads with the same count read the same frame memory.
    /// `None` for a kind that keeps no count.
    pub fn generation(&self) -> Option<u64> {
        crate::display::generation(self.screen.view())
    }
}

/// A transient run held between calls. `advance_to` accepts every step that lands by its time.
/// The step after the last one it accepted is solved and waits. A call never cuts that step
/// and never accepts it early, so a session advanced in any chunks takes the steps of one
/// advanced to `stop` at once. A read at `now` changes nothing.
pub struct Session {
    pub(crate) circuit: Circuit,
    pub(crate) columns: Columns,
    transient: Transient,
    pub(crate) budget: Budget,
    stores: Stores,
    pub(crate) breakpoints: Breakpoints,
    pub(crate) actives: Actives,
    /// The plan for the step after the last accepted one, before any reject or stall.
    pub(crate) plan: Plan,
    /// The plan is the first step of a segment a chip's or a core's edge started.
    estimated: bool,
    pub(crate) stats: RunStats,
    leaders: Leaders,
    /// The run's steps, restarts and event probes solve on this. A row inside a span and
    /// `Session::probe` solve on a scratch copy, because both only read the session.
    solver: Solver,
    /// Each chip signal, `Ref::Logic`, chips in part order.
    signals: Vec<Ref>,
    /// The level of each signal at `now`, in the order of `signals`.
    logic: Vec<Level>,
    /// The active slots whose SPI master [`Session::watch_edges`] put on its edges.
    spi_edges: Vec<usize>,
    /// Chip-signal changes on accepted steps when the session records nothing, in signal order
    /// within one time. The levels at t = 0 are not changes. A recorded session leaves this
    /// empty and reads the recorder's changes, which `logic.vcd` is written from.
    /// `edges_forgotten` is the first change a reader may still see, counting from the first
    /// change. On an unrecorded session `edges[0]` is that change.
    edges: Vec<Change>,
    edges_forgotten: u64,
    /// Integral of each analog column from t = 0 through the last accepted step, in `refs`
    /// order. The unit is the column's unit times picoseconds.
    integrals: Vec<f64>,
    /// Bytes a USART sent whose stop bit ended at or before the last accepted step, in the
    /// order stop bits ended, then by part name, USART index and send order.
    /// `serial_forgotten` is the first byte a reader may still see, counting from the first
    /// byte. An unrecorded session drains the bytes before that, so `serial[0]` is that byte. A
    /// recorded session keeps every byte.
    serial: Vec<SerialByte>,
    serial_forgotten: u64,
    /// TWI phases that ended at or before the last accepted step, in the order they ended, then
    /// in `twis` order. Only a recorded session keeps them, for `i2c.csv`.
    i2c: Vec<I2cRow>,
    /// Records that ended at or before the last accepted step, ordered by end, then by sender
    /// name, then by sequence. Only a recorded session keeps them, for `link.csv`.
    link: Vec<LinkRow>,
    /// Pixel writes display parts closed at or before the last accepted step, ordered by time,
    /// then by part name, then in the order each part closed them. Only a recorded session
    /// keeps them, for `display.csv`.
    display: Vec<Rectangle>,
    /// What the network did at or before the last accepted step, in the order it did it.
    /// `network_forgotten` is the first row a reader may still see, counting from the first
    /// row. An unrecorded session drains the rows before that, so `network[0]` is that row. A
    /// recorded session keeps every row for `network.jsonl`.
    network: Vec<NetworkRow>,
    network_forgotten: u64,
    /// The stations joined, and which radio held each station address, once the network made
    /// its last row at or before the last accepted step. Each change to them makes a row.
    joined: Arc<orbe_net::Joined>,
    holders: Arc<crate::air::Holders>,
    /// Names already warned as `network.dns` `unknown_name`.
    unanswered: BTreeSet<String>,
    /// Stations already warned as `network.join` `password`.
    unjoined: BTreeSet<[u8; 6]>,
    /// `(method, host, path)` already warned as `network.http` `unmatched_route`.
    unmatched: BTreeSet<(String, String, String)>,
    /// Hosts already warned as `network.tls` `client_alert`.
    alerted: BTreeSet<String>,
    pub(crate) record: Option<Record>,
    /// `net.floating` and `scene.no_supply` warnings. `start` fills this from the netlist.
    pub(crate) warnings: Vec<Diagnostic>,
    /// Rated quantities, sampled at t = 0, on each accepted step and on each restart.
    ratings: Ratings,
    /// The voltage sources whose jump moves a capacitance's voltage at once, as
    /// [`crate::topology::sources_across_capacitance`] finds them. A restart at such a jump is
    /// no sample.
    across: Vec<PartId>,
    /// The digital inputs a firmware read with nothing driving them, checked on each accepted
    /// step.
    inputs: Inputs,
    /// The start of each restart's solve, learned from the restarts before it.
    pub(crate) predictor: predict::Predictor,
    /// Where each input [`Session::declare`] declared will land, with how many land there,
    /// until they do. Each time is a breakpoint, and a call that ends on one holds the step
    /// landing there.
    declared: BTreeMap<Time, u32>,
    pub(crate) state: State,
    /// The transistors that may run as a guarded switch. `None` unless `budget.shortcut`.
    switches: Option<shortcut::Switches>,
    /// When each switch entered the shortcut, a watch took it out, or a guard locked it, in the
    /// order of accepted time.
    switch_log: Vec<shortcut::SwitchEvent>,
    /// The restart whose edges the last call stands inside, while a call may stand there, as
    /// the crate's `shortcut` module says.
    inside: Option<Box<inside::Inside>>,
    /// The time the last call delivered serial through. A delivery never goes back, though a
    /// restart that flips again after a call ran its edges on full physics holds a step before
    /// it.
    delivered: Time,
    /// What the rail island's check keeps over the run.
    #[cfg(feature = "island-check")]
    held: check::Held,
}

#[allow(clippy::large_enum_variant)]
pub(crate) enum State {
    /// `accepted.at <= now <= next.at`. `next` is solved from `accepted` and not accepted. `now`
    /// is `next.at` only while an input declared for that time has not landed.
    Running {
        accepted: Accepted,
        now: Time,
        next: Landing,
    },
    /// At `stop`, or at the last step the run reached when a fault ended it. After a failed
    /// restart that is the landing, which never became an `Accepted`.
    Ended {
        at: Time,
        row: Vec<Finite>,
        end: End,
    },
}

impl State {
    /// What a session holds while a step consumes its state. Nothing reads it.
    const TAKEN: State = State::Ended {
        at: Time::ZERO,
        row: Vec::new(),
        end: End::Stop,
    };
}

/// Why a session ended.
pub(crate) enum End {
    Stop,
    /// The error that ended the run after t = 0, `solver.step_limit` included. A recorded
    /// session also ends on `trace.too_large`.
    Fault(Diagnostic),
}

/// How many serial bytes a reader has read. `SerialCursor::default()` has read none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SerialCursor(u64);

impl From<u64> for SerialCursor {
    fn from(read: u64) -> SerialCursor {
        SerialCursor(read)
    }
}

impl From<SerialCursor> for u64 {
    fn from(cursor: SerialCursor) -> u64 {
        cursor.0
    }
}

/// How many chip-signal changes a reader has read. `EdgeCursor::default()` has read none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EdgeCursor(u64);

impl From<u64> for EdgeCursor {
    fn from(read: u64) -> EdgeCursor {
        EdgeCursor(read)
    }
}

impl From<EdgeCursor> for u64 {
    fn from(cursor: EdgeCursor) -> u64 {
        cursor.0
    }
}

/// Where a session stands after a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// `now` is before `stop`.
    Running,
    /// The session reached `stop`.
    Stopped,
    /// A fault ended the session, and `fault` returns it.
    Faulted,
}

/// Why `open` made no session.
#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    /// An `op` analysis has no time to advance.
    Op,
    /// `solver.too_large`, or the operating point at t = 0 failed to settle or gave a quantity
    /// that is not finite.
    Failed(Box<Diagnostic>),
    /// The bytes `open_json` read are not a valid netlist.
    Invalid(Vec<Diagnostic>),
}

/// The transient a session runs. An `op` analysis has no time to advance.
fn transient(netlist: &Netlist) -> Result<Transient, Refused> {
    match netlist.analysis() {
        Analysis::Transient(transient) => Ok(*transient),
        Analysis::Op => Err(Refused::Op),
    }
}

/// Every analog column at one time, read in one call: each net's voltage, then each part's `i`,
/// `v` and `p`. The columns and their order are the trace's.
pub struct Probe<'s> {
    at: Time,
    columns: &'s Columns,
    values: Vec<Finite>,
    interpolated: bool,
    /// Integral of each column from t = 0 to `at`, in the column's unit times picoseconds.
    integrals: Vec<f64>,
}

impl std::fmt::Debug for Probe<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Probe")
            .field("at", &self.at)
            .field("values", &self.values)
            .field("interpolated", &self.interpolated)
            .field("integrals", &self.integrals)
            .finish()
    }
}

impl Probe<'_> {
    pub fn at(&self) -> Time {
        self.at
    }

    /// A `Ref::Net` or `Ref::Quantity` column. `None` for any other ref.
    pub fn get(&self, column: &Ref) -> Option<Finite> {
        self.columns.index(column).map(|k| self.values[k])
    }

    pub fn refs(&self) -> &[Ref] {
        self.columns.refs()
    }

    pub fn values(&self) -> &[Finite] {
        &self.values
    }

    /// Both solves failed, so the values are on the line between the accepted steps around it.
    pub fn interpolated(&self) -> bool {
        self.interpolated
    }

    /// The integral of each column from t = 0 to `at`, in the column's unit times picoseconds,
    /// in `refs` order.
    pub fn integrals(&self) -> &[f64] {
        &self.integrals
    }
}

/// Why `start` returned no session. `warnings` are the static warnings a run reports
/// beside `error`.
#[derive(Debug)]
pub(crate) struct StartFailure {
    pub(crate) error: Diagnostic,
    pub(crate) warnings: Vec<Diagnostic>,
}

impl Session {
    /// Solves the operating point at t = 0 and the step after it, and keeps no trace. The step
    /// after t = 0 can fail, and then the session it returns has faulted.
    ///
    /// Every transistor that may run as a guarded switch does so, as the crate's `shortcut`
    /// module says, where a batch run steps it on full physics.
    pub fn open(netlist: Netlist) -> Result<Session, Refused> {
        Session::open_with(netlist, SESSION_BUDGET)
    }

    /// `open` on the netlist `json` parses to, finding each blob the netlist names in `blobs`.
    pub fn open_json(json: &[u8], blobs: &Blobs) -> Result<Session, Refused> {
        let netlist = crate::netlist::parse_with(json, blobs).map_err(Refused::Invalid)?;
        Session::open_with(netlist, SESSION_BUDGET)
    }

    pub(crate) fn open_with(netlist: Netlist, budget: Budget) -> Result<Session, Refused> {
        let transient = transient(&netlist)?;
        let columns = Columns::new(&netlist);
        Session::start(netlist, &transient, Vec::new(), budget, columns, None)
            .map_err(|failure| Refused::Failed(Box::new(failure.error)))
    }

    /// Solves t = 0 and records it when `rows` is set, then solves the step after it. Fails only
    /// when t = 0 fails. The error carries the netlist's static warnings.
    pub(crate) fn start(
        netlist: Netlist,
        transient: &Transient,
        actives: Vec<active::Chip>,
        budget: Budget,
        columns: Columns,
        rows: Option<Rows>,
    ) -> Result<Session, Box<StartFailure>> {
        let warnings = crate::topology::static_warnings(&netlist);
        let fail = |error| {
            Box::new(StartFailure {
                error,
                warnings: warnings.clone(),
            })
        };
        let circuit = Circuit::with_actives(netlist, actives).map_err(fail)?;
        let stores = Stores::new(&circuit.netlist, &circuit.layout);
        #[cfg(feature = "rail-island")]
        let circuit = {
            let mut circuit = circuit;
            circuit.rail = rail::Rail::select(&circuit.netlist, &circuit.layout, &stores);
            circuit
        };
        let across = crate::topology::sources_across_capacitance(&circuit.netlist, &circuit.layout);
        let start = Iterate::initial(&circuit);
        let mut solver = Solver::new(&circuit.layout);
        let mut cores = Actives::power_on(&circuit);
        let power_on = circuit.power_on();
        let start = op::settle(
            &circuit,
            &mut solver,
            Conditions::NOMINAL,
            start,
            None,
            power_on.clone(),
            &cores,
            &[],
            None,
            op::OP_BUDGET,
        )
        .map_err(fail)?;
        for &(k, switch) in &start.switched {
            cores[k].apply_gate_switch(switch);
        }
        let mut cycles = active::SupplyCycles::new(circuit.actives.len());
        if let Some(fault) = cycles.note(
            &circuit,
            Time::ZERO,
            &power_on,
            &start.switched,
            &[],
            &start.chips,
        ) {
            return Err(fail(fault));
        }
        let row = observe::observe(
            &circuit,
            &columns,
            &start.iterate.solution,
            Time::ZERO,
            Side::Before,
        )
        .map_err(fail)?;
        let signals = circuit.logic_refs();
        let logic = circuit.logic_levels(&start.chips, &start.levels);
        let integrals = vec![0.0; columns.refs().len()];
        let mut actives = Actives::new(&circuit, cores, &start.levels);
        if rows.is_some() {
            actives.keep_shown();
        }
        // The t = 0 row is no rating sample. A capacitor held at `initial` draws what its hold
        // takes there, which no part carries. The first accepted step is the first sample. Supply
        // watches still note whether t = 0 sits cleanly off or in range so a fast power-up or
        // power-down from t = 0 is recognized as a power cycle.
        let mut ratings = Ratings::new(
            &circuit.netlist,
            &circuit.actives,
            circuit.gate_states(),
            &columns,
            Timing::Run,
        );
        ratings.seed_supplies(&row);
        ratings.seed_temperatures(&row, circuit.netlist.world());
        let inputs = Inputs::new(&circuit.netlist, &circuit.actives, &columns);
        let record = rows
            .map(|rows| Record::start(transient, &columns, rows, &row, &signals, &logic))
            .transpose()
            .map_err(fail)?;
        let breakpoints = Breakpoints::new(&circuit.netlist, transient.stop);
        let ranges = Ranges::start(&stores, &start.iterate.solution);
        let switches = budget
            .shortcut
            .then(|| shortcut::Switches::new(&circuit, &stores, &ratings, *transient))
            .filter(|switches| !switches.is_empty());
        let switch_log = Vec::new();
        let held = switches
            .as_ref()
            .map(|switches| Box::new(switches.start(&circuit, actives.cores(), &start.chips)));
        let accepted = Accepted {
            at: Time::ZERO,
            iterate: start.iterate,
            row,
            restart_row: None,
            past: Past::Start,
            ranges,
            chips: start.chips,
            levels: start.levels,
            reach: Time::ZERO,
            cycles,
            switches: held,
            #[cfg(feature = "rail-island")]
            island: rail::Past::default(),
        };
        let stats = RunStats {
            start_iterations: solver.solves.total(),
            ..RunStats::default()
        };
        let leaders = Leaders::new(&stores);
        let predictor = predict::Predictor::new(actives.cores());
        let joined = Arc::new(
            (actives.network())
                .map(orbe_net::Network::joined)
                .unwrap_or_default(),
        );
        let mut session = Session {
            circuit,
            columns,
            transient: *transient,
            budget,
            stores,
            breakpoints,
            actives,
            plan: Plan::RESTART,
            estimated: false,
            stats,
            leaders,
            solver,
            signals,
            logic,
            spi_edges: Vec::new(),
            edges: Vec::new(),
            edges_forgotten: 0,
            integrals,
            serial: Vec::new(),
            serial_forgotten: 0,
            i2c: Vec::new(),
            link: Vec::new(),
            display: Vec::new(),
            network: Vec::new(),
            network_forgotten: 0,
            joined,
            holders: Arc::default(),
            unanswered: BTreeSet::new(),
            unjoined: BTreeSet::new(),
            unmatched: BTreeSet::new(),
            alerted: BTreeSet::new(),
            record,
            warnings,
            ratings,
            across,
            inputs,
            predictor,
            declared: BTreeMap::new(),
            state: State::TAKEN,
            switches,
            switch_log,
            inside: None,
            delivered: Time::ZERO,
            #[cfg(feature = "island-check")]
            held: check::Held::default(),
        };
        session.state = session.solved(accepted, None);
        Ok(session)
    }

    /// Tests only: `open` with every transistor on full physics, as a batch run steps it.
    #[cfg(any(test, feature = "switch-shortcut"))]
    pub fn open_full(netlist: Netlist) -> Result<Session, Refused> {
        Session::open_with(netlist, BUDGET)
    }

    /// Tests only: `open_json` with every transistor on full physics, as a batch run steps it.
    #[cfg(any(test, feature = "switch-shortcut"))]
    pub fn open_json_full(json: &[u8], blobs: &Blobs) -> Result<Session, Refused> {
        let netlist = crate::netlist::parse_with(json, blobs).map_err(Refused::Invalid)?;
        Session::open_with(netlist, BUDGET)
    }

    /// When each switch entered the shortcut, a watch took it out, or a guard locked it,
    /// through the last accepted step.
    pub fn switch_log(&self) -> &[shortcut::SwitchEvent] {
        &self.switch_log
    }

    /// The guarded switches that entered the shortcut by the last accepted step and touch a
    /// column of `columns`, each once, in part order. A switch touches a column of itself, of a
    /// net one of its pins is on, of a pin on such a net, and of a part with a pin on one.
    /// Ground and every net an ideal source holds over it are left out of its nets, since every
    /// part that draws touches them.
    pub fn shortcut_touching(&self, columns: &[Ref]) -> Vec<Name> {
        let Some(switches) = &self.switches else {
            return Vec::new();
        };
        let entered: BTreeSet<&Name> = self
            .switch_log
            .iter()
            .filter(|event| matches!(event.change, shortcut::SwitchChange::Entered(_)))
            .map(|event| &event.part)
            .collect();
        switches
            .touching(&self.circuit.netlist, columns)
            .into_iter()
            .filter(|part| entered.contains(part))
            .collect()
    }

    /// Tests only: gives each rung of a restart solve one Newton iteration while `starve` is
    /// set, and its own budget back when it is not, so a test downstream can make the full
    /// physics solve of a probe inside a left-out edge fail.
    #[cfg(any(test, feature = "test-edge-fault"))]
    pub fn starve_restarts(&mut self, starve: bool) {
        self.budget.restart = match starve {
            true => 1,
            false => SESSION_BUDGET.restart,
        };
    }

    /// Tests only: each guarded switch's part and mode at the last accepted step, in part
    /// order. Empty on a session that runs none.
    #[cfg(any(test, feature = "switch-shortcut"))]
    pub fn switch_modes(&self) -> Vec<(Name, shortcut::Mode)> {
        let (Some(switches), State::Running { accepted, .. }) = (&self.switches, &self.state)
        else {
            return Vec::new();
        };
        switches
            .parts()
            .zip(accepted.switches().modes())
            .map(|(part, mode)| (self.circuit.netlist.part(part).name.clone(), mode))
            .collect()
    }

    /// Runs each guarded switch with a pin on one of `nets` on full physics, from the last
    /// accepted step, until a call with other nets. A switch a watch no longer covers enters
    /// again at the next accepted step where it may. The held step is solved again. A session
    /// with no switch, one that has ended, or one whose switches the call marks as they already
    /// stand, is left as it is. Inside the edges a restart flipped through, they first run on
    /// full physics from the restart to `now`.
    pub fn watch_switch_nets(&mut self, nets: &[Name]) -> Status {
        let ids: Vec<crate::netlist::NetId> = self
            .circuit
            .netlist
            .nets()
            .filter(|(_, name)| nets.contains(name))
            .map(|(id, _)| id)
            .collect();
        self.watch_switch_ids(&ids)
    }

    /// [`Self::watch_switch_nets`] on the nets through which a switch touches a column of
    /// `columns`, as [`Self::shortcut_touching`] says, so a wait for a condition on those
    /// columns reads full physics. An empty `columns` ends the watch.
    pub fn watch_switches_touching(&mut self, columns: &[Ref]) -> Status {
        let ids = match &self.switches {
            Some(switches) => switches.nets_touching(&self.circuit.netlist, columns),
            None => Vec::new(),
        };
        self.watch_switch_ids(&ids)
    }

    fn watch_switch_ids(&mut self, ids: &[crate::netlist::NetId]) -> Status {
        let (Some(switches), State::Running { accepted, .. }) = (&self.switches, &self.state)
        else {
            return self.status();
        };
        if !switches.watch_moves(accepted.switches(), ids) {
            return self.status();
        }
        let ran = self.run_inside();
        self.settle_inside(ran, Some(self.now()));
        if !matches!(self.state, State::Running { .. }) {
            return self.status();
        }
        let state = std::mem::replace(&mut self.state, State::TAKEN);
        let (Some(switches), State::Running { accepted, now, .. }) = (&self.switches, state) else {
            unreachable!("checked above");
        };
        let mut held = accepted.switches().clone();
        let changed = switches.watch(
            &mut held,
            &self.circuit,
            ids,
            accepted.at,
            &mut self.switch_log,
        );
        let accepted = match changed {
            false => Accepted {
                switches: Some(Box::new(held)),
                ..accepted
            },
            true => match restart_falling_back(
                switches,
                &self.circuit,
                &mut self.solver,
                &self.columns,
                &self.stores,
                &accepted,
                held,
                self.actives.cores(),
                &self.budget,
                &mut self.switch_log,
            ) {
                Ok(restarted) => restarted,
                Err(fault) => {
                    self.state = self.ended(accepted.at, accepted.row, End::Fault(fault));
                    return self.status();
                }
            },
        };
        self.state = self.solved(accepted, None);
        self.advance_to(now)
    }

    /// The time the session stands at. While it runs that is the latest time a call asked for,
    /// capped at `stop`, and t = 0 before any call. Once it has ended it is the last accepted step.
    pub fn now(&self) -> Time {
        match &self.state {
            State::Running { now, .. } => *now,
            State::Ended { at, .. } => *at,
        }
    }

    /// Whether the session stands on its last accepted step, or has ended. There [`Self::probe`]
    /// reads that step's row and solves nothing. Between steps it solves the columns at `now`.
    pub fn on_step(&self) -> bool {
        match &self.state {
            State::Running { accepted, now, .. } => *now == accepted.at,
            State::Ended { .. } => true,
        }
    }

    /// The world's schedules, with each change `set` appended.
    pub fn world(&self) -> &crate::world::World {
        self.circuit.netlist.world()
    }

    /// The settable level `field` of part `part`, such as a potentiometer's `position`, with each
    /// input `apply` appended. `None` when no part has that name or the part has no such level.
    pub fn part_level(
        &self,
        part: &crate::name::Name,
        field: &str,
    ) -> Option<crate::netlist::LevelField<'_>> {
        let netlist = &self.circuit.netlist;
        netlist.part(netlist.part_id(part)?).model.level(field)
    }

    /// The time the step after the last accepted one lands, which a call accepts once it
    /// reaches that time. Edges and bytes join the logs only on an accepted step, so none
    /// arrives before it. `None` once the session has ended. A call accepts no step inside the
    /// edges a held restart flipped through, so then it is no earlier than 1 ps after them.
    pub fn next_at(&self) -> Option<Time> {
        match &self.state {
            State::Running { next, .. } => Some(match self.held() {
                Some(inside) => next.at.max(Time::from_ps(inside.until.as_ps() + 1)),
                None => next.at,
            }),
            State::Ended { .. } => None,
        }
    }

    /// The last accepted step, which is `now` once the session has ended.
    pub(crate) fn accepted(&self) -> Time {
        match &self.state {
            State::Running { accepted, .. } => accepted.at,
            State::Ended { at, .. } => *at,
        }
    }

    pub fn status(&self) -> Status {
        match &self.state {
            State::Running { .. } => Status::Running,
            State::Ended { end: End::Stop, .. } => Status::Stopped,
            State::Ended {
                end: End::Fault(_), ..
            } => Status::Faulted,
        }
    }

    /// The warnings found so far. Once the session ends they are the ones `diagnostics.json`
    /// lists. While it runs, a `Pulses` record in flight is not yet counted, as with `leds`.
    ///
    /// Static warnings come first in that file's order, each with `t_ps` null. One
    /// `rating.current` or `rating.power` follows for each rated quantity that has gone
    /// over, and one for each sustained rating over now at the last accepted step, so a run
    /// that stops before a held overload crosses its filter still names it. Its `t_ps` is the
    /// first accepted step over. One `rating.temperature` follows for each part whose operating
    /// temperature the world's schedule has left while the part was powered, by the last
    /// accepted step. `peak` and `peak_ps` run through the last accepted step. `over_ps` runs through that step, not to `now`. A
    /// step that is over adds its time when the next step is accepted, so a quantity first over
    /// on the last accepted step reads 0. The fault that ends a run is [`Self::fault`].
    /// `trace.row_interpolated` is absent. It names a grid row, and only a recorded trace
    /// has those rows.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut found = self.warnings.clone();
        found.extend(self.ratings.now(None, None));
        found.extend(
            self.ratings
                .temperatures(self.circuit.netlist.world(), None, None),
        );
        found.extend_from_slice(self.inputs.findings());
        found.extend(self.actives.warnings(&self.circuit, self.accepted()));
        crate::run_folder::sort_diagnostics(&mut found);
        found
    }

    /// Each `rating.*` warning through `probe`, and each sustained rating over now there, as
    /// one whose `held_ps` is set. Between accepted steps the probe is a sample, solved with
    /// the drive the cores now hold, and it is not kept. At an accepted step the warnings are
    /// that step's. At t = 0 the only accepted row is the operating point, which is no
    /// sample, so the warnings are those of the step after it, the first sample. A session
    /// that faulted there has none. A warning's `over_ps` runs through the probe, so a
    /// quantity still over there counts its time up to it. Each `rating.temperature` follows,
    /// through the probe after the last accepted step and through that step otherwise.
    ///
    /// A rating that turned between the last accepted step and the probe turned where an
    /// accepted step there would find it, in rows solved inside the step, so a session reads
    /// the times a run writes.
    pub fn over_ratings(&self, probe: &Probe<'_>) -> Vec<Diagnostic> {
        let (point, first, span) = self.rating_probe(probe);
        let mut rows = span.as_ref().map(SpanRows::new);
        let mut found = self.ratings.now(point, as_rows(&mut rows));
        if first {
            found.iter_mut().for_each(no_time);
        }
        let after = match &self.state {
            State::Running { accepted, .. } if probe.at() > accepted.at => {
                Some((probe.at(), probe.values()))
            }
            _ => None,
        };
        found.extend(
            self.ratings
                .temperatures(self.world(), after, as_rows(&mut rows)),
        );
        found
    }

    /// Each chip supply pin's visits below its minimum through `probe`, read as
    /// [`Self::over_ratings`] reads it. A session that lists `rating.supply_low` compares two of
    /// these to tell an episode it has not listed from one it has.
    pub fn supply_marks(&self, probe: &Probe<'_>) -> Vec<SupplyMark> {
        let (point, _, span) = self.rating_probe(probe);
        let mut rows = span.as_ref().map(SpanRows::new);
        self.ratings.supply_marks(point, as_rows(&mut rows))
    }

    /// Where [`Self::over_ratings`] samples `probe`: its own row after the last accepted step, or
    /// the first step's row at t = 0, which is then `true`. The span from the last accepted step
    /// holds the rows inside the step to the sample.
    fn rating_probe<'a>(
        &'a self,
        probe: &'a Probe<'_>,
    ) -> (Option<Sample<'a>>, bool, Option<Span<'a>>) {
        let cores = self.actives.cores();
        match &self.state {
            // A held restart can stand past its landing, where no span reaches.
            State::Running { accepted, next, .. } if probe.at() > accepted.at => (
                Some((probe.at(), probe.values(), cores, &accepted.chips)),
                false,
                (probe.at() <= next.at).then(|| self.span(accepted, next)),
            ),
            State::Running { accepted, next, .. } if accepted.at == Time::ZERO => (
                Some((next.at, &next.row, cores, &accepted.chips)),
                true,
                Some(self.span(accepted, next)),
            ),
            _ => (None, false, None),
        }
    }

    /// The error that ended a faulted session. `None` while it runs and once it stops.
    pub fn fault(&self) -> Option<&Diagnostic> {
        match &self.state {
            State::Ended {
                end: End::Fault(fault),
                ..
            } => Some(fault),
            _ => None,
        }
    }

    /// Accepts every step that lands at or before `to`, and `stop` caps `to`. A step that lands
    /// at `to` itself waits while an input [`Self::declare`] declared there has not landed, so
    /// that input lands at `to`. A running session
    /// then stands at `to`, and a time at or before `now` does nothing. A fault ends the session
    /// at its last accepted step. Then the log holds every byte whose stop bit ended by the last
    /// accepted step, and a byte whose stop bit ends at `to` when the call waits there for a
    /// declared input.
    ///
    /// A call that stands inside the edges a restart flipped the guarded switches through holds
    /// that restart: it accepts no step after it until a call passes the edges, as the crate's
    /// `shortcut` module says.
    pub fn advance_to(&mut self, to: Time) -> Status {
        let to = to.min(self.transient.stop);
        if self
            .inside
            .as_ref()
            .is_some_and(|inside| inside.holding && to > inside.until)
        {
            self.inside = None;
        }
        let mut state = std::mem::replace(&mut self.state, State::TAKEN);
        loop {
            state = match state {
                State::Running { accepted, next, .. }
                    if (next.at < to || next.at == to && !self.declared.contains_key(&to))
                        && !self.holds(&accepted) =>
                {
                    self.accept(accepted, next, to)
                }
                _ => break,
            };
        }
        if let State::Running { now, .. } = &mut state {
            *now = (*now).max(to);
        }
        if let State::Running { accepted, next, .. } = &state
            && to < self.transient.stop
        {
            let latest = next.at.max(accepted.reach);
            let before = latest.as_ps().saturating_sub(self.transient.max_step);
            debug_assert!(
                self.actives.kept().all(|kept| kept.as_ps() >= before),
                "an input after a call runs no core again over more than one step limit"
            );
        }
        self.state = state;
        let through = self.serial_through().max(self.delivered);
        self.delivered = through;
        self.serial.extend(self.actives.deliver(through));
        let records = self.actives.records();
        let rows = self.actives.rows();
        let held = self.actives.net_rows();
        if let Some(last) = held.last() {
            self.joined = Arc::clone(&last.joined);
            self.holders = Arc::clone(&last.holders);
        }
        let network: Vec<NetworkRow> = (held.into_iter())
            .map(|held| NetworkRow {
                part: (held.holder).and_then(|slot| self.actives.station_part(&self.circuit, slot)),
                row: held.row,
            })
            .collect();
        self.note_network(&network);
        self.network.extend(network);
        if self.record.is_some() {
            self.i2c.extend(self.actives.phases());
            self.link.extend(records);
            self.display.extend(rows);
        } else {
            self.actives.phases().for_each(drop);
        }
        self.status()
    }

    /// Where this call delivers serial. A declared input holds the landing at `now`, and a byte
    /// whose stop bit ends there is already queued. Delivering it before the input lands puts
    /// it in the step that is waiting. The accept then finds it delivered.
    fn serial_through(&self) -> Time {
        match &self.state {
            State::Running {
                accepted,
                now,
                next,
            } if *now > accepted.at && next.at == *now && self.declared.contains_key(now) => *now,
            _ => self.accepted(),
        }
    }

    /// What the network did at or before the last accepted step, in the order it did it, that
    /// [`Session::forget_network`] has not dropped. Empty when the netlist has no `network`.
    #[cfg(test)]
    pub fn network_rows(&self) -> Vec<orbe_net::Row> {
        self.network.iter().map(|held| held.row.clone()).collect()
    }

    /// What the network did, as [`Session::network_rows`] gives it, each row with its part.
    #[cfg(test)]
    pub fn network_parts(&self) -> &[NetworkRow] {
        &self.network
    }

    /// Every network row after the `read` first ones, through the last accepted step, and the
    /// count past them, as [`Session::serial_since`] reads bytes. `None` when `read` is before
    /// a row `forget_network` dropped.
    pub fn network_since(&self, read: u64) -> Option<(&[NetworkRow], u64)> {
        if self.record.is_some() {
            read_retained(&self.network, self.network_forgotten, read)
        } else {
            read_drained(&self.network, self.network_forgotten, read)
        }
    }

    /// Forgets the network rows before `read`, as [`Session::forget_serial`] forgets bytes. A
    /// recorded run still writes every row to `network.jsonl`.
    pub fn forget_network(&mut self, read: u64) {
        if self.record.is_some() {
            let len = self.network.len();
            raise_floor(&mut self.network_forgotten, len, read);
        } else {
            forget_prefix(&mut self.network, &mut self.network_forgotten, read);
        }
    }

    /// The part of each chip with a radio on the air, in the order the engine keeps them.
    pub fn radios(&self) -> Vec<&str> {
        (self.actives.radios().into_iter())
            .filter_map(|slot| self.circuit.actives[slot].part)
            .map(|part| self.circuit.netlist.part(part).name.as_str())
            .collect()
    }

    /// The address of the chip `part`'s radio on the network through the last accepted step:
    /// that of the station it last joined as, while it still holds the station and the station
    /// has joined. `None` while it has no address there.
    pub fn joined_ip(&self, part: &str) -> Option<std::net::Ipv4Addr> {
        let slot = (self.actives.radios().into_iter()).find(|&slot| {
            (self.circuit.actives[slot].part)
                .is_some_and(|p| self.circuit.netlist.part(p).name.as_str() == part)
        })?;
        let sta = self.holders.held(slot)?;
        self.joined.ip(orbe_net::Mac(sta))
    }

    /// Whether the access point is up through the last accepted step. `false` when the
    /// netlist has no `network`.
    pub fn network_up(&self) -> bool {
        self.joined.up
    }

    /// The part whose chip's radio opened the MQTT client `client`.
    pub fn mqtt_opener(&self, client: &orbe_net::MqttClientInfo) -> Option<Name> {
        let slot = self.actives.mqtt_opener(client.sta.0, &client.client_id)?;
        self.actives.station_part(&self.circuit, slot)
    }

    /// Takes the access point up or down now, as [`orbe_net::Network::set_up`] does. Going
    /// down, it deauthenticates every station. The held step is then solved again, and the
    /// status says whether that solve ended the session.
    pub fn set_network_up(&mut self, up: bool) -> Result<Applied, NetworkReject> {
        self.network_now()?;
        self.run_network_inside();
        let now = self.network_now()?;
        let accepted = self.accepted();
        let world = self.circuit.netlist.world();
        self.actives
            .with_network_twin(world, accepted, |net| net.set_up(now, up))
            .ok_or(NetworkReject::NoNetwork)?;
        self.actives.stage_network_rows_already_due();
        Ok(self.resettle(now))
    }

    /// Sets the signal each station hears from the access point, and it hears from them, from
    /// now on, in dBm from -100 to -20. The held step is then solved again, and the status says
    /// whether that solve ended the session.
    pub fn set_network_rssi(&mut self, rssi_dbm: i8) -> Result<Applied, NetworkReject> {
        if !crate::air::RSSI_DBM.contains(&rssi_dbm) {
            return Err(NetworkReject::Rssi);
        }
        self.network_now()?;
        self.run_network_inside();
        let now = self.network_now()?;
        let accepted = self.accepted();
        let world = self.circuit.netlist.world();
        self.actives
            .with_net_twin(world, accepted, |net| net.set_signal(rssi_dbm))
            .ok_or(NetworkReject::NoNetwork)?;
        Ok(self.resettle(now))
    }

    /// The signal stations hear from the access point now, in dBm, when there is one.
    pub fn network_rssi(&self) -> Option<i8> {
        self.actives.net_signal().map(|signal| signal.rssi_dbm)
    }

    fn network_now(&self) -> Result<Time, NetworkReject> {
        match &self.state {
            State::Running { now, .. } => Ok(*now),
            State::Ended { .. } => Err(NetworkReject::Ended),
        }
    }

    /// Inside the edges a held restart flipped through, runs them on full physics from the
    /// restart to `now`, as a network event there takes them, when there is a network.
    fn run_network_inside(&mut self) {
        if self.actives.network().is_some() {
            let ran = self.run_inside();
            self.settle_inside(ran, Some(self.now()));
        }
    }

    /// Completed HTTP exchanges the router recorded, in order. Empty when the netlist has no
    /// `network`. Each `body` is the request body.
    pub fn http_log(&self) -> &[orbe_net::HttpRecord] {
        match self.actives.network() {
            Some(network) => network.http_requests(),
            None => &[],
        }
    }

    /// How many HTTP exchanges the router has recorded.
    pub fn http_count(&self) -> usize {
        self.http_log().len()
    }

    /// The last HTTP exchange the router recorded.
    pub fn http_last(&self) -> Option<&orbe_net::HttpRecord> {
        self.http_log().last()
    }

    /// The request body of the last HTTP exchange.
    #[cfg(test)]
    pub fn http_last_body(&self) -> Option<&[u8]> {
        self.http_last().map(|record| record.body.as_slice())
    }

    /// The latest payload published on each MQTT topic, when the broker is on.
    pub fn mqtt_topics(&self) -> Option<&BTreeMap<String, Vec<u8>>> {
        self.actives
            .network()
            .and_then(orbe_net::Network::mqtt_topics)
    }

    /// The latest payload published on `topic`.
    pub fn mqtt_topic(&self, topic: &str) -> Option<&[u8]> {
        self.actives.network().and_then(|net| net.mqtt_topic(topic))
    }

    /// The retained payload a later subscriber is given for `topic`. A live publish without
    /// `RETAIN` does not change it.
    pub fn mqtt_retained(&self, topic: &str) -> Option<&[u8]> {
        self.actives
            .network()
            .and_then(|net| net.mqtt_retained(topic))
    }

    /// Connected MQTT clients, in connection order. Empty when the broker is off.
    pub fn mqtt_clients(&self) -> Vec<orbe_net::MqttClientInfo> {
        self.actives
            .network()
            .map(orbe_net::Network::mqtt_clients)
            .unwrap_or_default()
    }

    /// Publishes `payload` on `topic` at the session's current time, QoS 0, with `RETAIN` set
    /// when `retain` is. The network runs every deadline up to that time first, so a row it
    /// still owed comes before this one. Matching subscribers get it, and the topic's latest
    /// payload updates. With `retain`, a later subscriber is given it too, and an empty payload
    /// clears the retained one, as MQTT 3.1.1 section 3.3.1.3 says. Both the committed network
    /// and the copy run ahead take the same publish. A row at a time already delivered is
    /// staged now, because the next delivery would drop it. The held step is then solved again,
    /// and the status says whether that solve ended the session.
    pub fn mqtt_publish(
        &mut self,
        topic: &str,
        payload: &[u8],
        retain: bool,
    ) -> Result<Applied, MqttPublishReject> {
        if matches!(self.state, State::Running { .. }) {
            self.run_network_inside();
        }
        let (accepted_at, now) = match &self.state {
            State::Running { accepted, now, .. } => (accepted.at, *now),
            State::Ended { .. } => return Err(MqttPublishReject::Ended),
        };
        let world = self.circuit.netlist.world();
        let published = self.actives.with_network_twin(world, accepted_at, |net| {
            net.mqtt_publish(now, topic, payload, retain)
        });
        let Some(published) = published else {
            return Err(MqttPublishReject::NoNetwork);
        };
        self.actives.stage_network_rows_already_due();
        let applied = self.resettle(now);
        published.map_err(MqttPublishReject::Broker)?;
        Ok(applied)
    }

    /// One `network.http` warning per method, host and path that got 404 or 405, one
    /// `network.tls` warning per host whose client sent an alert, one `network.dns` warning per
    /// name the DNS does not answer, and one `network.join` warning per station whose WPA2
    /// handshake timed out. Each is at the first row's time.
    fn note_network(&mut self, rows: &[NetworkRow]) {
        for NetworkRow { row, part } in rows {
            let part = || part.clone().map(crate::name::Ref::Part);
            match &row.event {
                orbe_net::Event::Http {
                    method,
                    host,
                    path,
                    status,
                    ..
                } if *status == 404 || *status == 405 => {
                    let key = (method.clone(), host.clone(), path.clone());
                    if self.unmatched.insert(key) {
                        self.warnings.push(Diagnostic::NetworkHttp {
                            at: row.at,
                            method: method.clone(),
                            host: host.clone(),
                            path: path.clone(),
                            status: *status,
                        });
                    }
                }
                orbe_net::Event::TlsAlert {
                    host,
                    by: orbe_net::By::Station,
                    ..
                } if self.alerted.insert(host.clone()) => {
                    self.warnings.push(Diagnostic::NetworkTls {
                        at: row.at,
                        host: host.clone(),
                    });
                }
                orbe_net::Event::NxDomain { name, .. } if self.unanswered.insert(name.clone()) => {
                    self.warnings.push(Diagnostic::NetworkDns {
                        at: row.at,
                        part: part(),
                        name: name.clone(),
                    });
                }
                orbe_net::Event::Deauth {
                    sta,
                    reason: FOURWAY_HANDSHAKE_TIMEOUT,
                    ..
                }
                | orbe_net::Event::Disassoc {
                    sta,
                    reason: FOURWAY_HANDSHAKE_TIMEOUT,
                    ..
                } if self.unjoined.insert(sta.0) => {
                    self.warnings.push(Diagnostic::NetworkJoin {
                        at: row.at,
                        part: part(),
                    });
                }
                _ => {}
            }
        }
    }

    /// Every analog column at `now`. On an accepted step it is that step's row. Between steps it
    /// is solved from the last accepted step the way a row is, so at a row time it is that row.
    /// The integrals run from t = 0 to that time. Between steps they add the trapezoid from the
    /// accepted step to these values, and that piece is not stored. Inside a step the rail
    /// island took, they add what a step of the island to `now` would: the trapezoid through
    /// its rows and the members' departure from it.
    ///
    /// Inside the edges a held restart flipped the guarded switches through, the columns are
    /// solved on full physics, as [`Self::edge_row`] says, as a row there would have been. When
    /// that solve fails the error is its fault, and the session is left as it stood.
    pub fn probe(&self) -> Result<Probe<'_>, Diagnostic> {
        let (at, values, interpolated, integrals) = match &self.state {
            State::Running {
                accepted,
                now,
                next,
            } if *now > accepted.at => {
                let held = self.held();
                #[cfg(feature = "rail-island")]
                if held.is_none()
                    && let Some((values, integrals)) = self.island_probe(accepted, next, *now)
                {
                    return Ok(Probe {
                        at: *now,
                        columns: &self.columns,
                        values,
                        interpolated: false,
                        integrals,
                    });
                }
                let (values, interpolated) = if let Some(inside) = held {
                    (self.edge_row(&inside.left, accepted, *now)?, false)
                } else if *now == next.at {
                    // A step held at `now` for a declared input is the probe's solve, done once.
                    (next.row.clone(), false)
                } else {
                    debug_assert!(
                        *now < next.at,
                        "only a held restart stands past its landing"
                    );
                    match self.span(accepted, next).probe(*now) {
                        Probed::Solved(values) => (values, false),
                        Probed::Interpolated(values) => (values, true),
                    }
                };
                let mut integrals = self.integrals.clone();
                let from = next.from().unwrap_or(accepted);
                let left = from.restart_row.as_ref().unwrap_or(&from.row);
                trapezoid(&mut integrals, (accepted.at, left), (*now, &values));
                (*now, values, interpolated, integrals)
            }
            State::Running { accepted, .. } => (
                accepted.at,
                accepted.row.clone(),
                false,
                self.integrals.clone(),
            ),
            State::Ended { at, row, .. } => (*at, row.clone(), false, self.integrals.clone()),
        };
        Ok(Probe {
            at,
            columns: &self.columns,
            values,
            interpolated,
            integrals,
        })
    }

    /// [`Self::probe`]'s values and integrals at `now`, after `accepted` and up to `next`, a step
    /// the rail island took: the step to `now` solved as [`Span::probe`] solves it, or the
    /// landing itself at its own time, and its rows and departures read as a landing's are, on
    /// a scratch solver. `None` where the island did not take `next`, or where neither solve
    /// converges, so the probe reads as it does on any step.
    #[cfg(feature = "rail-island")]
    fn island_probe(
        &self,
        accepted: &Accepted,
        next: &Landing,
        now: Time,
    ) -> Option<(Vec<Finite>, Vec<f64>)> {
        next.island?;
        let circuit = &self.circuit;
        let cores = self.actives.cores();
        let from = next.from().unwrap_or(accepted);
        let solve = |start: &Iterate| {
            let mut solver = self.solver.scratch();
            let h = now.as_ps() - from.at.as_ps();
            let budget = self.budget.row;
            let converged = attempt(
                circuit,
                &mut solver,
                from,
                cores,
                h,
                start,
                Formula::STEP,
                budget,
            );
            let converged = converged.ok()?;
            let row = observe::row(
                circuit,
                &self.columns,
                &converged.iterate.solution,
                now,
                Side::Before,
            );
            Some((row.ok()?, converged, solver))
        };
        let (values, converged, mut solver, fresh) = match now == next.at {
            true => (
                next.row.clone(),
                next.converged.clone(),
                self.solver.scratch(),
                false,
            ),
            false => {
                let (values, converged, solver) =
                    solve(&from.iterate).or_else(|| solve(&next.converged.iterate))?;
                (values, converged, solver, true)
            }
        };
        let (found, _) = island_rows::rows(
            island_rows::Step {
                circuit,
                columns: &self.columns,
                stores: &self.stores,
                from,
                cores,
                to: (now, &converged),
                budget: self.budget.row,
            },
            &mut solver,
            fresh,
            false,
            &mut RunStats::default(),
        );
        let inside = match found {
            island_rows::Found::Rows(inside) => inside,
            island_rows::Found::Flipped(..) => unreachable!("rows that watch no level"),
            // Rows that cannot carry the step to `now` leave it to plain BDF2's steps, as the
            // run leaves a step its rows refuse.
            island_rows::Found::Refused => return self.plain_probe(from, now, &mut solver),
        };
        let mut integrals = self.integrals.clone();
        let mut left = (from.at, &from.restart_row.as_ref().unwrap_or(&from.row)[..]);
        for (at, row) in &inside.rows {
            trapezoid(&mut integrals, left, (*at, row));
            left = (*at, row);
        }
        trapezoid(&mut integrals, left, (now, &values));
        inside.add_to(&mut integrals);
        Some((values, integrals))
    }

    /// [`Self::island_probe`]'s values and integrals at `now`, after `from`, where the island's
    /// rows refuse the step there: the step taken in plain BDF2 steps on `solver`, and its
    /// integrals the trapezoid through their rows. `None` where those steps fail.
    #[cfg(feature = "rail-island")]
    fn plain_probe(
        &self,
        from: &Accepted,
        now: Time,
        solver: &mut crate::mna::Solver,
    ) -> Option<(Vec<Finite>, Vec<f64>)> {
        let circuit = &self.circuit;
        let mut integrals = self.integrals.clone();
        let mut left = (
            from.at,
            from.restart_row.as_ref().unwrap_or(&from.row).clone(),
        );
        island_rows::plain(
            (circuit, &self.stores),
            from,
            self.actives.cores(),
            now,
            solver,
            (self.transient.max_step, self.budget.step),
            |at, x| {
                let row = observe::row(circuit, &self.columns, x, at, Side::Before).ok()?;
                trapezoid(&mut integrals, (left.0, &left.1), (at, &row));
                left = (at, row);
                Some(())
            },
        )?;
        Some((left.1, integrals))
    }

    /// The row at `at` inside the edges `left` says the guarded switches flipped through at the
    /// restart `from`, which the session holds. An error is the fault of the solve that failed,
    /// as the run would report it.
    ///
    /// Full physics solves it: a restart there that holds each flipped switch's capacitances at
    /// their voltages in the step's end before it, as an edge's restart holds every
    /// capacitance, then steps to `at` under the run's error control. Nothing else lands inside
    /// the edges, so the chips hold what they held at `from`. The run itself, and every row and
    /// warning it writes, stays as it is, so a session split into calls still writes what one
    /// run writes.
    #[cold]
    #[inline(never)]
    fn edge_row(
        &self,
        left: &shortcut::LeftOut,
        from: &Accepted,
        at: Time,
    ) -> Result<Vec<Finite>, Diagnostic> {
        debug_assert!(left.at == from.at && left.at < at);
        let circuit = &self.circuit;
        let cores = self.actives.cores();
        let mut solver = self.solver.scratch();
        let conditions = Conditions {
            at: left.at,
            history: History::Restart {
                previous: &left.step.solution,
            },
            chips: &from.chips,
            cores,
            dropped: &left.dropped,
            ..Conditions::NOMINAL
        };
        let iterate = op::climb(circuit, &mut solver, conditions, left.step.clone(), |_| {
            self.budget.restart
        })?;
        // The restart's first step, as `accept` sets it.
        let stores = &self.stores;
        let ranges = from.ranges.with(stores, &iterate.solution);
        let smooth = stores.smooth(&left.step.solution, &iterate.solution);
        let (ranges, mut plan) = match (&left.before, smooth) {
            (Some((before, h_before)), false) => {
                let ranges = ranges.answer(stores, &left.step.solution, &iterate.solution, left.at);
                let (estimate, _) = stores.restart_step(
                    (&left.step.solution, &iterate.solution),
                    (before, *h_before),
                    &ranges,
                    left.at,
                );
                (ranges, Plan::driven(estimate, self.transient.max_step))
            }
            _ => (ranges, Plan::RESTART),
        };
        let mut point = Accepted {
            at: left.at,
            ranges,
            iterate,
            row: Vec::new(),
            restart_row: None,
            past: Past::Start,
            chips: from.chips.clone(),
            levels: from.levels.clone(),
            reach: from.reach,
            cycles: from.cycles.clone(),
            switches: Some(Box::new(left.open())),
            #[cfg(feature = "rail-island")]
            island: rail::Past::default(),
        };
        // Newton iterations over every stalled attempt since the last step, as a run counts them.
        let mut iterations = 0;
        loop {
            let h = plan.h.min(at.as_ps() - point.at.as_ps());
            let converged = match attempt(
                circuit,
                &mut solver,
                &point,
                cores,
                h,
                &point.iterate,
                Formula::STEP,
                self.budget.step,
            ) {
                Ok(converged) => converged,
                Err(Failure::Stalled(stall)) => {
                    iterations += stall.iterations;
                    if let Some(halved) = Plan::halve(h) {
                        plan = halved;
                        continue;
                    }
                    return Err(Diagnostic::SolverConvergence {
                        at: point.at,
                        unknown: stall.offender.describe(circuit),
                        iterations,
                        gmin: None,
                        source_scale: 1.0,
                        solve: Solve::Step { step_ps: h },
                    });
                }
                Err(Failure::Singular { row }) => {
                    return Err(Diagnostic::SolverSingular {
                        at: Time::from_ps(point.at.as_ps() + h),
                        unknown: circuit.layout.describe(&circuit.netlist, row),
                    });
                }
                Err(Failure::NonFinite { row }) => {
                    return Err(Diagnostic::SolverNonFinite {
                        at: Time::from_ps(point.at.as_ps() + h),
                        unknown: circuit.layout.describe(&circuit.netlist, row),
                    });
                }
            };
            let step = (&converged.iterate.solution, &converged.moved[..]);
            let last = &point.iterate.solution;
            // No store skipped reads as `lte::error`, which keeps the step as its one caller.
            let none;
            let skip = match point.switches().skip.is_empty() {
                true => {
                    none = vec![false; self.stores.len()];
                    &none
                }
                false => &point.switches().skip,
            };
            let error = lte::error_skipping(
                &self.stores,
                &point.past,
                point.at,
                last,
                h,
                step,
                &point.ranges,
                skip,
            );
            if error.ratio > 1.0 && h > 1 {
                plan = Plan::rejected(h, error.ratio, error.order);
                continue;
            }
            if h == plan.h {
                plan = Plan::accepted(h, error.ratio, error.order, self.transient.max_step);
            }
            let keep = h.saturating_mul(2) >= plan.h;
            let landed = Time::from_ps(point.at.as_ps() + h);
            point = Accepted {
                at: landed,
                ranges: point.ranges.with(&self.stores, &converged.iterate.solution),
                past: point.past.advance(point.at, point.iterate.solution, keep),
                iterate: converged.iterate,
                ..point
            };
            iterations = 0;
            if landed == at {
                return observe::observe(
                    circuit,
                    &self.columns,
                    &point.iterate.solution,
                    at,
                    Side::Before,
                );
            }
        }
    }

    /// Each chip signal, a `Ref::Logic`, chips in part order.
    pub fn signals(&self) -> &[Ref] {
        &self.signals
    }

    /// Puts each SPI master burst on the net of chip signal `signal`, an index in
    /// [`Self::signals`], on its edges from the last accepted step on, as a wait for a level
    /// there needs. `None` puts them back on records. A master that sends no records, or whose
    /// `SCK` and `MOSI` are not on that net, stays as it is.
    pub fn watch_edges(&mut self, signal: Option<usize>) {
        let State::Running { now, .. } = &self.state else {
            return;
        };
        let now = *now;
        let want = signal
            .and_then(|k| self.signal_net(k))
            .map(|net| crate::mcu::atmega328p::spi_masters_on(&self.circuit.actives, net))
            .unwrap_or_default();
        if want == self.spi_edges {
            return;
        }
        let accepted = self.accepted();
        let (off, on): (Vec<usize>, Vec<usize>) = (
            (self.spi_edges.iter().copied())
                .filter(|k| !want.contains(k))
                .collect(),
            want.iter()
                .copied()
                .filter(|k| !self.spi_edges.contains(k))
                .collect(),
        );
        self.actives.spi_edges(&self.circuit, accepted, &off, false);
        self.actives.spi_edges(&self.circuit, accepted, &on, true);
        self.spi_edges = want;
        let _ = self.resettle(now);
    }

    /// The net of chip signal `signal`, the part's pin of that name.
    fn signal_net(&self, signal: usize) -> Option<crate::netlist::NetId> {
        let Ref::Logic(part, pin) = self.signals.get(signal)? else {
            return None;
        };
        let netlist = &self.circuit.netlist;
        let model = &netlist.part(netlist.part_id(part)?).model;
        let k = (model.pin_names().iter()).position(|&name| name == pin.as_str())?;
        model.pins().get(k).copied()
    }

    /// The level of each chip signal at `now`, in the order of `signals`, with no solve. They
    /// are the levels `logic.vcd` holds there.
    pub fn levels(&self) -> &[Level] {
        &self.logic
    }

    /// The level of a chip signal, a `Ref::Logic`, at `now`, with no solve. It is the level
    /// `logic.vcd` holds there. `None` for any other ref.
    pub fn level(&self, signal: &Ref) -> Option<Level> {
        let k = self.signals.iter().position(|s| s == signal)?;
        Some(self.logic[k])
    }

    /// The cursor past every chip-signal change so far. `levels` at the same time is the t = 0
    /// levels with every change before this cursor applied.
    pub fn edge_cursor(&self) -> EdgeCursor {
        let count = match &self.record {
            Some(record) => record.changes().len() as u64,
            None => self.edges_forgotten + self.edges.len() as u64,
        };
        EdgeCursor(count)
    }

    /// Every chip-signal change after the ones `cursor` has read, up to the last accepted step,
    /// and the cursor past them. The changes are the ones `logic.vcd` holds, in signal order
    /// within one time. The levels at t = 0 are not changes. Solves nothing. A cursor past the
    /// end reads nothing and stays. `None` when `cursor` is before a change `forget_edges` forgot.
    pub fn edges_since(&self, cursor: EdgeCursor) -> Option<(&[Change], EdgeCursor)> {
        let cursor = u64::from(cursor);
        let read = match &self.record {
            Some(record) => read_retained(record.changes(), self.edges_forgotten, cursor),
            None => read_drained(&self.edges, self.edges_forgotten, cursor),
        };
        read.map(|(changes, end)| (changes, EdgeCursor(end)))
    }

    /// Forgets the chip-signal changes before `cursor`. An unrecorded session drains them. A
    /// recorded session only raises the read floor, because `logic.vcd` is written from the
    /// same list. Cursors keep counting from the first change. A later `edges_since` is
    /// unchanged except on a cursor before `cursor`.
    pub fn forget_edges(&mut self, cursor: EdgeCursor) {
        let cursor = u64::from(cursor);
        let len = self.record.as_ref().map(|record| record.changes().len());
        if let Some(len) = len {
            raise_floor(&mut self.edges_forgotten, len, cursor);
        } else {
            forget_prefix(&mut self.edges, &mut self.edges_forgotten, cursor);
        }
    }

    /// The display part `part` as it stands after the last accepted step, which is its state at
    /// `now`. `None` when `part` is no display part.
    pub fn display(&self, part: &Name) -> Option<Display<'_>> {
        let k = self
            .actives
            .displays()
            .iter()
            .position(|name| name == part)?;
        let screen = self.actives.screens().nth(k)?;
        Some(Display { screen })
    }

    /// The shaft angle of `part`, in degrees, at [`now`](Self::now). `None` when `part` is
    /// not a servo. The shaft keeps moving between stops, so the angle is where it is at the
    /// read and not where it was at the last stop.
    pub fn angle(&self, part: &Name) -> Option<f64> {
        self.actives.horn_degrees(part, self.now())
    }

    /// The LED chain `part` as it stands after the last accepted step, which is its colours at
    /// `now`. `None` when `part` is no chain.
    pub fn leds(&self, part: &Name) -> Option<Leds<'_>> {
        let k = self
            .actives
            .led_names()
            .iter()
            .position(|name| name == part)?;
        let chain = self.actives.chains().nth(k)?;
        Some(Leds { chain })
    }

    /// Each USART, chips in part order, then each chip's in datasheet order: the part's name and
    /// the USART's, such as `USART0`. A `SerialByte`'s `usart` indexes this.
    pub fn usarts(&self) -> &[(Name, &'static str)] {
        self.actives.usarts()
    }

    /// Every byte a USART sent after the ones `cursor` has read, up to the last whose stop bit
    /// ended at or before the last accepted step, and the cursor past them. The end of a stop bit
    /// is a stop of its core, so a byte appears once a call reaches the end of its stop bit,
    /// including a call that waits there for a declared input, and once the session has ended
    /// every byte that ended by `now` is here. The bytes are in the order their stop bits ended,
    /// then by part name, USART index and send order. On one USART that is the order they started.
    /// Solves nothing. A cursor past the end, from another session or a count the caller made,
    /// reads nothing and stays.
    /// `None` when `cursor` is before a byte `forget_serial` dropped.
    pub fn serial_since(&self, cursor: SerialCursor) -> Option<(&[SerialByte], SerialCursor)> {
        let cursor = u64::from(cursor);
        let read = if self.record.is_some() {
            read_retained(&self.serial, self.serial_forgotten, cursor)
        } else {
            read_drained(&self.serial, self.serial_forgotten, cursor)
        };
        read.map(|(bytes, end)| (bytes, SerialCursor(end)))
    }

    /// Forgets the serial bytes before `cursor`. An unrecorded session drains them. A recorded
    /// session only raises the read floor over the one list. Cursors keep counting from the
    /// first byte. A later `serial_since` is unchanged except on a cursor before `cursor`. A
    /// recorded run still writes every delivered byte to `serial.csv`.
    pub fn forget_serial(&mut self, cursor: SerialCursor) {
        let cursor = u64::from(cursor);
        if self.record.is_some() {
            let len = self.serial.len();
            raise_floor(&mut self.serial_forgotten, len, cursor);
        } else {
            forget_prefix(&mut self.serial, &mut self.serial_forgotten, cursor);
        }
    }

    /// The observations and trace of a recorded session advanced to its end, and its warnings,
    /// ratings and fault in `diagnostics`. The trace holds the serial log when a chip has a USART,
    /// the TWI phases when a chip has a TWI, and the records when a chip can send records of its
    /// own.
    pub(crate) fn outcome(self, diagnostics: &mut Vec<Diagnostic>) -> Outcome {
        let (State::Ended { at, row, end }, Some(record)) = (self.state, self.record) else {
            unreachable!("a recorded run finishes once it has ended");
        };
        diagnostics.extend(self.warnings);
        diagnostics.extend(self.ratings.now(None, None));
        diagnostics.extend(
            self.ratings
                .temperatures(self.circuit.netlist.world(), None, None),
        );
        diagnostics.extend_from_slice(self.inputs.findings());
        diagnostics.extend(self.actives.warnings(&self.circuit, at));
        let (mut observations, mut trace) =
            record.finish(&self.circuit.netlist, at, &row, diagnostics);
        let usarts = self.actives.usarts();
        if !usarts.is_empty() {
            trace.attach_serial(Delivered::new(usarts.to_vec(), self.serial));
        }
        let twis = self.actives.twis();
        if !twis.is_empty() {
            trace.attach_i2c(I2c::new(twis.to_vec(), self.i2c));
        }
        if self.actives.links() {
            let senders = self.actives.senders();
            trace.attach_link(Link::new(senders.to_vec(), self.link));
        }
        let names = self.actives.displays();
        if !names.is_empty() {
            let parts = names
                .iter()
                .zip(self.actives.screens())
                .map(|(name, screen)| {
                    let view = screen.view();
                    let panel = crate::display::panel(screen.shows(), view);
                    (name.clone(), panel, crate::display::frame(view).to_vec())
                })
                .collect();
            // A row a twin's input closed is staged at the next commit, which may follow another
            // part's later row, so the rows sort once more across the whole run.
            let mut rows = self.display;
            rows.sort_by(|a, b| {
                let key = |row: &Rectangle| (row.at, &names[usize::from(row.part)]);
                key(a).cmp(&key(b))
            });
            let displays = Displays::new(parts, rows);
            if let Observations::Transient { displays: seen, .. } = &mut observations {
                *seen = Some(displays.observed());
            }
            trace.attach_displays(displays);
        }
        let names = self.actives.led_names();
        if !names.is_empty() {
            let chains: Vec<&dyn Hosted> = self.actives.chains().collect();
            debug_assert_eq!(names.len(), chains.len());
            let parts: Vec<_> = names
                .iter()
                .zip(&chains)
                .map(|(name, chain)| {
                    (
                        name.clone(),
                        crate::leds::Chain::shown(chain.shows(), chain.view()),
                    )
                })
                .collect();
            let mut rows = Vec::new();
            for (index, chain) in chains.iter().enumerate() {
                for shown in chain.shown() {
                    rows.push(Latch {
                        at: shown.at,
                        part: u16::try_from(index).expect("a run has few chains"),
                        pixels: crate::leds::pixels(&shown.bytes),
                    });
                }
            }
            rows.sort_by(|a, b| {
                let left = &parts[usize::from(a.part)].0;
                let right = &parts[usize::from(b.part)].0;
                (a.at, left).cmp(&(b.at, right))
            });
            let leds = LedTrace::new(parts, rows);
            if let Observations::Transient { leds: seen, .. } = &mut observations {
                *seen = Some(leds.observed());
            }
            trace.attach_leds(leds);
        }
        if self.circuit.netlist.network().is_some() {
            trace.attach_network(network_log(&self.network));
        }
        if let End::Fault(fault) = end {
            diagnostics.push(fault);
        }
        let solves = self.solver.solves;
        let stats = RunStats {
            iterations: solves.total(),
            memo_hits: solves.memo,
            refactors: solves.refactored,
            repivots: solves.repivoted,
            reorders: solves.reordered,
            pacing: Leaders::top(&self.leaders.pacing, &self.stores, &self.circuit.netlist),
            rejecting: Leaders::top(&self.leaders.rejecting, &self.stores, &self.circuit.netlist),
            restart_pacing: Leaders::top(
                &self.leaders.restart_pacing,
                &self.stores,
                &self.circuit.netlist,
            ),
            ..self.stats
        };
        Outcome {
            observations,
            trace: Some(trace),
            stats,
        }
    }

    /// Ended at `stop`, running with the step after `accepted` solved, or ended at `accepted`
    /// when that step fails. `to` is the target of the call that landed `accepted`, or `None`
    /// when `accepted` already ends a call, as at power-on and after an input.
    fn solved(&mut self, accepted: Accepted, to: Option<Time>) -> State {
        let end = if accepted.at == self.transient.stop {
            End::Stop
        } else {
            match self.next_landing(&accepted, to) {
                Ok(next) => {
                    return State::Running {
                        now: accepted.at,
                        accepted,
                        next,
                    };
                }
                Err(fault) => End::Fault(fault),
            }
        };
        self.ended(accepted.at, accepted.row, end)
    }

    /// The run ends at `at`. A record still in flight there hands its receivers what it has
    /// sent, so the ended session and its folder show the line up to `at`. One on a line that
    /// would miss it ends a run that stopped with that fault instead.
    fn ended(&mut self, at: Time, row: Vec<Finite>, end: End) -> State {
        #[cfg(feature = "island-check")]
        self.held.settle();
        let end = match (self.actives.cut(&self.circuit, at), end) {
            (Some(fault), End::Stop) => End::Fault(fault),
            (_, end) => end,
        };
        State::Ended { at, row, end }
    }

    /// The step after `accepted`. It writes back only the breakpoints, the cores run ahead,
    /// which a second call from the same accepted step leaves where they are, and the cores
    /// kept at `accepted`.
    ///
    /// A call to `to` short of `stop` may end on `accepted` when the first try may end within
    /// one step limit of `to`. Its cores then run ahead as `Actives::near_horizon` says, which
    /// keeps at `accepted` each core an input after the call could run again over more than
    /// one step limit, and runs a core that took nothing there only to the first stop, so a
    /// keep at the next landing costs no run. `to` is `None` when `accepted` already ends a
    /// call.
    fn next_landing(
        &mut self,
        accepted: &Accepted,
        to: Option<Time>,
    ) -> Result<Landing, Diagnostic> {
        if self.stats.landings >= self.budget.steps {
            return Err(Diagnostic::SolverStepLimit {
                at: accepted.at,
                limit: self.budget.steps,
            });
        }
        let circuit = &self.circuit;
        let mut plan = self.plan;
        // Newton iterations over every stalled attempt since the last accepted step. An attempt
        // rejected for its error converged, and does not count.
        let mut iterations = 0;
        let mut reach = accepted.reach;
        let mut euler = false;
        // The rail island refused a step toward this landing, so its stores take the formula.
        #[cfg(feature = "rail-island")]
        let mut plain = false;
        let work = self.solver.work;
        let max_step = self.transient.max_step;
        let mut first = true;
        // The accepted point a guard's lock solved again from a restart, which the step starts
        // from in its place, and the switch changes that made it.
        let mut replaced: Option<Box<Accepted>> = None;
        let mut switch_events = Vec::new();
        loop {
            let from: &Accepted = replaced.as_deref().unwrap_or(accepted);
            if self.solver.work - work > self.budget.work {
                return Err(Diagnostic::SolverStepWork {
                    at: from.at,
                    limit: self.budget.work,
                });
            }
            let breakpoint = self.breakpoints.next_after(&circuit.netlist, from.at);
            let breakpoint = self
                .actives
                .ramp_end_after(circuit, from.at)
                .map_or(breakpoint, |end| end.min(breakpoint));
            let declared = self
                .declared
                .range(Time::from_ps(from.at.as_ps() + 1)..)
                .next()
                .map_or(breakpoint, |(&at, _)| at.min(breakpoint));
            let clipped = plan.clip(from.at, declared);
            let limit = Time::from_ps(from.at.as_ps() + clipped);
            let near = std::mem::take(&mut first)
                && to.is_none_or(|to| {
                    to < self.transient.stop && limit.as_ps().saturating_add(max_step) > to.as_ps()
                });
            let at = match near {
                true => self
                    .actives
                    .near_horizon(circuit, from.at, limit, from.reach, max_step, to),
                false => self.actives.horizon(circuit, limit),
            };
            reach = reach.max(at);
            assert!(
                at > from.at,
                "horizon {at:?} moved back to or before accepted step {:?}",
                from.at
            );
            let h = at.as_ps() - from.at.as_ps();
            let limit = if h < clipped {
                Limit::Chip
            } else if clipped < plan.h {
                Limit::Breakpoint
            } else if plan.h == self.transient.max_step {
                Limit::MaxStep
            } else {
                Limit::Plan
            };
            let cores = self.actives.cores();
            let solves = self.solver.solves.total();
            // The island takes the step only when it can: with a fit at `from` and a step its
            // math takes. Otherwise its stores take the formula, as every store does today.
            #[cfg(feature = "rail-island")]
            if !plain && !euler && !circuit.rail.ready(&from.island, h) {
                plain = true;
            }
            #[cfg(feature = "rail-island")]
            let island = !plain && !euler && !circuit.rail.is_empty();
            let formula = Formula {
                euler,
                #[cfg(feature = "rail-island")]
                plain,
            };
            let tried = attempt(
                circuit,
                &mut self.solver,
                from,
                cores,
                h,
                &from.iterate,
                formula,
                self.budget.step,
            );
            let solved = self.solver.solves.total() - solves;
            let fault = match tried {
                Ok(converged) => {
                    let past = if euler { &Past::Start } else { &from.past };
                    #[cfg(not(feature = "rail-island"))]
                    let skipped = false;
                    #[cfg(feature = "rail-island")]
                    let skipped = island;
                    let error = match (from.switches().skip.is_empty(), skipped) {
                        (true, false) => lte::error(
                            &self.stores,
                            past,
                            from.at,
                            &from.iterate.solution,
                            h,
                            (&converged.iterate.solution, &converged.moved),
                            &from.ranges,
                        ),
                        (false, false) => lte::error_skipping(
                            &self.stores,
                            past,
                            from.at,
                            &from.iterate.solution,
                            h,
                            (&converged.iterate.solution, &converged.moved),
                            &from.ranges,
                            &from.switches().skip,
                        ),
                        #[cfg(feature = "rail-island")]
                        (_, true) => {
                            let skip = rail::skip(circuit.rail.mask(), &from.switches().skip);
                            lte::error_skipping(
                                &self.stores,
                                past,
                                from.at,
                                &from.iterate.solution,
                                h,
                                (&converged.iterate.solution, &converged.moved),
                                &from.ranges,
                                &skip,
                            )
                        }
                        #[cfg(not(feature = "rail-island"))]
                        (_, true) => unreachable!("only the rail island skips its stores"),
                    };
                    // The island's own error, over each member's tolerance. A refusal takes the
                    // step again with its stores on the formula.
                    #[cfg(feature = "rail-island")]
                    let (error, island_error) = match island {
                        false => (error, None),
                        true => match circuit.rail.error(
                            &from.island,
                            (from.at, &from.iterate.solution),
                            h,
                            &converged.iterate.solution,
                        ) {
                            None => {
                                plain = true;
                                continue;
                            }
                            Some(by_store) => {
                                let (ratio, worst) = circuit.rail.ratio(
                                    &self.stores,
                                    &by_store.by_store,
                                    from.at,
                                    (&converged.iterate.solution, &converged.moved),
                                    &from.ranges,
                                );
                                let merged = match ratio > error.ratio {
                                    true => lte::Error {
                                        ratio,
                                        worst,
                                        order: by_store.order,
                                    },
                                    false => error,
                                };
                                (merged, Some((ratio, by_store.order)))
                            }
                        },
                    };
                    // A step of 1 ps is accepted whatever its error.
                    if error.ratio > 1.0 && h > 1 {
                        self.stats.rejections += 1;
                        self.stats.rejected_iterations += solved;
                        self.stats.restart_estimate_rejections += u64::from(self.estimated);
                        if let Some(worst) = error.worst {
                            self.leaders.rejecting[worst] += 1;
                        }
                        plan = Plan::rejected(h, error.ratio, error.order);
                        continue;
                    }
                    self.stats.landing_iterations += solved;
                    let levels = circuit
                        .watches
                        .levels(&converged.iterate.solution, Some(&from.levels));
                    // The rows inside an island step are read before it lands, so a watch that
                    // flips inside it and back cuts it as one that flips at its end does.
                    #[cfg(feature = "rail-island")]
                    let (inside, flipped, responses) =
                        match island_error.is_some() && levels == from.levels {
                            false => (None, None, None),
                            true => {
                                let (found, responses) = island_rows::rows(
                                    island_rows::Step {
                                        circuit,
                                        columns: &self.columns,
                                        stores: &self.stores,
                                        from,
                                        cores,
                                        to: (at, &converged),
                                        budget: self.budget.row,
                                    },
                                    &mut self.solver,
                                    true,
                                    true,
                                    &mut self.stats,
                                );
                                match found {
                                    island_rows::Found::Rows(rows) => (Some(rows), None, responses),
                                    island_rows::Found::Flipped(at, solved) => {
                                        (None, Some((at, solved)), None)
                                    }
                                    island_rows::Found::Refused => {
                                        self.stats.island_refused += 1;
                                        match Plan::halve(h) {
                                            Some(next) => plan = next,
                                            None => plain = true,
                                        }
                                        continue;
                                    }
                                }
                            }
                        };
                    #[cfg(feature = "rail-island")]
                    let cut = levels != from.levels || flipped.is_some();
                    #[cfg(not(feature = "rail-island"))]
                    let cut = levels != from.levels;
                    #[cfg(feature = "rail-island")]
                    let mut inside = inside;
                    let (at, converged, levels) = if !cut {
                        (at, converged, levels)
                    } else {
                        #[cfg(feature = "rail-island")]
                        let (at, converged) = flipped.unwrap_or((at, converged));
                        let solves = self.solver.solves.total();
                        let located = watch::locate(
                            &circuit.watches,
                            &from.levels,
                            (from.at, &from.iterate.solution),
                            (at, converged),
                            |h| {
                                attempt(
                                    circuit,
                                    &mut self.solver,
                                    from,
                                    cores,
                                    h,
                                    &from.iterate,
                                    Formula {
                                        euler: false,
                                        #[cfg(feature = "rail-island")]
                                        plain,
                                    },
                                    self.budget.probe,
                                )
                            },
                        );
                        self.stats.locate_iterations += self.solver.solves.total() - solves;
                        let (located, converged) = located.map_err(|(probe, failure)| {
                            probe_failure(circuit, from.at, probe, failure)
                        })?;
                        let levels = circuit
                            .watches
                            .levels(&converged.iterate.solution, Some(&from.levels));
                        // The rows of the island's step a watch cut short, which its readers
                        // may refuse as they may the whole step's.
                        #[cfg(feature = "rail-island")]
                        if island_error.is_some() {
                            let (found, _) = island_rows::rows(
                                island_rows::Step {
                                    circuit,
                                    columns: &self.columns,
                                    stores: &self.stores,
                                    from,
                                    cores,
                                    to: (located, &converged),
                                    budget: self.budget.row,
                                },
                                &mut self.solver,
                                false,
                                false,
                                &mut self.stats,
                            );
                            match found {
                                island_rows::Found::Rows(rows) => inside = Some(rows),
                                island_rows::Found::Flipped(..) => {
                                    unreachable!("rows that watch no level")
                                }
                                island_rows::Found::Refused => {
                                    self.stats.island_refused += 1;
                                    match Plan::halve(located.as_ps() - from.at.as_ps()) {
                                        Some(next) => plan = next,
                                        None => plain = true,
                                    }
                                    continue;
                                }
                            }
                        }
                        (located, converged, levels)
                    };
                    // The row holds the chip states it was solved with.
                    let row = observe::observe(
                        circuit,
                        &self.columns,
                        &converged.iterate.solution,
                        at,
                        Side::Before,
                    )?;
                    // A guard that trips on the step locks its switch, and the step is solved
                    // again with full physics from a restart at the point it started from.
                    let mut samples = None;
                    if let Some(switches) = &self.switches {
                        let checked = guard_step(
                            switches,
                            circuit,
                            &mut self.solver,
                            &self.ratings,
                            (&self.columns, &self.stores, &self.budget),
                            from,
                            (at, &row, &converged),
                            cores,
                            &mut switch_events,
                        )?;
                        match checked {
                            Ok(checked) => samples = Some(checked),
                            Err(restarted) => {
                                replaced = Some(Box::new(restarted));
                                plan = Plan::RESTART;
                                euler = false;
                                continue;
                            }
                        }
                    }
                    // The next step's island fits on this landing's solve, the last one solved,
                    // whose responses its rows may have read already.
                    #[cfg(feature = "rail-island")]
                    let y = match (circuit.rail.due(&from.island), responses.filter(|_| !cut)) {
                        (false, _) => None,
                        (true, Some(responses)) => circuit.rail.fit(&responses),
                        (true, None) => circuit.rail.refit(&mut self.solver, circuit.layout.size()),
                    };
                    return Ok(Landing {
                        h,
                        at,
                        converged,
                        levels,
                        cut,
                        error,
                        row,
                        plan,
                        reach,
                        euler,
                        limit: if cut { Limit::Watch } else { limit },
                        estimated: self.estimated && replaced.is_none(),
                        guarded: samples.map(|samples| {
                            Box::new(Guarded {
                                from: replaced,
                                events: switch_events,
                                samples,
                            })
                        }),
                        #[cfg(feature = "rail-island")]
                        plain,
                        #[cfg(feature = "rail-island")]
                        island: island_error,
                        #[cfg(feature = "rail-island")]
                        y,
                        #[cfg(feature = "rail-island")]
                        inside,
                    });
                }
                Err(Failure::Singular { row }) => {
                    self.stats.failed_iterations += solved;
                    Diagnostic::SolverSingular {
                        at,
                        unknown: circuit.layout.describe(&circuit.netlist, row),
                    }
                }
                Err(Failure::NonFinite { row }) => {
                    self.stats.failed_iterations += solved;
                    Diagnostic::SolverNonFinite {
                        at,
                        unknown: circuit.layout.describe(&circuit.netlist, row),
                    }
                }
                Err(Failure::Stalled(stall)) => {
                    self.stats.stalls += 1;
                    self.stats.failed_iterations += solved;
                    iterations += stall.iterations;
                    if let Some(next) = Plan::halve(h) {
                        plan = next;
                        continue;
                    }
                    // A 1 ps multistep step can stall where backward Euler from the same
                    // point converges. The Uno's 3.3 V rail does this on the step after a
                    // button edge, and the session was ending with the LED stuck. One Euler
                    // step starts the segment again.
                    if !euler {
                        self.stats.euler_retries += 1;
                        euler = true;
                        continue;
                    }
                    Diagnostic::SolverConvergence {
                        at: from.at,
                        unknown: stall.offender.describe(circuit),
                        iterations,
                        gmin: None,
                        source_scale: 1.0,
                        solve: Solve::Step { step_ps: h },
                    }
                }
            };
            // A step with capacitances open that fails locks every switch still in the
            // shortcut, and the step is solved again on full physics from a restart where it
            // started.
            let Some(switches) = self
                .switches
                .as_ref()
                .filter(|_| !from.switches().dropped.is_empty())
            else {
                return Err(fault);
            };
            let restarted = solve_failed(
                switches,
                circuit,
                &mut self.solver,
                (&self.columns, &self.stores),
                from,
                cores,
                self.budget.restart,
                &mut switch_events,
            )?;
            replaced = Some(Box::new(restarted));
            plan = Plan::RESTART;
            euler = false;
        }
    }

    /// Records `landing`, takes its chip events and any restart, and solves the step after it
    /// in a call to `to`.
    fn accept(&mut self, mut accepted: Accepted, mut landing: Landing, to: Time) -> State {
        let samples = match landing.guarded.take() {
            None => Vec::new(),
            Some(guarded) => guarded.take(&mut accepted, &mut self.switch_log),
        };
        // The rows inside an island step that its readers take as they take a landing: the
        // envelope, the ratings, the inputs and the integrals.
        #[cfg(feature = "rail-island")]
        let inside: RowsInside = match (landing.island, landing.inside.take()) {
            (None, _) => RowsInside::default(),
            (Some(_), Some(inside)) => inside,
            (Some(_), None) => unreachable!("an island's step lands with its rows"),
        };
        #[cfg(feature = "rail-island")]
        let (turns, bent): (&[(Time, Vec<Finite>)], bool) = (&inside.rows, inside.bent);
        #[cfg(not(feature = "rail-island"))]
        let turns: &[(Time, Vec<Finite>)] = &[];
        let span = Span {
            circuit: &self.circuit,
            columns: &self.columns,
            solver: &self.solver,
            cores: self.actives.cores(),
            budget: self.budget.row,
            from: &accepted,
            to: &landing,
            probes: Cell::new(Probes::default()),
        };
        #[cfg(feature = "rail-island")]
        {
            let inside = span.probes.take();
            self.stats.inside_probes += inside.rows;
            self.stats.inside_iterations += inside.iterations;
        }
        let landed = match &mut self.record {
            Some(record) => record.landed(&span, turns),
            None => Ok(()),
        };
        let probes = span.probes.get();
        self.stats.row_probes += probes.rows;
        self.stats.row_iterations += probes.iterations;
        if let Err(fault) = landed {
            return self.ended(accepted.at, accepted.row, End::Fault(fault));
        }
        // The landing was solved with the drive the cores hold until `land` below, and with the
        // accepted chip states. A rating that turned inside the step finds where in rows solved
        // there.
        let mut rows = SpanRows::new(&span);
        #[cfg(feature = "island-check")]
        let before = landing.island.is_some().then(|| self.ratings.clone());
        #[cfg(feature = "rail-island")]
        for (at, row) in turns
            .iter()
            .map(|(at, row)| (*at, &row[..]))
            .chain([(landing.at, &landing.row[..])])
        {
            self.ratings.sample_temperatures(
                at,
                row,
                self.circuit.netlist.world(),
                Some(&mut rows),
            );
            let (cores, chips) = (self.actives.cores(), &accepted.chips[..]);
            match bent {
                true => self.ratings.sample_along(at, row, cores, chips, &mut rows),
                false => self.ratings.sample_in(at, row, cores, chips, &mut rows),
            }
            if at < landing.at {
                rows.after = Some((at, row));
            }
        }
        #[cfg(not(feature = "rail-island"))]
        {
            self.ratings.sample_temperatures(
                landing.at,
                &landing.row,
                self.circuit.netlist.world(),
                Some(&mut rows),
            );
            self.ratings.sample_in(
                landing.at,
                &landing.row,
                self.actives.cores(),
                &accepted.chips,
                &mut rows,
            );
        }
        self.stats.rating_probes += rows.probes;
        self.stats.rating_iterations += rows.iterations;
        #[cfg(feature = "island-check")]
        self.held.widen(&landing.row);
        #[cfg(feature = "island-check")]
        if let Some(before) = &before {
            check::check(check::Fed {
                circuit: &self.circuit,
                columns: &self.columns,
                solver: &self.solver,
                stores: &self.stores,
                from: &accepted,
                cores: self.actives.cores(),
                to: &landing,
                inside: (turns, bent),
                correction: inside.correction.as_deref(),
                ratings: (before, &self.ratings),
                held: &mut self.held,
                max_step: self.transient.max_step,
                budget: self.budget.step,
            });
        }
        #[cfg(feature = "rail-island")]
        for (at, row) in turns {
            self.inputs.sample(
                *at,
                row,
                &self.circuit.netlist,
                &self.circuit.actives,
                self.actives.cores(),
                |k, output| self.actives.read(k, output),
            );
        }
        self.inputs.sample(
            landing.at,
            &landing.row,
            &self.circuit.netlist,
            &self.circuit.actives,
            self.actives.cores(),
            |k, output| self.actives.read(k, output),
        );
        // Each switch's readings at the landing, read with the drive the step was solved with.
        let ends = match &self.switches {
            None => Vec::new(),
            Some(switches) => switches.ends(
                accepted.switches(),
                samples,
                &self.ratings,
                landing.at,
                &landing.row,
                &landing.converged.iterate.solution,
                self.actives.cores(),
                &accepted.chips,
            ),
        };
        // A refused step ends on the accepted row, so it is not counted. The count is before
        // the restart solve, so a failed restart still includes the landing it ends on.
        let left = accepted.restart_row.as_ref().unwrap_or(&accepted.row);
        #[cfg(feature = "rail-island")]
        let left = {
            let mut left = (accepted.at, &left[..]);
            for (at, row) in turns {
                trapezoid(&mut self.integrals, left, (*at, row));
                left = (*at, row);
            }
            left.1
        };
        #[cfg(feature = "rail-island")]
        let accepted_at = turns.last().map_or(accepted.at, |(at, _)| *at);
        #[cfg(not(feature = "rail-island"))]
        let accepted_at = accepted.at;
        trapezoid(
            &mut self.integrals,
            (accepted_at, left),
            (landing.at, &landing.row),
        );
        // The members' closed form between the rows, which the trapezoid misses.
        #[cfg(feature = "rail-island")]
        inside.add_to(&mut self.integrals);
        self.stats.landings += 1;
        self.stats.restart_estimates += u64::from(landing.estimated);
        match landing.limit {
            Limit::Plan => self.stats.set_by_plan += 1,
            Limit::MaxStep => self.stats.set_by_max_step += 1,
            Limit::Breakpoint => self.stats.set_by_breakpoint += 1,
            Limit::Chip => self.stats.set_by_chip += 1,
            Limit::Watch => self.stats.set_by_watch += 1,
        }
        let Landing {
            h,
            at,
            converged,
            levels,
            cut,
            error,
            row,
            plan,
            reach,
            euler,
            limit: _,
            estimated: _,
            guarded: _,
            #[cfg(feature = "rail-island")]
                plain: _,
            #[cfg(feature = "rail-island")]
            island,
            #[cfg(feature = "rail-island")]
            y,
            #[cfg(feature = "rail-island")]
                inside: _,
        } = landing;
        let circuit = &self.circuit;
        let stores = &self.stores;
        let transient = &self.transient;
        // A watch cuts the step. A changed stamp, a chip's, an active chip's image, a
        // contact's or a source's, takes a restart solve.
        let chips = circuit.react(&accepted.chips, &accepted.levels, &levels);
        let (driven, stopped) = self.actives.land(
            circuit,
            at,
            &converged.iterate.solution,
            &accepted.levels,
            &levels,
        );
        self.stats.stops += stopped;
        let switched_on_landing = circuit.switched_gates(&accepted.chips, &chips, &levels);
        if !switched_on_landing.is_empty() {
            self.actives
                .apply_gate_switches(circuit, at, &switched_on_landing);
        }
        let scheduled = self.breakpoints.is_edge(at);
        let restart = (scheduled || chips != accepted.chips || driven) && at < transient.stop;
        let ranges = accepted.ranges.with(stores, &converged.iterate.solution);
        let (next, before, levels, inside) = if restart {
            let landing = Restarting {
                at,
                converged,
                row,
                levels,
                chips,
                switched: switched_on_landing,
                ends,
                ranges,
                scheduled,
                h,
                plan,
                error,
                cut,
                euler,
                reach,
                #[cfg(feature = "rail-island")]
                island,
                #[cfg(feature = "rail-island")]
                y,
            };
            match self.restart(accepted, landing, None, Some(to)) {
                Ok(restarted) => (
                    restarted.next,
                    restarted.before,
                    restarted.levels,
                    restarted.inside,
                ),
                Err(state) => return *state,
            }
        } else {
            let landed = at.as_ps() - accepted.at.as_ps();
            // A step cut short by a breakpoint or a watch keeps the step it wanted. The point it
            // started from is dropped from the past when the next step would be more than twice the
            // one it took.
            let planned = || match h == plan.h && !cut {
                true => Plan::accepted(h, error.ratio, error.order, transient.max_step),
                false => plan,
            };
            let keep = |plan: Plan| landed.saturating_mul(2) >= plan.h;
            // The landing's error sets the next step where `planned` is taken and not `plan`.
            let sets_next = h == plan.h && !cut && !euler;
            let paced = sets_next.then_some(error.worst).flatten();
            let held_by = |stats: &mut RunStats| match Plan::grows_at_cap(error.ratio, error.order)
            {
                true => stats.grown_at_cap += 1,
                false => stats.error_limited += 1,
            };
            if let Some(worst) = paced {
                self.leaders.pacing[worst] += 1;
            }
            if sets_next {
                held_by(&mut self.stats);
            }
            self.estimated = false;
            self.plan = if euler { Plan::RESTART } else { planned() };
            let mut cycles = accepted.cycles.clone();
            if let Some(fault) = cycles.note(
                circuit,
                at,
                &accepted.chips,
                &switched_on_landing,
                &[],
                &chips,
            ) {
                return self.ended(at, row, End::Fault(fault));
            }
            let switch_state = self.switches.as_ref().map(|switches| {
                Box::new(switches.stepped(
                    accepted.switches(),
                    circuit,
                    at,
                    &converged.iterate.solution,
                    &row,
                    &ends,
                ))
            });
            #[cfg(feature = "rail-island")]
            let island = match euler {
                true => circuit.rail.start(&accepted.island, y),
                false => circuit.rail.advance(
                    &accepted.island,
                    (accepted.at, &accepted.iterate.solution),
                    keep(self.plan),
                    y,
                    None,
                ),
            };
            let mut next = Accepted {
                at,
                past: if euler {
                    Past::Start
                } else {
                    accepted
                        .past
                        .advance(accepted.at, accepted.iterate.solution, keep(self.plan))
                },
                ranges,
                iterate: converged.iterate,
                row,
                restart_row: None,
                chips,
                levels: levels.clone(),
                reach,
                cycles,
                switches: switch_state,
                #[cfg(feature = "rail-island")]
                island,
            };
            // A switch that holds both its edges enters at a point that is not a restart.
            if let Some(switches) = &self.switches {
                switches.enter(
                    next.switches.get_or_insert_default(),
                    circuit,
                    at,
                    &next.iterate.solution,
                    &ends,
                    &mut self.switch_log,
                );
            }
            (next, accepted.levels, levels, None)
        };
        let circuit = &self.circuit;
        // A flip the chips reacted to is recorded at `at`, even when the restart's
        // solve is back across the threshold. The restart's level is the next step's
        // prior, so the return is recorded on the next row.
        let recorded = next.levels.with_flips(&before, &levels);
        let logic = circuit.logic_levels(&next.chips, &recorded);
        debug_assert_eq!(logic.len(), self.logic.len());
        if self.record.is_none() {
            for (signal, (&was, &is)) in self.logic.iter().zip(&logic).enumerate() {
                if was != is {
                    self.edges.push(Change {
                        at,
                        signal,
                        level: is,
                    });
                }
            }
        }
        self.logic = logic;
        if let Some(record) = &mut self.record {
            // Logic::set merges a same-time change, which would move a count cursor.
            debug_assert!(record.changes().last().is_none_or(|change| change.at < at));
            record.logic(at, &self.logic);
        }
        // A core that faulted at this landing ends the run on it.
        if let Some(fault) = self.actives.fault(circuit) {
            return self.ended(at, next.row, End::Fault(fault));
        }
        if let Some(mut inside) = inside {
            inside.changes = self.changes();
            self.inside = Some(inside);
        }
        self.solved(next, Some(to))
    }

    /// The restart at `landing`, a step from `accepted`: its solve, any guarded switch's flip at
    /// it, and the segment that starts from it. In a call to `to`, a restart the call may stand
    /// inside the edges of keeps what it started from. `again` solves such a restart once more
    /// from there: the cores already took it, so it leaves them as they are. A fault ends the
    /// session at the landing, and the error is that end.
    #[inline(always)]
    fn restart(
        &mut self,
        accepted: Accepted,
        landing: Restarting,
        again: Option<&inside::Again<'_>>,
        to: Option<Time>,
    ) -> Result<Restarted, Box<State>> {
        // Solved again, the restart starts from what the image change was keyed on.
        if again.is_none() {
            self.stats.restarts += 1;
            self.predictor
                .change(&accepted.chips, &landing.chips, self.actives.cores());
        }
        let kept = match (to, &self.switches) {
            (Some(to), Some(_)) => self.keep_restart(&accepted, &landing, to),
            _ => None,
        };
        let Restarting {
            at,
            converged,
            row,
            levels,
            chips,
            switched: switched_on_landing,
            ends,
            ranges,
            scheduled,
            h,
            plan,
            error,
            cut,
            euler,
            reach,
            #[cfg(feature = "rail-island")]
            island,
            #[cfg(feature = "rail-island")]
            y,
        } = landing;
        let circuit = &self.circuit;
        let stores = &self.stores;
        let transient = &self.transient;
        let landed = at.as_ps() - accepted.at.as_ps();
        // A step cut short by a breakpoint or a watch keeps the step it wanted. The point it
        // started from is dropped from the past when the next step would be more than twice the
        // one it took.
        let planned = || match h == plan.h && !cut {
            true => Plan::accepted(h, error.ratio, error.order, transient.max_step),
            false => plan,
        };
        let keep = |plan: Plan| landed.saturating_mul(2) >= plan.h;
        // The landing's error sets the next step where `planned` is taken and not `plan`.
        let sets_next = h == plan.h && !cut && !euler;
        let paced = sets_next.then_some(error.worst).flatten();
        let held_by = |stats: &mut RunStats| match Plan::grows_at_cap(error.ratio, error.order) {
            true => stats.grown_at_cap += 1,
            false => stats.error_limited += 1,
        };
        let solves = self.solver.solves.total();
        // A scheduled edge's source or contact moves by its own amount, which no image
        // change keys, so it starts from the landing.
        let guess = match scheduled {
            false => self.predictor.guess(&circuit.layout, &converged.iterate),
            true => None,
        };
        self.stats.guesses += u64::from(guess.is_some());
        let learn = !scheduled;
        let restarted_chips = learn.then(|| chips.clone());
        let reacted = self.switches.as_ref().map(|_| chips.clone());
        let held = restart_solve(
            circuit,
            &mut self.solver,
            at,
            &converged.iterate,
            guess,
            chips,
            self.actives.cores(),
            &switched_on_landing,
            &levels,
            self.budget.restart_with(&accepted.switches().dropped),
            &accepted.switches().dropped,
        )
        .and_then(|held| {
            let restart_row = observe::observe(
                circuit,
                &self.columns,
                &held.iterate.solution,
                at,
                Side::After,
            )?;
            Ok((held, restart_row))
        });
        self.stats.restart_iterations += self.solver.solves.total() - solves;
        self.predictor.restarted();
        // Each guarded switch whose drive the edge moved flips. A guard that trips on the
        // flip locks the switch, and a row or anything else landing inside the edges takes each
        // out for this edge alone. Either way the restart is solved again with its capacitances
        // held. A restart with capacitances open that fails locks every switch still in the
        // shortcut, and it is solved again on full physics.
        let (held, restart_row, switch_state, edges) = match &self.switches {
            None => match held {
                Ok((held, restart_row)) => (held, restart_row, None, None),
                Err(fault) => return Err(Box::new(self.ended(at, row, End::Fault(fault)))),
            },
            Some(switches) => match restart_guarded(
                switches,
                circuit,
                &mut self.solver,
                &mut self.ratings,
                &self.columns,
                &mut self.actives,
                (
                    &mut self.breakpoints,
                    &self.declared,
                    again.and_then(|again| again.cap),
                ),
                &self.budget,
                &mut self.switch_log,
                accepted.switches(),
                (at, &converged, &row, &ends),
                (
                    reacted.as_deref().expect("the chips a guarded run reacted"),
                    &switched_on_landing,
                    &levels,
                ),
                held,
            ) {
                Ok(guarded) => (
                    guarded.held,
                    guarded.restart_row,
                    Some(Box::new(guarded.state)),
                    guarded.edges,
                ),
                Err(fault) => return Err(Box::new(self.ended(at, row, End::Fault(fault)))),
            },
        };
        self.stats.guessed += u64::from(held.guessed);
        // What the edge did to the island, read on the restart's own solve, the last one solved.
        #[cfg(feature = "rail-island")]
        let edge = match scheduled || euler {
            true => None,
            false => Some(circuit.rail.edge(
                &accepted.island,
                y.as_deref(),
                &mut self.solver,
                circuit.layout.size(),
            )),
        };
        // A restart whose chips settled elsewhere teaches nothing about the chips it
        // started with.
        if !held.image_changed && restarted_chips.is_some_and(|chips| chips == held.chips) {
            self.predictor.learn(&converged.iterate, &held.iterate);
        }
        // Solved again, the restart leaves the chips and levels the cores already took.
        if !held.switched.is_empty() {
            if again.is_none() {
                self.actives
                    .apply_gate_switches(circuit, at, &held.switched);
            }
            if held.image_changed {
                self.predictor.sync(self.actives.cores());
            }
        }
        // The restart's row reads the circuit just after the edge, with the drive the cores
        // took at it, so a peak there is in no landing's row. A source's jump across a
        // capacitance is left out, since the hold carries that charge in 1 fs, a current no part
        // carries.
        self.ratings.restarted();
        if !(scheduled && self.jumps_across_capacitance(at)) {
            self.ratings
                .sample_restart(at, &restart_row, self.actives.cores(), &held.chips);
            if let Some(record) = &mut self.record {
                record.restarted(at, &restart_row);
            }
        }
        match again {
            None => {
                self.actives
                    .input(circuit, at, &levels, &held.levels, &held.switched);
            }
            Some(again) => debug_assert!(
                again.took(&held),
                "a restart solved again leaves the chips and levels the cores took"
            ),
        }
        // A restart that moved no store's slope keeps the segment and its step. A segment a
        // scheduled edge starts takes `EDGE_STEP`, up to its breakpoint 1 ns after the
        // edge. One a chip or a core starts takes what its stores allow, at least that.
        #[cfg(not(feature = "rail-island"))]
        let smooth = stores.smooth(&converged.iterate.solution, &held.iterate.solution);
        // The island carries its own past across an edge that left its admittance as it was, so
        // there only the other stores' slopes start a segment, and its stores set no first step.
        #[cfg(feature = "rail-island")]
        let across: &[bool] = match edge {
            Some(rail::Edge::Drive) => circuit.rail.mask(),
            _ => &[],
        };
        #[cfg(feature = "rail-island")]
        let smooth =
            stores.smooth_except(&converged.iterate.solution, &held.iterate.solution, across);
        let ranges = ranges.with(stores, &held.iterate.solution);
        // A device capacitance whose slope a chip's or a core's edge moved is held to its
        // charge while it answers that edge.
        let ranges = match (smooth, scheduled) {
            (false, false) => ranges.answer(
                stores,
                &converged.iterate.solution,
                &held.iterate.solution,
                at,
            ),
            _ => ranges,
        };
        self.estimated = false;
        self.plan = match (smooth, scheduled) {
            (true, _) => {
                if let Some(worst) = paced {
                    self.leaders.pacing[worst] += 1;
                }
                if sets_next {
                    held_by(&mut self.stats);
                }
                planned()
            }
            (false, true) => Plan::RESTART,
            (false, false) => {
                #[cfg(not(feature = "rail-island"))]
                let (estimate, store) = stores.restart_step(
                    (&converged.iterate.solution, &held.iterate.solution),
                    (&accepted.iterate.solution, landed as f64 / 1e12),
                    &ranges,
                    at,
                );
                // The island asks for the step its own error last allowed.
                #[cfg(feature = "rail-island")]
                let (estimate, store) = stores.restart_step_except(
                    (&converged.iterate.solution, &held.iterate.solution),
                    (&accepted.iterate.solution, landed as f64 / 1e12),
                    &ranges,
                    at,
                    across,
                );
                if let Some(store) = store {
                    self.leaders.restart_pacing[store] += 1;
                }
                self.estimated = !euler;
                #[cfg(feature = "rail-island")]
                let estimate = match island {
                    Some((ratio, order)) if h == plan.h && !cut => {
                        estimate.min(Plan::accepted(h, ratio, order, transient.max_step).h)
                    }
                    Some(_) => estimate.min(plan.h),
                    None => estimate,
                };
                Plan::driven(estimate, transient.max_step)
            }
        };
        #[cfg(feature = "rail-island")]
        let island = match edge {
            None => circuit.rail.start(&accepted.island, y),
            Some(rail::Edge::Drive) => circuit.rail.advance(
                &accepted.island,
                (accepted.at, &accepted.iterate.solution),
                keep(self.plan),
                y,
                Some((&converged.iterate.solution, &held.iterate.solution)),
            ),
            Some(rail::Edge::Network(after)) => circuit.rail.start(&accepted.island, after.or(y)),
        };
        let past = match smooth && !euler {
            true => accepted
                .past
                .advance(accepted.at, accepted.iterate.solution, keep(self.plan)),
            false => Past::Start,
        };
        if euler {
            self.plan = Plan::RESTART;
        }
        let mut cycles = accepted.cycles.clone();
        if let Some(fault) = cycles.note(
            circuit,
            at,
            &accepted.chips,
            &switched_on_landing,
            &held.switched,
            &held.chips,
        ) {
            return Err(Box::new(self.ended(at, row, End::Fault(fault))));
        }
        let next = Accepted {
            at,
            ranges,
            iterate: held.iterate,
            row,
            restart_row: Some(restart_row),
            past,
            chips: held.chips,
            levels: held.levels,
            reach,
            cycles,
            switches: switch_state,
            #[cfg(feature = "rail-island")]
            island,
        };
        let until = edges.as_ref().map(|&(_, until)| until);
        // A call that stands inside the edges the switches flipped through holds the
        // restart.
        let inside = match (kept, edges, to) {
            (Some(kept), Some((flipped, until)), Some(to)) if to <= until => {
                Some(self.hold(kept, &next, &flipped, until))
            }
            _ => None,
        };
        Ok(Restarted {
            next,
            before: accepted.levels,
            levels,
            until,
            inside,
        })
    }

    /// Whether one of the sources in `across` jumps at `at`.
    fn jumps_across_capacitance(&self, at: Time) -> bool {
        self.across
            .iter()
            .any(|&source| match &self.circuit.netlist.part(source).model {
                Model::VoltageSource(source) => {
                    source.voltage.before(at).to_bits() != source.voltage.after(at).to_bits()
                }
                _ => unreachable!("only a voltage source jumps across a capacitance"),
            })
    }

    pub(crate) fn span<'s>(&'s self, from: &'s Accepted, to: &'s Landing) -> Span<'s> {
        let from = to.from().unwrap_or(from);
        Span {
            circuit: &self.circuit,
            columns: &self.columns,
            solver: &self.solver,
            cores: self.actives.cores(),
            budget: self.budget.row,
            from,
            to,
            probes: Cell::new(Probes::default()),
        }
    }
}

/// From an accepted step to the landing after it, which no breakpoint falls inside.
pub(crate) struct Span<'s> {
    circuit: &'s Circuit,
    columns: &'s Columns,
    /// Each row solves on a scratch copy of the run's solver.
    solver: &'s Solver,
    cores: &'s [active::Core],
    /// Newton's budget for each solve.
    budget: u32,
    pub(crate) from: &'s Accepted,
    pub(crate) to: &'s Landing,
    /// The rows probed and their solves so far.
    probes: Cell<Probes>,
}

#[derive(Clone, Copy, Default)]
struct Probes {
    rows: u64,
    iterations: u64,
}

pub(crate) enum Probed {
    Solved(Vec<Finite>),
    /// Both solves failed, so the row is on the line between the span's ends.
    Interpolated(Vec<Finite>),
}

impl Span<'_> {
    /// The row at `at`, inside the span. Solved from `from`, retried from the landing's solve,
    /// and on the line between the span's ends when both fail. It is never accepted.
    pub(crate) fn probe(&self, at: Time) -> Probed {
        let probes = self.probes.get();
        self.probes.set(Probes {
            rows: probes.rows + 1,
            ..probes
        });
        match self
            .solve(at, &self.from.iterate)
            .or_else(|_| self.solve(at, &self.to.converged.iterate))
        {
            Ok(row) => Probed::Solved(row),
            Err(_) => {
                let from = self.from.restart_row.as_ref().unwrap_or(&self.from.row);
                Probed::Interpolated(line((self.from.at, from), (self.to.at, &self.to.row), at))
            }
        }
    }

    /// The row at `at` solved from `start` the way the landing was. An error names the unknown
    /// or the part the solve failed at.
    pub(crate) fn solve(&self, at: Time, start: &Iterate) -> Result<Vec<Finite>, Ref> {
        let (row, iterations) = self.solve_alone(at, start);
        let probes = self.probes.get();
        self.probes.set(Probes {
            iterations: probes.iterations + iterations,
            ..probes
        });
        row
    }

    /// [`Self::solve`], and the iterations it took, which it does not count.
    fn solve_alone(&self, at: Time, start: &Iterate) -> (Result<Vec<Finite>, Ref>, u64) {
        debug_assert!(
            self.from.at < at && at < self.to.at,
            "a row at {at:?} is not inside the span"
        );
        let h = at.as_ps() - self.from.at.as_ps();
        let mut solver = self.solver.scratch();
        let converged = attempt(
            self.circuit,
            &mut solver,
            self.from,
            self.cores,
            h,
            start,
            Formula {
                euler: false,
                #[cfg(feature = "rail-island")]
                plain: self.to.plain,
            },
            self.budget,
        );
        let row = converged
            .map_err(|failure| match failure {
                Failure::Singular { row } | Failure::NonFinite { row } => {
                    self.circuit.layout.describe(&self.circuit.netlist, row)
                }
                Failure::Stalled(stall) => stall.offender.describe(self.circuit),
            })
            .and_then(|converged| {
                observe::row(
                    self.circuit,
                    self.columns,
                    &converged.iterate.solution,
                    at,
                    Side::Before,
                )
            });
        (row, solver.solves.total())
    }
}

/// The rows inside a span that ratings read to find where they turned. Each is solved as
/// [`Span::probe`] solves it, from the accepted step and then from the landing's solve, and kept
/// for the other ratings of the same step. None is solved until a rating asks.
struct SpanRows<'a, 's> {
    span: &'a Span<'s>,
    /// The last row sampled inside the span, which the next sample's search starts from.
    #[cfg(feature = "rail-island")]
    after: Option<(Time, &'a [Finite])>,
    /// Each row asked for, `None` where both solves failed.
    solved: Vec<(Time, Option<Vec<Finite>>)>,
    /// Rows solved, and their Newton iterations.
    probes: u64,
    iterations: u64,
}

impl<'a, 's> SpanRows<'a, 's> {
    fn new(span: &'a Span<'s>) -> Self {
        SpanRows {
            span,
            #[cfg(feature = "rail-island")]
            after: None,
            solved: Vec::new(),
            probes: 0,
            iterations: 0,
        }
    }
}

impl StepRows for SpanRows<'_, '_> {
    fn start(&self) -> Time {
        #[cfg(feature = "rail-island")]
        if let Some((at, _)) = self.after {
            return at;
        }
        self.span.from.at
    }

    fn start_row(&self) -> &[Finite] {
        #[cfg(feature = "rail-island")]
        if let Some((_, row)) = self.after {
            return row;
        }
        &self.span.from.row
    }

    fn row(&mut self, at: Time) -> Option<&[Finite]> {
        let k = match self.solved.iter().position(|(t, _)| *t == at) {
            Some(k) => k,
            None => {
                let mut solve = |start| {
                    let (row, iterations) = self.span.solve_alone(at, start);
                    self.iterations += iterations;
                    row.ok()
                };
                let row = solve(&self.span.from.iterate)
                    .or_else(|| solve(&self.span.to.converged.iterate));
                self.probes += 1;
                self.solved.push((at, row));
                self.solved.len() - 1
            }
        };
        self.solved[k].1.as_deref()
    }
}

/// `rows` as ratings take them.
fn as_rows<'r>(rows: &'r mut Option<SpanRows<'_, '_>>) -> Option<&'r mut dyn StepRows> {
    rows.as_mut().map(|rows| rows as &mut dyn StepRows)
}

/// A rating's `over_ps` set to 0, for [`Session::over_ratings`] at t = 0, where no time has
/// passed.
fn no_time(diagnostic: &mut Diagnostic) {
    let over_ps = match diagnostic {
        Diagnostic::RatingCurrent(excursion) | Diagnostic::RatingPower(excursion) => {
            &mut excursion.over_ps
        }
        Diagnostic::RatingVoltage(excursion) => &mut excursion.over_ps,
        Diagnostic::RatingSupplyLow(excursion) => &mut excursion.over_ps,
        Diagnostic::RegulatorCurrentLimit(excursion) => &mut excursion.over_ps,
        Diagnostic::MosfetBodyDiode(excursion) => &mut excursion.over_ps,
        _ => return,
    };
    if let Some(over_ps) = over_ps {
        *over_ps = 0;
    }
}

/// A probe of `locate` that failed at `probe`. It is not retried shorter: the step it
/// re-solves already converged.
fn probe_failure(circuit: &Circuit, from: Time, probe: Time, failure: Failure) -> Diagnostic {
    match failure {
        Failure::Singular { row } => Diagnostic::SolverSingular {
            at: probe,
            unknown: circuit.layout.describe(&circuit.netlist, row),
        },
        Failure::NonFinite { row } => Diagnostic::SolverNonFinite {
            at: probe,
            unknown: circuit.layout.describe(&circuit.netlist, row),
        },
        Failure::Stalled(stall) => Diagnostic::SolverConvergence {
            at: probe,
            unknown: stall.offender.describe(circuit),
            iterations: stall.iterations,
            gmin: None,
            source_scale: 1.0,
            solve: Solve::Probe {
                step_ps: probe.as_ps() - from.as_ps(),
            },
        },
    }
}

/// A drained log, whose first item is absolute index `forgotten`.
fn read_drained<T>(items: &[T], forgotten: u64, cursor: u64) -> Option<(&[T], u64)> {
    read_window(items, forgotten, forgotten, cursor)
}

/// A log that still holds every entry. `forgotten` is only the read floor.
fn read_retained<T>(items: &[T], forgotten: u64, cursor: u64) -> Option<(&[T], u64)> {
    read_window(items, 0, forgotten, cursor)
}

/// The items from absolute index `cursor` on, and the index past the log. `items[0]` is
/// absolute index `base`. `None` when `cursor` is before `forgotten`. A `cursor` past the end
/// reads nothing and stays.
fn read_window<T>(items: &[T], base: u64, forgotten: u64, cursor: u64) -> Option<(&[T], u64)> {
    if cursor < forgotten {
        return None;
    }
    debug_assert!(cursor >= base);
    let end = base + items.len() as u64;
    match usize::try_from(cursor - base)
        .ok()
        .and_then(|start| items.get(start..))
    {
        Some(tail) => Some((tail, end)),
        None => Some((&[], cursor)),
    }
}

/// How many items `cursor` drops from the front of a drained log. `cursor` is clamped to the
/// end of the log. `None` when that point is at or before the forgotten count.
fn prefix_len(len: usize, forgotten: u64, cursor: u64) -> Option<usize> {
    let end = forgotten + len as u64;
    let drop_to = cursor.min(end);
    if drop_to <= forgotten {
        return None;
    }
    Some((drop_to - forgotten) as usize)
}

/// Moves the read floor of a log that still holds every entry. `len` is that log's length.
/// A `cursor` at or before the forgotten count changes nothing.
fn raise_floor(forgotten: &mut u64, len: usize, cursor: u64) {
    let drop_to = cursor.min(len as u64);
    if drop_to > *forgotten {
        *forgotten = drop_to;
    }
}

/// `docs/engine/engine.md` states these sizes.
const _: () = assert!(match size_of::<usize>() {
    8 => size_of::<Change>() == 24 && size_of::<SerialByte>() == 16,
    4 => size_of::<Change>() == 16 && size_of::<SerialByte>() == 16,
    _ => false,
});

fn forget_prefix<T>(items: &mut Vec<T>, forgotten: &mut u64, cursor: u64) {
    let Some(n) = prefix_len(items.len(), *forgotten, cursor) else {
        return;
    };
    drop(items.drain(..n));
    *forgotten += n as u64;
}

/// The width is picoseconds, so the unit is the column's unit times picoseconds.
fn trapezoid(integrals: &mut [f64], from: (Time, &[Finite]), to: (Time, &[Finite])) {
    debug_assert_eq!(integrals.len(), from.1.len());
    debug_assert_eq!(integrals.len(), to.1.len());
    debug_assert!(to.0 >= from.0);
    let h = (to.0.as_ps() - from.0.as_ps()) as f64;
    for ((sum, left), right) in integrals.iter_mut().zip(from.1).zip(to.1) {
        *sum += h * 0.5 * (left.get() + right.get());
    }
}

/// The straight line from the row `from` to the row `to`, read at `at` between them.
fn line(from: (Time, &[Finite]), to: (Time, &[Finite]), at: Time) -> Vec<Finite> {
    let share = (at.as_ps() - from.0.as_ps()) as f64 / (to.0.as_ps() - from.0.as_ps()) as f64;
    from.1
        .iter()
        .zip(to.1)
        .map(|(a, b)| {
            Finite::new(a.get() * (1.0 - share) + b.get() * share)
                .expect("between two finite values")
        })
        .collect()
}

/// How a step's stores see the past.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Formula {
    /// Backward Euler for every store.
    pub(crate) euler: bool,
    /// The rail island's stores take the formula too, as when the island refused the step.
    #[cfg(feature = "rail-island")]
    pub(crate) plain: bool,
}

impl Formula {
    /// The formula `from`'s past gives, and the rail island's step for its stores.
    pub(crate) const STEP: Formula = Formula {
        euler: false,
        #[cfg(feature = "rail-island")]
        plain: false,
    };
}

/// One step of `h` ps from `from`. `formula.euler` uses backward Euler. Otherwise the step uses
/// the formula `from`'s past gives, and the rail island's step for its stores unless
/// `formula.plain`. `from` is only read, so a retry calls this again.
#[allow(clippy::too_many_arguments)]
pub(crate) fn attempt(
    circuit: &Circuit,
    solver: &mut Solver,
    from: &Accepted,
    cores: &[active::Core],
    h: u64,
    start: &Iterate,
    formula: Formula,
    budget: u32,
) -> Result<Converged, Failure> {
    let past = if formula.euler {
        &Past::Start
    } else {
        &from.past
    };
    #[cfg(feature = "rail-island")]
    let stamped = match formula.euler || formula.plain {
        true => None,
        false => circuit
            .rail
            .companion(&from.island, &from.iterate.solution, h),
    };
    #[cfg_attr(not(feature = "rail-island"), allow(unused_mut))]
    let mut integration = past.integration(from.at, &from.iterate.solution, h);
    #[cfg(feature = "rail-island")]
    {
        integration.island = stamped.as_ref();
    }
    let conditions = Conditions {
        at: Time::from_ps(from.at.as_ps() + h),
        history: History::Step(integration),
        chips: &from.chips,
        cores,
        dropped: &from.switches().dropped,
        ..Conditions::NOMINAL
    };
    newton(circuit, solver, &conditions, start.clone(), budget)
}

/// The solve of a step from `from` to `at`, inside a step the rail island took, from the first
/// of `starts` it converges from, on a scratch copy of `solver` as [`Span::probe`] solves a row,
/// and the iterations it took. `None` when it converges from none.
#[cfg(feature = "rail-island")]
fn solve_inside(
    circuit: &Circuit,
    solver: &Solver,
    from: &Accepted,
    cores: &[active::Core],
    at: Time,
    starts: [&Iterate; 2],
    budget: u32,
) -> (Option<Converged>, u64) {
    let h = at.as_ps() - from.at.as_ps();
    let mut iterations = 0;
    for start in starts {
        let mut scratch = solver.scratch();
        let tried = attempt(
            circuit,
            &mut scratch,
            from,
            cores,
            h,
            start,
            Formula::STEP,
            budget,
        );
        iterations += scratch.solves.total();
        if let Ok(converged) = tried {
            return (Some(converged), iterations);
        }
    }
    (None, iterations)
}

/// The guards on a step from `from` that landed at `at` on `row`, solved as `converged`: the
/// readings of each switch in the shortcut there, or, when a guard trips, `from` solved again
/// from a restart with each tripped switch locked and recorded in `events`. Out of line, so a
/// session that runs no switch keeps its step as it was.
#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn guard_step(
    switches: &shortcut::Switches,
    circuit: &Circuit,
    solver: &mut Solver,
    ratings: &Ratings,
    (columns, stores, budget): (&Columns, &Stores, &Budget),
    from: &Accepted,
    (at, row, converged): (Time, &[Finite], &Converged),
    cores: &[active::Core],
    events: &mut Vec<shortcut::SwitchEvent>,
) -> Result<Result<shortcut::Samples, Accepted>, Diagnostic> {
    let checked = switches.check(
        from.switches(),
        circuit,
        ratings,
        at,
        row,
        &from.iterate.solution,
        &converged.iterate.solution,
        cores,
        &from.chips,
    );
    if checked.trips.is_empty() {
        return Ok(Ok(checked.samples));
    }
    let mut held = from.switches().clone();
    switches.lock(&mut held, &checked.trips, circuit, from.at, events);
    restart_falling_back(
        switches, circuit, solver, columns, stores, from, held, cores, budget, events,
    )
    .map(Err)
}

/// A step from `from` with capacitances open that failed: every switch still in the shortcut
/// locked with [`shortcut::Guard::Solve`] and recorded in `events`, and `from` solved again from
/// a restart on full physics with `budget` per rung. Out of line, as [`guard_step`] is.
#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn solve_failed(
    switches: &shortcut::Switches,
    circuit: &Circuit,
    solver: &mut Solver,
    (columns, stores): (&Columns, &Stores),
    from: &Accepted,
    cores: &[active::Core],
    budget: u32,
    events: &mut Vec<shortcut::SwitchEvent>,
) -> Result<Accepted, Diagnostic> {
    let mut held = from.switches().clone();
    let trips = switches.all_in(&held, shortcut::Guard::Solve);
    switches.lock(&mut held, &trips, circuit, from.at, events);
    restart_holding(circuit, solver, columns, stores, from, held, cores, budget)
}

/// The restart at `at` of a session that runs guarded switches, from the switches in
/// `accepted` and the restart solved with them, `solved`. Each switch whose drive the edge moved
/// flips. A guard that trips on the flip locks the switch, and a row or anything else landing
/// inside the edges takes each out for this edge alone. Either way the restart is solved again
/// with its capacitances held. A restart with capacitances open that fails locks every switch
/// still in the shortcut, and it is solved again on full physics. `cap`, when set, is the
/// earliest time anything else lands, when that is sooner than the look ahead sees. With the
/// solve, its row and the switches, the switches that flipped and the last time inside their
/// edges, when any flipped. Out of line, so a session that runs no switch keeps its accept as
/// it was.
#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn restart_guarded(
    switches: &shortcut::Switches,
    circuit: &Circuit,
    solver: &mut Solver,
    ratings: &mut Ratings,
    columns: &Columns,
    actives: &mut Actives,
    (breakpoints, declared, cap): (&mut Breakpoints, &BTreeMap<Time, u32>, Option<Time>),
    budget: &Budget,
    log: &mut Vec<shortcut::SwitchEvent>,
    accepted: &shortcut::Held,
    (at, converged, row, ends): (Time, &Converged, &[Finite], &shortcut::Samples),
    (reacted, switched_on_landing, levels): (
        &[chip::State],
        &[(usize, active::GateSwitch)],
        &Levels,
    ),
    solved: Result<(op::Settled, Vec<Finite>), Diagnostic>,
) -> Result<GuardedRestart, Diagnostic> {
    let mut prior = accepted.clone();
    switches.step_end(
        &mut prior,
        circuit,
        at,
        &converged.iterate.solution,
        row,
        ends,
    );
    // How far ahead nothing else lands: no chip stop, no source's or contact's
    // edge and no declared input, out to the longest edge a flip may leave out.
    let ahead = match switches.reach(&prior, at) {
        None => at,
        Some(limit) => {
            let chips = actives.horizon(circuit, limit);
            let edge = breakpoints.next_edge_after(&circuit.netlist, at);
            let declared = declared
                .range(Time::from_ps(at.as_ps() + 1)..)
                .next()
                .map_or(limit, |(&input, _)| input);
            let ahead = chips.min(edge).min(declared);
            cap.map_or(ahead, |cap| ahead.min(cap))
        }
    };
    let mut solved = solved;
    // Each round takes at least one more switch out of the shortcut, so the
    // rounds end.
    loop {
        let (trips, out) = match solved {
            Err(fault) if prior.dropped.is_empty() => {
                return Err(fault);
            }
            Err(_) => (switches.all_in(&prior, shortcut::Guard::Solve), Vec::new()),
            Ok((held, restart_row)) => {
                let restart = shortcut::Restart {
                    at,
                    step: &converged.iterate.solution,
                    step_row: row,
                    ends,
                    x: &held.iterate.solution,
                    row: &restart_row,
                    cores: actives.cores(),
                    chips: &held.chips,
                    ahead,
                };
                let flipped = switches.flips(&prior, circuit, ratings, &restart);
                if flipped.trips.is_empty() && flipped.out.is_empty() {
                    let mut state = flipped.held;
                    switches.restarted(&mut state, circuit, ratings, &restart);
                    // Each flip's left-out edge heats the sustained ratings as its measured
                    // one did.
                    for (watch, joules) in flipped.heat {
                        ratings.add_heat(watch, at, joules);
                    }
                    let edges =
                        (!flipped.flipped.is_empty()).then_some((flipped.flipped, flipped.until));
                    return Ok(GuardedRestart {
                        held,
                        restart_row,
                        state,
                        edges,
                    });
                }
                (flipped.trips, flipped.out)
            }
        };
        switches.lock(&mut prior, &trips, circuit, at, log);
        switches.step_out(&mut prior, &out);
        solved = restart_solve(
            circuit,
            solver,
            at,
            &converged.iterate,
            None,
            reacted.to_vec(),
            actives.cores(),
            switched_on_landing,
            levels,
            budget.restart_with(&prior.dropped),
            &prior.dropped,
        )
        .and_then(|held| {
            let restart_row =
                observe::observe(circuit, columns, &held.iterate.solution, at, Side::After)?;
            Ok((held, restart_row))
        });
    }
}

/// `from` again with the switches in `held`, some put back on full physics: a restart solve at its time
/// that holds each capacitance at its voltage there, as after an edge, and a segment that
/// starts from it.
#[allow(clippy::too_many_arguments)]
fn restart_holding(
    circuit: &Circuit,
    solver: &mut Solver,
    columns: &Columns,
    stores: &Stores,
    from: &Accepted,
    held: shortcut::Held,
    cores: &[active::Core],
    budget: u32,
) -> Result<Accepted, Diagnostic> {
    let conditions = Conditions {
        at: from.at,
        history: History::Restart {
            previous: &from.iterate.solution,
        },
        chips: &from.chips,
        cores,
        dropped: &held.dropped,
        ..Conditions::NOMINAL
    };
    let iterate = op::climb(circuit, solver, conditions, from.iterate.clone(), |_| {
        budget
    })?;
    let restart_row = observe::observe(circuit, columns, &iterate.solution, from.at, Side::After)?;
    Ok(Accepted {
        at: from.at,
        ranges: from.ranges.with(stores, &iterate.solution),
        iterate,
        row: from.row.clone(),
        restart_row: Some(restart_row),
        past: Past::Start,
        chips: from.chips.clone(),
        levels: from.levels.clone(),
        reach: from.reach,
        cycles: from.cycles.clone(),
        switches: Some(Box::new(held)),
        #[cfg(feature = "rail-island")]
        island: rail::Past::default(),
    })
}

/// [`restart_holding`], and when that fails with capacitances open, every switch still in the
/// shortcut locked with [`shortcut::Guard::Solve`] and the restart solved again on full physics.
#[allow(clippy::too_many_arguments)]
fn restart_falling_back(
    switches: &shortcut::Switches,
    circuit: &Circuit,
    solver: &mut Solver,
    columns: &Columns,
    stores: &Stores,
    from: &Accepted,
    held: shortcut::Held,
    cores: &[active::Core],
    budget: &Budget,
    events: &mut Vec<shortcut::SwitchEvent>,
) -> Result<Accepted, Diagnostic> {
    let open = !held.dropped.is_empty();
    let first = budget.restart_with(&held.dropped);
    match restart_holding(
        circuit,
        solver,
        columns,
        stores,
        from,
        held.clone(),
        cores,
        first,
    ) {
        Err(_) if open => {
            let mut held = held;
            let trips = switches.all_in(&held, shortcut::Guard::Solve);
            switches.lock(&mut held, &trips, circuit, from.at, events);
            restart_holding(
                circuit,
                solver,
                columns,
                stores,
                from,
                held,
                cores,
                budget.restart,
            )
        }
        done => done,
    }
}

/// The solve after a switch edge, a source jump or a chip drive change at `at`: every capacitor
/// held at its voltage in `step`, the new contacts, sources and `chips` in force, settled on the operating point
/// ladder with `budget` per rung, or from `guess` when that converges. `levels` were read on
/// `step`. It is history for the next step, not a row.
#[allow(clippy::too_many_arguments)]
fn restart_solve(
    circuit: &Circuit,
    solver: &mut Solver,
    at: Time,
    step: &Iterate,
    guess: Option<Iterate>,
    chips: Vec<chip::State>,
    cores: &[active::Core],
    initially_switched: &[(usize, active::GateSwitch)],
    levels: &Levels,
    budget: u32,
    dropped: &[PartId],
) -> Result<op::Settled, Diagnostic> {
    let conditions = Conditions {
        at,
        history: History::Restart {
            previous: &step.solution,
        },
        dropped,
        ..Conditions::NOMINAL
    };
    op::settle(
        circuit,
        solver,
        conditions,
        step.clone(),
        guess,
        chips,
        cores,
        initially_switched,
        Some(levels),
        budget,
    )
}
