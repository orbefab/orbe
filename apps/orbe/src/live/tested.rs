//! The word the page shows beside the project's name: how the last `orbe test` went, compared
//! with what the files hold now. When orbe is not sure, it never says that the project is tested.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, SystemTime};

use orbe_session::viewer::{TestedList, TestedMessage, TestedOutcome, TestedState, TestedTest};
use serde_json::Value;

use super::daemon::{Event, wall};
use crate::sources::{BUILT, CLOSE_TO, Folder, OLDER, Stamp};
use crate::{project_file, tested, verdict};

/// How often a look asks the file system whether a file moved.
const EVERY: Duration = Duration::from_millis(500);

/// Asking takes long in a folder of thousands of sources, so the wait after it is this many times
/// as long, up to [`LONGEST`], and an idle session leaves the processor alone.
const REST: u32 = 50;
const LONGEST: Duration = Duration::from_secs(2);

/// The session's look at the open scene, and the last message it gave.
#[derive(Default)]
pub(super) struct Tested {
    look: Arc<AtomicU64>,
    pub(super) message: Option<Arc<str>>,
}

impl Tested {
    /// Looks at `scene`, its real path, on a thread of its own from now on, or at nothing.
    pub(super) fn look_at(&mut self, scene: Option<PathBuf>, events: &Sender<Event>) {
        let own = self.look.fetch_add(1, Ordering::Relaxed) + 1;
        self.message = None;
        if let Some(scene) = scene {
            let (look, events) = (Arc::clone(&self.look), events.clone());
            thread::spawn(move || watch(&scene, &events, own, &look));
        }
    }

    /// Keeps `message` for a viewer that joins, unless it is from an earlier look.
    pub(super) fn keeps(&mut self, look: u64, message: &Arc<str>) -> bool {
        let last = look == self.look.load(Ordering::Relaxed);
        if last {
            self.message = Some(Arc::clone(message));
        }
        last
    }
}

/// Sends the message for `scene` now and after each change, while `look` is `own`.
fn watch(scene: &Path, events: &Sender<Event>, own: u64, look: &AtomicU64) {
    let mut programs: Vec<PathBuf> = Vec::new();
    let mut last = None;
    let mut sent = String::new();
    while look.load(Ordering::Relaxed) == own {
        let began = wall();
        let root = scene.parent().and_then(project_file::root_above);
        let kept = |root: &PathBuf| [verdict::record_path(root, scene), tested::mark(root)];
        let paths = root.iter().flat_map(kept).chain(programs.iter().cloned());
        let stamps: Vec<Option<Stamp>> = paths.map(|path| Stamp::of(&path)).collect();
        // Taken before the files are read, so one that moves meanwhile gives another round.
        let now = Some((root.as_deref().map(Folder::of), stamps));
        let rest = (began.elapsed() * REST).clamp(EVERY, LONGEST);
        if now != last {
            let message = orbe_scene::as_command(|| message(root.as_deref(), scene, &mut programs));
            last = now;
            let message = serde_json::to_string(&message).expect("a message serializes");
            if message != sent {
                sent.clone_from(&message);
                if events.send(Event::Tested(own, message.into())).is_err() {
                    return;
                }
            }
        }
        thread::sleep(rest);
    }
}

fn unsure(label: &str, why: &str, next: &str) -> TestedMessage {
    let mut message = TestedMessage::new(TestedState::Unsure, label);
    message.why = Some(why.to_string()).filter(|why| !why.is_empty());
    message.next = Some(next.to_string());
    message
}

const BUILD: &str = "Build the sketch, then run `orbe test`. If the build leaves the program as it was, delete it and build again.";

/// The message for `scene` in the project in `root`. `programs` gets the files the scene runs.
fn message(root: Option<&Path>, scene: &Path, programs: &mut Vec<PathBuf>) -> TestedMessage {
    let Some(root) = root else {
        return TestedMessage::new(TestedState::NoProject, "");
    };
    let (record, now) = verdict::kept(root, scene);
    let run = &record["run"];
    if let Some(now) = &now {
        *programs = now.programs.iter().map(|(_, path)| path.clone()).collect();
    }
    if tested::mark(root).exists() {
        return unsure(
            "test not finished",
            "`orbe test` is running, or it ended before it had a result.",
            "If none is running, run `orbe test`.",
        );
    }
    if record.is_null() {
        return unsure("not tested yet", "", "Ask your agent to run `orbe test`.");
    }
    let held = Folder::of(root).read();
    let same = now.is_some_and(|now| record["key"] == now.key().as_str())
        && run["same"] == true
        && run["sketch"] == held.sketch.as_str()
        && run["files"] == held.tests.as_str();
    if !same {
        return unsure(
            "changed since the test",
            "The scene, a part, the sketch, its program or a test is not what the last test ran on.",
            "If the sketch changed, build it. Then run `orbe test`.",
        );
    }
    if run["built"] == OLDER {
        let why = "The sketch is newer than its program, so the last test ran an older sketch.";
        return unsure("changed since the test", why, BUILD);
    }
    let mut message = found(&record);
    message.at_s = (Stamp::of(&verdict::record_path(root, scene)))
        .and_then(|stamp| stamp.written.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|since| since.as_secs());
    message
}

fn passed(tests: usize) -> String {
    match tests {
        1 => "1 test passed".to_string(),
        _ => format!("{tests} tests passed"),
    }
}

