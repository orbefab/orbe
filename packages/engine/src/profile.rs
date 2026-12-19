//! Where a run's wall time goes, for `orbe-run run --profile`.
//!
//! The engine reads no clock of its own, so a run stays the same on every host. A caller that
//! wants the split hands it a clock with [`start`], runs on the same thread, and reads the split
//! with [`finish`]. Each part of a run adds the time it spent less the time of any part that ran
//! inside it, so the parts never count one nanosecond twice. Nothing here reaches a result, so a
//! profiled run writes the same folder as any other. Without a clock every timed part is one
//! read of a thread-local cell.

use std::cell::{Cell, RefCell};

use serde::Serialize;

/// What a stretch of a run was doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    /// Newton's solves, the stamping of each system included: a step's tries, a restart's
    /// solves, and the rows a step or a rating probes.
    Solve,
    /// An active chip's core, run to its next stop.
    Chip,
    /// A device on a pin or a bus, run to its next stop.
    Device,
    /// The network a chip's radio joins, run to its next stop.
    Network,
    /// The ratings' checks of each landing.
    Ratings,
}

/// The wall time of a run, split by what it was doing, in nanoseconds, with how many times each
/// part ran. `other_ns` is the time no part claimed, such as planning steps, writing rows, a
/// restart's rating sample and the ratings' checks at the run's end.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Profile {
    pub total_ns: u64,
    pub solve_ns: u64,
    pub chip_ns: u64,
    pub device_ns: u64,
    pub network_ns: u64,
    pub ratings_ns: u64,
    pub other_ns: u64,
    pub solves: u64,
    pub chip_runs: u64,
    pub device_runs: u64,
    pub network_runs: u64,
    pub ratings_checks: u64,
}

#[derive(Default)]
struct Open {
    profile: Profile,
    started: u64,
    /// Each part running now, outermost first: what it is, when it began, and the time parts
    /// inside it took.
    stack: Vec<(Part, u64, u64)>,
}

thread_local! {
    static CLOCK: Cell<Option<fn() -> u64>> = const { Cell::new(None) };
    static OPEN: RefCell<Open> = RefCell::new(Open::default());
}

/// Starts profiling this thread with `clock`, which counts nanoseconds from any fixed point.
pub fn start(clock: fn() -> u64) {
    CLOCK.set(Some(clock));
    OPEN.with_borrow_mut(|open| {
        *open = Open {
            started: clock(),
            ..Open::default()
        };
    });
}

/// Stops profiling this thread and returns the split since [`start`], or `None` when it was not
/// started.
pub fn finish() -> Option<Profile> {
    let clock = CLOCK.take()?;
    let end = clock();
    OPEN.with_borrow_mut(|open| {
        let mut profile = std::mem::take(&mut open.profile);
        profile.total_ns = end.saturating_sub(open.started);
        let claimed = profile.solve_ns
            + profile.chip_ns
            + profile.device_ns
            + profile.network_ns
            + profile.ratings_ns;
        profile.other_ns = profile.total_ns.saturating_sub(claimed);
        Some(profile)
    })
}

/// Runs `f` as `part`, and adds its time less that of the parts inside it, when this thread
/// has a clock.
#[inline]
pub(crate) fn timed<T>(part: Part, f: impl FnOnce() -> T) -> T {
    let Some(clock) = CLOCK.get() else {
        return f();
    };
    OPEN.with_borrow_mut(|open| open.stack.push((part, clock(), 0)));
    let value = f();
    let end = clock();
    OPEN.with_borrow_mut(|open| {
        let (part, began, inside) = open.stack.pop().expect("a timed part is open");
        let spent = end.saturating_sub(began);
        if let Some(outer) = open.stack.last_mut() {
            outer.2 += spent;
        }
        let own = spent.saturating_sub(inside);
        let p = &mut open.profile;
        let (ns, count) = match part {
            Part::Solve => (&mut p.solve_ns, &mut p.solves),
            Part::Chip => (&mut p.chip_ns, &mut p.chip_runs),
            Part::Device => (&mut p.device_ns, &mut p.device_runs),
            Part::Network => (&mut p.network_ns, &mut p.network_runs),
            Part::Ratings => (&mut p.ratings_ns, &mut p.ratings_checks),
        };
        *ns += own;
        *count += 1;
    });
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        static NOW: Cell<u64> = const { Cell::new(0) };
    }

    fn tick() -> u64 {
        NOW.get()
    }

    fn wait(ns: u64) {
        NOW.set(NOW.get() + ns);
    }

    #[test]
    fn a_part_inside_another_is_counted_once() {
        start(tick);
        wait(5);
        timed(Part::Solve, || {
            wait(10);
            timed(Part::Chip, || wait(7));
            wait(3);
        });
        timed(Part::Ratings, || wait(2));
        wait(1);
        let profile = finish().unwrap();
        assert_eq!(profile.total_ns, 28);
        assert_eq!(profile.solve_ns, 13);
        assert_eq!(profile.chip_ns, 7);
        assert_eq!(profile.ratings_ns, 2);
        assert_eq!(profile.other_ns, 6);
        assert_eq!(
            (profile.solves, profile.chip_runs, profile.ratings_checks),
            (1, 1, 1)
        );
        assert_eq!(finish(), None);
    }

    #[test]
    fn without_a_clock_nothing_is_kept() {
        assert_eq!(timed(Part::Chip, || 4), 4);
        assert_eq!(finish(), None);
    }
}
