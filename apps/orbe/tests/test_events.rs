//! What `orbe test` says about time: when an edge, a byte, an LED change or a diagnostic
//! happened, what a read right after an input shows, and serial as the firmware sent it.

mod live;
#[path = "registry_env.rs"]
mod registry_env;

use std::fs;

use live::{
    change, common, edit_scene, failed, orbe, project, ps, replies, replies_in, with_firmware,
};
use serde_json::Value;

const PRESS_THEN_D13: &str =
    "open\nstep 100ms\npress @btn1\nstep --until @nano.D13 high --timeout 50ms\n";

fn met_at(reply: &Value) -> u64 {
    reply["data"]["met_at_ms"]
        .as_f64()
        .map(|ms| (ms * 1e9).round() as u64)
        .unwrap_or_else(|| panic!("not met: {reply}"))
}

fn met_by(reply: &Value) -> u64 {
    reply["data"]["met_by_ms"]
        .as_f64()
        .map(|ms| (ms * 1e9).round() as u64)
        .unwrap_or_else(|| panic!("not met by a read: {reply}"))
}

#[test]
fn an_until_met_by_an_edge_ends_1ps_past_it_where_reads_show_it() {
    let dir = with_firmware(
        "pulse",
        "open\nstep --until @nano.D13 high --timeout 100ms\nget @nano.D13\nexpect @nano.D13 high\n",
    );
    let json = replies_in(&dir);
    let step = &json[1];
    assert_eq!(step["ok"], true, "{step}");
    let edge = change(step, "edge", "nano.D13");
    assert_eq!(edge["level"], "high");
    assert_eq!(met_at(step), ps(&edge["at_ms"]));
    assert_eq!(met_at(step), 76_093_500_000);
    assert_eq!(ps(&step["t_ms"]), 76_093_500_001u64, "1 ps past the edge");
    assert_eq!(json[2]["data"]["value"]["level"], "high", "{}", json[2]);
    assert_eq!(json[3]["ok"], true, "{}", json[3]);

    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}", run.stdout);
    assert!(
        run.stdout
            .contains("  t=76.1ms (from 0s), @nano.D13 high at 76.1ms\n"),
        "{}",
        run.stdout
    );
}

#[test]
fn an_until_met_by_an_edge_at_its_start_moves_past_it() {
    let json = replies_in(&with_firmware(
        "pulse",
        "open\nstep 76.0935ms\nget @nano.D13\nstep --until @nano.D13 high --timeout 1us\nget @nano.D13\n",
    ));
    assert_eq!(json[2]["data"]["value"]["level"], "low", "{}", json[2]);
    let until = &json[3];
    assert_eq!(until["ok"], true, "{until}");
    assert_eq!(met_at(until), 76_093_500_000);
    assert_eq!(ps(&until["t_ms"]), 76_093_500_001u64, "{until}");
    assert!(
        edges(until, "nano.D13").is_empty(),
        "the step before listed it: {until}"
    );
    assert_eq!(json[4]["data"]["value"]["level"], "high", "{}", json[4]);
}

#[test]
fn a_press_then_an_until_on_its_pin_agrees_with_expect() {
    let pressed = "open\nstep 10ms\npress @btn1\nstep --until @nano.D2 high\n";
    let json = replies(&format!("{pressed}expect @nano.D2 high\n"));
    assert_eq!(met_at(&json[3]), 10_000_000_000, "{}", json[3]);
    assert_eq!(ps(&json[3]["t_ms"]), 10_000_000_001u64, "{}", json[3]);
    assert_eq!(json[4]["ok"], true, "{}", json[4]);

    let (error, entry) = failed(&format!("{pressed}expect @nano.D2 low\n"));
    assert_eq!(error["code"], "expect_failed", "{entry}");
    assert_eq!(entry["actual"], "nano.D2 high", "{entry}");
}

