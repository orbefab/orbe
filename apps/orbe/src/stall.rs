//! A watch on the thread that runs the engine, for a step that stops finishing its slices.
//!
//! A `step` checks its wall-time limit, a `close` and a hang-up between its 1 ms slices, and a
//! session answers `pause` and every other command between steps and `play`'s ticks. A slice
//! the engine never finishes holds all of them off. The watch runs on a thread of its own, so it
//! still reads the clock then. Each look it asks `judge` what the run is, says once when the run
//! is starved, and calls `then` once when the run must end.
//!
//! A run that finishes no slice by its wall-time limit is stuck, as it always was, unless the
//! machine measurably starved it. Starved means the engine's thread got less than half the wall
//! time since its last slice on a processor, and spent the rest waiting for one. A thread
//! blocked at no processor time waits for none, so it is stuck. A starved run goes on until it
//! has worked as much processor time as it would have had by the limit on an idle machine, and
//! is stuck then. It stays starved when the machine gives it its time back, so it never ends
//! before it has worked that long, unless it then spends most of its time neither working nor
//! waiting for a processor, as a blocked thread does. Only Linux says how long a thread waited
//! for a processor. Elsewhere no run is starved, and the wall clock alone judges.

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

/// What the engine's thread did since its last finished slice, where the platform says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sched {
    /// Processor time it worked.
    pub ran: Duration,
    /// Time it was ready to work and waited for a processor.
    pub waited: Duration,
    /// The wall time these were measured over.
    pub over: Duration,
}

/// A run the watch looked at: what it was, the simulated time of its last finished slice, how
/// long it has run and how long since that slice finished, both less any time the process stood
/// still, and what its thread did in that time where the platform says.
pub(crate) struct Stalled {
    pub what: String,
    pub t_ps: u64,
    pub running: Duration,
    pub quiet: Duration,
    pub sched: Option<Sched>,
    /// An earlier look judged this slice starved.
    pub was_starved: bool,
}

impl Stalled {
    /// The simulated time of its last finished slice, as a reply writes it.
    pub(crate) fn at(&self) -> Simulated {
        Simulated::from_ps(self.t_ps)
    }

    /// The machine gave the run less than half its time on a processor, and the run waited for
    /// one the rest of it.
    pub(crate) fn starved(&self) -> bool {
        self.sched.is_some_and(|sched| {
            let half = sched.over / 2;
            sched.ran < half && sched.ran + sched.waited >= half
        })
    }

    /// What a run is once its wall-time limit is `due`. By then it would have worked `work` of
    /// processor time on an idle machine. A run that was not starved is stuck at the limit. A
    /// starved one stays starved, even once the machine gives it its time back, until it works
    /// `work`. It is stuck sooner only once it spends most of its time neither working nor
    /// waiting for a processor, as a blocked thread does.
    pub(crate) fn judge(&self, due: bool, work: Duration) -> Look {
        let starved = if self.was_starved {
            self.sched
                .is_some_and(|sched| sched.ran + sched.waited >= sched.over / 2)
        } else {
            self.starved()
        };
        if !due {
            Look::Going
        } else if starved && self.sched.is_some_and(|sched| sched.ran < work) {
            Look::Starved
        } else {
            Look::End(Why::Stuck)
        }
    }

    /// The run and where it stands, as `a step at t=5ms`, as a session's log says it.
    #[cfg(unix)]
    pub(crate) fn run_text(&self) -> String {
        format!("{} at t={}", self.what, self.at())
    }

    /// What the run did since its last slice, with the processor time it worked where the
    /// platform says, after the run and its time.
    pub(crate) fn stuck_text(&self) -> String {
        let worked = self.sched.map_or_else(String::new, |sched| {
            format!(
                ", in which it worked {} of processor time",
                seconds(sched.ran)
            )
        });
        format!("finished no 1 ms slice in {}{worked}", seconds(self.quiet))
    }

    /// What the starved run did since its last slice, after the run and its time.
    pub(crate) fn starved_text(&self) -> String {
        format!(
            "finished no 1 ms slice in {}, while the machine gave it {} of processor time",
            seconds(self.quiet),
            seconds(self.sched.map_or(Duration::ZERO, |sched| sched.ran)),
        )
    }
}

