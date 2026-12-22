//! The peripherals that send a waveform to the pads by themselves, or follow one: the LED PWM,
//! the motor PWMs, the RMT and the pulse counter.
//!
//! A waveform on a pad that something watches, which is a net, a pin interrupt or a peripheral's
//! input, goes to the pad edge by edge. One on any other pad is worked out when a sketch reads
//! the pads. So a fast clock on a pin nothing looks at does not slow the run.

use super::blocks::Refused;
use super::ledc::{self, Ledc};
use super::motor::{self, Motor};
use super::pcnt::{self, Pcnt};
use super::pins::{LEDC_SIGNAL, MOTOR_SIGNALS, Pins, RMT_INPUT, RMT_SIGNAL};
use super::rmt::{self, Rmt};
use super::uart::Clocks;
use crate::s3::Tick;

/// The tick of a step nothing waits for.
pub(crate) const NEVER: Tick = Tick(u64::MAX);

/// The bits of `count` signals from `first` on, in a set of GPIO matrix signals. The signals
/// here all lie below 128.
const fn bits(first: u8, count: usize) -> u128 {
    ((1 << count) - 1) << first
}

const LEDC: u128 = bits(LEDC_SIGNAL, ledc::CHANNELS);
const MOTOR: u128 = bits(MOTOR_SIGNALS[0], motor::OUTPUTS) | bits(MOTOR_SIGNALS[1], motor::OUTPUTS);
const RMT: u128 = bits(RMT_SIGNAL, rmt::CHANNELS);
const ALL: u128 = LEDC | MOTOR | RMT;

/// Each part's bit in `DPORT_PERIP_CLK_EN_REG`, with its base.
pub(crate) const CLOCKS: [(u32, u32); 5] = [
    (9, rmt::BASE),
    (10, pcnt::BASE),
    (11, ledc::BASE),
    (17, motor::BASES[0]),
    (20, motor::BASES[1]),
];

/// The bit of the part at `base`.
pub(crate) fn clock(base: u32) -> Option<u32> {
    let found = CLOCKS.iter().find(|clock| clock.1 == base);
    found.map(|clock| clock.0)
}

/// The set bits of `signals`.
fn each(mut signals: u128) -> impl Iterator<Item = u8> {
    std::iter::from_fn(move || {
        (signals != 0).then(|| {
            let signal = signals.trailing_zeros() as u8;
            signals &= signals - 1;
            signal
        })
    })
}

#[derive(Clone, Debug)]
pub(crate) struct Outputs {
    pub(crate) ledc: Ledc,
    pub(crate) motor: Motor,
    rmt: Rmt,
    pcnt: Pcnt,
    /// The signals that reach a pad something watches, and those that reach only other pads.
    watched: u128,
    unwatched: u128,
    /// The next tick at which an interrupt line or a watched signal may move.
    pub(crate) next: Tick,
    /// Whether the LED PWM's interrupt line is high.
    ledc_line: bool,
}

impl Outputs {
    pub(crate) fn new(clocks: Clocks) -> Outputs {
        Outputs {
            ledc: Ledc::new(clocks),
            motor: Motor::new(),
            rmt: Rmt::new(clocks),
            pcnt: Pcnt::new(clocks.apb),
            watched: 0,
            unwatched: 0,
            next: NEVER,
            ledc_line: false,
        }
    }

    fn settle(&mut self, now: Tick) {
        self.ledc.settle(now);
        self.motor.settle(now);
        self.rmt.settle(now);
        self.pcnt.settle(now);
    }

    /// Follows a change of the clocks.
    pub(crate) fn reclock(&mut self, now: Tick, clocks: Clocks) -> Result<(), Refused> {
        self.ledc.reclock(now, clocks);
        self.rmt.settle(now);
        self.pcnt.settle(now);
        self.pcnt.reclock(clocks.apb)?;
        self.rmt.reclock(now, clocks)
    }

    /// The levels of the interrupt lines: the LED PWM's, the RMT's and the pulse counter's.
    pub(crate) fn lines(&self) -> [bool; 3] {
        [self.ledc_line, self.rmt.interrupt(), self.pcnt.interrupt()]
    }

    /// The peripheral inputs that something follows, one bit for each signal.
    pub(crate) fn inputs(&self) -> u128 {
        u128::from(self.rmt.listening()) << RMT_INPUT | self.pcnt.listening()
    }

    /// Takes the levels of [`Outputs::inputs`] at `now`.
    pub(crate) fn hear(&mut self, pins: &Pins, now: Tick) {
        let signals = self.inputs();
        if signals == 0 {
            return;
        }
        let high = each(signals).filter(|&signal| pins.input_signal(signal));
        let levels = high.fold(0u128, |levels, signal| levels | 1 << signal);
        let receivers = signals >> RMT_INPUT & 0xff;
        for channel in each(receivers) {
            let level = levels >> (RMT_INPUT + channel) & 1 != 0;
            self.rmt.note(usize::from(channel), now, level);
        }
        self.pcnt.note(now, signals, levels);
        let next = self.rmt.next().into_iter().chain(self.pcnt.next()).min();
        self.next = self.next.min(next.unwrap_or(NEVER));
    }

