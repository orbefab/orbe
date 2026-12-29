//! I2C0 and I2C1 as bus masters: the command list, the two FIFOs of 32 bytes, the interrupts, and
//! SCL and SDA on the pads.
//!
//! The clock is the APB clock. SCL stays low for `I2C_SCL_LOW_PERIOD` plus 1 clocks. It stays high
//! for `I2C_SCL_HIGH_PERIOD` plus 7 clocks with the filter off, plus 8 with a threshold of up to
//! 2, and plus 6 and the threshold above that (table 21.3-1), counted from where SCL reads high.
//! So a slow rise or a device that holds SCL stretches the clock. SDA moves `I2C_SDA_HOLD_TIME`
//! after SCL falls and is read `I2C_SDA_SAMPLE_TIME` after SCL rises. A start holds SDA low for
//! `I2C_SCL_START_HOLD_TIME` before SCL falls, and a repeated start and a stop wait their setup
//! time after SCL rises. A level shorter than the filter's threshold does not count.
//!
//! `I2C_TRANS_START` runs the list from `I2C_COMD0` on. An END keeps SCL low until the next
//! `I2C_TRANS_START`, which runs the list from `I2C_COMD0` again. SCL that stays at one level for
//! more than `I2C_TIME_OUT` clocks during a list raises `I2C_TIME_OUT_INT`, and a 1 that reads back
//! as 0 raises `I2C_ARBITRATION_LOST_INT`. Either ends the list with both lines let go, and IDF
//! then resets the controller. `I2C_BUS_BUSY` goes by the starts and stops on the lines, and
//! reads 0 while an END holds SCL. The manual says "the I2C bus is busy transferring data", and
//! LovyanGFX and M5GFX wait for the bit to clear between an END and their stop.
//!
//! No source says these, so they are guesses:
//!
//! - A list starts one clock after its store, and a start waits until both lines read high.
//! - A byte that reads no ACK raises `I2C_ACK_ERR_INT`, and the controller sends the stop by
//!   itself. IDF's driver waits for the bus to go free then without asking for a stop.
//! - A read of 0 bytes does nothing, and the list goes on. The manual gives 1 as the least, but
//!   IDF's driver sends a read of 0 before each read of a single byte, and those come out right on
//!   real chips.
//! - A stop of a bus that is already free waits its two times and moves no line.
//! - A store of `I2C_TRANS_START` while a list runs does nothing. IDF's driver makes two after an
//!   ACK it misses.
//! - The time out also runs while an END holds SCL low.
//!
//! The model refuses the controller as a slave, a list that sends more than the FIFO holds, and
//! the RAM's own window, which IDF does not use.
//!
//! ESP32 TRM v5.9, chapter 21, and IDF v5.5.5, `components/soc/esp32/register/soc/i2c_reg.h`,
//! `components/hal/esp32/include/hal/i2c_ll.h` and `components/esp_driver_i2c/i2c_master.c`.

use std::collections::VecDeque;

use orbe_mcu::{I2cHold, I2cOp};

use super::blocks::Refused;
use super::outputs::NEVER;
use super::wire::{Does, Wire};
use crate::s3::Tick;

pub(crate) const BASES: [u32; 2] = [0x3ff5_3000, 0x3ff6_7000];
const PARTS: [&str; 2] = ["I2C0", "I2C1"];
/// `I2CEXT0_SCL_IN_IDX` and `I2CEXT0_SDA_IN_IDX`, then I2C1's. The outputs have the same.
/// `components/soc/esp32/include/soc/gpio_sig_map.h`.
pub(crate) const SIGNALS: [[u8; 2]; 2] = [[29, 30], [95, 96]];

