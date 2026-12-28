//! TWI master, DS40002061B §22, at bit level on `SCL` and `SDA`.
//!
//! The TWI pulls each line low through the pin's low stage and releases it otherwise
//! (Table 14-7). It reads both lines from pad edges through `AIO`, with no `PINx`
//! synchronizer. The part suppresses a spike under 50 ns. The model has no filter,
//! so it passes any pulse the circuit resolves (§22.5.1).
//!
//! The datasheet gives the period and the minimums of Table 29-14, not where the edges sit
//! inside a bit. This bit table is a choice that meets every timing row of Table 29-14
//! from 100 kHz to 400 kHz. `T` is `16 + 2·TWBR·4^TWPS` (§22.5.2), `S = ⌊0.45·T⌋`, `L = T - S`
//! and `D = ⌊T/16⌋`. A length after the TWI releases a line counts from the cycle it reads that
//! line high, so a device that holds SCL low stretches the bit (§22.4). A length after the TWI
//! pulls a line low counts from that cycle, and another master's earlier SCL fall pulls SCL
//! low at once.
//!
//! - START on a free bus: SDA low at `w + L`, SCL low `S` later.
//! - Each bit after the SCL fall `f`: SDA at `f + D`, SCL released at `f + L`, SDA sampled
//!   when SCL reads high, SCL low `S` after that.
//! - STOP: SDA low at `w + D`, SCL released at `w + L`, SDA released `S` after SCL reads high.
//! - Repeated START: SDA released at `w + D`, SCL released at `w + L`, SDA low `L` after SCL
//!   reads high, SCL low `S` after that.
//!
//! `w` is the `TWCR` write's retire cycle, the same convention as an `SPDR` store. SCL stays low
//! while `TWINT` is set (§22.5.5). A master read releases SDA for the eight data bits and drives
//! the ninth from `TWEA` (§22.7.2). A 1 the master sends on an address bit, a write data bit, or
//! that ninth bit, read back as 0, loses arbitration, 0x38. An SDA change while SCL is high
//! inside a byte is a bus error, 0x00 (§22.4, §22.8). A START asked for while another master
//! holds the bus waits for its STOP.
//!
//! Slave modes, general call and `TWAMR` matching are not modelled, so this TWI never answers
//! its own address.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;

use orbe_mcu::{I2cHold, I2cOp};
use orbe_model::Time;

/// One record of the bus events of a TWI whose bus runs as records, ending at oscillator cycle
/// `end`, where a pin-level target acts on its last event. One with no event marks where a
/// transfer's lows start, or end with no STOP, for a host that asked for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct I2cOut {
    pub end: u64,
    pub ops: Vec<I2cOp>,
    /// The level changes a pin-level bus would have put on SCL and SDA since the record before.
    pub edges: Vec<TwiEdge>,
}

/// A level change of SCL or SDA on a bus of records, `after_ps` after oscillator cycle `cycle`.
/// This master's own changes land on a cycle, and a target's `I2cHold::target_hold_ps` after the
/// SCL fall that starts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TwiEdge {
    pub cycle: u64,
    pub after_ps: u64,
    pub scl: bool,
    pub high: bool,
}

use crate::Level;
use crate::chip::{OcPin, TwiCfg};
use crate::mux::PinMux;
use crate::periph::{Ctx, Gate, Touch};

use crate::regs::{
    TWAMR as REG_TWAMR, TWAR as REG_TWAR, TWBR as REG_TWBR, TWCR as REG_TWCR, TWDR as REG_TWDR,
    TWSR as REG_TWSR,
};

const TWINT: u8 = 1 << 7;
const TWEA: u8 = 1 << 6;
const TWSTA: u8 = 1 << 5;
const TWSTO: u8 = 1 << 4;
const TWWC: u8 = 1 << 3;
const TWEN: u8 = 1 << 2;
const TWIE: u8 = 1 << 0;

/// Control bits a program can store. `TWINT` and `TWWC` are separate.
const TWCR_STORE: u8 = TWEA | TWSTA | TWSTO | TWEN | TWIE;

/// One phase this master saw on the bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum I2cNote {
    Start {
        repeated: bool,
    },
    Address {
        addr: u8,
        read: bool,
        ack: bool,
    },
    Data {
        byte: u8,
        write: bool,
        ack: bool,
    },
    Stop,
    /// A transmitted 1 read back as 0, status 0x38.
    ArbitrationLost,
    /// A START or STOP inside an address or data byte, status 0x00.
    BusError,
}

/// `start` is the phase's first bus change, the first SCL or SDA edge the TWI read after the
/// cycle the previous phase ended while it owned the bus or had a phase under way, or `at` when
/// there was none. `at` is the cycle the phase
/// ended: `TWINT` set, or `TWSTO` cleared. Both are oscillator cycles from power-on, as a
/// USART's [`crate::Sent`] is, so a reset and a clock prescaler leave them in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct I2cStamp {
    pub start: u64,
    pub at: u64,
    pub note: I2cNote,
}

/// What the retiring `TWCR` write asked the bus to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Start {
        repeated: bool,
    },
    Address,
    DataTx,
    DataRx,
    Stop,
    StopThenStart,
    /// No row in Tables 22-2 or 22-3. Logged once, and this master releases its lines.
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    Scl,
    Sda,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Address,
    Write,
    Read,
}

/// The byte on the bus: what it sends, and what it has read so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Byte {
    kind: Kind,
    out: u8,
    got: u8,
    /// 0 to 8. Bit 8 is the acknowledge.
    bit: u8,
    ack: bool,
}

/// The next bus action of a phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// A START waits for another master's STOP.
    Busy,
    /// SDA falls for a START.
    StartSda { repeated: bool },
    /// SCL falls `S` after SDA, and the START ends.
    StartScl { repeated: bool },
    /// A repeated START releases SDA at `w + D`.
    RestartSda,
    /// A repeated START releases SCL at `w + L`.
    RestartScl,
    /// SDA takes the bit at `f + D`.
    Data(Byte),
    /// SCL is released at `f + L`.
    Release(Byte),
    /// SCL reads high: the bit is sampled.
    Sample(Byte),
    /// SCL falls `S` after it read high.
    Fall(Byte),
    /// SDA falls at `w + D` for a STOP.
    StopSda { then_start: bool },
    /// SCL is released at `w + L`.
    StopScl { then_start: bool },
    /// SDA is released `S` after SCL reads high.
    StopRise { then_start: bool },
    /// SDA reads high, and the STOP ends.
    StopEnd { then_start: bool },
}

/// `step` runs `delay` cycles after `line` reads `high`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sense {
    line: Line,
    high: bool,
    delay: u64,
}

/// SDA and SCL edges of one pad batch, in the order they took effect.
const EDGE_CAP: usize = 8;

/// SCL period in CPU cycles. `4^TWPS` is `1 << (2·TWPS)`.
pub(crate) fn scl_period(twbr: u8, twps: u8) -> u64 {
    let scale = 1u64 << (2 * u32::from(twps & 0x03));
    16 + 2 * u64::from(twbr) * scale
}

