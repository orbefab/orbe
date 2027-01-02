use orbe_model::Time;

use crate::name::Quantity;
use crate::netlist::{Analysis, Model, NetId, Netlist, PartId, Transient};

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::mem::size_of;
use std::sync::Arc;

use crate::blob::Blobs;
use crate::diagnostic::{Diagnostic, Solve};
use crate::display::{Displays, Panel, Rectangle};
use crate::finite::Finite;
use crate::flow::{self, Entering, Flow, Following};
use crate::i2c::{I2c, I2cRow};
use crate::leds::{Latch, Leds as LedTrace};
use crate::link::{Link, LinkRow};
use crate::logic::{Change, Level};
use crate::name::{Name, Ref};

use crate::run_folder::Observations;
use crate::serial::{Serial as Delivered, SerialByte};

use crate::RunStats;
use crate::active::native::Hosted;
use crate::active::{self, Actives, Places};
use crate::chip;
use crate::curve::Averaged;
use crate::inputs::Inputs;
use crate::lte::{self, Past, Ranges, Stores, Taken};
use crate::mna::{Solution, Solver};
use crate::newton::{
    Circuit, Conditions, Converged, Failure, History, Iterate, Side, newton, newton_from_prediction,
};
use crate::observe::{self, Columns};
use crate::op;
use crate::power_on;
use crate::ratings::{Ratings, Sample, StepRows, SupplyMark, Timing};
use crate::step::Plan;
use crate::tran::{Breakpoints, Outcome, Record, Rows};
use crate::undriven::Undriven;
use crate::watch::{self, Levels};

mod input;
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

pub(crate) const STEP_BUDGET: u32 = 50;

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
#[derive(Clone, Copy)]
pub(crate) struct Budget {
    pub(crate) step: u32,
    pub(crate) probe: u32,
    pub(crate) row: u32,
    pub(crate) restart: u32,
    pub(crate) steps: u64,
    pub(crate) work: u64,
}

pub(crate) const BUDGET: Budget = Budget {
    step: STEP_BUDGET,
    probe: STEP_BUDGET,
    row: STEP_BUDGET,
    restart: op::OP_BUDGET,
    steps: MAX_STEPS,
    work: STEP_WORK,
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
}

/// A landing that restarts, as its restart reads it.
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
}

/// What a restart left: the point the next step starts from, and each watch's level before the
/// landing and at it.
struct Restarted {
    next: Accepted,
    before: Levels,
    levels: Levels,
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

