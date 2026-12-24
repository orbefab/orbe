//! The anonymous count orbe adds to the requests it already makes to the official registry,
//! `https://orbefab.com/orbe/r/`. Nothing here opens a connection of its own.
//!
//! Each request there carries `X-Orbe-Env`, such as `os=linux arch=x86_64 cmd=add ci=0
//! agent=none`. Every value comes from a closed list. CI is told from the presence of a CI
//! variable, never its value, and the agent from `AI_AGENT` or a vendor's variable, matched
//! against known names, so no text from the machine is ever sent.
//!
//! The index request also carries `X-Orbe-Count`, at most once per calendar week (UTC, from
//! Monday), and never in CI. Its value is how long ago this install first reached the
//! registry, in the buckets Fedora's DNF counts its machines in. It is 1 in the first week, 2
//! in weeks 2 to 4, 3 in weeks 5 to 24 and 4 after that. The two dates it needs, the first run
//! and the last week counted, are kept in one file in orbe's config folder and never sent. An
//! empty `count.lock` beside it lets one orbe at a time read and write that file, so two
//! commands run at once count the week once. The run that starts that file prints one line on
//! stderr saying so, once.
//!
//! `DO_NOT_TRACK` or `ORBE_NO_COUNT`, set to anything but empty or `0`, and `ORBE_REGISTRY`
//! turn all of it off. Then no header is added, the file is not read or written, and the
//! request is what it was before the count. A file that cannot be read or written only means
//! no count header, and the command goes on as before.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// The official registry. A request anywhere else carries nothing.
const OFFICIAL: &str = "https://orbefab.com/orbe/r/";
const OFFICIAL_INDEX: &str = "https://orbefab.com/orbe/r/index.json";
/// One line, with the page that lists every value sent and how to turn the count off.
const NOTICE: &str = "note: orbe counts installs anonymously, with no ID and no IP. \
                      DO_NOT_TRACK=1 or ORBE_NO_COUNT=1 turns it off. \
                      https://orbefab.com/orbe/#privacy";

/// Any of these, set at all, means the command runs in CI. Their values are never read.
const CI_VARS: [&str; 7] = [
    "CI",
    "GITHUB_ACTIONS",
    "TF_BUILD",
    "BUILD_ID",
    "BUILD_BUILDID",
    "TEAMCITY_VERSION",
    "CODEBUILD_BUILD_ID",
];

/// `AI_AGENT` slugs, cut before `_` or `@` and lowercased, and the agent each names.
const AI_AGENT_NAMES: [(&str, &str); 15] = [
    ("claude", "claude"),
    ("claude-code", "claude"),
    ("claudecode", "claude"),
    ("codex", "codex"),
    ("codex-cli", "codex"),
    ("gemini", "gemini"),
    ("gemini-cli", "gemini"),
    ("cursor", "cursor"),
    ("cursor-agent", "cursor"),
    ("cursor-cli", "cursor"),
    ("copilot", "copilot"),
    ("copilot-cli", "copilot"),
    ("github-copilot", "copilot"),
    ("github-copilot-cli", "copilot"),
    ("opencode", "opencode"),
];

/// Variables an agent sets in the commands it runs, in the order they are read.
const VENDOR_VARS: [(&str, &str); 8] = [
    ("CLAUDECODE", "claude"),
    ("CLAUDE_CODE_ENTRYPOINT", "claude"),
    ("CODEX_SANDBOX", "codex"),
    ("CODEX_THREAD_ID", "codex"),
    ("GEMINI_CLI", "gemini"),
    ("CURSOR_AGENT", "cursor"),
    ("COPILOT_CLI", "copilot"),
    ("OPENCODE", "opencode"),
];

/// The commands that reach the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cmd {
    Add = 1,
    Search = 2,
    Part = 3,
    Blocks = 4,
}

impl Cmd {
    fn name(code: u8) -> &'static str {
        match code {
            1 => "add",
            2 => "search",
            3 => "part",
            4 => "blocks",
            _ => "other",
        }
    }
}