const SCL_LOW_PERIOD: u32 = 0x00;
const CTR: u32 = 0x04;
const SR: u32 = 0x08;
const TO: u32 = 0x0c;
/// Only a slave's code sets it, and Arduino's does so before it turns the clock on. LovyanGFX and
/// M5GFX read it with every register up to `I2C_SDA_FILTER_CFG`, and store them all back.
pub(crate) const SLAVE_ADDR: u32 = 0x10;
/// The FIFOs' pointers, which the model does not keep, so it reads 0 only with both empty.
const RXFIFO_ST: u32 = 0x14;
const FIFO_CONF: u32 = 0x18;
pub(crate) const DATA: u32 = 0x1c;
const INT_RAW: u32 = 0x20;
const INT_CLR: u32 = 0x24;
const INT_ENA: u32 = 0x28;
const INT_ST: u32 = 0x2c;
const SDA_HOLD: u32 = 0x30;
const SDA_SAMPLE: u32 = 0x34;
const SCL_HIGH_PERIOD: u32 = 0x38;
/// The one word before `I2C_SDA_FILTER_CFG_REG` that holds no register.
const GAP: u32 = 0x3c;
const SCL_START_HOLD: u32 = 0x40;
const SCL_RSTART_SETUP: u32 = 0x44;
const SCL_STOP_HOLD: u32 = 0x48;
const SCL_STOP_SETUP: u32 = 0x4c;
const SCL_FILTER: u32 = 0x50;
const SDA_FILTER: u32 = 0x54;
const COMD0: u32 = 0x58;
const DATE: u32 = 0xf8;

const COMMANDS: usize = 16;
const WORDS: usize = COMD0 as usize / 4 + COMMANDS;
/// `SOC_I2C_FIFO_LEN`.
const DEPTH: usize = 32;

/// `I2C_SDA_FORCE_OUT` and `I2C_SCL_FORCE_OUT`, which IDF sets for open drain pins.
const FORCE_OUT: u32 = 3;
const SAMPLE_SCL_LEVEL: u32 = 1 << 2;
const MS_MODE: u32 = 1 << 4;
const TRANS_START: u32 = 1 << 5;
const TX_LSB_FIRST: u32 = 1 << 6;
const RX_LSB_FIRST: u32 = 1 << 7;

const NONFIFO_EN: u32 = 1 << 10;
const FIFO_ADDR_CFG_EN: u32 = 1 << 11;
const RX_FIFO_RST: u32 = 1 << 12;
const TX_FIFO_RST: u32 = 1 << 13;

const RXFIFO_FULL: u32 = 1 << 0;
const TXFIFO_EMPTY: u32 = 1 << 1;
const RXFIFO_OVF: u32 = 1 << 2;
const END_DETECT: u32 = 1 << 3;
const SLAVE_TRAN_COMP: u32 = 1 << 4;
const ARBITRATION_LOST: u32 = 1 << 5;
const MASTER_TRAN_COMP: u32 = 1 << 6;
const TRANS_COMPLETE: u32 = 1 << 7;
const TIME_OUT: u32 = 1 << 8;
const TRANS_STARTED: u32 = 1 << 9;
const ACK_ERR: u32 = 1 << 10;
/// `I2C_RX_REC_FULL_INT` and `I2C_TX_SEND_EMPTY_INT`, which count bytes of the RAM's window.
const RAM_INTERRUPTS: u32 = 1 << 11 | 1 << 12;

const COMMAND: u32 = 0x3fff;
const COMMAND_DONE: u32 = 1 << 31;

/// The bits each register keeps.
fn mask(offset: u32) -> Option<u32> {
    Some(match offset {
        SCL_LOW_PERIOD | SCL_HIGH_PERIOD | SCL_STOP_HOLD => 0x3fff,
        CTR => 0xff & !TRANS_START,
        TO => 0xf_ffff,
        FIFO_CONF => 0x03ff_ffff,
        INT_ENA => 0x1fff,
        SDA_HOLD | SDA_SAMPLE | SCL_START_HOLD | SCL_RSTART_SETUP | SCL_STOP_SETUP => 0x3ff,
        SCL_FILTER | SDA_FILTER => 0xf,
        _ if (COMD0..COMD0 + 4 * COMMANDS as u32).contains(&offset) => COMMAND | COMMAND_DONE,
        _ => return None,
    })
}

/// One command of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Start,
    Write {
        bytes: u8,
        check: bool,
        expect: bool,
    },
    Read {
        bytes: u8,
        nack: bool,
    },
    Stop,
    End,
}

