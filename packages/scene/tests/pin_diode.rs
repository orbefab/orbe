//! Ground-clamp diodes on chip signal pins and reverse charge on boards without a chip.
//!
//! Real damage — an unclamped inductive kick into a pin, a steady negative voltage on a pin, or a
//! swapped supply — must warn. Brief nanosecond dips under ground when a pin or P-MOSFET switches
//! off a small board carry well under 10 nC and must stay quiet.

use std::fs;
use std::path::Path;

use orbe_engine::Session;
use orbe_engine::diagnostic::Diagnostic;
use orbe_model::Time;
use orbe_scene::Files;

use crate::common;

const MS: u64 = 1_000_000_000;

const SUPPLY: &str = r#"{
  "format": 1,
  "pins": { "pos": [1], "neg": [2] },
  "params": { "voltage": { "unit": "V", "required": true, "sets": "/voltage" } },
  "model": { "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" } }
}
"#;

/// Starts closed and opens at 5 ms.
const OPEN_AT_5MS: &str = r#"{
  "format": 1,
  "pins": { "a": [1], "b": [2] },
  "model": {
    "kind": "switch",
    "pins": { "a": "a", "b": "b" },
    "on_resistance": { "value": 0.1, "unit": "ohm", "source": "user" },
    "off_resistance": { "value": 1e9, "unit": "ohm", "source": "user" },
    "initial": "closed",
    "events": [{ "t_ps": 5000000000, "state": "open" }],
    "bounce": null
  }
}
"#;

/// Intel HEX of AVR program words starting at address 0.
fn avr_hex(words: &[u16]) -> String {
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let mut text = String::new();
    for (k, chunk) in bytes.chunks(16).enumerate() {
        let addr = (k * 16) as u16;
        let mut rec = vec![chunk.len() as u8];
        rec.extend(addr.to_be_bytes());
        rec.push(0);
        rec.extend(chunk);
        let sum = rec.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
        rec.push(sum.wrapping_neg());
        text.push(':');
        for byte in rec {
            text.push_str(&format!("{byte:02X}"));
        }
        text.push('\n');
    }
    text + ":00000001FF\n"
}

fn ldi(reg: u8, imm: u8) -> u16 {
    0xE000 | (u16::from(imm & 0xF0) << 4) | (u16::from(reg - 16) << 4) | u16::from(imm & 0x0F)
}

fn subi(reg: u8, imm: u8) -> u16 {
    0x5000 | (u16::from(imm & 0xF0) << 4) | (u16::from(reg - 16) << 4) | u16::from(imm & 0x0F)
}

fn sbci(reg: u8, imm: u8) -> u16 {
    0x4000 | (u16::from(imm & 0xF0) << 4) | (u16::from(reg - 16) << 4) | u16::from(imm & 0x0F)
}

fn brne(offset: i8) -> u16 {
    0xF401 | ((u16::from(offset as u8) & 0x7F) << 3)
}

/// ATmega328P firmware that drives PD7 (Nano D7) to `start_high`, holds for ~10 ms at 16 MHz,
/// then switches to `!start_high` and spins.
fn d7_switch_hex(start_high: bool) -> String {
    // DDRD = 0x2A (IO 0x0A), PORTD = 0x2B (IO 0x0B), bit 7.
    let sbi_ddrd7 = 0x9A00 | (0x0A << 3) | 7;
    let sbi_portd7 = 0x9A00 | (0x0B << 3) | 7;
    let cbi_portd7 = 0x9800 | (0x0B << 3) | 7;
    let (first, second) = if start_high {
        (sbi_portd7, cbi_portd7)
    } else {
        (cbi_portd7, sbi_portd7)
    };
    // 40_000 iterations * 4 cycles = 160_000 cycles = 10 ms at 16 MHz.
    let iters: u16 = 40_000;
    avr_hex(&[
        first,
        sbi_ddrd7,
        ldi(24, (iters & 0xFF) as u8),
        ldi(25, (iters >> 8) as u8),
        subi(24, 1),
        sbci(25, 0),
        brne(-3),
        second,
        0xCFFF, // rjmp .-2
    ])
}

/// Idle ATmega328P firmware (`rjmp .-2`).
const AVR_IDLE_HEX: &str = ":02000000FFCF30\n:00000001FF\n";

