//! packages/engine/tests/circuits/atmega-sh1106: an ATmega328P at 5 V fills an `sh1106` on a
//! 3.3 V rail over I2C at 400 kHz, page by page, from the column its D2 strap picks. The example
//! straps D2 high, column 2, where the glass starts, and the frame fills the glass. Strapped
//! low, the sketch starts each page at column 0, as an SSD1306 driver does, and the same 1024
//! bytes leave the glass two columns short on the right.

use orbe_engine::Session;
use orbe_engine::blob::Blobs;
use orbe_engine::display::{art, lit_count};
use orbe_engine::name::Name;
use orbe_model::Time;

use crate::runs::common::{records, repo};

fn example() -> serde_json::Value {
    let path = repo("packages/engine/tests/circuits/atmega-sh1106/netlist.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// The example with its D2 strap tied to ground instead of the 3.3 V rail.
fn from_column_0() -> serde_json::Value {
    let mut netlist = example();
    let strap = netlist["parts"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["name"] == "rstart")
        .unwrap();
    strap["pins"]["a"] = "gnd".into();
    netlist
}

/// Runs `netlist` to its stop and returns the session. The run has no diagnostics.
fn run(netlist: &serde_json::Value) -> Session {
    let json = serde_json::to_vec(netlist).unwrap();
    let mut session = Session::open_json(&json, &Blobs::new()).expect("open session");
    let stop = netlist["analysis"]["transient"]["stop_ps"]
        .as_u64()
        .unwrap();
    session.advance_to(Time::from_ps(stop));
    assert_eq!(
        serde_json::to_value(session.diagnostics()).unwrap(),
        serde_json::json!([])
    );
    session
}

/// The glass's rows as `#` and `.`, and how many of its pixels read lit.
fn glass(session: &Session) -> (String, usize) {
    let display = session.display(&Name::new("oled").unwrap()).unwrap();
    let (panel, pixels) = (display.panel(), display.pixels());
    assert_eq!(panel.kind, "sh1106");
    assert_eq!(display.image().len(), 132 * 8);
    (art(&panel, &pixels), lit_count(&panel, &pixels))
}

#[test]
fn a_frame_from_column_2_fills_the_glass() {
    let (art, lit) = glass(&run(&example()));
    assert_eq!(lit, 128 * 64, "{art}");
}

#[test]
fn a_frame_from_column_0_leaves_the_last_two_columns_dark() {
    let (art, lit) = glass(&run(&from_column_0()));
    assert_eq!(lit, 126 * 64, "{art}");
    let row = format!("{}..\n", "#".repeat(126));
    assert_eq!(art, row.repeat(64));
}

/// The example's run folder: `displays.oled` is an `sh1106` with the DC-DC converter on, its
/// RAM file is 1056 bytes, 8 pages of 132, and the sketch printed `DONE` once the last page was
/// sent.
#[test]
fn the_run_folder_holds_the_1056_byte_ram_and_the_sh1106_settings() {
    let bytes = serde_json::to_vec(&example()).unwrap();
    let parsed = orbe_engine::netlist::parse(&bytes).unwrap();
    let results = orbe_engine::simulate(&parsed);
    let folder = orbe_engine::run_folder::render(
        &bytes,
        Some(&parsed),
        &results,
        orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
    );
    let observations: serde_json::Value =
        serde_json::from_slice(folder.file("observations.json").unwrap()).unwrap();
    let display = &observations["displays"]["oled"];
    assert_eq!(display["kind"], "sh1106");
    assert_eq!(
        (display["width"].as_u64(), display["height"].as_u64()),
        (Some(128), Some(64))
    );
    assert_eq!(display["format"], "mono-pages");
    assert_eq!(display["flags"]["display_on"], true);
    assert_eq!(display["dc_dc"], 0x8b);
    assert_eq!(display["segment_remap"], 1);
    assert!(display.get("charge_pump").is_none());
    let frame = folder.file("traces/display-oled.mono-pages").unwrap();
    assert_eq!(frame.len(), 1056);
    for page in frame.chunks(132) {
        // Columns 2 to 129, with segment remap, are segments 129 to 2.
        assert_eq!([page[0], page[1], page[130], page[131]], [0; 4]);
        assert!(page[2..130].iter().all(|&byte| byte == 0xff));
    }
    let serial = std::str::from_utf8(folder.file("traces/serial.csv").unwrap()).unwrap();
    let text: String = serial
        .lines()
        .skip(1)
        .map(|line| char::from(line.split(',').nth(3).unwrap().parse::<u8>().unwrap()))
        .collect();
    assert_eq!(text, "DONE\r\n");
}

/// The example runs the image `packages/engine/scripts/sketches.sh` builds from
/// `sh1106_frame.ino`.
#[test]
fn the_sketch_hex_is_the_one_the_example_runs() {
    let netlist = example();
    let mcu = netlist["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["name"] == "mcu")
        .unwrap();
    let hex = repo("packages/engine/tests/firmware/sketch/sh1106_frame.hex");
    assert_eq!(
        records(mcu["firmware"].as_str().unwrap()),
        records(&std::fs::read_to_string(hex).unwrap())
    );
}
