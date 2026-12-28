//! `orbe test` runs several files at once, each on a thread of its own, and gives their results
//! in the order of the files, whichever ends first. One at a time, they run on the calling thread.
//!
//! What a run simulates never depends on wall time but for a step's wall-time limit. So a file
//! that ran out of time while others ran runs again alone, and only that run counts.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use orbe_session::test::Report;

use crate::Stuck;

/// The most files that run at once.
const MOST: usize = 4;

/// The stack of a file's thread, as large as that of a process's first thread on Linux and macOS.
const STACK: usize = 8 << 20;

/// How many of `files` run at once, at most `jobs` when it is given. They leave half the
/// processor's threads to other work, such as a session that plays on a page.
pub(crate) fn at_once(jobs: Option<NonZeroUsize>, files: usize) -> usize {
    let half = thread::available_parallelism().map_or(1, |n| n.get() / 2);
    let most = jobs.map_or(MOST, |jobs| jobs.get().min(MOST));
    most.min(half).min(files).max(1)
}

/// How a file's run ended.
pub(crate) enum Ran {
    /// With its report, and its speed when that is below real time.
    Ended(Box<Report>, Option<f64>),
    /// In a step that never gave its thread back.
    Stuck(Stuck),
    /// In a panic, with what it carried.
    Panicked(Box<dyn Any + Send>),
}

impl Ran {
    /// How it ended, in words, as a run that is done again says it.
    fn word(&self) -> &'static str {
        match self {
            Ran::Ended(report, _) if report.passed() => "passed",
            Ran::Ended(report, _) if report.timed_out() => "timed out",
            Ran::Stuck(_) => "timed out",
            Ran::Ended(..) | Ran::Panicked(_) => "failed",
        }
    }
}

/// What a run calls, from another thread, when a step of it never gives its thread back.
pub(crate) type OnStuck = Box<dyn FnOnce(Stuck) + Send>;

/// Runs the file of that index, and gives its report and its speed when that is below real time.
type Run = dyn Fn(usize, OnStuck) -> (Report, Option<f64>) + Send + Sync;

/// The runs of the test files of one `orbe test`.
pub(crate) struct Runs {
    files: Vec<PathBuf>,
    at_once: usize,
    /// The stack each file's thread asks for.
    stack: usize,
    json: bool,
    run: Arc<Run>,
    send: Sender<(usize, Ran)>,
    ended: Receiver<(usize, Ran)>,
    /// How many files started, in their order, and which of them still run.
    started: usize,
    running: BTreeSet<usize>,
    /// The files that ended before one ahead of them did.
    held: BTreeMap<usize, Ran>,
    /// The file whose result is next.
    at: usize,
}

impl Runs {
    pub(crate) fn new(files: Vec<PathBuf>, at_once: usize, json: bool, run: Arc<Run>) -> Runs {
        let (send, ended) = channel();
        Runs {
            files,
            at_once,
            stack: STACK,
            json,
            run,
            send,
            ended,
            started: 0,
            running: BTreeSet::new(),
            held: BTreeMap::new(),
            at: 0,
        }
    }

    /// The next file's result, in the order of the files, once it is there.
    pub(crate) fn next(&mut self) -> Option<Ran> {
        let at = self.at;
        if at == self.files.len() {
            return None;
        }
        self.at += 1;
        if self.at_once == 1 {
            return Some(self.here(at));
        }
        loop {
            while self.running.len() < self.at_once && self.started < self.files.len() {
                // It waits for one that runs to end.
                if !self.start(self.started, self.send.clone()) {
                    break;
                }
                self.running.insert(self.started);
                self.started += 1;
            }
            match self.held.get(&at) {
                Some(ran) if ran.word() != "timed out" => return self.held.remove(&at),
                // It runs again alone, so once no other runs.
                Some(_) if self.running.is_empty() => {
                    self.held.remove(&at);
                    return Some(self.again(at));
                }
                // No thread could start for it, and none that runs will make room for one.
                None if self.running.is_empty() => {
                    self.started += 1;
                    return Some(self.here(at));
                }
                _ => {}
            }
            let (which, ran) = self.ended.recv().expect("this end keeps a sender");
            // A file the watch gave up on may still end. What the watch said stands.
            if self.running.remove(&which) {
                self.held.insert(which, ran);
            }
        }
    }

    /// Runs a file that ran out of time while others ran again, alone. It has a channel of its
    /// own, so nothing its first run may still send counts.
    fn again(&self, at: usize) -> Ran {
        let (send, ended) = channel();
        let ran = if self.start(at, send) {
            ended.recv().expect("a run sends how it ended").1
        } else {
            self.here(at)
        };
        if !self.json {
            eprintln!(
                "{} ran out of time while others ran. Ran it again alone: {}.",
                self.files[at].display(),
                ran.word()
            );
        }
        ran
    }