fn write_helpers(dir: &Path, avr_firmware: Option<&str>) {
    for (name, text) in [("supply", SUPPLY), ("open5ms", OPEN_AT_5MS)] {
        fs::create_dir_all(dir.join(name)).unwrap();
        fs::write(dir.join(name).join("part.jsonc"), text).unwrap();
    }
    if let Some(hex) = avr_firmware {
        fs::create_dir_all(dir.join("build")).unwrap();
        fs::write(dir.join("build/fw.hex"), hex).unwrap();
    }
    let built = common::repo().join("packages/socs/espressif/tests/fixtures/esp32");
    for file in ["bootloader.bin", "partitions.bin", "blink/blink.ino.bin"] {
        let name = Path::new(file).file_name().unwrap();
        let to = dir.join("classic").join(name);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(to, orbe_scratch::program(&built.join(file))).unwrap();
    }
}

fn run_scene(scene_json: &str, avr_firmware: Option<&str>, stop_ms: u64) -> Vec<Diagnostic> {
    let project = common::project("nano-button");
    let dir = project.path();
    write_helpers(dir, avr_firmware);
    let path = dir.join("scene.jsonc");
    fs::write(&path, scene_json).unwrap();
    let netlist = orbe_scene::read(&Files::disk(), &path)
        .unwrap_or_else(|found| panic!("scene read failed: {found:#?}"));
    let mut session = Session::open_json(netlist.json.as_bytes(), &netlist.blobs).unwrap();
    session.advance_to(Time::from_ps(stop_ms * MS));
    assert!(session.fault().is_none(), "{:?}", session.fault());
    session.diagnostics().to_vec()
}

fn has_warning(found: &[Diagnostic], code: &str, pin_suffix: &str) -> bool {
    found
        .iter()
        .any(|d| d.code() == code && d.refs().iter().any(|r| r.to_string().ends_with(pin_suffix)))
}

fn esp32_board() -> &'static str {
    r#""board": { "type": "esp32-devkitc-v4", "app": "classic/blink.ino.bin",
        "bootloader": "classic/bootloader.bin", "partitions": "classic/partitions.bin" }"#
}

/// A relay coil with no flyback diode switched off by a Nano pin kicks that pin under ground and
/// must warn `rating.voltage`.
#[test]
fn coil_kick_under_ground_warns_on_nano() {
    let scene = r#"{
      "format": 4,
      "parts": {
        "nano": { "type": "nano-board", "firmware": "build/fw.hex" },
        "usb": { "type": "usb-cable-mini-b" },
        "k1": { "type": "relay-srd-05vdc-sl-c" }
      },
      "layout": {
        "nano": { "at": [0, 0, 0] },
        "usb": { "mate": "nano.usb" }
      },
      "wires": [
        ["nano.D7", "k1.coil_a"],
        ["nano.GND", "k1.coil_b"]
      ],
      "ground": "nano.GND"
    }"#;
    let found = run_scene(scene, Some(&d7_switch_hex(true)), 100);
    assert!(
        has_warning(&found, "rating.voltage", ".pin.PD7"),
        "expected rating.voltage on PD7, got {found:?}"
    );
}

/// A relay coil with no flyback diode kicked off on an ESP32 pin pulls that pin under ground and
/// must warn `rating.voltage`.
#[test]
fn coil_kick_under_ground_warns_on_esp32() {
    let scene = format!(
        r#"{{
          "format": 4,
          "parts": {{
            "v3": {{ "type": "./supply", "voltage": "3.3" }},
            "sw": {{ "type": "./open5ms" }},
            "k1": {{ "type": "relay-srd-05vdc-sl-c" }},
            {}
          }},
          "wires": [
            ["v3.pos", "board.3V3"],
            ["v3.neg", "board.GND"],
            ["v3.pos", "sw.a"],
            ["sw.b", "k1.coil_a"],
            ["sw.b", "board.GPIO4"],
            ["k1.coil_b", "v3.neg"]
          ],
          "ground": "v3.neg"
        }}"#,
        esp32_board()
    );
    let found = run_scene(&scene, None, 10);
    assert!(
        has_warning(&found, "rating.voltage", ".pin.GPIO4"),
        "expected rating.voltage on GPIO4, got {found:?}"
    );
}