/// `(S, L, D)` of the bit table for period `t`.
pub(crate) fn lengths(t: u64) -> (u64, u64, u64) {
    let short = t * 45 / 100;
    (short, t - short, t / 16)
}

#[derive(Debug, Clone)]
pub(crate) struct Twi {
    twbr: u8,
    twps: u8,
    twar: u8,
    twdr: u8,
    /// `TWEA`, `TWSTA`, `TWSTO`, `TWEN`, `TWIE`. Not `TWINT` or `TWWC`.
    ctrl: u8,
    twint: bool,
    twwc: bool,
    /// Status code while `TWINT` is set. Reads as `0xF8` otherwise.
    status: u8,
    /// A START of this master and no STOP, loss or `TWEN` = 0 since.
    owns: bool,
    /// A START on the bus and no STOP since, from any master.
    busy: bool,
    step: Option<Step>,
    /// The cycle `step` runs, `u64::MAX` while it waits on `sense` or nothing.
    due: u64,
    sense: Option<Sense>,
    armed: Option<Action>,
    /// What the TWI pulls low.
    sda_low: bool,
    scl_low: bool,
    /// The levels it last read.
    sda_high: bool,
    scl_high: bool,
    /// The first edge read after the cycle the last phase ended.
    first: Option<u64>,
    /// The oscillator cycle the last phase ended, which can be several `CLKPR` divisions ago.
    ended: Option<u64>,
    edges: [(Line, bool, u64); EDGE_CAP],
    edge_len: u8,
    clock_on: bool,
    prr_off: bool,
    frozen_at: u64,
    sda: OcPin,
    scl: OcPin,
    vec: u8,
    out: VecDeque<I2cStamp>,
    twamr: u8,
    /// The bus runs as records, as the host armed it. Boxed, so the TWI stays within the size
    /// the device enum allows.
    rec: Option<Box<Records>>,
}

/// A TWI whose bus runs as records. It runs its bit table as before but moves no pad, except
/// while the bus stands still, as [`Twi::stalled`] says, and while its lines have no supply or a
/// switch in it moves. Each bus event a target acts on ends a record, and a record that reads waits for the targets' answer, which the host hands over at
/// the record's end. Its SDA, as this master reads it, is its own drive and the targets' answer,
/// each target change landing [`I2cHold::target_hold_ps`] after the SCL fall that starts it, as a
/// pin-level target drives it.
///
/// A transfer this master cuts off, by a reset, a cleared `TWEN` or a refused `TWCR` store, ends in
/// a record that says where it stood, and the bus goes on on its pins, where a target that holds
/// `SDA` holds the pad. The next START goes out as records again when both pads read high.
#[derive(Debug, Clone)]
pub(crate) struct Records {
    hold: I2cHold,
    /// The oscillator's frequency, to place a target's SDA change on an oscillator cycle.
    osc_hz: u64,
    /// A START waits for the next event to go out with it.
    pending_start: bool,
    outbox: VecDeque<I2cOut>,
    /// A record that reads waits for its answer.
    awaiting: Option<Ask>,
    /// The targets' answer to the last record that read.
    answer: u8,
    /// The address of the last transfer.
    called: u8,
    /// Whether the targets hold SDA low.
    target_low: bool,
    /// A targets' SDA change, low or released, that lands at this oscillator cycle, and the
    /// oscillator cycle of the SCL fall that starts it.
    due: Option<(u64, u64, bool)>,
    /// The line edges since the last record.
    edges: Vec<TwiEdge>,
    /// The oscillator cycle of the last SCL fall.
    fell: u64,
    /// The bus runs on its pins.
    pins: bool,
    /// The cycle after the one a transfer was cut off at with a target holding `SDA`. Its pad reads
    /// low by then.
    held: Option<u64>,
    /// How many of the last record's edges the cut made, which end it.
    let_go: usize,
    /// Sends a record with no event at each START's SDA fall, and where a store clears `TWEN` with
    /// a line low, so a host sees its lows from there.
    pub(crate) marks_start: bool,
    /// Whether the lines' pull-ups have a supply.
    pub(crate) fed: bool,
    /// The oscillator cycle that supply came at, and the cycles it takes to settle.
    pub(crate) fed_at: u64,
    pub(crate) settles: u64,
    /// Whether the ADC measures against the rail the lows move.
    pub(crate) measures: bool,
    /// Oscillator cycles around each move of a switch that may change a supply.
    pub(crate) moves: Arc<[Range<u64>]>,
}

/// What a record that reads asked for, and the oscillator cycle it ended at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ask {
    read: bool,
    at: u64,
}

impl Records {
    pub(crate) fn new(hold: I2cHold, osc_hz: u32) -> Records {
        Records {
            hold,
            osc_hz: u64::from(osc_hz.max(1)),
            pending_start: false,
            outbox: VecDeque::new(),
            awaiting: None,
            answer: 0xFF,
            called: 0,
            target_low: false,
            due: None,
            edges: Vec::new(),
            fell: 0,
            pins: false,
            held: None,
            let_go: 0,
            marks_start: false,
            fed: true,
            fed_at: 0,
            settles: 0,
            measures: false,
            moves: Arc::default(),
        }
    }

    /// Whether the lows count at oscillator cycle `at`, with a supply that is off or changes, or a
    /// reading of the ADC under way.
    fn away(&self, at: u64) -> bool {
        let settled = self.fed && (self.settles == 0 || at >= self.fed_at + self.settles);
        !settled || self.measures || self.moves.iter().any(|moves| moves.contains(&at))
    }

    /// The arming and the records that ended, which an in-run reset keeps.
    pub(crate) fn after_reset(self) -> Records {
        let mut kept = Records::new(self.hold, 1);
        kept.osc_hz = self.osc_hz;
        (kept.pins, kept.held, kept.let_go) = (self.pins, self.held, self.let_go);
        kept.outbox = self.outbox;
        kept.edges = self.edges;
        kept.marks_start = self.marks_start;
        (kept.fed, kept.moves) = (self.fed, self.moves);
        (kept.fed_at, kept.settles) = (self.fed_at, self.settles);
        kept
    }

    /// The oscillator cycle a target's SDA change lands at, after the SCL fall at oscillator
    /// cycle `fall`. It is the first picosecond of that cycle plus the target's hold, on the last
    /// cycle at or before it, where the chip reads a pad edge.
    fn target_cycle(&self, fall: u64) -> u64 {
        let ps = u128::from(self.time(fall).as_ps()) + u128::from(self.hold.target_hold_ps);
        u64::try_from(ps * u128::from(self.osc_hz) / 1_000_000_000_000)
            .expect("an oscillator cycle fits")
    }

    /// The first picosecond of oscillator cycle `cycle`.
    fn time(&self, cycle: u64) -> Time {
        let ps = (u128::from(cycle) * 1_000_000_000_000).div_ceil(u128::from(self.osc_hz));
        Time::from_ps(u64::try_from(ps).expect("a cycle inside the run"))
    }

