//! An ESP32-S3 with a 32 MB flash, and the program of
//! `packages/engine/tests/firmware/esp32s3/arduino/stock` that prints its size and keeps a text in
//! its last data sector.

use serde_json::json;

use crate::runs::common;
use common::s3_board::{Board, part};

#[test]
fn a_sketch_reads_32_mb_and_keeps_a_text_past_16_mb() {
    let size = "id ef4019, 32 MB, 32 MB";
    let mut board = Board::new("flash32", size, &[], |netlist| {
        part(netlist, "u1")["flash_size"] = json!("32mb");
    });
    board.run(600);
    assert_eq!(
        board.said(),
        [
            size,
            "blank at 01fef000",
            "written",
            size,
            "found at 01fef000: kept past 16 MB",
        ]
    );
    board.assert_no_warning();
}
