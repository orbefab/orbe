//! Looks at where a chip's CPUs stand at set times, for a caller that shows where its time goes.
//!
//! A chip's run is the same however it is split, so a look is a run split at its time and read.
//! Every chip is looked at the same way, and one nobody asked about pays one test per run. Only
//! the copy that runs ahead is looked at, and a run it does again takes its looks again.

use orbe_mcu::{Mcu, Place};
use orbe_model::{Stop, Time};

/// The looks of a chip's copy that runs ahead.
#[derive(Debug)]
pub(crate) struct Looks {
    /// Ps. One look falls in each stretch of this length.
    every: u64,
    /// The stretch of the next look.
    next: u64,
    /// The looks up to here were handed over.
    taken: Time,
    seen: Vec<(Time, Place)>,
}

impl Looks {
    pub(crate) fn from(at: Time, every: u64) -> Looks {
        let mut looks = Looks {
            every,
            next: 0,
            taken: at,
            seen: Vec::new(),
        };
        looks.again_from(at);
        looks
    }

    /// The time of look `k`: somewhere in its stretch, by a fixed shuffle of `k`, so no loop of
    /// the sketch keeps step with the looks.
    fn at(&self, k: u64) -> Time {
        let mut z = k.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        z = (z ^ z >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z ^= z >> 27;
        Time::from_ps(k * self.every + z % self.every)
    }

    /// The copy runs again from `at`.
    pub(crate) fn again_from(&mut self, at: Time) {
        let at = at.max(self.taken);
        self.seen.retain(|&(seen, _)| seen <= at);
        self.next = at.as_ps() / self.every;
        while self.at(self.next) <= at {
            self.next += 1;
        }
    }

    /// Hands over the looks up to `through`, which nothing runs again.
    pub(crate) fn take(&mut self, through: Time) -> Vec<Place> {
        self.taken = through;
        let ended = self.seen.partition_point(|&(at, _)| at <= through);
        self.seen.drain(..ended).map(|(_, place)| place).collect()
    }

    /// Runs `mcu` to `limit` as [`Mcu::run_until`] does, with a look at each time on the way.
    pub(crate) fn run_until<M: Mcu>(&mut self, mcu: &mut M, limit: Time) -> Option<Stop> {
        loop {
            let at = self.at(self.next);
            if at > limit {
                return mcu.run_until(limit);
            }
            let stop = mcu.run_until(at);
            if stop.is_none_or(|stop| stop.at == at) {
                mcu.places(|place| self.seen.push((at, place)));
                self.next += 1;
            }
            if stop.is_some() || at == limit {
                return stop;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_look_falls_in_each_stretch_and_none_is_taken_twice() {
        let every = 10_000_000;
        let mut looks = Looks::from(Time::ZERO, every);
        for k in 0..1000 {
            assert_eq!(looks.at(k).as_ps() / every, k);
        }
        let at = Time::from_ps(5 * every);
        looks.take(at);
        looks.again_from(Time::ZERO);
        assert!(looks.at(looks.next) > at);
        assert!(looks.next <= 6);
    }
}
