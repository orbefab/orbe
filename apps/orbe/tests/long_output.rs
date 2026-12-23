//! Text past 8,000 characters goes to a file. Every warning and error in it still prints, by the
//! real binary, on a Nano whose sketch floods its serial port.

#![cfg(target_os = "linux")]

#[path = "../../../packages/scene/tests/common/mod.rs"]
mod common;
#[allow(dead_code)]
#[path = "session/harness.rs"]
mod harness;
#[path = "registry_env.rs"]
mod registry_env;

use std::fs;
use std::path::Path;

use harness::{Run, Runtime};
use tempfile::TempDir;

/// The most characters a command prints as text.
const MOST: usize = 8_000;

/// A Nano that runs `tests/firmware/<sketch>`, and a 9 V battery across a potentiometer. Turned
/// up, its wiper puts more than a pin's rating on each tap of a resistor ladder, one of the
/// first `taps` digital pins from D2. With `slowly`, a capacitor charges first, so that comes
/// some 200 ms later.
fn ladder(sketch: &str, taps: usize, slowly: bool) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    for id in [
        "nano-board",
        "usb-cable-mini-b",
        "battery-9v",
        "potentiometer-wh148",
        "resistor-axial",
        "capacitor-electrolytic-radial",
    ] {
        common::install_part(id, &dir.path().join("parts").join(id));
    }
    let build = dir.path().join("build");
    fs::create_dir_all(&build).unwrap();
    let hex = common::repo().join(format!("apps/orbe/tests/firmware/{sketch}/{sketch}.hex"));
    fs::copy(hex, build.join("sketch.hex")).unwrap();
    let capacitance = if slowly { "220uF" } else { "1nF" };
    let mut parts = String::new();
    let mut wires = String::new();
    for tap in 0..taps {
        let above = match tap {
            0 => "cap.pos".to_string(),
            _ => format!("r{}.b", tap - 1),
        };
        parts.push_str(&format!(
            r#""r{tap}": {{ "type": "resistor-axial", "resistance": "100" }}, "#
        ));
        wires.push_str(&format!(
            r#"["{above}", "r{tap}.a"], ["r{tap}.b", "nano.D{}"], "#,
            tap + 2
        ));
    }
    fs::write(
        dir.path().join("scene.jsonc"),
        format!(
            r#"{{
  "format": 4,
  "parts": {{
    "nano": {{ "type": "nano-board", "firmware": "build/sketch.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "battery": {{ "type": "battery-9v" }},
    "pot": {{ "type": "potentiometer-wh148", "resistance": 1000, "position": 0.1 }},
    {parts}
    "load": {{ "type": "resistor-axial", "resistance": "10k" }},
    "charge": {{ "type": "resistor-axial", "resistance": "1k" }},
    "cap": {{ "type": "capacitor-electrolytic-radial", "capacitance": "{capacitance}" }},
  }},
  "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }},
  "wires": [
    ["battery.neg", "nano.GND"], ["pot.b", "battery.pos"], ["pot.a", "battery.neg"],
    ["pot.wiper", "charge.a"], ["charge.b", "cap.pos"], ["cap.neg", "nano.GND"],
    {wires}
    ["r{}.b", "load.a"], ["load.b", "nano.GND"],
  ],
}}
"#,
            taps - 1
        ),
    )
    .unwrap();
    dir
}

/// A session, and the folder its long text goes to.
struct Session {
    dir: TempDir,
    runtime: Runtime,
    temp: TempDir,
}

impl Session {
    /// A session on [`ladder`], with one tap that rises slowly from now on.
    fn turned_up(sketch: &str) -> Session {
        let session = Session::open(sketch, 1, true);
        session.turn_up();
        session
    }

    fn open(sketch: &str, taps: usize, slowly: bool) -> Session {
        let session = Session {
            dir: ladder(sketch, taps, slowly),
            runtime: Runtime::new(),
            temp: tempfile::tempdir().unwrap(),
        };
        session.orbe(&["open"]).ok();
        session.orbe(&["step", "10ms"]).ok();
        session
    }

