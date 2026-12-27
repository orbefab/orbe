//! The engine kind `esp32`, the classic ESP32, in scenes with catalog parts. Each runs a stock
//! Arduino sketch from the chip crate's fixtures through a session, as a user's scene would.

mod runs;

use tempfile::TempDir;

use crate::common;
use crate::files::{SUPPLY, project};
use crate::live::orbe;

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
    let fixture = |name: &str| orbe_scratch::program(&fixtures.join(name));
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
fn passes(dir: &TempDir) -> String {
    let test = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(test.code, 0, "{}", test.stdout);
    test.stdout
}

/// `@board.wifi` reads the ESP32-DevKitC V4's link and its address, waits for each, and follows the
/// access point as it goes down and comes back.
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

/// An ESP32-DevKitC V4 on a USB cable that runs `sketch` with nothing else wired.
fn devkitc(sketch: &str, test: &str) -> TempDir {
    let fixtures = common::repo().join("packages/socs/espressif/tests/fixtures/esp32");
    let fixture = |name: &str| orbe_scratch::program(&fixtures.join(name));
    project(&[
        (
            "scene.jsonc",
            br#"{
  "format": 4,
  "parts": {
    "board": {
      "type": "esp32-devkitc-v4", "bootloader": "build/bootloader.bin",
      "partitions": "build/partitions.bin", "app": "build/app.bin",
    },
    "usb": { "type": "usb-cable-micro-b" },
  },
  "wires": [],
  "nets": { "GND": "board.GND" },
  "layout": { "board": { "at": [0, 0, 0] }, "usb": { "mate": "board.j1" } },
}"#,
        ),
        ("build/bootloader.bin", &fixture("bootloader.bin")),
        ("build/partitions.bin", &fixture("partitions.bin")),
        (
            "build/app.bin",
            &fixture(&format!("{sketch}/{sketch}.ino.bin")),
        ),
        ("tests/a.test", test.as_bytes()),
    ])
}

/// The board's auto-program circuit holds an idle GPIO0 near 3 V, so a sketch reads the Boot button
/// with no pull-up of the chip's own, and it pulls EN up beside the board's 10 kohm. The levels are
/// those of the schematic's Q1, Q2, R21 and R22 wired to the bridge's idle DTR and RTS, with the
/// SS8050-G's values.
#[test]
fn the_devkitc_v4_boot_button_reads_high_again_after_a_press() {
    passes(&devkitc(
        "bootpin",
        "open\nstep 300ms\nexpect @board.GPIO0 high\nexpect @board.GPIO0 > 2.95V\n\
         expect @board.GPIO0 < 2.97V\npress @board.sw_boot\nstep 100ms\n\
         expect @board.GPIO0 low\nexpect @board.sw_boot.i > 5.34mA\n\
         expect @board.sw_boot.i < 5.44mA\nrelease @board.sw_boot\nstep 100ms\n\
         expect @board.GPIO0 high\nexpect @board.EN high\npress @board.sw_en\nstep 100ms\n\
         expect @board.EN low\nexpect @board.sw_en.i > 5.67mA\nexpect @board.sw_en.i < 5.77mA\n\
         release @board.sw_en\nstep 200ms\nexpect @board.EN high\nexpect @board.GPIO0 > 2.95V\n\
         expect @board.GPIO0 < 2.97V\nexpect no diagnostics\nclose\n",
    ));
}

/// An ESP32-DevKitC V4 that runs `sketch` on four AA cells, with a slide switch in their lead.
fn on_a_switch(sketch: &str, test: &str) -> TempDir {
    let dir = devkitc(sketch, test);
    let scene = r#"{
  "format": 4,
  "parts": {
    "board": {
      "type": "esp32-devkitc-v4", "bootloader": "build/bootloader.bin",
      "partitions": "build/partitions.bin", "app": "build/app.bin",
    },
    "bat": { "type": "battery-aa-4x" },
    "sw": { "type": "slide-switch-ss12d00", "position": 3 },
  },
  "wires": [["bat.pos", "sw.3"], ["sw.2", "board.5V"], ["bat.neg", "board.GND"]],
  "nets": { "GND": "board.GND" },
  "layout": {
    "board": { "at": [0, 0, 0] }, "bat": { "at": [60, -60, 0] }, "sw": { "at": [105, -60, 0] },
  },
}"#;
    std::fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
    dir
}

/// A slide switch between four AA cells and the board's 5 V pin is a right build. The capacitors on EN
/// outlast the 3.3 V when it switches off, which harms nothing.
#[test]
fn a_power_switch_turns_the_devkitc_v4_off_cleanly() {
    passes(&on_a_switch(
        "blink",
        "open\nstep 200ms\nset @sw.position 1\nstep 200ms\nexpect @board.3V3 < 1V\n\
         set @sw.position 3\nstep 200ms\nexpect @board.EN high\n",
    ));
}

/// The chip with an engine kind no orbe has, as a part from a newer catalog reads in this one.
fn newer_chip() -> String {
    let part = common::repo().join("parts/esp32-d0wd-v3-qfn48/part.jsonc");
    let text = std::fs::read_to_string(part).unwrap();
    assert_eq!(text.matches(r#""kind": "esp32""#).count(), 1);
    text.replace(r#""kind": "esp32""#, r#""kind": "esp99""#)
}

/// A part whose engine model is refused has that one finding, and its wires add none.
#[test]
fn a_chip_of_an_unknown_kind_is_refused_once() {
    let dir = button();
    let parts = dir.path().join("chip");
    std::fs::create_dir(&parts).unwrap();
    std::fs::write(parts.join("part.jsonc"), newer_chip()).unwrap();
    let scene = std::fs::read_to_string(dir.path().join("scene.jsonc")).unwrap();
    let scene = scene.replace(r#""esp32-d0wd-v3-qfn48""#, r#""./chip""#);
    std::fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
    let check = orbe(dir.path(), &["check"]);
    assert_eq!(check.code, 1, "{}", check.stdout);
    assert_eq!(
        check.stdout.matches("error[").count(),
        1,
        "{}",
        check.stdout
    );
    assert!(check.stdout.contains("esp99"), "{}", check.stdout);
}

/// Its card names the refusal alone, not the firmware files a placed part has yet to get.
#[test]
fn the_card_of_a_chip_of_an_unknown_kind_names_the_refusal_alone() {
    let dir = project(&[("chip/part.jsonc", newer_chip().as_bytes())]);
    let card = orbe(dir.path(), &["part", "./chip", "--json"]);
    assert_eq!(card.code, 1, "{}", card.stdout);
    assert!(card.stdout.contains("esp99"), "{}", card.stdout);
    assert!(!card.stdout.contains("firmware_missing"), "{}", card.stdout);
}