impl Op {
    fn of(word: u32) -> Option<Op> {
        let bytes = word as u8;
        let bit = |bit: u32| word >> bit & 1 != 0;
        Some(match word >> 11 & 0x7 {
            0 => Op::Start,
            1 if bytes > 0 => Op::Write {
                bytes,
                check: bit(8),
                expect: bit(9),
            },
            2 => Op::Read {
                bytes,
                nack: bit(10),
            },
            3 => Op::Stop,
            4 => Op::End,
            _ => return None,
        })
    }
}

/// What the clock under way carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Bit,
    Ack,
    Start,
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// The next command begins, with SCL low.
    Resume,
    /// Waits for both lines to read high, and then sends a start.
    Free,
    /// SDA is low, and SCL falls next.
    StartHold,
    /// SCL is low, and SDA moves next.
    Low,
    /// SCL is low, and rises next.
    Set,
    /// SCL is let go, and has yet to read high.
    Rising,
    /// SCL is high, and SDA is read next, or moved for a start or a stop.
    High,
    /// SCL is high, and falls next.
    Read,
    /// SDA is let go for a stop, and has yet to read high.
    Stopping,
    /// The stop is on the lines, and its hold time runs.
    StopHold,
}

/// A list under way.
#[derive(Clone, Debug)]
struct Run {
    list: [u32; COMMANDS],
    command: usize,
    op: Op,
    phase: Phase,
    slot: Slot,
    /// The tick of its next step, or [`NEVER`] while it waits for a line.
    next: Tick,
    /// When SCL last fell or last read high.
    edge: Tick,
    bit: u8,
    byte: u8,
    /// The bytes left in the command, this one with them.
    left: u8,
    /// A byte read no ACK, so the stop is the controller's own.
    nack: bool,
}

/// A line as the controller reads it.
#[derive(Clone, Copy, Debug)]
struct Line {
    level: bool,
    since: Tick,
    /// The level before, once it had lasted for the filter's threshold.
    before: bool,
}

impl Line {
    fn note(&mut self, now: Tick, level: bool, filter: u64) {
        if level != self.level {
            if now.0 - self.since.0 >= filter {
                self.before = self.level;
            }
            self.level = level;
            self.since = now;
        }
    }

    /// The level at `now` behind the filter.
    fn filtered(&self, now: Tick, filter: u64) -> bool {
        if now.0 - self.since.0 >= filter {
            self.level
        } else {
            self.before
        }
    }
}

const SCL: usize = 0;
const SDA: usize = 1;

#[derive(Clone, Debug)]
pub(crate) struct I2c {
    index: usize,
    /// Ticks per APB clock.
    clock: u64,
    regs: [u32; WORDS],
    tx: VecDeque<u8>,
    rx: VecDeque<u8>,
    raw: u32,
    /// The levels it puts on SCL and SDA. A high one lets the line go.
    out: [bool; 2],
    lines: [Line; 2],
    busy: bool,
    /// An END holds SCL low.
    held: bool,
    run: Option<Run>,
    /// The bus, where its targets take its events whole and no pad moves.
    wire: Option<Wire>,
}

impl I2c {
    pub(crate) fn new(index: usize, clock: u64) -> I2c {
        let mut regs = [0; WORDS];
        for (offset, value) in [
            (CTR, FORCE_OUT),
            (FIFO_CONF, 0x0155_408b),
            (SCL_START_HOLD, 8),
            (SCL_RSTART_SETUP, 8),
            (SCL_FILTER, 8),
            (SDA_FILTER, 8),
        ] {
            regs[offset as usize / 4] = value;
        }
        let line = Line {
            level: false,
            since: Tick(0),
            before: false,
        };
        I2c {
            index,
            clock,
            regs,
            tx: VecDeque::new(),
            rx: VecDeque::new(),
            raw: 0,
            out: [true; 2],
            lines: [line; 2],
            busy: false,
            held: false,
            run: None,
            wire: None,
        }
    }

    /// Resets the controller at `now`, which goes on reading the lines.
    pub(crate) fn reset(&mut self, now: Tick) {
        *self = I2c {
            lines: self.lines,
            wire: self.wire.take(),
            ..I2c::new(self.index, self.clock)
        };
        self.drive(now);
    }