    /// Whether a bit table whose SCL low is `low` CPU cycles, on a CPU clock of `cpu_hz`, has
    /// the low the hold allows.
    pub(crate) fn allows(&self, low: u64, cpu_hz: u32) -> bool {
        let ps = u128::from(low) * 1_000_000_000_000 / u128::from(cpu_hz.max(1));
        self.hold.allows(u64::try_from(ps).unwrap_or(u64::MAX))
    }
}

impl Twi {
    pub(crate) fn new(cfg: &TwiCfg) -> Self {
        Self {
            twbr: 0,
            twps: 0,
            twar: 0xFE,
            twdr: 0xFF,
            ctrl: 0,
            twint: false,
            twwc: false,
            status: 0xF8,
            owns: false,
            busy: false,
            step: None,
            due: u64::MAX,
            sense: None,
            armed: None,
            sda_low: false,
            scl_low: false,
            sda_high: false,
            scl_high: false,
            first: None,
            ended: None,
            edges: [(Line::Scl, false, 0); EDGE_CAP],
            edge_len: 0,
            clock_on: true,
            prr_off: false,
            frozen_at: 0,
            sda: cfg.sda,
            scl: cfg.scl,
            vec: cfg.vec,
            out: VecDeque::new(),
            twamr: 0,
            rec: None,
        }
    }

    /// Arms, replaces or disarms the bus as records.
    pub(crate) fn set_records(&mut self, rec: Option<Box<Records>>) {
        self.rec = rec;
    }

    /// The arming and the records that ended, which a reset at oscillator cycle `at` carries over.
    pub(crate) fn take_records_across_reset(&mut self, at: u64) -> Option<Box<Records>> {
        self.cut_off(at);
        self.rec.take().map(|rec| Box::new(rec.after_reset()))
    }

    /// This master lets both lines go at oscillator cycle `at`. On a bus of records a transfer under
    /// way ends there, and the bus goes on on its pins.
    fn cut_off(&mut self, at: u64) {
        let idle = matches!(
            self.step,
            None | Some(Step::Busy | Step::StartSda { repeated: false } | Step::StopEnd { .. })
        );
        if self.records_now().is_none() || (idle && !self.owns) {
            return;
        }
        self.land_target(at);
        let (clocks, bits) = self.stands();
        let (before, sda, scl) = (self.lines(), !self.sda_low, !self.scl_low);
        (self.sda_low, self.scl_low) = (false, false);
        let noted = self.records_now().map_or(0, |rec| rec.edges.len());
        self.note_lines(before, at);
        let rec = self.rec.as_deref_mut().expect("a bus of records");
        rec.let_go = rec.edges.len() - noted;
        let low = std::mem::take(&mut rec.target_low);
        rec.due = None;
        rec.pins = true;
        rec.held = low.then_some(at + 1);
        // Its pad falls a moment on, which is no START.
        self.sda_high &= !low;
        let fell = (!scl).then(|| rec.time(rec.fell));
        let start = std::mem::take(&mut rec.pending_start).then_some(I2cOp::Start);
        let cut = I2cOp::Cut {
            clocks,
            bits,
            sda,
            low,
            fell,
        };
        rec.outbox.push_back(I2cOut {
            end: at,
            ops: start.into_iter().chain([cut]).collect(),
            edges: std::mem::take(&mut rec.edges),
        });
    }

    /// The target at `address` lost its supply at oscillator cycle `at` and lets go of SDA. With SCL
    /// high that is a STOP inside a byte, which ends the records, and this returns whether it is.
    pub(crate) fn lose_target(&mut self, at: u64, address: u8) -> bool {
        if self.records_now().is_none_or(|rec| rec.called != address) {
            return false;
        }
        self.land_target(at);
        let before = self.lines();
        let rec = self.rec.as_deref_mut().expect("a bus of records");
        (rec.answer, rec.target_low, rec.due) = (0xFF, false, None);
        self.note_lines(before, at);
        if !before[0] || before == self.lines() {
            return false;
        }
        let rec = self.rec.as_deref_mut().expect("a bus of records");
        rec.pins = true;
        rec.outbox.push_back(I2cOut {
            end: at,
            ops: vec![I2cOp::Stop],
            edges: std::mem::take(&mut rec.edges),
        });
        true
    }

    /// Takes the transfer to its pins as SCL falls at CPU cycle `at`. The record says where in its
    /// byte it is, so a target goes on on its own and the move loses nothing.
    fn leave_records(&mut self, at: u64, ctx: &Ctx<'_>) {
        let (clocks, bits) = self.stands();
        self.emit(I2cOp::ToPins { clocks, bits }, at, ctx);
        let rec = self.rec.as_deref_mut().expect("a bus of records");
        (rec.pins, rec.target_low, rec.due) = (true, false, None);
    }

    /// How many clocks the byte on the bus has had, and the bits of the first 8. After a byte's
    /// ninth clock and SCL's fall it is the next one, which has had none.
    fn stands(&self) -> (u8, u8) {
        let sent = |byte: Byte, clocks: u8| {
            let bits = byte.out.checked_shr(8 - u32::from(clocks.min(8)));
            (clocks, bits.unwrap_or(0))
        };
        match self.step {
            Some(Step::Data(byte) | Step::Release(byte) | Step::Sample(byte)) => {
                sent(byte, byte.bit)
            }
            Some(Step::Fall(byte)) => sent(byte, byte.bit + 1),
            // SCL is high for a repeated START or a STOP, which a target takes for a bit until SDA
            // moves.
            Some(Step::StartSda { .. }) => (1, 1),
            Some(Step::StopRise { .. }) => (1, 0),
            _ => (0, 0),
        }
    }

    /// Moves a cut an input caused, and the edges it makes, to oscillator cycle `floor` at the
    /// soonest, where its pads move.
    pub(crate) fn cut_from(&mut self, floor: u64) {
        let Some(rec) = self.rec.as_deref_mut() else {
            return;
        };
        let Some(out) = (rec.outbox.back_mut())
            .filter(|out| out.end < floor && matches!(out.ops.last(), Some(I2cOp::Cut { .. })))
        else {
            return;
        };
        for edge in out.edges.iter_mut().rev().take(rec.let_go) {
            edge.cycle = floor;
        }
        out.end = floor;
        rec.held = rec.held.map(|_| floor + 1);
    }

    /// The records of a bus that runs as records now, and not on its pins.
    fn records_now(&self) -> Option<&Records> {
        self.rec.as_deref().filter(|rec| !rec.pins)
    }

    /// The bus runs as records.
    pub(crate) fn records(&self) -> Option<&Records> {
        self.rec.as_deref()
    }

    pub(crate) fn records_mut(&mut self) -> Option<&mut Records> {
        self.rec.as_deref_mut()
    }

    /// The pads of `SCL` and `SDA`, as pin ids.
    pub(crate) fn pin_ids(&self) -> [u32; 2] {
        [
            self.scl.port.pin_id(self.scl.bit),
            self.sda.port.pin_id(self.sda.bit),
        ]
    }

