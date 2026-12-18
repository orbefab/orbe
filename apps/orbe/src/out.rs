//! Where everything orbe prints leaves it. The crate's `print!`, `println!`, `eprint!` and
//! `eprintln!` are the macros in `main.rs`, which call these, so every command, a new one
//! too, prints text from a scene, a part file, a test file, a firmware's serial or a registry
//! with each control, format or separator character written as its escape. None of that text
//! can move the cursor, recolour the terminal or reorder a line.

use std::io::Write;
use std::sync::Mutex;

use serde_json::Value;

/// The most characters a command prints as text. Longer text goes to a file, and the command
/// prints its start and the file's path.
pub(crate) const MOST: usize = 8_000;

/// How much of a long text prints before the path.
const HEAD: usize = 2_000;

/// A command's text, held until it ends, with the command's name for the file.
static HELD: Mutex<Option<(String, String)>> = Mutex::new(None);

/// Holds the text `command` prints from now on, so [`flush`] can send a long one to a file.
/// A skill is not held, since an agent loads it whole on purpose, and JSON is not, since a
/// program reads it whole.
pub(crate) fn hold(command: &str) {
    if let Ok(mut held) = HELD.lock() {
        *held = Some((command.to_string(), String::new()));
    }
}

/// Prints what [`hold`] kept. Text over [`MOST`] characters goes to a new file in the system's
/// temporary folder, and its first lines print with the path. When that folder takes no file,
/// the first lines print with why, so the output stays under [`MOST`] all the same.
pub(crate) fn flush() {
    let Some((command, text)) = HELD.lock().ok().and_then(|mut held| held.take()) else {
        return;
    };
    if text.chars().count() <= MOST {
        std::print!("{text}");
        return;
    }
    let dir = std::env::temp_dir();
    let lines = text.lines().count();
    let characters = text.chars().count();
    let rest = match spill(&dir, &command, &text) {
        Ok(path) => format!(
            "All {lines} lines, {characters} characters, are in {}",
            path.display()
        ),
        Err(error) => format!(
            "All {lines} lines, {characters} characters, could not be written to {} ({error}); set TMPDIR to a folder orbe can write to keep them",
            dir.display()
        ),
    };
    std::print!("{}", head(&text, &rest));
}

/// The lines of `text` that fit in [`HEAD`] characters, then how many more there are and
/// `rest`, which says where they are.
fn head(text: &str, rest: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut shown = String::new();
    let mut count = 0;
    for line in &lines {
        if shown.chars().count() + line.chars().count() + 1 > HEAD {
            break;
        }
        shown.push_str(line);
        shown.push('\n');
        count += 1;
    }
    let more = lines.len() - count;
    format!("{shown}... and {more} more lines. {rest}\n")
}

/// Writes `text` to `orbe-<command>-<pid>.txt` in `dir`. It writes that name with a leading
/// dot and `.part` after it first, and renames it into place, so the path never names a file
/// half written. No other running orbe has this pid, so a partial file by that name is one a
/// killed run left.
fn spill(dir: &std::path::Path, command: &str, text: &str) -> std::io::Result<std::path::PathBuf> {
    let name = format!("orbe-{command}-{}.txt", std::process::id());
    let path = dir.join(&name);
    let partial = dir.join(format!(".{name}.part"));
    let _ = std::fs::remove_file(&partial);
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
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
pub(crate) fn stdout(text: &str) {
    let shown = orbe_registry::shown(text);
    if let Ok(mut held) = HELD.lock()
        && let Some((_, kept)) = held.as_mut()
    {
        kept.push_str(&shown);
        return;
    }
    std::print!("{shown}");
}

/// [`stdout`], on standard error.
pub(crate) fn stderr(text: &str) {
    std::eprint!("{}", orbe_registry::shown(text));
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
    std::print!("{}", orbe_registry::shown(&line));
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_long_text_prints_its_start_and_the_rest_count() {
        let text: String = (0..500).map(|n| format!("line {n}\n")).collect();
        let shown = super::head(&text, "All of it is in /tmp/x.txt");
        assert!(shown.starts_with("line 0\nline 1\n"));
        assert!(shown.chars().count() < super::HEAD + 100);
        assert!(shown.ends_with("more lines. All of it is in /tmp/x.txt\n"));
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