    /// Has the bus on `pads`, SCL's and SDA's, told by its events from now on, or by its edges
    /// with `None`.
    pub(crate) fn tell(&mut self, pads: Option<(u8, u8)>, hold: Option<I2cHold>) {
        if self.wire.as_ref().map(|wire| wire.pads) != pads {
            let wire = pads.zip(hold);
            self.wire = wire.map(|(pads, hold)| Wire::new(self.index, pads, hold, self.out));
        }
    }

    /// The bus it tells by its events.
    pub(crate) fn wire(&self) -> Option<&Wire> {
        self.wire.as_ref()
    }

    pub(crate) fn wire_mut(&mut self) -> Option<&mut Wire> {
        self.wire.as_mut()
    }

    /// Puts what it drives on the bus it tells by its events.
    fn drive(&mut self, now: Tick) {
        if let Some(wire) = &mut self.wire {
            wire.drive(now, self.out);
        }
    }

    /// Follows a change of the APB clock.
    pub(crate) fn reclock(&mut self, now: Tick, clock: u64) {
        let scale = |at: Tick| Tick(now.0 + at.0.saturating_sub(now.0) * clock / self.clock);
        if let Some(run) = self.run.as_mut().filter(|run| run.next != NEVER) {
            run.next = scale(run.next);
        }
        self.clock = clock;
    }

    /// Whether a list runs or an END holds the bus.
    pub(crate) fn runs(&self) -> bool {
        self.run.is_some() || self.held
    }

    /// The levels it puts on the pads of SCL and SDA.
    pub(crate) fn out(&self) -> [bool; 2] {
        if self.wire.is_some() {
            [true; 2]
        } else {
            self.out
        }
    }

    pub(crate) fn interrupt(&self) -> bool {
        self.pending() & self.reg(INT_ENA) != 0
    }

    fn reg(&self, offset: u32) -> u32 {
        self.regs[offset as usize / 4]
    }

    /// The raw interrupts, with the two that stand while a FIFO is at its threshold.
    fn pending(&self) -> u32 {
        let conf = self.reg(FIFO_CONF);
        let full = self.rx.len() as u32 > conf & 0x1f;
        let empty = (self.tx.len() as u32) < conf >> 5 & 0x1f;
        self.raw | if full { RXFIFO_FULL } else { 0 } | if empty { TXFIFO_EMPTY } else { 0 }
    }

    fn after(&self, at: Tick, clocks: u32) -> Tick {
        Tick(at.0 + u64::from(clocks) * self.clock)
    }

    /// The clocks SCL stays high once it reads high.
    fn high(&self) -> u32 {
        let filter = self.reg(SCL_FILTER);
        let more = match filter & 0x7 {
            _ if filter & 8 == 0 => 7,
            threshold @ 3.. => 6 + threshold,
            _ => 8,
        };
        self.reg(SCL_HIGH_PERIOD) + more
    }

    /// The ticks a level on `line` must last to count.
    fn filter(&self, line: usize) -> u64 {
        let filter = self.reg([SCL_FILTER, SDA_FILTER][line]);
        let threshold = if filter & 8 != 0 { filter & 0x7 } else { 0 };
        u64::from(threshold) * self.clock
    }

    /// When SCL has stayed at one level for too long.
    fn times_out(&self) -> Tick {
        self.after(self.lines[SCL].since, self.reg(TO) + 1)
    }

    /// The tick of its next own step, or of a target's on the bus it tells by its events. None
    /// comes before it has the answer to a record.
    pub(crate) fn next(&self) -> Tick {
        let step = self.run.as_ref().map_or(NEVER, |run| run.next);
        let step = if self.runs() {
            step.min(self.times_out())
        } else {
            step
        };
        match &self.wire {
            Some(wire) if wire.waits => NEVER,
            Some(wire) => step.min(wire.lands()),
            None => step,
        }
    }