    /// SCL's low in a bit, in CPU cycles: from the fall to the release, `L` of the bit table.
    pub(crate) fn scl_low(&self) -> u64 {
        lengths(self.period()).1
    }

    /// Whether `TWEN` is set and the bus runs as records now.
    pub(crate) fn runs_records(&self) -> bool {
        self.enabled() && self.records_now().is_some()
    }

    /// The oscillator cycle of the first record not taken.
    pub(crate) fn record_due(&self) -> Option<u64> {
        self.rec.as_ref()?.outbox.front().map(|out| out.end)
    }

    /// Takes the records that end at or before oscillator cycle `through`.
    pub(crate) fn take_records(&mut self, through: u64) -> Vec<I2cOut> {
        let Some(rec) = self.rec.as_deref_mut() else {
            return Vec::new();
        };
        let n = rec
            .outbox
            .iter()
            .take_while(|out| out.end <= through)
            .count();
        rec.outbox.drain(..n).collect()
    }

    /// The targets' answer to the record that reads. A byte read puts its first bit on SDA
    /// from the SCL fall the record ended at.
    pub(crate) fn answered(&mut self, byte: u8) {
        let rec = self
            .rec
            .as_deref_mut()
            .expect("an answer on a bus of records");
        rec.answer = byte;
        // The transfer may have been cut off since.
        let Some(ask) = rec.awaiting.take().filter(|_| !rec.pins) else {
            return;
        };
        if ask.read {
            rec.due = Some((rec.target_cycle(ask.at), ask.at, byte & 0x80 == 0));
        }
    }

    /// A targets' SDA change from the SCL fall at CPU cycle `fall`, low or released.
    fn target_sda(&mut self, low: bool, fall: u64, ctx: &Ctx<'_>) {
        let fall = ctx.oscillator_cycles(fall);
        if let Some(rec) = self.rec.as_deref_mut().filter(|rec| !rec.pins) {
            rec.due = Some((rec.target_cycle(fall), fall, low));
        }
    }

    /// Lands a targets' SDA change due in a cycle before oscillator cycle `now`. One due in `now`
    /// comes after its start, where this master moves its own lines. A change of the
    /// line, which this master or a target pulls low, after the phase that ended stamps the next
    /// phase's start, as a pad edge does in `on_edge`.
    fn land_target(&mut self, now: u64) {
        let mine = self.owns || !matches!(self.step, None | Some(Step::Busy));
        let edge = self.target_edge();
        let Some(rec) = self.rec.as_deref_mut() else {
            return;
        };
        let Some((at, _, low)) = rec.due.filter(|&(at, _, _)| at < now) else {
            return;
        };
        rec.due = None;
        rec.target_low = low;
        rec.edges.extend(edge);
        if edge.is_some() && mine && self.ended.is_none_or(|end| at > end) {
            self.first = Some(self.first.map_or(at, |first| first.min(at)));
        }
    }

    /// Sends `op` as a record ending at CPU cycle `at`, with the START that waits.
    fn emit(&mut self, op: I2cOp, at: u64, ctx: &Ctx<'_>) {
        let Some(rec) = self.rec.as_deref_mut().filter(|rec| !rec.pins) else {
            return;
        };
        let end = ctx.oscillator_cycles(at);
        let mut ops = Vec::with_capacity(2);
        if std::mem::take(&mut rec.pending_start) {
            ops.push(I2cOp::Start);
            if let I2cOp::Write(byte) = op {
                rec.called = byte >> 1;
            }
        }
        ops.push(op);
        if matches!(op, I2cOp::Write(_) | I2cOp::Read) {
            rec.awaiting = Some(Ask {
                read: op == I2cOp::Read,
                at: end,
            });
        }
        let edges = std::mem::take(&mut rec.edges);
        rec.outbox.push_back(I2cOut { end, ops, edges });
    }

    /// The level `line` reads on a bus of records. That is released, as its pad reads it,
    /// unless this master pulls it low, and on SDA the targets' answer to `byte`'s bit where they
    /// drive it.
    fn level(&self, line: Line, byte: Option<Byte>) -> bool {
        let answer = self.rec.as_ref().map_or(0xFF, |rec| rec.answer);
        match line {
            Line::Scl => !self.scl_low && self.scl_high,
            Line::Sda => {
                let target = match byte.map(|b| (b.kind, b.bit)) {
                    Some((Kind::Address | Kind::Write, 8)) => answer & 1 != 0,
                    Some((Kind::Read, bit)) if bit < 8 => answer >> (7 - bit) & 1 != 0,
                    _ => true,
                };
                !self.sda_low && self.sda_high && target
            }
        }
    }

    fn running(&self) -> bool {
        self.clock_on && !self.prr_off
    }

    fn period(&self) -> u64 {
        scl_period(self.twbr, self.twps)
    }

    fn enabled(&self) -> bool {
        self.ctrl & TWEN != 0
    }

    pub(crate) fn set_clock_gate(&mut self, io: Option<bool>, prr: Option<bool>, cycle: u64) {
        let delta = Gate {
            clock_on: &mut self.clock_on,
            prr_off: &mut self.prr_off,
            frozen_at: &mut self.frozen_at,
        }
        .set(io, prr, cycle);
        if let Some(delta) = delta
            && self.due != u64::MAX
        {
            self.due = self.due.wrapping_add(delta);
        }
        if self.running() {
            self.resume(cycle);
        }
    }

    /// A level read or a STOP seen while frozen starts its step from the resume.
    fn resume(&mut self, cycle: u64) {
        if self.step == Some(Step::Busy) && !self.busy {
            let (_, long, _) = lengths(self.period());
            self.at(Step::StartSda { repeated: false }, cycle + long);
        }
        let byte = match self.step {
            Some(Step::Sample(byte)) => Some(byte),
            _ => None,
        };
        if let Some(sense) = self.sense
            && match self.records_now() {
                Some(_) => self.level(sense.line, byte),
                None => self.reads(sense.line),
            } == sense.high
        {
            self.sense = None;
            self.due = cycle + sense.delay;
        }
    }

    /// The next phase that ended at or before oscillator cycle `through`.
    pub(crate) fn take(&mut self, through: u64) -> Option<I2cStamp> {
        self.out.pop_front_if(|stamp| stamp.at <= through)
    }

    /// The phases that ended, which an in-run reset keeps.
    pub(crate) fn take_all(&mut self) -> VecDeque<I2cStamp> {
        std::mem::take(&mut self.out)
    }

    pub(crate) fn restore(&mut self, kept: VecDeque<I2cStamp>) {
        self.out = kept;
    }

    pub(crate) fn peek(&self, reg: u8) -> u8 {
        match reg {
            REG_TWBR => self.twbr,
            REG_TWSR => self.twsr(),
            REG_TWAR => self.twar,
            REG_TWDR => self.twdr,
            REG_TWCR => self.twcr_read(),
            REG_TWAMR => self.twamr & !1,
            _ => 0,
        }
    }

