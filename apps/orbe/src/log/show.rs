//! What `orbe log` prints: the log as a timeline, one entry whole, and its switch.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;
use std::process::{Command, ExitCode};

use orbe_scene::shell_word;
use serde_json::{Value, json};

use super::{Folder, at_ms, is_running};
use crate::{count, counted, diff, io_exit, out, print_json, project_file, usage_exit};

/// The most characters a line of the timeline gives a command, and what it answered.
const MOST: usize = 120;

/// The most changed files the timeline names between two commands, and changed lines of one.
const FILES: usize = 6;
const LINES: usize = 4;

/// `orbe log`, with what it was given.
pub(crate) fn log(what: Option<&str>, json: bool) -> ExitCode {
    let cwd = std::env::current_dir().and_then(|dir| dir.canonicalize());
    let Some(folder) = cwd.ok().and_then(|cwd| Folder::of(&cwd)) else {
        return io_exit("cannot read the working folder", json);
    };
    if let Some(on @ ("on" | "off")) = what {
        return switch(&folder, on == "on", json);
    }
    if folder.own && folder.keeps() && folder.make().is_ok() {
        folder.take_waiting();
    }
    let rows = rows(&folder);
    let Some(what) = what.filter(|what| *what != "all") else {
        return timeline(&folder, &rows, what.is_some(), json);
    };
    match rows.iter().find(|row| row.number.to_string() == what) {
        Some(row) => whole(&folder, row, json),
        None => {
            let takes = "`orbe log` takes `on`, `off`, `all` or an entry's number";
            usage_exit(&format!("the log has no entry `{what}`. {takes}"), json)
        }
    }
}

fn switch(folder: &Folder, on: bool, json: bool) -> ExitCode {
    // Asked for by name, so a folder with no project yet is where it will be.
    let folder = Folder::of_project(&folder.home);
    let path = folder.dir.join("on");
    let done = match on {
        true if folder.is_on() => Ok(()),
        true => folder.turn_on(),
        false => fs::remove_file(&path).or_else(|error| match error.kind() {
            io::ErrorKind::NotFound => Ok(()),
            _ => Err(error),
        }),
    };
    if let Err(error) = done {
        return io_exit(&format!("cannot write {}: {error}", path.display()), json);
    }
    let (dir, keeps) = (folder.dir.display(), folder.keeps());
    if json {
        print_json(&json!({ "ok": true, "data": { "on": keeps, "folder": folder.dir } }));
    } else if on {
        println!("log on, in {dir}\n`orbe log` prints it, and `orbe log off` stops it");
    } else if keeps {
        println!("the log is still on, since ORBE_LOG is set. This project's own switch is off");
    } else {
        println!("log off; what orbe kept stays in {dir} until you delete that folder");
    }
    ExitCode::SUCCESS
}

/// The local time's offset from UTC, such as `-0600`, as `date` gives it. UTC without one.
fn offset() -> String {
    let date = Command::new("date").arg("+%z").output().ok();
    let text = date.and_then(|date| String::from_utf8(date.stdout).ok());
    let text = text.map(|text| text.trim().to_string());
    text.filter(|text| text.parse::<i64>().is_ok())
        .unwrap_or("+0000".into())
}

/// The day, and the time to the second, of `entry` at `offset`.
fn clock(entry: &Value, offset: &str) -> (String, String) {
    let hours = offset.parse::<i64>().unwrap_or(0);
    let zone = (hours / 100 * 60 + hours % 100) * 60;
    let s = i64::try_from(at_ms(entry) / 1000).unwrap_or(0) + zone;
    let (day, s) = (s.div_euclid(86_400), s.rem_euclid(86_400));
    let time = format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    (count::day_text(day), time)
}

fn took(entry: &Value) -> String {
    match entry["ms"].as_u64() {
        None => String::new(),
        Some(ms @ 0..1_000) => format!("{ms}ms"),
        Some(ms @ 1_000..60_000) => format!("{:.1}s", ms as f64 / 1e3),
        Some(ms) => format!("{}m{:02}s", ms / 60_000, ms / 1_000 % 60),
    }
}

fn short(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}...", text[..end].trim_end()),
        None => text.to_string(),
    }
}

/// What the command was typed as, in a shell's words, or what a person did on the page.
fn did(entry: &Value) -> String {
    if entry["kind"] == "page" {
        return format!("page: {}", deed(entry));
    }
    let words = entry["words"].as_array().into_iter().flatten();
    let words = words.filter_map(Value::as_str).map(shell_word);
    words.fold("orbe".into(), |line, word| format!("{line} {word}"))
}

