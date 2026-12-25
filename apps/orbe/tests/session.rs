//! The live commands between separate shell commands, each run against the real session
//! process. Every test gets its own runtime folder, and kills the processes it started.

#![cfg(target_os = "linux")]

#[path = "session/harness.rs"]
mod harness;
mod live;
#[path = "registry_env.rs"]
mod registry_env;

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;
use sha2::Digest;
use tempfile::TempDir;

use harness::{Run, Runtime, gone, kill, kill_daemon, wait_scheduled, wait_until};
use live::{common, project, ps};

/// The Nano button Block laid out as in the repo, so `blocks/nano-button-led/scene.jsonc` names
/// the same files from the folder's root, with `lines` as `tests/live.test`.
fn first_target(lines: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let block = dir.path().join("blocks/nano-button-led");
    common::copy_dir(&common::repo().join("blocks/nano-button-led"), &block);
    common::link_parts(dir.path());
    fs::write(block.join("tests/live.test"), lines).unwrap();
    dir
}

const FIRST_TARGET: [&str; 8] = [
    "open blocks/nano-button-led/scene.jsonc",
    "step 100ms",
    "expect @led1 off",
    "press @btn1",
    "step --until @led1 lit --timeout 50ms",
    "expect @nano.D13 high",
    "get @nano.D13",
    "close",
];

/// Each reply `orbe test -v` prints, de-indented, as the live command prints it.
fn verbose_replies(stdout: &str) -> Vec<String> {
    let mut replies: Vec<String> = Vec::new();
    for line in stdout.lines() {
        if line.starts_with("blocks/nano-button-led/tests/live.test:") {
            replies.push(String::new());
        } else if !line.starts_with("  ") && !replies.is_empty() {
            // The PASS line, the summary and the build verdict follow the last reply.
            break;
        } else if let (Some(reply), Some(text)) = (replies.last_mut(), line.strip_prefix("  ")) {
            reply.push_str(text);
            reply.push('\n');
        }
    }
    replies
}

#[test]
fn the_first_target_runs_live_one_process_per_command_as_orbe_test_runs_it() {
    let lines: String = FIRST_TARGET
        .iter()
        .map(|l| format!("{}\n", l.replace("blocks/nano-button-led/", "")))
        .collect();
    let dir = first_target(&lines);
    let root = dir.path();
    let runtime = Runtime::new();
    let tested = runtime
        .orbe(
            root,
            &["test", "-v", "blocks/nano-button-led/tests/live.test"],
        )
        .ok();
    let expected = verbose_replies(&tested.stdout);
    assert_eq!(expected.len(), FIRST_TARGET.len(), "{}", tested.stdout);

    let mut transcript = String::new();
    for (line, expected) in FIRST_TARGET.iter().zip(&expected) {
        let args: Vec<&str> = line.split(' ').collect();
        let run = runtime.orbe(root, &args).ok();
        assert_eq!(&run.stdout, expected, "`orbe {line}`");
        transcript.push_str(&format!("$ orbe {line}\n{}", run.stdout));
    }
    assert!(
        transcript.contains("$ orbe get @nano.D13\nnano.D13 high"),
        "{transcript}"
    );
    wait_until("close ends the process", || runtime.daemons().is_empty());
    assert!(runtime.sockets().is_empty(), "close removes the socket");

    let tested = runtime
        .orbe(
            root,
            &[
                "test",
                "--json",
                "-v",
                "blocks/nano-button-led/tests/live.test",
            ],
        )
        .ok()
        .json();
    let replies = tested["data"]["tests"][0]["replies"].as_array().unwrap();
    for (line, entry) in FIRST_TARGET.iter().zip(replies) {
        let mut args: Vec<&str> = line.split(' ').collect();
        args.push("--json");
        let mut envelope = runtime.orbe(root, &args).ok().json();
        let mut expected = entry["reply"].clone();
        assert!(
            envelope["session"].as_str().unwrap().starts_with("tmp"),
            "{envelope}"
        );
        envelope["session"] = Value::Null;
        expected["session"] = Value::Null;
        // `orbe test -v --json` lists every edge, as `step --edges` does.
        if let Some(data) = expected["data"].as_object_mut() {
            data.remove("edges");
            data.remove("edges_more");
        }
        assert_eq!(envelope, expected, "`orbe {line} --json`");
    }
}

#[test]
fn a_live_read_gives_the_engine_value_pressed_at_50ms_and_read_at_100ms() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    for line in ["open", "step 50ms", "press @btn1", "step 50ms"] {
        let args: Vec<&str> = line.split(' ').collect();
        runtime.orbe(dir.path(), &args).ok();
    }
    let run = runtime.orbe(dir.path(), &["get", "@nano.D13"]).ok();
    assert!(
        run.stdout.starts_with("nano.D13 high ") && run.stdout.ends_with(" V\n"),
        "{}",
        run.stdout
    );
    runtime.orbe(dir.path(), &["close"]).ok();
}

/// Only the word right after `contains` is text. A needle `contains` leaves each flag after it
/// a flag, and a lone `--` ends `step`'s own `--until` and `--timeout` too.
#[test]
fn a_needle_contains_leaves_the_flags_after_it_flags() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime.orbe(dir.path(), &["open", "--session", "cc"]).ok();
    let run = |args: &[&str]| runtime.orbe(dir.path(), args);
    let json = run(&[
        "expect",
        "--session",
        "cc",
        "serial",
        "contains",
        "contains",
        "--json",
    ]);
    assert_eq!(json.code, 1, "{}{}", json.stdout, json.stderr);
    let envelope = json.json();
    assert_eq!(envelope["error"]["code"], "expect_failed", "{envelope}");
    assert_eq!(
        envelope["data"]["expected"], "serial contains \"contains\"",
        "{envelope}"
    );
    let text = run(&[
        "expect",
        "serial",
        "contains",
        "contains",
        "--session",
        "cc",
    ]);
    assert_eq!(text.code, 1, "{}{}", text.stdout, text.stderr);
    assert!(
        format!("{}{}", text.stdout, text.stderr)
            .contains("error[expect_failed]: expected serial contains \"contains\""),
        "{}{}",
        text.stdout,
        text.stderr
    );
    for help in ["--help", "-h"] {
        let run = run(&[
            "expect",
            "--session",
            "cc",
            "serial",
            "contains",
            "contains",
            help,
        ]);
        assert_eq!(run.code, 0, "{help}: {}{}", run.stdout, run.stderr);
        assert!(run.stdout.contains("Usage: orbe expect"), "{}", run.stdout);
    }
    let until = run(&[
        "step",
        "--session",
        "cc",
        "--until",
        "serial",
        "contains",
        "contains",
        "--timeout",
        "1ms",
        "--json",
    ]);
    assert_eq!(until.code, 1, "{}{}", until.stdout, until.stderr);
    let envelope = until.json();
    assert_eq!(envelope["error"]["code"], "until_timeout", "{envelope}");
    assert_eq!(
        envelope["data"]["check"]["expected"], "serial contains \"contains\"",
        "{envelope}"
    );
    // After a lone `--`, `--timeout` and `--until` are words of the condition, never `step`'s.
    let after = run(&[
        "step",
        "--session",
        "cc",
        "--until",
        "serial",
        "contains",
        "foo",
        "--",
        "--timeout",
        "1ms",
    ]);
    assert_eq!(after.code, 2, "{}{}", after.stdout, after.stderr);
    assert!(
        after.stderr.contains("is not a condition"),
        "{}",
        after.stderr
    );
    let before = run(&[
        "step",
        "--session",
        "cc",
        "--",
        "--until",
        "serial",
        "contains",
        "foo",
        "--timeout",
        "1ms",
    ]);
    assert_eq!(before.code, 2, "{}{}", before.stdout, before.stderr);
    assert!(
        before.stderr.contains("takes a duration"),
        "{}",
        before.stderr
    );
    runtime.orbe(dir.path(), &["close", "--session", "cc"]).ok();
}

/// An LCD line's text is text, so a word there that starts with `-` is what the line holds, and
/// a flag after that text is a flag.
#[test]
fn an_lcd_line_s_text_is_never_a_flag() {
    let dir = tempfile::tempdir().unwrap();
    common::copy_dir(&common::repo().join("blocks/nano-lcd1602"), dir.path());
    fs::remove_file(dir.path().join("block.jsonc")).unwrap();
    common::link_parts(dir.path());
    let runtime = Runtime::new();
    runtime.orbe(dir.path(), &["open", "--session", "lcd"]).ok();
    let run = |args: &[&str]| runtime.orbe(dir.path(), args);
    for text in ["--json", "--help", "-h"] {
        let run = run(&["expect", "--session", "lcd", "@lcd.text", "line", "0", text]);
        assert_eq!(run.code, 1, "{text}: {}{}", run.stdout, run.stderr);
        let both = format!("{}{}", run.stdout, run.stderr);
        assert!(
            both.contains(&format!(
                "error[expect_failed]: expected @lcd.text line 0 \"{text}\""
            )),
            "{text}: {both}"
        );
    }
    let json = run(&[
        "expect",
        "--session",
        "lcd",
        "@lcd.text",
        "line",
        "0",
        "hi",
        "--json",
    ]);
    assert_eq!(json.code, 1, "{}{}", json.stdout, json.stderr);
    assert_eq!(
        json.json()["data"]["expected"],
        "@lcd.text line 0 \"hi\"",
        "{}",
        json.stdout
    );
    let until = run(&[
        "step",
        "--session",
        "lcd",
        "--until",
        "@lcd.text",
        "line",
        "0",
        "--timeout=5s",
        "--timeout",
        "1ms",
        "--json",
    ]);
    assert_eq!(until.code, 1, "{}{}", until.stdout, until.stderr);
    let envelope = until.json();
    assert_eq!(envelope["error"]["code"], "until_timeout", "{envelope}");
    assert_eq!(
        envelope["data"]["check"]["expected"], "@lcd.text line 0 \"--timeout=5s\"",
        "{envelope}"
    );
    runtime
        .orbe(dir.path(), &["close", "--session", "lcd"])
        .ok();
}

/// `get <screen> --out` writes a PNG to look at, and the `.rgb565` and `.screen` files that
/// `shows` reads back.
#[test]
fn get_out_writes_a_screen_as_a_png_and_as_files_shows_reads_back() {
    let dir = tempfile::tempdir().unwrap();
    common::copy_dir(&common::repo().join("blocks/nano-lcd-st7789"), dir.path());
    fs::remove_file(dir.path().join("block.jsonc")).unwrap();
    common::link_parts(dir.path());
    let runtime = Runtime::new();
    let run = |args: &[&str]| runtime.orbe(dir.path(), args);
    run(&["open", "--session", "out"]).ok();
    run(&["step", "1500ms", "--session", "out"]).ok();
    let png = run(&["get", "@lcd", "--out", "lcd.png", "--session", "out"]).ok();
    assert!(
        png.stdout.contains("\nwrote lcd.png, 240x240\n"),
        "{}",
        png.stdout
    );
    let bytes = fs::read(dir.path().join("lcd.png")).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    // IHDR's width and height.
    assert_eq!(&bytes[16..24], &[0, 0, 0, 240, 0, 0, 0, 240]);
    for file in ["lcd.rgb565", "lcd.screen"] {
        run(&["get", "@lcd", "--out", file, "--session", "out"]).ok();
        run(&[
            "expect",
            "@lcd.display.screen",
            "shows",
            file,
            "--session",
            "out",
        ])
        .ok();
    }
    let bmp = run(&["get", "@lcd", "--out", "lcd.bmp", "--session", "out"]);
    assert_ne!(bmp.code, 0, "{}", bmp.stdout);
    assert!(
        bmp.stderr.contains("is not a picture file orbe writes"),
        "{}",
        bmp.stderr
    );
    assert!(!dir.path().join("lcd.bmp").exists());
    run(&["close", "--session", "out"]).ok();
}

#[test]
fn a_command_with_no_session_says_which_open_to_run() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let run = runtime.orbe(dir.path(), &["get", "@led1", "--session", "bench"]);
    assert_eq!(run.code, 1);
    assert_eq!(run.stdout, "");
    assert_eq!(
        run.stderr,
        "error[no_session]: no session `bench` is running\n  hint: run `orbe open --session bench` to start it\n"
    );

    let tests = dir.path().join("tests");
    let run = runtime.orbe(&tests, &["step", "1ms", "--json"]);
    assert_eq!(run.code, 1);
    let envelope = run.json();
    assert_eq!(envelope["error"]["code"], "no_session");
    assert_eq!(
        envelope["error"]["hint"],
        "run `orbe open ../scene.jsonc` to start it"
    );
    assert_eq!(envelope["state"], "closed");
    assert!(runtime.daemons().is_empty(), "only `open` starts a process");
    assert!(runtime.sockets().is_empty());
}

#[test]
fn open_replaces_the_socket_a_killed_process_left() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let session = ["--session", "stale"];
    runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    runtime
        .orbe(dir.path(), &[&["step", "20ms"][..], &session].concat())
        .ok();
    kill_daemon(&runtime);
    assert_eq!(
        runtime.sockets(),
        ["stale/sock"],
        "kill -9 leaves the socket"
    );

    let run = runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    assert!(
        run.stdout.starts_with("opened scene.jsonc at t=0: "),
        "{}",
        run.stdout
    );
    let run = runtime
        .orbe(dir.path(), &[&["step", "10ms"][..], &session].concat())
        .ok();
    assert!(run.stdout.contains("t=10ms (from 0s)"), "{}", run.stdout);
    assert!(
        run.stdout.contains("brightness led1 off "),
        "{}",
        run.stdout
    );
    // A board LED that did not change is left out.
    assert!(!run.stdout.contains("nano.led_l"), "{}", run.stdout);
    runtime
        .orbe(dir.path(), &[&["close"][..], &session].concat())
        .ok();
    assert!(runtime.sockets().is_empty());
}