    fn turn_up(&self) {
        self.orbe(&["set", "@pot.position", "0.95"]).ok();
    }

    /// Plays until the session is `ms` in. It plays in real time, slower on a busy machine.
    fn play_to(&self, ms: f64) {
        self.orbe(&["play"]).ok();
        harness::wait_until("the session has played", || {
            self.orbe(&["snapshot", "--json"]).ok().json()["t_ms"].as_f64() > Some(ms)
        });
    }

    fn orbe(&self, args: &[&str]) -> Run {
        let mut command = self.runtime.command(self.dir.path(), args);
        Run::new(command.env("TMPDIR", self.temp.path()).output().unwrap())
    }

    /// The whole text the last long output of `command` left in its file.
    fn file(&self, command: &str) -> String {
        let mut found = fs::read_dir(self.temp.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| names(path, command));
        let path = found.next().expect("the long text is in a file");
        assert!(found.next().is_none(), "one file for one long output");
        fs::read_to_string(path).unwrap()
    }
}

fn names(path: &Path, command: &str) -> bool {
    let name = path.file_name().unwrap().to_str().unwrap();
    name.starts_with(&format!("orbe-{command}-"))
}

/// The one line of `printed` that holds `text`.
fn line<'a>(printed: &'a str, text: &str) -> &'a str {
    let mut lines = printed.lines().filter(|line| line.contains(text));
    let line = lines
        .next()
        .unwrap_or_else(|| panic!("no `{text}` in {printed}"));
    assert_eq!(lines.next(), None, "{printed}");
    line
}

/// `run` printed the first line of `whole`, its long text, and where the rest is.
fn is_cut(run: &Run, whole: &str) {
    let printed = &run.stdout;
    assert!(whole.chars().count() > MOST, "{whole}");
    assert!(printed.chars().count() <= MOST, "{printed}");
    assert_eq!(printed.lines().next(), whole.lines().next());
    let count = whole.chars().count();
    line(printed, &format!(", {count} characters, are in "));
}

/// `text` as the whole text says it, on a line of its own in what `run` printed.
fn still_says(run: &Run, whole: &str, text: &str) {
    assert_eq!(line(&run.stdout, text), line(whole, text));
}

#[test]
fn a_step_prints_the_one_warning_a_serial_flood_buries() {
    let session = Session::turned_up("flood");
    let run = session.orbe(&["step", "1s"]).ok();
    let whole = session.file("step");
    is_cut(&run, &whole);
    still_says(&run, &whole, "warning[rating.voltage] nano.D2 reaches ");
    line(&run.stdout, " more lines, with 1 warning in them:");
}

#[test]
fn a_step_prints_each_of_six_warnings_a_serial_flood_buries() {
    let session = Session::open("flood", 6, false);
    // What `play` held lists before the step's own, so the flood comes before the warnings.
    session.play_to(300.0);
    session.turn_up();
    let run = session.orbe(&["step", "1s"]).ok();
    let whole = session.file("step");
    is_cut(&run, &whole);
    for pin in 2..8 {
        let warning = format!("warning[rating.voltage] nano.D{pin} reaches ");
        still_says(&run, &whole, &warning);
    }
    line(&run.stdout, " more lines, with 6 warnings in them:");
}

#[test]
fn a_step_that_fails_its_until_prints_the_error_first_and_the_warning() {
    let session = Session::turned_up("flood");
    let never = "serial contains \"never\"";
    let run = session.orbe(&["step", "--until", never, "--timeout", "1s"]);
    assert_eq!(run.code, 1, "{}", run.stdout);
    let whole = session.file("step");
    is_cut(&run, &whole);
    still_says(&run, &whole, "error[until_timeout]: ");
    still_says(&run, &whole, "  expected: serial contains \"never\"");
    still_says(&run, &whole, "warning[rating.voltage] nano.D2 reaches ");
    line(
        &run.stdout,
        " more lines, with 1 error and 1 warning in them:",
    );
    let at = |text: &str| run.stdout.find(text).unwrap();
    assert!(at("error[until_timeout]") < at("warning[rating.voltage]"));
}

