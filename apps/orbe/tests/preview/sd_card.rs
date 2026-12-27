//! The engine kind `sd_card`, on a part of the project's own beside an ATmega328P.

#[cfg(not(feature = "preview"))]
use super::orbe;
use super::{SUPPLY, common, project};

use std::fs;

use tempfile::TempDir;

/// A card with the levels a sheet gives a 3.3 V one. It comes blank.
const CARD: &str = r#"{
  "format": 13, "part": "card", "version": "0.1.0", "title": "SD card", "license": "MIT",
  "pins": { "CS": [1], "DI": [2], "GND": [3], "VCC": [4], "SCLK": [5], "DO": [7] },
  "params": { "inserted": { "bool": true, "default": true, "sets": "/inserted", "live": true } },
  "model": {
    "kind": "sd_card",
    "output": {
      "high_drop": { "value": 0.0, "unit": "V", "source": "user" },
      "high_resistance": { "value": 50.0, "unit": "ohm", "source": "user" },
      "low_drop": { "value": 0.0, "unit": "V", "source": "user" },
      "low_resistance": { "value": 50.0, "unit": "ohm", "source": "user" },
    },
    "input_threshold": {
      "low": { "value": 0.25, "unit": "1", "source": "user" },
      "high": { "value": 0.625, "unit": "1", "source": "user" },
    },
    "blocks": 1024,
    "inserted": { "value": 1, "unit": "1", "source": "user" },
    "pins": { "VCC": "VCC", "GND": "GND", "CS": "CS", "SCLK": "SCLK", "DI": "DI", "DO": "DO" },
  },
}"#;

const SCENE: &str = r#"{
  "format": 4,
  "parts": {
    "v5": { "type": "./supply", "voltage": "5" },
    "v3": { "type": "./supply", "voltage": "3.3" },
    "mcu": { "type": "atmega328p-dip28", "firmware": "build/sd.hex" },
    "sd": { "type": "./card" },
  },
  "wires": [
    ["v5.pos", "mcu.VCC"], ["v5.pos", "mcu.AVCC"], ["v5.neg", "mcu.GND"],
    ["v3.pos", "sd.VCC"], ["v3.neg", "sd.GND"], ["v3.neg", "v5.neg"],
    ["sd.CS", "mcu.PB2"], ["sd.DI", "mcu.PB3"], ["sd.DO", "mcu.PB4"], ["sd.SCLK", "mcu.PB5"],
  ],
  "ground": "v5.neg",
}"#;

/// The engine's sketch writes blocks to the card and reads each back. The test pulls the card.
fn carded() -> TempDir {
    let hex = common::repo().join("packages/engine/tests/firmware/sketch/sd_card.hex");
    let test = "open\nstep 120ms\nexpect serial contains \"10 3 ok\"\n\
                expect no diagnostics\nset @sd.inserted false\nstep 130ms\n\
                expect serial contains \"none\"\nclose\n";
    project(&[
        ("scene.jsonc", SCENE.as_bytes()),
        ("supply/part.jsonc", SUPPLY.as_bytes()),
        ("card/part.jsonc", CARD.as_bytes()),
        ("build/sd.hex", &fs::read(hex).unwrap()),
        ("tests/a.test", test.as_bytes()),
    ])
}

#[cfg(feature = "preview")]
#[test]
fn a_card_takes_and_gives_blocks_until_it_is_pulled() {
    let test = super::orbe(carded().path(), &["test", "-v"]);
    assert_eq!(test.code, 0, "{}", test.stdout);
    assert!(test.stdout.contains("PASS tests/a.test"), "{}", test.stdout);
}

#[cfg(not(feature = "preview"))]
#[test]
fn the_default_build_refuses_an_sd_card() {
    let check = orbe(carded().path(), &["check"]);
    assert_eq!(check.code, 1, "{}", check.stdout);
    let refusal = "the engine model `sd_card` is not in this orbe yet";
    assert_eq!(check.stdout.matches(refusal).count(), 1, "{}", check.stdout);
}