#[test]
fn a_process_that_dies_is_session_crashed_until_it_is_opened_again() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime
        .orbe(dir.path(), &["open", "--session", "crash"])
        .ok();
    let stepping = runtime.spawn(dir.path(), &["step", "600s", "--session", "crash"]);
    wait_scheduled(runtime.daemon());
    kill_daemon(&runtime);
    let run = Run::new(stepping.wait_with_output().unwrap());
    assert_eq!(run.code, 4);
    assert_eq!(
        run.stderr,
        "error[session_crashed]: the process of session `crash` ended before it answered\n  hint: run `orbe open --session crash` to start it again\n"
    );

    let run = runtime.orbe(dir.path(), &["snapshot", "--session", "crash", "--json"]);
    assert_eq!(run.code, 4);
    let envelope = run.json();
    assert_eq!(envelope["error"]["code"], "session_crashed");
    assert_eq!(
        envelope["error"]["message"],
        "the process of session `crash` ended without closing"
    );

    runtime
        .orbe(dir.path(), &["open", "--session", "crash"])
        .ok();
    runtime
        .orbe(dir.path(), &["close", "--session", "crash"])
        .ok();
}

/// `orbe close` reaches the session while `step` is still running, and the step stops.
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the clock shows close returned during the step"
)]
fn close_during_a_long_step_returns() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime
        .orbe(dir.path(), &["open", "--session", "long"])
        .ok();
    let stepping = runtime.spawn(dir.path(), &["step", "600s", "--session", "long"]);
    wait_scheduled(runtime.daemon());
    let started = std::time::Instant::now();
    let close = runtime.orbe(dir.path(), &["close", "--session", "long"]);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "close took {:?}",
        started.elapsed()
    );
    assert_eq!(close.code, 0, "{}{}", close.stdout, close.stderr);
    let run = Run::new(stepping.wait_with_output().unwrap());
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("error[cancelled]: the session was closed at t="),
        "{}{}",
        run.stdout,
        run.stderr
    );
    assert!(
        run.stdout
            .contains("hint: run `orbe open --session long` to start it again"),
        "{}{}",
        run.stdout,
        run.stderr
    );
    assert!(!run.stdout.contains("stands there"), "{}", run.stdout);
    assert!(runtime.sockets().is_empty(), "close left the session");
}

/// Opens a session whose `step` and `play` never return from t = 5 ms on, and work on, as a
/// stuck engine would, and which ends as stuck after 1 s with no finished slice. `envs` adds
/// seams, such as `ORBE_TEST_HANG_SLEEPS` for an engine blocked at no processor time.
fn stuck_session(runtime: &Runtime, dir: &Path, name: &str) {
    stuck_session_with(runtime, dir, name, &[]);
}

fn stuck_session_with(runtime: &Runtime, dir: &Path, name: &str, envs: &[(&str, &str)]) {
    let mut command = runtime.command(dir, &["open", "--session", name]);
    command
        .env("ORBE_TEST_HANG_AT", "5ms")
        .env("ORBE_TEST_STALL", "1s");
    for (key, value) in envs {
        command.env(key, value);
    }
    let open = Run::new(command.output().unwrap());
    assert_eq!(open.code, 0, "{}{}", open.stdout, open.stderr);
}

/// Waits until the run of session `name` hangs, as its log says.
fn wait_hung(runtime: &Runtime, name: &str) {
    let log = runtime.state(name).join("log");
    wait_until("the run hangs", || {
        fs::read_to_string(&log).is_ok_and(|log| log.contains("the run hangs at"))
    });
}

/// The crash log a stuck session left says what was stuck, and where.
fn assert_stuck_log(text: &str, what: &str) {
    let path = crashed_log(text);
    let log = fs::read_to_string(path).unwrap();
    let (_, why) = log
        .split_once(&format!("is stuck: {what} at t="))
        .unwrap_or_else(|| panic!("{log}"));
    assert!(why.contains(" finished no 1 ms slice in "), "{log}");
    #[cfg(target_os = "linux")]
    assert!(
        log.contains(" s of processor time, so it could not stop"),
        "{log}"
    );
    assert!(log.contains("This is an orbe bug"), "{log}");
}

/// An engine blocked at no processor time is stuck too, as soon as one that works, since no
/// other work starved it.
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the clock shows the blocked step was answered inside the client's wait"
)]
fn a_step_blocked_at_no_processor_time_ends_the_session_as_stuck() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    stuck_session_with(
        &runtime,
        dir.path(),
        "blocked",
        &[("ORBE_TEST_HANG_SLEEPS", "1")],
    );
    let started = std::time::Instant::now();
    let run = runtime.orbe(dir.path(), &["step", "1s", "--session", "blocked"]);
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "the step took {:?}",
        started.elapsed()
    );
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert_stuck_log(&run.stderr, "a step");
    #[cfg(target_os = "linux")]
    assert!(
        fs::read_to_string(crashed_log(&run.stderr))
            .unwrap()
            .contains("in which it worked 0.0 s of processor time"),
        "{}",
        run.stderr
    );
}

/// A stuck engine the machine starved, given a quarter of its processor time, goes on past its
/// 1 s watch and says why in its log. Once it has worked 1 s of processor time on the slice it
/// is stuck.
#[cfg(target_os = "linux")]
#[test]
fn a_starved_stuck_step_goes_on_until_it_works_the_limit() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    stuck_session_with(
        &runtime,
        dir.path(),
        "starved",
        &[("ORBE_TEST_CPU_SHARE", "25")],
    );
    let run = runtime.orbe(dir.path(), &["step", "1s", "--session", "starved"]);
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    let log = fs::read_to_string(crashed_log(&run.stderr)).unwrap();
    assert!(
        log.contains(
            "session `starved` waits for the processor: a step at t=5ms finished no 1 ms slice in "
        ),
        "{log}"
    );
    assert!(
        log.contains("it goes on, and is stuck once it works 1 s of processor time on this slice"),
        "{log}"
    );
    let (quiet, worked) = log
        .split_once("is stuck: a step at t=5ms finished no 1 ms slice in ")
        .and_then(|(_, rest)| rest.split_once(" s, in which it worked "))
        .and_then(|(quiet, rest)| Some((quiet, rest.split_once(" s of processor time")?.0)))
        .unwrap_or_else(|| panic!("{log}"));
    assert!(
        quiet.parse::<f64>().is_ok_and(|quiet| quiet >= 3.0),
        "past the 1 s watch: {log}"
    );
    assert!(
        worked
            .parse::<f64>()
            .is_ok_and(|worked| (1.0..2.0).contains(&worked)),
        "{log}"
    );
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the clock shows the stuck step was answered inside the client's wait"
)]
fn a_step_that_stops_finishing_slices_ends_the_session_and_says_why() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    stuck_session(&runtime, dir.path(), "stuck");
    let started = std::time::Instant::now();
    let run = runtime.orbe(dir.path(), &["step", "1s", "--session", "stuck"]);
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "the step took {:?}",
        started.elapsed()
    );
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stderr.contains(
            "error[session_crashed]: the process of session `stuck` ended before it answered"
        ),
        "{}",
        run.stderr
    );
    assert_stuck_log(&run.stderr, "a step");
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the clock shows pause was answered inside the client's wait"
)]
fn pause_during_a_stuck_play_is_answered_with_why() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    stuck_session(&runtime, dir.path(), "played");
    runtime
        .orbe(dir.path(), &["play", "--session", "played"])
        .ok();
    wait_hung(&runtime, "played");
    let started = std::time::Instant::now();
    let run = runtime.orbe(dir.path(), &["pause", "--session", "played"]);
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "pause took {:?}",
        started.elapsed()
    );
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stderr
            .contains("error[session_crashed]: the process of session `played`"),
        "{}",
        run.stderr
    );
    assert_stuck_log(&run.stderr, "`play`");
}

/// Opens a session whose slices each take at least `slice` of wall time, as a slow scene's do,
/// and which ends as stuck after `stall` with no finished slice.
fn slow_session(runtime: &Runtime, dir: &Path, name: &str, slice: &str, stall: &str) {
    let open = Run::new(
        runtime
            .command(dir, &["open", "--session", name])
            .env("ORBE_TEST_SLICE_WALL", slice)
            .env("ORBE_TEST_STALL", stall)
            .output()
            .unwrap(),
    );
    assert_eq!(open.code, 0, "{}{}", open.stdout, open.stderr);
}

/// Slices of 100 ms against a 500 ms watch: a 16 ms `play` tick takes 1.6 s, and a `step` as
/// long, but each finishes a slice well inside the watch, so neither ends the session.
#[test]
fn a_slow_scene_that_finishes_its_slices_plays_and_steps() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    slow_session(&runtime, dir.path(), "slow", "100ms", "500ms");
    let step = runtime.orbe(dir.path(), &["step", "16ms", "--session", "slow"]);
    assert_eq!(step.code, 0, "{}{}", step.stdout, step.stderr);
    // Each says its speed below real time on stderr, and nothing of it on stdout.
    assert!(
        step.stderr.starts_with("ran at 0.0") && step.stderr.ends_with("x real time\n"),
        "{}",
        step.stderr
    );
    assert!(!step.stdout.contains("real time"), "{}", step.stdout);
    runtime
        .orbe(dir.path(), &["play", "--session", "slow"])
        .ok();
    std::thread::sleep(Duration::from_millis(2_500));
    let pause = runtime.orbe(dir.path(), &["pause", "--session", "slow"]);
    assert_eq!(pause.code, 0, "{}{}", pause.stdout, pause.stderr);
    assert!(
        pause.stderr.starts_with("played at 0.0") && pause.stderr.ends_with("x real time\n"),
        "{}",
        pause.stderr
    );
    assert!(!pause.stdout.contains("real time"), "{}", pause.stdout);
    let json = runtime.orbe(dir.path(), &["step", "16ms", "--session", "slow", "--json"]);
    assert_eq!(json.code, 0, "{}{}", json.stdout, json.stderr);
    assert!(!json.stderr.contains("real time"), "{}", json.stderr);
    assert!(!json.stdout.contains("pace"), "{}", json.stdout);
}

/// A step that keeps up with real time, or ends inside a second, says no speed.
#[test]
fn a_step_at_real_time_says_no_speed() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime
        .orbe(dir.path(), &["open", "--session", "fast"])
        .ok();
    let step = runtime.orbe(dir.path(), &["step", "10ms", "--session", "fast"]);
    assert_eq!(step.code, 0, "{}{}", step.stdout, step.stderr);
    assert!(step.stderr.is_empty(), "{}", step.stderr);
}

/// A slice that works 3 s of wall time against a 1 s watch, on a machine that gives the process
/// a twentieth of it, is starved, not stuck. The session says so once in its log, finishes the
/// step and stays open.
#[cfg(target_os = "linux")]
#[test]
fn a_starved_slice_is_said_in_the_log_and_never_ends_the_session() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let open = Run::new(
        runtime
            .command(dir.path(), &["open", "--session", "starved"])
            .env("ORBE_TEST_SLICE_WALL", "3s")
            .env("ORBE_TEST_STALL", "1s")
            .env("ORBE_TEST_CPU_SHARE", "5")
            .output()
            .unwrap(),
    );
    assert_eq!(open.code, 0, "{}{}", open.stdout, open.stderr);
    let step = runtime.orbe(dir.path(), &["step", "2ms", "--session", "starved"]);
    assert_eq!(step.code, 0, "{}{}", step.stdout, step.stderr);
    let log = fs::read_to_string(runtime.state("starved").join("log")).unwrap();
    assert_eq!(
        log.matches("session `starved` waits for the processor: a step at t=")
            .count(),
        1,
        "once for the step: {log}"
    );
    assert!(log.contains("of processor time; it goes on"), "{log}");
    assert!(!log.contains("` is stuck: "), "{log}");
    let snapshot = runtime.orbe(dir.path(), &["snapshot", "--session", "starved"]);
    assert_eq!(snapshot.code, 0, "{}{}", snapshot.stdout, snapshot.stderr);
}

/// A slice of 3 s against a 2 s watch, on a machine that gives the process two fifths of its
/// time for the first 2.2 s and all of it after. The slice is starved at the watch, then works
/// more than half its time, and needs less than 2 s of processor time. It stays starved until
/// it has worked 2 s, so it finishes, and the session stays open.
#[cfg(target_os = "linux")]
#[test]
fn a_starved_slice_the_machine_frees_up_finishes_and_is_never_stuck() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let open = Run::new(
        runtime
            .command(dir.path(), &["open", "--session", "freed"])
            .env("ORBE_TEST_SLICE_WALL", "3s")
            .env("ORBE_TEST_STALL", "2s")
            .env("ORBE_TEST_CPU_SHARE", "40")
            .env("ORBE_TEST_CPU_SHARE_FOR", "2200ms")
            .output()
            .unwrap(),
    );
    assert_eq!(open.code, 0, "{}{}", open.stdout, open.stderr);
    let step = runtime.orbe(dir.path(), &["step", "1ms", "--session", "freed"]);
    assert_eq!(step.code, 0, "{}{}", step.stdout, step.stderr);
    let log = fs::read_to_string(runtime.state("freed").join("log")).unwrap();
    assert_eq!(
        log.matches("session `freed` waits for the processor: a step at t=")
            .count(),
        1,
        "{log}"
    );
    assert!(!log.contains("` is stuck: "), "{log}");
    let snapshot = runtime.orbe(dir.path(), &["snapshot", "--session", "freed"]);
    assert_eq!(snapshot.code, 0, "{}{}", snapshot.stdout, snapshot.stderr);
}

/// A slice that works 3 s against a 1 s watch on an idle machine is stuck, as it always was.
#[test]
fn a_slice_that_works_past_the_watch_is_stuck() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    slow_session(&runtime, dir.path(), "worked", "3s", "1s");
    let step = runtime.orbe(dir.path(), &["step", "2ms", "--session", "worked"]);
    assert_eq!(step.code, 4, "{}{}", step.stdout, step.stderr);
}

/// A session process stopped with `SIGSTOP` for three times its watch, inside a `play` tick,
/// is no stuck engine: once `SIGCONT` lets it go on, it plays on and answers `pause`.
#[test]
fn a_session_stopped_and_continued_during_play_plays_on() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    slow_session(&runtime, dir.path(), "paused", "20ms", "1s");
    runtime
        .orbe(dir.path(), &["play", "--session", "paused"])
        .ok();
    std::thread::sleep(Duration::from_millis(300));
    let pid = runtime.daemon();
    kill("-STOP", pid);
    std::thread::sleep(Duration::from_secs(3));
    kill("-CONT", pid);
    std::thread::sleep(Duration::from_millis(500));
    let pause = runtime.orbe(dir.path(), &["pause", "--session", "paused"]);
    assert_eq!(pause.code, 0, "{}{}", pause.stdout, pause.stderr);
    assert!(!gone(pid), "the session process ended");
}

