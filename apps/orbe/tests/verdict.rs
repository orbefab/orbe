//! The build verdict end to end: what an `accept` entry covers, what `orbe check` and
//! `orbe test` count, and the test record `orbe sheet` reads.

use crate::live;

use std::fs;

use live::{edit_scene, orbe, project};
use tempfile::TempDir;

/// A Nano on its USB cable with a 7 V jack on `feed`, `nano_accept` as the Nano's `accept`
/// list when it is not empty, and `parts` and `wires` added to the scene.
fn nano_project(nano_accept: &str, feed: &str, parts: &str, wires: &str, test: &str) -> TempDir {
    let dir = project(test);
    let accept = if nano_accept.is_empty() {
        String::new()
    } else {
        format!(r#", "accept": {nano_accept}"#)
    };
    fs::write(
        dir.path().join("scene.jsonc"),
        format!(
            r#"{{
  "format": 4,
  "parts": {{
    "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex"{accept} }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "jack": {{ "type": "barrel-jack-dc21", "voltage": 7 }},
    {parts}
  }},
  "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }},
  "wires": [["jack.center", "{feed}"], ["jack.sleeve", "nano.GND"]{wires}]
}}
"#
        ),
    )
    .unwrap();
    dir
}

const SETTLE: &str = "open\nstep 10ms\nexpect @nano.5V high\n";

/// The problem lines of an `orbe test` verdict.
fn problems(stdout: &str) -> Vec<&str> {
    stdout
        .lines()
        .filter(|line| line.trim_start().starts_with("problem "))
        .collect()
}

/// D2 and D3 wired together in the scene take 7 V. An accept on D2 never reaches D3.
#[test]
fn a_pin_accept_leaves_a_pin_the_scene_wires_to_it_a_problem() {
    let dir = nano_project(
        r#"[{ "warning": "rating.voltage", "pin": "D2", "why": "D2 alone takes it." }]"#,
        "nano.D2",
        "",
        r#", ["nano.D2", "nano.D3"]"#,
        SETTLE,
    );
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    let problems = problems(&run.stdout);
    assert_eq!(problems.len(), 1, "{}", run.stdout);
    assert!(problems[0].contains("nano.D2, nano.D3"), "{}", run.stdout);
}

/// A 10 ohm load on 3V3 drives the CH340G into its current limit. `up_to` bounds the current
/// the regulator gives there, so 100 mA covers it and 30 mA does not.
#[test]
fn up_to_on_a_regulator_limit_bounds_the_current_it_gives() {
    let run_with = |up_to: &str| {
        let dir = nano_project(
            &format!(
                r#"[{{ "warning": "regulator.current_limit", "pin": "3V3", "why": "A 10 ohm load on 3V3.", "up_to": "{up_to}" }}]"#
            ),
            "nano.VIN",
            r#""rl": { "type": "resistor-axial", "resistance": "10" },"#,
            r#", ["rl.a", "nano.3V3"], ["rl.b", "nano.GND"]"#,
            SETTLE,
        );
        orbe(dir.path(), &["test"])
    };
    let wide = run_with("100mA");
    assert_eq!(wide.code, 0, "{}{}", wide.stdout, wide.stderr);
    assert!(
        wide.stdout.contains("1 accepted in the scene"),
        "{}",
        wide.stdout
    );
    let narrow = run_with("30mA");
    assert_eq!(narrow.code, 1, "{}{}", narrow.stdout, narrow.stderr);
    let problems = problems(&narrow.stdout);
    assert_eq!(problems.len(), 1, "{}", narrow.stdout);
    assert!(
        problems[0].contains("warning[regulator.current_limit]"),
        "{}",
        narrow.stdout
    );
}

/// `net.floating` is accepted by a pin on the floating net, and the other floating net stays
/// a problem.
#[test]
fn a_net_warning_is_accepted_by_a_pin_on_its_net() {
    let dir = nano_project(
        "",
        "nano.VIN",
        r#""r_float": { "type": "resistor-axial", "resistance": "10k", "accept": [{ "warning": "net.floating", "pin": "a", "why": "Left open on purpose." }] },"#,
        "",
        SETTLE,
    );
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    let problems = problems(&run.stdout);
    assert_eq!(problems.len(), 1, "{}", run.stdout);
    assert!(problems[0].contains("r_float.b"), "{}", run.stdout);
    assert!(!run.stdout.contains("raised by no test"), "{}", run.stdout);
}

/// A leaf chip's part-scoped warning is accepted by one of its pins, and `orbe check` counts
/// it accepted, in text and in JSON, never also as a problem.
#[test]
fn a_leaf_part_warning_is_accepted_and_check_counts_it_once() {
    let dir = nano_project(
        "",
        "nano.VIN",
        r#""u1": { "type": "atmega328p-dip28", "firmware": "build/button.ino.hex", "accept": [{ "warning": "scene.no_supply", "pin": "VCC", "why": "Left unpowered on purpose." }] },"#,
        r#", ["u1.GND", "nano.GND"]"#,
        SETTLE,
    );
    let check = orbe(dir.path(), &["check"]);
    assert_eq!(check.code, 0, "{}{}", check.stdout, check.stderr);
    let all = format!("{}{}", check.stdout, check.stderr);
    assert!(all.contains("accepted warning[scene.no_supply]"), "{all}");
    // The unpowered chip's open pin floats, which this test leaves as a problem.
    assert!(
        all.contains("1 build problem, 1 accepted in the scene"),
        "{all}"
    );

    let json = orbe(dir.path(), &["check", "--json"]).json();
    let data = &json["data"];
    assert_eq!(data["problems"], 1, "{json}");
    assert_eq!(data["orbe_limits"], 0, "{json}");
    assert_eq!(data["accepted"], 1, "{json}");
    let accepted = data["diagnostics"].as_array().unwrap().iter();
    let accepted: Vec<_> = accepted.filter(|d| d["accepted"] == true).collect();
    assert_eq!(accepted.len(), 1, "{json}");
    assert_eq!(accepted[0]["code"], "scene.no_supply", "{json}");
    assert!(
        data["summary"].as_str().unwrap().contains("1 accepted"),
        "{json}"
    );

    let run = orbe(dir.path(), &["test"]);
    assert!(
        run.stdout
            .contains("accepted     scene.no_supply on u1.VCC"),
        "{}",
        run.stdout
    );
    assert!(
        !problems(&run.stdout)
            .iter()
            .any(|line| line.contains("scene.no_supply")),
        "{}",
        run.stdout
    );
}