#[test]
fn a_pin_condition_meets_at_the_edge_on_its_net_whatever_the_part_order_or_label() {
    let first = replies(PRESS_THEN_D13);
    let edge_at = ps(&change(&first[3], "edge", "nano.D13")["at_ms"]);
    assert_eq!(met_at(&first[3]), edge_at);

    let dir = project(PRESS_THEN_D13);
    edit_scene(
        &dir,
        "    \"nano\": { \"type\": \"nano-board\", \"firmware\": \"build/button.ino.hex\" },\n",
        "",
    );
    edit_scene(
        &dir,
        "\"type\": \"led-5mm\" },",
        "\"type\": \"led-5mm\" },\n    \"nano\": { \"type\": \"nano-board\", \"firmware\": \"build/button.ino.hex\" },",
    );
    let reordered = replies_in(&dir);
    assert_eq!(reordered[0]["data"]["parts"][5], "nano");
    assert_eq!(met_at(&reordered[3]), edge_at, "{}", reordered[3]);
    assert_eq!(
        ps(&change(&reordered[3], "edge", "nano.D13")["at_ms"]),
        edge_at,
        "an edge keeps its chip pin's name"
    );
    change(&reordered[3], "edge", "nano.D2");

    let other_label =
        replies("open\nstep 100ms\npress @btn1\nstep --until @r1.a high --timeout 50ms\n");
    assert_eq!(met_at(&other_label[3]), edge_at, "@r1.a shares D13's net");
}

#[test]
fn two_chip_pins_on_one_net_keep_their_own_names() {
    let dir = project("open\nstep 30ms\npress @btn1\nstep 5ms\n");
    edit_scene(
        &dir,
        "[\"nano.D13\", \"r1.a\"],",
        "[\"nano.D13\", \"r1.a\"],\n    [\"nano.D13\", \"nano.D3\"],",
    );
    let json = replies_in(&dir);
    let edges: Vec<(u64, &str)> = json[3]["data"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (ps(&c["at_ms"]), c["refs"][0].as_str().unwrap()))
        .collect();
    let mut unique = edges.clone();
    unique.dedup();
    assert_eq!(unique, edges, "no edge is named twice: {}", json[3]);
}

#[test]
fn a_serial_match_is_dated_by_the_read_that_found_it() {
    let dir = project("open\nstep 66.0745ms\nstep --until serial contains \"0\" --timeout 350us\n");
    fs::copy(
        common::repo().join("packages/engine/tests/firmware/sketch/serial_counter.hex"),
        dir.path().join("build/button.ino.hex"),
    )
    .unwrap();
    let json = replies_in(&dir);
    let step = &json[2];
    assert!(step["data"]["met_at_ms"].is_null(), "{step}");
    assert_eq!(met_by(step), ps(&step["t_ms"]), "{step}");
    assert_eq!(ps(&step["data"]["sent_at_ms"]), 66_219_375_000u64, "{step}");
    let byte = step["data"]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "serial")
        .unwrap_or_else(|| panic!("{step}"));
    assert_eq!(ps(&byte["by_ms"]), met_by(step), "{step}");
    assert!(byte["at_ms"].is_null(), "{byte}");
}

#[test]
fn a_failed_step_shows_the_changes_it_saw() {
    let dir = project("open\nstep 76ms\npress @btn1\nstep --until @led1.i > 1A --timeout 5ms\n");
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 1, "{}", run.stdout);
    assert!(
        run.stdout.contains("error[until_timeout]"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains(
            "\n    edges  nano.D2 1 (now high), nano.D13 1 (now high); `--edges` lists them\n"
        ),
        "{}",
        run.stdout
    );

    let run = orbe(dir.path(), &["test", "--json"]);
    let entry = &run.json()["data"]["tests"][0];
    assert_eq!(
        entry["data"]["edge_counts"][0]["refs"][0], "nano.D2",
        "{entry}"
    );
}

#[test]
fn an_led_change_is_labeled_as_sampled_at_the_slice_end() {
    let json = replies("open\nstep 76ms\npress @btn1\nstep 5ms\n");
    // The session is older than 20 ms, so the average over the last 20 ms passes `dim` first.
    let led = change(&json[3], "led", "led1");
    assert_eq!(led["state"], "dim", "{led}");
    assert_eq!(ps(&led["by_ms"]), 79_000_000_000u64, "{led}");
    assert!(led["at_ms"].is_null(), "{led}");

    let dir = project("open\nstep 76ms\npress @btn1\nstep 5ms\n");
    let run = orbe(dir.path(), &["test", "-v"]);
    assert!(
        run.stdout.contains("\n    by 79ms led1 dim, brightness=")
            && run.stdout.contains(" mA over 20ms\n"),
        "{}",
        run.stdout
    );
}

