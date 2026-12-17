//! A watch on the thread that runs the engine, for a step that stops finishing its slices.
//!
//! A `step` checks its wall-time limit, a `close` and a hang-up between its 1 ms slices, and a
//! session answers `pause` and every other command between steps and `play`'s ticks. A slice
//! the engine never finishes holds all of them off, and the process spins with no answer. The
//! watch runs on a thread of its own, so it still reads the clock then. Each look it asks
//! `judge` what the run is, says once when the run is slow, and calls `then` once when the run
//! must end.
//!
//! A run is stuck when the engine works for the limit's length of processor time and finishes
//! no slice. A run that finishes no slice for that long on the wall clock, while the machine gave
//! it less processor time, is slow: other work holds the machine, and its slice still ends.

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use orbe_session::Duration as Simulated;

/// How often the watch looks.
const LOOK: Duration = Duration::from_millis(100);

/// How far past [`LOOK`] the watch's own sleep may run before the watch takes it for a time the
/// whole process stood still, as under `SIGSTOP`, a debugger or a suspended machine. That time
/// is no run's: the engine could not finish a slice in it either.
const AWAY: Duration = Duration::from_secs(1);

/// A run the watch looked at: what it was, the simulated time of its last finished slice, how
/// long it has run, how long since that slice finished, both less any time the process stood
/// still, and the processor time the process used since that slice finished.
pub(crate) struct Stalled {
    pub what: String,
    pub t_ps: u64,
    pub running: Duration,
    pub quiet: Duration,
    pub busy: Duration,
}

impl Stalled {
    /// The simulated time of its last finished slice, as a reply writes it.
    pub(crate) fn at(&self) -> Simulated {
        Simulated::from_ps(self.t_ps)
    }

    /// The engine worked `limit` of processor time since its last finished slice.
    pub(crate) fn stuck(&self, limit: Duration) -> bool {
        self.busy >= limit
    }

    /// No slice finished in `limit` of wall time, and the engine was not stuck in it.
    pub(crate) fn slow(&self, limit: Duration) -> bool {
        self.quiet >= limit && !self.stuck(limit)
    }

    /// Why the run is stuck, after the session's name or the test line.
    pub(crate) fn stuck_text(&self) -> String {
        format!(
            "{} at t={} worked {} s of processor time and finished no 1 ms slice",
            self.what,
            self.at(),
            self.busy.as_secs(),
        )
    }

    /// Why the run is slow, after the session's name or the test line.
    pub(crate) fn slow_text(&self) -> String {
        format!(
            "{} at t={} finished no 1 ms slice in {} s, while the machine gave it {} s of processor time",
            self.what,
            self.at(),
            self.quiet.as_secs(),
            self.busy.as_secs(),
        )
    }
}

/// What a look found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Look {
    /// The run goes on.
    Going,
    /// The run is slow. The watch says so once, and the run goes on.
    Slow,
    /// The run ends.
    End,
}

struct Running {
    what: String,
    t_ps: u64,
    started: Instant,
    beat: Instant,
    /// The process's processor time at the last beat, where the platform reads it.
    cpu_at_beat: Option<Duration>,
    said_slow: bool,
}

impl Running {
    /// The run as the watch sees it at `now`, `away` after its last look plus [`LOOK`], with the
    /// process's processor time `cpu` then.
    fn look(&mut self, now: Instant, away: Duration, cpu: Option<Duration>) -> Stalled {
        if away > AWAY {
            self.started += away;
            self.beat = (self.beat + away).min(now);
        }
        let quiet = now.saturating_duration_since(self.beat);
        Stalled {
            what: self.what.clone(),
            t_ps: self.t_ps,
            running: now.saturating_duration_since(self.started),
            quiet,
            // Where the platform gives no processor time, a quiet run counts as working.
            busy: match (cpu, self.cpu_at_beat) {
                (Some(now), Some(then)) => now.saturating_sub(then),
                _ => quiet,
            },
        }
    }
}

/// A handle on the watch. Clones share it.
#[derive(Clone)]
pub(crate) struct Watch {
    running: Arc<Mutex<Option<Running>>>,
}

impl Watch {
    /// Starts the watch's thread. While a run is armed, the thread asks `judge` every
    /// [`LOOK`]. It calls `slow` the first time `judge` answers [`Look::Slow`] for that run, and
    /// `then` once when it answers [`Look::End`]. `then` should end the process, since the run
    /// never gives its thread back. Where no thread can start, nothing watches, and the run goes
    /// on as before.
    pub(crate) fn start(
        judge: impl Fn(&Stalled) -> Look + Send + 'static,
        mut slow: impl FnMut(&Stalled) + Send + 'static,
        then: impl FnOnce(Stalled) + Send + 'static,
    ) -> Watch {
        let running: Arc<Mutex<Option<Running>>> = Arc::new(Mutex::new(None));
        let seen = Arc::clone(&running);
        let _ = thread::Builder::new().spawn(move || {
            let mut looked = now();
            loop {
                thread::sleep(LOOK);
                let now = now();
                let away = now.saturating_duration_since(looked).saturating_sub(LOOK);
                looked = now;
                let cpu = cpu();
                let found = match seen.lock() {
                    Ok(mut slot) => slot.as_mut().map(|run| {
                        let stalled = run.look(now, away, cpu);
                        let look = judge(&stalled);
                        let first_slow = look == Look::Slow && !run.said_slow;
                        run.said_slow |= first_slow;
                        (stalled, look, first_slow)
                    }),
                    Err(_) => return,
                };
                match found {
                    Some((stalled, Look::End, _)) => {
                        then(stalled);
                        return;
                    }
                    Some((stalled, Look::Slow, true)) => slow(&stalled),
                    _ => {}
                }
            }
        });
        Watch { running }
    }

