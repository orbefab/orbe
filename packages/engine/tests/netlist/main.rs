mod common;

mod ahct125;
mod analog_temp_sensor;
mod atmega328p;
mod cst816;
mod dc_motor;
mod diagnostic;
mod h_bridge;
mod hc595;
mod hc_sr501;
mod hd44780_i2c;
mod hx711;
mod inductor;
mod load_cell;
mod max7219;
mod ne555;
mod op_amp;
mod parse;
mod parts;
mod potentiometer;
mod regulator;
mod relay;
mod sd_card;
mod sources;
mod spi_replay;
mod ssd1306;
mod switch;
mod transient;
mod transistor;
mod values;
mod world;
mod ws2812;
mod zener;

#[path = "../support/declare.rs"]
mod declare;

/// Cargo compiles a directory test target only through `mod` declarations. A scan of this
/// directory misses a file added under a nested module.
#[test]
fn every_test_file_is_a_module() {
    declare::assert_declared(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/netlist"));
}
