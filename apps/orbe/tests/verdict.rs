//! The build verdict end to end: what an `accept` entry covers, what `orbe check` and
//! `orbe test` count, and the test record `orbe sheet` reads.

mod live;
#[path = "registry_env.rs"]
mod registry_env;

use std::fs;

use live::{orbe, project};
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

/// 7 V on the Nano's 5V pin reaches both chips on that rail. An accept on the CH340G's VCC
/// covers its warning alone, and the ATmega's stays a problem.
#[test]
fn a_pin_accept_leaves_another_part_on_the_same_net_a_problem() {
    let dir = nano_project(
        r#"[{ "warning": "rating.voltage", "pin": "usb_serial.VCC", "why": "The CH340G takes it." }]"#,
        "nano.5V",
        "",
        "",
        SETTLE,
    );
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    let problems = problems(&run.stdout);
    assert_eq!(problems.len(), 1, "{}", run.stdout);
    assert!(
        problems[0].contains("-0.5 V to 6 V rating"),
        "{}",
        run.stdout
    );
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
    assert!(
        all.contains("no build problem before a run, 1 accepted in the scene"),
        "{all}"
    );

    let json = orbe(dir.path(), &["check", "--json"]).json();
    let data = &json["data"];
    assert_eq!(data["problems"], 0, "{json}");
    assert_eq!(data["orbe_limits"], 0, "{json}");
    assert_eq!(data["accepted"], 1, "{json}");
    assert_eq!(data["diagnostics"][0]["accepted"], true, "{json}");
    assert!(
        data["summary"].as_str().unwrap().contains("1 accepted"),
        "{json}"
    );

    // The unpowered chip's open pins float, which this test leaves as problems.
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
    let dir = nano_project("", "nano.VIN", "", "", SETTLE);
    fs::write(dir.path().join("orbe.jsonc"), "{ \"format\": 1 }\n").unwrap();
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);

    let sheet = orbe(&dir.path().join("tests"), &["sheet", "../scene.jsonc"]);
    assert_eq!(sheet.code, 0, "{}{}", sheet.stdout, sheet.stderr);
    assert!(
        sheet.stdout.contains(
            "Build scene.jsonc: clean\n  from the last `orbe test` run, of tests/a.test\n"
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

/// The verdict names the catalog with a hash of the part versions `orbe.jsonc` pins for the
/// parts the scene read, and its record lists those versions, so the run can be repeated on
/// the same catalog records.
#[test]
fn the_verdict_names_the_catalog_versions_it_judged() {
    let dir = nano_project("", "nano.VIN", "", "", SETTLE);
    let pins = |jack: &str| {
        format!(
            r#"{{ "format": 1, "catalogs": ["@orbefab"], "parts": {{
  "barrel-jack-dc21": {{ "version": "{jack}", "hash": "sha256:{zero}" }},
  "nano-board": {{ "version": "0.3.5", "hash": "sha256:{zero}" }},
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
        serde_json::json!({ "barrel-jack-dc21": "0.1.2", "nano-board": "0.3.5" }),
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

/// A run that stops at something orbe cannot run names the whole `orbe snapshot` command.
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
        run.stdout.contains("hint: run `orbe snapshot` to see"),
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
        run.stdout
            .contains("accepted     rating.current on nano.D13 in the scene. A short test load.\n"),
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
            .contains("accepted     rating.voltage on led2.v in the scene. A reverse test.\n"),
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
