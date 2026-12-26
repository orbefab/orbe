//! packages/engine/tests/circuits/atmega-sh1106: an ATmega328P at 5 V fills an `sh1106` on a
//! 3.3 V rail over I2C at 400 kHz, page by page, from the column its D2 strap picks. The example
//! straps D2 high, column 2, where the glass starts, and the frame fills the glass. Strapped
//! low, the sketch starts each page at column 0, as an SSD1306 driver does, and the same 1024
//! bytes leave the glass two columns short on the right.

use crate::runs::common::{records, repo};

fn example() -> serde_json::Value {
    let path = repo("packages/engine/tests/circuits/atmega-sh1106/netlist.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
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
