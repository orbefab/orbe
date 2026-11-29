//! `orbe test` knows its script, so each input it makes lands at the time the script reaches,
//! even where a step before it tried past that time. A live session, which cannot know what
//! comes next, lands each input as it always has: at the first time no attempt has passed.

use std::path::{Path, PathBuf};

use orbe_session::{Command, Files, Live, test};

/// Two switches that each charge 5 pF through 1 kohm, so the first step after each edge is
/// tried too long and shortened. An LDR across the 5 V source and a potentiometer into 10 kohm
/// read the light and the position at once.
fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/declared-inputs")
}

fn devkitc() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blocks/devkitc-button-led")
}

/// Each line `script` printed, run as `orbe test` runs a test file of the project at `root`.
/// The test must pass.
fn tested(root: &Path, script: &str) -> Vec<String> {
    let report = test::run(Files::disk(), &root.join("tests/inputs.test"), script, root);
    let lines = report
        .lines
        .iter()
        .map(|line| line.reply.text())
        .collect::<Vec<_>>();
    assert!(report.passed(), "{}", lines.join("\n"));
    lines
}

/// Each line `script` printed, run one command at a time on a live session.
fn live(root: &Path, script: &str) -> Vec<String> {
    let mut live = Live::new("t", Files::disk());
    script
        .lines()
        .filter_map(|line| Command::parse(line, root).unwrap())
        .map(|command| live.run(&command).text())
        .collect()
}

fn printed(lines: &[String], text: &str) -> bool {
    lines.iter().any(|line| line.contains(text))
}

/// A press, a release, a world `set` and a live param's `set`, each asked for inside the first
/// attempt after an edge, land at the asked time, and a read 1 ps later shows each of them.
const EACH_KIND: &str = "open
step 10ms
press @sw1
step 2ns
press @sw2
step 1ps
expect @sw2.i > 100nA
step 499ps
release @sw1
step 1ps
expect @sw1.i < 1nA
step 299ps
set light 50
step 1ps
expect @ldr.i > 2.49mA
expect @ldr.i < 2.51mA
step 299ps
set @pot1.position 0.8
step 1ps
expect @r2.i > 86.2uA
expect @r2.i < 86.3uA
";

#[test]
fn each_input_a_test_makes_lands_at_its_time() {
    let lines = tested(&fixture(), EACH_KIND);
    for landed in [
        "pressed sw1 at t=10ms;",
        "pressed sw2 at t=10.000002ms;",
        "released sw1 at t=10.0000025ms;",
        "set light to 50 lx at t=10.0000028ms;",
        "set pot1.position to 0.8 at t=10.0000031ms;",
    ] {
        assert!(printed(&lines, landed), "{landed}\n{}", lines.join("\n"));
    }
}

/// The same commands on a live session land the release, the light and the position at the
/// end of the attempt that passed their time, as before, so a read 1 ps later shows none of them.
#[test]
fn a_live_session_lands_the_same_inputs_after_the_attempt_that_passed_them() {
    let lines = live(&fixture(), EACH_KIND);
    for landed in [
        "pressed sw1 at t=10ms;",
        "pressed sw2 at t=10.000002ms;",
        "released sw1 at t=10.000003ms;",
        "set light to 50 lx at t=10.000003ms;",
        "set pot1.position to 0.8 at t=10.000004ms;",
    ] {
        assert!(printed(&lines, landed), "{landed}\n{}", lines.join("\n"));
    }
    assert!(printed(&lines, "ldr.i = 15.0 mA"), "{}", lines.join("\n"));
}

/// The button test's press, and a press at 200 ms after a step whose last attempt tried past
/// 200 ms (to 203.20734287 ms). The pin the button pulls low falls at the asked time, and the LED
/// turns green. The same holds when the step to 200 ms is split after the attempt that passed it,
/// so a declaration made only once the time is near would be too late.
#[test]
fn the_devkitc_press_lands_at_its_declared_time() {
    for (at, steps) in [
        ("400ms", "step 400ms"),
        ("200ms", "step 200ms"),
        ("200ms", "step 199700us\nstep 300us"),
    ] {
        let script = format!(
            "open\n{steps}\npress @btn1\nstep 80ms\nexpect @board.led rgb(0,40,0)\nexpect no diagnostics\n"
        );
        let lines = tested(&devkitc(), &script);
        assert!(
            printed(&lines, &format!("pressed btn1 at t={at};")),
            "{at} ({steps}):\n{}",
            lines.join("\n")
        );
        assert!(
            printed(&lines, &format!("\n  {at} board.GPIO4 low")),
            "{at} ({steps}):\n{}",
            lines.join("\n")
        );
    }
}

/// A live session lands the 200 ms press after the attempt that passed 200 ms.
#[test]
fn a_live_devkitc_press_lands_after_the_attempt_that_passed_200_ms() {
    let lines = live(&devkitc(), "open\nstep 200ms\npress @btn1\n");
    assert!(
        printed(&lines, "pressed btn1 at t=203.20734287ms;"),
        "{}",
        lines.join("\n")
    );
}

/// Two params set at one time both land there, as a run with both scheduled there has them.
#[test]
fn two_inputs_at_one_time_both_land_there() {
    let script = "open\nstep 10ms\nset @pot1.position 0.8\nset light 50\nexpect @r2.i > 86.2uA\n";
    let lines = tested(&fixture(), script);
    for landed in [
        "set pot1.position to 0.8 at t=10ms;",
        "set light to 50 lx at t=10ms;",
    ] {
        assert!(printed(&lines, landed), "{landed}\n{}", lines.join("\n"));
    }
    let lines = live(&fixture(), script);
    assert!(
        printed(&lines, "set light to 50 lx at t=10.000000001ms;"),
        "{}",
        lines.join("\n")
    );
}

/// A `set` to the value already in force changes nothing and declares nothing, so the rest
/// of the test prints what it prints without those lines. A release inside its switch's gap
/// after the press is moved, and it prints where it lands. The inputs after both still land at
/// their times.
#[test]
fn a_set_that_changes_nothing_or_an_input_that_is_moved_leaves_the_rest_on_time() {
    let base = "open\nstep 10ms\npress @sw1\nstep 2ns\npress @sw2\nstep 500ps\n";
    let tail = "release @sw1\nstep 1ps\nexpect @sw1.i < 1nA\nget @r1.i\nget @c2.v\n";
    let plain = tested(&fixture(), &format!("{base}{tail}"));
    let already = "set light 300\nset @pot1.position 0.5\n";
    let mut lines = tested(&fixture(), &format!("{base}{already}{tail}"));
    let unchanged = lines.drain(6..8).collect::<Vec<_>>();
    assert!(
        unchanged[0].starts_with("light is already 300 lx")
            && unchanged[1].starts_with("pot1.position is already 0.5"),
        "{}",
        unchanged.join("\n")
    );
    assert_eq!(lines, plain);

    let lines = tested(&fixture(), &format!("{base}release @sw2\n{tail}"));
    for landed in [
        "released sw2 at t=10.000004ms;",
        "released sw1 at t=10.0000025ms;",
    ] {
        assert!(printed(&lines, landed), "{landed}\n{}", lines.join("\n"));
    }
}
