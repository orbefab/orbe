//! A bus whose targets take its events whole. The controller runs as ever, but its pads let go of
//! both lines, and it reads here what the lines would do: what it puts on them, and what the
//! targets answer.
//!
//! A target moves SDA [`I2cHold::target_hold_ps`] after SCL falls. Each event is a record. The
//! controller waits at the end of a byte it wrote for the ACK, and at the start of one it reads
//! for the byte.

use orbe_mcu::{I2cHold, I2cOp};
use orbe_model::Time;

use super::outputs::NEVER;
use super::records::Events;
use crate::host::{tick, time};
use crate::s3::Tick;
use crate::s3::i2c::OutEdge;

const SCL: usize = 0;
const SDA: usize = 1;

#[derive(Clone, Debug)]
pub(crate) struct Wire {
    /// The controller, and the pads of its SCL and SDA.
    index: usize,
    pub(crate) pads: (u8, u8),
    hold: I2cHold,
    /// What the controller puts on SCL and SDA, high where it lets go.
    out: [bool; 2],
    /// A target holds SDA low, and what it does next, from the fall of SCL that has it do so.
    target_low: bool,
    due: Option<(Tick, bool)>,
    /// The targets' last answer, and whether one is owed.
    answer: u8,
    pub(crate) waits: bool,
    /// The fall of SCL that starts a byte whose answer is owed.
    asked: Option<Tick>,
    /// A start is on the lines that no record has told.
    start: bool,
    /// The last byte was an address to read, or a read byte the controller took with an ACK. A
    /// target that has it goes on with the next byte at the fall of SCL.
    gives: bool,
    /// That byte is told, and the controller has yet to clock it.
    given: bool,
    edges: Vec<OutEdge>,
    made: Vec<Events>,
}

impl Wire {
    pub(crate) fn new(index: usize, pads: (u8, u8), hold: I2cHold, out: [bool; 2]) -> Wire {
        Wire {
            index,
            pads,
            hold,
            out,
            target_low: false,
            due: None,
            answer: 0xff,
            waits: false,
            asked: None,
            start: false,
            gives: false,
            given: false,
            edges: Vec::new(),
            made: Vec::new(),
        }
    }

    /// Whether SCL stays low for longer than a target takes to move SDA, with `low` ticks of it.
    pub(crate) fn allows(&self, low: u64) -> bool {
        self.hold.allows(time(Tick(low)).as_ps())
    }

    /// The levels of SCL and SDA.
    pub(crate) fn lines(&self) -> [bool; 2] {
        [self.out[SCL], self.out[SDA] && !self.target_low]
    }

    /// The tick at which a target moves SDA next.
    pub(crate) fn lands(&self) -> Tick {
        self.due.map_or(NEVER, |(fall, _)| {
            tick(Time::from_ps(time(fall).as_ps() + self.hold.target_hold_ps))
        })
    }

    /// Moves SDA for the targets where that is due by `now`.
    pub(crate) fn land(&mut self, now: Tick) {
        if self.lands() <= now
            && let Some((fall, low)) = self.due.take()
        {
            let before = self.lines();
            self.target_low = low;
            self.note(before, fall, self.hold.target_hold_ps);
        }
    }

    fn note(&mut self, before: [bool; 2], at: Tick, after_ps: u64) {
        let after = self.lines();
        for line in [SCL, SDA] {
            if before[line] != after[line] {
                self.edges.push(OutEdge {
                    at,
                    after_ps,
                    scl: line == SCL,
                    high: after[line],
                });
            }
        }
    }

    /// The controller puts `out` on the lines at `now`. SDA that moves while SCL is high is a
    /// start or a stop.
    pub(crate) fn drive(&mut self, now: Tick, out: [bool; 2]) {
        let before = self.lines();
        self.out = out;
        self.note(before, now, 0);
        let after = self.lines();
        if before[SCL] && after[SCL] && before[SDA] != after[SDA] {
            (self.gives, self.given) = (false, false);
            if after[SDA] {
                self.tell(now, I2cOp::Stop);
            } else {
                self.start = true;
            }
        }
    }

    /// What the targets do on SDA after the fall of SCL at `now`: in a written byte's ACK clock,
    /// their answer, in a read byte's clock of `bit`, that bit of it, after an ACK the first bit of
    /// the next byte if they are read, and else nothing.
    pub(crate) fn fell(&mut self, now: Tick, does: Does) {
        if does == Does::Next && self.gives {
            self.given = true;
            return self.tell(now, I2cOp::Read);
        }
        let low = match does {
            Does::Ack => self.answer & 1 == 0,
            Does::Bit(bit) => self.answer >> (7 - bit) & 1 == 0,
            Does::Next | Does::LetGo => false,
        };
        self.due = Some((now, low));
    }

    /// The controller starts to clock in a byte at `now`.
    pub(crate) fn reads(&mut self, now: Tick) {
        if !std::mem::take(&mut self.given) {
            self.tell(now, I2cOp::Read);
        }
    }

    /// `op` ends at `now`, and with it a record.
    pub(crate) fn tell(&mut self, now: Tick, op: I2cOp) {
        self.gives = match op {
            I2cOp::Write(byte) => self.start && byte & 1 != 0,
            I2cOp::MasterAck(ack) => ack,
            _ => false,
        };
        self.waits = matches!(op, I2cOp::Write(_) | I2cOp::Read);
        self.asked = (op == I2cOp::Read).then_some(now);
        let start = std::mem::take(&mut self.start).then_some(I2cOp::Start);
        self.made.push(Events {
            i2c: self.index,
            pads: self.pads,
            end: now,
            ops: start.into_iter().chain([op]).collect(),
            edges: std::mem::take(&mut self.edges),
        });
    }

    /// The targets answer the last record with `byte`.
    pub(crate) fn answered(&mut self, byte: u8) {
        self.waits = false;
        // An address nobody has.
        self.gives &= byte & 1 == 0;
        self.answer = byte;
        if let Some(fall) = self.asked.take() {
            self.fell(fall, Does::Bit(0));
        }
    }

    pub(crate) fn take_made(&mut self) -> std::vec::Drain<'_, Events> {
        self.made.drain(..)
    }
}

/// What the targets do in one clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Does {
    Ack,
    Bit(u8),
    /// What comes after an ACK.
    Next,
    LetGo,
}