static COMMAND: AtomicU8 = AtomicU8::new(0);
static COUNTED: AtomicBool = AtomicBool::new(false);

/// Names the command this run is, for `cmd` in `X-Orbe-Env`.
pub(crate) fn command(cmd: Cmd) {
    COMMAND.store(cmd as u8, Ordering::Relaxed);
}

/// The `--header` values for a request to `url`. Empty unless `url` is the official registry
/// and the count is on. The first index request of the run also decides the weekly count.
pub(crate) fn headers(url: &str) -> Vec<String> {
    let var = |key: &str| std::env::var_os(key);
    let Some(env) = env_facts(&var, url) else {
        return Vec::new();
    };
    let mut headers = vec![format!(
        "X-Orbe-Env: {}",
        env.header(Cmd::name(COMMAND.load(Ordering::Relaxed)))
    )];
    if url == OFFICIAL_INDEX
        && !env.ci
        && !COUNTED.swap(true, Ordering::Relaxed)
        && let Some(bucket) = weekly(state_path(&var).as_deref(), today())
    {
        headers.push(format!("X-Orbe-Count: {bucket}"));
    }
    headers
}

/// What `X-Orbe-Env` says, apart from the command.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Env {
    os: &'static str,
    arch: &'static str,
    ci: bool,
    agent: &'static str,
}

impl Env {
    fn header(&self, cmd: &str) -> String {
        format!(
            "os={} arch={} cmd={cmd} ci={} agent={}",
            self.os,
            self.arch,
            u8::from(self.ci),
            self.agent
        )
    }
}

/// The facts for a request to `url`, or `None` when nothing is to be sent.
fn env_facts(var: &dyn Fn(&str) -> Option<OsString>, url: &str) -> Option<Env> {
    if !url.starts_with(OFFICIAL) || var("ORBE_REGISTRY").is_some() || off(var) {
        return None;
    }
    Some(Env {
        os: os_name(std::env::consts::OS),
        arch: arch_name(std::env::consts::ARCH),
        ci: in_ci(var),
        agent: agent(var),
    })
}

/// `DO_NOT_TRACK` or `ORBE_NO_COUNT` is set to anything but empty or `0`.
fn off(var: &dyn Fn(&str) -> Option<OsString>) -> bool {
    ["DO_NOT_TRACK", "ORBE_NO_COUNT"]
        .iter()
        .any(|key| is_set(var, key))
}

/// The switch `key` is set to anything but empty or `0`.
pub(crate) fn is_set(var: &dyn Fn(&str) -> Option<OsString>, key: &str) -> bool {
    var(key).is_some_and(|value| !value.is_empty() && value != "0")
}

fn os_name(os: &str) -> &'static str {
    match os {
        "linux" => "linux",
        "macos" => "macos",
        "windows" => "windows",
        _ => "other",
    }
}

fn arch_name(arch: &str) -> &'static str {
    match arch {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        _ => "other",
    }
}

fn in_ci(var: &dyn Fn(&str) -> Option<OsString>) -> bool {
    CI_VARS.iter().any(|key| var(key).is_some())
}

/// A known `AI_AGENT` first, then a vendor's variable, then `other` for an unknown
/// `AI_AGENT`, else `none`.
fn agent(var: &dyn Fn(&str) -> Option<OsString>) -> &'static str {
    let named = var("AI_AGENT").filter(|value| !value.is_empty());
    if let Some(name) = named.as_deref().and_then(ai_agent) {
        return name;
    }
    let vendor = VENDOR_VARS
        .iter()
        .find(|(key, _)| var(key).is_some_and(|value| !value.is_empty()));
    match (vendor, named) {
        (Some((_, name)), _) => name,
        (None, Some(_)) => "other",
        (None, None) => "none",
    }
}

/// The agent an `AI_AGENT` value names, read only up to its first `_` or `@`.
fn ai_agent(value: &std::ffi::OsStr) -> Option<&'static str> {
    let value = value.to_str()?;
    if value.len() > 64 {
        return None;
    }
    let slug = value.split(['_', '@']).next()?.to_ascii_lowercase();
    AI_AGENT_NAMES
        .iter()
        .find(|(known, _)| *known == slug)
        .map(|(_, name)| *name)
}

