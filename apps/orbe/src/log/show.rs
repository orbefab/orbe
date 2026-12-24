//! What `orbe log` prints: the log as a timeline, one entry whole, and its switch.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};

use orbe_scene::{Rank, Text, shell_word};
use orbe_session::EXIT_USAGE as USAGE;
use serde_json::{Value, json};

use super::{Folder, Kept, at_ms, create, everywhere, is_on, is_running};
use crate::{count, diff, print_json};

/// The most characters a line of the timeline gives a command, and what it answered.
const COMMAND: usize = 100;
const SAID: usize = 160;

/// The most changed files the timeline names between two commands.
const CHANGES: usize = 6;

fn here() -> Option<Folder> {
    let cwd = std::env::current_dir().and_then(|dir| dir.canonicalize());
    Folder::of(&cwd.ok()?)
}

fn fail(code: &str, message: &str, hint: &str, exit: u8, json: bool) -> ExitCode {
    if json {
        let error = json!({ "code": code, "message": message, "hint": hint });
        print_json(&json!({ "ok": false, "error": error }));
    } else {
        eprintln!("error[{code}]: {message}\n  hint: {hint}");
    }
    ExitCode::from(exit)
}

/// `orbe log on` and `orbe log off`.
pub(crate) fn switch(on: bool, json: bool) -> ExitCode {
    let Some(folder) = here().map(|folder| match folder.own {
        true => folder,
        // Asked for by name, so this folder is where the project will be.
        false => Folder::of_project(folder.home),
    }) else {
        let hint = "run it in the project's folder";
        return fail(
            "io_error",
            "cannot read the working folder",
            hint,
            crate::IO,
            json,
        );
    };
    let path = folder.dir.join("on");
    let was = is_on(&folder.home);
    let done = if on {
        folder.make().and_then(|()| {
            folder.take_waiting();
            if !was {
                let _ = fs::remove_file(&path);
                create(&path, b"")?;
            }
            Ok(())
        })
    } else {
        fs::remove_file(&path).or_else(|error| match error.kind() {
            std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(error),
        })
    };
    if let Err(error) = done {
        let message = format!("cannot write {}: {error}", path.display());
        let hint = "make the project's folder writable";
        return fail("io_error", &message, hint, crate::IO, json);
    }
    if !on && everywhere() {
        let message = "the log is still on, since ORBE_LOG is set in the environment";
        let hint =
            "unset ORBE_LOG, or run a command with ORBE_LOG=0; this project's own switch is off";
        return fail("still_on", message, hint, crate::FAILED, json);
    }
    let dir = folder.dir.display();
    if json {
        let data = json!({ "on": on, "folder": folder.dir });
        print_json(&json!({ "ok": true, "data": data }));
    } else if on {
        println!(
            "log on, in {dir}\norbe keeps each command with its answer, what a person does on the page, and the scene and the sketch as they were. `orbe log` prints it, and `orbe log off` stops it"
        );
    } else if !folder.dir.is_dir() {
        println!("log off; orbe kept nothing here");
    } else {
        println!("log off; what orbe kept is still in {dir}");
    }
    ExitCode::SUCCESS
}

/// The local time's offset from UTC, in minutes, as `date` gives it. UTC without one.
fn offset() -> i64 {
    let date = Command::new("date").arg("+%z").output();
    let text = date.map_or(String::new(), |out| {
        String::from_utf8_lossy(&out.stdout).into()
    });
    let number = text.trim().parse::<i64>().unwrap_or(0);
    number / 100 * 60 + number % 100
}

/// The day, and the time to the second, of `at_ms` at `offset`.
fn clock(at_ms: u64, offset: i64) -> (String, String) {
    let s = i64::try_from(at_ms / 1000).unwrap_or(0) + offset * 60;
    let (day, s) = (s.div_euclid(86_400), s.rem_euclid(86_400));
    let time = format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    (count::day_text(day), time)
}

fn zone(offset: i64) -> String {
    let sign = if offset < 0 { '-' } else { '+' };
    format!("UTC{sign}{:02}:{:02}", offset.abs() / 60, offset.abs() % 60)
}

/// `at_ms` as RFC 3339 writes it.
fn stamp(at_ms: u64, offset: i64) -> String {
    let (day, time) = clock(at_ms, offset);
    let zone = zone(offset);
    format!("{day}T{time}.{:03}{}", at_ms % 1000, &zone[3..])
}