    /// It shows a picture now while a setting its glass needs is missing or different, which
    /// [`ChipGlassSettings`](crate::Diagnostic::ChipGlassSettings) checks. Never for a part that
    /// gives no list of them.
    pub fn glass_wrong(&self) -> bool {
        (self.screen.glass_check()).is_some_and(|check| check.wrong_now)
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

/// The blocks an SD card holds at one moment.
#[derive(Clone, Debug)]
pub struct Card(crate::device::sd_card::Disk);

impl Card {
    /// How many blocks of 512 bytes it has.
    pub fn blocks(&self) -> u32 {
        self.0.blocks()
    }

    pub fn read(&self, block: u32) -> std::sync::Arc<[u8; 512]> {
        self.0.read(block)
    }

    /// Whether the run wrote or erased a block.
    pub fn written(&self) -> bool {
        self.0.is_written()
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
    /// The rows before the last accepted step, which an integral reads.
    averaged: Averaged<Finite>,
    /// Each LED's voltage column with the least and the most it held on an accepted step.
    lamp_volts: Vec<(usize, [f64; 2])>,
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
    /// Nets that have carried hardware SPI, bit-banged SPI, I2C or pulse records so far.
    record_nets: [BTreeSet<crate::netlist::NetId>; 4],
    /// How many of the records staged since the last delivery gave the edge check their clock's
    /// gap.
    records_noted: usize,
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
    /// `(method, host, path)` already warned as `network.http`.
    unmatched: BTreeSet<(String, String, String)>,
    /// Hosts already warned as `network.tls` `client_alert`.
    alerted: BTreeSet<String>,
    /// Addresses already warned as `network.unreachable` `unreachable`.
    unreached: BTreeSet<std::net::Ipv4Addr>,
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
    /// The pins that acted on a net nothing drove, checked on each accepted step.
    unheld: Undriven,
    /// The edge check of each logic line, noted at each accepted step's signal changes.
    edge_check: crate::edges::Edges,
    /// Which inputs read against their guaranteed band, for the drives and contacts last asked.
    undriven: crate::inputs::UndrivenMemo,
    /// The start of each restart's solve, learned from the restarts before it.
    pub(crate) predictor: predict::Predictor,
    /// Where each input [`Session::declare`] declared will land, with how many land there,
    /// until they do. Each time is a breakpoint, and a call that ends on one holds the step
    /// landing there.
    declared: BTreeMap<Time, u32>,
    pub(crate) state: State,
    /// The currents a reader follows. `None` until one asks.
    flow: Option<Flow>,
    /// Current leaving each chipless polarized module's supply pin, for `Ratings`. `None` when
    /// the netlist has no such module.
    module_flow: Option<Flow>,
    /// Each net a record named so far whose pins held still while it passed, each net of a
    /// `Pulses` record's line, and from the start each net between two pixels whose edges go on
    /// as records.
    passed: BTreeSet<NetId>,
    /// The time the last call delivered serial through. A delivery never goes back.
    delivered: Time,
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
    /// Current leaving each chipless polarized module's supply pin at `at`, when needed by
    /// `Ratings`. Empty when the netlist has no such module or none is below its floor.
    module_currents: Vec<f64>,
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

    /// The integral of the column [`Self::get`] reads. `None` where `get` is.
    pub fn integral(&self, column: &Ref) -> Option<f64> {
        self.columns.index(column).map(|k| self.integrals[k])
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
    pub fn open(netlist: Netlist) -> Result<Session, Refused> {
        Session::open_with(netlist, BUDGET)
    }

    /// `open` on the netlist `json` parses to, finding each blob the netlist names in `blobs`.
    pub fn open_json(json: &[u8], blobs: &Blobs) -> Result<Session, Refused> {
        let netlist = crate::netlist::parse_with(json, blobs).map_err(Refused::Invalid)?;
        Session::open_with(netlist, BUDGET)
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
        let mut warnings = crate::topology::static_warnings(&netlist);
        let fail = |error| {
            Box::new(StartFailure {
                error,
                warnings: warnings.clone(),
            })
        };
        let circuit = Circuit::with_actives(netlist, actives).map_err(fail)?;
        let stores = Stores::new(&circuit.netlist, &circuit.layout);
        let across = crate::topology::sources_across_capacitance(&circuit.netlist, &circuit.layout);
        let mut solver = Solver::new(&circuit.layout);
        let mut cores = Actives::power_on(&circuit);
        let power_on = circuit.power_on();
        let start = power_on::start(&circuit, &mut solver, &cores).map_err(fail)?;
        let surges = power_on::surges(&circuit.netlist, &start.iterate.solution);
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
            &start.chips,
            Time::ZERO,
            Side::Before,
        )
        .map_err(fail)?;
        let signals = circuit.logic_refs();
        let logic = circuit.logic_levels(&start.chips, &start.levels);
        let edge_check = crate::edges::Edges::new(&circuit.netlist, &circuit.actives, &signals);
        let integrals = vec![0.0; columns.refs().len()];
        let lamp_volts = (circuit.netlist.parts())
            .filter(|(_, part)| matches!(part.model, Model::Led(_)))
            .filter_map(|(_, part)| columns.index(&Ref::Quantity(part.name.clone(), Quantity::V)))
            .map(|column| (column, [row[column].get(); 2]))
            .collect();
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
        let module_flow = match ratings.module_supply_sums() {
            [] => None,
            sums => Flow::new(&circuit, Time::ZERO, sums),
        };
        let inputs = Inputs::new(
            &circuit.netlist,
            &circuit.actives,
            &circuit.drivers,
            &columns,
        );
        let unheld = Undriven::new(
            &circuit.netlist,
            &circuit.actives,
            &circuit.drivers,
            &columns,
        );
        let record = rows
            .map(|rows| Record::start(transient, &columns, rows, &row, &signals, &logic))
            .transpose()
            .map_err(fail)?;
        let breakpoints = Breakpoints::new(&circuit.netlist, transient.stop);
        let ranges = Ranges::start(&stores, &start.iterate.solution);
        let accepted = Accepted {
            at: Time::ZERO,
            iterate: start.iterate,
            row,
            restart_row: None,
            past: Past::START.clone(),
            ranges,
            chips: start.chips,
            levels: start.levels,
            reach: Time::ZERO,
            cycles,
        };
        let stats = RunStats {
            start_iterations: solver.solves.total(),
            ..RunStats::default()
        };
        let leaders = Leaders::new(&stores);
        let predictor = predict::Predictor::new(actives.cores());
        warnings.extend(surges);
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
            edge_check,
            edges: Vec::new(),
            edges_forgotten: 0,
            integrals,
            averaged: Averaged::default(),
            lamp_volts,
            serial: Vec::new(),
            serial_forgotten: 0,
            i2c: Vec::new(),
            link: Vec::new(),
            record_nets: std::array::from_fn(|_| BTreeSet::new()),
            records_noted: 0,
            display: Vec::new(),
            network: Vec::new(),
            network_forgotten: 0,
            joined,
            holders: Arc::default(),
            unanswered: BTreeSet::new(),
            unjoined: BTreeSet::new(),
            unmatched: BTreeSet::new(),
            unreached: BTreeSet::new(),
            alerted: BTreeSet::new(),
            record,
            warnings,
            ratings,
            across,
            inputs,
            unheld,
            undriven: Default::default(),
            predictor,
            declared: BTreeMap::new(),
            state: State::TAKEN,
            flow: None,
            module_flow,
            passed: BTreeSet::new(),
            delivered: Time::ZERO,
        };
        session.passed.extend(session.actives.linked_nets());
        session.state = session.solved(accepted, None);
        Ok(session)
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

    /// What the SD card `part` holds now. `None` when no part of that name is one.
    pub fn card(&self, part: &crate::name::Name) -> Option<Card> {
        let cards = self.actives.cards(&self.circuit);
        let (_, disk) = cards.into_iter().find(|(name, _)| name == part)?;
        Some(Card(disk))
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
    /// arrives before it. `None` once the session has ended.
    pub fn next_at(&self) -> Option<Time> {
        match &self.state {
            State::Running { next, .. } => Some(next.at),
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
    /// [`Self::stop_here`] counts it.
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
        let mut found = self.kept_warnings();
        found.extend(self.ratings.now(None, None));
        found.extend(
            self.ratings
                .temperatures(self.circuit.netlist.world(), None, None),
        );
        found.extend_from_slice(self.inputs.findings());
        found.extend(self.unheld.findings(&self.circuit.netlist));
        found.extend_from_slice(self.edge_check.findings());
        found.extend(self.actives.warnings(&self.circuit, self.accepted()));
        crate::run_folder::sort_diagnostics(&mut found);
        found
    }

    /// The warnings kept so far, less `scene.no_supply` for a chip that has started its program
    /// since, because it had a supply.
    fn kept_warnings(&self) -> Vec<Diagnostic> {
        let waiting = self.never_started();
        let mut found = self.warnings.clone();
        found.retain(|warning| match warning {
            Diagnostic::NoSupply { part, .. } => waiting.contains(part),
            _ => true,
        });
        found
    }

    /// Each held reading within the near band of a part's limit through the last accepted step,
    /// by subject then limit: a rating, a supply minimum or a logic input's guaranteed level.
    pub fn near(&self) -> Vec<crate::near::Near> {
        let mut near = self.ratings.near();
        near.extend(self.inputs.near());
        near.extend(self.edge_check.near());
        crate::near::sort(&mut near);
        near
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

    /// Each `net.undriven` warning about a MOSFET's gate through `probe`, so a stretch under way
    /// runs to the probe. Empty at an accepted step, whose own [`Self::diagnostics`] has them.
    pub fn undriven_gates(&self, probe: &Probe<'_>) -> Vec<Diagnostic> {
        match &self.state {
            State::Running { accepted, .. } if probe.at() > accepted.at => {
                let (circuit, actives) = (&self.circuit, &self.actives);
                let step = undriven_step(circuit, actives, accepted, probe.at(), probe.values());
                self.unheld.gates_through(&step)
            }
            _ => Vec::new(),
        }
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
            State::Running { accepted, next, .. } if probe.at() > accepted.at => (
                Some((
                    probe.at(),
                    probe.values(),
                    cores,
                    &accepted.chips,
                    Some(&self.actives),
                    &probe.module_currents,
                )),
                false,
                (probe.at() <= next.at).then(|| self.span(accepted, next)),
            ),
            State::Running { accepted, next, .. } if accepted.at == Time::ZERO => (
                Some((
                    next.at,
                    &next.row,
                    cores,
                    &accepted.chips,
                    Some(&self.actives),
                    &[],
                )),
                true,
                Some(self.span(accepted, next)),
            ),
            _ => (None, false, None),
        }
    }

    /// Looks at where each chip's CPUs stand from now on, until [`Self::end_looks`]. The run and
    /// its readings stay the same.
    pub fn look_at_chips(&mut self) {
        let now = self.now();
        self.actives.look(&self.circuit, now);
    }

    /// Ends the looks, and gives each chip's part, how often its CPUs stood at each place, and the
    /// images it runs, such as its flash.
    pub fn end_looks(&mut self) -> Vec<(Name, Places, Vec<&[u8]>)> {
        let now = self.now();
        self.actives.end_looks(&self.circuit, now)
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
    /// that input lands at `to`. A step where a frame ends on the air never waits: what the frame
    /// brings happens before a call at `to` can change the network, and the input then lands 1 ps
    /// later, as one never declared does. A running session
    /// then stands at `to`, and a time at or before `now` does nothing. A fault ends the session
    /// at its last accepted step. Then the log holds every byte whose stop bit ended by the last
    /// accepted step, and a byte whose stop bit ends at `to` when the call waits there for a
    /// declared input.
    pub fn advance_to(&mut self, to: Time) -> Status {
        let to = to.min(self.transient.stop);
        let mut state = std::mem::replace(&mut self.state, State::TAKEN);
        loop {
            state = match state {
                State::Running { accepted, next, .. }
                    if next.at < to
                        || next.at == to
                            && (!self.declared.contains_key(&to)
                                || self.actives.frame_ends(to)) =>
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
        self.judge_passed_highs();
        self.note_records(&[]);
        let mut records = self.actives.records();
        self.records_noted = 0;
        for row in &mut records {
            if let crate::link::RecordKind::I2c { i2c, scl, sda, .. } = &mut row.record.kind {
                let edges = std::mem::take(&mut i2c.edges);
                if let (Some(flow), State::Running { accepted, .. }) = (&mut self.flow, &self.state)
                {
                    let x = &accepted.iterate.solution;
                    flow.hear(&self.circuit, [*scl, *sda], &edges, x);
                }
            }
        }
        if let (Some(flow), State::Running { accepted, .. }) = (&mut self.flow, &self.state) {
            let conditions = Conditions {
                // Past any change at the accepted step, which its solution is after.
                at: Time::from_ps(accepted.at.as_ps() + 1),
                chips: &accepted.chips,
                cores: self.actives.cores(),
                ..Conditions::NOMINAL
            };
            flow.count_lows(&self.circuit, &conditions, &accepted.iterate);
        }
        for row in &records {
            self.passed.extend(row.record.kind.still());
            match &row.record.kind {
                crate::link::RecordKind::Pulses { net, .. } => {
                    for id in self.actives.line_nets(*net) {
                        self.passed.insert(id);
                        self.record_nets[3].insert(id);
                    }
                }
                crate::link::RecordKind::Spi { bang, nets, .. } => {
                    let seen = &mut self.record_nets[usize::from(bang.is_some())];
                    for net in std::iter::once(nets.sclk).chain(nets.data).flatten() {
                        seen.extend(self.actives.line_nets(net));
                    }
                }
                crate::link::RecordKind::I2c { scl, sda, .. } => {
                    for net in [*scl, *sda] {
                        self.record_nets[2].extend(self.actives.line_nets(net));
                    }
                }
                _ => {}
            }
        }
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
    /// has joined. `None` while it has no address there, and while the chip has no link of its own
    /// ([`orbe_mcu::Mcu::linked`]): asleep, without its supply, or started over and not joined yet.
    pub fn joined_ip(&self, part: &str) -> Option<std::net::Ipv4Addr> {
        let slot = (self.actives.radios().into_iter()).find(|&slot| {
            (self.circuit.actives[slot].part)
                .is_some_and(|p| self.circuit.netlist.part(p).name.as_str() == part)
        })?;
        if !self.actives.linked(slot) {
            return None;
        }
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
        let now = self.network_now()?;
        let accepted = self.accepted();
        let world = self.circuit.netlist.world();
        self.actives
            .with_network_twin(world, accepted, now, |net| net.set_up(now, up))
            .ok_or(NetworkReject::NoNetwork)?;
        Ok(self.resettle(now))
    }

    /// Sets the signal each station hears from the access point, and it hears from them, from
    /// now on, in dBm from -100 to -20. The held step is then solved again, and the status says
    /// whether that solve ended the session.
    pub fn set_network_rssi(&mut self, rssi_dbm: i8) -> Result<Applied, NetworkReject> {
        if !crate::air::RSSI_DBM.contains(&rssi_dbm) {
            return Err(NetworkReject::Rssi);
        }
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
        let (accepted_at, now) = match &self.state {
            State::Running { accepted, now, .. } => (accepted.at, *now),
            State::Ended { .. } => return Err(MqttPublishReject::Ended),
        };
        let world = self.circuit.netlist.world();
        let published = self
            .actives
            .with_network_twin(world, accepted_at, now, |net| {
                net.mqtt_publish(now, topic, payload, retain)
            });
        let Some(published) = published else {
            return Err(MqttPublishReject::NoNetwork);
        };
        let applied = self.resettle(now);
        published.map_err(MqttPublishReject::Broker)?;
        Ok(applied)
    }

    /// One `network.http` warning per method, host and path that got 404 or 405, or that the
    /// router refused with 400, 408, 417 or 501, one
    /// `network.tls` warning per host whose client sent an alert, one `network.dns` warning per
    /// name the DNS does not answer, one `network.join` warning per station whose WPA2
    /// handshake timed out, and one `network.unreachable` warning per address the router
    /// dropped a station's packet for. Each is at the first row's time.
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
                } if matches!(status, 400 | 404 | 405 | 408 | 417 | 501) => {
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
                orbe_net::Event::Unreachable { ip, .. } if self.unreached.insert(*ip) => {
                    self.warnings.push(Diagnostic::NetworkUnreachable {
                        at: row.at,
                        part: part(),
                        ip: ip.to_string(),
                    });
                }
                _ => {}
            }
        }
    }

    /// The least and the most the voltage of LED `part`, anode over cathode, has been so far, by
    /// the last accepted step. It takes both sides of each switch, so a light of any length is in
    /// it. `None` for a part that is no LED.
    pub fn lamp_volts(&self, part: &Name) -> Option<[f64; 2]> {
        let column = (self.columns).index(&Ref::Quantity(part.clone(), Quantity::V))?;
        (self.lamp_volts.iter())
            .find(|(lamp, _)| *lamp == column)
            .map(|(_, range)| *range)
    }

    /// Every analog column at `now`. On an accepted step it is that step's row. Between steps it
    /// is solved from the last accepted step the way a row is, so at a row time it is that row.
    /// The integrals run from t = 0 to that time. Between steps they add the piece from the
    /// accepted step to these values, on the curve through the steps before it, and that piece is
    /// not stored.
    pub fn probe(&self) -> Result<Probe<'_>, Diagnostic> {
        let (at, values, interpolated, integrals, module_currents) = match &self.state {
            State::Running {
                accepted,
                now,
                next,
            } if *now > accepted.at => {
                let (values, interpolated, module_currents) = if *now == next.at {
                    // A step held at `now` for a declared input is the probe's solve, done once.
                    let currents = match &self.module_flow {
                        Some(flow) if self.ratings.reads_module_flow(&next.row) => {
                            let conditions = step_conditions(accepted, next, self.actives.cores());
                            flow.read_once(&self.circuit, &conditions, &next.converged.iterate)
                        }
                        _ => Vec::new(),
                    };
                    (next.row.clone(), false, currents)
                } else {
                    debug_assert!(*now < next.at, "no call stands past its landing");
                    let span = self.span(accepted, next);
                    match &self.module_flow {
                        Some(flow) => match span.probe_with_iterate(*now) {
                            (values, Some(iterate), false) => {
                                let currents = if self.ratings.reads_module_flow(&values) {
                                    let h = now.as_ps() - accepted.at.as_ps();
                                    let conditions =
                                        conditions_of(accepted, self.actives.cores(), h, false);
                                    flow.read_once(&self.circuit, &conditions, &iterate)
                                } else {
                                    Vec::new()
                                };
                                (values, false, currents)
                            }
                            (values, _, interpolated) => (values, interpolated, Vec::new()),
                        },
                        None => match span.probe(*now) {
                            Probed::Solved(values) => (values, false, Vec::new()),
                            Probed::Interpolated(values) => (values, true, Vec::new()),
                        },
                    }
                };
                let mut integrals = self.integrals.clone();
                let left = accepted.restart_row.as_ref().unwrap_or(&accepted.row);
                let from = (accepted.at, &left[..]);
                integrate(&mut integrals, &self.averaged, from, (*now, &values));
                (*now, values, interpolated, integrals, module_currents)
            }
            State::Running { accepted, .. } => (
                accepted.at,
                accepted.row.clone(),
                false,
                self.integrals.clone(),
                Vec::new(),
            ),
            State::Ended { at, row, .. } => {
                (*at, row.clone(), false, self.integrals.clone(), Vec::new())
            }
        };
        Ok(Probe {
            at,
            columns: &self.columns,
            values,
            interpolated,
            integrals,
            module_currents,
        })
    }

    /// Follows `sums` of the currents that enter parts, from the last accepted step on, in place
    /// of any followed before. `false`, and nothing followed, when one names a part or a net the
    /// circuit lacks, or when the session has ended. It changes no step.
    pub fn follow(&mut self, sums: &[Vec<Entering>]) -> bool {
        self.flow = None;
        let State::Running { accepted, next, .. } = &self.state else {
            return false;
        };
        let Some(mut flow) = Flow::new(&self.circuit, accepted.at, sums) else {
            return false;
        };
        // The accepted row does not keep what it was solved from, so the sums start where the
        // step after it ends.
        let conditions = step_conditions(accepted, next, self.actives.cores());
        let now = flow.read(&self.circuit, &conditions, &next.converged.iterate);
        flow.stands(now);
        self.flow = Some(flow);
        true
    }

    /// What enters `part` at each of its pins, by the engine's pin name, as a sum
    /// [`Self::follow`] takes. `None` at a pin that shares its net with another pin of the part,
    /// where only what enters at the two together is known. Empty for a part the circuit lacks.
    pub fn at_pins(&self, part: &Name) -> Vec<(&'static str, Option<Vec<Entering>>)> {
        (self.circuit.netlist.part_id(part))
            .map_or_else(Vec::new, |id| flow::at_pins(&self.circuit, id))
    }

    pub fn unfollow(&mut self) {
        self.flow = None;
    }

    /// The sums [`Self::follow`] named, through the last accepted step. `None` when it follows
    /// nothing.
    pub fn followed(&self) -> Option<Following> {
        let flow = self.flow.as_ref()?;
        Some(flow.following(&self.circuit.netlist, &self.passed))
    }

    /// Each chip signal, a `Ref::Logic`, chips in part order.
    pub fn signals(&self) -> &[Ref] {
        &self.signals
    }

    /// What the run simplifies, so it can say what it did not check, as
    /// [`crate::coverage`] lists it.
    pub fn coverage(&self) -> Vec<crate::coverage::Covered> {
        crate::coverage::of(&self.circuit)
    }

    /// The bus, `SPI`, `I2C` or `NeoPixel`, that runs as records now on chip signal `signal`, an index in
    /// [`Self::signals`]: an SPI bus's `SCK` or `MOSI` line, whose pins hold their level through
    /// each byte, a link of a MAX7219 chain on such a bus, whose `DOUT` moves once a record, or
    /// an I2C bus's `SCL` or `SDA` line, which moves no edge, or the line from one pixel to the
    /// next, which never moves one. A bus runs so only while its
    /// hardware drives the pins, or, on a bus the firmware shifts bits out on by toggling two
    /// port pins, while its port drives both, so a wait for a level there has no edges to see.
    pub fn runs_as_records(&self, signal: usize) -> Option<&'static str> {
        let net = self.signal_net(signal)?;
        let actives = &self.circuit.actives;
        let cores = self.actives.cores();
        if !crate::mcu::atmega328p::spi_masters_on(actives, cores, net).is_empty()
            || crate::mcu::atmega328p::bangs_on(actives, cores, net)
            || ((self.spi_records_now() || self.bang_records_now())
                && crate::device::max7219::record_nets(&self.circuit.netlist, actives)
                    .contains(&net))
        {
            return Some("SPI");
        }
        if self.actives.linked_nets().any(|linked| linked == net) {
            return Some("NeoPixel");
        }
        (actives.iter().zip(self.actives.cores()))
            .flat_map(|(chip, core)| crate::mcu::i2c_records::record_lines(chip, core))
            .any(|lines| lines.contains(&net))
            .then_some("I2C")
    }

    /// Whether the firmware has driven signal `signal`'s pin high or low at any time so far,
    /// before a reset or after one, through its output stage and not a pull-up, however briefly.
    /// [`orbe_mcu::Mcu::drove`] says what counts. `None` for a signal no chip that runs firmware
    /// has an output on.
    pub fn drove(&self, signal: usize) -> Option<bool> {
        let Ref::Logic(part, _) = self.signals.get(signal)? else {
            return None;
        };
        let net = self.signal_net(signal)?;
        let (chip, core) = (self.circuit.actives.iter().zip(self.actives.cores()))
            .find(|(chip, _)| active::name(&self.circuit, chip) == *part)?;
        let active::Core::Mcu(mcu) = core else {
            return None;
        };
        let output = chip.outputs.iter().position(|output| output.pin == net)?;
        Some(mcu.drove(output))
    }

    /// Miswired I2C targets found from what the firmware's chips drove.
    pub fn i2c_miswired(
        &self,
        unmodeled: &BTreeSet<String>,
    ) -> Vec<crate::mcu::i2c_records::MiswiredI2c> {
        let c = &self.circuit;
        crate::mcu::i2c_records::miswired_i2c(
            &c.netlist,
            &c.actives,
            self.actives.cores(),
            unmodeled,
        )
    }

    /// Whether a part may send SPI records now: an ATmega328P the build armed to send them
    /// whose SPI master drives its pins, with `SPE` and `MSTR` set, or any other part that
    /// sends records, such as an ESP32-S3, whose SPI goes as records whenever it runs, or a
    /// replay of them.
    pub fn spi_records_now(&self) -> bool {
        (self.circuit.actives.iter().zip(self.actives.cores())).any(|(chip, core)| match core {
            active::Core::Mcu(crate::mcu::Mcu::Atmega328p(_)) => {
                crate::mcu::atmega328p::runs_spi_records(core)
            }
            active::Core::Mcu(crate::mcu::Mcu::Esp32(host)) => host.mcu.runs_spi_records(),
            active::Core::Mcu(crate::mcu::Mcu::Esp32s3(host)) => host.mcu.runs_spi_records(),
            _ => chip.sends && !self.record_nets[0].is_empty(),
        })
    }

    /// Whether `covered` actually simplified this run so far: always true for an unjudged line,
    /// and true for a record simplification only once a matching record has run on one of its
    /// nets.
    pub fn covered_ran(&self, covered: &crate::coverage::Covered) -> bool {
        use crate::coverage::Covering;
        let slot = match covered.kind {
            Covering::UnjudgedEdges => return true,
            Covering::SpiRecords | Covering::IdleLoads => 0,
            Covering::BangRecords | Covering::BangIdleLoads => 1,
            Covering::I2cRecords => 2,
            Covering::PulseRecords => 3,
        };
        covered.nets.iter().any(|net| {
            let Ref::Net(name) = net else { return false };
            self.record_nets[slot]
                .iter()
                .any(|&id| self.circuit.netlist.net_name(id) == name)
        })
    }

    /// Whether any SPI, bit-banged, I2C or pulse record has run on `net` so far.
    pub fn sent_records_on(&self, net: &Ref) -> bool {
        let Ref::Net(name) = net else { return false };
        self.record_nets
            .iter()
            .flatten()
            .any(|&id| self.circuit.netlist.net_name(id) == name)
    }

    /// Gives the edge check what the records staged since it last looked tell of their lines, before
    /// the step that staged them judges its edges: the clock gap of a bit-banged one, as the
    /// clock's edges would have shown it, and the edges an I2C one would have made. `released` is
    /// each I2C bus's released network until that step.
    fn note_records(&mut self, released: &[([crate::netlist::NetId; 2], [Option<f64>; 2])]) {
        let staged = self.actives.staged_records();
        let (netlist, chips) = (&self.circuit.netlist, &self.circuit.actives);
        for row in &staged[self.records_noted..] {
            match &row.record.kind {
                crate::link::RecordKind::Spi {
                    nets,
                    bang: Some(bang),
                    ..
                } => {
                    if let (Some(sclk), Some(gap)) = (nets.sclk, bang.gap) {
                        let at = Time::from_ps(row.record.start.as_ps() + gap.as_ps());
                        self.edge_check.recorded_gap(sclk, gap, at, chips);
                    }
                }
                // An SPI peripheral's clock is as long high as low.
                crate::link::RecordKind::Spi {
                    spi,
                    nets,
                    bang: None,
                    ..
                } => {
                    let half = Time::from_ps(500_000_000_000 / u64::from(spi.clock_hz.max(1)));
                    let at = Time::from_ps(row.record.start.as_ps() + half.as_ps());
                    let cores = self.actives.cores();
                    (self.edge_check).recorded_spi(nets, half, at, netlist, chips, cores);
                    self.inputs.recorded_spi(nets);
                }
                crate::link::RecordKind::I2c { i2c, scl, sda, .. } => {
                    let (lines, end) = ([*scl, *sda], row.record.end);
                    let cores = self.actives.cores();
                    let rises = (released.iter().find(|(of, _)| *of == lines)).map_or_else(
                        || (self.edge_check).released(lines, end, netlist, chips, cores),
                        |&(_, ohms)| ohms,
                    );
                    // A reset lets the lines go at any moment of a bit, which is no clock edge.
                    let reset = matches!(
                        i2c.ops.last(),
                        Some(orbe_mcu::I2cOp::Cut { reset: true, .. })
                    );
                    let edges = i2c.edges.iter().filter(|edge| !reset || edge.at < end);
                    (self.edge_check).recorded(edges, lines, rises, chips, cores);
                }
                _ => {}
            }
        }
        self.records_noted = staged.len();
    }

    /// Whether a chip has sent an SPI record from its SPI hardware so far.
    pub fn sent_spi_records(&self) -> bool {
        !self.record_nets[0].is_empty()
    }

    /// Each chip that runs firmware whose program has not run so far, since the run ended inside
    /// its reset, its bootloader or its system start-up.
    pub fn never_started(&self) -> Vec<Ref> {
        (self.circuit.actives.iter().zip(self.actives.cores()))
            .filter(|(_, core)| matches!(core, active::Core::Mcu(mcu) if !mcu.started()))
            .map(|(chip, _)| Ref::Part(active::name(&self.circuit, chip)))
            .collect()
    }

    /// Each chip still in a sleep its program entered with no wake source set, with when it
    /// entered that sleep and whether it is deep.
    pub fn asleep_no_wake(&self) -> Vec<(Ref, Time, bool)> {
        (self.circuit.actives.iter().zip(self.actives.cores()))
            .filter_map(|(chip, core)| match core {
                active::Core::Mcu(mcu) => {
                    let asleep = mcu.asleep_no_wake()?;
                    Some((
                        Ref::Part(active::name(&self.circuit, chip)),
                        asleep.at,
                        asleep.deep,
                    ))
                }
                _ => None,
            })
            .collect()
    }

    /// Whether an ATmega328P runs a bit-banged bus as records now: one the build armed whose
    /// clock and data pins its port drives, not a peripheral such as its SPI master.
    pub fn bang_records_now(&self) -> bool {
        (self.actives.cores().iter()).any(|core| {
            matches!(core, active::Core::Mcu(crate::mcu::Mcu::Atmega328p(host))
                if !host.mcu.bang_running().is_empty())
        })
    }

    /// Whether a chip has sent the bits its firmware shifts out on port pins as a record so far.
    pub fn sent_bang_records(&self) -> bool {
        !self.record_nets[1].is_empty()
    }

    /// Whether a chip has sent an I2C record so far.
    pub fn sent_i2c_records(&self) -> bool {
        !self.record_nets[2].is_empty()
    }

    /// The nets of each I2C bus that runs as records now: one the build armed, whose I2C
    /// hardware drives its pins.
    pub fn i2c_records_nets(&self) -> Vec<Ref> {
        let netlist = &self.circuit.netlist;
        (self.circuit.actives.iter().zip(self.actives.cores()))
            .flat_map(|(chip, core)| crate::mcu::i2c_records::record_lines(chip, core))
            .flatten()
            .map(|net| Ref::Net(netlist.net_name(net).clone()))
            .collect()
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
        let near = self.near();
        let warnings = self.kept_warnings();
        let (State::Ended { at, row, end }, Some(record)) = (self.state, self.record) else {
            unreachable!("a recorded run finishes once it has ended");
        };
        diagnostics.extend(warnings);
        diagnostics.extend(self.ratings.now(None, None));
        diagnostics.extend(
            self.ratings
                .temperatures(self.circuit.netlist.world(), None, None),
        );
        diagnostics.extend_from_slice(self.inputs.findings());
        diagnostics.extend(self.unheld.findings(&self.circuit.netlist));
        diagnostics.extend_from_slice(self.edge_check.findings());
        diagnostics.extend(self.actives.warnings(&self.circuit, at));
        let (mut observations, mut trace) =
            record.finish(&self.circuit.netlist, at, &row, diagnostics);
        if let Observations::Transient { near: seen, .. } = &mut observations {
            *seen = near;
        }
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
        trace.attach_cards(self.actives.cards(&self.circuit));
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

    /// Judges each high a pixel passed on as a record against its pin's rating.
    fn judge_passed_highs(&mut self) {
        for highs in self.actives.passed_highs() {
            self.ratings.passed_highs(&highs);
        }
    }

    /// Hands on what each record on its way has sent, as the end of a run does, for a caller that
    /// takes the session no further. A warning about it is then among [`Self::diagnostics`].
    /// Returns the fault of a record whose line would miss it.
    pub fn stop_here(&mut self) -> Option<Diagnostic> {
        self.next_at()?;
        let fault = self.actives.cut(&self.circuit, self.accepted());
        self.judge_passed_highs();
        fault
    }

    /// The run ends at `at`. A record still in flight there hands its receivers what it has
    /// sent, so the ended session and its folder show the line up to `at`. One on a line that
    /// would miss it ends a run that stopped with that fault instead.
    fn ended(&mut self, at: Time, row: Vec<Finite>, end: End) -> State {
        let end = match (self.actives.cut(&self.circuit, at), end) {
            (Some(fault), End::Stop) => End::Fault(fault),
            (_, end) => end,
        };
        self.judge_passed_highs();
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
        let work = self.solver.work;
        let max_step = self.transient.max_step;
        let mut first = true;
        let from = accepted;
        loop {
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
            let breakpoint = (from.chips.iter())
                .filter_map(|state| state.next_due())
                .fold(breakpoint, Time::min);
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
            let tried = attempt(
                circuit,
                &mut self.solver,
                from,
                cores,
                h,
                None,
                euler,
                self.budget.step,
            );
            let solved = self.solver.solves.total() - solves;
            let fault = match tried {
                Ok(converged) => {
                    let past = if euler { Past::START } else { &from.past };
                    let error = taken(&self.stores, from, past, h, &converged).error();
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
                    // A drive or a contact changes only where a step starts, so one set of
                    // undriven inputs holds for the whole step.
                    let now = circuit.moment(at, Side::Before, cores, &from.chips);
                    let undriven = self.undriven.get(circuit, now);
                    let levels = circuit.watches.levels(
                        &converged.iterate.solution,
                        Some(&from.levels),
                        undriven,
                    );
                    // A core that holds a value read from its samples lands where they move
                    // it, as a watch lands where it flips.
                    let actives = &self.actives;
                    let margin = |x: &Solution| actives.margin(circuit, x);
                    let cut = levels != from.levels || margin(&converged.iterate.solution) <= 0.0;
                    let (at, converged, levels) = if !cut {
                        (at, converged, levels)
                    } else {
                        let solves = self.solver.solves.total();
                        let located = watch::locate(
                            &circuit.watches,
                            undriven,
                            &from.levels,
                            margin,
                            (from.at, &from.iterate.solution),
                            (at, converged),
                            |h| {
                                attempt(
                                    circuit,
                                    &mut self.solver,
                                    from,
                                    cores,
                                    h,
                                    None,
                                    false,
                                    self.budget.probe,
                                )
                            },
                        );
                        self.stats.locate_iterations += self.solver.solves.total() - solves;
                        let (located, converged) = located.map_err(|(probe, failure)| {
                            probe_failure(circuit, from.at, probe, failure)
                        })?;
                        let levels = circuit.watches.levels(
                            &converged.iterate.solution,
                            Some(&from.levels),
                            undriven,
                        );
                        (located, converged, levels)
                    };
                    // The row holds the chip states it was solved with.
                    let row = observe::observe(
                        circuit,
                        &self.columns,
                        &converged.iterate.solution,
                        &from.chips,
                        at,
                        Side::Before,
                    )?;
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
                        estimated: self.estimated,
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
                    if let Some(next) = plan.halve(h) {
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
            return Err(fault);
        }
    }

    /// Records `landing`, takes its chip events and any restart, and solves the step after it
    /// in a call to `to`.
    fn accept(&mut self, mut accepted: Accepted, landing: Landing, to: Time) -> State {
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
        let landed = match &mut self.record {
            Some(record) => record.landed(&span),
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
        let module_currents = match &mut self.module_flow {
            Some(flow) if self.ratings.reads_module_flow(&landing.row) => {
                let conditions = step_conditions(&accepted, &landing, self.actives.cores());
                flow.read(&self.circuit, &conditions, &landing.converged.iterate)
            }
            _ => Vec::new(),
        };
        crate::profile::timed(crate::profile::Part::Ratings, || {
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
                &self.actives,
                &module_currents,
                &mut rows,
            );
        });
        let step = undriven_step(
            &self.circuit,
            &self.actives,
            &accepted,
            landing.at,
            &landing.row,
        );
        self.inputs.sample(
            &step.now,
            &landing.row,
            &landing.converged.iterate.solution,
            &self.circuit.drivers,
            |k, output| self.actives.read(k, output),
            &mut rows,
        );
        self.unheld.sample(&step);
        self.stats.rating_probes += rows.probes;
        self.stats.rating_iterations += rows.iterations;
        // A refused step ends on the accepted row, so it is not counted. The count is before
        // the restart solve, so a failed restart still includes the landing it ends on.
        let left = accepted.restart_row.as_ref().unwrap_or(&accepted.row);
        integrate(
            &mut self.integrals,
            &self.averaged,
            (accepted.at, left),
            (landing.at, &landing.row),
        );
        if let Some(flow) = &mut self.flow {
            let conditions = step_conditions(&accepted, &landing, self.actives.cores());
            let landed = flow.read(&self.circuit, &conditions, &landing.converged.iterate);
            flow.step(landing.at, landed);
        }
        for (column, range) in &mut self.lamp_volts {
            for volts in [left[*column].get(), landing.row[*column].get()] {
                *range = [range[0].min(volts), range[1].max(volts)];
            }
        }
        // Nothing below reads the rows the step started from.
        let left = (accepted.restart_row.take()).unwrap_or(std::mem::take(&mut accepted.row));
        self.averaged.passed(accepted.at, left);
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
        } = landing;
        let circuit = &self.circuit;
        let stores = &self.stores;
        let transient = &self.transient;
        // A watch cuts the step. A changed stamp, a chip's, an active chip's image, a
        // contact's or a source's, takes a restart solve.
        let chips = circuit.react(&accepted.chips, Some(at), &accepted.levels, &levels);
        let released: Vec<_> = (self.actives.i2c_records_at(at))
            .map(|lines| {
                let (netlist, cores) = (&circuit.netlist, self.actives.cores());
                let ohms = (self.edge_check).released(lines, at, netlist, &circuit.actives, cores);
                (lines, ohms)
            })
            .collect();
        let (driven, stopped) = self.actives.land(
            circuit,
            at,
            &converged.iterate.solution,
            &accepted.levels,
            &levels,
        );
        self.stats.stops += stopped;
        for highs in self.actives.passed_highs() {
            self.ratings.passed_highs(&highs);
        }
        let switched_on_landing = circuit.switched_gates(&accepted.chips, &chips, &levels);
        if !switched_on_landing.is_empty() {
            self.actives
                .apply_gate_switches(circuit, at, &switched_on_landing);
        }
        let scheduled = self.breakpoints.is_edge(at);
        let same = chip::State::same_stamps(&accepted.chips, &chips);
        let restart = (scheduled || !same || driven) && at < transient.stop;
        let ranges = accepted.ranges.with(stores, &converged.iterate.solution);
        let (next, before, levels) = if restart {
            let landing = Restarting {
                at,
                converged,
                row,
                levels,
                chips,
                switched: switched_on_landing,
                ranges,
                scheduled,
                h,
                plan,
                error,
                cut,
                euler,
                reach,
            };
            match self.restart(accepted, landing) {
                Ok(restarted) => (restarted.next, restarted.before, restarted.levels),
                Err(state) => return *state,
            }
        } else {
            // A step cut short by a breakpoint or a watch keeps the step it wanted.
            let planned = || match h == plan.h && !cut {
                true => {
                    let taken = taken(stores, &accepted, &accepted.past, h, &converged);
                    let reach = |order| taken.reach(&error, order);
                    Plan::accepted(h, &error, reach, transient.max_step)
                }
                false => plan,
            };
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
            let next = Accepted {
                at,
                past: if euler {
                    Past::START.clone()
                } else {
                    accepted
                        .past
                        .advance((accepted.at, accepted.iterate.solution), at, self.plan)
                },
                ranges,
                iterate: converged.iterate,
                row,
                restart_row: None,
                chips,
                levels: levels.clone(),
                reach,
                cycles,
            };
            (next, accepted.levels, levels)
        };
        // A record this step staged gives its clock's speed before the step's edges are judged.
        self.note_records(&released);
        let circuit = &self.circuit;
        // A flip the chips reacted to is recorded at `at`, even when the restart's
        // solve is back across the threshold. The restart's level is the next step's
        // prior, so the return is recorded on the next row.
        let recorded = next.levels.with_flips(&before, &levels);
        (self.unheld).clock(at, &circuit.netlist, self.actives.cores());
        let logic = circuit.logic_levels(&next.chips, &recorded);
        debug_assert_eq!(logic.len(), self.logic.len());
        let changed: Vec<usize> = (self.logic.iter().zip(&logic).enumerate())
            .filter(|(_, (was, is))| was != is)
            .map(|(signal, _)| signal)
            .collect();
        if !changed.is_empty() {
            self.edge_check.changed(
                at,
                &changed,
                &circuit.netlist,
                &circuit.actives,
                self.actives.cores(),
                &next.iterate.solution,
            );
        }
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
        self.solved(next, Some(to))
    }

    /// The restart at `landing`, a step from `accepted`: its solve and the segment that starts
    /// from it. A fault ends the session at the landing, and the error is that end.
    #[inline(always)]
    fn restart(
        &mut self,
        accepted: Accepted,
        landing: Restarting,
    ) -> Result<Restarted, Box<State>> {
        self.stats.restarts += 1;
        self.predictor
            .change(&accepted.chips, &landing.chips, self.actives.cores());
        let Restarting {
            at,
            converged,
            row,
            levels,
            chips,
            switched: switched_on_landing,
            ranges,
            scheduled,
            h,
            plan,
            error,
            cut,
            euler,
            reach,
        } = landing;
        let circuit = &self.circuit;
        let stores = &self.stores;
        let transient = &self.transient;
        let landed = at.as_ps() - accepted.at.as_ps();
        // A step cut short by a breakpoint or a watch keeps the step it wanted.
        let planned = || match h == plan.h && !cut {
            true => {
                let taken = taken(stores, &accepted, &accepted.past, h, &converged);
                let reach = |order| taken.reach(&error, order);
                Plan::accepted(h, &error, reach, transient.max_step)
            }
            false => plan,
        };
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
            self.budget.restart,
        )
        .and_then(|held| {
            let restart_row = observe::observe(
                circuit,
                &self.columns,
                &held.iterate.solution,
                &held.chips,
                at,
                Side::After,
            )?;
            Ok((held, restart_row))
        });
        self.stats.restart_iterations += self.solver.solves.total() - solves;
        self.predictor.restarted();
        let (held, restart_row) = match held {
            Ok(solved) => solved,
            Err(fault) => return Err(Box::new(self.ended(at, row, End::Fault(fault)))),
        };
        self.stats.guessed += u64::from(held.guessed);
        // A restart whose chips settled elsewhere teaches nothing about the chips it
        // started with.
        if !held.image_changed
            && restarted_chips.is_some_and(|chips| chip::State::same_stamps(&chips, &held.chips))
        {
            self.predictor.learn(&converged.iterate, &held.iterate);
        }
        if !held.switched.is_empty() {
            self.actives
                .apply_gate_switches(circuit, at, &held.switched);
            if held.image_changed {
                self.predictor.sync(self.actives.cores());
            }
        }
        // The restart's row reads the circuit just after the edge, with the drive the cores
        // took at it, so a peak there is in no landing's row. A source's jump across a
        // capacitance is left out, since the hold carries that charge in 1 fs, a current no part
        // carries.
        self.averaged.restarted();
        self.ratings.restarted(&self.circuit.netlist, at);
        if !(scheduled && self.jumps_across_capacitance(at)) {
            let module_currents = match &mut self.module_flow {
                Some(flow) if self.ratings.reads_module_flow(&restart_row) => {
                    let conditions = Conditions {
                        at,
                        history: History::Restart {
                            previous: &converged.iterate.solution,
                        },
                        chips: &held.chips,
                        cores: self.actives.cores(),
                        ..Conditions::NOMINAL
                    };
                    flow.read(&self.circuit, &conditions, &held.iterate)
                }
                _ => Vec::new(),
            };
            self.ratings.sample_restart(
                at,
                &restart_row,
                self.actives.cores(),
                &held.chips,
                Some(&self.actives),
                &module_currents,
            );
            if let Some(record) = &mut self.record {
                record.restarted(at, &restart_row);
            }
        }
        if let Some(flow) = &mut self.flow {
            let conditions = Conditions {
                at,
                history: History::Restart {
                    previous: &converged.iterate.solution,
                },
                chips: &held.chips,
                cores: self.actives.cores(),
                ..Conditions::NOMINAL
            };
            let after = flow.read(circuit, &conditions, &held.iterate);
            flow.restarted(after);
        }
        self.actives.input(
            circuit,
            at,
            &held.iterate.solution,
            &levels,
            &held.levels,
            &held.switched,
        );
        // A restart that moved no store's slope keeps the segment and its step. A segment a
        // scheduled edge starts takes `EDGE_STEP`, up to its breakpoint 1 ns after the
        // edge. One a chip or a core starts takes what its stores allow, at least that.
        let smooth = stores.smooth(&converged.iterate.solution, &held.iterate.solution);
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
                let (estimate, store) = stores.restart_step(
                    (&converged.iterate.solution, &held.iterate.solution),
                    (&accepted.iterate.solution, landed as f64 / 1e12),
                    &ranges,
                    at,
                );
                if let Some(store) = store {
                    self.leaders.restart_pacing[store] += 1;
                }
                self.estimated = !euler;
                Plan::driven(estimate, transient.max_step)
            }
        };
        let past = match smooth && !euler {
            true => accepted
                .past
                .advance((accepted.at, accepted.iterate.solution), at, self.plan)
                .across_edge(),
            false => Past::START.clone(),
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
        };
        Ok(Restarted {
            next,
            before: accepted.levels,
            levels,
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

/// The step of `h` ps from `from` to `end`, by the formula `past` gives, as its error is read.
fn taken<'s>(
    stores: &'s Stores,
    from: &'s Accepted,
    past: &'s Past,
    h_ps: u64,
    end: &'s Converged,
) -> Taken<'s> {
    Taken {
        stores,
        past,
        at: from.at,
        last: &from.iterate.solution,
        h_ps,
        next: &end.iterate.solution,
        moved: &end.moved,
        ranges: &from.ranges,
    }
}

/// The step from `accepted` to `row` at `at`, as the checks of what drives a net read it.
fn undriven_step<'a>(
    circuit: &'a Circuit,
    actives: &'a Actives,
    accepted: &'a Accepted,
    at: Time,
    row: &'a [Finite],
) -> crate::undriven::Step<'a> {
    crate::undriven::Step {
        from: accepted.at,
        now: circuit.moment(at, Side::Before, actives.cores(), &accepted.chips),
        row,
        circuit,
        actives,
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
            .solve(at, None)
            .or_else(|_| self.solve(at, Some(&self.to.converged.iterate)))
        {
            Ok(row) => Probed::Solved(row),
            Err(_) => {
                let from = self.from.restart_row.as_ref().unwrap_or(&self.from.row);
                Probed::Interpolated(line((self.from.at, from), (self.to.at, &self.to.row), at))
            }
        }
    }

    /// [`Self::probe`], returning the converged iterate alongside the solved row when a solve
    /// succeeded, for evaluating module reverse currents at an immutable probe.
    fn probe_with_iterate(&self, at: Time) -> (Vec<Finite>, Option<Iterate>, bool) {
        let probes = self.probes.get();
        self.probes.set(Probes {
            rows: probes.rows + 1,
            ..probes
        });
        let solved = self
            .solve_with_iterate(at, None)
            .or_else(|_| self.solve_with_iterate(at, Some(&self.to.converged.iterate)));
        match solved {
            Ok((row, iterate)) => (row, Some(iterate), false),
            Err(_) => {
                let from = self.from.restart_row.as_ref().unwrap_or(&self.from.row);
                (
                    line((self.from.at, from), (self.to.at, &self.to.row), at),
                    None,
                    true,
                )
            }
        }
    }

    fn solve_with_iterate(
        &self,
        at: Time,
        start: Option<&Iterate>,
    ) -> Result<(Vec<Finite>, Iterate), Ref> {
        let (out, iterations) = self.solve_iterate_alone(at, start);
        let probes = self.probes.get();
        self.probes.set(Probes {
            iterations: probes.iterations + iterations,
            ..probes
        });
        out
    }

    /// The row at `at` solved the way the landing was, from `start` as [`attempt`] takes it. An
    /// error names the unknown or the part the solve failed at.
    pub(crate) fn solve(&self, at: Time, start: Option<&Iterate>) -> Result<Vec<Finite>, Ref> {
        let (row, iterations) = self.solve_alone(at, start);
        let probes = self.probes.get();
        self.probes.set(Probes {
            iterations: probes.iterations + iterations,
            ..probes
        });
        row
    }

    /// [`Self::solve`], and the iterations it took, which it does not count.
    fn solve_alone(&self, at: Time, start: Option<&Iterate>) -> (Result<Vec<Finite>, Ref>, u64) {
        let (out, iterations) = self.solve_iterate_alone(at, start);
        (out.map(|(row, _)| row), iterations)
    }

    fn solve_iterate_alone(
        &self,
        at: Time,
        start: Option<&Iterate>,
    ) -> (Result<(Vec<Finite>, Iterate), Ref>, u64) {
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
            false,
            self.budget,
        );
        let out = converged
            .map_err(|failure| match failure {
                Failure::Singular { row } | Failure::NonFinite { row } => {
                    self.circuit.layout.describe(&self.circuit.netlist, row)
                }
                Failure::Stalled(stall) => stall.offender.describe(self.circuit),
            })
            .and_then(|converged| {
                let row = observe::row(
                    self.circuit,
                    self.columns,
                    &converged.iterate.solution,
                    &self.from.chips,
                    at,
                    Side::Before,
                )?;
                Ok((row, converged.iterate))
            });
        (out, solver.solves.total())
    }
}

/// The rows inside a span that ratings read to find where they turned. Each is solved as
/// [`Span::probe`] solves it, from the accepted step and then from the landing's solve, and kept
/// for the other ratings of the same step. None is solved until a rating asks.
struct SpanRows<'a, 's> {
    span: &'a Span<'s>,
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
            solved: Vec::new(),
            probes: 0,
            iterations: 0,
        }
    }
}

impl StepRows for SpanRows<'_, '_> {
    fn start(&self) -> Time {
        self.span.from.at
    }