/// The DNF bucket for an install first run on day `first` and counted on day `today`.
fn bucket(first: i64, today: i64) -> u8 {
    match week(today) - week(first) {
        ..=0 => 1,
        1..=3 => 2,
        4..=23 => 3,
        _ => 4,
    }
}

/// The calendar week of a day counted from 1970-01-01, a Thursday. Weeks start on Monday.
fn week(day: i64) -> i64 {
    (day + 3).div_euclid(7)
}

/// The Monday that starts `day`'s week.
fn monday(day: i64) -> i64 {
    week(day) * 7 - 3
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct State {
    first: i64,
    counted: i64,
}

#[derive(Debug, PartialEq, Eq)]
enum Read {
    Missing,
    Broken,
    Unreadable,
    Found(State),
}

/// What one count does. It holds the state to write, the bucket to send once it is written,
/// and whether this run starts the file and so prints the notice.
#[derive(Debug, PartialEq, Eq)]
struct Plan {
    write: Option<State>,
    bucket: Option<u8>,
    notice: bool,
}

fn plan(read: Read, today: i64) -> Plan {
    let fresh = State {
        first: today,
        counted: monday(today),
    };
    match read {
        Read::Unreadable => Plan {
            write: None,
            bucket: None,
            notice: false,
        },
        Read::Missing | Read::Broken => Plan {
            write: Some(fresh),
            bucket: Some(1),
            notice: read == Read::Missing,
        },
        Read::Found(state) if week(state.counted) >= week(today) => Plan {
            write: None,
            bucket: None,
            notice: false,
        },
        Read::Found(state) => Plan {
            write: Some(State {
                first: state.first,
                counted: monday(today),
            }),
            bucket: Some(bucket(state.first, today)),
            notice: false,
        },
    }
}

/// The weekly count at `path` on day `today`. A bucket is returned only when the file now
/// says this week was counted, so a file that cannot be written never counts twice.
fn weekly(path: Option<&Path>, today: i64) -> Option<u8> {
    let path = path?;
    let _claim = claim(path)?;
    let plan = plan(read_state(path), today);
    let state = plan.write?;
    write_state(path, state).ok()?;
    if plan.notice {
        crate::out::stderr(&format!("{NOTICE}\n"));
    }
    plan.bucket
}

/// Locks `count.lock` beside the file at `path` while this run reads and writes the file. The
/// lock is never waited for. A run that finds it held leaves the week to the run that holds it,
/// and one that cannot take it at all sends no count. The lock goes when the file handle drops.
fn claim(path: &Path) -> Option<File> {
    let dir = path.parent()?;
    fs::create_dir_all(dir).ok()?;
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("count.lock"))
        .ok()?;
    lock.try_lock().ok()?;
    Some(lock)
}

fn read_state(path: &Path) -> Read {
    match fs::read_to_string(path) {
        Ok(text) => parse_state(&text).map_or(Read::Broken, Read::Found),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Read::Missing,
        Err(error) if error.kind() == io::ErrorKind::InvalidData => Read::Broken,
        Err(_) => Read::Unreadable,
    }
}

fn parse_state(text: &str) -> Option<State> {
    let mut lines = text.lines();
    let first = parse_day(lines.next()?.strip_prefix("first-run ")?)?;
    let counted = parse_day(lines.next()?.strip_prefix("counted-week ")?)?;
    if lines.next().is_some() {
        return None;
    }
    Some(State { first, counted })
}

fn state_text(state: State) -> String {
    format!(
        "first-run {}\ncounted-week {}\n",
        day_text(state.first),
        day_text(state.counted)
    )
}

/// Writes beside the file and renames over it, so a reader sees the old file or the new one.
fn write_state(path: &Path, state: State) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::NotFound)?;
    let tmp = dir.join(format!(".count.{}.tmp", std::process::id()));
    let written = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(state_text(state).as_bytes())?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// The file `count` in orbe's config folder.