fn took(ms: u64) -> String {
    match ms {
        0..1_000 => format!("{ms}ms"),
        1_000..60_000 => format!("{:.1}s", ms as f64 / 1e3),
        _ => format!("{}m{:02}s", ms / 60_000, ms / 1_000 % 60),
    }
}

fn short(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}...", text[..end].trim_end()),
        None => text.to_string(),
    }
}

/// The command as a shell takes it.
fn typed(entry: &Value) -> String {
    let words = entry["words"].as_array().into_iter().flatten();
    let words = words.filter_map(Value::as_str).map(shell_word);
    ["orbe".to_string()]
        .into_iter()
        .chain(words)
        .collect::<Vec<_>>()
        .join(" ")
}

/// How an entry ended, in a word: `ok`, `exit 1`, `running` or `cut off`.
fn ended(entry: &Value) -> String {
    match (entry["exit"].as_u64(), entry["ms"].is_null()) {
        (_, true) if is_running(entry) => "running".into(),
        (_, true) => "cut off".into(),
        (Some(0) | None, _) if entry["error"].is_null() => "ok".into(),
        (Some(exit), _) => format!("exit {exit}"),
        (None, _) => "refused".into(),
    }
}

/// The answer's texts of both streams, in the order they came.
fn answer(entry: &Value) -> String {
    let said = entry["answer"].as_array().into_iter().flatten();
    said.filter_map(|said| said["stdout"].as_str().or(said["stderr"].as_str()))
        .collect()
}

/// The few words of a command's answer that matter: its first error, what the tests and the
/// build verdict say, or else its one line. Of a longer text that only informs, how long it is.
fn few_words(entry: &Value) -> String {
    let answer = answer(entry);
    if let Ok(json) = serde_json::from_str::<Value>(&answer) {
        return few_of_json(&json);
    }
    let lines: Vec<&str> = (answer.lines().map(str::trim))
        .filter(|line| !line.is_empty())
        .collect();
    let mut said: Vec<&str> = Vec::new();
    if entry["exit"].as_u64() != Some(0) {
        let words = ["error", "FAIL", "TIMEOUT"];
        let is_error =
            |line: &&&str| words.iter().any(|w| line.starts_with(w)) || line.contains("error[");
        said.extend(lines.iter().find(is_error).or(lines.first()));
    }
    let command = entry["words"].as_array().into_iter().flatten();
    let mut command = command.filter_map(Value::as_str);
    let command = command
        .find(|word| !word.starts_with('-'))
        .unwrap_or_default();
    if command == "test" {
        said.extend(lines.iter().filter(|line| {
            let heads = ["Build ", "not built "];
            line.contains(" passed, ") || heads.iter().any(|head| line.starts_with(head))
        }));
    }
    if !said.is_empty() {
        return said.join("; ");
    }
    let line = match (command, lines.as_slice()) {
        // The rest of a viewer's address is the key to its session.
        ("show", _) => lines.first().and_then(|line| line.split("/#").next()),
        (_, [line]) => Some(*line),
        ("check" | "lint" | "open" | "step" | "close" | "draw" | "render", [first, ..]) => {
            Some(*first)
        }
        ("add" | "update", [.., last]) => Some(*last),
        (_, []) => None,
        _ => return format!("{} lines", lines.len()),
    };
    line.unwrap_or_default().to_string()
}

/// [`few_words`] of an answer in JSON.
fn few_of_json(json: &Value) -> String {
    let data = &json["data"];
    let mut said: Vec<String> = Vec::new();
    let text = |value: &Value| value.as_str().map(String::from);
    said.extend(text(&json["error"]["message"]));
    if let (Some(passed), Some(failed)) = (data["passed"].as_u64(), data["failed"].as_u64()) {
        said.push(format!("{passed} passed, {failed} failed"));
    }
    let verdicts = data["verdicts"].as_array().into_iter().flatten();
    said.extend(verdicts.filter_map(|verdict| text(&verdict["lines"][0])));
    said.extend(text(&data["summary"]));
    said.join("; ")
}