/// `orbe check` refuses an accept whose name a code's warnings are never about, and a code
/// no run raises.
#[test]
fn check_refuses_an_accept_that_can_never_match() {
    let dir = nano_project(
        r#"[{ "warning": "rating.voltage", "pin": "usb_serial", "why": "x" }, { "warning": "net.short", "pin": "5V", "why": "x" }]"#,
        "nano.VIN",
        "",
        "",
        SETTLE,
    );
    let run = orbe(dir.path(), &["check"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    let all = format!("{}{}", run.stdout, run.stderr);
    assert!(
        all.contains(
            "`rating.voltage` is about a pin or a quantity, and `accept` names `usb_serial`, a part"
        ),
        "{all}"
    );
    assert!(
        all.contains("`net.short` is not a warning a run raises"),
        "{all}"
    );
}

/// An LED wired from a pin to ground with no resistor fails a test unless the scene accepts
/// it.
#[test]
fn a_judged_lint_warning_fails_a_test_unless_accepted() {
    let led = |accept: &str| {
        nano_project(
            "",
            "nano.VIN",
            &format!(r#""led1": {{ "type": "led-5mm"{accept} }},"#),
            r#", ["led1.anode", "nano.D13"], ["led1.cathode", "nano.GND"]"#,
            SETTLE,
        )
    };
    let bare = led("");
    let check = orbe(bare.path(), &["check"]);
    let all = format!("{}{}", check.stdout, check.stderr);
    assert!(all.contains("warning[scene.led_no_resistor]"), "{all}");
    let run = orbe(bare.path(), &["test"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(
        problems(&run.stdout)
            .iter()
            .any(|line| line.contains("warning[scene.led_no_resistor]")),
        "{}",
        run.stdout
    );

    let accepted = led(
        r#", "accept": [{ "warning": "scene.led_no_resistor", "pin": "anode", "why": "The pin limits it." }]"#,
    );
    let run = orbe(accepted.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("1 accepted in the scene"),
        "{}",
        run.stdout
    );
}

/// Two chips' warnings with the same code and text are two problems.
#[test]
fn warnings_with_the_same_text_from_two_parts_count_twice() {
    let dir = nano_project("", "nano.5V", "", "", SETTLE);
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("Build scene.jsonc: 2 problems"),
        "{}",
        run.stdout
    );
}

/// An LMV358 input that goes under its floor and then over its input range breaks two limits on
/// one pin, so it is two problems.
#[test]
fn an_input_under_its_floor_and_over_its_range_is_two_problems() {
    let parts = r#""low": { "type": "barrel-jack-dc21", "voltage": 0.4 },
    "high": { "type": "barrel-jack-dc21", "voltage": 4.6 },
    "u1": { "type": "lmv358-msop8" }, "sw": { "type": "tactile-switch-6mm" },
    "rl": { "type": "resistor-axial", "resistance": "10k" },
    "rh": { "type": "resistor-axial", "resistance": "100" }"#;
    let wires = r#", ["nano.5V", "u1.VCC"], ["nano.GND", "u1.GND"], ["nano.3V3", "u1.IN1_N"],
    ["low.center", "nano.GND"], ["low.sleeve", "rl.a"], ["rl.b", "u1.IN1_P"],
    ["high.sleeve", "nano.GND"], ["high.center", "rh.a"], ["rh.b", "sw.a"], ["sw.b", "u1.IN1_P"],
    ["u1.IN2_P", "nano.GND"], ["u1.IN2_N", "u1.OUT2"]"#;
    let test = "open\nstep 10ms\npress @sw\nstep 10ms\nexpect @nano.5V high\n";
    let dir = nano_project("", "nano.VIN", parts, wires, test);
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    let found = problems(&run.stdout);
    assert_eq!(found.len(), 2, "{}", run.stdout);
    assert!(found[0].contains("outside its -0.2 V floor"), "{found:?}");
    assert!(found[1].contains("input range"), "{found:?}");
    let listed = |text: &str| run.stdout.matches(text).count();
    // Once under the failed test and once in the verdict.
    assert_eq!(listed("-0.2 V floor"), 2, "{}", run.stdout);
    assert_eq!(listed("input range"), 2, "{}", run.stdout);
}

/// `orbe test --json` lists each problem as the diagnostic object a reply carries.
#[test]
fn test_json_lists_each_problem_as_a_flat_diagnostic() {
    let dir = nano_project("", "nano.5V", "", "", SETTLE);
    let run = orbe(dir.path(), &["test", "--json"]);
    let json = run.json();
    let problems = json["data"]["tests"][0]["problems"]
        .as_array()
        .unwrap_or_else(|| panic!("{json}"));
    assert_eq!(problems.len(), 2, "{json}");
    for problem in problems {
        assert_eq!(problem["code"], "rating.voltage", "{json}");
        assert!(problem["message"].is_string(), "{json}");
        assert!(problem.get("json").is_none(), "{json}");
    }
}

/// `orbe sheet` reads the test record wherever it runs from, and a file changed in a part
/// folder the scene uses makes the record stale.
#[test]
fn the_test_record_holds_from_another_folder_until_a_part_folder_changes() {
    // The project keeps the board itself, so its lights are read too.
    let test = "open\nstep 150ms\nexpect @nano.5V high\nexpect @nano.led_pwr lit\nexpect @nano.led_l.i < 1A\n";
    let dir = nano_project("", "nano.VIN", "", "", test);
    fs::write(dir.path().join("orbe.jsonc"), "{ \"format\": 1 }\n").unwrap();
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);

    let sheet = orbe(&dir.path().join("tests"), &["sheet", "../scene.jsonc"]);
    assert_eq!(sheet.code, 0, "{}{}", sheet.stdout, sheet.stderr);
    assert!(
        sheet.stdout.contains(
            "Build scene.jsonc: clean, 150ms simulated\n  from the last `orbe test` run, of tests/a.test\n"
        ),
        "{}",
        sheet.stdout
    );

    fs::write(
        dir.path().join("parts/barrel-jack-dc21/notes.txt"),
        "a note\n",
    )
    .unwrap();
    let sheet = orbe(dir.path(), &["sheet"]);
    assert_eq!(sheet.code, 0, "{}{}", sheet.stdout, sheet.stderr);
    assert!(
        sheet.stdout.contains("The last test record is stale"),
        "{}",
        sheet.stdout
    );
}

/// A change to the scene moves the scene's hash and not the parts', in a project with
/// `orbe.jsonc` too.
#[test]
fn a_change_to_the_scene_moves_the_scenes_hash_alone() {
    let dir = nano_project("", "nano.VIN", "", "", SETTLE);
    fs::write(dir.path().join("orbe.jsonc"), "{ \"format\": 1 }\n").unwrap();
    let hashes = || {
        let json = orbe(dir.path(), &["test", "--json"]).json();
        json["data"]["verdicts"][0]["hashes"].clone()
    };
    let before = hashes();
    let scene = dir.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(&scene, format!("// a note\n{text}")).unwrap();
    let after = hashes();
    assert!(before["scene"].is_string(), "{before}");
    assert_ne!(before["scene"], after["scene"]);
    assert_eq!(before["parts"], after["parts"]);
}

/// The verdict names the catalog with a hash of the part versions `orbe.jsonc` pins for the
/// parts the scene read, and its record lists those versions, so the run can be repeated on
/// the same catalog records.
#[test]
fn the_verdict_names_the_catalog_versions_it_judged() {
    let dir = nano_project("", "nano.VIN", "", "", SETTLE);
    let pins = |jack: &str| {
        format!(
            r#"{{ "format": 1, "orbe": "0.1.0", "parts": {{
  "barrel-jack-dc21": {{ "version": "{jack}", "hash": "sha256:{zero}" }},
  "nano-board": {{ "version": "0.3.6", "hash": "sha256:{zero}" }},
  "led-5mm": {{ "version": "0.3.4", "hash": "sha256:{zero}" }}
}} }}
"#,
            zero = "0".repeat(64)
        )
    };
    let line = |run: &live::Run| {
        let at = run.stdout.find(", catalog @orbefab ").expect(&run.stdout);
        run.stdout[at..]
            .split(',')
            .nth(1)
            .unwrap()
            .trim()
            .to_string()
    };
    fs::write(dir.path().join("orbe.jsonc"), pins("0.1.2")).unwrap();
    let run = orbe(dir.path(), &["test", "--json"]);
    let record = &run.json()["data"]["verdicts"][0];
    let catalog = &record["catalog"];
    assert_eq!(
        catalog["names"],
        serde_json::json!(["@orbefab"]),
        "{record}"
    );
    // The scene reads no `led-5mm`, so its pin is no part of what was judged.
    assert_eq!(
        catalog["parts"],
        serde_json::json!({ "barrel-jack-dc21": "0.1.2", "nano-board": "0.3.6" }),
        "{record}"
    );
    let hash = catalog["hash"].as_str().unwrap();
    let first = line(&orbe(dir.path(), &["test"]));
    assert_eq!(
        first,
        format!("catalog @orbefab {}", &hash["sha256:".len()..][..8])
    );
    fs::write(dir.path().join("orbe.jsonc"), pins("0.1.3")).unwrap();
    assert_ne!(line(&orbe(dir.path(), &["test"])), first);
}