/// What is left in a closed session's folder.
fn left_files(runtime: &Runtime, name: &str) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(runtime.state(name))
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// `close` to a session stuck in `play` or in a `step`, with a watch longer than the client's
/// wait: the one `close` ends the process within seconds, removes its files, keeps the stuck
/// run's report as `<pid>.crashed`, and exits 0.
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the clock shows close ended the stuck session well inside the client's wait"
)]
fn close_ends_a_stuck_session_in_one_call() {
    for stuck in ["play", "step"] {
        let dir = project("open\n");
        let runtime = Runtime::new();
        let open = Run::new(
            runtime
                .command(dir.path(), &["open", "--session", stuck])
                .env("ORBE_TEST_HANG_AT", "5ms")
                .env("ORBE_TEST_STALL", "60s")
                .output()
                .unwrap(),
        );
        assert_eq!(open.code, 0, "{}{}", open.stdout, open.stderr);
        let stepping = if stuck == "play" {
            runtime.orbe(dir.path(), &["play", "--session", stuck]).ok();
            None
        } else {
            Some(runtime.spawn(dir.path(), &["step", "1s", "--session", stuck]))
        };
        wait_hung(&runtime, stuck);
        let started = std::time::Instant::now();
        let close = runtime.orbe(dir.path(), &["close", "--session", stuck]);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{stuck}: close took {:?}",
            started.elapsed()
        );
        assert_eq!(close.code, 0, "{stuck}: {}{}", close.stdout, close.stderr);
        assert!(
            close
                .stdout
                .contains("removed the socket of a process that ended without closing"),
            "{stuck}: {}",
            close.stdout
        );
        let left = left_files(&runtime, stuck);
        assert!(
            left.len() == 1 && left[0].ends_with(".crashed"),
            "{stuck}: {left:?}"
        );
        let log = fs::read_to_string(runtime.state(stuck).join(&left[0])).unwrap();
        assert!(log.contains("was closed while"), "{stuck}: {log}");
        assert!(!log.contains("orbe bug"), "{stuck}: {log}");
        assert!(
            runtime.daemons().is_empty(),
            "{stuck}: the process lives on"
        );
        if let Some(stepping) = stepping {
            let _ = stepping.wait_with_output();
        }
    }
}

/// The path a crash message names, `<pid>.crashed` in the session's folder.
fn crashed_log(text: &str) -> &str {
    text.lines()
        .find_map(|line| {
            line.rsplit_once("its last output is in ")
                .map(|(_, path)| path.trim())
        })
        .unwrap_or_else(|| panic!("no crash log in:\n{text}"))
}

#[test]
fn a_crash_log_stays_after_the_command_that_finds_it() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let session = ["--session", "kept"];
    runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    kill_daemon(&runtime);
    fs::write(runtime.state("kept").join("log"), "panic: boom\n").unwrap();

    let run = runtime.orbe(dir.path(), &["get", "@led1", "--session", "kept"]);
    assert_eq!(run.code, 4, "{}", run.stderr);
    let path = crashed_log(&run.stderr);
    assert!(path.ends_with(".crashed"), "{path}");
    assert_eq!(fs::read_to_string(path).unwrap(), "panic: boom\n");
    let state = runtime.state("kept");
    for name in ["sock", "lock", "log", "pid", "version"] {
        assert!(
            !state.join(name).exists(),
            "{name} stayed after the crash was reported"
        );
    }

    let run = runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    assert!(
        run.stdout.starts_with("opened scene.jsonc at t=0: "),
        "{}",
        run.stdout
    );
    assert!(
        !run.stdout.contains("previous session crashed"),
        "the dead session was already cleared: {}",
        run.stdout
    );
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "panic: boom\n",
        "opening again must not empty the crash log"
    );
    let session_log = fs::read_to_string(runtime.state("kept").join("log")).unwrap_or_default();
    assert!(
        !session_log.contains("panic: boom"),
        "the new session's log is not the crash: {session_log}"
    );
    runtime
        .orbe(dir.path(), &[&["close"][..], &session].concat())
        .ok();
    assert_eq!(fs::read_to_string(path).unwrap(), "panic: boom\n");
}

#[test]
fn close_keeps_the_latest_crash_log_and_close_all_does_too() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let crash_twice = |name: &str| {
        let session = ["--session", name];
        runtime
            .orbe(dir.path(), &[&["open"][..], &session].concat())
            .ok();
        kill_daemon(&runtime);
        fs::write(runtime.state(name).join("log"), "crash one\n").unwrap();
        runtime
            .orbe(dir.path(), &[&["open"][..], &session].concat())
            .ok();
        let pid = runtime.daemon();
        let stderr = fs::read_link(format!("/proc/{pid}/fd/2")).unwrap();
        fs::write(&stderr, "crash two\n").unwrap();
        kill_daemon(&runtime);
    };

    crash_twice("c2");
    let run = runtime.orbe(dir.path(), &["close", "--session", "c2"]).ok();
    let path = crashed_log(&run.stdout);
    assert!(path.ends_with(".crashed"), "{path}\n{}", run.stdout);
    assert_eq!(fs::read_to_string(path).unwrap(), "crash two\n");

    crash_twice("c3");
    let run = runtime.orbe(dir.path(), &["close", "--all"]).ok();
    let path = crashed_log(&run.stdout);
    assert!(path.ends_with(".crashed"), "{path}\n{}", run.stdout);
    assert_eq!(fs::read_to_string(path).unwrap(), "crash two\n");
}

#[test]
fn a_refused_open_after_a_crash_still_names_the_crash_log() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let session = ["--session", "bad"];
    let scene = dir.path().join("scene.jsonc");
    let good = fs::read_to_string(&scene).unwrap();
    runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    kill_daemon(&runtime);
    fs::write(runtime.state("bad").join("log"), "panic: boom\n").unwrap();
    fs::write(&scene, "{\n").unwrap();

    let run = runtime.orbe(dir.path(), &[&["open"][..], &session].concat());
    assert_ne!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("error["), "{}", run.stdout);
    assert!(
        run.stdout.contains("the previous session crashed"),
        "{}",
        run.stdout
    );
    let path = crashed_log(&run.stdout);
    assert!(path.ends_with(".crashed"), "{path}");
    assert_eq!(fs::read_to_string(path).unwrap(), "panic: boom\n");

    fs::write(&scene, good).unwrap();
    let run = runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    assert!(
        run.stdout.starts_with("opened scene.jsonc at t=0: "),
        "{}",
        run.stdout
    );
    assert_eq!(fs::read_to_string(path).unwrap(), "panic: boom\n");
    runtime
        .orbe(dir.path(), &[&["close"][..], &session].concat())
        .ok();
}

/// A crash that writes nothing does not name an older pid's crash log. That file stays.
#[test]
fn a_silent_crash_does_not_name_an_older_crash_log() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let session = ["--session", "s1"];
    runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    kill_daemon(&runtime);
    fs::write(runtime.state("s1").join("log"), "panic: crash one\n").unwrap();
    let opened = runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    let path = crashed_log(&opened.stdout);
    assert!(path.ends_with(".crashed"), "{path}");
    assert_eq!(fs::read_to_string(path).unwrap(), "panic: crash one\n");
    kill_daemon(&runtime);

    let step = runtime.orbe(dir.path(), &["step", "1ms", "--session", "s1"]);
    assert_eq!(
        (step.code, step.stdout.as_str(), step.stderr.as_str()),
        (
            4,
            "",
            "error[session_crashed]: the process of session `s1` ended without closing\n  hint: run `orbe open --session s1` to start it again\n"
        )
    );
    assert_eq!(fs::read_to_string(path).unwrap(), "panic: crash one\n");
    let state = runtime.state("s1");
    for name in ["sock", "lock", "log", "pid", "version"] {
        assert!(!state.join(name).exists(), "{name} stayed");
    }
    let close = runtime.orbe(dir.path(), &["close", "--session", "s1"]);
    assert_eq!(close.code, 1, "{}", close.stderr);
    assert!(
        close.stderr.starts_with("error[no_session]: "),
        "{}",
        close.stderr
    );
    assert_eq!(fs::read_to_string(path).unwrap(), "panic: crash one\n");
}

/// An `open` whose process dies on every attempt names the crash log that holds the panic.
#[test]
fn an_open_whose_every_process_dies_names_the_crash_log() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let log = runtime
        .sessions()
        .join(folder(dir.path(), "s2"))
        .join("log");
    let child = runtime
        .command(dir.path(), &["open", "--session", "s2"])
        .env("ORBE_TEST_READ_DELAY", OPEN_READ_DELAY)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let kills = kill_accepted_opens(&runtime, child.id(), &log, "panic: dies\n");
    let run = Run::new(child.wait_with_output().unwrap());
    assert_eq!(kills, 5, "{}{}", run.stdout, run.stderr);
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert!(!run.stderr.contains("previous session"), "{}", run.stderr);
    let path = crashed_log(&run.stderr);
    assert!(path.ends_with(".crashed"), "{path}\n{}", run.stderr);
    assert_eq!(fs::read_to_string(path).unwrap(), "panic: dies\n");
    assert!(
        run.stderr.contains(&format!(
            "error[session_crashed]: the process of session `s2` ended before it answered `open`, 5 times\n  hint: its last output is in {path}\n"
        )),
        "{}",
        run.stderr
    );
}

/// An `open` whose process does not listen in time gives up, says so and leaves no process.
#[test]
fn an_open_whose_process_never_listens_gives_up() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let run = runtime
        .command(dir.path(), &["open", "--session", "s3"])
        .env("ORBE_TEST_LISTEN_WAIT", "0s")
        .output()
        .unwrap();
    let run = Run::new(run);
    assert_eq!(run.code, 3, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stderr
            .starts_with("error[io_error]: the session process did not listen within 0 s"),
        "{}",
        run.stderr
    );
    assert!(runtime.daemons().is_empty());
}

/// A busy disk can take seconds to start the process. `open` waits for one that lives, and fails
/// at once when it has ended.
#[test]
fn an_open_waits_for_a_slow_start_and_not_for_a_dead_one() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let run = runtime
        .command(dir.path(), &["open", "--session", "slow"])
        .env("ORBE_TEST_START_DELAY", "3s")
        .output()
        .unwrap();
    let run = Run::new(run).ok();
    assert!(run.stdout.starts_with("opened scene.jsonc"));

    fs::create_dir_all(runtime.state("dead").join("pid")).unwrap();
    let run = runtime.orbe(dir.path(), &["open", "--session", "dead"]);
    assert_eq!(run.code, 3, "{}{}", run.stdout, run.stderr);
    let said = "error[io_error]: the session process exited (exit status: 3) before it listened";
    assert!(run.stderr.starts_with(said), "{}", run.stderr);
}

/// An `open` that finds the session's lock held waits for that process to listen. When it ends
/// first, `open` starts one itself.
#[test]
fn an_open_starts_again_when_the_process_it_waits_for_ends() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime.orbe(dir.path(), &["open", "--session", "h"]).ok();
    kill_daemon(&runtime);
    let lock = fs::File::open(runtime.state("h").join("lock")).unwrap();
    lock.lock().unwrap();
    let open = runtime.spawn(dir.path(), &["open", "--session", "h"]);
    std::thread::sleep(Duration::from_secs(3));
    drop(lock);
    Run::new(open.wait_with_output().unwrap()).ok();
}

/// An earlier crash's output stays the file the note names when every retry of `open` also
/// writes. The retries are not a previous session.
#[test]
fn an_open_after_a_crash_names_that_crash_not_a_retry() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime.orbe(dir.path(), &["open", "--session", "s2"]).ok();
    kill_daemon(&runtime);
    fs::write(runtime.state("s2").join("log"), "panic: earlier\n").unwrap();

    let log = runtime.state("s2").join("log");
    let child = runtime
        .command(dir.path(), &["open", "--session", "s2"])
        .env("ORBE_TEST_READ_DELAY", OPEN_READ_DELAY)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let kills = kill_accepted_opens(&runtime, child.id(), &log, "panic: retry\n");
    let run = Run::new(child.wait_with_output().unwrap());
    assert_eq!(kills, 5, "{}{}", run.stdout, run.stderr);
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    let note = run
        .stderr
        .lines()
        .find(|line| line.contains("the previous session crashed"))
        .unwrap_or_else(|| panic!("no previous-session note in:\n{}", run.stderr));
    let path = note
        .rsplit_once("its last output is in ")
        .map(|(_, path)| path.trim())
        .unwrap_or_else(|| panic!("the note names no file:\n{note}"));
    assert!(path.ends_with(".crashed"), "{path}\n{}", run.stderr);
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "panic: earlier\n",
        "{}",
        run.stderr
    );
    let hint = run
        .stderr
        .lines()
        .find_map(|line| line.strip_prefix("  hint: its last output is in "))
        .unwrap_or_else(|| panic!("the hint names no crash log:\n{}", run.stderr));
    assert_eq!(fs::read_to_string(hint).unwrap(), "panic: retry\n");
    assert_ne!(hint, path);
}

/// Every process of this `open` dies before it writes. The earlier crash stays in the
/// previous-session note. This `open` names no output of its own.
#[test]
fn a_silent_open_after_an_earlier_crash_names_that_file_only_as_the_previous_session() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime.orbe(dir.path(), &["open", "--session", "g"]).ok();
    kill_daemon(&runtime);
    fs::write(runtime.state("g").join("log"), "panic: earlier\n").unwrap();

    let run = runtime
        .command(dir.path(), &["open", "--session", "g"])
        .env("ORBE_TEST_IDLE_TIMEOUT", "300ms")
        .env("ORBE_TEST_READ_DELAY", "3s")
        .output()
        .unwrap();
    let run = Run::new(run);
    assert_eq!(run.code, 4, "{}", run.stderr);
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    assert!(
        run.stderr
            .contains("ended before it answered `open`, 5 times"),
        "{}",
        run.stderr
    );
    let path = crashed_log(&run.stderr);
    assert!(path.contains("/g@") && path.ends_with(".crashed"), "{path}");
    assert_eq!(fs::read_to_string(path).unwrap(), "panic: earlier\n");
    assert!(
        !run.stderr.contains("hint: its last output"),
        "{}",
        run.stderr
    );
    wait_until("every process ended", || runtime.daemons().is_empty());
}

