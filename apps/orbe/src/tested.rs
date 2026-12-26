//! What an `orbe test` run leaves for the live page beside its verdict: how each test ended, and
//! what the files of the project held. A mark in `.orbe/` stands from before the first test until
//! a verdict is kept, so a run that never got there shows.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use orbe_session::test::{Located, Report};
use serde_json::{Value, json};

use crate::sources::{BUILT, Folder, OLDER, Stamp};
use crate::verdict;

/// The mark of a run in the project in `root`. It holds the run's process.
pub(crate) fn mark(root: &Path) -> PathBuf {
    root.join(".orbe").join("testing")
}

/// Each project a run tests, by its real path, with its files and the time before the first test.
pub(crate) struct Started(Vec<(PathBuf, Folder, SystemTime)>);

impl Started {
    pub(crate) fn now(files: &[Located]) -> Started {
        let mut roots: Vec<PathBuf> = (files.iter())
            .filter_map(|located| Path::new(".").join(&located.root).canonicalize().ok())
            .filter(|root| root.join(crate::project_file::NAME).is_file())
            .collect();
        roots.dedup();
        let started = roots.into_iter().filter_map(|root| {
            let folder = Folder::of(&root);
            let mark = mark(&root);
            verdict::write_kept(&root, &mark, &std::process::id().to_string()).ok()?;
            Some((root, folder, Stamp::of(&mark)?.moved))
        });
        Started(started.collect())
    }

    /// Counts each of `tests`, files of the run's one project that it wrote itself, as it is.
    pub(crate) fn wrote(&mut self, tests: &[String]) {
        for (_, folder, _) in &mut self.0 {
            folder.wrote(tests);
        }
    }

    /// Takes the mark away, unless a later run made it its own.
    pub(crate) fn ended(&self, root: &Path) {
        let own = std::process::id().to_string();
        if fs::read_to_string(mark(root)).is_ok_and(|id| id.trim() == own) {
            let _ = fs::remove_file(mark(root));
        }
    }

    /// The part of the record of `scene` that is for the page. `programs` are those the scene
    /// runs, each with its part, and `last` is this part of the record before.
    pub(crate) fn run(
        &self,
        root: &Path,
        scene: &str,
        reports: &[Report],
        programs: &[(String, PathBuf)],
        last: &Value,
    ) -> Value {
        let folder = Folder::of(root);
        let held = folder.read();
        let stamps: Vec<Option<Stamp>> =
            (programs.iter()).map(|(_, path)| Stamp::of(path)).collect();
        // Listed again after the read, so an edit between the two shows as well.
        let same = (self.0.iter().find(|(at, ..)| at == root)).is_some_and(|(_, before, began)| {
            let old = |stamp: &Option<Stamp>| stamp.as_ref().is_some_and(|s| s.moved < *began);
            *before == Folder::of(root) && stamps.iter().all(old)
        });
        // One build writes all the files of a part, and may leave one that came out the same. Of
        // two parts, the one built first counts.
        let part = |name: &String| {
            let own = programs
                .iter()
                .zip(&stamps)
                .filter(|((of, _), _)| of == name);
            own.filter_map(|(_, stamp)| Some(stamp.as_ref()?.written))
                .max()
        };
        let written = programs.iter().map(|(name, _)| part(name)).min().flatten();
        let program = format!("{stamps:?}");
        // The sketch a run before this one found the same program built from.
        let known = last["from"].as_str();
        let known = known.filter(|_| last["program"] == program.as_str());
        let built = match (written, known) {
            (None, _) => BUILT,
            (_, Some(from)) if from == held.sketch => BUILT,
            (_, Some(_)) => OLDER,
            (Some(written), None) => folder.built(written),
        };
        let from = known.or((same && built == BUILT).then_some(&held.sketch));
        // A test that failed before it opened a scene counts for each.
        let mut tests: Vec<Value> = (reports.iter())
            .filter(|r| r.seen.is_empty() || r.seen.iter().any(|seen| seen.scene == scene))
            .map(|report| {
                let (outcome, why) = ended(report);
                test(root, &verdict::from_root(root, &report.file), outcome, why)
            })
            .collect();
        tests.sort_by_key(|test| test["outcome"] == "passed");
        let ran: Vec<String> = (reports.iter())
            .map(|report| verdict::from_root(root, &report.file))
            .collect();
        let left_out = folder.tests().filter(|name| !ran.contains(name));
        tests.extend(left_out.map(|name| test(root, name, "not_run", None)));
        json!({
            "same": same,
            "sketch": held.sketch,
            "files": held.tests,
            "unwatched": held.unwatched,
            "program": program,
            "built": built,
            "from": from,
            "tests": tests,
        })
    }
}

/// The test `name` as the page lists it, with the comment it starts with.
fn test(root: &Path, name: &str, outcome: &str, why: Option<String>) -> Value {
    let text = fs::read_to_string(root.join(name)).unwrap_or_default();
    let about: Vec<&str> = (text.lines())
        .map_while(|line| Some(line.strip_prefix('#')?.trim()))
        .collect();
    let about = Some(about.join(" ")).filter(|about| !about.is_empty());
    json!({ "file": name, "about": about, "outcome": outcome, "why": why })
}

/// How a test ended, and where and why when it did not pass.
fn ended(report: &Report) -> (&'static str, Option<String>) {
    let error = |reply: &orbe_session::Reply| reply.error.as_ref().map(|e| e.message.clone());
    let why = if let Some(line) = report.failure() {
        let said = match line.reply.check() {
            Some(check) => format!(
                "At {}: {}",
                orbe_session::time_text(line.reply.t_ps),
                check.actual.as_str()
            ),
            None => error(&line.reply).unwrap_or_default(),
        };
        Some(format!("Line {}: `{}`. {said}", line.number, line.text))
    } else if let Some(refused) = &report.refused {
        error(refused)
    } else if report.passed() {
        return ("passed", None);
    } else {
        let why = "Every line passed, and the build has a problem.";
        return ("problem", Some(why.to_string()));
    };
    (
        if report.stopped() {
            "stopped"
        } else {
            "failed"
        },
        why,
    )
}