    fn start_row(&self) -> &[Finite] {
        &self.span.from.row
    }

    fn row(&mut self, at: Time) -> Option<&[Finite]> {
        let k = match self.solved.iter().position(|(t, _)| *t == at) {
            Some(k) => k,
            None => {
                let mut solve = |start: Option<&Iterate>| {
                    let (row, iterations) = self.span.solve_alone(at, start);
                    self.iterations += iterations;
                    row.ok()
                };
                let row = solve(None).or_else(|| solve(Some(&self.span.to.converged.iterate)));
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
        Diagnostic::RatingSupplyReversed(excursion) => &mut excursion.over_ps,
        Diagnostic::RegulatorCurrentLimit(excursion) => &mut excursion.over_ps,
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

/// Adds the step between two rows to each column's integral. The width is picoseconds, so the unit
/// is the column's unit times picoseconds.
fn integrate(
    integrals: &mut [f64],
    averaged: &Averaged<Finite>,
    (from, left): (Time, &[Finite]),
    (to, right): (Time, &[Finite]),
) {
    let h = (to.as_ps() - from.as_ps()) as f64;
    averaged.add(integrals, (from, left), (to, right), |sum, a, b, bend| {
        *sum += h * (0.5 * (a + b) + bend);
    });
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

/// One step of `h` ps from `from`. `euler` uses backward Euler. Otherwise the step uses the
/// formula `from`'s past gives. `from` is only read, so a retry calls this again.
///
/// Newton starts from `start`, or from where the points before the step lead, and from the last
/// of them when that fails. On a linear circuit the start does not matter.
#[allow(clippy::too_many_arguments)]
pub(crate) fn attempt(
    circuit: &Circuit,
    solver: &mut Solver,
    from: &Accepted,
    cores: &[active::Core],
    h: u64,
    start: Option<&Iterate>,
    euler: bool,
    budget: u32,
) -> Result<Converged, Failure> {
    let conditions = conditions_of(from, cores, h, euler);
    if start.is_none()
        && !euler
        && !circuit.linear
        && let Some(ahead) = from.past.predict(from.at, &from.iterate.solution, h)
        && let Ok(solved) =
            newton_from_prediction(circuit, solver, &conditions, ahead, &from.iterate, budget)
    {
        return Ok(solved);
    }
    let start = start.unwrap_or(&from.iterate).clone();
    newton(circuit, solver, &conditions, start, budget)
}

/// What [`attempt`] solves the step of `h` from `from` with.
#[inline(always)]
fn conditions_of<'a>(
    from: &'a Accepted,
    cores: &'a [active::Core],
    h: u64,
    euler: bool,
) -> Conditions<'a> {
    let past = if euler { Past::START } else { &from.past };
    Conditions {
        at: Time::from_ps(from.at.as_ps() + h),
        history: History::Step(past.integration(from.at, &from.iterate.solution, h)),
        chips: &from.chips,
        cores,
        ..Conditions::NOMINAL
    }
}

/// What `to` was solved from `from` with. `cores` are the ones in force until it lands.
fn step_conditions<'a>(
    from: &'a Accepted,
    to: &Landing,
    cores: &'a [active::Core],
) -> Conditions<'a> {
    conditions_of(from, cores, to.at.as_ps() - from.at.as_ps(), to.euler)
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
) -> Result<op::Settled, Diagnostic> {
    let conditions = Conditions {
        at,
        history: History::Restart {
            previous: &step.solution,
        },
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

#[cfg(test)]
mod tests {
    use super::*;

    /// When the predicted start overflows into a non-finite linear solve, `attempt` falls back to
    /// solving from the last accepted point instead of returning the failure.
    #[test]
    fn attempt_falls_back_when_predicted_start_is_non_finite() {
        let json = r#"{
          "version": 1, "seed": 0,
          "analysis": { "transient": { "stop_ps": 2000000, "max_step_ps": 100000, "grid_ps": 100000 } },
          "ground": "gnd",
          "nets": ["gnd", "vdd", "d"],
          "parts": [
            { "name": "v1", "kind": "voltage_source", "pins": { "p": "vdd", "n": "gnd" },
              "voltage": { "value": 5.0, "unit": "V" } },
            { "name": "r1", "kind": "resistor", "pins": { "a": "vdd", "b": "d" },
              "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } },
            { "name": "m1", "kind": "nmos", "pins": { "drain": "d", "gate": "vdd", "source": "gnd" },
              "threshold_voltage": { "value": 2.5, "unit": "V" },
              "transconductance_parameter": { "value": 1.0, "unit": "A/V^2" },
              "channel_length_modulation": { "value": 0.01, "unit": "1/V" },
              "gate_source_capacitance": { "value": 1e-12, "unit": "F" },
              "gate_drain_capacitance": { "value": 1e-12, "unit": "F" },
              "drain_source_capacitance": { "value": 1e-12, "unit": "F" },
              "ratings": { "current": null, "power": null } }
          ]
        }"#;
        let mut session = Session::open_json(json.as_bytes(), &Blobs::default()).unwrap();
        let next = session.next_at().unwrap();
        session.advance_to(next);
        let State::Running { accepted, .. } = &session.state else {
            panic!("session should still be running");
        };
        let mut from = accepted.clone();
        let huge = Solution::from(vec![-1e200; session.circuit.layout.size()]);
        from.past =
            Past::START
                .clone()
                .advance((Time::ZERO, huge), from.at, Plan { h: 2_000, order: 2 });
        let h = 1_000_000;
        let conditions = conditions_of(&from, session.actives.cores(), h, false);
        let ahead = from
            .past
            .predict(from.at, &from.iterate.solution, h)
            .expect("past has a point to predict from");
        let predicted = newton_from_prediction(
            &session.circuit,
            &mut session.solver,
            &conditions,
            ahead,
            &from.iterate,
            BUDGET.step,
        );
        assert!(
            matches!(predicted, Err(Failure::NonFinite { .. })),
            "expected NonFinite from predicted start, got {predicted:?}"
        );
        let fallback = attempt(
            &session.circuit,
            &mut session.solver,
            &from,
            session.actives.cores(),
            h,
            None,
            false,
            BUDGET.step,
        );
        assert!(fallback.is_ok(), "attempt should fall back: {fallback:?}");
    }
}