/// A steady negative voltage on a Nano pin and on an ESP32 pin must warn `rating.voltage`.
#[test]
fn steady_negative_voltage_on_pin_warns() {
    let nano_scene = r#"{
      "format": 4,
      "parts": {
        "nano": { "type": "nano-board", "firmware": "build/fw.hex" },
        "usb": { "type": "usb-cable-mini-b" },
        "vneg": { "type": "./supply", "voltage": "-1.5" },
        "r1": { "type": "resistor-axial", "resistance": "1k" }
      },
      "layout": {
        "nano": { "at": [0, 0, 0] },
        "usb": { "mate": "nano.usb" }
      },
      "wires": [
        ["vneg.neg", "nano.GND"],
        ["vneg.pos", "r1.a"],
        ["r1.b", "nano.A0"]
      ],
      "ground": "nano.GND"
    }"#;
    let found = run_scene(nano_scene, Some(AVR_IDLE_HEX), 2);
    assert!(
        has_warning(&found, "rating.voltage", ".pin.PC0"),
        "expected rating.voltage on Nano A0/PC0, got {found:?}"
    );

    let esp_scene = format!(
        r#"{{
          "format": 4,
          "parts": {{
            "v3": {{ "type": "./supply", "voltage": "3.3" }},
            "vneg": {{ "type": "./supply", "voltage": "-1.5" }},
            "r1": {{ "type": "resistor-axial", "resistance": "1k" }},
            {}
          }},
          "wires": [
            ["v3.pos", "board.3V3"],
            ["v3.neg", "board.GND"],
            ["vneg.neg", "v3.neg"],
            ["vneg.pos", "r1.a"],
            ["r1.b", "board.GPIO4"]
          ],
          "ground": "v3.neg"
        }}"#,
        esp32_board()
    );
    let found = run_scene(&esp_scene, None, 2);
    assert!(
        has_warning(&found, "rating.voltage", ".pin.GPIO4"),
        "expected rating.voltage on ESP32 GPIO4, got {found:?}"
    );
}

/// A voltage between the sheet's floor and the diode's drop, which carries no charge, warns on a
/// pin, a supply pin and a module without a chip once it lasts, with its value and its time. A
/// dip of 50 us to it stays quiet.
#[test]
fn a_voltage_just_under_the_floor_warns_once_it_lasts() {
    const US: u64 = 1_000_000;
    let board = esp32_board();
    let cases = [
        (
            format!(r#""v3": {{ "type": "./supply", "voltage": "3.3" }}, {board}"#),
            r#"["v3.pos", "board.3V3"], ["v3.neg", "board.GND"], ["low.neg", "board.GND"],
               ["low.pos", "board.GPIO4"]"#,
            "board.GND",
            ("rating.voltage", "peak", ".pin.GPIO4"),
        ),
        (
            r#""x": { "type": "ds18b20" }"#.to_string(),
            r#"["low.pos", "x.VDD"], ["low.neg", "x.GND"]"#,
            "low.neg",
            ("rating.supply_reversed", "voltage", ".pin.VDD"),
        ),
        (
            r#""m": { "type": "water-level-sensor" }"#.to_string(),
            r#"["low.pos", "m.VCC"], ["low.neg", "m.GND"]"#,
            "low.neg",
            ("rating.supply_reversed", "voltage", "#m.pin.VCC"),
        ),
    ];
    for (parts, wires, ground, (code, value, pin)) in cases {
        for lasts in [50 * US, 4 * MS] {
            let project = common::project("nano-button");
            let dir = project.path();
            write_helpers(dir, None);
            let level =
                |volts: f64| serde_json::json!({ "value": volts, "unit": "V", "source": "user" });
            let low = serde_json::json!({
                "format": 1,
                "pins": { "pos": [1], "neg": [2] },
                "model": {
                    "kind": "voltage_source",
                    "pins": { "p": "pos", "n": "neg" },
                    "voltage": {
                        "kind": "steps",
                        "initial": level(0.0),
                        "events": [
                            { "t_ps": MS, "level": level(-0.55) },
                            { "t_ps": MS + lasts, "level": level(0.0) },
                        ],
                    },
                },
            });
            fs::create_dir_all(dir.join("low")).unwrap();
            fs::write(dir.join("low/part.jsonc"), low.to_string()).unwrap();
            let scene = format!(
                r#"{{ "format": 4, "parts": {{ "low": {{ "type": "./low" }}, {parts} }},
                      "wires": [{wires}], "ground": "{ground}" }}"#
            );
            let path = dir.join("scene.jsonc");
            fs::write(&path, scene).unwrap();
            let netlist = orbe_scene::read(&Files::disk(), &path)
                .unwrap_or_else(|found| panic!("scene read failed: {found:#?}"));
            let mut session = Session::open_json(netlist.json.as_bytes(), &netlist.blobs).unwrap();
            session.advance_to(Time::from_ps(10 * MS));
            assert!(session.fault().is_none(), "{:?}", session.fault());
            let found = session.diagnostics().to_vec();
            if lasts < MS {
                assert!(!has_warning(&found, code, pin), "{pin}: {found:?}");
                continue;
            }
            assert!(has_warning(&found, code, pin), "{pin}: {found:?}");
            let warned = found.iter().find(|d| d.code() == code).unwrap();
            let warned = serde_json::to_value(warned).unwrap();
            let volts = warned["data"][value].as_f64().unwrap();
            assert!((volts + 0.55).abs() < 1e-3, "{pin}: {volts}");
            let over_ps = warned["data"]["over_ps"].as_u64().unwrap();
            assert!(over_ps.abs_diff(lasts) < US, "{pin}: {over_ps}");
        }
    }
}