    /// Runs the file at `at` on the calling thread, while no other runs. A step that never gives
    /// the thread back ends the command.
    fn here(&self, at: usize) -> Ran {
        let json = self.json;
        let end = move |stuck: Stuck| {
            stuck.print(json);
            crate::out::flush();
            std::process::exit(i32::from(crate::log::end(crate::FAILED)));
        };
        caught(&*self.run, at, Box::new(end))
    }

    /// Starts the file at `at` on a thread of its own, which sends how it ended. Nothing takes
    /// what it sends once the command has its answer. It gives false where no thread can start,
    /// such as under a memory limit that leaves no room for its stack.
    fn start(&self, at: usize, send: Sender<(usize, Ran)>) -> bool {
        let run = Arc::clone(&self.run);
        let stuck = send.clone();
        let stuck = move |step| drop(stuck.send((at, Ran::Stuck(step))));
        thread::Builder::new()
            .name(self.files[at].display().to_string())
            .stack_size(self.stack)
            .spawn(move || drop(send.send((at, caught(&*run, at, Box::new(stuck))))))
            .is_ok()
    }
}

/// Runs the file at `at` on the calling thread, and holds a panic for the file's turn.
fn caught(run: &Run, at: usize, stuck: OnStuck) -> Ran {
    match catch_unwind(AssertUnwindSafe(|| run(at, stuck))) {
        Ok((report, speed)) => Ran::Ended(Box::new(report), speed),
        Err(panic) => Ran::Panicked(panic),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Mutex;

    use super::*;

    /// The first file gets stuck, the second panics, and neither takes another's result with it.
    /// The first runs again once the others are done, and that run counts, though the first run
    /// ends after all while it runs. Its result still comes first.
    #[test]
    fn a_file_that_ran_out_of_time_runs_again_alone_and_results_keep_their_order() {
        let (release, held) = channel();
        let log = Arc::new(Mutex::new((Vec::new(), Some(release), Some(held))));
        let seen = Arc::clone(&log);
        let run = move |at: usize, stuck: OnStuck| {
            let mut log = log.lock().unwrap();
            log.0.push(at);
            let (release, held) = match at {
                0 if log.2.is_some() => (None, log.2.take()),
                0 => (log.1.take(), None),
                _ => (None, None),
            };
            drop(log);
            let mut name = format!("{at}");
            if let Some(held) = held {
                let (at, message) = (String::new(), String::new());
                stuck(Stuck {
                    at,
                    message,
                    hint: "",
                });
                // Until the second run lets go of the other end.
                let _: Result<(), _> = held.recv();
                name.push_str(" first");
            } else if at == 1 {
                std::panic::resume_unwind(Box::new("boom"));
            }
            drop(release);
            let files = orbe_scene::Files::disk();
            let report = orbe_session::test::run(files, Path::new(&name), "", Path::new(""));
            (report, None)
        };
        let mut runs = Runs::new(vec!["f".into(); 4], 2, true, Arc::new(run));
        let names = std::iter::from_fn(|| runs.next()).map(|ran| match ran {
            Ran::Ended(report, _) => report.file.display().to_string(),
            other => other.word().to_string(),
        });
        assert_eq!(names.collect::<Vec<_>>(), ["0", "failed", "2", "3"]);
        assert_eq!(seen.lock().unwrap().0[4..], [0]);
    }

    /// Once no thread can start, the next file waits for those that run to end, then the rest
    /// run on the calling thread, in their order. That ended the command in a panic.
    #[test]
    fn files_no_thread_can_start_for_run_on_the_calling_thread() {
        let (release, held) = channel::<()>();
        let held = Mutex::new(held);
        let caller = thread::current().id();
        let run = move |at: usize, _: OnStuck| {
            if at == 1 {
                held.lock().unwrap().recv().unwrap();
            }
            let name = format!("{at} {}", thread::current().id() == caller);
            let files = orbe_scene::Files::disk();
            let report = orbe_session::test::run(files, Path::new(&name), "", Path::new(""));
            (report, None)
        };
        let mut runs = Runs::new(vec!["f".into(); 5], 2, true, Arc::new(run));
        let next = |runs: &mut Runs| match runs.next().unwrap() {
            Ran::Ended(report, _) => report.file.display().to_string(),
            other => other.word().to_string(),
        };
        // The third starts as the first ends.
        assert_eq!(next(&mut runs), "0 false");
        // More than any computer has.
        runs.stack = 1 << 60;
        release.send(()).unwrap();
        let rest = [(); 4].map(|()| next(&mut runs));
        assert_eq!(rest, ["1 false", "2 false", "3 true", "4 true"]);
    }
}
