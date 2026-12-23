//! How many of a chip's two cores it draws its supply current for, the same on both chips.
//!
//! The datasheets' current tables give steady states, so a new count counts only once it has held
//! for [`SETTLE`]. A core's few microseconds in an interrupt between waits is left out of the
//! draw, and the run does not stop for it.

use crate::s3::{TICK_HZ, Tick};

/// How long a new count of running cores holds before the chip draws by it, 100 us in ticks.
pub(crate) const SETTLE: u64 = TICK_HZ / 10_000;

/// The count the chip draws for, and the one that may take its place.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Running {
    counted: u8,
    /// A new count and the tick it started at, until it has held for [`SETTLE`] or the count goes
    /// back.
    pending: Option<(u8, Tick)>,
}

impl Running {
    /// Draws for `count` cores, with nothing pending.
    pub(crate) fn new(count: u8) -> Running {
        Running {
            counted: count,
            pending: None,
        }
    }

    /// How many cores the chip draws for.
    pub(crate) fn counted(&self) -> u8 {
        self.counted
    }

    /// The tick a pending count has held for [`SETTLE`] by.
    pub(crate) fn settles(&self) -> Option<Tick> {
        self.pending.map(|(_, since)| Tick(since.0 + SETTLE))
    }

    /// Draws for a pending count that has held for [`SETTLE`] by `now`. Returns the tick it did.
    pub(crate) fn settle(&mut self, now: Tick) -> Option<Tick> {
        let at = self.settles().filter(|&at| at <= now)?;
        self.counted = self.pending.take().expect("a pending count").0;
        Some(at)
    }

    /// `count` cores run from `now` on. A new count is pending from there, and a count back at the
    /// one the chip draws for is no longer. Call [`Running::settle`] first.
    pub(crate) fn recount(&mut self, count: u8, now: Tick) {
        self.pending = match self.pending {
            _ if count == self.counted => None,
            Some((pending, since)) if pending == count => Some((pending, since)),
            _ => Some((count, now)),
        };
    }
}