/// A socket nothing answers on, put in place of a live session's, is not that process's log.
/// `step` and `close` leave the live log in place and do not name an older crash.
#[test]
fn a_live_log_stays_when_a_dead_socket_stands_in_for_it() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let session = ["--session", "lk"];
    runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    kill_daemon(&runtime);
    fs::write(runtime.state("lk").join("log"), "panic: earlier\n").unwrap();
    let step = runtime.orbe(dir.path(), &["step", "1ms", "--session", "lk"]);
    assert_eq!(step.code, 4, "{}", step.stderr);
    let crash = crashed_log(&step.stderr);
    assert_eq!(fs::read_to_string(crash).unwrap(), "panic: earlier\n");

    runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    let pid = runtime.daemon();
    let log = runtime.state("lk").join("log");
    assert_eq!(
        fs::read_link(format!("/proc/{pid}/fd/2")).unwrap(),
        log,
        "the live process writes the session log"
    );
    let sock = runtime.state("lk").join("sock");
    fs::remove_file(&sock).unwrap();
    drop(std::os::unix::net::UnixListener::bind(&sock).unwrap());

    let step = runtime.orbe(dir.path(), &["step", "1ms", "--session", "lk"]);
    assert_eq!(step.code, 4, "{}{}", step.stdout, step.stderr);
    assert!(
        step.stderr.contains("ended without closing"),
        "{}",
        step.stderr
    );
    assert!(!step.stderr.contains("panic: earlier"), "{}", step.stderr);
    assert!(log.exists(), "the live log was removed");
    fs::write(format!("/proc/{pid}/fd/2"), "still live\n").unwrap();
    assert!(
        fs::read_to_string(&log).unwrap().contains("still live\n"),
        "the process no longer writes {}",
        log.display()
    );
    assert!(!gone(pid));

    let close = runtime.orbe(dir.path(), &["close", "--session", "lk"]);
    assert_eq!(close.code, 4, "{}{}", close.stdout, close.stderr);
    assert!(
        close.stderr.contains("ended without closing"),
        "{}",
        close.stderr
    );
    assert!(!close.stderr.contains("panic: earlier"), "{}", close.stderr);
    assert_eq!(fs::read_to_string(crash).unwrap(), "panic: earlier\n");
    assert!(log.exists(), "close removed the live log");
    assert!(
        fs::read_to_string(&log).unwrap().contains("still live\n"),
        "{}",
        log.display()
    );
    assert!(!gone(pid));
}

/// Session `foo.crashed` has its own log. It is not session `foo`'s crash log, and `close
/// --all` leaves that crash log in place.
#[test]
fn a_dotted_session_name_does_not_share_a_crash_log() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime.orbe(dir.path(), &["open", "--session", "foo"]).ok();
    kill_daemon(&runtime);
    fs::write(runtime.state("foo").join("log"), "panic: from foo\n").unwrap();
    let step = runtime.orbe(dir.path(), &["step", "1ms", "--session", "foo"]);
    assert_eq!(step.code, 4, "{}", step.stderr);
    let path = crashed_log(&step.stderr);
    assert!(path.ends_with(".crashed"), "{path}\n{}", step.stderr);
    assert_eq!(fs::read_to_string(path).unwrap(), "panic: from foo\n");

    runtime
        .orbe(dir.path(), &["open", "--session", "foo.crashed"])
        .ok();
    let live = runtime.state("foo.crashed").join("log");
    assert_ne!(Path::new(path), live.as_path());
    assert_eq!(fs::read_to_string(path).unwrap(), "panic: from foo\n");
    let live_text = fs::read_to_string(&live).unwrap_or_default();
    assert!(
        !live_text.contains("panic: from foo"),
        "the other session's log is the crash: {live_text}"
    );
    runtime.orbe(dir.path(), &["close", "--all"]).ok();
    assert_eq!(fs::read_to_string(path).unwrap(), "panic: from foo\n");
    assert!(Path::new(path).is_file(), "{:?}", session_files(&runtime));
}

/// A refusal the client makes after a crash carries `previous_crash`, as a refusal the
/// session process makes does, and both print that note on its own line.
#[test]
fn a_client_refused_open_after_a_crash_uses_previous_crash() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let session = ["--session", "s5"];
    runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    kill_daemon(&runtime);
    let pid: u32 = fs::read_to_string(runtime.state("s5").join("pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let log = runtime.state("s5").join("log");
    fs::remove_file(&log).unwrap();
    fs::create_dir(&log).unwrap();
    let crash = runtime.state("s5").join(format!("{pid}.crashed"));
    fs::write(&crash, "panic: boom\n").unwrap();

    let text = runtime.orbe(dir.path(), &[&["open"][..], &session].concat());
    assert_eq!(text.code, 3, "{}{}", text.stdout, text.stderr);
    let note = format!(
        "the previous session crashed; its last output is in {}",
        crash.display()
    );
    assert!(
        text.stderr.ends_with(&format!("{note}\n")),
        "{}",
        text.stderr
    );
    assert!(
        text.stderr
            .lines()
            .any(|line| line == format!("  hint: remove it with `rm -r {}`", log.display())),
        "{}",
        text.stderr
    );
    assert!(
        !text
            .stderr
            .lines()
            .any(|line| { line.starts_with("  hint:") && line.contains("previous session") })
    );
    assert_eq!(fs::read_to_string(&crash).unwrap(), "panic: boom\n");

    let json = runtime.orbe(dir.path(), &[&["open", "--json"][..], &session].concat());
    assert_eq!(json.code, 3, "{}", json.stdout);
    let envelope = json.json();
    assert_eq!(envelope["data"]["previous_crash"], note);
    assert!(
        !envelope["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("previous session"),
        "{}",
        json.stdout
    );
    assert_eq!(envelope["error"]["code"], "io_error");

    fs::remove_dir(&log).unwrap();
    let scene = dir.path().join("scene.jsonc");
    let good = fs::read_to_string(&scene).unwrap();
    for (name, json) in [("s6", false), ("s7", true)] {
        runtime.orbe(dir.path(), &["open", "--session", name]).ok();
        kill_daemon(&runtime);
        fs::write(runtime.state(name).join("log"), "panic: boom\n").unwrap();
        fs::write(&scene, "{\n").unwrap();
        let args: &[&str] = if json {
            &["open", "--json", "--session", name]
        } else {
            &["open", "--session", name]
        };
        let refused = runtime.orbe(dir.path(), args);
        fs::write(&scene, &good).unwrap();
        assert_ne!(
            refused.code, 0,
            "{name}: {}{}",
            refused.stdout, refused.stderr
        );
        if json {
            let process = refused.json();
            let process_note = process["data"]["previous_crash"].as_str().unwrap();
            assert!(
                process_note.starts_with("the previous session crashed; its last output is in "),
                "{process_note}"
            );
            assert!(process_note.ends_with(".crashed"), "{process_note}");
            assert!(
                !process["error"]["hint"]
                    .as_str()
                    .unwrap()
                    .contains("previous session"),
                "{}",
                refused.stdout
            );
        } else {
            let process_path = crashed_log(&refused.stdout);
            let process_note =
                format!("the previous session crashed; its last output is in {process_path}");
            assert!(
                refused.stdout.ends_with(&format!("{process_note}\n")),
                "{}",
                refused.stdout
            );
            assert!(process_path.ends_with(".crashed"), "{process_path}");
            assert!(
                !refused.stdout.lines().any(|line| {
                    line.starts_with("  hint:") && line.contains("previous session")
                }),
                "{}",
                refused.stdout
            );
        }
    }
}

/// How long the session process waits before it reads `open`. The client stops waiting for a
/// reply after 30 s. A busy machine can leave this test unscheduled for longer than 3 s, and
/// then that process answers `open` before the test can kill it.
const OPEN_READ_DELAY: &str = "25s";

/// Kills each session process that has accepted `open`, five times. `open` starts the next
/// process as soon as the socket closes, while the killed process can still be listed. The
/// next accept is killed without waiting for that exit. Waiting let the next process finish
/// its read and answer `open`.
fn kill_accepted_opens(runtime: &Runtime, child: u32, log: &Path, text: &str) -> usize {
    let mut killed = Vec::new();
    while killed.len() < 5 {
        if gone(child) {
            break;
        }
        let next = runtime
            .daemons()
            .into_iter()
            .find(|pid| !killed.contains(pid) && accepted_sockets(*pid) >= 2);
        let Some(pid) = next else {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        };
        fs::write(log, text).unwrap();
        kill("-KILL", pid);
        killed.push(pid);
    }
    killed.len()
}

/// Sockets the process holds. The listener is one; an accepted connection is the second.
fn accepted_sockets(pid: u32) -> usize {
    fs::read_dir(format!("/proc/{pid}/fd"))
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .filter(|entry| {
                    fs::read_link(entry.path())
                        .ok()
                        .is_some_and(|target| target.to_string_lossy().starts_with("socket:"))
                })
                .count()
        })
        .unwrap_or(0)
}

#[test]
fn two_sessions_with_different_names_run_side_by_side() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let by_env = |args: &[&str]| {
        Run::new(
            runtime
                .command(dir.path(), args)
                .env("ORBE_SESSION", "b")
                .output()
                .unwrap(),
        )
    };
    runtime.orbe(dir.path(), &["open", "--session", "a"]).ok();
    by_env(&["open"]).ok();
    assert_eq!(runtime.daemons().len(), 2);
    runtime
        .orbe(dir.path(), &["step", "10ms", "--session", "a"])
        .ok();
    by_env(&["step", "20ms"]).ok();
    by_env(&["press", "@btn1"]).ok();
    by_env(&["step", "1ms"]).ok();

    let a = runtime
        .orbe(dir.path(), &["snapshot", "--json", "--session=a"])
        .ok()
        .json();
    let b = by_env(&["snapshot", "--json"]).ok().json();
    assert_eq!((&a["session"], &a["t_ms"]), (&"a".into(), &10.0.into()));
    assert_eq!((&b["session"], &b["t_ms"]), (&"b".into(), &21.0.into()));
    let pressed = |s: &Value| s["data"]["parts"][2]["value"]["i"].as_f64().unwrap().abs() > 1e-6;
    assert!(!pressed(&a) && pressed(&b), "{a}\n{b}");

    runtime.orbe(dir.path(), &["close", "--session", "a"]).ok();
    by_env(&["close"]).ok();
    wait_until("both processes end", || runtime.daemons().is_empty());
}

#[test]
fn ctrl_c_cancels_a_long_step_and_the_session_stays_where_it_stopped() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime
        .orbe(dir.path(), &["open", "--session", "sigint"])
        .ok();
    // A Ctrl-C before the session starts the step cancels it unrun, so the step runs first.
    let stepping = runtime.spawn_started(
        dir.path(),
        &["step", "600s", "--json", "--session", "sigint"],
    );
    kill("-INT", stepping.id());
    let run = Run::new(stepping.wait_with_output().unwrap());
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    let envelope = run.json();
    assert_eq!(envelope["error"]["code"], "cancelled", "{envelope}");
    assert_eq!(envelope["state"], "paused");
    let reached = ps(&envelope["t_ms"]);
    assert!(reached > 0 && reached < 600_000_000_000_000, "{envelope}");

    let snapshot = runtime
        .orbe(dir.path(), &["snapshot", "--json", "--session", "sigint"])
        .ok()
        .json();
    assert_eq!(ps(&snapshot["t_ms"]), reached);
    let stepped = runtime
        .orbe(
            dir.path(),
            &["step", "1ms", "--json", "--session", "sigint"],
        )
        .ok()
        .json();
    assert_eq!(ps(&stepped["data"]["from_ms"]), reached);
    assert_eq!(ps(&stepped["t_ms"]), reached + 1_000_000_000);
    runtime
        .orbe(dir.path(), &["close", "--session", "sigint"])
        .ok();
}

#[test]
fn an_idle_session_ends_after_its_timeout() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let run = runtime
        .command(dir.path(), &["open", "--session", "idle"])
        .env("ORBE_TEST_IDLE_TIMEOUT", "300ms")
        .output()
        .unwrap();
    assert_eq!(Run::new(run).code, 0);
    wait_until("the idle process ends", || runtime.daemons().is_empty());
    assert!(
        runtime.sockets().is_empty(),
        "an idle exit removes the socket"
    );
    let run = runtime.orbe(dir.path(), &["get", "@led1", "--session", "idle", "--json"]);
    assert_eq!(run.json()["error"]["code"], "no_session");
}

/// Nobody sees a session play that no page shows, so its play is no use of it.
#[test]
fn a_session_that_plays_with_no_page_ends_after_its_timeout() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let mut open = runtime.command(dir.path(), &["open"]);
    let run = open.env("ORBE_TEST_IDLE_TIMEOUT", "1s").output().unwrap();
    assert_eq!(Run::new(run).code, 0);
    runtime.orbe(dir.path(), &["play"]).ok();
    wait_until("the process ends", || runtime.daemons().is_empty());
}

/// An app that runs each agent in a systemd scope ends everything in it with the agent.
#[test]
fn a_session_outlives_the_systemd_scope_it_was_opened_in() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let cgroup = |pid: &str| fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap();
    // With no bus to a user systemd, a session starts as before, where its command ran.
    let mut open = runtime.command(dir.path(), &["open"]);
    let run = Run::new(
        open.env_remove("DBUS_SESSION_BUS_ADDRESS")
            .output()
            .unwrap(),
    );
    assert_eq!(
        (run.ok().stderr, cgroup("self")),
        (String::new(), cgroup(&runtime.daemon().to_string()))
    );
    runtime.orbe(dir.path(), &["close"]).ok();

    let unit = format!("orbe-test-agent-{}.scope", std::process::id());
    let scope = |args: &[&str]| {
        let mut command = Command::new("systemd-run");
        command.args(["--user", "--scope", "-q", "--collect"]);
        command.args(args).current_dir(dir.path());
        command
    };
    let answers = scope(&["true"]).output();
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none()
        || !answers.is_ok_and(|run| run.status.success())
    {
        eprintln!("skipped: no user systemd answers here");
        return;
    }
    let inner = format!(
        "XDG_RUNTIME_DIR='{}' '{}' open && exec sleep 60",
        runtime.dir.path().display(),
        env!("CARGO_BIN_EXE_orbe")
    );
    let mut agent = scope(&["--unit", &unit, "sh", "-c", &inner])
        .spawn()
        .unwrap();
    wait_until("the scene is open", || {
        runtime.orbe(dir.path(), &["snapshot"]).code == 0
    });
    let pid = runtime.daemon().to_string();
    let own = cgroup(&pid);
    assert!(own.ends_with(&format!("/orbe-{pid}.scope\n")), "{own}");
    let stop = Command::new("systemctl")
        .args(["--user", "stop", &unit])
        .status();
    assert!(stop.unwrap().success());
    agent.wait().unwrap();
    runtime.orbe(dir.path(), &["snapshot"]).ok();
    runtime.orbe(dir.path(), &["close"]).ok();
}