    /// Puts the level each of `signals` has at `now` on its pads, once settled there.
    fn show(&self, pins: &mut Pins, signals: u128, now: Tick) {
        for signal in each(signals) {
            let level = if LEDC >> signal & 1 != 0 {
                self.ledc.level(usize::from(signal - LEDC_SIGNAL), now)
            } else if RMT >> signal & 1 != 0 {
                self.rmt.level(usize::from(signal - RMT_SIGNAL))
            } else {
                let unit = usize::from(signal >= MOTOR_SIGNALS[1]);
                (self.motor).level(unit, usize::from(signal - MOTOR_SIGNALS[unit]))
            };
            pins.set_signal(signal, level);
        }
    }

    /// Brings every signal to `now`, before a pad may be given to another.
    pub(crate) fn show_all(&mut self, pins: &mut Pins, now: Tick) {
        self.settle(now);
        self.show(pins, ALL, now);
    }

    /// Brings the pads nothing watches to `now`, before a sketch reads them.
    pub(crate) fn catch_up(&mut self, pins: &mut Pins, now: Tick) {
        if self.unwatched != 0 {
            self.settle(now);
            self.show(pins, self.unwatched, now);
        }
    }

    /// Brings the peripherals and the watched pads to `now`, and looks for the next step.
    pub(crate) fn follow(&mut self, pins: &mut Pins, now: Tick) {
        self.settle(now);
        self.show(pins, self.watched, now);
        self.ledc_line = self.ledc.interrupt(now);
        let channels = (self.watched & LEDC) >> LEDC_SIGNAL;
        let ledc = self.ledc.next(now, channels as u32);
        let motor = (self.watched & MOTOR != 0).then(|| self.motor.next());
        self.next = ledc
            .into_iter()
            .chain(motor.flatten())
            .chain(self.rmt.next())
            .chain(self.pcnt.next())
            .min()
            .unwrap_or(NEVER);
    }

    /// Looks again at which signals reach a pad of `seen`, which something watches.
    pub(crate) fn watch(&mut self, pins: &mut Pins, seen: u64, now: Tick) {
        (self.watched, self.unwatched) = (0, 0);
        for signal in each(ALL) {
            let pads = pins.route(signal);
            self.watched |= u128::from(pads & seen != 0) << signal;
            self.unwatched |= u128::from(pads != 0 && pads & seen == 0) << signal;
        }
        self.follow(pins, now);
    }

    /// The next tick at which a pad of `nets` may change.
    pub(crate) fn next_change(&self, pins: &Pins, nets: u64) -> Tick {
        if each(self.watched).any(|signal| pins.route(signal) & nets != 0) {
            self.next
        } else {
            NEVER
        }
    }

    /// The register at `offset` of the part at `base`.
    pub(crate) fn read(
        &mut self,
        now: Tick,
        base: u32,
        offset: u32,
    ) -> Option<Result<u32, Refused>> {
        match motor::BASES.iter().position(|&at| at == base) {
            Some(unit) => self.motor.read(unit, now, offset).map(Ok),
            None if base == rmt::BASE => self.rmt.read(offset),
            None if base == pcnt::BASE => self.pcnt.read(offset).map(Ok),
            None => {
                self.ledc.settle(now);
                self.ledc.read(now, offset).map(Ok)
            }
        }
    }

    /// A store at `offset` of the part at `base`, with `pll` when the CPU runs from the PLL.
    pub(crate) fn write(
        &mut self,
        now: Tick,
        base: u32,
        offset: u32,
        value: u32,
        pll: bool,
        pins: &Pins,
    ) -> Option<Result<(), Refused>> {
        match motor::BASES.iter().position(|&at| at == base) {
            Some(unit) => self.motor.write(unit, now, offset, value, pll),
            None if base == rmt::BASE => {
                let input = |channel| pins.input_signal(RMT_INPUT + channel);
                self.rmt.write(now, offset, value, input)
            }
            None if base == pcnt::BASE => {
                let level = |signal| pins.input_signal(signal);
                self.pcnt.write(offset, value, level)
            }
            None => self.ledc.write(now, offset, value),
        }
    }

    /// Resets the part at `base`.
    pub(crate) fn reset(&mut self, base: u32, clocks: Clocks) {
        match motor::BASES.iter().position(|&at| at == base) {
            Some(unit) => self.motor.reset(unit),
            None if base == rmt::BASE => self.rmt = Rmt::new(clocks),
            None if base == pcnt::BASE => self.pcnt = Pcnt::new(clocks.apb),
            None => self.ledc = Ledc::new(clocks),
        }
    }

    /// Drops what the part at `base` still does as its clock turns off, once nothing in it counts,
    /// sends or receives for a sketch.
    pub(crate) fn rest(&mut self, base: u32) {
        if base == rmt::BASE {
            self.rmt.rest();
        }
    }

    /// Whether a timer of the part at `base` counts, or a channel sends or receives.
    pub(crate) fn counts(&self, base: u32) -> bool {
        match motor::BASES.iter().position(|&at| at == base) {
            Some(unit) => self.motor.counts(unit),
            None if base == rmt::BASE => self.rmt.busy(),
            None if base == pcnt::BASE => self.pcnt.counts(),
            None => self.ledc.counts(),
        }
    }
}