/// `3 s`, or `0.4 s` under 10 s, where a tenth still tells.
fn seconds(time: Duration) -> String {
    if time < Duration::from_secs(10) {
        format!("{:.1} s", time.as_secs_f64())
    } else {
        format!("{} s", time.as_secs())
    }
}

/// What a look found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Look {
    /// The run goes on.
    Going,
    /// The run is starved. The watch says so once, and the run goes on.
    Starved,
    /// The run ends.
    End(Why),
}

/// Why a run ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// It finished no slice by its limit and was not starved, or worked the limit's processor
    /// time while it was.
    Stuck,
    /// A `close` waits on it.
    #[cfg_attr(not(unix), expect(dead_code, reason = "only a session is closed"))]
    Closed,
    /// It is starved past the longest a run waits to be told stuck from slow.
    Unsure,
}

struct Running {
    what: String,
    t_ps: u64,
    started: Instant,
    beat: Instant,
    /// Slices finished, so a look can tell that one finished since the last.
    beats: u64,
    /// What the engine's thread had done, at a look, and that look's time, from the first look
    /// after the last slice. The watch reads it, so a slice costs no read.
    since: Option<(Sched, Instant, u64)>,
    /// A look judged the current slice starved. A new slice clears it.
    starved: bool,
    said_starved: bool,
    /// In a debug build, the engine's totals as read and as counted at the look its
    /// `ORBE_TEST_CPU_SHARE` ended.
    lifted: Option<(Sched, Sched)>,
}

impl Running {
    /// The run as the watch sees it at `now`, `away` after its last look plus [`LOOK`], with
    /// its thread's totals `sched` then.
    fn look(&mut self, now: Instant, away: Duration, sched: Option<Sched>) -> Stalled {
        if away > AWAY {
            self.started += away;
            self.beat = (self.beat + away).min(now);
            if let Some((_, at, _)) = &mut self.since {
                *at = (*at + away).min(now);
            }
        }
        if self.since.is_none_or(|(_, _, beats)| beats != self.beats) {
            self.since = sched.map(|sched| (sched, now, self.beats));
            self.starved = false;
        }
        let sched = match (sched, self.since) {
            (Some(now_sched), Some((then, at, _))) => Some(Sched {
                ran: now_sched.ran.saturating_sub(then.ran),
                waited: now_sched.waited.saturating_sub(then.waited),
                over: now.saturating_duration_since(at),
            }),
            _ => None,
        };
        Stalled {
            what: self.what.clone(),
            t_ps: self.t_ps,
            running: now.saturating_duration_since(self.started),
            quiet: now.saturating_duration_since(self.beat),
            sched,
            was_starved: self.starved,
        }
    }

    /// Keeps what a look found, so a slice judged starved stays starved until it ends. True the
    /// first time the run is starved, when the watch says so.
    fn saw(&mut self, look: Look) -> bool {
        let starved = look == Look::Starved;
        self.starved |= starved;
        let first = starved && !self.said_starved;
        self.said_starved |= starved;
        first
    }

    /// The engine's totals `sched` at `now` as a machine `busy` with other work leaves them.
    fn busy(&mut self, sched: Sched, busy: Busy, now: Instant) -> Sched {
        if let Some((read, counted)) = self.lifted {
            return Sched {
                ran: counted.ran + sched.ran.saturating_sub(read.ran),
                waited: counted.waited + sched.waited.saturating_sub(read.waited),
                over: sched.over,
            };
        }
        let counted = share(sched, busy.percent);
        if busy
            .lasts
            .is_some_and(|lasts| now.saturating_duration_since(self.started) >= lasts)
        {
            self.lifted = Some((sched, counted));
        }
        counted
    }
}

/// A handle on the watch. Clones share it.
#[derive(Clone)]
pub(crate) struct Watch {
    running: Arc<Mutex<Option<Running>>>,
    thread: Arc<Mutex<Option<Thread>>>,
}