/// A user bus that takes the call and never answers holds `open` up for a moment only, and
/// the helper that asked it does not stay.
#[cfg(target_os = "linux")]
#[test]
fn a_silent_user_bus_does_not_stop_open() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let bus = runtime.dir.path().join("bus");
    let _silent = std::os::unix::net::UnixListener::bind(&bus).unwrap();
    let address = format!("unix:path={}", bus.display());
    let mut open = runtime.command(dir.path(), &["open"]);
    let run = open.env("DBUS_SESSION_BUS_ADDRESS", address).output();
    assert_eq!(Run::new(run.unwrap()).ok().stderr, "");
    let pid = runtime.daemon();
    let children = fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"));
    assert_eq!(children.unwrap(), "");
}

#[test]
fn a_session_folder_that_is_a_symlink_is_refused_wherever_it_points() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let base = runtime.dir.path().join("xdg");
    fs::create_dir(&base).unwrap();
    let folder = base.join("orbe");
    let private = runtime.dir.path().join("private");
    fs::create_dir(&private).unwrap();
    fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).unwrap();
    for target in [Path::new("/"), &private] {
        let _ = fs::remove_file(&folder);
        std::os::unix::fs::symlink(target, &folder).unwrap();
        let run = Run::new(
            runtime
                .command(dir.path(), &["open"])
                .env("XDG_RUNTIME_DIR", &base)
                .output()
                .unwrap(),
        );
        assert_eq!(run.code, 3, "{}", run.stderr);
        assert_eq!(
            run.stderr,
            format!(
                "error[io_error]: the session folder {shown} is a symlink, not a folder\n  hint: remove it with `rm {shown}`, or set XDG_RUNTIME_DIR to a folder you own\n",
                shown = folder.display()
            )
        );
    }
    assert_eq!(
        fs::read_dir(&private).unwrap().count(),
        0,
        "nothing is made in the target"
    );
    assert!(runtime.daemons().is_empty());
}

#[test]
fn a_session_socket_that_is_a_symlink_is_refused_and_the_session_it_names_is_untouched() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime
        .orbe(dir.path(), &["open", "--session", "real"])
        .ok();
    runtime
        .orbe(dir.path(), &["step", "20ms", "--session", "real"])
        .ok();
    let plant = runtime.state("plant").join("sock");
    fs::create_dir_all(plant.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(runtime.state("real").join("sock"), &plant).unwrap();
    let refused = format!(
        "error[io_error]: {shown} is a symlink, not the socket of session `plant`\n  hint: remove it with `rm {shown}`\n",
        shown = plant.display()
    );
    for line in [&["open"][..], &["get", "@led1"], &["close"]] {
        let run = runtime.orbe(dir.path(), &[line, &["--session", "plant"]].concat());
        assert_eq!(
            (run.code, run.stderr.as_str()),
            (3, refused.as_str()),
            "{line:?}"
        );
    }
    let snapshot = runtime
        .orbe(dir.path(), &["snapshot", "--json", "--session", "real"])
        .ok()
        .json();
    assert_eq!(ps(&snapshot["t_ms"]), 20_000_000_000u64);
    assert_eq!(runtime.daemons().len(), 1, "no process starts for `plant`");
}

#[test]
fn open_does_not_write_through_a_symlinked_log() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime.orbe(dir.path(), &["close", "--all"]).ok();
    let secret = dir.path().join("secret.txt");
    fs::write(&secret, "keep me\n").unwrap();
    let log = runtime
        .sessions()
        .join(folder(dir.path(), "plant"))
        .join("log");
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&secret, &log).unwrap();
    let run = runtime.orbe(dir.path(), &["open", "--session", "plant"]);
    assert_eq!(run.code, 3, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        run.stderr,
        format!(
            "error[io_error]: {shown} is a symlink, not the log of session `plant`\n  hint: remove it with `rm {shown}`\n",
            shown = log.display()
        )
    );
    assert_eq!(fs::read_to_string(&secret).unwrap(), "keep me\n");
    assert!(runtime.daemons().is_empty());
}

#[test]
fn commands_queued_behind_close_get_no_session_and_a_queued_open_starts_again() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let session = ["--session", "q"];
    runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    let stepping = runtime.spawn(dir.path(), &[&["step", "600s"][..], &session].concat());
    wait_scheduled(runtime.daemon());
    let mut queued = Vec::new();
    for line in [&["close"][..], &["get", "@led1"], &["open"]] {
        queued.push(runtime.spawn(dir.path(), &[line, &session].concat()));
        std::thread::sleep(Duration::from_millis(150));
    }
    kill("-INT", stepping.id());
    Run::new(stepping.wait_with_output().unwrap());
    let mut runs = queued
        .into_iter()
        .map(|child| Run::new(child.wait_with_output().unwrap()));
    let (close, get, open) = (
        runs.next().unwrap(),
        runs.next().unwrap(),
        runs.next().unwrap(),
    );
    assert!(close.stdout.starts_with("closed at t="), "{}", close.stdout);
    assert_eq!((get.code, get.stdout.as_str()), (1, ""));
    assert_eq!(
        get.stderr,
        "error[no_session]: no session `q` is running\n  hint: run `orbe open --session q` to start it\n"
    );
    let open = open.ok();
    assert!(
        open.stdout.starts_with("opened scene.jsonc at t=0: "),
        "{}",
        open.stdout
    );
    let snapshot = runtime
        .orbe(
            dir.path(),
            &[&["snapshot", "--json"][..], &session].concat(),
        )
        .ok()
        .json();
    assert_eq!(
        (&snapshot["state"], &snapshot["t_ms"]),
        (&"paused".into(), &0.0.into())
    );
    assert_eq!(runtime.daemons().len(), 1, "the open started a new process");
    runtime
        .orbe(dir.path(), &[&["close"][..], &session].concat())
        .ok();
}

#[test]
fn a_read_before_the_first_open_gets_the_shell_no_session() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let mut starting = runtime.listening(dir.path(), "st", None);
    let run = runtime.orbe(dir.path(), &["get", "@led1", "--session", "st"]);
    assert_eq!((run.code, run.stdout.as_str()), (1, ""));
    assert_eq!(
        run.stderr,
        "error[no_session]: no session `st` is running\n  hint: run `orbe open --session st` to start it\n"
    );
    starting.kill().unwrap();
    starting.wait().unwrap();
}

#[test]
fn a_queued_command_whose_client_was_killed_does_not_run() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let session = ["--session", "k"];
    runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    let stepping = runtime.spawn(
        dir.path(),
        &[&["step", "600s", "--json"][..], &session].concat(),
    );
    std::thread::sleep(Duration::from_millis(300));
    let mut dead = [
        runtime.spawn(dir.path(), &[&["step", "5s"][..], &session].concat()),
        runtime.spawn(dir.path(), &[&["press", "@btn1"][..], &session].concat()),
    ];
    std::thread::sleep(Duration::from_millis(300));
    for child in &mut dead {
        child.kill().unwrap();
        child.wait().unwrap();
    }
    std::thread::sleep(Duration::from_millis(100));
    kill("-INT", stepping.id());
    let run = Run::new(stepping.wait_with_output().unwrap());
    let reached = ps(&run.json()["t_ms"]);

    let snapshot = runtime
        .orbe(
            dir.path(),
            &[&["snapshot", "--json"][..], &session].concat(),
        )
        .ok()
        .json();
    assert_eq!(
        ps(&snapshot["t_ms"]),
        reached,
        "the dead step moved no time"
    );
    runtime
        .orbe(dir.path(), &[&["press", "@btn1"][..], &session].concat())
        .ok();
    runtime
        .orbe(dir.path(), &[&["close"][..], &session].concat())
        .ok();
}

#[test]
fn a_working_folder_that_is_not_utf8_is_refused_before_anything_starts() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let odd = dir.path().join(OsStr::from_bytes(b"odd\xff"));
    fs::create_dir(&odd).unwrap();
    fs::copy(dir.path().join("scene.jsonc"), odd.join("scene.jsonc")).unwrap();
    let message = format!(
        "the working folder {} is not UTF-8, and the session process needs a UTF-8 path",
        odd.display()
    );
    let run = runtime.orbe(&odd, &["open", "--session", "u"]);
    assert_eq!(
        (run.code, run.stderr),
        (
            3,
            format!(
                "error[io_error]: {message}\n  hint: run `orbe` from a folder whose path is UTF-8\n"
            )
        )
    );
    let run = runtime.orbe(&odd, &["get", "@led1", "--session", "u", "--json"]);
    assert_eq!(run.code, 3);
    let envelope = run.json();
    assert_eq!(envelope["error"]["message"], message.as_str());
    assert!(runtime.daemons().is_empty(), "nothing started");
    assert!(runtime.sockets().is_empty());
}

#[test]
fn snapshot_shows_the_scene_from_the_folder_it_runs_in() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let root = dir.path();
    fs::create_dir_all(root.join("a/b")).unwrap();
    let run = runtime
        .orbe(
            &root.join("tests"),
            &["open", "../scene.jsonc", "--session", "v"],
        )
        .ok();
    assert!(
        run.stdout.starts_with("opened ../scene.jsonc at t=0: "),
        "{}",
        run.stdout
    );
    for (cwd, shown) in [
        (root.to_path_buf(), "scene.jsonc"),
        (root.join("tests"), "../scene.jsonc"),
        (root.join("a/b"), "../../scene.jsonc"),
    ] {
        let run = runtime.orbe(&cwd, &["snapshot", "--session", "v"]).ok();
        let first = run.stdout.lines().next().unwrap().to_string();
        assert_eq!(
            first,
            format!("t=0s  scene={shown}"),
            "from {}",
            cwd.display()
        );
        let json = runtime
            .orbe(&cwd, &["snapshot", "--json", "--session", "v"])
            .ok()
            .json();
        assert_eq!(json["data"]["scene"], shown);
    }
    runtime.orbe(root, &["close", "--session", "v"]).ok();
}

#[test]
fn a_refusal_the_client_makes_shows_the_state_the_process_reports() {
    let lines = "open\nstep 5ms\nget\n";
    let dir = project(lines);
    let runtime = Runtime::new();
    let tested = live::replies_in(&dir);
    for line in lines.lines().take(2) {
        let args: Vec<&str> = line.split(' ').collect();
        runtime
            .orbe(dir.path(), &[&args[..], &["--session", "n"]].concat())
            .ok();
    }
    let run = runtime.orbe(dir.path(), &["get", "--session", "n", "--json"]);
    assert_eq!(run.code, 2);
    let mut envelope = run.json();
    assert_eq!(envelope["state"], "paused", "{envelope}");
    let mut expected = tested[2].clone();
    envelope["session"] = Value::Null;
    expected["session"] = Value::Null;
    assert_eq!(envelope, expected);

    let run = runtime.orbe(dir.path(), &["get", "--session", "n"]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (
            2,
            "",
            "error[usage]: takes one ref, such as `@btn1`, or a world quantity, such as `light`; usage: get <ref> | get <quantity> | get serial | get <ref>.serial | get network[.<path>] | get network.mqtt <topic> | get network.mqtt.retained <topic>\n"
        )
    );

    let unknown = runtime
        .orbe(dir.path(), &["get", "@led1", "--session", "-x", "--json"])
        .json();
    assert_eq!(unknown["error"]["code"], "usage");
    assert!(
        unknown.get("state").is_none() && unknown.get("t_ms").is_none(),
        "no process told it the state: {unknown}"
    );
    runtime.orbe(dir.path(), &["close", "--session", "n"]).ok();
}

#[test]
fn a_session_another_version_started_names_that_version_and_asks_for_close() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let session = ["--session", "up"];
    runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    let version = runtime.state("up").join("version");
    assert_eq!(
        fs::read_to_string(&version).unwrap(),
        format!("{}\n", env!("CARGO_PKG_VERSION"))
    );
    fs::write(&version, "9.9.9\n").unwrap();
    let running = runtime.daemons();
    assert_eq!(running.len(), 1);

    let run = runtime.orbe(dir.path(), &["get", "@led1", "--session", "up"]);
    assert_eq!(
        run.stderr,
        "error[version_mismatch]: session `up` runs orbe 9.9.9\n  hint: run `orbe close --session up`\n"
    );
    assert_eq!(runtime.daemons(), running, "no second session starts");

    let opened = runtime.orbe(dir.path(), &[&["open"][..], &session].concat());
    assert_eq!(opened.code, 1, "{}{}", opened.stdout, opened.stderr);
    assert!(
        opened.stderr.contains("runs orbe 9.9.9"),
        "{}",
        opened.stderr
    );
    assert_eq!(runtime.daemons(), running);

    runtime
        .orbe(dir.path(), &[&["close"][..], &session].concat())
        .ok();
    assert!(runtime.daemons().is_empty());
    runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();
    assert_eq!(
        fs::read_to_string(&version).unwrap(),
        format!("{}\n", env!("CARGO_PKG_VERSION"))
    );
    runtime
        .orbe(dir.path(), &["get", "@led1", "--session", "up"])
        .ok();
    runtime
        .orbe(dir.path(), &[&["close"][..], &session].concat())
        .ok();
    assert!(!version.exists());
}

#[test]
fn a_socket_path_past_the_system_limit_is_refused_before_anything_starts() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let long = runtime.dir.path().join("d".repeat(100));
    fs::create_dir(&long).unwrap();
    let socket = long.join("orbe").join(folder(dir.path(), "s")).join("sock");
    let expected = format!(
        "error[io_error]: the socket path {} is {} bytes, and the system takes at most 107\n  hint: use a shorter `--session` name, or set XDG_RUNTIME_DIR to a shorter folder\n",
        socket.display(),
        socket.as_os_str().len()
    );
    for line in [&["open"][..], &["get", "@led1"]] {
        let run = Run::new(
            runtime
                .command(dir.path(), &[line, &["--session", "s"]].concat())
                .env("XDG_RUNTIME_DIR", &long)
                .output()
                .unwrap(),
        );
        assert_eq!(
            (run.code, run.stderr.as_str()),
            (3, expected.as_str()),
            "{line:?}"
        );
    }
    assert!(runtime.daemons().is_empty());
    let left = fs::read_dir(long.join("orbe")).unwrap().count();
    assert_eq!(left, 0, "a refused start leaves no session");
}