/// The message for a record that still holds.
fn found(record: &Value) -> TestedMessage {
    let run = &record["run"];
    let read = |value: &Value| serde_json::from_value(value.clone()).unwrap_or_default();
    let tests: Vec<TestedTest> = serde_json::from_value(run["tests"].clone()).unwrap_or_default();
    let never_checked: Vec<String> = read(&run["never_checked"]);
    let of = |outcome| tests.iter().filter(|t| t.outcome == outcome).count();
    let all = tests.len();
    let ran = all - of(TestedOutcome::NotRun);
    let problems = record["problems"].as_array().map_or(0, Vec::len);
    let failed = match of(TestedOutcome::Failed) {
        0 => 0,
        failed => failed + of(TestedOutcome::Problem),
    };
    let mut why = Vec::new();
    if run["built"] == CLOSE_TO {
        why.push("The sketch and its program are only seconds apart, or were copied here, so the test may have run an older sketch.".to_string());
    }
    if let Some(name) = run["unwatched"].as_str() {
        why.push(format!(
            "The sketch or a test may use `{name}`, where orbe does not see a change."
        ));
    }
    let sure = why.is_empty() && run["built"] == BUILT;
    let (state, label) = match never_checked.as_slice() {
        _ if failed > 0 && ran == 1 => (TestedState::Failed, "1 test failed".to_string()),
        _ if failed > 0 => (
            TestedState::Failed,
            format!("{failed} of {ran} tests failed"),
        ),
        _ if problems == 1 => (TestedState::Failed, "1 problem".to_string()),
        _ if problems > 1 => (TestedState::Failed, format!("{problems} problems")),
        _ if ran < all => (TestedState::Unsure, format!("{ran} of {all} tests run")),
        [one] if !one.contains(' ') => (TestedState::Unsure, format!("{one} not checked")),
        [_, ..] => (
            TestedState::Unsure,
            format!("{} parts not checked", never_checked.len()),
        ),
        [] if record["fully_checked"] != true => {
            (TestedState::Unsure, "not fully checked".to_string())
        }
        [] if record["clean"] == true && sure => (TestedState::Tested, passed(all)),
        [] => (TestedState::Unsure, format!("{}, with notes", passed(all))),
    };
    let mut message = TestedMessage::new(state, label);
    if run["built"] == CLOSE_TO {
        message.next = Some(BUILD.to_string());
    }
    message.why = Some(why.join(" ")).filter(|why| !why.is_empty());
    if state != TestedState::Tested {
        message.lists = lists(&read(&record["lines"]));
    }
    // What a test left out reads is not known.
    if ran == all {
        message.never_checked = never_checked;
    }
    message.tests = tests;
    message
}

/// The lines of a verdict a page lists, by the label each starts with.
fn lists(lines: &[String]) -> Vec<TestedList> {
    [
        ("  problem ", "Problems"),
        ("  not checked ", "orbe could not check"),
        ("  bench ", "Check on the bench"),
        ("  accepted ", "Accepted"),
        ("  expected ", "Expected by a test"),
        ("  edited ", "Changed since the catalog"),
    ]
    .into_iter()
    .map(|(label, title)| TestedList {
        title,
        lines: (lines.iter())
            .filter_map(|line| Some(line.strip_prefix(label)?.trim().to_string()))
            .collect(),
    })
    .filter(|list| !list.lines.is_empty())
    .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_word_says_the_most_that_is_wrong() {
        let word = |outcomes: &[&str], more: &[(&str, Value)]| {
            let test = |outcome: &&str| json!({ "file": "a", "outcome": outcome });
            let tests: Vec<Value> = outcomes.iter().map(test).collect();
            let mut record = json!({
                "clean": true, "fully_checked": true, "problems": [], "lines": [],
                "run": { "tests": tests, "built": BUILT, "never_checked": [] },
            });
            for (at, value) in more {
                *record.pointer_mut(at).unwrap() = value.clone();
            }
            let message = found(&record);
            assert_eq!(
                message.state == TestedState::Tested,
                message.label.ends_with(" passed")
            );
            message.label
        };
        let not_clean = ("/clean", json!(false));
        let unread = |names: Value| [not_clean.clone(), ("/run/never_checked", names)];
        assert_eq!(word(&["passed"], &[]), "1 test passed");
        assert_eq!(word(&["passed", "passed"], &[]), "2 tests passed");
        assert_eq!(word(&["failed"], &[]), "1 test failed");
        assert_eq!(
            word(&["failed", "problem", "passed", "not_run"], &[]),
            "2 of 3 tests failed"
        );
        let problems = ("/problems", json!([{}, {}, {}]));
        assert_eq!(word(&["problem", "passed"], &[problems]), "3 problems");
        assert_eq!(word(&["passed", "not_run"], &[]), "1 of 2 tests run");
        assert_eq!(
            word(&["passed"], &unread(json!(["led1"]))),
            "led1 not checked"
        );
        assert_eq!(
            word(&["passed"], &unread(json!(["a", "b"]))),
            "2 parts not checked"
        );
        let stopped = ("/fully_checked", json!(false));
        assert_eq!(word(&["stopped"], &[stopped]), "not fully checked");
        assert_eq!(word(&["passed"], &[not_clean]), "1 test passed, with notes");
        for noted in [("/run/built", json!(CLOSE_TO)), ("/run/built", Value::Null)] {
            assert_eq!(word(&["passed"], &[noted]), "1 test passed, with notes");
        }
    }
}