    /// A tick no event of the bus it tells by its events comes before.
    pub(crate) fn tells(&self) -> Tick {
        let next = self.next();
        let Some(run) = self.run.as_ref().filter(|run| run.next != NEVER) else {
            return next;
        };
        if next == NEVER {
            return next;
        }
        let risen = matches!(run.phase, Phase::High | Phase::Read);
        // The whole clocks between its next step and the rise of the clock that ends in an event.
        let clocks = match (run.slot, run.op, risen) {
            (Slot::Bit, Op::Write { .. }, false) => 7 - run.bit,
            (Slot::Bit, Op::Write { .. }, true) if run.bit < 7 => 6 - run.bit,
            // The next is at the end of the ACK's clock at the earliest.
            (Slot::Bit, Op::Write { .. }, true) => 1,
            (Slot::Bit, Op::Read { .. }, false) => 8 - run.bit,
            (Slot::Bit, Op::Read { .. }, true) => 7 - run.bit,
            _ => 0,
        };
        let clock = self.reg(SCL_LOW_PERIOD) + 1 + self.high();
        self.after(run.next, u32::from(clocks) * clock)
            .min(self.times_out())
    }

    /// Takes the levels of the pads of SCL and SDA from `now` on.
    pub(crate) fn note(&mut self, now: Tick, pads: [bool; 2]) {
        let levels = match &self.wire {
            Some(wire) => {
                let lines = wire.lines();
                [pads[SCL] && lines[SCL], pads[SDA] && lines[SDA]]
            }
            None => pads,
        };
        let was = self.lines.map(|line| line.level);
        for (line, level) in levels.into_iter().enumerate() {
            let filter = self.filter(line);
            self.lines[line].note(now, level, filter);
        }
        if was[SCL] && levels[SCL] && was[SDA] != levels[SDA] {
            self.busy = was[SDA];
        }
        let [scl_filter, one] = [self.filter(SCL), self.clock];
        let Some(mut run) = self.run.take() else {
            return;
        };
        match run.phase {
            Phase::Free if run.next == NEVER && levels == [true; 2] => {
                run.next = Tick(now.0 + one);
            }
            Phase::Free if levels != [true; 2] => run.next = NEVER,
            Phase::Rising if levels[SCL] => {
                self.rose(&mut run, now);
                let op = match (run.slot, run.op) {
                    (Slot::Bit, Op::Write { .. }) if run.bit == 7 => Some(I2cOp::Write(run.byte)),
                    (Slot::Ack, Op::Read { nack, .. }) => Some(I2cOp::MasterAck(!nack)),
                    _ => None,
                };
                if let (Some(op), Some(wire)) = (op, &mut self.wire) {
                    wire.tell(now, op);
                }
            }
            // A spike the filter takes out.
            Phase::High if !levels[SCL] && now.0 - run.edge.0 < scl_filter => {
                (run.phase, run.next) = (Phase::Rising, NEVER);
            }
            Phase::Stopping if levels[SDA] => {
                run.phase = Phase::StopHold;
                run.next = self.after(now, self.reg(SCL_STOP_HOLD));
            }
            _ => {}
        }
        self.run = Some(run);
    }

    /// SCL reads high from `now` on.
    fn rose(&self, run: &mut Run, now: Tick) {
        run.phase = Phase::High;
        run.edge = now;
        let wait = match run.slot {
            Slot::Bit | Slot::Ack => SDA_SAMPLE,
            Slot::Start => SCL_RSTART_SETUP,
            Slot::Stop => SCL_STOP_SETUP,
        };
        run.next = self.after(now, self.reg(wait));
    }

    /// SCL fell at `now`, and its next clock carries `slot`.
    fn fell(&self, run: &mut Run, now: Tick, slot: Slot) {
        run.slot = slot;
        run.edge = now;
        run.phase = Phase::Low;
        run.next = self.after(now, self.reg(SDA_HOLD));
    }

    /// Begins the command `run` is at, with SCL low since `now`. An END ends the run.
    fn begin(&mut self, mut run: Run, now: Tick) {
        run.op = Op::of(run.list[run.command]).expect("a command checked at its start");
        match run.op {
            Op::End => {
                self.done(run.command);
                self.raw |= END_DETECT;
                self.held = true;
                return;
            }
            Op::Read { bytes: 0, .. } => return self.advance(run, now),
            Op::Start => self.fell(&mut run, now, Slot::Start),
            Op::Stop => self.fell(&mut run, now, Slot::Stop),
            Op::Write { bytes, .. } | Op::Read { bytes, .. } => {
                run.left = bytes;
                self.byte(&mut run, now);
            }
        }
        self.run = Some(run);
    }