#[test]
fn close_on_a_crashed_session_removes_its_socket() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime.orbe(dir.path(), &["open", "--session", "j"]).ok();
    kill_daemon(&runtime);
    let run = runtime.orbe(dir.path(), &["close", "--session", "j"]).ok();
    assert_eq!(
        (run.stdout.as_str(), run.stderr.as_str()),
        (
            "removed the socket of a process that ended without closing\n",
            ""
        )
    );
    assert_eq!(
        fs::read_dir(runtime.sessions()).unwrap().count(),
        0,
        "socket and empty log gone"
    );
    let run = runtime.orbe(dir.path(), &["close", "--session", "j"]);
    assert_eq!(run.code, 1);
    assert!(
        run.stderr.starts_with("error[no_session]: "),
        "{}",
        run.stderr
    );
}

/// A name counts in the project it was given in, for every command and from any folder there.
#[test]
fn one_session_name_in_two_projects_is_two_sessions() {
    let (one, two) = (project("open\n"), project("open\n"));
    let runtime = Runtime::new();
    let hand = |dir: &Path, words: &str| {
        let args: Vec<&str> = words.split(' ').collect();
        runtime.orbe(dir, &[&args[..], &["--session", "hand"]].concat())
    };
    hand(one.path(), "open").ok();
    let missing = hand(two.path(), "get @led1");
    assert_eq!(
        missing.stderr,
        format!(
            "error[no_session]: no session `hand` is running in this project; one runs in {}\n  hint: run the command there to reach it, or run `orbe open --session hand` to start one here\n",
            one.path().display()
        )
    );
    hand(two.path(), "open").ok();
    assert_eq!(runtime.sockets(), ["hand/sock", "hand/sock"]);
    let inside = one.path().join("tests");
    for words in [
        "step 100ms",
        "press @btn1",
        "step 10ms",
        "expect @led1 lit",
        "get @led1",
        "release @btn1",
        "play",
        "pause",
        "render --out ../r.png",
    ] {
        hand(&inside, words).ok();
    }
    let shown = hand(&inside, "snapshot --json").ok().json();
    assert_eq!(shown["session"], "hand");
    let other = runtime
        .command(two.path(), &["snapshot", "--json"])
        .env("ORBE_SESSION", "hand")
        .output();
    assert_eq!(Run::new(other.unwrap()).json()["t_ms"], 0.0);
    hand(&inside, "close").ok();
    assert_eq!(hand(&inside, "close").code, 1, "the other project's stays");
    hand(two.path(), "close").ok();

    // An older orbe's session has only its short name, and any folder reaches it.
    let mut old = runtime.listening(two.path(), "hand", None);
    hand(one.path(), "open").ok();
    assert_eq!(runtime.daemons(), [old.id()]);
    hand(two.path(), "close").ok();
    old.wait().unwrap();
}

/// How a name looks says nothing: one that ends as orbe's own do counts in its project. One
/// orbe did make reaches its session from anywhere, and in its project after a crash too.
#[test]
fn only_a_name_orbe_made_reaches_another_project() {
    let (one, two) = (project("open\n"), project("open\n"));
    fs::copy(one.path().join("scene.jsonc"), one.path().join("b.jsonc")).unwrap();
    let runtime = Runtime::new();
    for dir in [&one, &two] {
        let named = ["open", "--session", "fix-b310c8a2"];
        runtime.orbe(dir.path(), &named).ok();
    }
    assert_eq!(runtime.daemons().len(), 2);
    for dir in [&one, &two] {
        runtime.orbe(dir.path(), &["close", "--all"]).ok();
    }
    runtime.orbe(one.path(), &["open", "b.jsonc"]).ok();
    let own = runtime.sockets()[0].replace("/sock", "");
    runtime
        .orbe(two.path(), &["get", "@led1", "--session", &own])
        .ok();
    kill_daemon(&runtime);
    let close = runtime.orbe(one.path(), &["close", "--session", &own]).ok();
    assert!(close.stdout.starts_with("removed the socket"));
}

/// `close --all` closes the sessions of the project it runs in, named or not, and leaves those
/// of another project open, naming them.
#[test]
fn close_all_closes_this_projects_sessions_and_names_the_others() {
    let mine = project("open\n");
    let theirs = project("open\n");
    let runtime = Runtime::new();
    runtime.orbe(mine.path(), &["open"]).ok();
    runtime
        .orbe(mine.path(), &["open", "--session", "mine2"])
        .ok();
    runtime
        .orbe(theirs.path(), &["open", "--session", "theirs"])
        .ok();
    let run = runtime.orbe(mine.path(), &["close", "--all"]).ok();
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{}", run.stdout);
    assert!(
        lines.contains(&"mine2: closed at t=0s; this session saw no warnings"),
        "{}",
        run.stdout
    );
    assert_eq!(
        lines[2],
        format!(
            "still open in other projects: theirs ({at}); close one with `orbe close --session theirs` in {at}",
            at = theirs.path().display()
        )
    );
    let left = runtime.orbe(theirs.path(), &["snapshot", "--session", "theirs"]);
    assert_eq!(left.code, 0, "{}{}", left.stdout, left.stderr);

    let run = runtime
        .orbe(mine.path(), &["close", "--all", "--json"])
        .ok();
    let envelope: serde_json::Value = serde_json::from_str(&run.stdout).unwrap();
    assert_eq!(envelope["data"]["sessions"], serde_json::json!([]));
    assert_eq!(envelope["data"]["others"], serde_json::json!(["theirs"]));
    let run = runtime.orbe(mine.path(), &["close", "--all"]).ok();
    assert!(
        run.stdout.starts_with(
            "no sessions of this project are running\nstill open in other projects: theirs ("
        ),
        "{}",
        run.stdout
    );
    runtime.orbe(theirs.path(), &["close", "--all"]).ok();
    wait_until("every closed process ends", || runtime.daemons().is_empty());
}

#[test]
fn close_all_reports_an_entry_it_cannot_remove_as_what_it_is() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime
        .orbe(dir.path(), &["open", "--session", "dead"])
        .ok();
    kill_daemon(&runtime);
    let folder = runtime.state("d").join("sock");
    fs::create_dir_all(&folder).unwrap();
    let refused = format!(
        "d: error[io_error]: {shown} is a folder, not the socket of session `d`\n  hint: remove it with `rm -r {shown}`\n",
        shown = folder.display()
    );
    let run = runtime.orbe(dir.path(), &["close", "--all"]);
    assert_eq!(run.code, 3);
    assert_eq!(
        run.stdout,
        format!("{refused}dead: removed the socket of a process that ended without closing\n")
    );
    let run = runtime.orbe(dir.path(), &["close", "--all"]);
    assert_eq!((run.code, run.stdout), (3, refused));
    fs::remove_dir(&folder).unwrap();
    let run = runtime.orbe(dir.path(), &["close", "--all"]).ok();
    assert_eq!(run.stdout, "no sessions are running\n");
}

#[test]
fn with_no_scene_above_the_no_session_hint_asks_for_the_scene_path() {
    let empty = tempfile::tempdir().unwrap();
    let runtime = Runtime::new();
    let run = runtime.orbe(empty.path(), &["get", "@led1", "--session", "x"]);
    assert_eq!(run.code, 1);
    assert_eq!(
        run.stderr,
        "error[no_session]: no session `x` is running\n  hint: run `orbe open path/to/scene.jsonc --session x` to start it; no scene.jsonc is in this folder or above\n"
    );
}

#[test]
fn a_session_at_its_stop_answers_reads_and_refuses_inputs_with_ended() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let session = ["--session", "end"];
    let run = runtime
        .command(dir.path(), &[&["open"][..], &session].concat())
        .env("ORBE_TEST_STOP", "50ms")
        .output()
        .unwrap();
    Run::new(run).ok();
    let stepped = runtime
        .orbe(
            dir.path(),
            &[&["step", "50ms", "--json"][..], &session].concat(),
        )
        .ok()
        .json();
    assert_eq!(stepped["state"], "stopped");
    for read in [
        &["get", "@led1"][..],
        &["expect", "@led1", "off"],
        &["snapshot"],
    ] {
        let run = runtime.orbe(dir.path(), &[read, &session].concat()).ok();
        assert!(!run.stdout.is_empty(), "{read:?}");
    }
    let state = runtime
        .orbe(
            dir.path(),
            &[&["get", "@led1", "--json"][..], &session].concat(),
        )
        .ok()
        .json();
    assert_eq!(
        (&state["state"], &state["t_ms"]),
        (&"stopped".into(), &50.0.into())
    );
    let hint = "  hint: run `orbe open --session end` to start again\n";
    for (line, message) in [
        (&["press", "@btn1"][..], "the session has ended"),
        (&["step", "1ms"], "the session reached its 50ms stop"),
    ] {
        let run = runtime.orbe(dir.path(), &[line, &session].concat());
        assert_eq!(
            (run.code, run.stdout),
            (1, format!("error[ended]: {message}\n{hint}")),
            "{line:?}"
        );
    }
    assert_eq!(runtime.daemons().len(), 1, "the process stays at its stop");
    let run = runtime
        .orbe(dir.path(), &[&["close"][..], &session].concat())
        .ok();
    assert_eq!(
        run.stdout,
        "closed at t=50ms; this session saw no warnings\n"
    );
}

#[test]
fn close_all_ends_every_session_and_removes_stale_sockets() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime
        .orbe(dir.path(), &["open", "--session", "dead"])
        .ok();
    kill_daemon(&runtime);
    runtime.orbe(dir.path(), &["open", "--session", "a"]).ok();
    runtime.orbe(dir.path(), &["open"]).ok();
    let sockets = runtime.sockets();
    assert_eq!(sockets.len(), 3, "{sockets:?}");
    let default = sockets
        .iter()
        .find(|s| !["a/sock", "dead/sock"].contains(&s.as_str()))
        .unwrap();
    let folder = dir
        .path()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .trim_start_matches('.')
        .to_string();
    let hash = default
        .strip_prefix(&format!("{folder}-"))
        .and_then(|rest| rest.strip_suffix("/sock"))
        .unwrap_or_else(|| panic!("{default} is not the project folder's name and a hash"));
    assert!(
        hash.len() == 8 && hash.chars().all(|c| c.is_ascii_hexdigit()),
        "{default}"
    );

    let run = runtime.orbe(dir.path(), &["close", "--all"]).ok();
    let name = default.strip_suffix("/sock").unwrap();
    let mut lines: Vec<String> = vec![
        "a: closed at t=0s; this session saw no warnings".into(),
        "dead: removed the socket of a process that ended without closing".into(),
        format!("{name}: closed at t=0s; this session saw no warnings"),
    ];
    lines.sort();
    assert_eq!(run.stdout, format!("{}\n", lines.join("\n")));
    wait_until("every closed process ends", || runtime.daemons().is_empty());
    assert!(runtime.sockets().is_empty());
    let run = runtime.orbe(dir.path(), &["close", "--all"]).ok();
    assert_eq!(run.stdout, "no sessions are running\n");
}

#[test]
fn two_projects_in_one_git_repo_get_their_own_sessions() {
    let repo = tempfile::tempdir().unwrap();
    fs::create_dir(repo.path().join(".git")).unwrap();
    let a = repo.path().join("a");
    let b = repo.path().join("b");
    for dir in [&a, &b] {
        common::copy_dir(project("open\n").path(), dir);
    }
    let runtime = Runtime::new();
    runtime.orbe(&a, &["open"]).ok();
    runtime.orbe(&a, &["step", "10ms"]).ok();
    runtime.orbe(&b, &["open"]).ok();
    let mut sockets = runtime.sockets();
    sockets.sort();
    assert_eq!(sockets.len(), 2, "{sockets:?}");
    assert!(
        sockets[0].starts_with("a-") && sockets[1].starts_with("b-"),
        "{sockets:?}"
    );

    let run = runtime.orbe(&a.join("tests"), &["snapshot"]).ok();
    assert!(run.stdout.starts_with("t=10ms "), "{}", run.stdout);
    let run = runtime.orbe(&b, &["snapshot"]).ok();
    assert!(run.stdout.starts_with("t=0s "), "{}", run.stdout);

    let outside = repo.path().join("notes");
    fs::create_dir(&outside).unwrap();
    let run = runtime.orbe(&outside, &["open", "../a/scene.jsonc"]).ok();
    assert!(run.stdout.starts_with("opened "), "{}", run.stdout);
    let folder = repo.path().file_name().unwrap().to_str().unwrap();
    let folder = folder.trim_start_matches('.');
    assert!(
        runtime
            .sockets()
            .iter()
            .any(|s| s.starts_with(&format!("{folder}-"))),
        "outside a project the git root names the session: {:?}",
        runtime.sockets()
    );
    runtime.orbe(&a, &["close", "--all"]).ok();
}

fn no_session(name: &str) -> String {
    format!(
        "error[no_session]: no session `{name}` is running\n  hint: run `orbe open --session {name}` to start it\n"
    )
}

