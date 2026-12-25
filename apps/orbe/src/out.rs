//! Where everything orbe prints leaves it. The crate's `print!`, `println!`, `eprint!` and
//! `eprintln!` are the macros in `main.rs`, which call these, so every command, a new one
//! too, prints text from a scene, a part file, a test file, a firmware's serial or a registry
//! with each control, format or separator character written as its escape. None of that text
//! can move the cursor, recolour the terminal or reorder a line.

use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Mutex;

use orbe_scene::{Found, Rank, Text};
use serde_json::Value;

use crate::log;

/// The most characters a command prints as text. Longer text goes to a file, and the command
/// prints its start, each warning and error in the rest, and the file's path.
pub(crate) const MOST: usize = 8_000;

/// How much of a long text prints before the path.
const HEAD: usize = 2_000;

/// The most characters of a warning or error that has no room to print whole.
const BRIEF: usize = 200;

/// A command's text, held until it ends, with the command's name for the file.
static HELD: Mutex<Option<(String, Text)>> = Mutex::new(None);

/// Holds the text `command` prints from now on, so [`flush`] can send a long one to a file.
/// A skill is not held, since an agent loads it whole on purpose, and JSON is not, since a
/// program reads it whole.
pub(crate) fn hold(command: &str) {
    if let Ok(mut held) = HELD.lock() {
        *held = Some((command.to_string(), Text::default()));
    }
}

/// Writes `text` to stdout or stderr, and to the log's answer.
fn put(to_stderr: bool, text: &str) {
    log::said(to_stderr, text);
    log::write(to_stderr, text);
}

/// Prints what [`hold`] kept. Text over [`MOST`] characters goes to a new file in the system's
/// temporary folder, and what [`cut`] keeps of it prints with the path. When that folder takes
/// no file, it prints with why, so the output stays under [`MOST`] all the same.
pub(crate) fn flush() {
    let Some((command, text)) = HELD.lock().ok().and_then(|mut held| held.take()) else {
        return;
    };
    let whole = text.as_str();
    let characters = whole.chars().count();
    log::said(false, whole);
    if characters <= MOST {
        log::write(false, whole);
        return;
    }
    let dir = std::env::temp_dir();
    let lines = whole.lines().count();
    let rest = match spill(&dir, &command, whole) {
        Ok(path) => format!(
            "All {lines} lines, {characters} characters, are in {}",
            path.display()
        ),
        Err(error) => format!(
            "All {lines} lines, {characters} characters, could not be written to {} ({error}); set TMPDIR to a folder orbe can write to keep them",
            dir.display()
        ),
    };
    log::write(false, &cut(&text, &rest));
}

/// The lines of `text` that fit in [`HEAD`] characters, how many more there are, the warnings
/// and errors in those, and `rest`, which says where they are.
fn cut(text: &Text, rest: &str) -> String {
    let whole = text.as_str();
    let mut end = 0;
    let mut characters = 0;
    for line in whole.split_inclusive('\n') {
        characters += line.chars().count();
        if characters > HEAD {
            break;
        }
        end += line.len();
    }
    let line_start = |at: usize| whole[..at].rfind('\n').map_or(0, |newline| newline + 1);
    // The start ends before a finding it holds only some of.
    let split = |found: &&Found| found.at.start < end && end < found.at.end;
    if let Some(found) = text.found().iter().find(split) {
        end = line_start(found.at.start);
    }
    let start = &whole[..end];
    let more = whole[end..].lines().count();
    // Each finding past the start, whole and in few words, with what its line says before it.
    let mut last = 0;
    let mut hidden: Vec<(&Found, String, String)> = Vec::new();
    for found in text.found().iter().filter(|found| found.at.start >= end) {
        let line = line_start(found.at.start);
        let from = if last > line { found.at.start } else { line };
        last = found.at.end;
        let full = format!("{}\n", &whole[from..last]);
        let lead = &whole[from..found.at.start];
        hidden.push((found, full, brief(&format!("{lead}{}", found.brief))));
    }
    if hidden.is_empty() {
        return format!("{start}... and {more} more lines. {rest}\n");
    }
    hidden.sort_by_key(|(found, ..)| found.rank);
    let size = |text: &str| text.chars().count();
    let holds = counted(hidden.iter().map(|(found, ..)| *found));
    let head = format!("{start}... and {more} more lines, with {holds} in them:\n");
    // The last 100 are for the line that counts what does not fit.
    let mut room = MOST.saturating_sub(size(&head) + size(rest) + 100);
    let mut shown: Vec<&str> = Vec::new();
    for (_, _, brief) in &hidden {
        let Some(left) = room.checked_sub(size(brief)) else {
            break;
        };
        room = left;
        shown.push(brief);
    }
    for (line, (_, full, _)) in shown.iter_mut().zip(&hidden) {
        let more = size(full).saturating_sub(size(line));
        if more <= room {
            room -= more;
            *line = full;
        }
    }
    let unsaid = &hidden[shown.len()..];
    let mut out = head + &shown.concat();
    if !unsaid.is_empty() {
        let unsaid = counted(unsaid.iter().map(|(found, ..)| *found));
        out.push_str(&format!("... and {unsaid} that do not fit here\n"));
    }
    format!("{out}{rest}\n")
}

