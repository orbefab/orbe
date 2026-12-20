//! The edge check and the run's notes on what it simplifies, on Blocks as a maker runs them: a
//! long wire on an I2C line marks it `near` with the fix, a reading a simplification affects
//! carries its note, and `open` gives one line for what the run did not check.

use std::path::{Path, PathBuf};

use orbe_session::{Command, Files, Live};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if path.is_dir() {
            walk(&path, &format!("{prefix}{name}/"), out);
        } else {
            out.push((format!("{prefix}{name}"), std::fs::read(&path).unwrap()));
        }
    }
}

/// Block `block` opened as it ships, its scene's text passed through `edit`.
fn open(block: &str, edit: impl Fn(String) -> String) -> (Live, String) {
    let mut files = Vec::new();
    walk(&repo().join("blocks").join(block), "", &mut files);
    for (name, bytes) in &mut files {
        if name == "scene.jsonc" {
            let text = edit(String::from_utf8(bytes.clone()).unwrap());
            *bytes = text.into_bytes();
        }
    }
    let mut catalog = Vec::new();
    walk(&repo().join("parts"), "", &mut catalog);
    let files = Files::memory(files).with_catalog(catalog);
    let mut live = Live::new("t", files);
    let reply = live.run(&Command::Open(PathBuf::from("scene.jsonc")));
    assert!(reply.ok(), "{}", reply.text());
    (live, reply.text())
}

fn run(live: &mut Live, line: &str) -> orbe_session::Reply {
    live.run(&Command::parse(line, Path::new("")).unwrap().unwrap())
}

/// The I2C backpack's `SDA` and `SCL` jumpers given `length` each.
fn long_i2c(length: &str) -> impl Fn(String) -> String {
    let length = length.to_string();
    move |text: String| {
        text.replace(
            r#"["bb.a8", "lcd.SDA"]"#,
            &format!(r#"["bb.a8", "lcd.SDA", {{ "length": "{length}" }}]"#),
        )
        .replace(
            r#"["bb.a9", "lcd.SCL"]"#,
            &format!(r#"["bb.a9", "lcd.SCL", {{ "length": "{length}" }}]"#),
        )
    }
}

/// The edge readings near their limit after the LCD's first 1.2 s.
fn edges_near(length: &str) -> Vec<orbe_session::NearRead> {
    let (mut live, _) = open("nano-lcd1602-i2c", long_i2c(length));
    assert!(run(&mut live, "step 1200ms").ok());
    let seen = live.seen(&[]).unwrap();
    assert!(seen.warnings.is_empty(), "{:?}", seen.warnings);
    (seen.near.into_iter())
        .filter(|read| read.text().contains("slowest edge"))
        .collect()
}

#[test]
fn an_i2c_line_that_passes_only_with_short_wires_is_near_with_the_fix() {
    assert!(edges_near("20cm").is_empty());
    let near = edges_near("1m");
    assert_eq!(near.len(), 2, "{near:?}");
    for read in &near {
        assert!(
            read.text()
                .contains("so twice its wiring would take it past"),
            "{}",
            read.text()
        );
        assert!(read.fix().contains("Keep them short"), "{}", read.fix());
        assert!(!read.inside());
    }
}

#[test]
fn an_i2c_line_too_slow_for_its_clock_warns_once() {
    let (mut live, _) = open("nano-lcd1602-i2c", long_i2c("150cm"));
    assert!(run(&mut live, "step 1200ms").ok());
    let seen = live.seen(&[]).unwrap();
    let slow: Vec<_> = (seen.warnings.iter())
        .filter(|d| d.code == "net.slow_edge")
        .collect();
    assert_eq!(slow.len(), 2, "{:?}", seen.warnings);
    // The screen still shows its text, since the run lands each edge at once.
    let text = run(&mut live, "get @lcd.text").text();
    assert!(text.contains("Hello"), "{text}");
}

#[test]
fn a_reading_past_the_records_carries_its_note_and_open_counts_them() {
    let (mut live, opened) = open("nano-lcd-st7789", |text| text);
    assert!(
        opened.contains("2 things not checked in this scene; `orbe sheet --only bench` lists them"),
        "{opened}"
    );
    assert!(run(&mut live, "step 100ms").ok());
    let sck = run(&mut live, "get @nano.D13");
    assert!(sck.ok(), "{}", sck.text());
    assert!(
        sck.text().contains("sends SPI as records, so"),
        "{}",
        sck.text()
    );
    // A reading of a pin the records do not reach carries none.
    let supply = run(&mut live, "get @nano.5V");
    assert!(!supply.text().contains("note:"), "{}", supply.text());
}

#[test]
fn a_wait_for_a_level_on_a_bus_that_runs_as_records_is_refused() {
    let (mut live, _) = open("nano-lcd-st7789", |text| text);
    let reply = run(&mut live, "step --until @nano.D13 high --timeout 10ms");
    assert!(!reply.ok());
    assert!(
        reply
            .text()
            .contains("carries an SPI bus that runs as records"),
        "{}",
        reply.text()
    );
}