#[test]
fn a_read_right_after_an_input_agrees_with_itself() {
    let test = "open\nstep 1ms\npress @btn1\nget @nano.D2\nstep 1ms\nget @nano.D2\nrelease @btn1\nget @nano.D2\n";
    let json = replies(test);
    let read = |n: usize| {
        let value = &json[n]["data"]["value"];
        (
            value["level"].as_str().unwrap().to_string(),
            value["v"].as_f64().unwrap(),
        )
    };
    let (level, v) = read(3);
    assert!(level == "low" && v < 2.5, "at the press: {level} {v} V");
    let (level, v) = read(5);
    assert!(level == "high" && v > 2.5, "a step later: {level} {v} V");
    let (level, v) = read(7);
    assert!(level == "high" && v > 2.5, "at the release: {level} {v} V");

    let dir = project(test);
    let run = orbe(dir.path(), &["test", "-v"]);
    assert!(
        run.stdout
            .contains("\n  pressed btn1 at t=1ms; reads show it after t=1ms\n"),
        "{}",
        run.stdout
    );
}

fn hot(test: &str) -> tempfile::TempDir {
    let dir = project(test);
    edit_scene(&dir, "\"resistance\": \"220\"", "\"resistance\": \"10\"");
    dir
}

#[test]
fn no_diagnostics_fails_while_a_part_is_over_its_rating_now() {
    let dir = hot(
        "open\nstep 100ms\npress @btn1\nstep 9ms\nexpect @led1.i > 60mA\nexpect no diagnostics\n",
    );
    let run = orbe(dir.path(), &["test", "--json"]);
    assert_eq!(run.code, 1, "{}", run.stdout);
    let entry = &run.json()["data"]["tests"][0];
    assert_eq!(entry["line"], 6, "{entry}");
    assert!(
        entry["actual"].as_str().unwrap().contains("rating.current"),
        "{entry}"
    );
}

