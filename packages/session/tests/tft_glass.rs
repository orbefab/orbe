//! A colour glass read pixel by pixel, with `pixel` and with `shows` of an `.rgb565` file, on
//! `blocks/nano-lcd-st7789`. Its sketch fills the 240 x 240 glass black, paints a red, a green
//! and a blue square 60 pixels wide at (20, 20), (90, 20) and (160, 20), and writes Hello in
//! white below them.

use std::path::{Path, PathBuf};

use orbe_session::{Code, Command, Data, Files, Live};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every file under `dir`, named by its path from `dir` after `prefix`.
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

const RED: u16 = 0xf800;
const GREEN: u16 = 0x07e0;
const BLUE: u16 = 0x001f;
const WHITE: u16 = 0xffff;

/// The picture the sketch draws, as RGB565: each lit pixel of the Block's `tests/hello.screen`
/// takes the colour of the square it falls in, or white for the letters, and a dark one black.
fn drawn() -> Vec<u16> {
    let rows =
        std::fs::read_to_string(repo().join("blocks/nano-lcd-st7789/tests/hello.screen")).unwrap();
    let mut pixels = Vec::new();
    for (y, row) in rows.lines().enumerate() {
        assert_eq!(row.len(), 240, "row {y}");
        for (x, dot) in row.bytes().enumerate() {
            let square = (20..80).contains(&y);
            pixels.push(match dot {
                b'.' => 0,
                b'#' if square && (20..80).contains(&x) => RED,
                b'#' if square && (90..150).contains(&x) => GREEN,
                b'#' if square && (160..220).contains(&x) => BLUE,
                b'#' => WHITE,
                other => panic!("({x}, {y}) is {other}"),
            });
        }
    }
    assert_eq!(pixels.len(), 240 * 240);
    pixels
}

fn bytes(pixels: &[u16]) -> Vec<u8> {
    pixels
        .iter()
        .flat_map(|pixel| pixel.to_be_bytes())
        .collect()
}

/// The Block with `extra` files beside its own, opened and run until the sketch has drawn.
fn opened(extra: Vec<(String, Vec<u8>)>) -> Live {
    let mut files = Vec::new();
    walk(&repo().join("blocks/nano-lcd-st7789"), "", &mut files);
    files.extend(extra);
    let mut catalog = Vec::new();
    walk(&repo().join("parts"), "", &mut catalog);
    let mut live = Live::new("t", Files::memory(files).with_catalog(catalog));
    for line in ["open", "step 1500ms"] {
        let reply = live.run(&command(line));
        assert!(reply.ok(), "{line}: {}", reply.text());
    }
    live
}

fn command(line: &str) -> Command {
    Command::parse(line, Path::new(".")).unwrap().unwrap()
}

/// Whether `condition` holds, and what it read.
fn expect(live: &mut Live, condition: &str) -> (bool, String) {
    let reply = live.run(&command(&format!("expect {condition}")));
    match reply.data {
        Data::Checked(check) => (check.passed, check.actual.as_str().to_string()),
        _ => panic!("{condition}: {}", reply.text()),
    }
}

/// The error `condition` is refused with.
fn refused(live: &mut Live, condition: &str) -> String {
    let reply = live.run(&command(&format!("expect {condition}")));
    let error = reply
        .error
        .unwrap_or_else(|| panic!("{condition} was not refused"));
    assert_eq!(error.code, Code::NoReading, "{condition}");
    error.message
}

#[test]
fn a_colour_glass_reads_each_pixel_as_the_sketch_drew_it() {
    let picture = drawn();
    let mut off = picture.clone();
    off[30 * 240 + 30] = GREEN;
    off[200 * 240 + 10] = BLUE;
    let mut live = opened(vec![
        ("tests/hello.rgb565".into(), bytes(&picture)),
        ("tests/off.rgb565".into(), bytes(&off)),
        ("tests/short.rgb565".into(), bytes(&picture[..100])),
        ("tests/odd.rgb565".into(), vec![0, 0, 0]),
    ]);
    let screen = "@lcd.display.screen";

    for (x, y, colour) in [
        (30, 30, "rgb(255,0,0)"),
        (100, 30, "rgb(0,255,0)"),
        (170, 30, "rgb(0,0,255)"),
        (0, 0, "rgb(0,0,0)"),
        (239, 239, "rgb(0,0,0)"),
    ] {
        let (passed, actual) = expect(&mut live, &format!("{screen} pixel {x} {y} {colour}"));
        assert!(passed, "({x}, {y}): {actual}");
    }
    let (passed, actual) = expect(&mut live, &format!("{screen} pixel 100 30 rgb(255,0,0)"));
    assert!(!passed);
    assert_eq!(actual, "lcd.display.screen pixel 100 30 is rgb(0,255,0)");
    let message = refused(&mut live, &format!("{screen} pixel 240 0 rgb(0,0,0)"));
    assert!(
        message.contains("is off lcd.display.screen, which is 240 by 240"),
        "{message}"
    );

    let (passed, actual) = expect(&mut live, &format!("{screen} shows tests/hello.rgb565"));
    assert!(passed, "{actual}");
    let (passed, actual) = expect(&mut live, &format!("{screen} shows tests/off.rgb565"));
    assert!(!passed);
    assert_eq!(
        actual,
        "lcd.display.screen pixel 30 30 is rgb(255,0,0), and tests/off.rgb565 has rgb(0,255,0); 1 more pixel differs"
    );
    let (passed, actual) = expect(&mut live, &format!("{screen} shows tests/short.rgb565"));
    assert!(!passed);
    assert_eq!(
        actual,
        "lcd.display.screen has 57600 pixels on its glass, and tests/short.rgb565 holds 100"
    );
    let message = refused(&mut live, &format!("{screen} shows tests/odd.rgb565"));
    assert!(
        message.contains("holds 3 bytes, and a pixel is two"),
        "{message}"
    );
}
