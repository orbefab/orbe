//! Every integration test of this crate, linked into one program. Each file of this folder is a
//! module here, so `cargo nextest run -p orbe-scene blocks::` runs the tests of one file. A program
//! for each file would link the whole crate again for each.

// What the tests share. A file takes one with `use crate::common;`.
mod common;

mod accept;
mod bad;
mod blobs;
mod blocks;
mod breadboard;
mod breadboard_power;
mod buy;
mod card;
mod catalog_defaults;
mod child_joint;
mod chip_limits;
mod date_param;
mod dht22_on_3v3;
mod dout;
mod engine;
mod esp32s3_devkit;
mod every_board;
mod folder_hash;
mod followed;
mod good;
mod i2c_pull_ups;
mod level_shifter;
mod live_params;
mod loose_parts;
mod mac;
mod mate;
mod mosfet;
mod nesting;
mod outside;
mod pin_diode;
mod power_wires;
mod rail_circuits;
mod read;
mod records;
mod relay;
mod reset_pin_switch_off;
mod scene_parts;
mod screen_kind;
mod sensor_temperature;
mod servo_on_a_weak_supply;
mod shape;
mod small_resistor_power;
mod supply;
mod surge;
mod unpowered_board;
mod usb_cables;
mod view;
mod world;

/// A file with no `mod` line above would never run.
#[test]
fn every_test_file_is_a_module_here() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests");
    let mut missing = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let Some(module) = name.strip_suffix(".rs") else {
            continue;
        };
        let listed = include_str!("main.rs")
            .lines()
            .any(|line| line == format!("mod {module};"));
        if !listed && module != "main" {
            missing.push(name);
        }
    }
    assert!(
        missing.is_empty(),
        "tests/main.rs has no `mod` line for {missing:?}"
    );
}