#[test]
fn a_step_reports_the_diagnostics_that_arose_during_it() {
    let dir = hot("open\nstep 100ms\npress @btn1\nstep 100ms\n");
    let json = replies_in(&dir);
    let codes: Vec<&str> = json[3]["data"]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kind"] == "diagnostic")
        .map(|c| c["diagnostic"]["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"rating.current"), "{}", json[3]);
    assert!(json[1]["data"]["changes"].as_array().unwrap().is_empty());

    let run = orbe(dir.path(), &["test", "-v"]);
    assert!(
        run.stdout
            .contains("warning[rating.current] led1.i averages "),
        "{}",
        run.stdout
    );
}

#[test]
fn serial_contains_searches_everything_since_open() {
    // A second of this sketch is more than the 4096-byte serial frame. "ready" is printed
    // before that flood, and the search has to find it in the whole log.
    let dir = with_firmware(
        "flood",
        "open\nstep 100ms\nexpect serial contains \"ready\"\nstep 1s\nexpect serial contains \"ready\"\n",
    );
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}", &run.stdout[..run.stdout.len().min(2000)]);
}

#[test]
fn a_failed_serial_match_shows_a_short_actual() {
    let dir = with_firmware("flood", "open\nstep 1s\nexpect serial contains \"nope\"\n");
    let run = orbe(dir.path(), &["test", "--json"]);
    assert_eq!(run.code, 1, "{}", &run.stdout[..run.stdout.len().min(2000)]);
    let actual = run.json()["data"]["tests"][0]["actual"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(actual.len() < 400, "{actual}");
    assert!(actual.contains(" bytes"), "{actual}");
    assert!(
        actual.contains("0123456789\\r\\n"),
        "it ends with the latest output: {actual}"
    );
}

#[test]
fn serial_is_decoded_as_utf8() {
    let dir = with_firmware(
        "utf8",
        "open\nstep 200ms\nexpect serial contains \"café ok\"\nsnapshot\n",
    );
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}", run.stdout);
    assert!(
        run.stdout.contains("\n  serial  \"café ok\"\n"),
        "{}",
        run.stdout
    );
}

/// A printed amount is rounded to three digits, and a condition compares the full number. So a
/// check on the amount passes, or its failure prints the digits that tell the two apart.
#[test]
fn every_number_a_reply_prints_reads_back_in_a_condition() {
    let dir = project("open\nget @led1.i\n");
    let run = orbe(dir.path(), &["test", "-v"]);
    let printed = run
        .stdout
        .lines()
        .find_map(|l| l.strip_prefix("  led1.i "))
        .unwrap_or_else(|| panic!("{}", run.stdout))
        .to_string();
    let amount = printed.replace(' ', "");
    for op in ["<=", ">="] {
        let dir = project(&format!("open\nexpect @led1.i {op} {amount}\n"));
        let run = orbe(dir.path(), &["test"]);
        assert!(
            run.code == 0
                || (run.stdout.contains("actual:   led1.i = ")
                    && !run
                        .stdout
                        .contains(&format!("actual:   led1.i = {printed}\n"))),
            "{}",
            run.stdout
        );
    }
}

#[test]
fn serial_keeps_a_current_the_sketch_printed() {
    // One long step lists pin edges first and drops the serial line. Short steps leave room
    // for the line in the step that receives it. The sketch starts 66.0745 ms after power-on.
    // A byte shows at the first accepted solver step after its stop bit, and once the line is
    // quiet that step can be 10 ms on.
    let mut script = String::from("open\nstep 66.0745ms\n");
    for _ in 0..150 {
        script.push_str("step 100us\n");
    }
    script.push_str("expect serial contains \"I=0.25 A\"\nsnapshot\n");
    let dir = with_firmware("amp", &script);
    let json = replies_in(&dir);
    let texts: Vec<&str> = json
        .iter()
        .filter_map(|reply| reply["data"]["changes"].as_array())
        .flatten()
        .filter(|change| change["kind"] == "serial")
        .map(|change| change["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts.concat(), "I=0.25 A\r\n");
    assert_eq!(
        json.last().unwrap()["data"]["serial"][0]["text"],
        "I=0.25 A"
    );
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}", run.stdout);
    assert!(run.stdout.contains("serial \"5\""), "{}", run.stdout);
    assert!(run.stdout.contains("serial \" A\""), "{}", run.stdout);
    assert!(
        run.stdout.contains("\n  serial  \"I=0.25 A\"\n"),
        "{}",
        run.stdout
    );
}

fn edges(reply: &Value, reference: &str) -> Vec<(u64, String)> {
    reply["data"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["refs"][0] == reference)
        .map(|c| (ps(&c["at_ms"]), c["level"].as_str().unwrap().to_string()))
        .collect()
}

#[test]
fn until_reads_its_condition_at_its_start_as_get_does() {
    let json = replies_in(&with_firmware(
        "pulse",
        "open\nstep 76.0935ms\nstep --until @nano.D13 low --timeout 0s\n",
    ));
    let until = &json[2];
    assert_eq!(until["ok"], true, "{until}");
    assert_eq!(met_at(until), 76_093_500_000);
    assert_eq!(ps(&until["t_ms"]), 76_093_500_000u64, "it takes no time");

    let json = replies("open\nstep 10ms\npress @btn1\nstep --until @nano.D2 high --timeout 0s\n");
    let until = &json[3];
    assert_eq!(until["error"]["code"], "until_timeout", "{until}");
    assert_eq!(until["data"]["check"]["actual"], "nano.D2 low", "{until}");
    assert_eq!(ps(&until["t_ms"]), 10_000_000_000u64, "it takes no time");
}

#[test]
fn an_until_whose_edge_ends_its_timeout_says_reads_show_it_after() {
    let dir = with_firmware(
        "pulse",
        "open\nstep --until @nano.D13 high --timeout 76.0935ms\nget @nano.D13\nstep 1ps\nget @nano.D13\n",
    );
    let json = replies_in(&dir);
    let until = &json[1];
    assert_eq!(until["ok"], true, "{until}");
    assert_eq!(met_at(until), 76_093_500_000);
    assert_eq!(ps(&until["t_ms"]), 76_093_500_000u64);
    assert_eq!(
        edges(until, "nano.D13"),
        [(76_093_500_000, "high".to_string())]
    );
    assert_eq!(
        json[2]["data"]["value"]["level"], "low",
        "a read at now shows the circuit just before the edge"
    );
    assert!(
        edges(&json[3], "nano.D13").is_empty(),
        "the next step does not list it again: {}",
        json[3]
    );
    assert_eq!(json[4]["data"]["value"]["level"], "high", "{}", json[4]);

    let run = orbe(dir.path(), &["test", "-v"]);
    assert!(
        run.stdout.contains(
            "  t=76.1ms (from 0s), @nano.D13 high at 76.1ms (reads show it after that)\n    edges  nano.D13 1 (now high); `--edges` lists them\n"
        ),
        "{}",
        run.stdout
    );
}

#[test]
fn a_sampled_until_says_by() {
    let dir = project("open\nstep 100ms\npress @btn1\nstep --until @led1 lit --timeout 50ms\n");
    let json = replies_in(&dir);
    let until = &json[3]["data"];
    assert_eq!(ps(&until["met_by_ms"]), 104_000_000_000u64, "{until}");
    assert!(until["met_at_ms"].is_null(), "{until}");
    let run = orbe(dir.path(), &["test", "-v"]);
    assert!(
        run.stdout
            .contains("  t=104ms (from 100ms), @led1 lit by 104ms\n"),
        "{}",
        run.stdout
    );
}

#[test]
fn a_serial_time_is_one_an_expect_of_the_text_passes_at() {
    let dir = with_firmware(
        "split",
        "open\nstep 66.3245ms\nstep --until serial contains \"é\" --timeout 1ms\nexpect serial contains \"é\"\n",
    );
    let json = replies_in(&dir);
    let until = &json[2];
    assert!(until["data"]["met_at_ms"].is_null(), "{until}");
    assert_eq!(met_by(until), 67_324_500_000, "{until}");
    assert_eq!(ps(&until["t_ms"]), 67_324_500_000u64, "{until}");
    assert_eq!(
        ps(&until["data"]["sent_at_ms"]),
        66_272_875_000u64,
        "{until}"
    );
    assert_eq!(json[3]["ok"], true, "{}", json[3]);
    let run = orbe(dir.path(), &["test", "-v"]);
    assert!(
        run.stdout.contains(
            "  t=67.3ms (from 66.3ms), serial contains \"é\" by 67.3ms (last byte sent from 66.3ms)\n"
        ),
        "{}",
        run.stdout
    );

    let dir = with_firmware("split", "open\nstep 66.3245ms\nstep 50us\n");
    let json = replies_in(&dir);
    let serial = json[2]["data"]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "serial")
        .unwrap_or_else(|| panic!("{}", json[2]));
    assert_eq!(
        *serial,
        serde_json::json!({
            "kind": "serial",
            "by_ms": 66.3745,
            "sent_at_ms": 66.272875,
            "refs": ["nano"],
            "port": "USART0",
            "text": "é",
        }),
        "{}",
        json[2]
    );
    let run = orbe(dir.path(), &["test", "-v"]);
    assert!(
        run.stdout
            .contains("\n    by 66.4ms serial \"é\" (last byte sent from 66.3ms)"),
        "{}",
        run.stdout
    );
}

#[test]
fn a_character_not_yet_whole_is_left_out_and_noted() {
    let dir = with_firmware(
        "split",
        "open\nstep 66.3245ms\nsnapshot\nexpect serial contains \"é\"\n",
    );
    let json = replies_in(&dir);
    let snapshot = &json[2]["data"];
    assert_eq!(
        snapshot["serial"],
        serde_json::json!([{ "refs": ["nano"], "port": "USART0", "text": "", "held": 1 }]),
        "{snapshot}"
    );
    assert_eq!(
        json[3]["data"]["actual"],
        "serial \"\" (1 byte of a character held until the rest arrives); serial can reach orbe up to one step (10ms) late",
        "{}",
        json[3]
    );
    let run = orbe(dir.path(), &["test", "-v"]);
    assert!(
        run.stdout
            .contains("\n  serial  \"\" (1 byte of a character held until the rest arrives)\n"),
        "{}",
        run.stdout
    );
}

#[test]
fn serial_contains_matches_the_text_a_reply_shows() {
    let dir = with_firmware(
        "split",
        "open\nstep 111ms\nexpect serial contains \"|bad��|\"\n",
    );
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}", run.stdout);
}