/// The first line of `text`, at most [`BRIEF`] characters of it.
fn brief(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    match line.char_indices().nth(BRIEF) {
        Some((end, _)) => format!("{}...\n", &line[..end]),
        None => format!("{line}\n"),
    }
}

/// `1 error and 6 warnings`, by how many each of `found` says.
fn counted<'a>(found: impl Iterator<Item = &'a Found>) -> String {
    let (mut errors, mut warnings) = (0, 0);
    for found in found {
        if found.rank == Rank::Error {
            errors += found.count;
        } else {
            warnings += found.count;
        }
    }
    match (errors, warnings) {
        (0, _) => crate::counted(warnings, "warning"),
        (_, 0) => crate::counted(errors, "error"),
        _ => format!(
            "{} and {}",
            crate::counted(errors, "error"),
            crate::counted(warnings, "warning")
        ),
    }
}

/// Writes `text` to `orbe-<command>-<pid>.txt` in `dir`. It writes that name with a leading
/// dot and `.part` after it first, and renames it into place, so the path never names a file
/// half written. No other running orbe has this pid, so a partial file by that name is one a
/// killed run left. Only its owner reads what `log` prints.
fn spill(dir: &std::path::Path, command: &str, text: &str) -> std::io::Result<std::path::PathBuf> {
    let name = format!("orbe-{command}-{}.txt", std::process::id());
    let path = dir.join(&name);
    let partial = dir.join(format!(".{name}.part"));
    let _ = std::fs::remove_file(&partial);
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    open.mode(if command == "log" { 0o600 } else { 0o666 });
    let written = open
        .open(&partial)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&partial, &path));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&partial);
        return Err(error);
    }
    Ok(path)
}

/// `text` on standard output, each [`orbe_registry::is_control`] character but a newline and a
/// tab written as its escape, such as `\u{1b}`. While [`hold`] holds the output, it waits for
/// [`flush`].
pub(crate) fn stdout(plain: &str) {
    text(&plain.to_string().into());
}

/// [`stdout`] for text that knows its warnings and errors, which [`flush`] prints however long
/// the rest is.
pub(crate) fn text(text: &Text) {
    let shown = text.map(orbe_registry::shown);
    if let Ok(mut held) = HELD.lock()
        && let Some((_, kept)) = held.as_mut()
    {
        kept.push(&shown);
        return;
    }
    put(false, shown.as_str());
}

/// Writes the whole of `whole` to `file`, escaped as [`text`] prints it, and prints the path.
pub(crate) fn to_file(whole: &Text, file: &std::path::Path) -> std::process::ExitCode {
    let whole = whole.map(orbe_registry::shown);
    if let Err(error) = std::fs::write(file, whole.as_str()) {
        return crate::io_exit(
            &format!("cannot write `{}`: {error}", file.display()),
            false,
        );
    }
    let lines = crate::counted(whole.as_str().lines().count(), "line");
    println!("wrote {}, {lines}", file.display());
    std::process::ExitCode::SUCCESS
}

/// [`text`], and a newline after it.
pub(crate) fn line(line: &Text) {
    text(line);
    stdout("\n");
}

/// [`stdout`], on standard error.
pub(crate) fn stderr(text: &str) {
    put(true, &orbe_registry::shown(text));
}