impl Watch {
    /// Starts the watch's thread. While a run is armed, the thread asks `judge` every
    /// [`LOOK`]. It calls `starved` the first time `judge` answers [`Look::Starved`] for that
    /// run, and `then` once when it answers [`Look::End`]. `then` should end the process, since
    /// the run never gives its thread back. Where no thread can start, nothing watches, and the
    /// run goes on as before.
    pub(crate) fn start(
        judge: impl Fn(&Stalled) -> Look + Send + 'static,
        mut starved: impl FnMut(&Stalled) + Send + 'static,
        then: impl FnOnce(Stalled, Why) + Send + 'static,
    ) -> Watch {
        let running: Arc<Mutex<Option<Running>>> = Arc::new(Mutex::new(None));
        let engine: Arc<Mutex<Option<Thread>>> = Arc::new(Mutex::new(None));
        let seen = Arc::clone(&running);
        let read = Arc::clone(&engine);
        let busy = busy();
        let _ = thread::Builder::new().spawn(move || {
            let mut looked = now();
            loop {
                thread::sleep(LOOK);
                // Every handle is gone, so nothing is armed again.
                if Arc::strong_count(&seen) == 1 {
                    return;
                }
                let now = now();
                let away = now.saturating_duration_since(looked).saturating_sub(LOOK);
                looked = now;
                let found = match seen.lock() {
                    Ok(mut slot) => slot.as_mut().map(|run| {
                        // Read only while a run is armed, so an idle session reads nothing.
                        let sched = read
                            .lock()
                            .ok()
                            .and_then(|thread| thread.as_ref().and_then(Thread::sched))
                            .map(|sched| busy.map_or(sched, |busy| run.busy(sched, busy, now)));
                        let stalled = run.look(now, away, sched);
                        let look = judge(&stalled);
                        let first = run.saw(look);
                        (stalled, look, first)
                    }),
                    Err(_) => return,
                };
                match found {
                    Some((stalled, Look::End(why), _)) => {
                        then(stalled, why);
                        return;
                    }
                    Some((stalled, Look::Starved, true)) => starved(&stalled),
                    _ => {}
                }
            }
        });
        Watch {
            running,
            thread: engine,
        }
    }