/// How an entry ended, in a word: `ok`, `exit 1`, `refused`, `running` or `cut off`.
fn ended(entry: &Value) -> String {
    match entry["exit"].as_u64() {
        _ if entry["ms"].is_null() && is_running(entry) => "running".into(),
        _ if entry["ms"].is_null() => "cut off".into(),
        _ if !entry["error"].is_null() => "refused".into(),
        Some(0) | None => "ok".into(),
        Some(exit) => format!("exit {exit}"),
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
        let data = &json["data"];
        let verdicts = data["verdicts"].as_array().into_iter().flatten();
        let lines = verdicts.map(|verdict| &verdict["lines"][0]);
        let said = [&json["error"]["message"], &data["summary"]];
        let said = said.into_iter().chain(lines).filter_map(Value::as_str);
        return said.collect::<Vec<_>>().join("; ");
    }
    let lines: Vec<&str> = (answer.lines().map(str::trim))
        .filter(|line| !line.is_empty())
        .collect();
    let words = entry["words"].as_array().into_iter().flatten();
    let mut words = words.filter_map(Value::as_str);
    let command = words.find(|word| !word.starts_with('-')).unwrap_or("");
    let is_error = |line: &&&str| {
        ["error", "FAIL", "TIMEOUT"]
            .iter()
            .any(|head| line.starts_with(head))
            || line.contains("error[")
    };
    let is_verdict = |line: &&&str| {
        line.contains(" passed, ") || line.starts_with("Build ") || line.starts_with("not built ")
    };
    let mut said: Vec<&str> = Vec::new();
    if entry["exit"] != 0 {
        said.extend(lines.iter().find(is_error).or(lines.first()));
    }
    if command == "test" {
        said.extend(lines.iter().filter(is_verdict));
    }
    if !said.is_empty() {
        return said.join("; ");
    }
    let informs = "check lint open show step close draw render".split(' ');
    let line = match lines.as_slice() {
        [] => "",
        [.., last] if ["add", "update"].contains(&command) => last,
        [line] => line,
        [first, ..] if informs.clone().any(|name| name == command) => first,
        _ => return counted(lines.len(), "line"),
    };
    // The rest of a page's address is the key to its session.
    line.split("/#").next().unwrap_or_default().to_string()
}