    /// A run of `what` starts at simulated time `t_ps`.
    pub(crate) fn arm(&self, what: impl Into<String>, t_ps: u64) {
        let now = now();
        let cpu = cpu();
        if let Ok(mut slot) = self.running.lock() {
            *slot = Some(Running {
                what: what.into(),
                t_ps,
                started: now,
                beat: now,
                cpu_at_beat: cpu,
                said_slow: false,
            });
        }
    }

    /// The armed run finished a slice at simulated time `t_ps`.
    pub(crate) fn beat(&self, t_ps: u64) {
        let now = now();
        let cpu = cpu();
        if let Ok(mut slot) = self.running.lock()
            && let Some(run) = slot.as_mut()
        {
            run.t_ps = t_ps;
            run.beat = now;
            run.cpu_at_beat = cpu;
        }
    }

    /// The armed run ended.
    pub(crate) fn disarm(&self) {
        if let Ok(mut slot) = self.running.lock() {
            *slot = None;
        }
    }
}

/// The watch measures wall time, never what a run does at a given simulated time.
#[expect(clippy::disallowed_methods, reason = "the watch reads the wall clock")]
fn now() -> Instant {
    Instant::now()
}

/// The processor time every thread of the process has used. Only the engine's thread works
/// while a run is armed, so this is the engine's time.
#[cfg(unix)]
fn cpu() -> Option<Duration> {
    let time = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
    Some(Duration::new(
        u64::try_from(time.tv_sec).ok()?,
        u32::try_from(time.tv_nsec).ok()?,
    ))
}

#[cfg(not(unix))]
fn cpu() -> Option<Duration> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(at: Instant) -> Running {
        Running {
            what: "a step".into(),
            t_ps: 0,
            started: at,
            beat: at,
            cpu_at_beat: Some(Duration::ZERO),
            said_slow: false,
        }
    }

    #[test]
    fn a_run_that_finishes_no_slice_grows_quiet() {
        let start = now();
        let stalled = run(start).look(
            start + Duration::from_secs(30),
            Duration::ZERO,
            Some(Duration::from_secs(30)),
        );
        assert_eq!(stalled.quiet, Duration::from_secs(30));
        assert_eq!(stalled.running, Duration::from_secs(30));
        assert_eq!(stalled.busy, Duration::from_secs(30));
    }

    /// A look 30 s late is a process that stood still for 30 s, as under `SIGSTOP`, so a run is
    /// no quieter for it.
    #[test]
    fn time_the_process_stood_still_counts_for_no_run() {
        let start = now();
        let mut running = run(start);
        let stalled = running.look(
            start + Duration::from_secs(31),
            Duration::from_secs(30),
            Some(Duration::from_secs(1)),
        );
        assert_eq!(stalled.quiet, Duration::from_secs(1));
        assert_eq!(stalled.running, Duration::from_secs(1));
        let stalled = running.look(
            start + Duration::from_secs(32),
            Duration::ZERO,
            Some(Duration::from_secs(2)),
        );
        assert_eq!(stalled.quiet, Duration::from_secs(2));
    }

    /// The engine beat after the pause and before the look: the run is not quiet at all.
    #[test]
    fn a_beat_after_a_pause_stays_the_last_beat() {
        let start = now();
        let mut running = run(start);
        running.beat = start + Duration::from_secs(30);
        let stalled = running.look(
            start + Duration::from_secs(30),
            Duration::from_secs(30),
            Some(Duration::ZERO),
        );
        assert_eq!(stalled.quiet, Duration::ZERO);
    }

    /// 30 s with no slice while the machine gave the process 3 s is slow, not stuck. 20 s of
    /// processor time on one slice is stuck however long it took on the wall clock.
    #[test]
    fn a_starved_run_is_slow_and_a_working_one_is_stuck() {
        let limit = Duration::from_secs(20);
        let start = now();
        let starved = run(start).look(
            start + Duration::from_secs(30),
            Duration::ZERO,
            Some(Duration::from_secs(3)),
        );
        assert!(starved.slow(limit) && !starved.stuck(limit));
        assert_eq!(
            starved.slow_text(),
            "a step at t=0s finished no 1 ms slice in 30 s, while the machine gave it 3 s of processor time"
        );
        let working = run(start).look(
            start + Duration::from_secs(80),
            Duration::ZERO,
            Some(Duration::from_secs(20)),
        );
        assert!(working.stuck(limit) && !working.slow(limit));
        assert_eq!(
            working.stuck_text(),
            "a step at t=0s worked 20 s of processor time and finished no 1 ms slice"
        );
    }

    /// Where the platform reads no processor time, the wall clock judges, as before.
    #[test]
    fn with_no_processor_time_a_quiet_run_counts_as_working() {
        let start = now();
        let mut running = run(start);
        running.cpu_at_beat = None;
        let stalled = running.look(start + Duration::from_secs(20), Duration::ZERO, None);
        assert!(stalled.stuck(Duration::from_secs(20)));
    }
}
