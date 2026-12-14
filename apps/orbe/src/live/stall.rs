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

/// A run the watch found stuck: what it was, the simulated time of its last finished slice,
/// how long it has run, and how long since that slice finished.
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

/// A handle on the watch. Clones share it.
#[derive(Clone)]
pub(crate) struct Watch {
    running: Arc<Mutex<Option<Running>>>,
}

impl Watch {
    /// Starts the watch's thread. While a run is armed, the thread asks `stuck` every
    /// [`LOOK`], and calls `then` once when it answers yes. `then` should end the process,
    /// since the stuck run never gives its thread back.
    pub(crate) fn start(
        stuck: impl Fn(&Stalled) -> bool + Send + 'static,
        then: impl FnOnce(Stalled) + Send + 'static,
    ) -> Watch {
        let running: Arc<Mutex<Option<Running>>> = Arc::new(Mutex::new(None));
        let seen = Arc::clone(&running);
        thread::spawn(move || {
            loop {
                thread::sleep(LOOK);
                let now = super::daemon::wall();
                let found = match seen.lock() {
                    Ok(slot) => slot.as_ref().map(|run| Stalled {
                        what: run.what.clone(),
                        t_ps: run.t_ps,
                        running: now.saturating_duration_since(run.started),
                        quiet: now.saturating_duration_since(run.beat),
                    }),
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
        let now = super::daemon::wall();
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
        let now = super::daemon::wall();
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
