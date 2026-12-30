//! The NEO-6M GPS module (`gy-neo6mv2`) on a Nano that reads it with TinyGPSPlus on a software serial
//! port, the three mistakes makers make there, and a 5 V pin on the module's RX.

use std::path::{Path, PathBuf};

use orbe_session::{Command, Files, Live};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn catalog() -> Vec<(String, Vec<u8>)> {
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
    let mut files = Vec::new();
    walk(&repo().join("parts"), "", &mut files);
    files
}

fn ok(live: &mut Live, line: &str) -> String {
    let reply = live.run(&Command::parse(line, Path::new("")).unwrap().unwrap());
    assert!(reply.ok(), "{line}: {}", reply.text());
    reply.text()
}

/// The module on a Nano's D4, with these further parts, places and wires.
fn open(parts: &str, layout: &str, wires: &str) -> Live {
    let scene = format!(
        r#"{{
      "format": 4,
      "sim": {{ "max_step": "1ms" }},
      "parts": {{
        "nano": {{ "type": "nano-board", "firmware": "build/a.hex" }},
        "usb": {{ "type": "usb-cable-mini-b" }},
        "gps": {{ "type": "gy-neo6mv2", "time": "2028-02-28T23:59:59", "first_fix": 1 }}{parts}
      }},
      "layout": {{
        "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }}, "gps": {{ "at": [90, 0, 0] }}{layout}
      }},
      "wires": [ ["nano.5V", "gps.VCC"], ["nano.GND", "gps.GND"], ["nano.D4", "gps.TX"]{wires} ]
    }}"#
    );
    let block = r#"{ "format": 1, "block": "test", "version": "0.0.0", "title": "test",
        "board": "nano-board", "license": "MIT OR Apache-2.0" }"#;
    let hex =
        std::fs::read(repo().join("packages/engine/tests/firmware/sketch/gps_port.hex")).unwrap();
    let files = Files::memory(vec![
        (PathBuf::from("block.jsonc"), block.into()),
        (PathBuf::from("build/a.hex"), hex),
        (PathBuf::from("scene.jsonc"), scene.into()),
    ])
    .with_catalog(catalog());
    let mut live = Live::new("t", files);
    ok(&mut live, "open");
    live
}

/// What the sketch printed since the last read.
fn printed(live: &mut Live) -> Vec<String> {
    let text = ok(live, "get serial");
    (text.lines().map(str::trim))
        .filter(|line| line.starts_with("heard") || line.starts_with("silent"))
        .map(str::to_string)
        .collect()
}

/// Over midnight into the 29th of February, then to the other two sides of the globe. The sketch has
/// 32-bit floats, and the library reads two decimals of the speed in knots.
#[test]
fn a_nano_reads_place_speed_course_and_utc() {
    let mut live = open("", "", "");
    ok(&mut live, "step 1900ms");
    ok(&mut live, "expect @gps.led off");
    for set in [
        "latitude -33.4489",
        "longitude -70.6693",
        "altitude -28",
        "speed 10",
        "course 270",
    ] {
        ok(&mut live, &format!("set @gps.{set}"));
    }
    ok(&mut live, "step 1300ms");
    assert_eq!(
        printed(&mut live)[1..],
        [
            "heard 47.285198 8.565300 500.00 0.00 0.00 8 290228 0",
            "heard -33.448898 -70.669296 -28.00 35.98 270.00 8 290228 100",
        ]
    );
    ok(&mut live, "expect no diagnostics");
}

/// Each mistake loses the place as on the desk, and nothing is wrong with the circuit.
#[test]
fn a_wrong_speed_a_long_wait_and_a_second_port_lose_the_place() {
    for (pin, says) in [
        ("D10", "heard no place"),
        ("D11", "heard overflow broken no place"),
        ("D12", "silent no place"),
    ] {
        let mut live = open("", "", &format!(r#", ["nano.{pin}", "nano.GND"]"#));
        ok(&mut live, "step 3200ms");
        let lines = printed(&mut live);
        assert_eq!(
            lines.last().map(String::as_str),
            Some(says),
            "{pin}: {lines:#?}"
        );
        assert!(
            lines.iter().all(|line| line.ends_with("no place")),
            "{pin}: {lines:#?}"
        );
        ok(&mut live, "expect no diagnostics");
    }
}

/// D3 rests at 5 V. Straight on RX it is over the chip's 3.6 V, and through the card's two resistors it
/// is not.
#[test]
fn a_5_v_pin_harms_rx_unless_two_resistors_divide_it() {
    let mut live = open("", "", r#", ["nano.D3", "gps.RX"]"#);
    let said = ok(&mut live, "step 100ms");
    assert!(
        said.contains("warning[rating.voltage] gps.RX reaches 4.7"),
        "{said}"
    );
    let mut live = open(
        r#", "r1": { "type": "resistor-axial", "resistance": "1k" }, "r2": { "type": "resistor-axial", "resistance": "2k" }"#,
        r#", "r1": { "at": [0, 60, 0] }, "r2": { "at": [0, 80, 0] }"#,
        r#", ["nano.D3", "r1.a"], ["r1.b", "gps.RX"], ["gps.RX", "r2.a"], ["r2.b", "nano.GND"]"#,
    );
    ok(&mut live, "step 100ms");
    ok(&mut live, "expect no diagnostics");
}