    /// `TWINT`, the status and a received `TWDR` change at an event or a pad edge.
    pub(crate) fn steady(&self, reg: u8) -> bool {
        matches!(
            reg,
            REG_TWBR | REG_TWSR | REG_TWAR | REG_TWDR | REG_TWCR | REG_TWAMR
        )
    }

    fn twsr(&self) -> u8 {
        let prescale = self.twps & 0x03;
        if self.twint {
            (self.status & 0xF8) | prescale
        } else {
            0xF8 | prescale
        }
    }

    fn twcr_read(&self) -> u8 {
        let mut value = self.ctrl & TWCR_STORE;
        if self.twint {
            value |= TWINT;
        }
        if self.twwc {
            value |= TWWC;
        }
        value
    }

    pub(crate) fn write(
        &mut self,
        reg: u8,
        value: u8,
        mux: &mut PinMux,
        ctx: &mut Ctx<'_>,
        cycle: u64,
    ) -> Touch {
        if !self.running() {
            return Touch::default();
        }
        self.store(reg, value, mux, ctx, cycle, false)
    }

    pub(crate) fn poke(
        &mut self,
        reg: u8,
        value: u8,
        mux: &mut PinMux,
        ctx: &mut Ctx<'_>,
        cycle: u64,
    ) -> Touch {
        if !self.running() {
            return Touch::default();
        }
        let touch = self.store(reg, value, mux, ctx, cycle, true);
        if self.armed.is_some() {
            self.launch(cycle, mux, ctx);
        }
        touch
    }

    /// The store has retired. The phase is measured from `cycle`.
    pub(crate) fn stamp(&mut self, cycle: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        if self.armed.is_some() {
            self.launch(cycle, mux, ctx);
        }
    }

    fn store(
        &mut self,
        reg: u8,
        value: u8,
        mux: &mut PinMux,
        ctx: &mut Ctx<'_>,
        cycle: u64,
        immediate: bool,
    ) -> Touch {
        let mut touch = Touch {
            irq: true,
            schedule: true,
            ..Touch::default()
        };
        match reg {
            REG_TWBR => self.twbr = value,
            REG_TWSR => self.twps = value & 0x03,
            REG_TWAR => {
                self.twar = value;
            }
            REG_TWDR => {
                if self.twint {
                    self.twdr = value;
                    self.twwc = false;
                } else {
                    self.twwc = true;
                }
            }
            REG_TWCR => {
                self.write_twcr(value, mux, ctx, cycle, immediate);
                if !immediate {
                    touch.stamp = self.armed.is_some();
                }
            }
            REG_TWAMR => {
                self.twamr = value & !1;
            }
            _ => {}
        }
        touch
    }

    /// `TWEN` hands the pins over as the store retires, as a GPIO store moves its own. `cycle`
    /// is where the store starts, which the host may have reached already.
    fn write_twcr(
        &mut self,
        value: u8,
        mux: &mut PinMux,
        ctx: &mut Ctx<'_>,
        cycle: u64,
        immediate: bool,
    ) {
        let report_at = immediate.then_some(cycle);
        let start_bit = value & TWINT != 0;
        let was_enabled = self.enabled();
        let status = if self.twint { self.status } else { 0xF8 };
        let owns = self.owns;
        self.ctrl = value & TWCR_STORE;
        if !self.enabled() {
            if was_enabled {
                // The `STS` retires two cycles on.
                self.cut_off(ctx.oscillator_cycles(cycle + 2));
                self.abort();
            }
            self.apply_pads(mux, ctx, report_at, cycle);
            self.armed = None;
            return;
        }
        if !was_enabled {
            self.sda_high = mux.pad_high(self.sda.port, self.sda.bit);
            self.scl_high = mux.pad_high(self.scl.port, self.scl.bit);
            self.busy = false;
            self.first = None;
        }
        self.apply_pads(mux, ctx, report_at, cycle);
        if self.step.is_some() {
            // The in-flight phase finishes on its own. A `TWEN` clear returned above (§22.9.2).
            self.armed = None;
            return;
        }
        let stop = self.ctrl & TWSTO != 0;
        // Idle `TWSTO` sends nothing and reads 0 after the write (§22.9.2).
        if !owns && stop {
            self.ctrl &= !TWSTO;
        }
        // Writing 0 leaves `TWINT`. Nothing starts while it stays set (§22.3.2).
        if !start_bit {
            return;
        }
        // Bit 7 clears `TWINT` and the other bits are already stored, so the
        // interrupt request is the result of this write (§22.9.2).
        self.twint = false;
        let start = self.ctrl & TWSTA != 0;
        // Tables 22-2 and 22-3, 0x38 with neither bit: the bus is released. Table 22-6, 0x00
        // with `TWSTO`: only the hardware recovers, and no STOP goes on the bus.
        if !owns && !start && (status == 0x38 || (status == 0x00 && stop)) {
            return;
        }
        self.armed = Some(self.choose(status, owns));
    }

    fn choose(&mut self, status: u8, owns: bool) -> Action {
        let sta = self.ctrl & TWSTA != 0;
        let sto = self.ctrl & TWSTO != 0;
        if sta && !sto {
            // 0x08, 0x10, 0x40 and 0x50 have no START row. They take the same path as
            // every other missing row.
            if owns && matches!(status, 0x08 | 0x10 | 0x40 | 0x50) {
                return Action::Invalid;
            }
            return Action::Start { repeated: owns };
        }
        if !owns {
            return Action::Invalid;
        }
        if !sta && !sto {
            return match status {
                0x08 | 0x10 => Action::Address,
                0x18 | 0x20 | 0x28 | 0x30 => Action::DataTx,
                0x40 | 0x50 => Action::DataRx,
                _ => Action::Invalid,
            };
        }
        if !sta && sto {
            return match status {
                0x18 | 0x20 | 0x28 | 0x30 | 0x48 | 0x58 => Action::Stop,
                _ => Action::Invalid,
            };
        }
        match status {
            0x18 | 0x20 | 0x28 | 0x30 | 0x48 | 0x58 => Action::StopThenStart,
            _ => Action::Invalid,
        }
    }

    fn launch(&mut self, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        let Some(action) = self.armed.take() else {
            return;
        };
        // A target's release after the phase before belongs to no phase that starts now.
        self.land_target(ctx.oscillator_cycles(at));
        if !self.running() || !self.enabled() {
            self.abort();
            return;
        }
        let (_, long, data) = lengths(self.period());
        let byte = |kind, out| Byte {
            kind,
            out,
            got: 0,
            bit: 0,
            ack: false,
        };
        match action {
            Action::Start { repeated } => {
                if repeated {
                    self.at(Step::RestartSda, at + data);
                } else if self.busy {
                    self.step = Some(Step::Busy);
                    self.due = u64::MAX;
                } else {
                    self.at(Step::StartSda { repeated: false }, at + long);
                }
            }
            Action::Address => self.at(Step::Data(byte(Kind::Address, self.twdr)), at + data),
            Action::DataTx => self.at(Step::Data(byte(Kind::Write, self.twdr)), at + data),
            Action::DataRx => self.at(Step::Data(byte(Kind::Read, 0xFF)), at + data),
            Action::Stop => self.at(Step::StopSda { then_start: false }, at + data),
            Action::StopThenStart => self.at(Step::StopSda { then_start: true }, at + data),
            Action::Invalid => {
                // One path for every missing row. This master releases its lines.
                // `busy` clears only when it owned the bus. Otherwise the SDA edge
                // while SCL is high keeps it.
                let owned = self.owns;
                self.cut_off(ctx.oscillator_cycles(at));
                self.abort();
                if owned {
                    self.busy = false;
                }
                self.drive(Some(false), Some(false), mux, ctx, at);
            }
        }
    }

