//! Every integration test of this crate, linked into one program. Each file of this folder is a
//! module here, so `cargo nextest run -p orbe block::` runs the tests of one file. A program
//! for each file would link the whole crate again for each.

// What the tests share. A file takes one with `use crate::live;`.
#[path = "../../../packages/scene/tests/common/mod.rs"]
mod common;
mod files;
#[cfg(target_os = "linux")]
#[path = "session/harness.rs"]
mod harness;
mod live;
mod registry_env;
#[cfg(target_os = "linux")]
mod shown;

mod block;
mod chip_time;
mod cli;
mod commands;
mod count;
mod digit;
mod esp32;
mod facts;
mod fetch;
mod film;
mod headed;
mod hostile_project;
mod install;
mod lint;
mod log;
mod long_output;
mod margin;
mod nets;
mod no_supply;
mod own_ground;
mod part;
mod power_wires;
mod preview;
mod registry;
mod screens;
mod sd_card;
mod session;
mod sheet;
mod skills;
mod slide_switch;
mod spi_levels;
mod stack_overflow;
mod supply_low;
mod test_command;
mod test_events;
mod test_files;
mod updates;
mod verdict;
mod wifi;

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
