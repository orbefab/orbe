//! `orbe test` on a screen that changed or is not saved yet, and `--accept`.

use crate::live;

use std::fs;
use std::path::Path;

use live::{Run, common, orbe};
use tempfile::TempDir;

/// The start of a test at a moment the OLED is dark, and at one where it shows Hello.
const DARK: &str = "open\nstep 10ms\nexpect @oled.display.screen shows";
const HELLO: &str = "open\nstep 266ms\nexpect @oled.display.screen shows";

/// The height of the words below a picture.
const CAPTIONS: u32 = 21;
/// What `--accept` says of a screen nobody was shown as it is now.
const LOOK: &str = "has not been shown yet, or has changed since. Look at .orbe/changed/";

/// The Block `block` with only `tests` in its `tests/`, beside its saved screen.
fn project(block: &str, tests: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    common::copy_dir(&common::repo().join("blocks").join(block), dir.path());
    fs::remove_file(dir.path().join("block.jsonc")).unwrap();
    fs::remove_file(dir.path().join("tests/hello.test")).unwrap();
    // The mark of a project, which keeps a test record.
    fs::write(
        dir.path().join("orbe.jsonc"),
        "{ \"format\": 1, \"parts\": {} }\n",
    )
    .unwrap();
    common::link_parts(dir.path());
    for (name, text) in tests {
        fs::write(dir.path().join("tests").join(name), text).unwrap();
    }
    dir
}

/// `orbe test` with `args`, which exits with `code` and prints each of `prints`.
fn test(dir: &TempDir, args: &[&str], code: i32, prints: &[&str]) -> Run {
    let run = orbe(dir.path(), &[&["test"], args].concat());
    let all = format!("{}{}", run.stdout, run.stderr);
    assert_eq!(run.code, code, "{all}");
    for text in prints {
        assert!(all.contains(text), "`{text}` is not in:\n{all}");
    }
    run
}

fn read(dir: &TempDir, file: &str) -> Vec<u8> {
    fs::read(dir.path().join(file)).unwrap_or_else(|error| panic!("{file}: {error}"))
}

/// The width and height of a PNG.
fn size(png: &[u8]) -> (u32, u32) {
    let at = |k: usize| u32::from_be_bytes(png[k..k + 4].try_into().unwrap());
    (at(16), at(20))
}

/// Darkens the first `n` lit dots of the saved screen.
fn darken(dir: &Path, n: usize) {
    let path = dir.join("tests/hello.screen");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(path, text.replacen('#', ".", n)).unwrap();
}