/// A run that stops at something orbe cannot run names the whole `orbe get` command.
#[test]
fn a_stopped_run_hints_the_whole_snapshot_command() {
    let dir = nano_project(
        "",
        "nano.VIN",
        "",
        "",
        "open\nstep 100ms\nexpect @nano.5V high\n",
    );
    fs::write(
        dir.path().join("build/button.ino.hex"),
        ":02000000FFFF00\n:00000001FF\n",
    )
    .unwrap();
    let run = orbe(dir.path(), &["test"]);
    assert!(
        run.stdout.contains("hint: run `orbe get` to see"),
        "{}{}",
        run.stdout,
        run.stderr
    );
}

/// A chip's pin current warns on the pin and a two-terminal part's voltage on its `v`, and an
/// accept names each by what the warning prints after the part's name: 20 ohm on D13, and an
/// LED held at -7 V.
#[test]
fn a_rating_is_accepted_by_the_pin_or_quantity_it_prints() {
    let dir = nano_project(
        r#"[{ "warning": "rating.current", "pin": "D13", "why": "A short test load." }]"#,
        "nano.VIN",
        r#""r20": { "type": "resistor-axial", "resistance": "20" },"#,
        r#", ["nano.D2", "nano.5V"], ["nano.D13", "r20.a"], ["r20.b", "nano.GND"]"#,
        "open\nstep 100ms\nexpect @nano.5V high\n",
    );
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    // An accept no warning matched would read "raised by no test".
    assert!(
        run.stdout.contains(". Reason given: A short test load.\n"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains(
            "accepted     rating.current on nano.D13 in the scene. Seen: nano.D13 carries "
        ),
        "{}",
        run.stdout
    );
    assert!(problems(&run.stdout).is_empty(), "{}", run.stdout);

    let dir = nano_project(
        "",
        "r3.a",
        r#""r3": { "type": "resistor-axial", "resistance": "1k" }, "led2": { "type": "led-5mm", "accept": [{ "warning": "rating.voltage", "pin": "v", "why": "A reverse test." }] },"#,
        r#", ["r3.b", "led2.cathode"], ["led2.anode", "nano.GND"]"#,
        SETTLE,
    );
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("accepted     rating.voltage on led2.v in the scene. Seen: led2.v ")
            && run.stdout.contains(". Reason given: A reverse test.\n"),
        "{}",
        run.stdout
    );
    assert!(problems(&run.stdout).is_empty(), "{}", run.stdout);
}

/// Each part with no model keeps its own line in the verdict.
#[test]
fn two_parts_with_no_model_are_two_lines() {
    let dir = nano_project(
        "",
        "nano.VIN",
        r#""p1": { "type": "./w1" }, "p2": { "type": "./w2" },"#,
        r#", ["p1.1", "nano.D3"], ["p2.1", "nano.D4"]"#,
        SETTLE,
    );
    let header = fs::read_to_string(dir.path().join("parts/pin-header-1x3/part.jsonc")).unwrap();
    for id in ["w1", "w2"] {
        let part = header
            .replace("\"pin-header-1x3\"", &format!("\"{id}\""))
            .replace("  \"joins_only\": true,\n", "");
        fs::create_dir_all(dir.path().join(id)).unwrap();
        fs::write(dir.path().join(id).join("part.jsonc"), part).unwrap();
    }
    let not_checked = |out: &str| {
        out.lines()
            .filter(|line| line.contains("not checked  warning[scene.no_model]"))
            .count()
    };
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(not_checked(&run.stdout), 2, "{}", run.stdout);
}

