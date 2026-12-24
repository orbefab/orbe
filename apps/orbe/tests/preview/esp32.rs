//! The engine kind `esp32`, the classic ESP32, in scenes with catalog parts. Each runs a stock
//! Arduino sketch from the chip crate's fixtures through a session, as a user's scene would.

use tempfile::TempDir;

use super::{SUPPLY, common, orbe, project};

#[cfg(feature = "preview")]
#[path = "esp32/runs.rs"]
mod runs;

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
      "type": "esp32-d0wd-v3-qfn48", "bootloader": "build/bootloader.bin",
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

/// The Block on the ESP32-DevKitC V4, as it sits in the repo.
#[cfg(feature = "preview")]
#[test]
fn the_devkitc_v4_block_passes() {
    let repo = common::repo();
    let lint = orbe(&repo, &["lint", "blocks/esp32-button-led/scene.jsonc"]);
    assert_eq!(lint.code, 0, "{}", lint.stdout);
    assert!(lint.stdout.contains("no warnings"), "{}", lint.stdout);
    let test = orbe(&repo, &["test", "blocks/esp32-button-led"]);
    assert_eq!(test.code, 0, "{}", test.stdout);
    assert!(
        test.stdout.contains("1 passed, 0 failed"),
        "{}",
        test.stdout
    );
}

/// `@board.wifi` reads the ESP32-DevKitC V4's link and its address, waits for each, and follows the
/// access point as it goes down and comes back.
#[cfg(feature = "preview")]
#[test]
fn the_devkitc_v4_s_wifi_reads_its_link_and_its_address() {
    const RELAY: &str = "blocks/esp32-wifi-mqtt-relay";
    let test = "open\nexpect @board.wifi disconnected\n\
                step --until @board.wifi connected --timeout 5s\n\
                expect @board.wifi.ip 192.168.1.100\n\
                get @board.wifi\nget @board.wifi.ip\n\
                set network.aps.home.rssi -80\nget @board.wifi\n\
                set network.aps.home.up false\n\
                step --until @board.wifi disconnected --timeout 1ms\nget @board.wifi\n\
                set network.aps.home.up true\n\
                step --until @board.wifi connected --timeout 15s\n\
                step --until @board.wifi.ip 192.168.1.100 --timeout 1ms\n\
                expect no diagnostics\n";
    let dir = project(&[]);
    let block = dir.path().join(RELAY);
    common::copy_dir(&common::repo().join(RELAY), &block);
    std::fs::remove_dir_all(block.join("tests")).unwrap();
    std::fs::create_dir(block.join("tests")).unwrap();
    std::fs::write(block.join("tests/wifi.test"), test).unwrap();
    let run = orbe(&block, &["test", "-v"]);
    assert!(run.stdout.contains("1 passed, 0 failed"), "{}", run.stdout);
    for line in [
        "  board.wifi connected home 192.168.1.100 -50 dBm\n",
        "  board.wifi.ip 192.168.1.100\n",
        "  board.wifi connected home 192.168.1.100 -80 dBm\n",
        "  board.wifi disconnected\n",
    ] {
        assert!(run.stdout.contains(line), "{line:?} in\n{}", run.stdout);
    }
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