/// A swapped supply on a Nano, an ESP32 and a module without a chip (water-level-sensor) must warn
/// `rating.supply_reversed`.
#[test]
fn swapped_supply_warns_on_nano_esp32_and_chipless_module() {
    let nano_scene = r#"{
      "format": 4,
      "parts": {
        "bat": { "type": "./supply", "voltage": "5" },
        "nano": { "type": "nano-board", "firmware": "build/fw.hex" }
      },
      "wires": [
        ["bat.pos", "nano.GND"],
        ["bat.neg", "nano.5V"]
      ],
      "ground": "bat.neg"
    }"#;
    let found = run_scene(nano_scene, Some(AVR_IDLE_HEX), 2);
    assert!(
        has_warning(&found, "rating.supply_reversed", ".pin.VCC"),
        "expected rating.supply_reversed on Nano, got {found:?}"
    );

    let esp_scene = format!(
        r#"{{
          "format": 4,
          "parts": {{
            "bat": {{ "type": "./supply", "voltage": "3.3" }},
            {}
          }},
          "wires": [
            ["bat.pos", "board.GND"],
            ["bat.neg", "board.3V3"]
          ],
          "ground": "bat.neg"
        }}"#,
        esp32_board()
    );
    let found = run_scene(&esp_scene, None, 2);
    assert!(
        has_warning(&found, "rating.supply_reversed", ".pin.VCC"),
        "expected rating.supply_reversed on ESP32, got {found:?}"
    );

    for water in ["0", "0.5"] {
        let sensor_scene = format!(
            r#"{{
              "format": 4,
              "parts": {{
                "bat": {{ "type": "./supply", "voltage": "5" }},
                "sensor": {{ "type": "water-level-sensor", "water": {water} }}
              }},
              "wires": [
                ["bat.pos", "sensor.GND"],
                ["bat.neg", "sensor.VCC"]
              ],
              "ground": "bat.neg"
            }}"#
        );
        let found = run_scene(&sensor_scene, None, 2);
        assert!(
            has_warning(&found, "rating.supply_reversed", "#sensor.pin.VCC"),
            "expected rating.supply_reversed on water-level-sensor (water={water}), got {found:?}"
        );
    }
}

/// Helper: Nano powered by USB with `extra_parts` and `extra_wires`, running `d7_switch_hex`.
fn nano_d7_run(start_high: bool, extra_parts: &str, extra_wires: &str) -> Vec<Diagnostic> {
    let scene = format!(
        r#"{{
          "format": 4,
          "parts": {{
            "nano": {{ "type": "nano-board", "firmware": "build/fw.hex" }},
            "usb": {{ "type": "usb-cable-mini-b" }},
            {extra_parts}
          }},
          "layout": {{
            "nano": {{ "at": [0, 0, 0] }},
            "usb": {{ "mate": "nano.usb" }}
          }},
          "wires": [{extra_wires}],
          "ground": "nano.GND"
        }}"#
    );
    run_scene(&scene, Some(&d7_switch_hex(start_high)), 100)
}