#[test]
fn a_level_on_a_pin_the_engine_does_not_simulate_says_so() {
    let (expect, _) = failed("open\nexpect @nano.usb_serial.CTS high\n");
    let (get, _) = failed("open\nget @nano.usb_serial.CTS\n");
    assert_eq!(expect, get, "one reason for one pin");
    assert_eq!(expect["message"], "`nano.usb_serial.CTS` is not simulated");
    let hint = expect["hint"].as_str().unwrap();
    let named = hint
        .split('`')
        .nth(1)
        .unwrap_or_else(|| panic!("the hint names no read: {hint}"));
    let json = replies(&format!("open\nget {named}\nexpect {named} low\n"));
    assert_eq!(json[1]["ok"], true, "{hint}: {}", json[1]);
    assert!(
        json[2]["error"]["code"] != "no_reading",
        "{hint}: {}",
        json[2]
    );
}

/// Two boards that print at the same time. Their bytes interleave on the bench's clock, and each
/// board keeps a text of its own.
#[test]
fn two_boards_that_print_at_once_each_keep_their_own_serial() {
    let dir = project(
        "open\n\
         step 100ms\n\
         expect serial contains \"hello from left\"\n\
         expect @left.serial contains \"hello from left\"\n\
         expect @right.serial contains \"hello from right\"\n\
         expect @right.serial not contains \"left\"\n\
         snapshot\n",
    );
    for side in ["left", "right"] {
        let hex = format!("apps/orbe/tests/firmware/greet_{side}/greet_{side}.hex");
        fs::copy(
            common::repo().join(hex),
            dir.path().join(format!("build/{side}.hex")),
        )
        .unwrap();
    }
    fs::write(
        dir.path().join("scene.jsonc"),
        r#"{
  "format": 4,
  "parts": {
    "left": { "type": "nano-board", "firmware": "build/left.hex" },
    "right": { "type": "nano-board", "firmware": "build/right.hex" },
    "usb1": { "type": "usb-cable-mini-b" },
    "usb2": { "type": "usb-cable-mini-b" },
  },
  "layout": {
    "left": { "at": [0, 0, 0] },
    "right": { "at": [60, 0, 0] },
    "usb1": { "mate": "left.usb" },
    "usb2": { "mate": "right.usb" },
  },
  "ground": "left.GND",
  "wires": [["left.GND", "right.GND"]],
}
"#,
    )
    .unwrap();
    let json = replies_in(&dir);
    assert!(json.iter().all(|reply| reply["ok"] == true), "{json:?}");
    let sent = |side: &str| -> String {
        json[1]["data"]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "serial" && c["refs"] == serde_json::json!([side]))
            .map(|c| c["text"].as_str().unwrap())
            .collect()
    };
    assert_eq!(sent("left"), "hello from left\r\n");
    assert_eq!(sent("right"), "hello from right\r\n");
    let port = |side: &str| {
        serde_json::json!({
            "refs": [side],
            "port": "USART0",
            "text": format!("hello from {side}"),
            "held": 0,
        })
    };
    assert_eq!(
        json[6]["data"]["serial"],
        serde_json::json!([port("left"), port("right")])
    );

    fs::write(
        dir.path().join("tests/a.test"),
        "open\nstep 100ms\nexpect @left.serial contains \"right\"\n",
    )
    .unwrap();
    let run = orbe(dir.path(), &["test", "-v"]);
    assert!(
        run.stdout
            .contains(" left serial \"hello from left\\r\\n\" ("),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains(" right serial \"hello from right\\r\\n\" ("),
        "{}",
        run.stdout
    );
    let said = "left serial \"hello from left\\r\\n\"";
    assert!(
        run.stdout.contains(said) || run.stderr.contains(said),
        "{}",
        run.stdout
    );
}