#[test]
fn a_failed_open_leaves_no_socket_for_the_next_command() {
    let dir = project("open\n");
    fs::remove_dir_all(dir.path().join("parts/nano-board")).unwrap();
    let runtime = Runtime::new();
    let run = runtime.orbe(dir.path(), &["open", "--session", "miss"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("error[part_missing]"),
        "{}{}",
        run.stdout,
        run.stderr
    );
    assert!(
        runtime.sockets().is_empty(),
        "a failed open left a socket: {:?}",
        runtime.sockets()
    );
    let again = runtime.orbe(dir.path(), &["get", "@led1", "--session", "miss"]);
    assert_eq!(again.code, 1, "{}{}", again.stdout, again.stderr);
    assert_eq!(again.stderr, no_session("miss"), "{}", again.stdout);
    let retry = runtime.orbe(dir.path(), &["open", "--session", "miss"]);
    assert_eq!(retry.code, 1, "{}{}", retry.stdout, retry.stderr);
    assert!(
        retry.stdout.contains("error[part_missing]"),
        "{}{}",
        retry.stdout,
        retry.stderr
    );
    assert!(
        !format!("{}{}", retry.stdout, retry.stderr).contains("session_crashed"),
        "{}{}",
        retry.stdout,
        retry.stderr
    );
    assert!(
        runtime.sockets().is_empty(),
        "the retry left a socket: {:?}",
        runtime.sockets()
    );
}

#[test]
fn close_on_a_process_with_no_scene_changes_nothing_and_open_reaches_it() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let mut starting = runtime.listening(dir.path(), "ns", None);
    let pid = runtime.daemon();
    let run = runtime.orbe(dir.path(), &["close", "--all"]).ok();
    assert_eq!(
        run.stdout,
        "ns: no scene is open; its process is starting or ending\n"
    );
    assert_eq!(runtime.daemons(), [pid], "close --all leaves the process");
    for line in [&["close"][..], &["get", "@led1"]] {
        let run = runtime.orbe(dir.path(), &[line, &["--session", "ns"]].concat());
        assert_eq!(run.code, 1, "{line:?}");
        assert!(
            [run.stderr.as_str(), run.stdout.as_str()]
                .iter()
                .any(|out| out.ends_with(&no_session("ns"))),
            "{line:?}: {}{}",
            run.stdout,
            run.stderr
        );
        assert_eq!(runtime.daemons(), [pid], "{line:?} leaves the process");
        assert_eq!(runtime.sockets(), ["ns/sock"], "{line:?} leaves the socket");
    }
    let run = runtime.orbe(dir.path(), &["open", "--session", "ns"]).ok();
    assert!(
        run.stdout.starts_with("opened scene.jsonc at t=0: "),
        "{}",
        run.stdout
    );
    assert_eq!(runtime.daemons(), [pid], "the open reached that process");
    runtime.orbe(dir.path(), &["close", "--session", "ns"]).ok();
    assert!(starting.wait().unwrap().success(), "close ended it");
}

#[test]
fn a_process_with_no_scene_ends_on_its_own_while_commands_reach_it() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let mut starting = runtime.listening(dir.path(), "orphan", Some("500ms"));
    for _ in 0..30 {
        if starting.try_wait().unwrap().is_some() {
            break;
        }
        let run = runtime.orbe(dir.path(), &["get", "@led1", "--session", "orphan"]);
        assert_eq!((run.code, run.stderr), (1, no_session("orphan")));
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(starting.try_wait().unwrap().is_some(), "the process ended");
    assert!(runtime.sockets().is_empty(), "and removed its socket");
}

#[test]
fn open_reaches_the_process_it_started_while_another_shell_closes_in_a_loop() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let done = AtomicBool::new(false);
    let open = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                runtime.orbe(dir.path(), &["close", "--session", "oc"]);
            }
        });
        std::thread::sleep(Duration::from_millis(200));
        let open = runtime.orbe(dir.path(), &["open", "--session", "oc"]);
        done.store(true, Ordering::Relaxed);
        open
    });
    assert_eq!(open.code, 0, "{}{}", open.stdout, open.stderr);
    assert!(
        open.stdout.starts_with("opened scene.jsonc at t=0: "),
        "{}",
        open.stdout
    );
}

#[test]
fn opens_at_once_leave_only_the_listening_process_in_the_log() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let opens: Vec<_> = (0..4)
        .map(|_| runtime.spawn(dir.path(), &["open", "--session", "lg"]))
        .collect();
    for open in opens {
        let run = Run::new(open.wait_with_output().unwrap()).ok();
        assert!(run.stdout.starts_with("opened scene.jsonc at t=0: "));
    }
    runtime.daemon();
    assert_eq!(session_files(&runtime), ["lg"]);
    assert_eq!(
        state_files(&runtime, "lg"),
        ["lock", "log", "pid", "project", "scene", "sock", "version"]
    );
    let log = fs::read_to_string(runtime.state("lg").join("log")).unwrap();
    assert_eq!(log, "", "the log holds only the listening process's output");

    kill_daemon(&runtime);
    let run = runtime.orbe(dir.path(), &["get", "@led1", "--session", "lg"]);
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (
            4,
            "error[session_crashed]: the process of session `lg` ended without closing\n  hint: run `orbe open --session lg` to start it again\n"
        )
    );
    let state = runtime.state("lg");
    for name in ["sock", "lock", "log", "pid", "version"] {
        assert!(
            !state.join(name).exists(),
            "{name} stayed after the dead session was found"
        );
    }
}

#[test]
fn a_command_whose_process_ends_without_answering_is_told_so_and_open_starts_again() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime.orbe(dir.path(), &["open", "--session", "dr"]).ok();
    runtime
        .orbe(dir.path(), &["step", "5ms", "--session", "dr"])
        .ok();
    let pid = runtime.daemon();
    kill("-STOP", pid);
    let get = runtime.spawn(dir.path(), &["get", "@led1", "--session", "dr"]);
    let open = runtime.spawn(dir.path(), &["open", "--session", "dr"]);
    std::thread::sleep(Duration::from_millis(500));
    kill("-STOP", open.id());
    fs::remove_file(runtime.state("dr").join("sock")).unwrap();
    kill("-KILL", pid);

    let get = Run::new(get.wait_with_output().unwrap());
    kill("-CONT", open.id());
    assert_eq!(
        (get.code, get.stderr.as_str()),
        (
            4,
            "error[session_crashed]: the process of session `dr` ended before it answered\n  hint: run `orbe open --session dr` to start it again\n"
        )
    );
    let open = Run::new(open.wait_with_output().unwrap()).ok();
    assert!(
        open.stdout.starts_with("opened scene.jsonc at t=0: "),
        "{}",
        open.stdout
    );
    runtime.orbe(dir.path(), &["close", "--session", "dr"]).ok();
}

#[test]
fn the_test_stop_only_lowers_the_stop_and_a_refused_one_names_its_value() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let open = |stop: &str| {
        Run::new(
            runtime
                .command(dir.path(), &["open", "--session", "sm"])
                .env("ORBE_TEST_STOP", stop)
                .output()
                .unwrap(),
        )
    };
    let longer =
        "is longer than the 2-hour stop\n  hint: set ORBE_TEST_STOP to at most 7200s, or unset it";
    let shorter = "is shorter than 10ms, the shortest stop the engine runs for this scene\n  hint: set ORBE_TEST_STOP to at least 10ms, or unset it";
    for (stop, shown, refusal) in [
        ("8000s", "8000s", longer),
        ("7201s", "7201s", longer),
        ("0s", "0s", shorter),
        ("1ps", "1ps", shorter),
        ("9999us", "9.999ms", shorter),
        (
            "soon",
            "soon",
            "is not a duration: `soon` is not a time unit; use ps, ns, us, ms, s or min\n  hint: set ORBE_TEST_STOP to a duration such as 50ms, or unset it",
        ),
    ] {
        let run = open(stop);
        assert_eq!(
            (run.code, run.stdout),
            (
                2,
                format!("error[usage]: ORBE_TEST_STOP={shown} {refusal}\n")
            ),
            "{stop}"
        );
    }

    let run = runtime.orbe(dir.path(), &["open", "--session", "sm"]).ok();
    assert!(
        run.stdout.starts_with("opened scene.jsonc at t=0: "),
        "{}",
        run.stdout
    );
    let run = runtime.orbe(dir.path(), &["step", "7201s", "--session", "sm"]);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (
            1,
            "error[past_stop]: the step would end past the session's 2-hour stop\n  hint: the session has 7200s left; step at most that\n"
        )
    );

    open("10ms").ok();
    let run = runtime.orbe(dir.path(), &["step", "20ms", "--session", "sm"]);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (
            1,
            "error[past_stop]: the step would end past the session's 10ms stop\n  hint: the session has 10ms left; step at most that\n"
        )
    );
    runtime.orbe(dir.path(), &["close", "--session", "sm"]).ok();
}

/// The folder of the session a person names `name` in the project at `dir`.
fn folder(dir: &Path, name: &str) -> String {
    let dir = dir.canonicalize().unwrap();
    let hash = sha2::Sha256::digest(dir.as_os_str().as_encoded_bytes());
    let hash: String = hash[..4].iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{name}@{hash}")
}

fn session_files(runtime: &Runtime) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(runtime.sessions())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .map(|name| name.split('@').next().unwrap().to_string())
        .collect();
    names.sort();
    names
}

fn state_files(runtime: &Runtime, name: &str) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(runtime.state(name))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Session processes whose command line names `name`, from `orbe daemon --session=<name>`.
fn daemons_for(runtime: &Runtime, name: &str) -> Vec<u32> {
    let flag = format!("--session={name}@");
    runtime
        .daemons()
        .into_iter()
        .filter(|pid| {
            fs::read(format!("/proc/{pid}/cmdline"))
                .unwrap_or_default()
                .split(|byte| *byte == 0)
                .any(|arg| arg.starts_with(flag.as_bytes()))
        })
        .collect()
}

#[test]
fn opens_at_once_over_a_killed_process_share_one_session() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime
        .orbe(dir.path(), &["open", "--session", "race"])
        .ok();
    kill_daemon(&runtime);
    let opens: Vec<_> = (0..4)
        .map(|_| runtime.spawn(dir.path(), &["open", "--json", "--session", "race"]))
        .collect();
    let mut sessions = Vec::new();
    let mut scenes = Vec::new();
    for open in opens {
        let run = Run::new(open.wait_with_output().unwrap());
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
        let body = run.json();
        sessions.push(body["session"].as_str().unwrap().to_string());
        scenes.push(body["data"]["scene"].as_str().unwrap().to_string());
    }
    assert!(
        sessions.iter().all(|session| session == "race"),
        "{sessions:?}"
    );
    assert!(scenes.iter().all(|scene| scene == &scenes[0]), "{scenes:?}");
    // A start that finds the lock held exits at once, and its client uses the listener.
    // Count once the clients have returned, before a process that never opened a scene exits.
    std::thread::sleep(Duration::from_millis(1000));
    let found = daemons_for(&runtime, "race");
    assert_eq!(found.len(), 1, "session processes: {found:?}");
    runtime
        .orbe(dir.path(), &["close", "--session", "race"])
        .ok();
}

#[test]
fn opens_at_once_over_a_killed_process_leave_only_the_session_files() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    for round in 0..10 {
        runtime.orbe(dir.path(), &["open", "--session", "sl"]).ok();
        let pids = runtime.daemons();
        for &pid in &pids {
            kill("-KILL", pid);
        }
        wait_until("every session process is dead", || {
            pids.iter().all(|&pid| harness::gone(pid))
        });
        let opens: Vec<_> = (0..8)
            .map(|_| runtime.spawn(dir.path(), &["open", "--session", "sl"]))
            .collect();
        for open in opens {
            let run = Run::new(open.wait_with_output().unwrap()).ok();
            assert!(run.stdout.starts_with("opened scene.jsonc at t=0: "));
        }
        wait_until(
            &format!("round {round} leaves only the session's files"),
            || {
                session_files(&runtime) == ["sl"]
                    && state_files(&runtime, "sl")
                        == ["lock", "log", "pid", "project", "scene", "sock", "version"]
            },
        );
        runtime.orbe(dir.path(), &["close", "--session", "sl"]).ok();
    }
}

#[test]
fn anything_but_a_file_at_the_log_is_refused_before_anything_starts() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime.orbe(dir.path(), &["close", "--all"]).ok();
    let log = runtime
        .sessions()
        .join(folder(dir.path(), "nf"))
        .join("log");
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    for (what, remove, make) in [
        ("a folder", "rm -r", "mkdir"),
        ("a special file", "rm", "mkfifo"),
    ] {
        assert!(
            std::process::Command::new(make)
                .arg(&log)
                .status()
                .unwrap()
                .success()
        );
        let run = runtime.orbe(dir.path(), &["open", "--session", "nf"]);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr),
            (
                3,
                "",
                format!(
                    "error[io_error]: {shown} is {what}, not the log of session `nf`\n  hint: remove it with `{remove} {shown}`\n",
                    shown = log.display()
                )
            ),
            "{what}"
        );
        assert!(runtime.daemons().is_empty(), "{what}");
        assert_eq!(session_files(&runtime), ["nf"], "{what}");
        let _ = fs::remove_dir(&log);
        let _ = fs::remove_file(&log);
    }
}

#[test]
fn a_command_whose_process_crashed_while_another_shell_opened_again_says_so() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    runtime.orbe(dir.path(), &["open", "--session", "cr"]).ok();
    let stepping = runtime.spawn(dir.path(), &["step", "600s", "--session", "cr"]);
    wait_scheduled(runtime.daemon());
    kill("-STOP", stepping.id());
    kill_daemon(&runtime);
    runtime.orbe(dir.path(), &["open", "--session", "cr"]).ok();
    runtime
        .orbe(dir.path(), &["step", "1ms", "--session", "cr"])
        .ok();
    kill("-CONT", stepping.id());
    let run = Run::new(stepping.wait_with_output().unwrap());
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (
            4,
            "",
            "error[session_crashed]: the process of session `cr` ended before it answered; a new session `cr` is running\n  hint: run `orbe snapshot --session cr` to see it\n"
        )
    );
    let run = runtime
        .orbe(dir.path(), &["get", "@led1", "--json", "--session", "cr"])
        .ok()
        .json();
    assert_eq!(
        ps(&run["t_ms"]),
        1_000_000_000u64,
        "the new session is untouched"
    );
}

#[test]
fn close_all_after_a_refused_open_finds_nothing_and_exits_0() {
    let dir = project("open\n");
    fs::write(dir.path().join("bad.jsonc"), "{").unwrap();
    let runtime = Runtime::new();
    let run = runtime.orbe(dir.path(), &["open", "bad.jsonc", "--session", "ca"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(
        runtime.sockets().is_empty(),
        "a refused open left a socket: {:?}",
        runtime.sockets()
    );
    let run = runtime.orbe(dir.path(), &["close", "--all"]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (0, "no sessions are running\n", "")
    );
    assert!(runtime.daemons().is_empty(), "{:?}", runtime.daemons());
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the clock shows the request was read late"
)]
fn an_open_read_after_the_no_scene_wait_still_opens_on_the_process_it_started() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let started = std::time::Instant::now();
    let run = runtime
        .command(dir.path(), &["open", "--session", "late"])
        .env("ORBE_TEST_READ_DELAY", "5500ms")
        .output()
        .unwrap();
    let elapsed = started.elapsed();
    let run = Run::new(run).ok();
    assert!(
        run.stdout.starts_with("opened scene.jsonc at t=0: "),
        "{}",
        run.stdout
    );
    assert!(
        elapsed >= Duration::from_millis(5500),
        "the request was read late: {elapsed:?}"
    );
    assert_eq!(runtime.daemons().len(), 1);
    assert_eq!(session_files(&runtime), ["late"]);
    assert_eq!(
        state_files(&runtime, "late"),
        ["lock", "log", "pid", "project", "scene", "sock", "version"]
    );
    runtime
        .orbe(dir.path(), &["close", "--session", "late"])
        .ok();
}

