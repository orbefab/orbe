//! The I2C controllers, whose pads another device answers on.
//!
//! What a device puts on a pad may depend on the level the chip last put there. So no step of
//! these comes after a change of a pad the run has yet to tell of, though the cores may stand a
//! few cycles past it by then.

use super::i2c::{self, I2c};
use super::outputs::NEVER;
use super::pins::Pins;
use crate::s3::Tick;

/// Each part's bit in `DPORT_PERIP_CLK_EN_REG`, with its base.
pub(crate) const CLOCKS: [(u32, u32); 2] = [(7, i2c::BASES[0]), (18, i2c::BASES[1])];

/// The bit of the part at `base`.
pub(crate) fn clock(base: u32) -> Option<u32> {
    let found = CLOCKS.iter().find(|clock| clock.1 == base);
    found.map(|clock| clock.0)
}

/// The peripheral inputs these follow, one bit for each signal.
pub(crate) const INPUTS: u128 = 0b11 << i2c::SIGNALS[0][0] | 0b11 << i2c::SIGNALS[1][0];

#[derive(Clone, Debug)]
pub(crate) struct Buses {
    i2c: [I2c; 2],
    /// The controllers a pad gives a level to, one bit each.
    listening: u8,
    /// The tick of the next step.
    pub(crate) next: Tick,
    /// The tick of the last step or level.
    pub(crate) at: Tick,
}

impl Buses {
    /// The parts with an APB clock of `clock` ticks.
    pub(crate) fn new(clock: u64) -> Buses {
        Buses {
            i2c: [0, 1].map(|index| I2c::new(index, clock)),
            listening: 0,
            next: NEVER,
            at: Tick(0),
        }
    }

    fn plan(&mut self) {
        let next = self.i2c.iter().map(I2c::next).min();
        self.next = next.unwrap_or(NEVER);
    }

    /// Follows a change of the APB clock.
    pub(crate) fn reclock(&mut self, now: Tick, clock: u64) {
        self.i2c.iter_mut().for_each(|i2c| i2c.reclock(now, clock));
        self.plan();
    }

    /// The levels of the interrupt lines.
    pub(crate) fn lines(&self) -> [bool; 2] {
        self.i2c.each_ref().map(I2c::interrupt)
    }

    /// Looks again at which inputs a pad gives a level to, and takes every level.
    pub(crate) fn watch(&mut self, pins: &Pins, now: Tick) {
        self.listening = 0b11;
        self.hear(pins, now);
        let given = |index: &usize| {
            let signals = i2c::SIGNALS[*index].iter();
            signals.copied().any(|signal| pins.gives(signal))
        };
        self.listening = (0..2)
            .filter(given)
            .fold(0, |bits, index| bits | 1 << index);
    }

    /// Takes the levels of the inputs at `now`.
    pub(crate) fn hear(&mut self, pins: &Pins, now: Tick) {
        if self.listening == 0 {
            return;
        }
        self.at = self.at.max(now);
        for (index, i2c) in self.i2c.iter_mut().enumerate() {
            if self.listening >> index & 1 != 0 {
                let levels = i2c::SIGNALS[index].map(|signal| pins.input_signal(signal));
                i2c.note(self.at, levels);
            }
        }
        self.plan();
    }

    /// Puts the levels of the outputs on their pads.
    pub(crate) fn show(&self, pins: &mut Pins) {
        for (i2c, signals) in self.i2c.iter().zip(i2c::SIGNALS) {
            for (signal, level) in signals.into_iter().zip(i2c.out()) {
                pins.set_signal(signal, level);
            }
        }
    }

    /// Runs the step due at [`Buses::next`].
    pub(crate) fn step(&mut self, pins: &mut Pins) {
        self.at = self.next;
        for i2c in &mut self.i2c {
            if i2c.next() <= self.at {
                i2c.step(self.at);
            }
        }
        self.show(pins);
        self.plan();
    }

    /// The next tick at which a pad of `nets` may change.
    pub(crate) fn next_change(&self, pins: &Pins, nets: u64) -> Tick {
        let reaches = |signals: [u8; 2]| signals.iter().any(|&line| pins.route(line) & nets != 0);
        let ports = self.i2c.iter().zip(i2c::SIGNALS);
        let next = ports.filter(|&(_, signals)| reaches(signals));
        next.map(|(i2c, _)| i2c.next()).min().unwrap_or(NEVER)
    }

    fn port(base: u32) -> usize {
        usize::from(base == i2c::BASES[1])
    }

    /// The register at `offset` of the part at `base`.
    pub(crate) fn read(&mut self, base: u32, offset: u32) -> Option<u32> {
        self.i2c[Self::port(base)].read(offset)
    }

    /// A store at `offset` of the part at `base`.
    pub(crate) fn write(
        &mut self,
        now: Tick,
        base: u32,
        offset: u32,
        value: u32,
    ) -> Option<Result<(), super::blocks::Refused>> {
        let stored = self.i2c[Self::port(base)].write(now, offset, value);
        self.plan();
        stored
    }

    /// Resets the part at `base`.
    pub(crate) fn reset(&mut self, base: u32) {
        self.i2c[Self::port(base)].reset();
        self.plan();
    }

    /// Whether the part at `base` is in the middle of a transfer.
    pub(crate) fn runs(&self, base: u32) -> bool {
        self.i2c[Self::port(base)].runs()
    }
}