/// The first verdict record of an `orbe test --json` run that exits 0.
fn record(dir: &TempDir) -> serde_json::Value {
    let run = orbe(dir.path(), &["test", "--json"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    run.json()["data"]["verdicts"][0].clone()
}

/// `clean` needs each part that can be read to have been read. The test itself passes, and an
/// input no test drove is named and stops nothing. An `expect warning` reads no part.
#[test]
fn a_part_no_expect_read_keeps_the_verdict_from_clean() {
    let dir = project("open\nstep 150ms\nexpect no diagnostics\n");
    let verdict = record(&dir);
    assert_eq!(verdict["clean"], false, "{verdict}");
    assert_eq!(
        verdict["lines"][0],
        "Build scene.jsonc: no problems found, led1 never checked, 150ms simulated"
    );
    assert_eq!(verdict["unread"], serde_json::json!(["led1"]));
    assert_eq!(verdict["undriven"], serde_json::json!(["btn1"]));

    fs::write(
        dir.path().join("tests/b.test"),
        "open\nstep 100ms\nexpect @led1 off\n",
    )
    .unwrap();
    let verdict = record(&dir);
    assert_eq!(verdict["clean"], true, "{verdict}");
    assert_eq!(
        verdict["lines"][0],
        "Build scene.jsonc: clean, 250ms simulated in 2 tests"
    );
    assert_eq!(verdict["ran_ms"], 250.0);
    assert_eq!(verdict["unread"], serde_json::json!([]));
    assert_eq!(verdict["undriven"], serde_json::json!(["btn1"]));
}

/// A test that stops early drives its later inputs on a line it never reached, so the verdict
/// names only the inputs no line drives.
#[test]
fn an_input_a_later_line_drives_is_not_named_after_a_failed_line() {
    let dir = project("open\nexpect @led1 lit\npress @btn1\n");
    let exercise = || {
        let run = orbe(dir.path(), &["test"]);
        assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
        let mut lines = run.stdout.lines();
        lines.find_map(|line| Some(line.strip_prefix("  exercise     ")?.to_string()))
    };
    assert_eq!(exercise(), None);
    for text in [
        "open\nexpect @led1 lit\nstep 1ms\n",
        "open\nexpect @led1 lit\nclose\npress @btn1\n",
    ] {
        fs::write(dir.path().join("tests/a.test"), text).unwrap();
        assert_eq!(exercise().as_deref(), Some("no test drove btn1."));
    }
}

/// The Nano's bootloader runs first, so a test that ends inside it never ran the sketch and
/// says nothing of it.
#[test]
fn a_run_too_short_for_the_sketch_is_not_fully_checked() {
    let dir = project("open\nstep 5ms\nexpect @led1 off\n");
    let verdict = record(&dir);
    assert_eq!(verdict["clean"], false, "{verdict}");
    assert_eq!(verdict["fully_checked"], false, "{verdict}");
    assert_eq!(verdict["not_started"], serde_json::json!(["nano"]));
    let lines = verdict["lines"].as_array().unwrap();
    assert_eq!(
        lines[0],
        "Build scene.jsonc: not fully checked, 5ms simulated"
    );
    assert!(
        lines.iter().any(|line| line
            == "  not checked  nano never started its sketch in the 5ms simulated"),
        "{verdict}"
    );
}

/// An LED wired backwards never lights. The verdict says what was seen, by its name, and gives
/// no margin to keep for its reverse voltage. A check that waits for its light says the same.
#[test]
fn a_backwards_led_is_stated_by_name() {
    let press = "open\nstep 100ms\npress @btn1\nstep 100ms\n";
    let dir = project(&format!("{press}expect @led1 off\n"));
    edit_scene(
        &dir,
        r#"["r1.b", "led1.anode"],
    ["led1.cathode", "nano.GND"]"#,
        r#"["r1.b", "led1.cathode"],
    ["led1.anode", "nano.GND"]"#,
    );
    let verdict = record(&dir);
    let facts = verdict["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1, "{verdict}");
    assert_eq!(facts[0]["kind"], "led_reversed");
    assert_eq!(facts[0]["refs"], serde_json::json!(["led1"]));
    let message = facts[0]["message"].as_str().unwrap();
    assert!(
        message.starts_with("led1 never lit, and every voltage across it was reverse, up to 4."),
        "{message}"
    );
    assert_eq!(verdict["near"], serde_json::json!([]), "{verdict}");
    assert_eq!(verdict["clean"], true, "{verdict}");

    fs::write(
        dir.path().join("tests/a.test"),
        format!("{press}expect @led1 lit\n"),
    )
    .unwrap();
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("note: led1 never lit, and every"),
        "{}",
        run.stdout
    );
}

/// A sketch that drives a pin with nothing wired to it is stated. D13 has the board's own LED
/// on it, D1 the resistor to its USB serial chip, which is not simulated, and a pull-up drives
/// nothing.
#[test]
fn a_driven_pin_with_nothing_wired_is_stated() {
    let dir = project("open\nstep 1500ms\nexpect @led1 off\n");
    let blink = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../packages/engine/tests/firmware/sketch/drive.hex"
    );
    fs::copy(blink, dir.path().join("build/button.ino.hex")).unwrap();
    let verdict = record(&dir);
    let facts = verdict["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1, "{verdict}");
    assert_eq!(facts[0]["kind"], "pin_unwired");
    assert_eq!(
        facts[0]["message"],
        "the sketch drove nano.D8, nano.D9 and nano.D5, with nothing wired to them"
    );
}

/// A wired part with no engine model keeps the build from being fully checked, whatever its
/// file says of why. One that only joins wires does not.
#[test]
fn a_wired_part_orbe_cannot_simulate_is_not_fully_checked() {
    let part = |more: &str| {
        format!(
            r#"{{ "format": 1, "pins": {{ "VCC": [1], "GND": [2], "OUT": [3] }}{more} }}
"#
        )
    };
    let dir = nano_project(
        "",
        "nano.VIN",
        r#""soil": { "type": "./soil" },"#,
        r#", ["soil.VCC", "nano.5V"], ["soil.GND", "nano.GND"], ["soil.OUT", "nano.A0"]"#,
        "open\nstep 150ms\nexpect @nano.5V high\n",
    );
    fs::create_dir_all(dir.path().join("soil")).unwrap();
    let file = dir.path().join("soil/part.jsonc");
    fs::write(
        &file,
        part(
            r#", "not_simulated": [{ "what": "The probe", "why": "orbe has no moisture model." }]"#,
        ),
    )
    .unwrap();
    let verdict = record(&dir);
    assert_eq!(verdict["clean"], false, "{verdict}");
    assert_eq!(
        verdict["lines"][0],
        "Build scene.jsonc: not fully checked, 150ms simulated"
    );
    assert_eq!(verdict["limits"][0]["code"], "scene.no_model", "{verdict}");
    assert_eq!(verdict["limits"][0]["refs"], serde_json::json!(["soil"]));

    fs::write(&file, part(r#", "joins_only": true"#)).unwrap();
    let verdict = record(&dir);
    assert_eq!(verdict["clean"], true, "{verdict}");
}

/// A part of the project's own is named with how many of its values are estimates, and the
/// verdict stays clean.
#[test]
fn a_project_part_is_named_with_its_estimates() {
    let dir = nano_project(
        "",
        "nano.VIN",
        r#""load": { "type": "./load" },"#,
        r#", ["load.a", "nano.5V"], ["load.b", "nano.GND"]"#,
        "open\nstep 150ms\nexpect @nano.5V high\n",
    );
    let resistor = fs::read_to_string(dir.path().join("parts/resistor-axial/part.jsonc")).unwrap();
    fs::create_dir_all(dir.path().join("load")).unwrap();
    fs::write(dir.path().join("load/part.jsonc"), &resistor).unwrap();
    let scene = dir.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(
        &scene,
        text.replace(
            r#"{ "type": "./load" }"#,
            r#"{ "type": "./load", "resistance": "1k" }"#,
        ),
    )
    .unwrap();
    let verdict = record(&dir);
    assert_eq!(verdict["clean"], true, "{verdict}");
    let part = &verdict["project_parts"][0];
    assert_eq!(part["part"], "./load");
    let (values, estimates) = (&part["values"], &part["estimates"]);
    assert!(values.as_u64() > Some(1), "{verdict}");
    let line = verdict["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|line| line.as_str().filter(|l| l.starts_with("  project ")))
        .unwrap_or_else(|| panic!("{verdict}"));
    assert!(
        line.contains("./load, ")
            && (estimates == 0 || line.contains(&format!("{estimates} of its {values} values"))),
        "{line}"
    );
}

/// Each fact of the verdict's lines is a field of its record, and `refs` is always a list of
/// scene names.
#[test]
fn the_record_gives_each_fact_as_a_field() {
    let dir = nano_project(
        r#"[{ "warning": "rating.voltage", "pin": "usb_serial.VCC", "why": "The CH340G takes it." }]"#,
        "nano.5V",
        "",
        "",
        "open\nstep 150ms\nexpect @nano.5V high\n",
    );
    let run = orbe(dir.path(), &["test", "--json"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    let verdict = run.json()["data"]["verdicts"][0].clone();
    let problem = &verdict["problems"][0];
    assert_eq!(problem["code"], "rating.voltage", "{verdict}");
    assert_eq!(problem["refs"], serde_json::json!(["nano.5V"]));
    assert_eq!(problem["test"], "tests/a.test");
    let accepted = &verdict["accepted"][0];
    assert_eq!(accepted["code"], "rating.voltage", "{verdict}");
    assert_eq!(accepted["refs"], serde_json::json!(["nano.usb_serial.VCC"]));
    assert_eq!(accepted["by"], "scene");
    assert_eq!(accepted["why"], "The CH340G takes it.");
    assert_eq!(accepted["seen"].as_array().map(Vec::len), Some(1));
    for hash in ["scene", "parts", "firmware"] {
        let hash = verdict["hashes"][hash].as_str().unwrap_or_default();
        assert!(hash.starts_with("sha256:"), "{verdict}");
    }
    for key in ["edited", "expected", "limits", "stopped", "not_started"] {
        assert_eq!(verdict[key], serde_json::json!([]), "{key}: {verdict}");
    }
}

/// A scene of `parts` and `wires` on a 5 V supply, `psu`, with no board.
fn bench(parts: &str, wires: &str, test: &str) -> TempDir {
    let dir = project(test);
    fs::write(dir.path().join("scene.jsonc"), bench_scene(parts, wires)).unwrap();
    dir
}

fn bench_scene(parts: &str, wires: &str) -> String {
    format!(
        r#"{{
  "format": 1,
  "parts": {{ "psu": {{ "type": "barrel-jack-dc21", "voltage": "5V" }}, {parts} }},
  "wires": [{wires}],
  "ground": "psu.sleeve"
}}
"#
    )
}

/// A part file of the project's own at `path`, with its pins numbered in order.
fn own_part(dir: &TempDir, path: &str, pins: &[&str], more: &str) {
    let pins: Vec<String> = (pins.iter().enumerate())
        .map(|(k, pin)| format!(r#""{pin}": [{}]"#, k + 1))
        .collect();
    let folder = dir.path().join(path);
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("part.jsonc"),
        format!(
            r#"{{ "format": 1, "pins": {{ {} }}{more} }}
"#,
            pins.join(", ")
        ),
    )
    .unwrap();
}

/// Its first line, without the scene's name.
fn first(verdict: &serde_json::Value) -> &str {
    let line = verdict["lines"][0].as_str().unwrap();
    line.strip_prefix("Build scene.jsonc: ").unwrap()
}

const LED: &str =
    r#""r1": { "type": "resistor-axial", "resistance": "1k" }, "led1": { "type": "led-5mm" }"#;
const LED_WIRES: &str =
    r#"["psu.center", "r1.a"], ["r1.b", "led1.anode"], ["led1.cathode", "psu.sleeve"]"#;

/// A motor turns, so its speed has to be read. Its pin's voltage says nothing of it.
#[test]
fn a_motor_counts_once_its_speed_is_read() {
    let spin = "open\nstep 100ms\nexpect @m.+ > 4V\n";
    let dir = bench(
        r#""m": { "type": "dc-motor-rf300fa" }"#,
        r#"["psu.center", "m.+"], ["m.-", "psu.sleeve"]"#,
        spin,
    );
    let verdict = record(&dir);
    assert_eq!(
        first(&verdict),
        "no problems found, m never checked, 100ms simulated"
    );
    fs::write(
        dir.path().join("tests/a.test"),
        format!("{spin}expect @m.rpm > 100rpm\n"),
    )
    .unwrap();
    assert_eq!(first(&record(&dir)), "clean, 100ms simulated");
}

/// Each colour of an RGB LED is a light of its own, and an LED is not read by its pin.
#[test]
fn each_colour_of_an_rgb_led_has_to_be_read() {
    let test = "open\nstep 50ms\nexpect @rgb.red lit\nexpect @rgb.G > 1V\n";
    let r = |name: &str| format!(r#""{name}": {{ "type": "resistor-axial", "resistance": "1k" }}"#);
    let dir = bench(
        &format!(
            r#"{}, {}, {}, "rgb": {{ "type": "led-5mm-rgb-cc" }}"#,
            r("r1"),
            r("r2"),
            r("r3")
        ),
        r#"["psu.center", "r1.a"], ["r1.b", "rgb.R"], ["psu.center", "r2.a"], ["r2.b", "rgb.G"],
           ["psu.center", "r3.a"], ["r3.b", "rgb.B"], ["rgb.COM", "psu.sleeve"]"#,
        test,
    );
    let verdict = record(&dir);
    assert_eq!(
        first(&verdict),
        "no problems found, rgb.blue and rgb.green never checked, 50ms simulated"
    );
    assert_eq!(
        verdict["unread"],
        serde_json::json!(["rgb.blue", "rgb.green"])
    );
    fs::write(
        dir.path().join("tests/a.test"),
        format!("{test}expect @rgb.green lit\nexpect @rgb.blue.i > 1mA\n"),
    )
    .unwrap();
    assert_eq!(first(&record(&dir)), "clean, 50ms simulated");
}

/// The power light of a catalog module needs no read, wherever the module sits. A light in a
/// module of the project's own does, whether the scene names it by path or it sits in `parts/`
/// with no record in `orbe.jsonc`.
#[test]
fn a_modules_own_light_counts_only_in_a_project_module() {
    let test = "open\nstep 50ms\nexpect @psu.center > 4V\n";
    let on = |name: &str| format!(r#"["psu.center", "{name}.VCC"], ["{name}.GND", "psu.sleeve"]"#);
    let dir = bench(r#""imu": { "type": "gy-521" }"#, &on("imu"), test);
    assert_eq!(first(&record(&dir)), "clean, 50ms simulated");
    fs::write(
        dir.path().join("tests/a.test"),
        format!("{test}expect @imu.led dim\n"),
    )
    .unwrap();
    assert_eq!(first(&record(&dir)), "clean, 50ms simulated");

    let dir = bench(
        r#""a": { "type": "./lamp" }, "b": { "type": "mine" }, "c": { "type": "./holder" }"#,
        &["a", "b", "c"].map(on).join(", "),
        test,
    );
    let lamp = r#", "parts": { "r": { "type": "resistor-axial", "resistance": "1k" }, "d": { "type": "led-5mm" } },
        "wires": [["VCC", "r.a"], ["r.b", "d.anode"], ["d.cathode", "GND"]]"#;
    let holder = r#", "parts": { "imu": { "type": "gy-521" } },
        "wires": [["VCC", "imu.VCC"], ["GND", "imu.GND"]]"#;
    own_part(&dir, "lamp", &["VCC", "GND"], lamp);
    own_part(&dir, "parts/mine", &["VCC", "GND"], lamp);
    own_part(&dir, "holder", &["VCC", "GND"], holder);
    // The hash is not the copy's, so the verdict names it as edited, still a catalog part.
    fs::write(
        dir.path().join("orbe.jsonc"),
        format!(
            r#"{{ "format": 1, "parts": {{ "gy-521": {{ "version": "0.0.1", "hash": "sha256:{}" }} }} }}"#,
            "0".repeat(64)
        ),
    )
    .unwrap();
    assert_eq!(record(&dir)["unread"], serde_json::json!(["a.d", "b.d"]));
    fs::write(
        dir.path().join("tests/a.test"),
        format!("{test}expect @a.d lit\nexpect @b.d lit\n"),
    )
    .unwrap();
    assert_eq!(record(&dir)["unread"], serde_json::json!([]));
}

/// An encoder's angle is what a person gives it, so no `expect` has to read it.
#[test]
fn an_encoder_a_test_turned_needs_no_read() {
    let dir = bench(
        r#""enc": { "type": "ky-040" }"#,
        r#"["psu.center", "enc.VCC"], ["enc.GND", "psu.sleeve"]"#,
        "open\nstep 10ms\nset @enc.detents 3\nstep 50ms\nexpect @enc.CLK > 4V\n",
    );
    assert_eq!(first(&record(&dir)), "clean, 60ms simulated");
}

/// Two scenes in one test keep their reads apart, though the parts share a name.
#[test]
fn a_read_in_one_scene_says_nothing_of_another() {
    let dir = bench(
        LED,
        LED_WIRES,
        "open scene.jsonc\nstep 30ms\nexpect @led1 lit\nopen other.jsonc\nstep 30ms\nexpect @led1.anode > 1V\n",
    );
    fs::write(dir.path().join("other.jsonc"), bench_scene(LED, LED_WIRES)).unwrap();
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    for line in [
        "Build scene.jsonc: clean, 30ms simulated",
        "Build other.jsonc: no problems found, led1 never checked, 30ms simulated",
    ] {
        assert!(run.stdout.contains(line), "{}", run.stdout);
    }
}

/// An LED that lit between two samples of a short run was not wired backwards.
#[test]
fn an_led_that_lit_briefly_is_not_reversed() {
    let r = |name: &str, ohm: &str| {
        format!(r#""{name}": {{ "type": "resistor-axial", "resistance": "{ohm}" }}"#)
    };
    let dir = bench(
        &format!(
            r#"{}, {}, {}, {}, "btn": {{ "type": "tactile-switch-6mm", "bounce": null }}, "led1": {{ "type": "led-5mm" }}"#,
            r("r_top", "220ohm"),
            r("r_bot", "220ohm"),
            r("r_down", "1k"),
            r("r_on", "10ohm")
        ),
        r#"["psu.center", "r_top.a"], ["r_top.b", "r_bot.a"], ["r_bot.b", "psu.sleeve"],
           ["r_top.b", "led1.cathode"], ["led1.anode", "r_down.a"], ["r_down.b", "psu.sleeve"],
           ["psu.center", "btn.a"], ["btn.b", "r_on.a"], ["r_on.b", "led1.anode"]"#,
        "open\nstep 100us\npress @btn\nstep 300us\nexpect @led1.i > 2mA\nrelease @btn\nstep 200us\n",
    );
    let verdict = record(&dir);
    assert_eq!(verdict["facts"], serde_json::json!([]), "{verdict}");
    assert_eq!(first(&verdict), "clean, 0.6ms simulated");
}

/// A reversed LED is stated wherever the project placed it, in a module of its own or in a part
/// that holds several.
#[test]
fn a_reversed_led_inside_a_part_is_stated() {
    let dir = bench(
        r#""m": { "type": "./led-mod" }, "rgb": { "type": "led-5mm-rgb-cc" },
           "r1": { "type": "resistor-axial", "resistance": "1k" }"#,
        r#"["psu.center", "m.VCC"], ["m.GND", "psu.sleeve"],
           ["psu.center", "rgb.COM"], ["rgb.R", "r1.a"], ["r1.b", "psu.sleeve"]"#,
        "open\nstep 30ms\nexpect @m.d off\nexpect @rgb.red off\n",
    );
    own_part(
        &dir,
        "led-mod",
        &["VCC", "GND"],
        r#", "parts": { "r": { "type": "resistor-axial", "resistance": "1k" }, "d": { "type": "led-5mm" } },
        "wires": [["VCC", "r.a"], ["r.b", "d.cathode"], ["d.anode", "GND"]]"#,
    );
    let verdict = record(&dir);
    let reversed: Vec<&serde_json::Value> = (verdict["facts"].as_array().unwrap().iter())
        .filter(|fact| fact["kind"] == "led_reversed")
        .map(|fact| &fact["refs"])
        .collect();
    assert_eq!(
        reversed,
        [&serde_json::json!(["m.d"]), &serde_json::json!(["rgb.red"])],
        "{verdict}"
    );
}

/// A module of the project's own that simulates only some of itself leaves the build unchecked:
/// a chip with no model on nets the module keeps to itself, and a wired pin that leads to
/// nothing, even beside one that does. A pin that only passes through is fine.
#[test]
fn a_module_that_simulates_only_some_of_itself_is_not_fully_checked() {
    let test = "open\nstep 30ms\nexpect @psu.center > 4V\n";
    let dir = bench(
        r#""m": { "type": "./mod" }, "r1": { "type": "resistor-axial", "resistance": "1k" }"#,
        r#"["psu.center", "m.A"], ["m.B", "r1.a"], ["r1.b", "psu.sleeve"]"#,
        test,
    );
    let r = r#""r": { "type": "resistor-axial", "resistance": "1k" }"#;
    own_part(&dir, "chip", &["IN", "OUT"], "");
    own_part(
        &dir,
        "mod",
        &["A", "B"],
        &format!(
            r#", "parts": {{ {r}, "r2": {{ "type": "resistor-axial", "resistance": "1k" }}, "u1": {{ "type": "../chip" }} }},
            "wires": [["A", "r.a"], ["r.b", "u1.IN"], ["u1.OUT", "r2.a"], ["r2.b", "B"]]"#
        ),
    );
    let verdict = record(&dir);
    assert_eq!(first(&verdict), "not fully checked, 30ms simulated");
    assert_eq!(verdict["limits"][0]["refs"], serde_json::json!(["m.u1"]));

    // `A` reaches the resistor and `B` nothing. Then `B` is `A` again.
    let dead = format!(r#", "parts": {{ {r} }}, "wires": [["A", "r.a"], ["r.b", "GND"]]"#);
    own_part(&dir, "mod", &["A", "B", "GND"], &dead);
    let verdict = record(&dir);
    assert_eq!(first(&verdict), "not fully checked, 30ms simulated");
    let message = verdict["limits"][0]["message"].as_str().unwrap();
    assert!(
        message.starts_with("pin B of `m` reaches no part inside it"),
        "{message}"
    );
    // The scene ties `B` to the supply `A` is on, and `B` still leads to nothing.
    edit_scene(
        &dir,
        r#"["m.B", "r1.a"]"#,
        r#"["m.B", "psu.center"], ["m.B", "r1.a"]"#,
    );
    assert_eq!(first(&record(&dir)), "not fully checked, 30ms simulated");
    let through = dead.replace(r#"["r.b", "GND"]"#, r#"["r.b", "GND"], ["A", "B"]"#);
    own_part(&dir, "mod", &["A", "B", "GND"], &through);
    assert_eq!(first(&record(&dir)), "clean, 30ms simulated");
}

/// The project's own parts go by their paths, each with the values of the parts it keeps inside
/// it, and one in `parts/` that `orbe.jsonc` does not record is among them.
#[test]
fn each_project_part_goes_by_its_path() {
    let dir = bench(
        r#""a": { "type": "./custom/load" }, "b": { "type": "mine" }"#,
        r#"["psu.center", "a.a"], ["a.b", "psu.sleeve"], ["psu.center", "b.a"], ["b.b", "psu.sleeve"]"#,
        "open\nstep 30ms\nexpect @psu.center > 4V\n",
    );
    let resistor = fs::read_to_string(dir.path().join("parts/resistor-axial/part.jsonc")).unwrap();
    let held = dir.path().join("custom/load/parts/r");
    fs::create_dir_all(&held).unwrap();
    fs::write(held.join("part.jsonc"), &resistor).unwrap();
    let holds = |path: &str| {
        format!(
            r#", "parts": {{ "r": {{ "type": "{path}", "resistance": "1k" }} }}, "wires": [["a", "r.a"], ["b", "r.b"]]"#
        )
    };
    own_part(&dir, "custom/load", &["a", "b"], &holds("./parts/r"));
    own_part(&dir, "parts/mine", &["a", "b"], &holds("resistor-axial"));
    fs::write(
        dir.path().join("orbe.jsonc"),
        r#"{ "format": 1, "parts": {} }"#,
    )
    .unwrap();
    let verdict = record(&dir);
    let parts = verdict["project_parts"].as_array().unwrap();
    let named = |path: &str| {
        (parts.iter())
            .find(|part| part["part"] == path)
            .unwrap_or_else(|| panic!("no {path}: {verdict}"))
    };
    assert!(named("./custom/load")["values"].as_u64() > Some(1));
    assert_eq!(named("parts/mine")["values"], 0);
    assert!(
        !parts
            .iter()
            .any(|part| part["part"] == "./custom/load/parts/r")
    );
}

/// A board the project keeps in `parts/` itself is its maker's, so its lights have to be read.
/// A catalog board's show its state, and need no read.
#[test]
fn a_boards_own_light_counts_only_on_a_project_board() {
    let headline = |recorded: &str| -> String {
        let dir = project("open\nstep 100ms\nexpect @led1 off\n");
        let entry = |id: &str| {
            format!(
                r#""{id}": {{ "version": "0.0.1", "hash": "sha256:{}" }}"#,
                "0".repeat(64)
            )
        };
        fs::write(
            dir.path().join("orbe.jsonc"),
            format!(r#"{{ "format": 1, "parts": {{ {} }} }}"#, entry(recorded)),
        )
        .unwrap();
        record(&dir)["lines"][0].as_str().unwrap().to_string()
    };
    let catalog = headline("nano-board");
    assert!(!catalog.contains("never checked"), "{catalog}");
    // Each by its own name, since `nano` has no reading.
    let own = headline("led-5mm");
    assert!(
        own.contains("nano.led_l and nano.led_pwr never checked"),
        "{own}"
    );

    // So does a copy a scene names by its path.
    let dir = project("open\nstep 100ms\nexpect @led1 off\n");
    let copied = orbe(dir.path(), &["part", "copy", "nano-board", "my-nano"]);
    assert_eq!(copied.code, 0, "{}{}", copied.stdout, copied.stderr);
    let scene = dir.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(&scene, text.replace("\"nano-board\"", "\"./my-nano\"")).unwrap();
    let verdict = record(&dir);
    assert_eq!(
        verdict["unread"],
        serde_json::json!(["nano.led_l", "nano.led_pwr"])
    );
    let lines = verdict["lines"].as_array().unwrap();
    let said = "no `expect` read nano.led_l or nano.led_pwr.";
    assert!(
        (lines.iter()).any(|line| line.as_str().unwrap().contains(said)),
        "{verdict}"
    );
}

/// A module's param that sets a part inside it drives that part, so neither is named after.
#[test]
fn a_setting_that_drives_an_inner_part_drives_it() {
    let dir = bench(
        r#""soil": { "type": "./probe" }"#,
        r#"["psu.center", "soil.VCC"], ["soil.GND", "psu.sleeve"]"#,
        "open\nstep 1ms\nexpect @soil.OUT > 1V\n",
    );
    own_part(
        &dir,
        "probe",
        &["VCC", "GND", "OUT"],
        r#", "params": { "level": { "default": 0.5 } },
        "parts": { "sense": { "type": "potentiometer-wh148", "resistance": "10k", "position": { "param": "level" } } },
        "wires": [["VCC", "sense.b"], ["GND", "sense.a"], ["OUT", "sense.wiper"]]"#,
    );
    let verdict = record(&dir);
    assert_eq!(verdict["undriven"], serde_json::json!(["soil.level"]));
    // It only joins a catalog part, so no value of its own lacks a source.
    let lines = verdict["lines"].as_array().unwrap();
    let said = "  project      ./probe, with no engine model of its own";
    assert!(lines.iter().any(|line| line == said), "{verdict}");
    fs::write(
        dir.path().join("tests/a.test"),
        "open\nset @soil.level 0.9\nstep 1ms\nexpect @soil.OUT > 4V\n",
    )
    .unwrap();
    assert_eq!(record(&dir)["undriven"], serde_json::json!([]));
}

/// An ESP32-DevKitC V4 (`s3 = false`) or ESP32-S3-DevKitC-1 (`s3 = true`) running `sleepnow`,
/// whose strap pins on GPIO13, GPIO14 and GPIO18 pick deep sleep with nothing, light sleep with
/// nothing, deep sleep with a timer, deep sleep with ext0 on GPIO4, or staying awake in `delay()`.
fn esp32_sleep_project(s3: bool, parts: &str, wires: &str, tests: &[(&str, &str)]) -> TempDir {
    let repo = crate::common::repo();
    let sleepnow = repo.join("packages/scene/tests/fixtures/esp32s3-stock-sleepnow");
    let (board_part, usb_socket, boot_fields) = if s3 {
        (
            "esp32s3-devkitc-1",
            "board.j2",
            r#""partitions": "build/partitions.bin", "app": "build/app.bin""#,
        )
    } else {
        (
            "esp32-devkitc-v4",
            "board.j1",
            r#""bootloader": "build/bootloader.bin", "partitions": "build/partitions.bin", "app": "build/app.bin""#,
        )
    };
    let scene = format!(
        r#"{{
  "format": 4,
  "parts": {{
    "board": {{ "type": "{board_part}", {boot_fields} }},
    "usb": {{ "type": "usb-cable-micro-b" }}{parts}
  }},
  "wires": [{wires}],
  "nets": {{ "GND": "board.GND" }},
  "layout": {{ "board": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "{usb_socket}" }} }}
}}
"#
    );
    let mut files: Vec<(String, Vec<u8>)> = vec![("scene.jsonc".to_string(), scene.into_bytes())];
    if s3 {
        let blink = repo.join("packages/scene/tests/fixtures/esp32s3-stock-blink");
        files.push((
            "build/partitions.bin".to_string(),
            fs::read(blink.join("partitions.bin")).unwrap(),
        ));
        files.push((
            "build/app.bin".to_string(),
            orbe_scratch::program(&sleepnow.join("app.bin")),
        ));
    } else {
        let esp32 = repo.join("packages/socs/espressif/tests/fixtures/esp32");
        files.push((
            "build/bootloader.bin".to_string(),
            orbe_scratch::program(&esp32.join("bootloader.bin")),
        ));
        files.push((
            "build/partitions.bin".to_string(),
            orbe_scratch::program(&esp32.join("partitions.bin")),
        ));
        files.push((
            "build/app.bin".to_string(),
            orbe_scratch::program(&sleepnow.join("esp32.bin")),
        ));
    }
    for &(name, text) in tests {
        files.push((format!("tests/{name}"), text.as_bytes().to_vec()));
    }
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect();
    crate::files::project(&refs)
}

fn check_esp32_sleep_seen(s3: bool) {
    let reset = if s3 { "board.sw_reset" } else { "board.sw_en" };
    let boot = "open\nstep 250ms\nexpect no diagnostics\n";

    // 1. Deep sleep with nothing set to wake it: one seen line even across two tests, clean build.
    let deep = esp32_sleep_project(s3, "", "", &[("a.test", boot), ("b.test", boot)]);
    let text = orbe(deep.path(), &["test"]);
    assert_eq!(text.code, 0, "{}{}", text.stdout, text.stderr);
    let seen_lines: Vec<&str> = text
        .stdout
        .lines()
        .filter(|line| line.starts_with("  seen "))
        .collect();
    assert_eq!(seen_lines.len(), 1, "{}", text.stdout);
    let verdict = record(&deep);
    assert_eq!(verdict["clean"], true, "{verdict}");
    let facts = verdict["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1, "{verdict}");
    assert_eq!(facts[0]["kind"], "sleep_no_wake", "{verdict}");
    assert_eq!(facts[0]["refs"], serde_json::json!(["board.mod.u1"]));
    let msg = facts[0]["message"].as_str().unwrap();
    assert!(
        msg.starts_with("board.mod.u1 went into deep sleep at ")
            && msg.ends_with(
                " with nothing set to wake it, so only its reset pin or its supply starts it again"
            ),
        "{msg}"
    );

    // 2. Light sleep with nothing set to wake it: one seen line naming light sleep, clean build.
    let light = esp32_sleep_project(
        s3,
        "",
        r#"["board.GPIO13", "board.GND"]"#,
        &[("a.test", boot)],
    );
    let verdict = record(&light);
    assert_eq!(verdict["clean"], true, "{verdict}");
    let facts = verdict["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1, "{verdict}");
    assert_eq!(facts[0]["kind"], "sleep_no_wake", "{verdict}");
    let msg = facts[0]["message"].as_str().unwrap();
    assert!(
        msg.starts_with("board.mod.u1 went into light sleep at ")
            && msg.ends_with(
                " with nothing set to wake it, so only its reset pin or its supply starts it again"
            ),
        "{msg}"
    );

    // 3. Deep sleep with a timer: quiet.
    let timer = esp32_sleep_project(
        s3,
        "",
        r#"["board.GPIO14", "board.GND"]"#,
        &[("a.test", boot)],
    );
    let verdict = record(&timer);
    assert_eq!(verdict["clean"], true, "{verdict}");
    assert_eq!(verdict["facts"], serde_json::json!([]), "{verdict}");

    // 4. Deep sleep with a pin (ext0 on GPIO4, held low by a 10 kohm pull-down): quiet.
    let pin = esp32_sleep_project(
        s3,
        r#", "r1": { "type": "resistor-axial", "resistance": "10k" }"#,
        r#"["board.GPIO13", "board.GND"], ["board.GPIO14", "board.GND"], ["board.GPIO4", "r1.a"], ["r1.b", "board.GND"]"#,
        &[("a.test", boot)],
    );
    let verdict = record(&pin);
    assert_eq!(verdict["clean"], true, "{verdict}");
    assert_eq!(verdict["facts"], serde_json::json!([]), "{verdict}");

    // 5. Waiting in delay() / FreeRTOS idle: quiet.
    let idle = esp32_sleep_project(
        s3,
        "",
        r#"["board.GPIO18", "board.GND"]"#,
        &[("a.test", boot)],
    );
    let verdict = record(&idle);
    assert_eq!(verdict["clean"], true, "{verdict}");
    assert_eq!(verdict["facts"], serde_json::json!([]), "{verdict}");

    // 6. Deep sleep with nothing set, then reset by the board's reset button into staying awake:
    // quiet, because something reset the chip later in the run.
    let reset_test = format!(
        "open\nstep 250ms\npress @btn\npress @{reset}\nstep 10ms\nrelease @{reset}\nstep 250ms\nexpect @board.serial contains \"mode 4\"\nexpect no diagnostics\n"
    );
    let reset_dir = esp32_sleep_project(
        s3,
        r#", "btn": { "type": "tactile-switch-6mm" }"#,
        r#"["board.GPIO18", "btn.a"], ["btn.b", "board.GND"]"#,
        &[("a.test", &reset_test)],
    );
    let verdict = record(&reset_dir);
    assert_eq!(verdict["clean"], true, "{verdict}");
    assert_eq!(verdict["facts"], serde_json::json!([]), "{verdict}");
}

/// Classic ESP32: deep and light sleep with nothing set to wake it each give one `seen` line while
/// the build stays clean; a timer, an ext0 pin, `delay()`, and a later reset all stay quiet.
#[test]
fn esp32_sleep_with_no_wake_is_seen_once() {
    check_esp32_sleep_seen(false);
}

/// ESP32-S3: deep and light sleep with nothing set to wake it each give one `seen` line while the
/// build stays clean; a timer, an ext0 pin, `delay()`, and a later reset all stay quiet.
#[test]
fn esp32s3_sleep_with_no_wake_is_seen_once() {
    check_esp32_sleep_seen(true);
}

fn check_ext1_empty_mask(s3: bool) {
    let boot = "open\nstep 250ms\nexpect no diagnostics\n";

    // Mode 5: `esp_sleep_enable_ext1_wakeup(0, ...)` alone — empty mask cannot fire, so seen once.
    let empty = esp32_sleep_project(
        s3,
        "",
        r#"["board.GPIO13", "board.GND"], ["board.GPIO18", "board.GND"]"#,
        &[("a.test", boot)],
    );
    let verdict = record(&empty);
    assert_eq!(verdict["clean"], true, "{verdict}");
    let facts = verdict["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1, "{verdict}");
    assert_eq!(facts[0]["kind"], "sleep_no_wake", "{verdict}");
    let msg = facts[0]["message"].as_str().unwrap();
    assert!(
        msg.starts_with("board.mod.u1 went into deep sleep at ")
            && msg.ends_with(
                " with nothing set to wake it, so only its reset pin or its supply starts it again"
            ),
        "{msg}"
    );

    // Mode 7: empty ext1 mask plus a timer wake source stays quiet.
    let with_timer = esp32_sleep_project(
        s3,
        "",
        r#"["board.GPIO13", "board.GND"], ["board.GPIO14", "board.GND"], ["board.GPIO18", "board.GND"]"#,
        &[("a.test", boot)],
    );
    let verdict = record(&with_timer);
    assert_eq!(verdict["clean"], true, "{verdict}");
    assert_eq!(verdict["facts"], serde_json::json!([]), "{verdict}");
}

fn check_gpio_wake_no_pin(s3: bool) {
    let boot = "open\nstep 250ms\nexpect no diagnostics\n";

    // Mode 6: `esp_sleep_enable_gpio_wakeup()` with no pin configured, then light sleep — seen.
    let empty = esp32_sleep_project(
        s3,
        "",
        r#"["board.GPIO14", "board.GND"], ["board.GPIO18", "board.GND"]"#,
        &[("a.test", boot)],
    );
    let verdict = record(&empty);
    assert_eq!(verdict["clean"], true, "{verdict}");
    let facts = verdict["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1, "{verdict}");
    assert_eq!(facts[0]["kind"], "sleep_no_wake", "{verdict}");
    let msg = facts[0]["message"].as_str().unwrap();
    assert!(
        msg.starts_with("board.mod.u1 went into light sleep at ")
            && msg.ends_with(
                " with nothing set to wake it, so only its reset pin or its supply starts it again"
            ),
        "{msg}"
    );

    // Mode 8: GPIO wake with GPIO4 configured (held low by a 10 kohm pull-down) stays quiet.
    let with_pin = esp32_sleep_project(
        s3,
        r#", "r1": { "type": "resistor-axial", "resistance": "10k" }"#,
        r#"["board.GPIO21", "board.GND"], ["board.GPIO4", "r1.a"], ["r1.b", "board.GND"]"#,
        &[("a.test", boot)],
    );
    let verdict = record(&with_pin);
    assert_eq!(verdict["clean"], true, "{verdict}");
    assert_eq!(verdict["facts"], serde_json::json!([]), "{verdict}");

    // Mode 9: GPIO wake with no pin plus a timer wake source stays quiet.
    let with_timer = esp32_sleep_project(
        s3,
        "",
        r#"["board.GPIO13", "board.GND"], ["board.GPIO21", "board.GND"]"#,
        &[("a.test", boot)],
    );
    let verdict = record(&with_timer);
    assert_eq!(verdict["clean"], true, "{verdict}");
    assert_eq!(verdict["facts"], serde_json::json!([]), "{verdict}");
}

/// Classic ESP32: `esp_sleep_enable_ext1_wakeup(0, ...)` sleeps with nothing able to wake it.
#[test]
fn esp32_ext1_empty_mask_is_seen_unless_another_source_is_on() {
    check_ext1_empty_mask(false);
}

/// ESP32-S3: `esp_sleep_enable_ext1_wakeup(0, ...)` sleeps with nothing able to wake it.
#[test]
fn esp32s3_ext1_empty_mask_is_seen_unless_another_source_is_on() {
    check_ext1_empty_mask(true);
}

/// Classic ESP32: `esp_sleep_enable_gpio_wakeup()` with no pin configured sleeps in light sleep
/// with nothing able to wake it.
#[test]
fn esp32_gpio_wake_with_no_pin_is_seen_unless_a_pin_or_other_source_is_on() {
    check_gpio_wake_no_pin(false);
}

/// ESP32-S3: `esp_sleep_enable_gpio_wakeup()` with no pin configured sleeps in light sleep with
/// nothing able to wake it.
#[test]
fn esp32s3_gpio_wake_with_no_pin_is_seen_unless_a_pin_or_other_source_is_on() {
    check_gpio_wake_no_pin(true);
}