#[test]
fn an_open_whose_every_process_ends_before_reading_it_says_how_many_times() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let run = runtime
        .command(dir.path(), &["open", "--session", "rd"])
        .env("ORBE_TEST_IDLE_TIMEOUT", "300ms")
        .env("ORBE_TEST_READ_DELAY", "3s")
        .output()
        .unwrap();
    let run = Run::new(run);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (
            4,
            "",
            "error[session_crashed]: the process of session `rd` ended before it answered `open`, 5 times\n"
        )
    );
    wait_until("every process ended", || runtime.daemons().is_empty());
    assert!(
        session_files(&runtime).is_empty(),
        "a start that ends removes its folder: {:?}",
        session_files(&runtime)
    );
}

/// A scene whose name starts with `-` reads as a flag, live and in a test file, and the error
/// names the `./` form. `--` before it opens it too.
#[test]
fn a_scene_named_like_a_flag_opens_as_dot_slash_or_after_dashes() {
    let dir = project("open -dash.jsonc\n");
    let root = dir.path();
    fs::copy(root.join("scene.jsonc"), root.join("-dash.jsonc")).unwrap();
    let runtime = Runtime::new();
    let refused = "`-dash.jsonc` is a flag, not a scene; write a scene named so as `./-dash.jsonc`; usage: open [<scene>]";
    let run = runtime.orbe(root, &["open", "-dash.jsonc"]);
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (2, format!("error[usage]: {refused}\n").as_str())
    );
    let tested = runtime.orbe(root, &["test"]);
    assert_eq!(tested.code, 2, "{}", tested.stdout);
    assert!(tested.stdout.contains(refused), "{}", tested.stdout);
    for scene in [&["./-dash.jsonc"][..], &["--", "-dash.jsonc"]] {
        let run = runtime.orbe(root, &[&["open"][..], scene].concat()).ok();
        assert!(run.stdout.contains("-dash.jsonc at t=0"), "{}", run.stdout);
        runtime.orbe(root, &["close"]).ok();
        fs::write(
            root.join("tests/a.test"),
            format!("open {}\nexpect @led1 off\n", scene.join(" ")),
        )
        .unwrap();
        runtime.orbe(root, &["test"]).ok();
    }
}

#[test]
fn check_on_a_missing_scene_uses_the_same_hint_as_open() {
    let runtime = Runtime::new();
    let dir = project("open\n");
    let text = "error[io_error]: no scene file at missing.jsonc\n  hint: write the scene, or name its path\n";
    let check = runtime.orbe(dir.path(), &["check", "missing.jsonc"]);
    assert_eq!(
        (check.code, check.stdout.as_str(), check.stderr.as_str()),
        (3, "", text)
    );
    let open = runtime.orbe(dir.path(), &["open", "missing.jsonc"]);
    assert_eq!(
        (open.code, open.stdout.as_str(), open.stderr.as_str()),
        (3, text, "")
    );
    let check_json = runtime.orbe(dir.path(), &["check", "missing.jsonc", "--json"]);
    assert_eq!(check_json.code, 3, "{}", check_json.stdout);
    let check_error = &check_json.json()["error"];
    let open_json = runtime.orbe(dir.path(), &["open", "missing.jsonc", "--json"]);
    assert_eq!(open_json.code, 3, "{}", open_json.stdout);
    let open_error = &open_json.json()["error"];
    assert_eq!(check_error, open_error);
    assert_eq!(check_error["code"], "io_error");
    assert_eq!(check_error["message"], "no scene file at missing.jsonc");
    assert_eq!(check_error["hint"], "write the scene, or name its path");
}

#[test]
fn a_step_over_the_wall_time_budget_stops_cleanly_and_continues() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let session = ["--session", "slow"];
    runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();

    let asked_ps = 1_000_000_000_000u64; // 1s
    let run = Run::new(
        runtime
            .command(
                dir.path(),
                &[&["step", "1s", "--json"][..], &session].concat(),
            )
            .env("ORBE_TEST_STEP_BUDGET", "15ms")
            .output()
            .unwrap(),
    );
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    let envelope = run.json();
    assert_eq!(envelope["ok"], false, "{envelope}");
    assert_eq!(envelope["state"], "paused", "{envelope}");
    assert_eq!(envelope["error"]["code"], "step_timeout", "{envelope}");
    let reached = ps(&envelope["t_ms"]);
    assert!(reached > 0 && reached < asked_ps, "{envelope}");

    let reached_text = orbe_session::Duration::from_ps(reached).to_string();
    let rest_text = orbe_session::Duration::from_ps(asked_ps - reached).to_string();
    let message = envelope["error"]["message"].as_str().unwrap();
    let hint = envelope["error"]["hint"].as_str().unwrap();
    assert!(message.contains(&format!("t={reached_text}")), "{message}");
    assert!(message.contains("1s"), "{message}");
    assert!(message.contains("real time"), "{message}");
    assert!(
        hint.contains(&format!("`orbe step {rest_text} --session slow`")),
        "{hint}"
    );

    // The session stays open and paused at `reached`, so reads and the follow-up step work.
    let get = runtime
        .orbe(
            dir.path(),
            &[&["get", "@nano.D13", "--json"][..], &session].concat(),
        )
        .ok()
        .json();
    assert_eq!(ps(&get["t_ms"]), reached);
    let snap = runtime
        .orbe(
            dir.path(),
            &[&["snapshot", "--json"][..], &session].concat(),
        )
        .ok()
        .json();
    assert_eq!(ps(&snap["t_ms"]), reached);
    assert_eq!(snap["state"], "paused");

    let finish = runtime
        .orbe(
            dir.path(),
            &[&["step", rest_text.as_str(), "--json"][..], &session].concat(),
        )
        .ok()
        .json();
    assert_eq!(ps(&finish["data"]["from_ms"]), reached);
    assert_eq!(ps(&finish["t_ms"]), asked_ps);

    // A second timed-out step from t > 0 reports text output cleanly too.
    let again = Run::new(
        runtime
            .command(dir.path(), &[&["step", "1s"][..], &session].concat())
            .env("ORBE_TEST_STEP_BUDGET", "15ms")
            .output()
            .unwrap(),
    );
    assert_eq!(again.code, 1, "{}{}", again.stdout, again.stderr);
    assert!(
        again
            .stdout
            .contains("error[step_timeout]: step stopped at t="),
        "{}",
        again.stdout
    );
    assert!(again.stdout.contains("of the 1s asked"), "{}", again.stdout);
    assert!(
        again.stdout.contains("hint: the session is paused at t="),
        "{}",
        again.stdout
    );

    runtime
        .orbe(dir.path(), &[&["close"][..], &session].concat())
        .ok();
}

#[test]
fn a_step_until_over_the_wall_time_budget_reports_unmet_and_continues() {
    let dir = project("open\n");
    let runtime = Runtime::new();
    let session = ["--session", "slow-until"];
    runtime
        .orbe(dir.path(), &[&["open"][..], &session].concat())
        .ok();

    let timeout_ps = 10_000_000_000_000u64; // 10s
    let run = Run::new(
        runtime
            .command(
                dir.path(),
                &[
                    &[
                        "step",
                        "--until",
                        "@led1",
                        "lit",
                        "--timeout",
                        "10s",
                        "--json",
                    ][..],
                    &session,
                ]
                .concat(),
            )
            .env("ORBE_TEST_STEP_BUDGET", "15ms")
            .output()
            .unwrap(),
    );
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    let envelope = run.json();
    assert_eq!(envelope["ok"], false, "{envelope}");
    assert_eq!(envelope["state"], "paused", "{envelope}");
    assert_eq!(envelope["error"]["code"], "step_timeout", "{envelope}");
    let reached = ps(&envelope["t_ms"]);
    assert!(reached > 0 && reached < timeout_ps, "{envelope}");

    let reached_text = orbe_session::Duration::from_ps(reached).to_string();
    let rest_text = orbe_session::Duration::from_ps(timeout_ps - reached).to_string();
    let message = envelope["error"]["message"].as_str().unwrap();
    let hint = envelope["error"]["hint"].as_str().unwrap();
    assert!(message.contains(&format!("t={reached_text}")), "{message}");
    assert!(message.contains("10s"), "{message}");
    assert!(hint.contains("not met yet"), "{hint}");
    assert!(
        hint.contains(&format!(
            "`orbe step --until @led1 lit --timeout {rest_text} --session slow-until`"
        )),
        "{hint}"
    );

    // Pressing the button and continuing with the suggested rest meets the condition.
    runtime
        .orbe(dir.path(), &[&["press", "@btn1"][..], &session].concat())
        .ok();
    let met = runtime
        .orbe(
            dir.path(),
            &[
                &[
                    "step",
                    "--until",
                    "@led1",
                    "lit",
                    "--timeout",
                    rest_text.as_str(),
                    "--json",
                ][..],
                &session,
            ]
            .concat(),
        )
        .ok()
        .json();
    assert_eq!(met["ok"], true, "{met}");
    assert!(ps(&met["t_ms"]) > reached, "{met}");

    runtime
        .orbe(dir.path(), &[&["close"][..], &session].concat())
        .ok();
}

/// Two scenes in one project keep separate sessions. The project's `scene.jsonc` opens in the
/// project's session, another scene in one of its own, and a command with no `--session`
/// reaches the one opened last while it runs. Each closes by its own name.
#[test]
fn two_scenes_in_one_project_keep_separate_sessions() {
    let dir = project("open\n");
    fs::copy(dir.path().join("scene.jsonc"), dir.path().join("dim.jsonc")).unwrap();
    let runtime = Runtime::new();
    runtime.orbe(dir.path(), &["open", "scene.jsonc"]).ok();
    let opened = runtime.orbe(dir.path(), &["open", "dim.jsonc"]).ok();
    let names: Vec<&str> = opened.stdout.split('`').skip(1).step_by(2).collect();
    let (own, project) = (names[0], names[1]);
    assert!(
        opened.stdout.lines().nth(1).unwrap().starts_with(&format!(
            "this scene has its own session, `{own}`, beside `{project}`; commands here reach `{own}`"
        )),
        "{}",
        opened.stdout
    );
    assert!(own.contains("-dim-"), "{own}");
    assert_eq!(runtime.daemons().len(), 2);

    runtime.orbe(dir.path(), &["step", "10ms"]).ok();
    let last = runtime
        .orbe(dir.path(), &["snapshot", "--json"])
        .ok()
        .json();
    assert_eq!(
        (&last["session"], &last["t_ms"]),
        (&own.into(), &10.0.into())
    );
    let first = runtime
        .orbe(dir.path(), &["snapshot", "--json", "--session", project])
        .ok()
        .json();
    assert_eq!(first["t_ms"], 0.0);

    // Opening the project's scene again makes its session the one commands reach.
    runtime.orbe(dir.path(), &["open"]).ok();
    let now = runtime
        .orbe(dir.path(), &["snapshot", "--json"])
        .ok()
        .json();
    assert_eq!(now["session"], project);

    runtime.orbe(dir.path(), &["close", "--session", own]).ok();
    runtime
        .orbe(dir.path(), &["close", "--session", project])
        .ok();
    wait_until("both processes end", || runtime.daemons().is_empty());
}

/// A project nested in another, with an `orbe.jsonc` of its own, is a project apart:
/// `close --all` in the outer one leaves the inner one's session open and names it.
#[test]
fn close_all_leaves_a_nested_projects_session_open() {
    let outer = project("open\n");
    let inner = project("open\n");
    let child = outer.path().join("child");
    common::copy_dir(inner.path(), &child);
    for dir in [outer.path(), child.as_path()] {
        fs::write(dir.join("orbe.jsonc"), "{ \"format\": 1 }\n").unwrap();
    }
    let runtime = Runtime::new();
    runtime.orbe(outer.path(), &["open"]).ok();
    runtime.orbe(&child, &["open"]).ok();
    let run = runtime.orbe(outer.path(), &["close", "--all"]).ok();
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}", run.stdout);
    assert!(
        lines[1].starts_with("still open in other projects: child-"),
        "{}",
        run.stdout
    );
    runtime.orbe(&child, &["snapshot"]).ok();
    runtime.orbe(&child, &["close"]).ok();
    wait_until("both processes end", || runtime.daemons().is_empty());
}

/// Each scene that opens beside another session of its project names the others, whichever
/// scene opened first.
#[test]
fn a_scene_that_opens_beside_others_names_them() {
    let dir = project("open\n");
    for name in ["a.jsonc", "b.jsonc"] {
        fs::copy(dir.path().join("scene.jsonc"), dir.path().join(name)).unwrap();
    }
    let runtime = Runtime::new();
    let first = runtime.orbe(dir.path(), &["open", "a.jsonc"]).ok();
    assert_eq!(first.stdout.lines().count(), 1, "{}", first.stdout);
    let a = runtime
        .orbe(dir.path(), &["snapshot", "--json"])
        .ok()
        .json()["session"]
        .as_str()
        .unwrap()
        .to_string();

    let second = runtime.orbe(dir.path(), &["open", "b.jsonc"]).ok();
    let note = second.stdout.lines().nth(1).unwrap_or_default().to_string();
    let b = note.split('`').nth(1).unwrap().to_string();
    assert_eq!(
        note,
        format!(
            "this scene has its own session, `{b}`, beside `{a}`; commands here reach `{b}` until another scene opens, and `--session {a}` reaches the other"
        )
    );

    let third = runtime.orbe(dir.path(), &["open"]).ok();
    let note = third.stdout.lines().nth(1).unwrap_or_default().to_string();
    let project = note.split('`').nth(1).unwrap().to_string();
    let mut beside = [a.clone(), b.clone()];
    beside.sort();
    assert_eq!(
        note,
        format!(
            "this scene opens in the project's session, `{project}`, beside `{}` and `{}`; commands here reach `{project}` until another scene opens, and `--session <name>` reaches another",
            beside[0], beside[1]
        )
    );
    for name in [&a, &b, &project] {
        runtime.orbe(dir.path(), &["close", "--session", name]).ok();
    }
    wait_until("every process ends", || runtime.daemons().is_empty());
}