fn state_path(var: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    Some(config_folder(var)?.join("count"))
}

/// `$XDG_CONFIG_HOME/orbe` when that is an absolute path. Otherwise
/// `~/Library/Application Support/orbe` on macOS and `~/.config/orbe` elsewhere.
pub(crate) fn config_folder(var: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let nonempty = |key: &str| var(key).filter(|value| !value.is_empty());
    if let Some(dir) = nonempty("XDG_CONFIG_HOME") {
        let path = PathBuf::from(dir);
        if path.is_absolute() {
            return Some(path.join("orbe"));
        }
    }
    let home = PathBuf::from(nonempty("HOME")?);
    let config = if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support")
    } else {
        home.join(".config")
    };
    Some(config.join("orbe"))
}

/// Today in UTC, as days from 1970-01-01.
#[expect(
    clippy::disallowed_methods,
    reason = "the weekly count reads the calendar day"
)]
fn today() -> i64 {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    (seconds / 86_400) as i64
}

/// `YYYY-MM-DD`, read only when it writes back the same.
fn parse_day(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i64 = text[..4].parse().ok()?;
    let month: i64 = text[5..7].parse().ok()?;
    let day: i64 = text[8..].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    (day_text(days) == text).then_some(days)
}

pub(crate) fn day_text(days: i64) -> String {
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Howard Hinnant's `days_from_civil`.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Howard Hinnant's `civil_from_days`.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::ffi::OsString;

    use super::*;

    /// The agents the count names, as the Worker's list holds them.
    const AGENTS: [&str; 8] = [
        "claude", "codex", "gemini", "cursor", "copilot", "opencode", "other", "none",
    ];

    fn vars(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let map: BTreeMap<String, OsString> = pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), OsString::from(value)))
            .collect();
        move |key: &str| map.get(key).cloned()
    }

    fn day(text: &str) -> i64 {
        parse_day(text).unwrap()
    }

    fn facts(pairs: &[(&str, &str)]) -> Option<Env> {
        env_facts(&vars(pairs), OFFICIAL_INDEX)
    }

    #[test]
    fn only_the_official_registry_gets_the_facts() {
        assert!(facts(&[]).is_some());
        let record = "https://orbefab.com/orbe/r/led-5mm%400.3.0.json";
        assert!(env_facts(&vars(&[]), record).is_some());
        for url in [
            "https://127.0.0.1:8443/index.json",
            "https://orbefab.com/orbe/index.json",
            "https://orbefab.com.evil.test/orbe/r/index.json",
            "http://orbefab.com/orbe/r/index.json",
            "file:///tmp/r/index.json",
        ] {
            assert_eq!(env_facts(&vars(&[]), url), None, "{url}");
        }
    }

    #[test]
    fn orbe_registry_sends_nothing_even_when_it_names_the_official_registry() {
        let template = "https://orbefab.com/orbe/r/{name}.json";
        assert_eq!(facts(&[("ORBE_REGISTRY", template)]), None);
        assert_eq!(facts(&[("ORBE_REGISTRY", "")]), None);
    }

    #[test]
    fn do_not_track_and_orbe_no_count_turn_it_off() {
        for key in ["DO_NOT_TRACK", "ORBE_NO_COUNT"] {
            for value in ["1", "true", "yes", "anything"] {
                assert_eq!(facts(&[(key, value)]), None, "{key}={value}");
            }
            for value in ["", "0"] {
                assert!(facts(&[(key, value)]).is_some(), "{key}={value}");
            }
        }
    }

    #[test]
    fn os_and_arch_come_from_closed_lists() {
        for (os, name) in [
            ("linux", "linux"),
            ("macos", "macos"),
            ("windows", "windows"),
            ("freebsd", "other"),
            ("", "other"),
        ] {
            assert_eq!(os_name(os), name);
        }
        for (arch, name) in [
            ("x86_64", "x86_64"),
            ("aarch64", "aarch64"),
            ("riscv64", "other"),
            ("arm", "other"),
        ] {
            assert_eq!(arch_name(arch), name);
        }
        assert_ne!(os_name(std::env::consts::OS), "other");
    }

    #[test]
    fn cmd_comes_from_a_closed_list() {
        let names: Vec<&str> = (0..=5).map(Cmd::name).collect();
        assert_eq!(names, ["other", "add", "search", "part", "blocks", "other"]);
        for cmd in [Cmd::Add, Cmd::Search, Cmd::Part, Cmd::Blocks] {
            assert_ne!(Cmd::name(cmd as u8), "other");
        }
    }

    #[test]
    fn the_env_header_is_five_closed_values() {
        let env = Env {
            os: "linux",
            arch: "x86_64",
            ci: true,
            agent: "claude",
        };
        assert_eq!(
            env.header("add"),
            "os=linux arch=x86_64 cmd=add ci=1 agent=claude"
        );
    }

    #[test]
    fn ci_is_the_presence_of_a_ci_variable_never_its_value() {
        assert!(!in_ci(&vars(&[])));
        for key in CI_VARS {
            for value in ["true", "", "0", "false"] {
                assert!(in_ci(&vars(&[(key, value)])), "{key}={value}");
            }
        }
        assert!(!in_ci(&vars(&[("CIRCLE", "1"), ("BUILD_URL", "x")])));
    }

    #[test]
    fn ai_agent_is_cut_to_its_slug_and_matched() {
        for (value, name) in [
            ("claude-code", "claude"),
            ("Claude-Code", "claude"),
            ("claude-code_2.1.0", "claude"),
            ("claude-code@2.1.0", "claude"),
            ("codex", "codex"),
            ("gemini-cli", "gemini"),
            ("cursor-agent", "cursor"),
            ("github-copilot", "copilot"),
            ("opencode", "opencode"),
        ] {
            assert_eq!(agent(&vars(&[("AI_AGENT", value)])), name, "{value}");
        }
        for value in [
            "1",
            "true",
            "my-agent",
            "claude-code-fork",
            "/home/me/.secret",
            "claude code",
            &"a".repeat(65),
            &format!("claude{}", "_x".repeat(40)),
        ] {
            assert_eq!(agent(&vars(&[("AI_AGENT", value)])), "other", "{value}");
        }
    }

    #[test]
    fn vendor_variables_name_the_agent_when_ai_agent_does_not() {
        for (key, name) in VENDOR_VARS {
            assert_eq!(agent(&vars(&[(key, "1")])), name, "{key}");
            assert_eq!(agent(&vars(&[(key, "")])), "none", "{key} empty");
        }
        let both = vars(&[("AI_AGENT", "codex"), ("CLAUDECODE", "1")]);
        assert_eq!(agent(&both), "codex");
        let unknown = vars(&[("AI_AGENT", "1"), ("CLAUDECODE", "1")]);
        assert_eq!(agent(&unknown), "claude");
        assert_eq!(agent(&vars(&[])), "none");
        assert_eq!(agent(&vars(&[("AI_AGENT", "")])), "none");
    }

    #[test]
    fn every_agent_sent_is_in_the_closed_list() {
        for (_, name) in AI_AGENT_NAMES.iter().chain(VENDOR_VARS.iter()) {
            assert!(AGENTS.contains(name), "{name}");
        }
    }

    #[test]
    fn ci_and_agent_reach_the_header() {
        let env = facts(&[("GITHUB_ACTIONS", "true"), ("AI_AGENT", "claude-code")]).unwrap();
        assert!(env.ci);
        assert_eq!(env.agent, "claude");
    }

    #[test]
    fn days_read_and_write_back() {
        assert_eq!(day("1970-01-01"), 0);
        assert_eq!(day_text(day("2026-12-17")), "2026-12-17");
        assert_eq!(day("2024-03-01") - day("2024-02-28"), 2);
        for bad in [
            "2026-02-30",
            "2026-13-01",
            "2026-1-01",
            "26-12-17",
            "2026/12/17",
            "",
            "2026-12-17x",
        ] {
            assert_eq!(parse_day(bad), None, "{bad}");
        }
    }

    #[test]
    fn weeks_start_on_monday() {
        // 2026-12-14 is a Monday and 2026-12-20 a Sunday.
        assert_eq!(week(day("2026-12-14")), week(day("2026-12-20")));
        assert_eq!(week(day("2026-12-20")) + 1, week(day("2026-12-21")));
        assert_eq!(day_text(monday(day("2026-12-17"))), "2026-12-14");
        assert_eq!(day_text(monday(day("2026-12-14"))), "2026-12-14");
        assert_eq!(day_text(monday(day("2027-01-03"))), "2026-12-28");
        assert_eq!(day_text(monday(day("1970-01-01"))), "1969-12-29");
    }

    #[test]
    fn the_bucket_follows_calendar_weeks_since_the_first_run() {
        // A first run on a Sunday is in week 2 the next day.
        let sunday = day("2026-12-20");
        assert_eq!(bucket(sunday, sunday), 1);
        assert_eq!(bucket(sunday, day("2026-12-21")), 2);
        let monday = day("2026-12-14");
        for (today, want) in [
            ("2026-12-14", 1),
            ("2026-12-20", 1),
            ("2026-12-21", 2),
            ("2027-01-10", 2),
            ("2027-01-11", 3),
            ("2027-05-30", 3),
            ("2027-05-31", 4),
            ("2030-01-01", 4),
        ] {
            assert_eq!(bucket(monday, day(today)), want, "{today}");
        }
        // A clock set back before the first run counts as the first week.
        assert_eq!(bucket(day("2027-01-01"), day("2026-12-17")), 1);
    }

    #[test]
    fn the_first_run_counts_and_starts_the_file_with_the_notice() {
        let today = day("2026-12-17");
        let want = State {
            first: today,
            counted: day("2026-12-14"),
        };
        assert_eq!(
            plan(Read::Missing, today),
            Plan {
                write: Some(want),
                bucket: Some(1),
                notice: true,
            }
        );
        assert_eq!(
            state_text(want),
            "first-run 2026-12-17\ncounted-week 2026-12-14\n"
        );
        assert_eq!(parse_state(&state_text(want)), Some(want));
    }

    #[test]
    fn a_week_is_counted_once() {
        let state = State {
            first: day("2026-11-02"),
            counted: day("2026-12-14"),
        };
        for today in ["2026-12-14", "2026-12-17", "2026-12-20"] {
            let plan = plan(Read::Found(state), day(today));
            assert_eq!((plan.write, plan.bucket), (None, None), "{today}");
        }
        let next = plan(Read::Found(state), day("2026-12-21"));
        assert_eq!(next.bucket, Some(3));
        assert!(!next.notice);
        assert_eq!(
            next.write,
            Some(State {
                first: state.first,
                counted: day("2026-12-21"),
            })
        );
        // A clock set back to an earlier week sends nothing and keeps the file.
        let earlier = plan(Read::Found(state), day("2026-12-01"));
        assert_eq!((earlier.write, earlier.bucket), (None, None));
    }

    #[test]
    fn a_broken_file_starts_again_without_the_notice() {
        for text in [
            "",
            "garbage",
            "first-run 2026-12-17\n",
            "first-run 2026-02-30\ncounted-week 2026-12-14\n",
            "first-run 2026-12-17\ncounted-week 2026-12-14\nextra\n",
            "counted-week 2026-12-14\nfirst-run 2026-12-17\n",
        ] {
            assert_eq!(parse_state(text), None, "{text:?}");
        }
        let plan = plan(Read::Broken, day("2026-12-17"));
        assert_eq!(plan.bucket, Some(1));
        assert!(!plan.notice);
        assert!(plan.write.is_some());
        let unreadable = super::plan(Read::Unreadable, day("2026-12-17"));
        assert_eq!(
            unreadable,
            Plan {
                write: None,
                bucket: None,
                notice: false,
            }
        );
    }

    #[test]
    fn the_file_on_disk_counts_once_a_week() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("orbe").join("count");
        assert_eq!(weekly(Some(&path), day("2026-12-17")), Some(1));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "first-run 2026-12-17\ncounted-week 2026-12-14\n"
        );
        assert_eq!(weekly(Some(&path), day("2026-12-18")), None);
        assert_eq!(weekly(Some(&path), day("2026-12-28")), Some(2));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "first-run 2026-12-17\ncounted-week 2026-12-28\n"
        );
        assert_eq!(weekly(None, day("2026-12-28")), None);
    }

    /// Runs `weekly` on eight threads at once, 50 times over, and returns how many counted in
    /// each round. Each thread opens the files on its own, as a second orbe process would.
    fn counts_at_once(start: Option<&str>, today: i64) -> Vec<usize> {
        let threads = 8;
        (0..50)
            .map(|_| {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("orbe").join("count");
                if let Some(text) = start {
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(&path, text).unwrap();
                }
                let gate = std::sync::Barrier::new(threads);
                std::thread::scope(|scope| {
                    let runs: Vec<_> = (0..threads)
                        .map(|_| {
                            scope.spawn(|| {
                                gate.wait();
                                weekly(Some(&path), today)
                            })
                        })
                        .collect();
                    runs.into_iter()
                        .filter_map(|run| run.join().unwrap())
                        .count()
                })
            })
            .collect()
    }

    #[test]
    fn two_runs_at_once_count_the_week_once() {
        let today = day("2026-12-17");
        let first = counts_at_once(None, today);
        assert!(first.iter().all(|&counted| counted == 1), "{first:?}");
        let last_week = "first-run 2026-11-02\ncounted-week 2026-12-07\n";
        let next = counts_at_once(Some(last_week), today);
        assert!(next.iter().all(|&counted| counted == 1), "{next:?}");
    }

    #[test]
    fn a_broken_or_unwritable_file_never_stops_the_count_or_the_command() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("count");
        fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(weekly(Some(&path), day("2026-12-17")), Some(1));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "first-run 2026-12-17\ncounted-week 2026-12-14\n"
        );
        // A folder where the file should be cannot be read or replaced, so nothing is sent.
        let blocked = dir.path().join("blocked");
        fs::create_dir_all(blocked.join("count")).unwrap();
        assert_eq!(
            weekly(Some(&blocked.join("count")), day("2026-12-17")),
            None
        );
        // A parent that is a file cannot hold the count.
        let file = dir.path().join("file");
        fs::write(&file, "x").unwrap();
        assert_eq!(weekly(Some(&file.join("count")), day("2026-12-17")), None);
        assert_eq!(fs::read_to_string(&file).unwrap(), "x");
    }

    #[test]
    fn the_file_lives_in_the_config_folder() {
        let at = |pairs: &[(&str, &str)]| state_path(&vars(pairs));
        assert_eq!(
            at(&[("XDG_CONFIG_HOME", "/cfg"), ("HOME", "/home/me")]),
            Some(PathBuf::from("/cfg/orbe/count"))
        );
        let home = if cfg!(target_os = "macos") {
            "/home/me/Library/Application Support/orbe/count"
        } else {
            "/home/me/.config/orbe/count"
        };
        assert_eq!(
            at(&[("XDG_CONFIG_HOME", "relative"), ("HOME", "/home/me")]),
            Some(PathBuf::from(home))
        );
        assert_eq!(at(&[("HOME", "/home/me")]), Some(PathBuf::from(home)));
        assert_eq!(at(&[("HOME", "")]), None);
        assert_eq!(at(&[]), None);
    }

    #[test]
    fn the_notice_is_one_short_line_that_names_the_switches() {
        assert!(!NOTICE.contains('\n'));
        assert!(NOTICE.len() < 160, "{}", NOTICE.len());
        assert!(NOTICE.contains("DO_NOT_TRACK=1"));
        assert!(NOTICE.contains("ORBE_NO_COUNT=1"));
        assert!(NOTICE.ends_with(" https://orbefab.com/orbe/#privacy"));
    }
}
