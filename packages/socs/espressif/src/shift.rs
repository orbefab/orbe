//! The clocks of one SPI transfer on its pads, which the SPI controllers of the ESP32 and the
//! ESP32-S3 make alike: when SCK and MOSI move, and when MISO is read.
//!
//! SCK rises after the part of a clock `SPI_CLKCNT_L` counts and falls after the one
//! `SPI_CLKCNT_H` does. MOSI moves as each clock starts. With `SPI_CK_OUT_EDGE` clear a clock is
//! low and then high, which with a low idle level is mode 0 and with a high one mode 3. With the
//! bit set a clock is high and then low, which gives modes 1 and 2.

use crate::s3::Tick;

/// Clocks of a transfer, from one to before another.
pub(crate) type Clocks = std::ops::Range<u64>;

/// The parts of a clock and how many of them it is high for, by an `SPI_CLOCK` register's
/// `SPI_CLKCNT_N`, `SPI_CLKCNT_H` and `SPI_CLKCNT_L`. No part is high where the clock has no edge.
pub(crate) fn clock_parts(register: u32) -> (u64, u64) {
    let field = |shift: u32| u64::from(register >> shift & 0x3f) + 1;
    let parts = field(12);
    (parts, (parts + field(6) - field(0)) % parts)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shift {
    /// When CS goes active, when the first clock starts and when the transfer is done.
    pub(crate) begin: Tick,
    pub(crate) first: Tick,
    pub(crate) end: Tick,
    /// The ticks of a clock, and of the part of it before its middle edge.
    pub(crate) period: u64,
    pub(crate) part: u64,
    /// The level of SCK in the first part of a clock, and between transfers.
    pub(crate) starts: bool,
    pub(crate) idle: bool,
    pub(crate) clocks: u64,
    /// The clocks it reads a bit in.
    pub(crate) reads: Clocks,
    /// Whether the first bit it reads is a byte's low one.
    pub(crate) lsb_first: bool,
    /// How long before the end of a clock its bit is read on the pad.
    pub(crate) early: u64,
    /// The bits read so far, eight to a byte.
    pub(crate) got: Vec<u8>,
    pub(crate) bits: u64,
}

impl Shift {
    pub(crate) fn clock(&self, n: u64) -> Tick {
        Tick(self.first.0 + n * self.period)
    }

    /// The clock under way at `now`, and whether it is past its middle edge.
    fn under_way(&self, now: Tick) -> Option<(u64, bool)> {
        let since = now.0.checked_sub(self.first.0)?;
        let n = since / self.period;
        (n < self.clocks).then_some((n, since % self.period >= self.part))
    }

    /// The first change of a line after `now`.
    pub(crate) fn edge(&self, now: Tick) -> Tick {
        if now < self.begin {
            self.begin
        } else if now < self.first {
            self.first
        } else {
            match self.under_way(now) {
                Some((n, false)) => Tick(self.clock(n).0 + self.part),
                Some((n, true)) => self.clock(n + 1),
                None => self.end,
            }
        }
    }

    /// The levels of SCK and MOSI at `now`, where MOSI is at `mosi` in each clock and at `rests`
    /// before the first. It keeps its last level to the end.
    pub(crate) fn lines(&self, now: Tick, rests: bool, mosi: impl Fn(u64) -> bool) -> [bool; 2] {
        match self.under_way(now) {
            Some((n, late)) => [self.starts ^ late, mosi(n)],
            None if now < self.first || self.clocks == 0 => [self.idle, rests],
            None => [self.idle, mosi(self.clocks - 1)],
        }
    }

    /// Reads each bit due by `now` from a line that was at `miso` since the last.
    pub(crate) fn sample(&mut self, now: Tick, miso: bool) {
        let count = self.reads.end - self.reads.start;
        // The clocks whose reading on the pad is due by now.
        let ended = (now.0 + self.early).saturating_sub(self.first.0) / self.period;
        let due = ended.saturating_sub(self.reads.start).min(count);
        for bit in self.bits..due {
            if bit % 8 == 0 {
                self.got.push(0);
            }
            let shift = if self.lsb_first { bit % 8 } else { 7 - bit % 8 };
            *self.got.last_mut().expect("a byte begun") |= u8::from(miso) << shift;
        }
        self.bits = self.bits.max(due);
    }
}
