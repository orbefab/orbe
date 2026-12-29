//! Looks at where a chip's CPUs stand, for a caller that shows where its time goes.
//!
//! A chip's run is the same however it is split, so a look is a run split at the look's time and
//! read there. Only the copy that runs ahead is looked at.

use std::collections::BTreeMap;

use orbe_mcu::Place;
use orbe_model::{Stop, Time};

use super::{Core, Env};

/// Ps. One look falls in each stretch of this length. A second is 100,000 looks, so a share is
/// within 0.3 of a percent.
const EVERY: u64 = 10_000_000;

/// The most calls a look keeps, so a deep recursion takes little memory. The outer ones name the
/// function of the sketch that nests so deep, and the inner ones what it called last.
const OUTER: usize = 24;
const INNER: usize = 8;

/// How often each CPU stood at each place.
pub type Places = BTreeMap<Place, u64>;

/// The looks at one chip.
#[derive(Debug)]
pub(super) struct Looks {
    /// The first look comes after this.
    from: Time,
    /// The looks past the last commit, which a rewind may take back.
    ahead: Vec<(Time, Place)>,
    kept: Places,
}

impl Looks {
    pub(super) fn new(from: Time) -> Looks {
        Looks {
            from,
            ahead: Vec::new(),
            kept: Places::new(),
        }
    }

    /// The first look after `at`. Each falls somewhere in its stretch, by a fixed shuffle of the
    /// stretch's number, so no loop of a sketch keeps step with the looks.
    fn after(&self, at: Time) -> Time {
        let look = |k: u64| {
            let mut z = k.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            z = (z ^ z >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z ^= z >> 27;
            Time::from_ps(k * EVERY + z % EVERY)
        };
        let at = at.max(self.from);
        let k = at.as_ps() / EVERY;
        Some(look(k)).filter(|&t| t > at).unwrap_or(look(k + 1))
    }

    /// Nothing up to `at` is ever run again.
    pub(super) fn keep(&mut self, at: Time) {
        let ended = self.ahead.partition_point(|&(seen, _)| seen <= at);
        for (_, place) in self.ahead.drain(..ended) {
            *self.kept.entry(place).or_default() += 1;
        }
    }

    /// The copy runs again from `at`.
    pub(super) fn again_from(&mut self, at: Time) {
        self.ahead.retain(|&(seen, _)| seen <= at);
    }

    /// The looks up to `at`.
    pub(super) fn end(mut self, at: Time) -> Places {
        self.keep(at);
        self.kept
    }

    /// Runs `core` from `reached` to `limit` as [`Core::run_until`] does, looking on the way.
    pub(super) fn run_until(
        &mut self,
        core: &mut Core,
        env: Env<'_>,
        reached: Time,
        limit: Time,
    ) -> Option<Stop> {
        let mut at = self.after(reached);
        while at <= limit {
            let stop = core.run_until(env, at);
            if stop.is_none_or(|stop| stop.at == at)
                && let Core::Mcu(mcu) = &*core
            {
                mcu.places(|mut place| {
                    if let Some(over) = place.callers.len().checked_sub(INNER + OUTER) {
                        place.callers.drain(INNER..INNER + over);
                    }
                    self.ahead.push((at, place));
                });
            }
            if stop.is_some() {
                return stop;
            }
            at = self.after(at);
        }
        core.run_until(env, limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_look_falls_in_each_stretch() {
        let looks = Looks::new(Time::ZERO);
        let mut at = looks.after(Time::ZERO);
        for k in at.as_ps() / EVERY..1000 {
            assert_eq!(at.as_ps() / EVERY, k);
            at = looks.after(at);
        }
    }
}