/// Switching the dry water level sensor from Nano D7 must stay quiet.
#[test]
fn water_sensor_dry_switched_from_nano_d7_is_quiet() {
    let found = nano_d7_run(
        true,
        r#""sensor": { "type": "water-level-sensor", "water": 0 }"#,
        r#"["nano.D7", "sensor.VCC"], ["sensor.S", "nano.A0"], ["sensor.GND", "nano.GND"]"#,
    );
    assert!(
        found.is_empty(),
        "dry water sensor on D7 must not warn, got {found:?}"
    );
}

/// Switching the half-submerged water level sensor from Nano D7 must stay quiet.
#[test]
fn water_sensor_wet_switched_from_nano_d7_is_quiet() {
    let found = nano_d7_run(
        true,
        r#""sensor": { "type": "water-level-sensor", "water": 0.5 }"#,
        r#"["nano.D7", "sensor.VCC"], ["sensor.S", "nano.A0"], ["sensor.GND", "nano.GND"]"#,
    );
    assert!(
        found.is_empty(),
        "half-wet water sensor on D7 must not warn, got {found:?}"
    );
}

/// 2N2222 emitter follower (100 ohm to GND) switched from Nano D7 must stay quiet.
#[test]
fn npn_2n2222_100ohm_switched_from_nano_d7_is_quiet() {
    let found = nano_d7_run(
        true,
        r#""q1": { "type": "npn-2n2222-to92" },
           "rb": { "type": "resistor-axial", "resistance": "100k" },
           "re": { "type": "resistor-axial", "resistance": "100" }"#,
        r#"["nano.D7", "q1.collector"], ["nano.D7", "rb.a"], ["rb.b", "q1.base"],
           ["q1.emitter", "nano.A0"], ["q1.emitter", "re.a"], ["re.b", "nano.GND"]"#,
    );
    assert!(
        found.is_empty(),
        "2N2222 + 100 ohm on D7 must not warn, got {found:?}"
    );
}

/// L8050 emitter follower (100 ohm to GND) switched from Nano D7 must stay quiet.
#[test]
fn npn_l8050_100ohm_switched_from_nano_d7_is_quiet() {
    let found = nano_d7_run(
        true,
        r#""q1": { "type": "npn-l8050-sot23" },
           "rb": { "type": "resistor-axial", "resistance": "100k" },
           "re": { "type": "resistor-axial", "resistance": "100" }"#,
        r#"["nano.D7", "q1.collector"], ["nano.D7", "rb.a"], ["rb.b", "q1.base"],
           ["q1.emitter", "nano.A0"], ["q1.emitter", "re.a"], ["re.b", "nano.GND"]"#,
    );
    assert!(
        found.is_empty(),
        "L8050 + 100 ohm on D7 must not warn, got {found:?}"
    );
}

/// 2N2222 emitter follower (10 kohm to GND) switched from Nano D7 must stay quiet.
#[test]
fn npn_2n2222_10k_switched_from_nano_d7_is_quiet() {
    let found = nano_d7_run(
        true,
        r#""q1": { "type": "npn-2n2222-to92" },
           "rb": { "type": "resistor-axial", "resistance": "100k" },
           "re": { "type": "resistor-axial", "resistance": "10k" }"#,
        r#"["nano.D7", "q1.collector"], ["nano.D7", "rb.a"], ["rb.b", "q1.base"],
           ["q1.emitter", "nano.A0"], ["q1.emitter", "re.a"], ["re.b", "nano.GND"]"#,
    );
    assert!(
        found.is_empty(),
        "2N2222 + 10k on D7 must not warn, got {found:?}"
    );
}

/// LED and resistor on Nano D7 read by A0 stays quiet.
#[test]
fn led_and_resistor_on_nano_d7_is_quiet() {
    let found = nano_d7_run(
        true,
        r#""r1": { "type": "resistor-axial", "resistance": "330" },
           "led1": { "type": "led-5mm" }"#,
        r#"["nano.D7", "r1.a"], ["r1.b", "led1.anode"], ["r1.b", "nano.A0"],
           ["led1.cathode", "nano.GND"]"#,
    );
    assert!(
        found.is_empty(),
        "LED and resistor on D7 must not warn, got {found:?}"
    );
}