    /// A run of `what` starts at simulated time `t_ps`, on the calling thread.
    pub(crate) fn arm(&self, what: impl Into<String>, t_ps: u64) {
        let now = now();
        if let Ok(mut thread) = self.thread.lock() {
            *thread = Thread::current();
        }
        if let Ok(mut slot) = self.running.lock() {
            *slot = Some(Running {
                what: what.into(),
                t_ps,
                started: now,
                beat: now,
                beats: 0,
                since: None,
                starved: false,
                said_starved: false,
                lifted: None,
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
            run.beats += 1;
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

/// The thread that runs the engine, as the watch reads it.
struct Thread {
    #[cfg(target_os = "linux")]
    schedstat: std::path::PathBuf,
}

impl Thread {
    /// The calling thread, where the platform says what a thread did.
    #[cfg(target_os = "linux")]
    fn current() -> Option<Thread> {
        let task = std::fs::read_link("/proc/thread-self").ok()?;
        Some(Thread {
            schedstat: std::path::Path::new("/proc").join(task).join("schedstat"),
        })
    }

    #[cfg(not(target_os = "linux"))]
    fn current() -> Option<Thread> {
        None
    }

    /// The thread's processor time and its wait for a processor since it started. Linux keeps
    /// both, in nanoseconds, as the first two numbers of the thread's `schedstat`.
    #[cfg(target_os = "linux")]
    fn sched(&self) -> Option<Sched> {
        let text = std::fs::read_to_string(&self.schedstat).ok()?;
        let mut numbers = text
            .split_whitespace()
            .map(|number| number.parse::<u64>().ok().map(Duration::from_nanos));
        Some(Sched {
            ran: numbers.next()??,
            waited: numbers.next()??,
            over: Duration::ZERO,
        })
    }

    #[cfg(not(target_os = "linux"))]
    fn sched(&self) -> Option<Sched> {
        None
    }
}

/// `sched` with only `percent` of its processor time counted, and the rest counted as a wait
/// for a processor.
fn share(sched: Sched, percent: u32) -> Sched {
    let ran = sched.ran * percent / 100;
    Sched {
        ran,
        waited: sched.waited + (sched.ran - ran),
        over: sched.over,
    }
}

/// A machine busy with other work, as a debug build's seams set it.
#[derive(Clone, Copy)]
struct Busy {
    /// The percent of the engine's processor time the watch counts.
    percent: u32,
    /// How long into a run the machine stays busy. After that it gives the run all its time.
    lasts: Option<Duration>,
}

/// In a debug build, `ORBE_TEST_CPU_SHARE`, the percent of the engine's processor time the watch
/// counts, with the rest counted as a wait for a processor, as on a machine busy with other
/// work. `ORBE_TEST_CPU_SHARE_FOR` is the wall time into each run that the share lasts, after
/// which the watch counts all of it. A release build has neither.
fn busy() -> Option<Busy> {
    #[cfg(debug_assertions)]
    {
        let percent = std::env::var("ORBE_TEST_CPU_SHARE")
            .ok()
            .and_then(|text| text.parse::<u32>().ok())
            .filter(|share| *share <= 100)?;
        Some(Busy {
            percent,
            lasts: test_duration("ORBE_TEST_CPU_SHARE_FOR").map(wall),
        })
    }
    #[cfg(not(debug_assertions))]
    {
        None
    }
}

/// The debug build's test seams for a run's slices. A release build has none of them.
///
/// - `ORBE_TEST_HANG_AT`, the simulated time from which a run never finishes a slice. Its thread
///   works on, as a stuck engine's would, or sleeps, as a blocked one's would, when
///   `ORBE_TEST_HANG_SLEEPS` is set.
/// - `ORBE_TEST_SLICE_WALL`, the wall time each slice works at least, as a slow scene's would.
#[derive(Clone, Copy, Default)]
pub(crate) struct Seams {
    hang_at: Option<u64>,
    hang_sleeps: bool,
    slice_wall: Option<Duration>,
}

impl Seams {
    pub(crate) fn from_env() -> Seams {
        #[cfg(debug_assertions)]
        {
            Seams {
                hang_at: test_duration("ORBE_TEST_HANG_AT").map(|at| at.as_ps()),
                hang_sleeps: std::env::var_os("ORBE_TEST_HANG_SLEEPS").is_some(),
                slice_wall: test_duration("ORBE_TEST_SLICE_WALL").map(wall),
            }
        }
        #[cfg(not(debug_assertions))]
        {
            Seams::default()
        }
    }

    /// A slice works, before it finishes.
    pub(crate) fn work(self) {
        if let Some(wall) = self.slice_wall {
            let until = now() + wall;
            while now() < until {
                std::hint::spin_loop();
            }
        }
    }

    /// A run is at `t_ps`. `say` writes a line to stderr when it hangs.
    pub(crate) fn hang(self, t_ps: u64, say: bool) {
        if !self.hang_at.is_some_and(|at| t_ps >= at) {
            return;
        }
        if say {
            eprintln!("the run hangs at t={}", Simulated::from_ps(t_ps));
        }
        loop {
            if self.hang_sleeps {
                thread::sleep(Duration::from_secs(1));
            } else {
                std::hint::spin_loop();
            }
        }
    }
}

/// A debug build's duration seam, read as a scene writes a duration.
#[cfg(debug_assertions)]
pub(crate) fn test_duration(name: &str) -> Option<Simulated> {
    std::env::var(name)
        .ok()
        .and_then(|text| Simulated::parse(&text).ok())
}

/// A simulated duration as wall time.
#[cfg(debug_assertions)]
pub(crate) fn wall(duration: Simulated) -> Duration {
    Duration::from_nanos(duration.as_ps() / 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    fn run(at: Instant) -> Running {
        Running {
            what: "a step".into(),
            t_ps: 0,
            started: at,
            beat: at,
            beats: 0,
            since: None,
            starved: false,
            said_starved: false,
            lifted: None,
        }
    }

    fn sched(ran: f64, waited: f64) -> Option<Sched> {
        Some(Sched {
            ran: secs(ran),
            waited: secs(waited),
            over: Duration::ZERO,
        })
    }

    /// A run seen 30 s after it started, its first look at its start, with its thread's totals.
    fn stalled(ran: f64, waited: f64) -> Stalled {
        let start = now();
        let mut running = run(start);
        running.look(start, Duration::ZERO, sched(0.0, 0.0));
        running.look(start + secs(30.0), Duration::ZERO, sched(ran, waited))
    }

    #[test]
    fn a_run_that_finishes_no_slice_grows_quiet() {
        let stalled = stalled(30.0, 0.0);
        assert_eq!(stalled.quiet, secs(30.0));
        assert_eq!(stalled.running, secs(30.0));
        assert_eq!(
            stalled.sched,
            Some(Sched {
                ran: secs(30.0),
                waited: Duration::ZERO,
                over: secs(30.0)
            })
        );
    }

    /// A look 30 s late is a process that stood still for 30 s, as under `SIGSTOP`, so a run is
    /// no quieter for it, and its thread neither worked nor waited in it.
    #[test]
    fn time_the_process_stood_still_counts_for_no_run() {
        let start = now();
        let mut running = run(start);
        running.look(start, Duration::ZERO, sched(0.0, 0.0));
        let stalled = running.look(start + secs(31.0), secs(30.0), sched(1.0, 0.0));
        assert_eq!(stalled.quiet, secs(1.0));
        assert_eq!(stalled.running, secs(1.0));
        assert!(!stalled.starved());
        let stalled = running.look(start + secs(32.0), Duration::ZERO, sched(2.0, 0.0));
        assert_eq!(stalled.quiet, secs(2.0));
    }

    /// The engine beat after the pause and before the look: the run is not quiet at all.
    #[test]
    fn a_beat_after_a_pause_stays_the_last_beat() {
        let start = now();
        let mut running = run(start);
        running.beat = start + secs(30.0);
        let stalled = running.look(start + secs(30.0), secs(30.0), sched(0.0, 0.0));
        assert_eq!(stalled.quiet, Duration::ZERO);
    }

    /// The processor time counts from the first look after the last slice.
    #[test]
    fn a_slice_starts_the_count_again() {
        let start = now();
        let mut running = run(start);
        running.look(start, Duration::ZERO, sched(0.0, 0.0));
        running.beats += 1;
        running.beat = start + secs(5.0);
        running.look(start + secs(5.0), Duration::ZERO, sched(5.0, 0.0));
        let stalled = running.look(start + secs(7.0), Duration::ZERO, sched(5.5, 1.5));
        assert_eq!(
            stalled.sched,
            Some(Sched {
                ran: secs(0.5),
                waited: secs(1.5),
                over: secs(2.0)
            })
        );
        assert!(stalled.starved());
    }

    /// At its limit a run that worked is stuck, as a run blocked at no processor time is. One
    /// that waited for a processor most of the time is starved, and goes on until it works the
    /// limit's processor time.
    #[test]
    fn only_a_starved_run_goes_past_its_limit() {
        let work = secs(20.0);
        assert_eq!(stalled(30.0, 0.0).judge(false, work), Look::Going);
        assert_eq!(stalled(30.0, 0.0).judge(true, work), Look::End(Why::Stuck));
        let blocked = stalled(0.0, 0.0);
        assert!(!blocked.starved());
        assert_eq!(blocked.judge(true, work), Look::End(Why::Stuck));
        let starved = stalled(3.0, 27.0);
        assert!(starved.starved());
        assert_eq!(starved.judge(true, work), Look::Starved);
        assert_eq!(starved.judge(true, secs(3.0)), Look::End(Why::Stuck));
        assert_eq!(
            starved.starved_text(),
            "finished no 1 ms slice in 30 s, while the machine gave it 3.0 s of processor time"
        );
        assert_eq!(
            starved.stuck_text(),
            "finished no 1 ms slice in 30 s, in which it worked 3.0 s of processor time"
        );
        // Half its time on a processor is enough to be told stuck at the limit.
        assert_eq!(stalled(15.0, 15.0).judge(true, work), Look::End(Why::Stuck));
    }

    /// A slice judged starved at its limit stays starved when the machine gives it its time
    /// back, though it then works more than half its time, until it has worked the limit's
    /// processor time.
    #[test]
    fn a_starved_slice_stays_starved_until_it_works_the_limit() {
        let work = secs(4.0);
        let start = now();
        let mut running = run(start);
        running.look(start, Duration::ZERO, sched(0.0, 0.0));
        // A third of the processor for 4 s.
        let stalled = running.look(start + secs(4.0), Duration::ZERO, sched(1.3, 2.7));
        assert_eq!(stalled.judge(true, work), Look::Starved);
        assert!(running.saw(Look::Starved), "said the first time");
        // The machine frees up: 1.7 s more at full speed is past half the time on a processor.
        let stalled = running.look(start + secs(5.7), Duration::ZERO, sched(3.0, 2.7));
        assert!(!stalled.starved());
        assert_eq!(stalled.judge(true, work), Look::Starved);
        assert!(!running.saw(Look::Starved), "said once");
        let stalled = running.look(start + secs(6.7), Duration::ZERO, sched(4.0, 2.7));
        assert_eq!(stalled.judge(true, work), Look::End(Why::Stuck));
        assert_eq!(
            stalled.stuck_text(),
            "finished no 1 ms slice in 6.7 s, in which it worked 4.0 s of processor time"
        );
    }

    /// A starved slice that then blocks, neither working nor waiting for a processor most of its
    /// time, is stuck before it works the limit, since no machine starves it any more.
    #[test]
    fn a_starved_slice_that_blocks_is_stuck() {
        let work = secs(4.0);
        let start = now();
        let mut running = run(start);
        running.look(start, Duration::ZERO, sched(0.0, 0.0));
        let stalled = running.look(start + secs(4.0), Duration::ZERO, sched(1.3, 2.7));
        running.saw(stalled.judge(true, work));
        let stalled = running.look(start + secs(7.0), Duration::ZERO, sched(1.4, 2.8));
        assert_eq!(stalled.judge(true, work), Look::Starved);
        let stalled = running.look(start + secs(9.0), Duration::ZERO, sched(1.4, 2.8));
        assert_eq!(stalled.judge(true, work), Look::End(Why::Stuck));
    }

    /// A new slice is judged afresh.
    #[test]
    fn a_new_slice_is_not_starved_for_the_last_one() {
        let start = now();
        let mut running = run(start);
        running.look(start, Duration::ZERO, sched(0.0, 0.0));
        let stalled = running.look(start + secs(4.0), Duration::ZERO, sched(1.3, 2.7));
        running.saw(stalled.judge(true, secs(4.0)));
        assert!(running.starved);
        running.beats += 1;
        running.beat = start + secs(5.0);
        let stalled = running.look(start + secs(5.0), Duration::ZERO, sched(2.3, 2.7));
        assert!(!stalled.was_starved);
        let stalled = running.look(start + secs(9.0), Duration::ZERO, sched(6.3, 2.7));
        assert_eq!(stalled.judge(true, secs(1.0)), Look::End(Why::Stuck));
    }

    /// A busy machine's share ends `lasts` into the run, and from then the watch counts all
    /// the processor time the engine works on top of what it counted.
    #[test]
    fn a_busy_machine_that_frees_up_counts_the_rest() {
        let start = now();
        let mut running = run(start);
        let busy = Busy {
            percent: 25,
            lasts: Some(secs(4.0)),
        };
        assert_eq!(
            running.busy(sched(2.0, 0.0).unwrap(), busy, start + secs(2.0)),
            sched(0.5, 1.5).unwrap()
        );
        assert_eq!(
            running.busy(sched(4.0, 0.0).unwrap(), busy, start + secs(4.0)),
            sched(1.0, 3.0).unwrap()
        );
        assert_eq!(
            running.busy(sched(6.0, 0.0).unwrap(), busy, start + secs(6.0)),
            sched(3.0, 3.0).unwrap()
        );
    }

    /// Where the platform says nothing of a thread, the wall clock judges alone, as before, and
    /// the text claims no processor time.
    #[test]
    fn with_no_thread_reading_the_wall_clock_judges() {
        let start = now();
        let mut running = run(start);
        let stalled = running.look(start + secs(20.0), Duration::ZERO, None);
        assert!(!stalled.starved());
        assert_eq!(stalled.judge(true, secs(20.0)), Look::End(Why::Stuck));
        #[cfg(unix)]
        assert_eq!(stalled.run_text(), "a step at t=0s");
        assert_eq!(stalled.stuck_text(), "finished no 1 ms slice in 20 s");
    }

    #[test]
    fn a_share_counts_the_rest_as_a_wait() {
        assert_eq!(
            share(sched(10.0, 1.0).unwrap(), 10),
            sched(1.0, 10.0).unwrap()
        );
    }

    /// The engine's own thread, read as the watch reads it, worked while it spun.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_thread_reads_its_own_processor_time() {
        let thread = Thread::current().unwrap();
        let before = thread.sched().unwrap();
        let until = now() + Duration::from_millis(50);
        while now() < until {
            std::hint::spin_loop();
        }
        let after = thread.sched().unwrap();
        assert!(after.ran > before.ran, "{before:?} {after:?}");
    }
}
