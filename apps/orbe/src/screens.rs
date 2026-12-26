//! The changed and new screens of `orbe test`: the picture of each, and what `--accept` saves.

use std::collections::BTreeSet;
use std::io::{Error, Result};
use std::path::{Path, PathBuf};

use orbe_scene::{Files, Kind, project_path, shell_word};
use orbe_session::Against;
use orbe_session::test::{Located, Look, Report, screens};
use serde_json::{Value, json};

use crate::picture;
use crate::registry_client::Fail;
use crate::verdict::write_whole;

/// What `orbe test` says of a test that ended at a changed or a new screen.
pub(crate) struct Shown {
    /// `CHANGED` or `NEW`.
    pub(crate) word: &'static str,
    pub(crate) text: String,
    pub(crate) json: Value,
}

/// Draws the screen the test at `located` ended at, if it did, under a name not in `drawn`.
pub(crate) fn shown(
    located: &Located,
    report: &Report,
    drawn: &mut BTreeSet<PathBuf>,
) -> Option<Shown> {
    let change = report.change.as_ref()?;
    let (file, new, differ) = (&change.file, change.missing, change.differ());
    let of = change.now.iter().flatten().count();
    // The folder's own run leaves out a test below `tests/`.
    let place = match located.rel.parent() {
        Some(dir) if dir == Path::new("tests") => &located.root,
        _ => &located.file,
    };
    let place = shell_word(&place.display().to_string());
    let words = ["orbe test", &place, "--accept", &shell_word(file)];
    // An empty path is the working folder.
    let words: Vec<&str> = words.into_iter().filter(|word| *word != "''").collect();
    let accept = words.join(" ");
    let several = screens(&report.failure()?.text).len() > 1;
    let what = match (new, several) {
        (true, _) => format!("{file} is not saved yet"),
        (_, true) => format!("the screen is in none of the files, and {file} is the closest"),
        _ => format!("the screen is not the one in {file}"),
    };
    let dots = match differ {
        Some(1) => format!("1 of {of} dots differs. See old and new in"),
        Some(n) => format!("{n} of {of} dots differ. See old and new in"),
        None if new => "See it in".to_string(),
        None => "The file holds a screen of another size. See the new one in".to_string(),
    };
    let (picture, then, accept) = match picture::draw(&located.root, change, drawn) {
        Ok(path) => (
            path.display().to_string(),
            format!("If the new screen is right, run {accept}"),
            Some(accept),
        ),
        Err(error) => (
            format!("no picture, since .orbe/changed cannot be written: {error}"),
            "A new screen needs a look first, so fix that and run the test again".to_string(),
            None,
        ),
    };
    Some(Shown {
        word: if new { "NEW" } else { "CHANGED" },
        text: format!("{what}\n  {dots} {picture}\n  {then}"),
        json: json!({ "file": file, "new": new, "differ": differ, "dots": of, "picture": picture, "accept": accept }),
    })
}

/// The files `accept` names, each one an `expect` line of `tests` shows.
pub(crate) fn named(
    accept: &[String],
    tests: &[(Located, String)],
) -> std::result::Result<Vec<String>, Fail> {
    let lines = tests.iter().flat_map(|(_, text)| text.lines());
    let shown: BTreeSet<String> = lines.flat_map(screens).collect();
    let several = tests.iter().any(|(test, _)| test.root != tests[0].0.root);
    let one_spelling = |name: &String| project_path(name).unwrap_or_else(|| name.clone());
    let accept: Vec<String> = accept.iter().map(one_spelling).collect();
    let message = match accept.iter().find(|name| !shown.contains(*name)) {
        Some(name) => format!("no `expect` line of these tests shows {name}"),
        None if several && !accept.is_empty() => "`--accept` takes one project's tests".into(),
        None => return Ok(accept),
    };
    let some: Vec<String> = shown.into_iter().take(10).collect();
    Err(Fail {
        code: "usage",
        message,
        hint: format!("the screens they show: {}", some.join(", ")),
        exit: crate::USAGE,
    })
}

/// Saves the new screen of each of `names` in the project at `root`, and gives those it saved
/// and why any other one was not. One with no picture of this very change in `last`, those of the
/// run before, gets that instead.
/// When a test timed out, or two lines would give a file different screens, it saves none. Each
/// test that needs a screen it did not save fails.
pub(crate) fn save(
    names: &[String],
    root: &Path,
    reports: &mut [Report],
    last: &[Vec<u8>],
    drawn: &mut BTreeSet<PathBuf>,
) -> (Vec<String>, Vec<String>) {
    let late = (reports.iter()).find(|r| r.timed_out() && !names.is_empty());
    let mut refused = late.map(|report| format!("{} timed out", report.file.display()));
    let names = if refused.is_some() { &[] } else { names };
    let (mut new, mut why): (Vec<&Against>, _) = (Vec::new(), Vec::new());
    for name in names {
        let all = reports.iter().map(|report| (report, &report.looks));
        let all = all.flat_map(|(report, looks)| looks.iter().map(move |look| (report, look)));
        let looks: Vec<_> = all.filter(|(_, look)| look.screen.file == *name).collect();
        let at = |(r, look): &(&Report, &Look)| format!("{}:{}", r.file.display(), look.line);
        let other = |(_, look): &&(_, &Look)| look.screen.now != looks[0].1.screen.now;
        if looks.is_empty() {
            why.push(format!("No line compared a screen with {name}"));
        } else if let Some(other) = looks.iter().find(other) {
            refused.get_or_insert(format!(
                "{name} is one screen at {} and another at {}, so give each its own file",
                at(&looks[0]),
                at(other)
            ));
        } else if let Some((_, look)) = looks.iter().find(|(_, look)| look.accepted) {
            if !new.iter().any(|change| change.file == *name) {
                new.push(&look.screen);
            }
        } else {
            why.push(format!("No line found {name} changed"));
        }
    }
    let mut saved = Vec::new();
    for change in new.into_iter().filter(|_| refused.is_none()) {
        let name = &change.file;
        if !last.contains(&picture::png(change)) {
            let look = match picture::draw(root, change, drawn) {
                Ok(path) => format!(
                    "Look at {}, and if it is right, run this again",
                    path.display()
                ),
                Err(error) => format!("Its picture cannot be written: {error}"),
            };
            why.push(format!(
                "{name} has not been shown yet, or has changed since. {look}"
            ));
            continue;
        }
        match write(root, name, &change.bytes()) {
            Ok(()) => saved.push(name.clone()),
            Err(error) => why.push(format!("{name} cannot be written: {error}")),
        }
    }
    why.extend(refused.map(|refused| format!("No new screen accepted: {refused}")));
    reports.iter_mut().for_each(|r| r.not_accepted(&saved));
    (saved, why)
}

/// Writes `file` in a folder of the project at `root`, never through a link out of it.
fn write(root: &Path, file: &str, bytes: &[u8]) -> Result<()> {
    let path = root.join(file);
    let folder = path.parent().unwrap_or(root);
    match Files::disk().reach_inside(folder, root) {
        Ok(Some((Kind::Dir, real))) => {
            write_whole(&real.join(path.file_name().unwrap_or_default()), bytes)
        }
        _ => Err(Error::other("its folder is not in the project")),
    }
}