/// Water sensor switched by an FDN340P P-MOSFET from Nano D7 must stay quiet.
#[test]
fn water_sensor_switched_by_fdn340p_is_quiet() {
    let found = nano_d7_run(
        false,
        r#""m1": { "type": "pmos-fdn340p-sot23" },
           "rg": { "type": "resistor-axial", "resistance": "10k" },
           "sensor": { "type": "water-level-sensor", "water": 0 }"#,
        r#"["nano.5V", "m1.S"], ["nano.5V", "rg.a"], ["rg.b", "m1.G"],
           ["nano.D7", "m1.G"], ["m1.D", "sensor.VCC"],
           ["sensor.S", "nano.A0"], ["sensor.GND", "nano.GND"]"#,
    );
    assert!(
        found.is_empty(),
        "water sensor on FDN340P must not warn, got {found:?}"
    );
}

/// Water sensor switched by an IRF9540N P-MOSFET from Nano D7 must stay quiet.
#[test]
fn water_sensor_switched_by_irf9540n_is_quiet() {
    let found = nano_d7_run(
        false,
        r#""m1": { "type": "pmos-irf9540n-to220" },
           "rg": { "type": "resistor-axial", "resistance": "10k" },
           "sensor": { "type": "water-level-sensor", "water": 0 }"#,
        r#"["nano.5V", "m1.source"], ["nano.5V", "rg.a"], ["rg.b", "m1.gate"],
           ["nano.D7", "m1.gate"], ["m1.drain", "sensor.VCC"],
           ["sensor.S", "nano.A0"], ["sensor.GND", "nano.GND"]"#,
    );
    assert!(
        found.is_empty(),
        "water sensor on IRF9540N must not warn, got {found:?}"
    );
}

/// Joystick switched by an IRF9540N P-MOSFET from Nano D7 must stay quiet.
#[test]
fn joystick_switched_by_irf9540n_is_quiet() {
    let found = nano_d7_run(
        false,
        r#""m1": { "type": "pmos-irf9540n-to220" },
           "rg": { "type": "resistor-axial", "resistance": "10k" },
           "joy": { "type": "joystick-ky023" }"#,
        r#"["nano.5V", "m1.source"], ["nano.5V", "rg.a"], ["rg.b", "m1.gate"],
           ["nano.D7", "m1.gate"], ["m1.drain", "joy.VCC"],
           ["joy.VRX", "nano.A0"], ["joy.GND", "nano.GND"]"#,
    );
    assert!(
        !has_warning(&found, "rating.voltage", ".pin.PC0")
            && !has_warning(&found, "rating.supply_reversed", ""),
        "joystick on IRF9540N must not warn on A0 or reversed supply, got {found:?}"
    );
}

/// A dry chipless module (water sensor) powered backwards from a pin that starts low (held down by
/// 100 kohm until the sketch drives it high) must still warn `rating.supply_reversed`.
#[test]
fn swapped_sensor_on_pin_warns() {
    let found = nano_d7_run(
        true,
        r#""m": { "type": "water-level-sensor" },
           "rd": { "type": "resistor-axial", "resistance": "100k" }"#,
        r#"["nano.D7", "m.GND"], ["nano.GND", "m.VCC"],
           ["rd.a", "nano.D7"], ["rd.b", "nano.GND"], ["m.S", "nano.A0"]"#,
    );
    assert!(
        has_warning(&found, "rating.supply_reversed", "#m.pin.VCC"),
        "expected rating.supply_reversed on swapped water sensor on D7, got {found:?}"
    );
}