#[test]
fn a_changed_screen_fails_until_it_is_accepted_by_name() {
    let test_line = format!("{HELLO} tests/hello.screen\nexpect no diagnostics\n");
    let dir = project("nano-oled", &[("hello.test", &test_line)]);
    // The part files are links every test shares, and a new link to one moves its change time,
    // which the record tells of.
    let (parts, linked) = (dir.path().join("parts"), dir.path().join(".linked"));
    fs::rename(&parts, &linked).unwrap();
    common::copy_dir(&linked, &parts);
    let right = read(&dir, "tests/hello.screen");
    let run = test(&dir, &[], 0, &["1 passed, 0 failed\n"]);
    assert!(!run.stdout.contains("accept"), "{}", run.stdout);
    assert!(!dir.path().join(".orbe/changed").exists());

    darken(dir.path(), 3);
    let old = read(&dir, "tests/hello.screen");
    let changed = "CHANGED tests/hello.test:3 (scene.jsonc): the screen is not the one in tests/hello.screen\n  \
        3 of 8192 dots differ. See old and new in .orbe/changed/hello.png\n  \
        If the new screen is right, run orbe test --accept tests/hello.screen\n\
        0 passed, 1 changed\n";
    test(&dir, &[], 1, &[changed]);
    // Three screens of 128 dots at four pixels a dot, with a frame of eight.
    let picture = read(&dir, ".orbe/changed/hello.png");
    assert_eq!(size(&picture), (3 * 520 + 8, 256 + 16 + CAPTIONS));
    assert_eq!(read(&dir, "tests/hello.screen"), old);

    let json = orbe(dir.path(), &["test", "--json"]).json();
    assert_eq!(json["ok"], false);
    assert_eq!(json["data"]["changed"], 1);
    let screen = &json["data"]["tests"][0]["screen"];
    assert_eq!(screen["differ"], 3);
    assert_eq!(screen["accept"], "orbe test --accept tests/hello.screen");

    // A name no line shows runs nothing, and `all` is no name.
    for name in ["tests/helo.screen", "all"] {
        let why = format!("no `expect` line of these tests shows {name}");
        test(&dir, &["--accept", name], 2, &[&why, "tests/hello.screen"]);
    }
    let accept = ["--accept", "tests/hello.screen"];
    let said = "1 passed. 1 new screen accepted: tests/hello.screen\n";
    test(&dir, &accept, 0, &[said, "no problems found, nano.led_l"]);
    assert_eq!(read(&dir, "tests/hello.screen"), right);
    assert!(!dir.path().join(".orbe/changed/hello.png").exists());
    // The page reads the record of that run as one of the files as they are.
    let record = read(&dir, ".orbe/verdict/scene.jsonc.json");
    let record: serde_json::Value = serde_json::from_slice(&record).unwrap();
    assert_eq!(record["run"]["same"], true);
    let same = "1 passed\n  No line found tests/hello.screen changed\n";
    test(&dir, &accept, 0, &[same]);
}

#[test]
fn a_new_screen_is_saved_by_the_same_command() {
    let test_line = format!("{HELLO} tests/new.screen\n");
    let dir = project("nano-oled", &[("a.test", &test_line)]);
    let new = "NEW tests/a.test:3 (scene.jsonc): tests/new.screen is not saved yet\n  \
        See it in .orbe/changed/new.png\n  \
        If the new screen is right, run orbe test --accept tests/new.screen\n0 passed, 1 new\n";
    test(&dir, &[], 1, &[new]);
    assert_eq!(
        size(&read(&dir, ".orbe/changed/new.png")),
        (528, 272 + CAPTIONS)
    );
    test(
        &dir,
        &["--accept", "tests/new.screen"],
        0,
        &["no problems found, nano.led_l"],
    );
    let hello = read(&dir, "tests/hello.screen");
    assert_eq!(read(&dir, "tests/new.screen"), hello);

    // It is saved when a later line fails, and not looked for when an earlier one does.
    let accept = ["--accept", "tests/late.screen"];
    let write = |text: String| fs::write(dir.path().join("tests/a.test"), text).unwrap();
    let shows = "expect @oled.display.screen shows tests/late.screen";
    write(format!(
        "open\nstep 266ms\nexpect @nano.led_l lit\n{shows}\n"
    ));
    let said = "0 passed, 1 failed\n  No line compared a screen with tests/late.screen\n";
    test(&dir, &accept, 1, &["FAIL tests/a.test:3", said]);
    write(format!(
        "open\nstep 266ms\n{shows}\nexpect @nano.led_l lit\n"
    ));
    // Nobody was shown it yet.
    test(&dir, &accept, 1, &[LOOK]);
    assert!(!dir.path().join("tests/late.screen").exists());
    let said = "0 passed, 1 failed. 1 new screen accepted: tests/late.screen\n";
    test(&dir, &accept, 1, &["FAIL tests/a.test:4", said]);
    assert_eq!(read(&dir, "tests/late.screen"), hello);
}

