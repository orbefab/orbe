mod common;

mod atmega328p;
mod chip;
mod contact;
mod dc_motor;
mod divider;
mod inductor;
mod inrush;
mod island_reads;
mod junction;
mod led_forward;
mod long_steps;
mod potentiometer;
mod power;
mod rating_times;
mod regulator;
mod relay;
mod runs;
mod session;
mod sg90;
mod solver;
mod sources;
mod step;
mod steps;
mod supply;
mod switch_shortcut;
mod transient;
mod world;
mod zener;

#[path = "../support/declare.rs"]
mod declare;

/// Cargo compiles a directory test target only through `mod` declarations. A scan of this
/// directory misses a file added under `runs/`.
#[test]
fn every_test_file_is_a_module() {
    declare::assert_declared(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/circuit"));
}