/// What a person did on the page, in words.
fn deed(entry: &Value) -> String {
    let what = entry["ref"].as_str().unwrap_or_default();
    let mut text = match entry["did"].as_str().unwrap_or_default() {
        "press" => format!("pressed {what}"),
        "set" => {
            let moved = entry["moved"].as_object().into_iter().flatten();
            let moved = moved.map(|(path, moved)| {
                let (from, to) = (&moved["from"], &moved["to"]);
                let past = |key: &str| {
                    let end = &moved[key];
                    let within = [from, to].map(Value::as_f64);
                    let past = !end.is_null() && !within.contains(&end.as_f64());
                    past.then(|| end.to_string())
                };
                let ends: Vec<String> = ["least", "most"].into_iter().filter_map(past).collect();
                match ends.join(" and ") {
                    ends if ends.is_empty() => format!("moved @{path} from {from} to {to}"),
                    ends if from == to => format!("moved @{path} from {from} to {ends} and back"),
                    ends => format!("moved @{path} from {from} by way of {ends} to {to}"),
                }
            });
            let moved = moved.collect::<Vec<_>>().join(", ");
            if moved.is_empty() {
                format!("moved {what}")
            } else {
                moved
            }
        }
        other => format!("pressed {other}"),
    };
    if let Some([from, to]) = entry["points"].as_array().map(Vec::as_slice) {
        let _ = write!(text, " at {from}");
        if from != to {
            let _ = write!(text, " and slid to {to}");
        }
    }
    let at = |n: usize| entry["t_ms"][n].as_u64().unwrap_or(0) as f64 / 1e3;
    let _ = write!(text, ", t={}s", at(0));
    if at(0) != at(1) {
        let _ = write!(text, " to {}s", at(1));
    }
    if let Some(error) = entry["error"].as_str() {
        let _ = write!(text, ": {error}");
    }
    text
}

/// What changed in the project's files from one command to the next, a line for each file.
fn changes(
    folder: &Folder,
    was: &BTreeMap<String, Kept>,
    is: &BTreeMap<String, Kept>,
) -> Vec<String> {
    let mut lines = Vec::new();
    for (name, now) in is {
        match was.get(name) {
            None => lines.push(format!("new {name}, {}", size(now.bytes))),
            Some(before) if before != now => lines.push(change(folder, name, before, now)),
            Some(_) => {}
        }
    }
    let gone = was.keys().filter(|name| !is.contains_key(*name));
    lines.extend(gone.map(|name| format!("removed {name}")));
    lines
}

fn size(bytes: u64) -> String {
    diff::size(usize::try_from(bytes).unwrap_or(usize::MAX))
}

/// What a diff says of one changed file.
fn change(folder: &Folder, name: &str, before: &Kept, now: &Kept) -> String {
    let lines = diff_of(folder, name, before, now);
    let of = |sign: char| -> Vec<&str> {
        let lines = lines.iter().filter(|line| line.starts_with(sign));
        lines
            .map(|line| line[1..].trim())
            .filter(|line| !line.is_empty())
            .collect()
    };
    let (gone, added) = (of('-'), of('+'));
    match (gone.as_slice(), added.as_slice()) {
        ([], []) => format!(
            "changed {name}, {} to {}",
            size(before.bytes),
            size(now.bytes)
        ),
        ([old], [new]) => format!("changed {name}: {} -> {}", short(old, 70), short(new, 70)),
        ([], [new]) => format!("changed {name}: + {}", short(new, 100)),
        ([old], []) => format!("changed {name}: - {}", short(old, 100)),
        (gone, added) => {
            let first = added
                .first()
                .map(|line| format!(", first {}", short(line, 70)));
            let first = first.unwrap_or_default();
            format!(
                "changed {name}: +{} -{} lines{first}",
                added.len(),
                gone.len()
            )
        }
    }
}

/// The lines of a diff, without its head.
fn diff_of(folder: &Folder, name: &str, before: &Kept, now: &Kept) -> Vec<String> {
    let text = |kept: &Kept| kept.name.as_ref().and_then(|name| folder.file(name));
    match (text(before), text(now)) {
        (Some(old), Some(new)) => {
            let lines = diff::file(name, &old, &new, "");
            lines.into_iter().skip(2).collect()
        }
        _ => Vec::new(),
    }
}

/// One entry, and what changed since the command before it.
struct Row {
    number: u64,
    entry: Value,
    changed: Vec<String>,
}