/// `value` as one line of JSON. Each control, format or separator character in a string, by
/// [`orbe_registry::is_control`], is written as its `\u` escape, which a JSON reader reads back
/// as the same character, so the line drives no terminal it is printed on. serde_json leaves
/// DEL, the C1 controls and the format characters as they are.
pub(crate) fn json(value: &Value) {
    let text = serde_json::to_string(value).expect("a JSON value");
    let mut line = String::with_capacity(text.len() + 1);
    for c in text.chars() {
        if orbe_registry::is_control(c) {
            for unit in c.encode_utf16(&mut [0; 2]) {
                line.push_str(&format!("\\u{unit:04x}"));
            }
        } else {
            line.push(c);
        }
    }
    line.push('\n');
    put(false, &orbe_registry::shown(&line));
}

#[cfg(test)]
mod tests {
    use orbe_scene::{Rank, Text};

    use super::{BRIEF, HEAD, MOST, cut};

    const REST: &str = "All of it is in /tmp/x.txt";

    fn long(lines: usize) -> Text {
        let lines = (0..lines).map(|n| format!("line {n}\n"));
        lines.collect::<String>().into()
    }

    #[test]
    fn a_long_text_prints_its_start_and_the_rest_count() {
        let shown = cut(&long(500), REST);
        assert!(shown.starts_with("line 0\nline 1\n"));
        assert!(shown.chars().count() < HEAD + 100);
        assert!(shown.ends_with(" more lines. All of it is in /tmp/x.txt\n"));
    }

    /// A finding at the end of the start prints once and whole, not cut at the start's end.
    #[test]
    fn a_finding_the_start_would_cut_prints_whole() {
        let mut text = long(200);
        let plain = text.as_str().len();
        assert!(plain < HEAD);
        let warning = format!("warning[a] one\n{}", "  fix\n".repeat(100));
        text.push(&Text::finding(
            Rank::Margin,
            "warning[a] one",
            warning.trim_end(),
        ));
        text.push_str(&"\nmore".repeat(2_000));
        let shown = cut(&text, REST);
        let want = format!(
            "{}... and 2101 more lines, with 1 warning in them:\n{warning}{REST}\n",
            &text.as_str()[..plain]
        );
        assert_eq!(shown, want);
    }

    /// Findings too long for the limit: the most severe come first, each has its code and part
    /// or is in the count, and one on several copies of a part counts each.
    #[test]
    fn findings_past_the_limit_print_in_few_words_by_severity_and_the_rest_are_counted() {
        let mut text = long(500);
        let filler = "x".repeat(300);
        for n in 0..300 {
            let brief = format!("warning[a] r{n}.a");
            let whole = format!("{brief} {filler}");
            text.push_str("  by 1ms ");
            text.push(&Text::finding(Rank::Margin, brief, whole).said(2));
            text.push_str("\n");
        }
        text.push(&Text::finding(
            Rank::Error,
            "error[b]: it failed",
            "error[b]: it failed\n  hint",
        ));
        let shown = cut(&text, REST);
        assert!(shown.chars().count() <= MOST, "{shown}");
        let lines: Vec<&str> = shown.lines().collect();
        let head = lines
            .iter()
            .position(|line| line.ends_with(" more lines, with 1 error and 600 warnings in them:"))
            .unwrap();
        assert_eq!(lines[head + 1..][..2], ["error[b]: it failed", "  hint"]);
        let named = lines
            .iter()
            .filter(|line| line.contains("warning[a] r"))
            .count();
        assert!(named > 100, "{shown}");
        let left = format!("... and {} warnings that do not fit here", 600 - 2 * named);
        assert_eq!(lines[lines.len() - 2..], [left.as_str(), REST]);
        assert_eq!(
            lines[head + 3 + named - 1],
            format!("  by 1ms warning[a] r{}.a", named - 1)
        );
    }

    #[test]
    fn a_brief_that_is_long_itself_is_cut() {
        let mut text = long(2_000);
        let words = "w".repeat(MOST);
        text.push(&Text::finding(Rank::Error, words.as_str(), words.as_str()));
        let shown = cut(&text, REST);
        assert!(shown.contains(&format!("\n{}...\n", "w".repeat(BRIEF))));
    }

    /// The file holds the whole text, a second spill replaces it whole, and no partial file
    /// is left beside it.
    #[test]
    fn a_spill_writes_the_whole_text_and_leaves_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::spill(dir.path(), "nets", "first\n").unwrap();
        let path_again = super::spill(dir.path(), "nets", "second\n").unwrap();
        assert_eq!(path, path_again);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second\n");
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
    }

    #[test]
    fn a_folder_that_takes_no_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        assert!(super::spill(&missing, "nets", "text\n").is_err());
    }
}