#[test]
fn a_step_that_lists_its_edges_prints_the_warning() {
    let session = Session::turned_up("flood");
    let run = session.orbe(&["step", "1s", "--edges"]).ok();
    let whole = session.file("step");
    is_cut(&run, &whole);
    still_says(&run, &whole, "warning[rating.voltage] nano.D2 reaches ");
}

#[test]
fn a_pause_prints_the_warning_of_what_play_ran() {
    let session = Session::turned_up("flood");
    session.play_to(1_200.0);
    let run = session.orbe(&["pause"]).ok();
    let whole = session.file("pause");
    is_cut(&run, &whole);
    still_says(&run, &whole, "warning[rating.voltage] nano.D2 reaches ");
}

/// Six pins that pass their rating by the same amount share one line, which counts as six.
#[test]
fn a_warning_six_pins_share_counts_as_six() {
    let session = Session::open("flood", 6, true);
    session.turn_up();
    let run = session.orbe(&["step", "1s"]).ok();
    let whole = session.file("step");
    is_cut(&run, &whole);
    still_says(
        &run,
        &whole,
        "warning[rating.voltage] nano.D2, and likewise nano.D3 ",
    );
    line(&run.stdout, " more lines, with 6 warnings in them:");
}

/// A sketch that prints a warning's words has them in its serial text alone. They are never
/// listed as a warning, counted as one or held back from the file.
#[test]
fn a_warning_a_sketch_makes_up_never_passes_for_one() {
    let session = Session::turned_up("fake_warning");
    let run = session.orbe(&["step", "1s"]).ok();
    let whole = session.file("step");
    assert!(whole.contains("warning[fake] nano.D9 is on fire"));
    is_cut(&run, &whole);
    still_says(&run, &whole, "warning[rating.voltage] nano.D2 reaches ");
    line(&run.stdout, " more lines, with 1 warning in them:");
    assert!(!run.stdout.contains("warning[fake]"), "{}", run.stdout);

    // With no real warning left to raise, the start and the path print as they always did.
    let quiet = session.orbe(&["step", "1s"]).ok();
    let lines: Vec<&str> = quiet.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}", quiet.stdout);
    assert!(lines[1].starts_with("... and 2 more lines. All 3 lines, "));
}

/// 90 parts with no place in the layout give 90 warnings, more than fit. Each prints in full or
/// in few words, or is in the count of the rest.
#[test]
fn warnings_too_long_to_print_are_named_or_counted() {
    let dir = tempfile::tempdir().unwrap();
    let resistor = dir.path().join("parts/resistor-axial");
    common::install_part("resistor-axial", &resistor);
    let parts: String = (0..90)
        .map(|n| format!(r#""r{n}": {{ "type": "resistor-axial", "resistance": "1k" }}, "#))
        .collect();
    let scene = format!(
        r#"{{ "format": 4, "ground": "r0.b", "parts": {{ {parts} }}, "wires": [["r0.a", "r1.a"]] }}"#
    );
    fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::new();
    let mut command = runtime.command(dir.path(), &["lint"]);
    let run = Run::new(command.env("TMPDIR", temp.path()).output().unwrap());
    let printed = run.stdout.matches("warning[").count();
    let more = line(&run.stdout, " warnings that do not fit here");
    let more: usize = more.split_whitespace().nth(2).unwrap().parse().unwrap();
    let json = runtime.orbe(dir.path(), &["lint", "--json"]).json();
    let all = json["data"]["diagnostics"].as_array().unwrap().len();
    assert_eq!(printed + more, all, "{}", run.stdout);
    assert!(run.stdout.chars().count() <= MOST);
}