/// What a person did on the page, in words.
fn deed(entry: &Value) -> String {
    let what = entry["ref"].as_str().unwrap_or_default();
    let mut text = match entry["did"].as_str().unwrap_or_default() {
        "press" => format!("pressed {what}"),
        "set" => {
            let moved = entry["moved"].as_object().into_iter().flatten();
            let moved = moved.map(|(name, moved)| match (&moved["from"], &moved["back"]) {
                (Value::Null, _) => format!("set {name} to {}", moved["to"]),
                (from, Value::Null) => format!("moved {name} from {from} to {}", moved["to"]),
                (from, _) => format!("moved {name} from {from} to {} and back", moved["to"]),
            });
            moved.collect::<Vec<_>>().join(" and ")
        }
        other => format!("pressed {other}"),
    };
    if let Some([from, to]) = entry["points"].as_array().map(Vec::as_slice) {
        let _ = write!(text, " at {from}");
        if entry["slid"] == true {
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

fn size(bytes: &Value) -> String {
    diff::size(usize::try_from(bytes.as_u64().unwrap_or(0)).unwrap_or(usize::MAX))
}

/// A file that changed from one command to the next, in few words, and each line of its diff.
struct Change {
    brief: String,
    lines: Vec<String>,
}

/// What a list says of each file, by its path.
type Files = BTreeMap<String, Value>;

/// What changed in the project's files. `orbe.jsonc` and the parts orbe wrote are left out, since
/// the command that wrote them tells.
fn changes(folder: &Folder, was: &Files, is: &Files) -> Vec<Change> {
    let text = |kept: &Value| folder.file(kept["kept"].as_str()?);
    let change = |name: &String| {
        let (mut lines, of_part) = (Vec::new(), name.starts_with("parts/"));
        let brief = match (was.get(name), is.get(name)) {
            _ if name == project_file::NAME => return None,
            (before, now) if before == now => return None,
            (None, _) | (_, None) if of_part => return None,
            (_, None) => format!("removed {name}"),
            (None, Some(now)) => format!("new {name}, {}", size(&now["bytes"])),
            (Some(before), Some(now)) => {
                if let (Some(old), Some(new)) = (text(before), text(now)) {
                    lines = diff::file(name, &old, &new, "").split_off(2);
                }
                let built = !now["hash"].is_null();
                let did = if built { "rebuilt" } else { "changed" };
                match brief(&lines) {
                    brief if brief.is_empty() => format!("{did} {name}, {}", size(&now["bytes"])),
                    brief => format!("{did} {name}: {brief}"),
                }
            }
        };
        Some(Change { brief, lines })
    };
    let names: BTreeSet<&String> = was.keys().chain(is.keys()).collect();
    names.into_iter().filter_map(change).collect()
}

/// The first changed lines of a diff, each in few words.
fn brief(lines: &[String]) -> String {
    let (mut said, mut gone) = (Vec::new(), VecDeque::new());
    for line in lines.iter().map(String::as_str).chain([" "]) {
        let (sign, text) = line.split_at_checked(1).unwrap_or((" ", ""));
        match (sign, text.trim()) {
            ("-" | "+", "") => {}
            ("-", old) => gone.push_back(old),
            ("+", new) => said.push(match gone.pop_front() {
                Some(old) => pair(old, new),
                None => format!("+ {}", short(new, 60)),
            }),
            _ => said.extend(gone.drain(..).map(|old| format!("- {}", short(old, 60)))),
        }
    }
    if let Some(more @ 1..) = said.len().checked_sub(LINES) {
        said.truncate(LINES);
        said.push(format!("{more} more"));
    }
    said.join("; ")
}

/// `old -> new`, each from shortly before where the two part.
fn pair(old: &str, new: &str) -> String {
    let same = old.chars().zip(new.chars()).take_while(|(a, b)| a == b);
    let from = same.count().saturating_sub(20);
    let part = |text: &str| {
        let rest: String = text.chars().skip(from).collect();
        let dots = if from > 0 { "..." } else { "" };
        format!("{dots}{}", short(&rest, 60))
    };
    format!("{} -> {}", part(old), part(new))
}

/// One entry, and what changed since the command before it.
struct Row {
    number: u64,
    entry: Value,
    changed: Vec<Change>,
}

/// The entries in the order they began.
fn rows(folder: &Folder) -> Vec<Row> {
    let read = |number| Some((number, folder.read(number)?));
    let mut entries: Vec<_> = folder.numbers().into_iter().filter_map(read).collect();
    entries.sort_by_key(|(number, entry)| (at_ms(entry), *number));
    let mut last: Option<(String, Files)> = None;
    let row = |(number, entry): (u64, Value)| {
        let mut changed = Vec::new();
        let known = last.as_ref().map(|(list, _)| list.as_str());
        if let Some(list) = entry["files"].as_str().filter(|list| Some(*list) != known) {
            let files = folder.list(list);
            if let Some((_, was)) = &last {
                changed = changes(folder, was, &files);
            }
            last = Some((list.to_string(), files));
        }
        Row {
            number,
            entry,
            changed,
        }
    };
    entries.into_iter().map(row).collect()
}

/// What `--json` says of each entry, whole or not.
fn told(row: &Row) -> Value {
    let entry = &row.entry;
    json!({
        "number": row.number,
        "kind": entry["kind"],
        "at_ms": entry["at_ms"],
        "ms": entry["ms"],
        "ended": ended(entry),
        "did": did(entry),
        "said": few_words(entry),
        "changed": row.changed.iter().map(|change| &change.brief).collect::<Vec<_>>(),
    })
}

/// The newest entries that fit in what a command prints, in the order they began, or `all`.
fn timeline(folder: &Folder, rows: &[Row], all: bool, json: bool) -> ExitCode {
    let offset = offset();
    let on = folder.keeps();
    let gone = rows.iter().map(|row| row.number).min().unwrap_or(1) - 1;
    let bytes = json!(folder.bytes());
    if json {
        let entries: Vec<Value> = rows.iter().map(told).collect();
        let data = json!({ "on": on, "folder": folder.dir, "bytes": bytes, "gone": gone, "entries": entries });
        print_json(&json!({ "ok": true, "data": data }));
        return ExitCode::SUCCESS;
    }
    let state = match on {
        false => "off",
        true if folder.is_on() => "on",
        true => "on by ORBE_LOG",
    };
    let Some(last) = rows.iter().map(|row| row.number).max() else {
        println!("log {state}, nothing kept yet");
        if !on {
            println!("`orbe log on` keeps one for this project, and ORBE_LOG=1 for every project");
        }
        return ExitCode::SUCCESS;
    };
    let (size, dir) = (size(&bytes), folder.dir.display());
    let first = gone + 1;
    let mut head = format!("log {state}, entries {first} to {last}, {size}, in {dir}\n");
    let whole = "`orbe log <number>` prints an entry whole";
    let _ = writeln!(head, "{whole}. Times are UTC{offset}");
    // Room for the line on the older ones too.
    let mut room = out::MOST.saturating_sub(head.chars().count() + 100);
    let mut shown = Vec::new();
    for row in rows.iter().rev() {
        let (day, text) = line(row, &offset);
        let long = text.chars().count() + day.len() + 1;
        if !all && long > room && !shown.is_empty() {
            break;
        }
        room = room.saturating_sub(long);
        shown.push((day, text));
    }
    if shown.len() < rows.len() {
        let older = rows.len() - shown.len();
        let rest = "`orbe log all` prints every one";
        let _ = writeln!(head, "{older} older ones are not here. {rest}");
    }
    print!("{head}");
    let mut last = String::new();
    for (day, text) in shown.into_iter().rev() {
        if day != last {
            println!("{day}");
            last = day;
        }
        print!("{text}");
    }
    ExitCode::SUCCESS
}

/// The day of `row`, and its line of the timeline below what changed before it.
fn line(row: &Row, offset: &str) -> (String, String) {
    let entry = &row.entry;
    let (day, time) = clock(entry, offset);
    let mut text = String::new();
    for change in row.changed.iter().take(FILES) {
        let _ = writeln!(text, "       {}", change.brief);
    }
    if let Some(more @ 1..) = row.changed.len().checked_sub(FILES) {
        let _ = writeln!(text, "       {more} more files changed");
    }
    let (number, long, ended) = (row.number, took(entry), ended(entry));
    let did = short(&did(entry), MOST);
    let _ = write!(text, "{number:>5}  {time}  {long:>6}  {ended:<7}  {did}");
    let said = few_words(entry);
    if !said.is_empty() {
        let _ = write!(text, "  | {}", short(&said, MOST));
    }
    text.push('\n');
    (day, text)
}

fn whole(folder: &Folder, row: &Row, json: bool) -> ExitCode {
    let (entry, offset) = (&row.entry, offset());
    let files = entry["files"].as_str().map(|list| folder.list(list));
    let files = files.unwrap_or_default();
    let kept_in = folder.dir.join("files");
    if json {
        let mut data = entry.clone();
        if let (Value::Object(data), Value::Object(told)) = (&mut data, told(row)) {
            data.extend(told);
        }
        data["files"] = json!(files);
        data["kept_in"] = json!(kept_in);
        let diffs = row.changed.iter().map(|change| json!(change.lines));
        data["diffs"] = diffs.collect();
        print_json(&json!({ "ok": true, "data": data }));
        return ExitCode::SUCCESS;
    }
    let (day, time) = clock(entry, &offset);
    let (number, long, ended) = (row.number, took(entry), ended(entry));
    println!("entry {number}, {day} {time} UTC{offset}, {long}, {ended}");
    for change in &row.changed {
        println!("{}", change.brief);
        change.lines.iter().for_each(|line| println!("  {line}"));
    }
    let cwd = entry["cwd"].as_str().map(Path::new);
    if let Some(cwd) = cwd.filter(|cwd| *cwd != folder.home) {
        println!("in {}", cwd.display());
    }
    println!("$ {}", did(entry));
    let answer = answer(entry);
    print!("{answer}");
    if !answer.is_empty() && !answer.ends_with('\n') {
        println!();
    }
    if !files.is_empty() {
        println!("kept in {}, as the command found them:", kept_in.display());
    }
    let pictures = entry["pictures"].as_array().into_iter().flatten();
    let pictures = pictures.map(|picture| (picture["file"].as_str().unwrap_or_default(), picture));
    let files = files.iter().map(|(name, file)| (name.as_str(), file));
    for (name, file) in files.chain(pictures) {
        match (file["kept"].as_str(), file["hash"].as_str()) {
            (Some(kept), _) => println!("  {name}  {kept}"),
            (_, Some(hash)) => println!("  {name}  only its hash, {hash}"),
            _ => println!("  {name}  only its size, {}", size(&file["bytes"])),
        }
    }
    ExitCode::SUCCESS
}