    fn byte(&mut self, run: &mut Run, now: Tick) {
        run.bit = 0;
        run.byte = match run.op {
            Op::Write { .. } => self.tx.pop_front().expect("a byte counted at the start"),
            _ => 0,
        };
        if self.reg(CTR) & TX_LSB_FIRST != 0 {
            run.byte = run.byte.reverse_bits();
        }
        self.fell(run, now, Slot::Bit);
    }

    fn done(&mut self, command: usize) {
        self.regs[COMD0 as usize / 4 + command] |= COMMAND_DONE;
    }

    /// The level SDA takes in the clock under way.
    fn level(run: &Run) -> bool {
        match (run.slot, run.op) {
            (Slot::Bit, Op::Write { .. }) => run.byte >> (7 - run.bit) & 1 != 0,
            (Slot::Ack, Op::Read { nack, .. }) => nack,
            (Slot::Stop, _) => false,
            _ => true,
        }
    }

    /// Runs the step due at `now`, which [`I2c::next`] gave.
    pub(crate) fn step(&mut self, now: Tick) {
        let Some(wire) = &mut self.wire else {
            return self.step_own(now);
        };
        wire.land(now);
        // SCL falls at the end of a clock, and the targets move SDA after it.
        let fell = self.run.as_ref().filter(|run| {
            let steps = run.phase == Phase::Read && run.next <= now;
            steps && self.times_out() > now
        });
        let fell = fell.and_then(|run| match (run.slot, run.op) {
            (Slot::Bit, Op::Write { .. }) if run.bit == 7 => Some(Does::Ack),
            (Slot::Bit, Op::Read { .. }) if run.bit < 7 => Some(Does::Bit(run.bit + 1)),
            (Slot::Bit, Op::Read { .. }) => Some(Does::LetGo),
            (Slot::Ack, _) => Some(Does::Next),
            _ => None,
        });
        self.step_own(now);
        self.drive(now);
        let reads = self.run.as_ref().is_some_and(|run| {
            let starts = run.phase == Phase::Low && run.slot == Slot::Bit && run.bit == 0;
            starts && run.edge == now && matches!(run.op, Op::Read { .. })
        });
        if let Some(wire) = &mut self.wire {
            if let Some(does) = fell {
                wire.fell(now, does);
            }
            if reads {
                wire.reads(now);
            }
        }
    }

    /// Runs its own step due at `now`. A sample reads the lines as they stood before `now`.
    fn step_own(&mut self, now: Tick) {
        if self.runs() && self.times_out() <= now {
            self.give_up(TIME_OUT);
            return;
        }
        let Some(mut run) = self.run.take_if(|run| run.next <= now) else {
            return;
        };
        match run.phase {
            Phase::Resume => return self.begin(run, now),
            Phase::Free => {
                self.out[SDA] = false;
                self.raw |= TRANS_STARTED;
                run.phase = Phase::StartHold;
                run.next = self.after(now, self.reg(SCL_START_HOLD));
            }
            Phase::StartHold => {
                self.out[SCL] = false;
                return self.advance(run, now);
            }
            Phase::Low => {
                self.out[SDA] = I2c::level(&run);
                run.phase = Phase::Set;
                run.next = self.after(run.edge, self.reg(SCL_LOW_PERIOD) + 1);
            }
            Phase::Set => {
                self.out[SCL] = true;
                (run.phase, run.next) = (Phase::Rising, NEVER);
            }
            Phase::High => match run.slot {
                Slot::Bit | Slot::Ack => {
                    if !self.sample(&mut run, now) {
                        return self.give_up(ARBITRATION_LOST);
                    }
                    run.phase = Phase::Read;
                    run.next = self.after(run.edge, self.high()).max(now);
                }
                Slot::Start => {
                    run.phase = Phase::Free;
                    run.next = if self.lines[SDA].level { now } else { NEVER };
                }
                Slot::Stop => {
                    self.out[SDA] = true;
                    (run.phase, run.next) = (Phase::Stopping, NEVER);
                }
            },
            Phase::Read => {
                self.out[SCL] = false;
                match run.slot {
                    Slot::Bit if run.bit < 7 => {
                        run.bit += 1;
                        self.fell(&mut run, now, Slot::Bit);
                    }
                    Slot::Bit => self.fell(&mut run, now, Slot::Ack),
                    _ if run.nack => self.fell(&mut run, now, Slot::Stop),
                    _ if run.left > 1 => {
                        run.left -= 1;
                        self.byte(&mut run, now);
                    }
                    _ => return self.advance(run, now),
                }
            }
            Phase::StopHold => {
                self.busy = false;
                self.raw |= TRANS_COMPLETE;
                if !run.nack {
                    self.done(run.command);
                }
                return;
            }
            Phase::Rising | Phase::Stopping => unreachable!("they wait for a line"),
        }
        self.run = Some(run);
    }

