//! Two solder pads of a board join nothing while they are open, whatever the pins beside them do.
//! GPIO48 of the N16R8 board reaches its RGB LED through the pads marked RGB. The sketch is
//! `packages/engine/tests/firmware/esp32s3/arduino/stock/pin48`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use orbe_session::{Files, test};
use serde_json::{Value, json};

/// The N16R8 board with `set` on it, and `more` parts and wires, as a scene in memory.
fn scene(set: Value, more: &[(&str, &str)], wires: &[[&str; 2]]) -> (PathBuf, Files) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let repo = repo.canonicalize().unwrap();
    let dir = repo.join("blocks/pads");
    let fixture = |name: &str| repo.join("packages/scene/tests/fixtures").join(name);
    let mut board = set;
    board["type"] = "esp32s3-n16r8-board".into();
    board["app"] = "app.bin".into();
    board["partitions"] = "partitions.bin".into();
    let mut parts = json!({ "board": board, "usb": { "type": "usb-cable-c" } });
    for (name, part) in more {
        parts[*name] = serde_json::from_str::<Value>(part).unwrap();
    }
    let scene = json!({
        "format": 4, "parts": parts, "wires": wires, "ground": "board.GND",
        "layout": { "board": { "at": [0, 0, 0] }, "usb": { "mate": "board.com" } },
    });
    let app = orbe_scratch::program(&fixture("esp32s3-pin48/app.bin"));
    let table = fs::read(fixture("esp32s3-stock-blink/partitions.bin")).unwrap();
    // A folder with a `block.jsonc` reads the repo's own `parts/`.
    let files: Vec<(PathBuf, Arc<[u8]>)> = [
        ("block.jsonc", b"{}".to_vec()),
        ("scene.jsonc", scene.to_string().into_bytes()),
        ("app.bin", app),
        ("partitions.bin", table),
    ]
    .map(|(name, bytes)| (dir.join(name), bytes.into()))
    .into();
    (dir, Files::over_disk(files))
}

/// One test's `commands` after `open`, with the board's RGB pads `open` or `closed`.
fn run(pads: &str, more: &[(&str, &str)], wires: &[[&str; 2]], commands: &str) -> test::Report {
    let (dir, files) = scene(json!({ "rgb_jumper": pads }), more, wires);
    let text = format!("open\n{commands}");
    test::run(files, &dir.join("tests/x.test"), &text, &dir)
}

const COLOUR: [&str; 2] = ["board.GPIO15", "board.GND"];

#[test]
fn an_led_blinks_on_the_pin_of_the_open_pads() {
    let more = [
        ("r1", r#"{ "type": "resistor-axial", "resistance": "330" }"#),
        ("led1", r#"{ "type": "led-5mm" }"#),
    ];
    let wires = [
        ["board.GPIO48", "r1.a"],
        ["r1.b", "led1.anode"],
        ["led1.cathode", "board.GND"],
    ];
    let blinks = "step --until @board.GPIO48 high --timeout 50ms\nstep 45ms\nexpect @led1 lit\n\
                  step 50ms\nexpect @led1 off\nexpect @board.led off\n";
    let open = run(
        "open",
        &more,
        &wires,
        &format!("{blinks}expect no diagnostics\n"),
    );
    assert!(open.passed(), "{open:#?}");
    // With the pads joined, each blink is also a pulse no pixel reads as a bit.
    let bit = "expect warning chip.protocol bit @board.led\n";
    let closed = run("closed", &more, &wires, &format!("{blinks}{bit}"));
    assert!(closed.passed(), "{closed:#?}");
}

#[test]
fn colours_sent_with_plain_pin_writes_stop_at_the_open_pads() {
    let sent = "step --until serial contains \"done\" --timeout 100ms\nstep 5ms\n";
    let open = format!("{sent}expect @board.led off\nexpect no diagnostics\n");
    let open = run("open", &[], &[COLOUR], &open);
    assert!(open.passed(), "{open:#?}");
    let closed = format!("{sent}expect @board.led rgb(32,16,8)\nexpect no diagnostics\n");
    let closed = run("closed", &[], &[COLOUR], &closed);
    assert!(closed.passed(), "{closed:#?}");
}

#[test]
fn spi_runs_on_the_pin_of_the_open_pads() {
    let more = [("m", r#"{ "type": "max7219-matrix-8x8" }"#)];
    let wires = [
        ["board.GPIO16", "board.GND"],
        ["board.GPIO48", "m.CLK"],
        ["board.GPIO47", "m.DIN"],
        ["board.GPIO10", "m.CS"],
        ["board.3V3", "m.VCC"],
        ["board.GND", "m.GND"],
    ];
    let sent = "step --until serial contains \"done\" --timeout 100ms\nstep 20ms\n";
    let open = run("open", &more, &wires, &format!("{sent}expect @m lit\n"));
    assert!(open.passed(), "{open:#?}");
    // orbe sends SPI as whole messages, which a pixel on the clock takes no part in.
    let closed = run("closed", &more, &wires, sent);
    let failure = format!("{:?}", closed.failure());
    assert!(failure.contains("chip.link_unsupported"), "{closed:#?}");
}

/// 5Vin gives the USB socket's 5 V only through the pads marked IN-OUT.
#[test]
fn a_servo_on_the_pin_of_the_open_pads_has_no_supply_and_the_hint_names_the_setting() {
    let more = [("m", r#"{ "type": "servo-sg90" }"#)];
    let wires = [
        ["board.GPIO4", "m.SIGNAL"],
        ["board.5Vin", "m.VCC"],
        ["board.GND", "m.GND"],
    ];
    let hints = |pads: &str| -> Vec<String> {
        let (dir, files) = scene(json!({ "in_out_jumper": pads }), &more, &wires);
        let found = orbe_scene::check(&files, &dir.join("scene.jsonc")).unwrap();
        (found.warnings.into_iter())
            .filter(|found| found.message.contains("no supply"))
            .map(|found| format!("{} | {}", found.message, found.hint))
            .collect()
    };
    assert_eq!(
        hints("open"),
        [
            "orbe finds no supply within 1 kohm of `m.VCC` | wire it, as [\"m.VCC\", \"<a supply's pin>\"], \
             or set `board.in_out_jumper` to \"closed\" if it is closed on your board"
        ]
    );
    assert_eq!(hints("closed"), [""; 0]);
}