/// The entries in the order they began.
fn rows(folder: &Folder) -> Vec<Row> {
    let mut rows: Vec<Row> = (folder.numbers().into_iter())
        .filter_map(|number| {
            Some(Row {
                number,
                entry: folder.read(number)?,
                changed: Vec::new(),
            })
        })
        .collect();
    rows.sort_by_key(|row| (at_ms(&row.entry), row.number));
    let mut last: Option<(String, BTreeMap<String, Kept>)> = None;
    for row in &mut rows {
        let Some(list) = row.entry["files"].as_str() else {
            continue;
        };
        if last.as_ref().is_some_and(|(last, _)| last == list) {
            continue;
        }
        let files = folder.list(list);
        if let Some((_, was)) = &last {
            row.changed = changes(folder, was, &files);
        }
        last = Some((list.to_string(), files));
    }
    rows
}

/// The bytes of the log.
fn bytes(folder: &Folder) -> u64 {
    let dirs = [folder.dir.join("entries"), folder.dir.join("files")];
    let files = dirs
        .iter()
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flatten()
        .flatten();
    files
        .filter_map(|file| Some(file.metadata().ok()?.len()))
        .sum()
}

/// `orbe log`, and `orbe log <number>`.
pub(crate) fn log(number: Option<u64>, json: bool) -> ExitCode {
    let Some(folder) = here() else {
        let hint = "run it in the project's folder";
        return fail(
            "io_error",
            "cannot read the working folder",
            hint,
            crate::IO,
            json,
        );
    };
    if folder.dir.is_dir() {
        folder.take_waiting();
    }
    let rows = rows(&folder);
    let offset = offset();
    match number {
        None => timeline(&folder, &rows, offset, json),
        Some(number) => match rows.iter().find(|row| row.number == number) {
            Some(row) => whole(&folder, row, offset, json),
            None => {
                let message = format!("the log has no entry {number}");
                let hint = "`orbe log` lists the entries with their numbers";
                fail("usage", &message, hint, USAGE, json)
            }
        },
    }
}

fn timeline(folder: &Folder, rows: &[Row], offset: i64, json: bool) -> ExitCode {
    let on = folder.keeps(everywhere());
    let first = rows.iter().map(|row| row.number).min().unwrap_or(1);
    let bytes = bytes(folder);
    if json {
        let entries: Vec<Value> = (rows.iter())
            .map(|row| {
                let entry = &row.entry;
                let page = entry["kind"] == "page";
                json!({
                    "number": row.number,
                    "kind": entry["kind"],
                    "at": stamp(at_ms(entry), offset),
                    "ms": entry["ms"],
                    "ended": ended(entry),
                    "exit": entry["exit"],
                    "did": if page { deed(entry) } else { typed(entry) },
                    "said": if page { String::new() } else { few_words(entry) },
                    "changed": row.changed,
                })
            })
            .collect();
        let data = json!({
            "on": on,
            "folder": folder.dir,
            "bytes": bytes,
            "gone": first - 1,
            "entries": entries,
        });
        print_json(&json!({ "ok": true, "data": data }));
        return ExitCode::SUCCESS;
    }
    let state = match (on, is_on(&folder.home)) {
        (false, _) => "off",
        (true, true) => "on",
        (true, false) => "on by ORBE_LOG",
    };
    let count = match rows.len() {
        1 => "1 entry".into(),
        n => format!("{n} entries"),
    };
    if folder.dir.is_dir() {
        println!(
            "log {state}, {count}, {}, in {}",
            size(bytes),
            folder.dir.display()
        );
    } else {
        println!("log {state}, nothing kept yet");
    }
    if rows.is_empty() {
        if !on {
            println!("`orbe log on` keeps one for this project, and ORBE_LOG=1 for every project");
        }
        return ExitCode::SUCCESS;
    }
    println!(
        "`orbe log <number>` prints an entry whole. Times are {}",
        zone(offset)
    );
    if first > 1 {
        println!(
            "entries 1 to {} are gone, since the log keeps the newest",
            first - 1
        );
    }
    let mut last_day = String::new();
    for row in rows {
        let (day, time) = clock(at_ms(&row.entry), offset);
        if day != last_day {
            println!("{day}");
            last_day = day;
        }
        for line in row.changed.iter().take(CHANGES) {
            println!("                 {line}");
        }
        if row.changed.len() > CHANGES {
            println!(
                "                 and {} more files changed",
                row.changed.len() - CHANGES
            );
        }
        crate::out::line(&line(row, &time));
    }
    ExitCode::SUCCESS
}