/// A dry chipless module whose swapped supply arrives after t = 0 (at 5 V and at 3.3 V) must warn
/// `rating.supply_reversed`.
#[test]
fn swapped_sensor_late_warns_at_5v_and_3v3() {
    for volts in ["5", "3.3"] {
        let project = common::project("nano-button");
        let dir = project.path();
        fs::create_dir_all(dir.join("step_src")).unwrap();
        fs::write(
            dir.join("step_src/part.jsonc"),
            format!(
                r#"{{
                  "format": 1,
                  "pins": {{ "pos": [1], "neg": [2] }},
                  "model": {{
                    "kind": "voltage_source",
                    "pins": {{ "p": "pos", "n": "neg" }},
                    "voltage": {{
                      "kind": "step",
                      "initial": {{ "value": 0, "unit": "V", "source": "user" }},
                      "final": {{ "value": {volts}, "unit": "V", "source": "user" }},
                      "at_ps": 1000000000
                    }}
                  }}
                }}"#
            ),
        )
        .unwrap();
        let scene = r#"{
          "format": 4,
          "parts": {
            "bat": { "type": "./step_src" },
            "m": { "type": "water-level-sensor" }
          },
          "wires": [["bat.pos", "m.GND"], ["bat.neg", "m.VCC"]],
          "ground": "bat.neg"
        }"#;
        let path = dir.join("scene.jsonc");
        fs::write(&path, scene).unwrap();
        let netlist = orbe_scene::read(&Files::disk(), &path)
            .unwrap_or_else(|found| panic!("scene read failed: {found:#?}"));
        let mut session = Session::open_json(netlist.json.as_bytes(), &netlist.blobs).unwrap();
        session.advance_to(Time::from_ps(20 * MS));
        assert!(session.fault().is_none(), "{:?}", session.fault());
        let found = session.diagnostics();
        assert!(
            has_warning(&found, "rating.supply_reversed", "#m.pin.VCC"),
            "expected rating.supply_reversed for late {volts} V swapped supply, got {found:?}"
        );
    }
}

/// A chipless module with an LED and a potentiometer across VCC/GND whose reversed supply arrives
/// after t = 0 must count the potentiometer's reverse current and warn `rating.supply_reversed`
/// both at 5 V and at 1.5 V (below the 2.5 V blocked-reversal floor).
#[test]
fn own_module_with_potentiometer_warns_on_late_reversal() {
    for volts in ["5", "1.5"] {
        let project = common::project("nano-button");
        let dir = project.path();
        fs::create_dir_all(dir.join("step_src")).unwrap();
        fs::write(
            dir.join("step_src/part.jsonc"),
            format!(
                r#"{{
                  "format": 1,
                  "pins": {{ "pos": [1], "neg": [2] }},
                  "model": {{
                    "kind": "voltage_source",
                    "pins": {{ "p": "pos", "n": "neg" }},
                    "voltage": {{
                      "kind": "step",
                      "initial": {{ "value": 0, "unit": "V", "source": "user" }},
                      "final": {{ "value": {volts}, "unit": "V", "source": "user" }},
                      "at_ps": 1000000000
                    }}
                  }}
                }}"#
            ),
        )
        .unwrap();
        fs::create_dir_all(dir.join("mod_pot")).unwrap();
        fs::write(
            dir.join("mod_pot/part.jsonc"),
            r#"{
              "format": 1,
              "pins": { "VCC": "r1.a", "GND": "led.cathode" },
              "parts": {
                "led": { "type": "led-5mm" },
                "r1": { "type": "resistor-axial", "resistance": "330" },
                "x": { "type": "potentiometer-wh148", "resistance": "10k" }
              },
              "wires": [
                ["r1.b", "led.anode"],
                ["r1.a", "x.a"],
                ["led.cathode", "x.b"]
              ]
            }"#,
        )
        .unwrap();
        let scene = r#"{
          "format": 4,
          "parts": {
            "bat": { "type": "./step_src" },
            "m": { "type": "./mod_pot" }
          },
          "wires": [["bat.pos", "m.GND"], ["bat.neg", "m.VCC"]],
          "ground": "bat.neg"
        }"#;
        let path = dir.join("scene.jsonc");
        fs::write(&path, scene).unwrap();
        let netlist = orbe_scene::read(&Files::disk(), &path)
            .unwrap_or_else(|found| panic!("scene read failed: {found:#?}"));
        let mut session = Session::open_json(netlist.json.as_bytes(), &netlist.blobs).unwrap();
        session.advance_to(Time::from_ps(20 * MS));
        assert!(session.fault().is_none(), "{:?}", session.fault());
        let found = session.diagnostics();
        assert!(
            has_warning(&found, "rating.supply_reversed", "#m.pin.VCC"),
            "expected rating.supply_reversed for pot module at {volts} V, got {found:?}"
        );
    }
}
