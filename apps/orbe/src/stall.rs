//! A watch on the thread that runs the engine, for a step that stops finishing its slices.
//!
//! A `step` checks its wall-time limit, a `close` and a hang-up between its 1 ms slices, and a
//! session answers `pause` and every other command between steps and `play`'s ticks. A slice
//! the engine never finishes holds all of them off, and the process spins with no answer. The
//! watch runs on a thread of its own, so it still reads the clock then, and once `stuck` says
//! the run is stuck it calls `then` with what it knows, once.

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

/// A run the watch found stuck: what it was, the simulated time of its last finished slice,
/// how long it has run, and how long since that slice finished, both less any time the process
/// stood still.
pub(crate) struct Stalled {
    pub what: String,
    pub t_ps: u64,
    pub running: Duration,
    pub quiet: Duration,
}

impl Stalled {
    /// The simulated time of its last finished slice, as a reply writes it.
    pub(crate) fn at(&self) -> Simulated {
        Simulated::from_ps(self.t_ps)
    }
}

struct Running {
    what: String,
    t_ps: u64,
    started: Instant,
    beat: Instant,
}

impl Running {
    /// The run as the watch sees it at `now`, `away` after its last look plus [`LOOK`].
    fn look(&mut self, now: Instant, away: Duration) -> Stalled {
        if away > AWAY {
            self.started += away;
            self.beat = (self.beat + away).min(now);
        }
        Stalled {
            what: self.what.clone(),
            t_ps: self.t_ps,
            running: now.saturating_duration_since(self.started),
            quiet: now.saturating_duration_since(self.beat),
        }
    }
}

/// A handle on the watch. Clones share it.
#[derive(Clone)]
pub(crate) struct Watch {
    running: Arc<Mutex<Option<Running>>>,
}

impl Watch {
    /// Starts the watch's thread. While a run is armed, the thread asks `stuck` every
    /// [`LOOK`], and calls `then` once when it answers yes. `then` should end the process,
    /// since the stuck run never gives its thread back. Where no thread can start, nothing
    /// watches, and the run goes on as before.
    pub(crate) fn start(
        stuck: impl Fn(&Stalled) -> bool + Send + 'static,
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
                let found = match seen.lock() {
                    Ok(mut slot) => slot.as_mut().map(|run| run.look(now, away)),
                    Err(_) => return,
                };
                if let Some(stalled) = found
                    && stuck(&stalled)
                {
                    then(stalled);
                    return;
                }
            }
        });
        Watch { running }
    }

    /// A run of `what` starts at simulated time `t_ps`.
    pub(crate) fn arm(&self, what: impl Into<String>, t_ps: u64) {
        let now = now();
        if let Ok(mut slot) = self.running.lock() {
            *slot = Some(Running {
                what: what.into(),
                t_ps,
                started: now,
                beat: now,
            });
        }
    }

    /// The armed run finished a slice at simulated time `t_ps`.
    pub(crate) fn beat(&self, t_ps: u64) {
        let now = now();
        if let Ok(mut slot) = self.running.lock()
            && let Some(run) = slot.as_mut()
        {
            run.t_ps = t_ps;
            run.beat = now;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn run(at: Instant) -> Running {
        Running {
            what: "a step".into(),
            t_ps: 0,
            started: at,
            beat: at,
        }
    }

    #[test]
    fn a_run_that_finishes_no_slice_grows_quiet() {
        let start = now();
        let stalled = run(start).look(start + Duration::from_secs(30), Duration::ZERO);
        assert_eq!(stalled.quiet, Duration::from_secs(30));
        assert_eq!(stalled.running, Duration::from_secs(30));
    }

    /// A look 30 s late is a process that stood still for 30 s, as under `SIGSTOP`, so a run is
    /// no quieter for it.
    #[test]
    fn time_the_process_stood_still_counts_for_no_run() {
        let start = now();
        let mut running = run(start);
        let stalled = running.look(start + Duration::from_secs(31), Duration::from_secs(30));
        assert_eq!(stalled.quiet, Duration::from_secs(1));
        assert_eq!(stalled.running, Duration::from_secs(1));
        let stalled = running.look(start + Duration::from_secs(32), Duration::ZERO);
        assert_eq!(stalled.quiet, Duration::from_secs(2));
    }

    /// The engine beat after the pause and before the look: the run is not quiet at all.
    #[test]
    fn a_beat_after_a_pause_stays_the_last_beat() {
        let start = now();
        let mut running = run(start);
        running.beat = start + Duration::from_secs(30);
        let stalled = running.look(start + Duration::from_secs(30), Duration::from_secs(30));
        assert_eq!(stalled.quiet, Duration::ZERO);
    }
}
