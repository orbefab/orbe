//! `orbe step --chip-time`, which lists the functions that took the chip's time.

#![cfg(target_os = "linux")]

use std::fs;

use serde_json::Value;
use tempfile::TempDir;

use crate::harness::Runtime;
use crate::live;

/// A Nano that runs the sketch `name`, with the build's ELF.
fn nano(name: &str) -> TempDir {
    let dir = live::with_firmware(name, "");
    let elf = live::firmware(name).with_extension("elf");
    fs::copy(elf, dir.path().join("build/button.ino.elf")).unwrap();
    dir
}

#[test]
fn the_list_starts_with_the_function_that_wastes_the_time() {
    let dir = nano("waste");
    let runtime = Runtime::new();
    let run = |session: &str, words: &str| {
        let words = format!("{words} --session {session}");
        runtime
            .orbe(dir.path(), &words.split(' ').collect::<Vec<_>>())
            .ok()
    };
    for session in ["timed", "plain"] {
        run(session, "open");
        run(session, "step --until @nano.D7 high");
    }
    let step = "step 300ms --edges=nano.D7,nano.D13 --json";
    let mut timed = run("timed", &format!("{step} --chip-time")).json();
    let plain = run("plain", step).json();
    let times = timed["data"]
        .as_object_mut()
        .unwrap()
        .remove("chip_time")
        .unwrap();
    timed["session"] = plain["session"].clone();
    assert_eq!(timed, plain, "the list changes nothing of the run");

    let lines = times[0]["shares"].as_array().unwrap();
    let share = |line: &Value| line["share"].as_f64().unwrap();
    assert_eq!(lines[0]["name"], "waste");
    assert_eq!(lines[0]["within"][0]["name"], "sqrt");
    assert!((lines.iter().map(share).sum::<f64>() - 1.0).abs() < 1e-9);
    // How long the sketch held D7 high, interrupts included. The step starts with it high.
    let edges = plain["data"]["edges"].as_array().unwrap();
    let d7 = edges.iter().filter(|edge| edge["refs"][0] == "nano.D7");
    let end = plain["t_ms"].as_f64().unwrap();
    let mut high = vec![end - 300.0];
    high.extend(d7.map(|edge| edge["at_ms"].as_f64().unwrap()));
    high.push(end);
    let high: f64 = high.as_chunks().0.iter().map(|[up, down]| down - up).sum();
    let (held, listed) = (high / 300.0, share(&lines[0]));
    assert!(
        listed < held && listed > held - 0.02,
        "{listed} listed, {held} held"
    );

    // Before the condition holds, D13 blinks at its own pace.
    let text = run(
        "timed",
        "step --chip-time --until @nano.D13 low --timeout 50ms",
    )
    .stdout;
    let (_, list) = text
        .split_once("  chip time of nano, each function of the sketch with")
        .unwrap_or_else(|| panic!("{text}"));
    assert!(
        list.lines().nth(1).unwrap().contains("%  waste (sqrt "),
        "{text}"
    );
    // The chip waits in its bootloader for an upload after its reset button.
    run("timed", "press @nano.sw_reset");
    run("timed", "step 20ms");
    run("timed", "release @nano.sw_reset");
    for step in ["step 100ms", "step 500ms"] {
        let text = run("timed", &format!("{step} --chip-time")).stdout;
        assert!(text.contains("\n    100%  starting up\n"), "{text}");
    }
    for session in ["timed", "plain"] {
        run(session, "close");
    }
}

/// Each line names one function as the sketch writes it, also with others of the same name, and one
/// that calls a library 40 deep. The list comes whole after a reply that is too long to print.
#[test]
fn a_long_reply_ends_with_a_list_that_names_each_function() {
    let dir = nano("names");
    let runtime = Runtime::new();
    let run = |words: &str| {
        let words: Vec<&str> = words.split(' ').collect();
        runtime.orbe(dir.path(), &words).ok().stdout
    };
    run("open");
    run("step 100ms");
    let text = run("step 2s --edges --chip-time");
    let (reply, list) = text.split_once("\n  chip time of nano, ").unwrap();
    assert!(reply.contains(" more lines. All "), "{reply}");
    let lines: Vec<&str> = (list.lines().skip(1))
        .map(|line| line.split_once("%  ").unwrap().1)
        .map(|line| line.split(" (").next().unwrap())
        .collect();
    assert_eq!(
        lines[..6],
        [
            "paint",
            "Ball::move",
            "draw at names.ino:16",
            "lambda at names.ino:25",
            "Paddle::move",
            "draw at names.ino:17",
        ],
        "{list}"
    );
    run("close");
}

#[test]
fn a_list_with_no_names_says_what_it_needs() {
    let dir = nano("waste");
    let runtime = Runtime::new();
    let run = |words: &str| {
        let words: Vec<&str> = words.split(' ').collect();
        runtime.orbe(dir.path(), &words).ok().stdout
    };
    run("open");
    run("press @nano.sw_reset");
    run("step 10ms");
    let text = run("step 10ms --chip-time");
    assert!(
        text.contains("chip time of nano: it ran no code in this step"),
        "{text}"
    );
    run("release @nano.sw_reset");
    let elf = dir.path().join("build/button.ino.elf");
    let built = fs::read(&elf).unwrap();
    let find = |bytes: &[u8]| built.windows(bytes.len()).position(|b| b == bytes).unwrap();
    let says = |change: &dyn Fn(&mut Vec<u8>), why: &str| {
        let mut bytes = built.clone();
        change(&mut bytes);
        fs::write(&elf, bytes).unwrap();
        let text = run("step 10ms --chip-time");
        assert!(
            text.contains(&format!("chip time of nano: {why}")),
            "{text}"
        );
    };
    // `rjmp .-2`, the loop a sketch ends in, is in every build's code.
    says(
        &|elf| elf[find(&[0xFF, 0xCF])] = 0xFE,
        "button.ino.elf is from another build than the firmware that runs, so build again",
    );
    says(
        &|elf| elf[find(b".debug_info")] = b'x',
        "button.ino.elf does not say which functions are the sketch's, so build with debug info",
    );
    fs::remove_file(&elf).unwrap();
    let text = run("step 10ms --chip-time");
    let why = "to name the functions, keep the build's button.ino.elf beside button.ino.hex";
    assert!(text.contains(why), "{text}");
    run("close");
}