/// The picture shows Hello. By the time of the yes the screen is dark, so it takes another look.
#[test]
fn only_the_screen_that_was_shown_is_accepted() {
    let write = |dir: &TempDir, text: &str| {
        let text = format!("{text} tests/new.screen\n");
        fs::write(dir.path().join("tests/a.test"), text).unwrap();
    };
    let dir = project("nano-oled", &[]);
    write(&dir, HELLO);
    test(&dir, &[], 1, &["NEW tests/a.test:3 "]);
    write(&dir, DARK);
    let accept = ["--accept", "tests/new.screen"];
    let json = orbe(dir.path(), &["test", "--json", accept[0], accept[1]]).json();
    assert_eq!(json["ok"], false);
    let why = json["data"]["not_accepted"][0].as_str().unwrap();
    assert!(why.contains(LOOK), "{why}");
    assert!(!dir.path().join("tests/new.screen").exists());
    test(&dir, &accept, 0, &["1 new screen accepted"]);
    assert!(!read(&dir, "tests/new.screen").contains(&b'#'));
}

/// `a/b.screen` and `a-b.screen` take one picture name, and show one screen here.
#[test]
fn a_picture_of_another_file_or_of_the_same_run_is_no_look() {
    let of = |file: &str| format!("{HELLO} tests/{file}.screen\n");
    let (a, b) = (of("a/b"), of("a-b"));
    let dir = project("nano-oled", &[("a.test", &a), ("b.test", &b)]);
    fs::create_dir(dir.path().join("tests/a")).unwrap();
    let accept = ["--accept", "tests/a-b.screen"];
    test(&dir, &accept, 1, &[LOOK]);
    test(
        &dir,
        &["tests/a.test"],
        1,
        &["See it in .orbe/changed/a-b.png"],
    );
    test(&dir, &accept, 1, &[LOOK]);
    assert!(!dir.path().join("tests/a-b.screen").exists());

    // A run that ends before it prints its results showed nobody a screen.
    let unread = dir.path().join("tests/c.test");
    fs::write(&unread, [0xff]).unwrap();
    test(
        &dir,
        &["--accept", "tests/a/b.screen"],
        3,
        &["tests/c.test"],
    );
    fs::remove_file(unread).unwrap();
    test(&dir, &accept, 1, &[LOOK]);
    test(
        &dir,
        &accept,
        1,
        &["1 new screen accepted: tests/a-b.screen"],
    );
}

/// The dark screen was shown once, and not by the last run.
#[test]
fn only_a_picture_of_the_last_run_counts() {
    let (dark, hello) = (
        format!("{DARK} tests/x.screen\n"),
        format!("{HELLO} tests/x.screen\n"),
    );
    let dir = project("nano-oled", &[("a.test", &hello), ("b.test", &dark)]);
    let own = dir.path().join(".orbe/changed/own.png");
    test(&dir, &[], 1, &["0 passed, 2 new\n", "changed/x-2.png"]);
    fs::write(&own, "not a picture of orbe's").unwrap();
    fs::remove_file(dir.path().join("tests/b.test")).unwrap();
    test(&dir, &[], 1, &["0 passed, 1 new\n"]);
    assert!(!dir.path().join(".orbe/changed/x-2.png").exists());
    assert!(own.exists());
    fs::write(dir.path().join("tests/a.test"), dark).unwrap();
    // The reason has a line of its own.
    let why = format!("0 passed, 1 failed\n  tests/x.screen {LOOK}x.png");
    test(&dir, &["--accept", "tests/x.screen"], 1, &[&why]);
    assert!(!dir.path().join("tests/x.screen").exists());
}

