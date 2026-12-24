//! The engine kind `esp32`, the classic ESP32, in scenes with catalog parts. Each runs a stock
//! Arduino sketch from the chip crate's fixtures through a session, as a user's scene would.

#[cfg(feature = "preview")]
use std::fs;
#[cfg(feature = "preview")]
use std::path::PathBuf;

use tempfile::TempDir;

use super::{SUPPLY, common, orbe, project};

#[cfg(feature = "preview")]
#[path = "esp32/runs.rs"]
mod runs;

const CHIP: &str = include_str!("esp32-chip/part.jsonc");
/// Revision 3's ROM, as `packages/engine/scripts/blobs.sh` files it. No part carries it yet.
#[cfg(feature = "preview")]
const ROM: &str = "920b70635440517866aab2230964a570d2cf2b676658d93c52fbac108c1cca31";

/// The ROM from the folder `packages/engine/scripts/blobs.sh` fills. The refused build reads none.
fn rom() -> Vec<u8> {
    #[cfg(not(feature = "preview"))]
    return Vec::new();
    #[cfg(feature = "preview")]
    {
        let set = |name| std::env::var_os(name).filter(|folder| !folder.is_empty());
        let folder = set("ORBE_BLOBS").map(PathBuf::from).unwrap_or_else(|| {
            set("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(set("HOME").expect("HOME")).join(".cache"))
                .join("orbe/blobs")
        });
        let path = folder.join(ROM);
        fs::read(&path).unwrap_or_else(|_| {
            panic!(
                "no {}; run packages/engine/scripts/blobs.sh",
                path.display()
            )
        })
    }
}

/// A scene of a chip `mcu` that runs `sketch` on a 3.3 V supply `v3`, with the 10 kohm and 100 nF
/// Espressif's boards put on `CHIP_PU`, which they label EN. `parts` and `wires` are the rest of
/// it, and `test` its test.
fn board(sketch: &str, parts: &str, wires: &str, test: &str) -> TempDir {
    let scene = format!(
        r#"{{
  "format": 4,
  "parts": {{
    "v3": {{ "type": "./supply", "voltage": "3.3" }},
    "mcu": {{
      "type": "./esp32-chip", "rom": "build/rom.elf", "bootloader": "build/bootloader.bin",
      "partitions": "build/partitions.bin", "app": "build/app.bin",
    }},
    "ren": {{ "type": "resistor-axial", "resistance": "10k" }},
    "cen": {{ "type": "capacitor-ceramic-disc", "capacitance": "100n" }},
    {parts}
  }},
  "wires": [
    ["v3.pos", "mcu.VCC"], ["v3.neg", "mcu.GND"],
    ["ren.a", "mcu.VCC"], ["ren.b", "mcu.CHIP_PU"],
    ["cen.a", "mcu.CHIP_PU"], ["cen.b", "mcu.GND"],
    {wires}
  ],
  "ground": "v3.neg",
}}"#
    );
    let fixtures = common::repo().join("packages/socs/espressif/tests/fixtures/esp32");
    let fixture = |name: &str| std::fs::read(fixtures.join(name)).unwrap();
    project(&[
        ("scene.jsonc", scene.as_bytes()),
        ("supply/part.jsonc", SUPPLY.as_bytes()),
        ("esp32-chip/part.jsonc", CHIP.as_bytes()),
        ("build/rom.elf", &rom()),
        ("build/bootloader.bin", &fixture("bootloader.bin")),
        ("build/partitions.bin", &fixture("partitions.bin")),
        (
            "build/app.bin",
            &fixture(&format!("{sketch}/{sketch}.ino.bin")),
        ),
        ("tests/a.test", test.as_bytes()),
    ])
}

/// A button to GND on GPIO4, on the pin's own pull-up, and a red LED through 330 ohm on GPIO5.
fn button() -> TempDir {
    board(
        "button",
        r#""btn1": { "type": "tactile-switch-6mm" },
    "r1": { "type": "resistor-axial", "resistance": "330" },
    "led1": { "type": "led-5mm" },"#,
        r#"["mcu.GPIO4", "btn1.a"], ["btn1.b", "mcu.GND"],
    ["mcu.GPIO5", "r1.a"], ["r1.b", "led1.anode"], ["led1.cathode", "mcu.GND"],"#,
        "open\nstep 150ms\nexpect @mcu.GPIO4 high\nexpect @led1 off\npress @btn1\n\
         step --until @led1 lit --timeout 50ms\nexpect @mcu.GPIO4 low\n\
         expect @mcu.GPIO5 high\nrelease @btn1\nstep 50ms\nexpect @led1 off\n\
         expect no diagnostics\nclose\n",
    )
}

/// Runs the test of `dir` with `-v` and gives what it printed.
#[cfg(feature = "preview")]
fn passes(dir: &TempDir) -> String {
    let test = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(test.code, 0, "{}", test.stdout);
    test.stdout
}

#[cfg(feature = "preview")]
#[test]
fn a_button_lights_an_led() {
    let dir = button();
    let check = orbe(dir.path(), &["check"]);
    assert_eq!(check.code, 0, "{}", check.stdout);
    passes(&dir);
}

#[cfg(not(feature = "preview"))]
#[test]
fn the_default_build_refuses_a_classic_esp32() {
    let check = orbe(button().path(), &["check"]);
    assert_eq!(check.code, 1, "{}", check.stdout);
    let refusal = "the engine model `esp32` is not in this orbe yet";
    assert_eq!(check.stdout.matches(refusal).count(), 1, "{}", check.stdout);
    assert_eq!(
        check.stdout.matches("error[").count(),
        1,
        "{}",
        check.stdout
    );
}