    /// Ends the command `run` is at, and begins the next with SCL low since `now`.
    fn advance(&mut self, mut run: Run, now: Tick) {
        self.done(run.command);
        run.command += 1;
        self.begin(run, now);
    }

    /// Reads SDA in the middle of a clock. False when another device holds SDA low against a 1.
    fn sample(&mut self, run: &mut Run, now: Tick) -> bool {
        let sda = self.lines[SDA].filtered(now, self.filter(SDA));
        match (run.slot, run.op) {
            (Slot::Bit, Op::Read { .. }) => {
                run.byte = run.byte << 1 | u8::from(sda);
                if run.bit == 7 {
                    let lsb = self.reg(CTR) & RX_LSB_FIRST != 0;
                    let byte = if lsb {
                        run.byte.reverse_bits()
                    } else {
                        run.byte
                    };
                    if self.rx.len() < DEPTH {
                        self.rx.push_back(byte);
                    } else {
                        self.raw |= RXFIFO_OVF;
                    }
                }
            }
            (Slot::Ack, Op::Write { check, expect, .. }) => {
                self.raw |= MASTER_TRAN_COMP;
                if check && sda != expect {
                    self.raw |= ACK_ERR;
                    run.nack = true;
                }
            }
            (slot, _) => {
                if slot == Slot::Ack {
                    self.raw |= MASTER_TRAN_COMP;
                }
                return sda || !self.out[SDA];
            }
        }
        true
    }

    /// Ends the list with both lines let go.
    fn give_up(&mut self, why: u32) {
        self.raw |= why;
        self.run = None;
        self.held = false;
        self.out = [true; 2];
    }

    /// Starts the list at `now`.
    fn start(&mut self, now: Tick) -> Result<(), Refused> {
        let refused = |what| Err(Refused::Setting(PARTS[self.index], what));
        let ctr = self.reg(CTR);
        if ctr & MS_MODE == 0 {
            return refused(SLAVE);
        }
        if ctr & FORCE_OUT != FORCE_OUT {
            return refused("a line it drives high too");
        }
        if ctr & SAMPLE_SCL_LEVEL != 0 {
            return refused("data read while SCL is low");
        }
        if self.reg(SDA_HOLD) > self.reg(SCL_LOW_PERIOD) || self.reg(SDA_SAMPLE) > self.high() {
            return refused("a clock too short for its data");
        }
        let first = COMD0 as usize / 4;
        let list: [u32; COMMANDS] = self.regs[first..].try_into().expect("16 commands");
        let mut bytes = 0;
        for (n, &word) in list.iter().enumerate() {
            match Op::of(word) {
                None => return refused("a command the manual does not list"),
                Some(Op::Stop | Op::End) => break,
                Some(Op::Write { .. } | Op::Read { .. }) if n == 0 && !self.held => {
                    return refused("a list with no start");
                }
                Some(Op::Write { bytes: more, .. }) => bytes += usize::from(more),
                _ => {}
            }
            if n + 1 == COMMANDS {
                return refused("a list with no end");
            }
        }
        if bytes > self.tx.len() {
            return refused("a list that sends more than the FIFO holds");
        }
        let low = u64::from(self.reg(SCL_LOW_PERIOD) + 1) * self.clock;
        if self.wire.as_ref().is_some_and(|wire| !wire.allows(low)) {
            return refused("a clock with SCL low for 300 ns or less");
        }
        let op = Op::of(list[0]).expect("checked above");
        let mut run = Run {
            list,
            command: 0,
            op,
            phase: Phase::Resume,
            slot: Slot::Start,
            next: Tick(now.0 + self.clock),
            edge: now,
            bit: 0,
            byte: 0,
            left: 0,
            nack: false,
        };
        let levels = self.lines.map(|line| line.level);
        match op {
            _ if std::mem::take(&mut self.held) => {}
            Op::Start => {
                run.phase = Phase::Free;
                if levels != [true; 2] {
                    run.next = NEVER;
                }
            }
            Op::End => return refused("a list with no start"),
            _ if levels == [true; 2] => {
                run.phase = Phase::StopHold;
                let wait = self.reg(SCL_STOP_SETUP) + self.reg(SCL_STOP_HOLD);
                run.next = self.after(now, wait);
            }
            _ if levels[SCL] => {
                run.slot = Slot::Stop;
                self.rose(&mut run, now);
            }
            _ => self.fell(&mut run, now, Slot::Stop),
        }
        // The time SCL has rested at its level so far does not count.
        self.lines[SCL].since = now;
        self.run = Some(run);
        Ok(())
    }