/// Each screen goes to the file its yes names, one after the other, though both lines take both.
#[test]
fn one_of_several_screens_passes_and_a_new_one_goes_to_the_file_named() {
    let both = "shows one of tests/a.screen tests/b.screen";
    let text = format!(
        "{DARK} one of tests/a.screen tests/b.screen\nstep 256ms\nexpect @oled.display.screen {both}\n"
    );
    let dir = project("nano-oled", &[("a.test", &text)]);
    let hello = read(&dir, "tests/hello.screen");
    test(&dir, &[], 1, &["NEW tests/a.test:3 "]);
    let accept_b = ["--accept", "tests/b.screen"];
    let then_a = [
        "NEW tests/a.test:5 (scene.jsonc): tests/a.screen is not saved yet",
        "1 new screen accepted: tests/b.screen",
    ];
    // The picture so far is of the other file.
    test(&dir, &accept_b, 1, &[LOOK]);
    test(&dir, &accept_b, 1, &then_a);
    test(&dir, &["--accept", "tests/a.screen"], 0, &["1 passed. "]);
    assert_eq!(read(&dir, "tests/a.screen"), hello);
    assert!(!read(&dir, "tests/b.screen").contains(&b'#'));
    test(&dir, &[], 0, &["1 passed, 0 failed\n"]);

    // The closest is named when none fits.
    let lit = String::from_utf8(hello.clone()).unwrap();
    fs::write(dir.path().join("tests/a.screen"), lit.replacen('#', ".", 1)).unwrap();
    let closest = "the screen is in none of the files, and tests/a.screen is the closest\n  \
        1 of 8192 dots differs. ";
    test(&dir, &[], 1, &[closest]);
}

/// Two tests that agree on a new screen save it. Two that do not, or a third that ran out of
/// time, save nothing.
#[test]
fn tests_side_by_side_accept_one_screen_only_when_they_agree() {
    let dark = format!("{DARK} tests/new.screen\n");
    // Another spelling of the same file.
    let hello = format!("{HELLO} ./tests//new.screen\n");
    let dir = project("nano-oled", &[("a.test", &dark), ("b.test", &hello)]);
    let accept = ["--accept", "./tests/new.screen", "tests/new.screen"];
    let why = "0 passed, 2 failed\n  No new screen accepted: tests/new.screen is one screen at \
        tests/a.test:3 and another at tests/b.test:3, so give each its own file\n";
    test(&dir, &accept, 1, &[why]);
    assert!(!dir.path().join("tests/new.screen").exists());

    fs::write(dir.path().join("tests/b.test"), &dark).unwrap();
    let slow = dir.path().join("tests/c.test");
    fs::write(&slow, "open\nstep 7000s\nexpect no diagnostics\n").unwrap();
    let late = [&accept[..], &["--step-timeout", "500ms"]].concat();
    let why = "1 timed out\n  No new screen accepted: tests/c.test timed out\n";
    test(&dir, &late, 1, &[why]);
    assert!(!dir.path().join("tests/new.screen").exists());

    fs::remove_file(slow).unwrap();
    test(&dir, &[], 1, &["0 passed, 2 new\n"]);
    let said = "2 passed. 1 new screen accepted: tests/new.screen\n";
    test(&dir, &accept, 0, &[said]);
    test(&dir, &[], 0, &["2 passed, 0 failed\n"]);
}

#[test]
fn a_colour_screen_is_saved_and_compared_in_its_colours() {
    let text = "open\nstep 1500ms\nexpect @lcd.display.screen shows tests/hello.rgb565\n\
        expect warning rating.voltage @lcd.VCC\nexpect warning rating.current @lcd.backlight.i\n";
    let dir = project("nano-lcd-st7789", &[("a.test", text)]);
    test(&dir, &[], 1, &["NEW tests/a.test:3 "]);
    let accept = ["--accept", "tests/hello.rgb565"];
    test(&dir, &accept, 0, &["1 passed. "]);
    let mut saved = read(&dir, "tests/hello.rgb565");
    assert_eq!(saved.len(), 240 * 240 * 2);
    // The dot at 30, 30 is red. Two bytes a dot, high byte first.
    let red = (30 * 240 + 30) * 2;
    assert_eq!(saved[red..red + 2], [0xf8, 0x00]);
    saved[red..red + 2].copy_from_slice(&[0x00, 0x1f]);
    fs::write(dir.path().join("tests/hello.rgb565"), saved).unwrap();
    test(&dir, &[], 1, &["1 of 57600 dots differs. "]);
    let picture = read(&dir, ".orbe/changed/hello.rgb565.png");
    assert_eq!(size(&picture), (3 * 488 + 8, 480 + 16 + CAPTIONS));
}