    fn at(&mut self, step: Step, due: u64) {
        self.step = Some(step);
        self.sense = None;
        self.due = due;
    }

    /// `step` runs `delay` cycles after `line` reads `high`.
    fn when(&mut self, step: Step, line: Line, high: bool, delay: u64) {
        self.step = Some(step);
        self.due = u64::MAX;
        self.sense = Some(Sense { line, high, delay });
    }

    fn abort(&mut self) {
        self.step = None;
        self.sense = None;
        self.due = u64::MAX;
        self.armed = None;
        self.twint = false;
        self.ctrl &= !TWSTO;
        self.owns = false;
        // The next phase must not keep an edge recorded after the last one ended.
        self.first = None;
        if let Some(rec) = self.rec.as_deref_mut() {
            rec.pending_start = false;
        }
    }

    /// `running` masks the request while `PRTWI` is set or clkI/O is stopped.
    /// Vector 25's wake class is the TWI address match, so a pending master
    /// `TWINT` would otherwise wake power-down. SPI leaves its request up
    /// while frozen because that vector is other I/O, which power-down ignores.
    pub(crate) fn irq_bits(&self) -> u64 {
        if self.twint && self.ctrl & TWIE != 0 && self.running() {
            1u64 << self.vec
        } else {
            0
        }
    }

    /// Level request. Entry does not clear `TWINT` (§22.9.2).
    pub(crate) fn ack(&mut self, _vector: u8) {}

    pub(crate) fn next_event(&self) -> u64 {
        let awaiting = self.rec.as_ref().is_some_and(|rec| rec.awaiting.is_some());
        if self.running() && !awaiting {
            self.due
        } else {
            u64::MAX
        }
    }

    pub(crate) fn fire(&mut self, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        if !self.running() || self.due != at {
            return;
        }
        self.due = u64::MAX;
        if let Some(step) = self.step {
            self.act(step, at, mux, ctx);
        }
    }

    pub(crate) fn on_pad(&mut self, pin: u8, level: Level, at: u64) -> Touch {
        if !self.enabled() {
            return Touch::default();
        }
        let line = if u32::from(pin) == self.scl.port.pin_id(self.scl.bit) {
            Line::Scl
        } else if u32::from(pin) == self.sda.port.pin_id(self.sda.bit) {
            Line::Sda
        } else {
            return Touch::default();
        };
        let index = usize::from(self.edge_len);
        debug_assert!(
            index < EDGE_CAP,
            "more bus edges in one batch than the TWI keeps"
        );
        if index < EDGE_CAP {
            self.edges[index] = (line, level == Level::High, at);
            self.edge_len += 1;
        }
        Touch {
            schedule: true,
            irq: true,
            ..Touch::default()
        }
    }

    pub(crate) fn after_pad(&mut self, mux: &mut PinMux, ctx: &mut Ctx<'_>) -> Touch {
        let n = usize::from(self.edge_len);
        if n == 0 {
            return Touch::default();
        }
        self.edge_len = 0;
        for k in 0..n {
            let (line, high, at) = self.edges[k];
            self.on_edge(line, high, at, mux, ctx);
        }
        Touch {
            schedule: true,
            irq: true,
            ..Touch::default()
        }
    }

    fn on_edge(&mut self, line: Line, high: bool, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        let was = self.reads(line);
        match line {
            Line::Scl => self.scl_high = high,
            Line::Sda => self.sda_high = high,
        }
        if was == high {
            return;
        }
        let (idle, osc) = (self.step.is_none() && !self.owns, ctx.oscillator_cycles(at));
        if let Some(rec) = self.rec.as_deref_mut().filter(|rec| idle && rec.away(osc)) {
            rec.pins = true;
        }
        // On a bus of records this master moves no pad, and a pad edge is only the line's
        // released level, which the next sense reads.
        if self.records_now().is_some() {
            self.sense_records(at, mux, ctx);
            return;
        }
        // An edge on the cycle a phase ended belongs to that phase, as the edge ending it does.
        // Another master's traffic while this one waits or has lost belongs to no phase of its.
        let mine = self.owns || !matches!(self.step, None | Some(Step::Busy));
        let osc = ctx.oscillator_cycles(at);
        if mine && self.ended.is_none_or(|end| osc > end) {
            self.first.get_or_insert(osc);
        }
        if line == Line::Sda && self.scl_high {
            self.busy = !high;
        }
        if !self.running() {
            return;
        }
        match (self.step, line, high) {
            (Some(Step::Fall(_) | Step::Sample(_)), Line::Sda, _) if self.scl_high => {
                self.bus_error(at, mux, ctx);
                return;
            }
            (Some(Step::Busy), Line::Sda, true) if self.scl_high => {
                let (_, long, _) = lengths(self.period());
                self.at(Step::StartSda { repeated: false }, at + long);
                return;
            }
            // Another master's START: this one joins it (§22.4).
            (Some(step @ Step::StartSda { repeated: false }), Line::Sda, false)
                if self.scl_high =>
            {
                self.act(step, at, mux, ctx);
                return;
            }
            // Another master pulled SCL low first: this one pulls it low too (§22.4).
            (Some(step @ (Step::Fall(_) | Step::StartScl { .. })), Line::Scl, false) => {
                self.act(step, at, mux, ctx);
                return;
            }
            _ => {}
        }
        if let (Some(step), Some(sense)) = (self.step, self.sense)
            && sense.line == line
            && sense.high == high
        {
            self.sense = None;
            if sense.delay == 0 {
                self.act(step, at, mux, ctx);
            } else {
                self.due = at + sense.delay;
            }
        }
    }

    fn reads(&self, line: Line) -> bool {
        match line {
            Line::Scl => self.scl_high,
            Line::Sda => self.sda_high,
        }
    }