    /// The register at `offset`. A read of the FIFO takes a byte from it.
    pub(crate) fn read(&mut self, offset: u32) -> Option<u32> {
        Some(match offset {
            SR => {
                let counts = (self.rx.len() as u32) << 8 | (self.tx.len() as u32) << 18;
                counts | u32::from(self.busy && !self.held) << 4
            }
            DATA => self.rx.pop_front().unwrap_or(0).into(),
            INT_RAW => self.pending(),
            INT_ST => self.pending() & self.reg(INT_ENA),
            RXFIFO_ST if !(self.rx.is_empty() && self.tx.is_empty()) => return None,
            INT_CLR | RXFIFO_ST | SLAVE_ADDR | GAP => 0,
            DATE => 0x1604_2000,
            _ => {
                mask(offset)?;
                self.reg(offset)
            }
        })
    }

    pub(crate) fn write(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
    ) -> Option<Result<(), Refused>> {
        let refused = |what| Some(Err(Refused::Setting(PARTS[self.index], what)));
        match offset {
            DATA if self.tx.len() == DEPTH => return refused("a store to a full FIFO"),
            DATA => self.tx.push_back(value as u8),
            INT_CLR => self.raw &= !value,
            SLAVE_ADDR if value != 0 => return refused(SLAVE),
            SR | RXFIFO_ST | INT_RAW | INT_ST | DATE | SLAVE_ADDR | GAP => {}
            INT_ENA if value & (SLAVE_TRAN_COMP | RAM_INTERRUPTS) != 0 => return refused(SLAVE),
            FIFO_CONF if value & (NONFIFO_EN | FIFO_ADDR_CFG_EN) != 0 => {
                return refused("its RAM without the FIFO");
            }
            _ => {
                self.regs[offset as usize / 4] = value & mask(offset)?;
                if offset == FIFO_CONF {
                    let writes = |run: &Run| !run.nack && value & TX_FIFO_RST != 0;
                    if self.run.as_ref().is_some_and(writes) {
                        return refused("a reset of the FIFO while a list runs");
                    }
                    if value & TX_FIFO_RST != 0 {
                        self.tx.clear();
                    }
                    if value & RX_FIFO_RST != 0 {
                        self.rx.clear();
                    }
                }
                if offset == CTR && value & TRANS_START != 0 && self.run.is_none() {
                    return Some(self.start(now));
                }
            }
        }
        Some(Ok(()))
    }
}

pub(crate) const SLAVE: &str = "a use as a slave";

#[cfg(test)]
mod tests {
    use super::*;

    /// The model keeps no pointers into the FIFOs, so `I2C_RXFIFO_ST` has a value only with both
    /// empty.
    #[test]
    fn the_fifos_pointers_read_only_while_both_are_empty() {
        let mut i2c = I2c::new(0, 1);
        assert_eq!(i2c.read(RXFIFO_ST), Some(0));
        i2c.write(Tick(0), DATA, 0x55).unwrap().unwrap();
        assert_eq!(i2c.read(RXFIFO_ST), None);
    }
}