/// The timeline's line of `row`. One that failed prints however long the log is.
fn line(row: &Row, time: &str) -> Text {
    let entry = &row.entry;
    let long = entry["ms"].as_u64().map(took).unwrap_or_default();
    let ended = ended(entry);
    let lead = format!("{:>5}  {time}  {long:>6}  {ended:<7}  ", row.number);
    if entry["kind"] == "page" {
        return format!("{lead}page: {}", deed(entry)).into();
    }
    let mut text = format!("{lead}{}", short(&typed(entry), COMMAND));
    let said = few_words(entry);
    if !said.is_empty() {
        let _ = write!(text, "  | {}", short(&said, SAID));
    }
    match ended.as_str() {
        "ok" | "running" => text.into(),
        _ => Text::finding(Rank::Error, text.clone(), text),
    }
}

fn whole(folder: &Folder, row: &Row, offset: i64, json: bool) -> ExitCode {
    let entry = &row.entry;
    let path = |name: &str| folder.dir.join("files").join(name).display().to_string();
    let files = entry["files"].as_str().map(|list| folder.list(list));
    let files = files.unwrap_or_default();
    if json {
        let mut data = entry.clone();
        data["number"] = json!(row.number);
        data["at"] = json!(stamp(at_ms(entry), offset));
        data["ended"] = json!(ended(entry));
        data["changed"] = json!(row.changed);
        let files = files.iter().map(|(name, kept)| {
            let kept_in = kept.name.as_deref().map(path);
            json!({ "file": name, "bytes": kept.bytes, "hash": kept.hash, "kept": kept_in })
        });
        data["files"] = files.collect();
        let pictures = data.get_mut("pictures").and_then(Value::as_array_mut);
        for picture in pictures.into_iter().flatten() {
            picture["kept"] = json!(path(picture["kept"].as_str().unwrap_or_default()));
        }
        print_json(&json!({ "ok": true, "data": data }));
        return ExitCode::SUCCESS;
    }
    let (day, time) = clock(at_ms(entry), offset);
    let long = entry["ms"].as_u64().map(|ms| format!(", {}", took(ms)));
    let long = long.unwrap_or_default();
    println!(
        "entry {}, {day} {time} {}{long}, {}",
        row.number,
        zone(offset),
        ended(entry)
    );
    for line in &row.changed {
        println!("{line}");
    }
    if entry["kind"] == "page" {
        println!("page: {}", deed(entry));
        return ExitCode::SUCCESS;
    }
    let cwd = entry["cwd"].as_str().unwrap_or_default();
    if Path::new(cwd) != folder.home {
        println!("in {cwd}");
    }
    println!("$ {}", typed(entry));
    let answer = answer(entry);
    print!("{answer}");
    if !answer.is_empty() && !answer.ends_with('\n') {
        println!();
    }
    let pictures = entry["pictures"].as_array().into_iter().flatten();
    for picture in pictures {
        let kept = path(picture["kept"].as_str().unwrap_or_default());
        println!(
            "picture {}, kept as {kept}",
            picture["file"].as_str().unwrap_or_default()
        );
    }
    if files.is_empty() {
        return ExitCode::SUCCESS;
    }
    println!(
        "the project's files as it found them, in {}:",
        folder.dir.join("files").display()
    );
    let own = |name: &str| !name.starts_with("parts/");
    for (name, kept) in files.iter().filter(|(name, _)| own(name)) {
        match (&kept.name, &kept.hash) {
            (Some(kept), _) => println!("  {name}  {kept}"),
            (None, Some(hash)) => {
                println!("  {name}  not kept, {}, sha256 {hash}...", size(kept.bytes))
            }
            (None, None) => println!("  {name}  not kept, {}", size(kept.bytes)),
        }
    }
    let parts = files.keys().filter(|name| !own(name)).count();
    if parts > 0 {
        println!(
            "  and {} in parts/, which --json lists",
            crate::counted(parts, "file")
        );
    }
    ExitCode::SUCCESS
}