    /// Runs `step` at `at`, and sets the next one.
    fn act(&mut self, step: Step, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        let (short, long, data) = lengths(self.period());
        self.land_target(ctx.oscillator_cycles(at));
        match step {
            Step::Busy => {}
            Step::StartSda { repeated } => {
                if repeated && self.records_now().is_some_and(|rec| rec.target_low) {
                    // A target holds SDA for the byte the last ACK asked for, so it can't fall.
                    self.step = Some(step);
                    self.cut_off(ctx.oscillator_cycles(at));
                }
                let free = self.sda_high && self.scl_high;
                let osc = ctx.oscillator_cycles(at);
                if let Some(rec) = self.rec.as_deref_mut() {
                    if !repeated {
                        (rec.pins, rec.held) = (!free || rec.away(osc), None);
                    }
                    rec.pending_start = !rec.pins;
                }
                self.drive(Some(true), None, mux, ctx, at);
                self.mark_lows(ctx.oscillator_cycles(at));
                self.at(Step::StartScl { repeated }, at + short);
            }
            Step::StartScl { repeated } => {
                self.drive(None, Some(true), mux, ctx, at);
                self.owns = true;
                self.finish(if repeated { 0x10 } else { 0x08 });
                self.push(at, I2cNote::Start { repeated }, ctx);
            }
            Step::RestartSda => {
                self.drive(Some(false), None, mux, ctx, at);
                self.at(Step::RestartScl, at + (long - data));
            }
            Step::RestartScl => {
                self.drive(None, Some(false), mux, ctx, at);
                self.when(Step::StartSda { repeated: true }, Line::Scl, true, long);
            }
            Step::Data(byte) => {
                let release = match (byte.kind, byte.bit) {
                    (Kind::Read, 8) => self.ctrl & TWEA == 0,
                    (Kind::Read, _) | (_, 8) => true,
                    (_, bit) => byte.out & (0x80 >> bit) != 0,
                };
                self.drive(Some(!release), None, mux, ctx, at);
                self.at(Step::Release(byte), at + (long - data));
            }
            Step::Release(byte) => {
                self.drive(None, Some(false), mux, ctx, at);
                // A target takes a byte at its eighth SCL rise, and the master's ACK at the
                // ninth rise of a byte it read.
                match (byte.kind, byte.bit) {
                    (Kind::Address | Kind::Write, 7) => self.emit(I2cOp::Write(byte.out), at, ctx),
                    (Kind::Read, 8) => self.emit(I2cOp::MasterAck(self.sda_low), at, ctx),
                    _ => {}
                }
                self.when(Step::Sample(byte), Line::Scl, true, 0);
            }
            Step::Sample(mut byte) => {
                let high = if self.records_now().is_some() {
                    self.level(Line::Sda, Some(byte))
                } else {
                    self.sda_high
                };
                let sent = match byte.kind {
                    Kind::Read => byte.bit == 8,
                    Kind::Address | Kind::Write => byte.bit < 8,
                };
                let sent_one = sent && !self.sda_low;
                if sent_one && !high {
                    if byte.kind == Kind::Read && byte.bit == 8 {
                        self.twdr = byte.got;
                    }
                    self.drive(Some(false), Some(false), mux, ctx, at);
                    self.owns = false;
                    self.finish(0x38);
                    self.push(at, I2cNote::ArbitrationLost, ctx);
                    return;
                }
                match (byte.kind, byte.bit) {
                    (Kind::Read, 8) => byte.ack = self.sda_low,
                    (_, 8) => byte.ack = !high,
                    (_, bit) if high => byte.got |= 0x80 >> bit,
                    _ => {}
                }
                self.at(Step::Fall(byte), at + short);
            }
            Step::Fall(byte) => {
                let osc = ctx.oscillator_cycles(at);
                if self.records_now().is_some_and(|rec| rec.away(osc)) {
                    self.step = Some(step);
                    self.leave_records(at, ctx);
                }
                self.drive(None, Some(true), mux, ctx, at);
                // On a bus of records the targets drive SDA from this SCL fall, with the ACK
                // after a byte's last bit, a read byte's next bit, and a release after a read
                // byte.
                if let Some(answer) = self.records_now().map(|rec| rec.answer) {
                    match (byte.kind, byte.bit) {
                        (Kind::Address | Kind::Write, 7) => {
                            self.target_sda(answer & 1 == 0, at, ctx)
                        }
                        (Kind::Read, bit) if bit < 7 => {
                            self.target_sda(answer >> (6 - bit) & 1 == 0, at, ctx);
                        }
                        (Kind::Read, 7) => self.target_sda(false, at, ctx),
                        _ => {}
                    }
                }
                if byte.bit < 8 {
                    self.at(
                        Step::Data(Byte {
                            bit: byte.bit + 1,
                            ..byte
                        }),
                        at + data,
                    );
                } else {
                    self.end_byte(byte, at, ctx);
                    let read_next = match byte.kind {
                        Kind::Address => byte.out & 1 == 1 && byte.ack,
                        Kind::Read => byte.ack,
                        Kind::Write => false,
                    };
                    // A target puts a read byte's first bit on SDA from this fall, and releases
                    // its ACK otherwise.
                    if read_next {
                        self.emit(I2cOp::Read, at, ctx);
                    } else if byte.kind != Kind::Read {
                        self.target_sda(false, at, ctx);
                    }
                }
            }
            Step::StopSda { then_start } => {
                self.drive(Some(true), None, mux, ctx, at);
                self.at(Step::StopScl { then_start }, at + (long - data));
            }
            Step::StopScl { then_start } => {
                self.drive(None, Some(false), mux, ctx, at);
                self.when(Step::StopRise { then_start }, Line::Scl, true, short);
            }
            Step::StopRise { then_start } => {
                self.drive(Some(false), None, mux, ctx, at);
                self.emit(I2cOp::Stop, at, ctx);
                self.when(Step::StopEnd { then_start }, Line::Sda, true, 0);
            }
            Step::StopEnd { then_start } => {
                self.ctrl &= !TWSTO;
                self.owns = false;
                self.twint = false;
                self.push(at, I2cNote::Stop, ctx);
                if then_start {
                    self.at(Step::StartSda { repeated: false }, at + long);
                } else {
                    self.step = None;
                }
            }
        }
        if self.records_now().is_some() {
            self.sense_records(at, mux, ctx);
        }
    }

    /// On a bus of records, a line this master waits on reads at once what it and the targets
    /// put on it, since no pad moves.
    fn sense_records(&mut self, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        if let (Some(next), Some(sense)) = (self.step, self.sense) {
            let byte = match next {
                Step::Sample(byte) => Some(byte),
                _ => None,
            };
            if self.level(sense.line, byte) == sense.high {
                self.sense = None;
                if sense.delay == 0 {
                    self.act(next, at, mux, ctx);
                } else {
                    self.due = at + sense.delay;
                }
            }
        }
        self.apply_pads(mux, ctx, Some(at), at);
    }

    /// Whether this master has let SCL go and still reads it low, on a bus of records. The bus
    /// then stands still, held by nothing a record tells of, such as pull-ups with no supply. So
    /// the pad pulls SDA low for as long as the bit under way does, as on the edges.
    fn stalled(&self) -> bool {
        let waits = matches!(self.sense, Some(sense) if sense.line == Line::Scl && sense.high);
        waits && !self.scl_low && !self.scl_high
    }

