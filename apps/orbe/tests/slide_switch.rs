//! A slide switch in a board's supply turns the board off and on, and stays where it is set.

use crate::live;

use std::fs;

use live::{common, orbe, project, replies_in};

/// The board's supply goes through legs 2 and 3, so it is off on 1. Off again, its rails fall and
/// its chip stops. A Nano starts anew when it is on again, which orbe does not simulate for an
/// ESP32-S3. The rush into that board's empty capacitors passes its regulator's rating behind any
/// switch.
#[test]
fn a_board_goes_off_and_on_with_the_switch_in_its_supply() {
    let nano = r#""type": "nano-board", "firmware": "build/button.ino.hex""#;
    let s3 = r#""type": "esp32s3-devkitc-1", "app": "build/button.ino.bin", "partitions": "build/button.ino.partitions.bin""#;
    let again = "set @sw1.position 3\nstep 100ms\nexpect @board.5V > 4V\n";
    let rush = "expect warning rating.current @board\n";
    for (board, feed, rail, on, then) in [
        (nano, "VIN", "5V", 4.0, again),
        (s3, "5V", "3V3", 3.0, rush),
    ] {
        let test = format!(
            "open
step 50ms
get @sw1.position
expect @board.{rail} < 0.1V
set @sw1.position 3
step 100ms
expect @board.{rail} > {on}V
get @sw1.position
set @sw1.position 1
step 1s
expect @board.{rail} < 0.3V
expect @bat.pos > 5V
{then}"
        );
        let dir = project(&test);
        for entry in fs::read_dir(common::repo().join("blocks/devkitc-button-led/build")).unwrap() {
            let entry = entry.unwrap();
            let to = dir.path().join("build").join(entry.file_name());
            if !to.exists() {
                fs::copy(entry.path(), to).unwrap();
            }
        }
        fs::write(
            dir.path().join("scene.jsonc"),
            format!(
                r#"{{ "format": 4, "parts": {{
                  "board": {{ {board} }},
                  "bat": {{ "type": "battery-aa-4x" }},
                  "sw1": {{ "type": "slide-switch-ss12d00" }} }},
                "wires": [["bat.pos", "sw1.2"], ["sw1.3", "board.{feed}"], ["bat.neg", "board.GND"]] }}"#
            ),
        )
        .unwrap();
        let run = orbe(dir.path(), &["test"]);
        assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
        let at: Vec<_> = (replies_in(&dir).iter())
            .filter(|reply| reply["data"]["kind"] == "param")
            .map(|reply| reply["data"]["value"].clone())
            .collect();
        assert_eq!(at, [1.0, 3.0]);
    }
}

/// A test writes the leg, and nothing between the legs is one.
#[test]
fn a_position_between_the_legs_is_refused() {
    let dir = project("open\nset @sw1.position 2\n");
    fs::write(
        dir.path().join("scene.jsonc"),
        r#"{ "format": 4, "ground": "bat.neg", "parts": { "bat": { "type": "battery-aa-4x" }, "sw1": { "type": "slide-switch-ss12d00" }, "r1": { "type": "resistor-axial", "resistance": "1k" } },
          "wires": [["bat.pos", "sw1.2"], ["sw1.3", "r1.a"], ["r1.b", "bat.neg"]] }"#,
    )
    .unwrap();
    let run = orbe(dir.path(), &["test"]);
    assert_ne!(run.code, 0, "{}", run.stdout);
    assert!(run.stdout.contains("position"), "{}", run.stdout);
}

/// A switch in a supply uses its middle leg and one end, so its other end may stay free. A middle
/// leg with no wire does nothing on either side.
#[test]
fn only_a_free_middle_leg_is_a_warning() {
    for (legs, warns) in [("23", false), ("21", false), ("13", true)] {
        let dir = project("open\n");
        let [from, to] = [&legs[..1], &legs[1..]];
        fs::write(
            dir.path().join("scene.jsonc"),
            format!(
                r#"{{ "format": 4, "ground": "bat.neg", "parts": {{ "bat": {{ "type": "battery-aa-4x" }}, "sw1": {{ "type": "slide-switch-ss12d00" }}, "r1": {{ "type": "resistor-axial", "resistance": "1k" }} }},
                  "wires": [["bat.pos", "sw1.{from}"], ["sw1.{to}", "r1.a"], ["r1.b", "bat.neg"]] }}"#
            ),
        )
        .unwrap();
        let run = orbe(dir.path(), &["check"]);
        let said = format!("{}{}", run.stdout, run.stderr);
        assert_eq!(said.contains("`sw1` has no wire on 2"), warns, "{said}");
        assert_eq!(said.contains("scene.unconnected"), warns, "{said}");
    }
}
