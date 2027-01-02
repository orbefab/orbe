//! Every integration test of this crate, linked into one program. Each file of this folder is a
//! module here, so `cargo nextest run -p orbe-session buzzer::` runs the tests of one file. A program
//! for each file would link the whole crate again for each.

// Three files each declare `layout`, a helper from the scene tests, and it is compiled into each.
#![allow(clippy::duplicate_mod)]

mod buzzer;
mod catalog_roles;
mod chip_time;
mod currents;
mod declared_inputs;
mod ds3231;
mod edges;
mod esp32s3;
mod esp32s3_devkit;
mod esp32s3_stock;
mod files;
mod glass_settings;
mod gps;
mod hx711_inputs;
mod ir;
mod kit_keypad;
mod kit_rgb_ring_joystick;
mod kit_tmp36;
mod knob;
mod layout;
mod lcd1602;
mod led_colours;
mod level_shifter;
mod light_step_invariance;
mod live;
mod live_inputs;
mod parse;
mod pin_quantity;
mod pin_voltage_ratings;
mod pixel_current;
mod pixels;
mod read_warnings;
mod sensor_temperature;
mod serial_stop_bit;
mod solder_pads;
mod tft_glass;
mod touch;
mod two_boards;
mod undriven_gate;
mod viewer;
mod xiao_supply;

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