    fn end_byte(&mut self, byte: Byte, at: u64, ctx: &Ctx<'_>) {
        let ack = byte.ack;
        let read = byte.out & 1 == 1;
        let (status, note) = match byte.kind {
            Kind::Address => (
                match (read, ack) {
                    (false, true) => 0x18,
                    (false, false) => 0x20,
                    (true, true) => 0x40,
                    (true, false) => 0x48,
                },
                I2cNote::Address {
                    addr: byte.out >> 1,
                    read,
                    ack,
                },
            ),
            Kind::Write => (
                if ack { 0x28 } else { 0x30 },
                I2cNote::Data {
                    byte: byte.out,
                    write: true,
                    ack,
                },
            ),
            Kind::Read => {
                self.twdr = byte.got;
                (
                    if ack { 0x50 } else { 0x58 },
                    I2cNote::Data {
                        byte: byte.got,
                        write: false,
                        ack,
                    },
                )
            }
        };
        self.finish(status);
        self.push(at, note, ctx);
    }

    /// A START or STOP inside a byte. Both lines are released (§22.8, Table 22-6).
    fn bus_error(&mut self, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        self.drive(Some(false), Some(false), mux, ctx, at);
        self.owns = false;
        self.finish(0x00);
        self.push(at, I2cNote::BusError, ctx);
    }

    fn finish(&mut self, status: u8) {
        self.status = status;
        self.twint = true;
        self.step = None;
        self.sense = None;
        self.due = u64::MAX;
    }

    fn push(&mut self, at: u64, note: I2cNote, ctx: &Ctx<'_>) {
        let end = ctx.oscillator_cycles(at);
        let start = self.first.take().unwrap_or(end);
        self.ended = Some(end);
        self.out.push_back(I2cStamp {
            start,
            at: end,
            note,
        });
    }

    /// `Some(true)` pulls the line low, `Some(false)` releases it, `None` leaves it.
    fn drive(
        &mut self,
        sda: Option<bool>,
        scl: Option<bool>,
        mux: &mut PinMux,
        ctx: &mut Ctx<'_>,
        at: u64,
    ) {
        // On a bus of records no pad moves, so this master's own change of a line counts as the
        // pad edge it would read at once. Releasing SDA under a target that holds it low is no
        // edge.
        if let Some(rec) = self.records_now() {
            let sda_line = |low: bool| !(low || rec.target_low);
            let changed = sda.is_some_and(|low| sda_line(low) != sda_line(self.sda_low))
                || scl.is_some_and(|low| low != self.scl_low);
            let mine = self.owns || !matches!(self.step, None | Some(Step::Busy));
            let osc = ctx.oscillator_cycles(at);
            if changed && mine && self.ended.is_none_or(|end| osc > end) {
                self.first = Some(self.first.map_or(osc, |first| first.min(osc)));
            }
        }
        let before = self.lines();
        if let Some(rec) = self.rec.as_deref_mut()
            && scl == Some(true)
            && !self.scl_low
        {
            rec.fell = ctx.oscillator_cycles(at);
        }
        if let Some(low) = sda {
            self.sda_low = low;
        }
        if let Some(low) = scl {
            self.scl_low = low;
        }
        self.apply_pads(mux, ctx, Some(at), at);
        self.note_lines(before, ctx.oscillator_cycles(at));
    }

    /// SCL and SDA on a bus of records, high where nothing pulls them low: this master's drive
    /// and, on SDA, the targets' answer. Both are high while the pads show the lines themselves.
    fn lines(&self) -> [bool; 2] {
        self.records_now().map_or([true; 2], |rec| {
            [!self.scl_low, !(self.sda_low || rec.target_low)]
        })
    }

    /// Whether a transfer of records is open.
    pub(crate) fn open(&self) -> bool {
        self.records_now().is_some() && (self.owns || self.sda_low || self.scl_low)
    }

    /// The levels of SCL and SDA on a bus of records, and their changes since the last record the
    /// host took. The changes hold those of the records it has not taken, and last a target's
    /// change of SDA that no event of this master has landed yet, such as its release after the
    /// ACK of a byte, however late the sketch asks for the next one. A line a target holds as its
    /// transfer is cut off counts as low until its pad shows it.
    pub(crate) fn line_edges(&self) -> ([bool; 2], Vec<TwiEdge>) {
        let Some(rec) = self.rec.as_deref() else {
            return (self.lines(), Vec::new());
        };
        let sent = rec.outbox.iter().flat_map(|out| &out.edges);
        let held = rec.held.map(|cycle| TwiEdge {
            cycle,
            after_ps: 0,
            scl: false,
            high: true,
        });
        let edges = sent.chain(&rec.edges).copied().chain(self.target_edge());
        let edges = edges.chain(held);
        (self.lines(), edges.collect())
    }

    /// The edge on SDA that a targets' change still due makes, if it makes one.
    fn target_edge(&self) -> Option<TwiEdge> {
        let rec = self.rec.as_deref()?;
        let (_, cycle, low) = rec.due?;
        let after = !(self.sda_low || low);
        (after == (self.sda_low || rec.target_low)).then_some(TwiEdge {
            cycle,
            after_ps: rec.hold.target_hold_ps,
            scl: false,
            high: after,
        })
    }

    /// Ends a record with no event at oscillator cycle `end`, where the host asked for them.
    fn mark_lows(&mut self, end: u64) {
        if let Some(rec) = (self.rec.as_deref_mut()).filter(|rec| rec.marks_start && !rec.pins) {
            rec.outbox.push_back(I2cOut {
                end,
                ops: Vec::new(),
                edges: Vec::new(),
            });
        }
    }

    /// Keeps each line that changed from `before` at oscillator cycle `cycle` as an edge, on a
    /// bus of records.
    fn note_lines(&mut self, before: [bool; 2], cycle: u64) {
        let after = self.lines();
        let Some(rec) = self.rec.as_deref_mut().filter(|rec| !rec.pins) else {
            return;
        };
        for (k, scl) in [(0, true), (1, false)] {
            if before[k] != after[k] {
                rec.edges.push(TwiEdge {
                    cycle,
                    after_ps: 0,
                    scl,
                    high: after[k],
                });
            }
        }
    }

    fn apply_pads(&mut self, mux: &mut PinMux, ctx: &mut Ctx<'_>, report_at: Option<u64>, at: u64) {
        let (sda, scl) = ((1u8 << self.sda.bit), (1u8 << self.scl.bit));
        let (mask, low) = if self.enabled() {
            // No pad of a bus of records pulls SCL low, so one that reads low has no supply on its
            // pull-ups. A host that draws the lows from their rail then takes them from the pads,
            // since a line that stayed high would pass a rail its own low pulls down.
            let moves = (self.records_now()).is_none_or(|rec| rec.marks_start && !self.scl_high);
            let sda_low = self.sda_low && (moves || self.stalled());
            let low =
                (if sda_low { sda } else { 0 }) | (if self.scl_low && moves { scl } else { 0 });
            (sda | scl, low)
        } else {
            self.sda_low = false;
            self.scl_low = false;
            (0, 0)
        };
        mux.set_twi_override(self.sda.port, mask, low, ctx, report_at, at);
    }
}

#[cfg(test)]
mod tests {}
