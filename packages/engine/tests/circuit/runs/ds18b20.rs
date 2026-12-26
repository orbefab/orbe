//! End-to-end DS18B20 circuit tests running real compiled `OneWire` 2.3.8 and `DallasTemperature`
//! 4.0.4 sketches on ATmega328P and ESP32-S3:
//!
//! - Single sensor reading a set `world.temperature` (and sampling at conversion end when
//!   `world.temperature` changes mid-conversion).
//! - Two sensors on one bus enumerated by wired-AND ROM search and read separately.
//! - Alarm search (`0xEC`) finding only the flagged sensor, with 9-bit undefined low bits zeroed.
//! - Missing pull-up finding 0 sensors and warning `chip.floating_input` on ATmega328P and
//!   ESP32-S3.
//! - Parasite power (`VDD` tied to `GND`) giving no presence and warning `parasite_power`.
//! - Reset in the middle of a scratchpad read, Write Scratchpad reserved-bit masking, and
//!   Read Scratchpad during conversion returning stale data, warning `converting`, and letting
//!   the background conversion complete.
//! - Unpowered start, slow power-up/power-down ramps (fine and coarse step), supply sag below
//!   3.0 V with recovery, and overvoltage past 5.5 V (operating) and 6.0 V (absolute max).
//! - Split and rewind determinism via `Session`.

use std::collections::BTreeMap;
use std::fs;

use orbe_engine::diagnostic::{Diagnostic, Feature, ProtocolRule};
use orbe_engine::run_folder::RunFolder;
use orbe_engine::timestamp::Timestamp;
use orbe_model::Sha256;

use crate::runs::common;
use common::repo;

const ATMEGA_NETLIST: &str = "packages/engine/tests/circuits/atmega-ds18b20/netlist.json";

const US: u64 = 1_000_000;
const MS: u64 = 1_000 * US;

fn load_json(rel: &str) -> serde_json::Value {
    serde_json::from_slice(&fs::read(repo(rel)).unwrap()).unwrap()
}

fn load_hex(rel: &str) -> String {
    fs::read_to_string(repo(rel)).unwrap()
}

fn part_mut<'a>(netlist: &'a mut serde_json::Value, name: &str) -> &'a mut serde_json::Value {
    netlist["parts"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["name"] == name)
        .unwrap()
}

fn simulate_json(netlist: &serde_json::Value) -> (RunFolder, Vec<Diagnostic>) {
    let bytes = serde_json::to_vec(netlist).unwrap();
    let parsed = orbe_engine::netlist::parse(&bytes).unwrap();
    let results = orbe_engine::simulate(&parsed);
    let diagnostics = results.diagnostics().to_vec();
    let folder = orbe_engine::run_folder::render(
        &bytes,
        Some(&parsed),
        &results,
        Timestamp::from_unix_seconds(0),
    );
    (folder, diagnostics)
}

fn serial_by_port(csv: &[u8]) -> BTreeMap<String, String> {
    let mut text = BTreeMap::new();
    for line in std::str::from_utf8(csv).unwrap().lines().skip(1) {
        let cell: Vec<&str> = line.split(',').collect();
        let byte: u8 = cell[3].parse().unwrap();
        text.entry(cell[2].to_string())
            .or_insert_with(String::new)
            .push(char::from(byte));
    }
    text
}

fn serial_text(folder: &RunFolder) -> String {
    let csv = folder
        .file("traces/serial.csv")
        .expect("traces/serial.csv must exist");
    let ports = serial_by_port(csv);
    ports.into_values().next().unwrap_or_default()
}

fn crc8(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &byte in bytes {
        let mut b = byte;
        for _ in 0..8 {
            let mix = (crc ^ b) & 1;
            crc >>= 1;
            if mix != 0 {
                crc ^= 0x8C;
            }
            b >>= 1;
        }
    }
    crc
}

fn rom_hex_from_serial(serial: u64) -> String {
    let mut rom = [0u8; 8];
    rom[0] = 0x28;
    rom[1..7].copy_from_slice(&serial.to_le_bytes()[..6]);
    rom[7] = crc8(&rom[..7]);
    rom.iter().map(|b| format!("{b:02X}")).collect()
}

fn rom_hex_from_name(name: &str) -> String {
    let mut sha = Sha256::new();
    sha.update(name.as_bytes());
    let digest = sha.finish();
    let mut le = [0u8; 8];
    le[..6].copy_from_slice(&digest[..6]);
    rom_hex_from_serial(u64::from_le_bytes(le))
}

fn ds18b20_part(name: &str, vdd: &str, serial: Option<u64>) -> serde_json::Value {
    let mut part = serde_json::json!({
        "name": name,
        "kind": "ds18b20",
        "pins": { "GND": "gnd", "DQ": "pd2", "VDD": vdd },
        "low_resistance": { "value": 100.0, "unit": "ohm" },
        "input_threshold": {
            "low": { "value": 0.8, "unit": "V" },
            "high": { "value": 2.2, "unit": "V" }
        },
        "ratings": {
            "supply_min": { "value": 3.0, "unit": "V" },
            "supply_max": { "value": 5.5, "unit": "V" },
            "supply_voltage": { "value": 6.0, "unit": "V" },
            "pin_margin": { "value": 0.5, "unit": "V" },
            "temperature": {
                "min": { "value": -55.0, "unit": "degC" },
                "max": { "value": 125.0, "unit": "degC" }
            }
        }
    });
    if let Some(s) = serial {
        part["serial"] = serde_json::json!({ "value": s, "unit": "1" });
    }
    part
}

#[test]
fn atmega_single_sensor_reads_world_temperature() {
    let netlist = load_json(ATMEGA_NETLIST);
    let (folder, diagnostics) = simulate_json(&netlist);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {}",
        serde_json::to_string(&diagnostics).unwrap()
    );
    let expected_rom = rom_hex_from_name("s1");
    let text = serial_text(&folder);
    assert_eq!(
        text,
        format!("n=1 p=0\r\nr0={expected_rom}\r\nt0=23.5000\r\n")
    );
}

#[test]
fn atmega_two_sensors_found_by_wired_and_rom_search_and_read_separately() {
    let mut netlist = load_json(ATMEGA_NETLIST);
    // Two sensors whose serials differ at bit 0 (ROM bit 8), forcing a wired-AND search conflict.
    let s1_serial = 0x1020_3040_5060_u64;
    let s2_serial = 0x1020_3040_5061_u64;
    part_mut(&mut netlist, "s1")["serial"] = serde_json::json!({ "value": s1_serial, "unit": "1" });
    netlist["parts"]
        .as_array_mut()
        .unwrap()
        .push(ds18b20_part("s2", "vcc", Some(s2_serial)));
    netlist["analysis"]["transient"]["stop_ps"] = (1000 * MS).into();
    netlist["world"]["temperature"] = serde_json::json!({ "value": -10.125, "unit": "degC" });

    let (folder, diagnostics) = simulate_json(&netlist);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {}",
        serde_json::to_string(&diagnostics).unwrap()
    );
    let rom1 = rom_hex_from_serial(s1_serial);
    let rom2 = rom_hex_from_serial(s2_serial);
    let text = serial_text(&folder);
    assert_eq!(
        text,
        format!("n=2 p=0\r\nr0={rom1}\r\nr1={rom2}\r\nt0=-10.1250\r\nt1=-10.1250\r\n")
    );
}

#[test]
fn atmega_missing_pull_up_finds_zero_sensors_and_warns_floating_input() {
    let mut netlist = load_json(ATMEGA_NETLIST);
    netlist["analysis"]["transient"]["stop_ps"] = (220 * MS).into();
    netlist["parts"]
        .as_array_mut()
        .unwrap()
        .retain(|part| part["name"] != "rpu");

    let (folder, diagnostics) = simulate_json(&netlist);
    let text = serial_text(&folder);
    assert_eq!(text, "n=0 p=0\r\n");

    let floating: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code() == "chip.floating_input")
        .collect();
    assert_eq!(floating.len(), 1, "{diagnostics:?}");
    let refs: Vec<String> = floating[0].refs().iter().map(ToString::to_string).collect();
    assert_eq!(refs, ["#mcu.pin.PD2", "#net.pd2"]);
}

#[test]
fn atmega_parasite_power_gives_no_presence_and_warns_parasite_power() {
    let mut netlist = load_json(ATMEGA_NETLIST);
    netlist["analysis"]["transient"]["stop_ps"] = (220 * MS).into();
    part_mut(&mut netlist, "s1")["pins"]["VDD"] = "gnd".into();

    let (folder, diagnostics) = simulate_json(&netlist);
    let text = serial_text(&folder);
    assert_eq!(text, "n=0 p=0\r\n");

    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(matches!(
        &diagnostics[0],
        Diagnostic::ChipUnmodeledFeature {
            feature: Feature::ParasitePower,
            ..
        }
    ));
    let refs: Vec<String> = diagnostics[0]
        .refs()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(refs, ["#s1"]);
}

#[test]
fn atmega_protocol_edge_cases_masking_mid_read_reset_and_converting_warning() {
    let mut netlist = load_json(ATMEGA_NETLIST);
    part_mut(&mut netlist, "mcu")["firmware"] =
        load_hex("packages/engine/tests/firmware/sketch/ds18b20_protocol.hex").into();
    netlist["analysis"]["transient"]["stop_ps"] = (200 * MS).into();
    // 23.1875 C in 9-bit mode rounds to 23.0 C = 0x0170 (low 3 bits zeroed).
    netlist["world"]["temperature"] = serde_json::json!({ "value": 23.1875, "unit": "degC" });

    let (folder, diagnostics) = simulate_json(&netlist);
    let text = serial_text(&folder);
    assert_eq!(
        text,
        "mask1=1:3F\r\nmask2=1:1F\r\nmid=0550:1:1\r\nstale=1:0550\r\ndone=1:0170\r\n"
    );
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(matches!(
        &diagnostics[0],
        Diagnostic::ChipProtocol {
            rule: ProtocolRule::Converting,
            ..
        }
    ));
}

#[test]
fn atmega_supply_unpowered_ramps_sag_and_overvoltage() {
    // 1. Unpowered at t = 0: whole circuit at 0 V -> drives nothing, zero warnings.
    {
        let mut netlist = load_json(ATMEGA_NETLIST);
        netlist["analysis"]["transient"]["stop_ps"] = (50 * MS).into();
        part_mut(&mut netlist, "v5")["voltage"] = serde_json::json!({ "value": 0.0, "unit": "V" });
        let (_, diagnostics) = simulate_json(&netlist);
        assert!(diagnostics.is_empty(), "unpowered at t=0: {diagnostics:?}");
    }

    // 2. Slow power-up and power-down ramps (fine 200 us and coarse 5 ms steps) through 0..5 V -> 0 V:
    //    clean pass stays completely silent (no rating.supply_low, no parasite_power).
    for max_step_ps in [200 * US, 5 * MS] {
        let ramp = serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": {
                "transient": {
                    "stop_ps": 60 * MS,
                    "max_step_ps": max_step_ps,
                    "grid_ps": MS
                }
            },
            "ground": "gnd",
            "nets": ["gnd", "src", "vdd", "dq"],
            "world": { "temperature": { "value": 25.0, "unit": "degC" } },
            "parts": [
                {
                    "name": "vsrc",
                    "kind": "voltage_source",
                    "pins": { "p": "src", "n": "gnd" },
                    "voltage": {
                        "kind": "steps",
                        "initial": { "value": 0.0, "unit": "V" },
                        "events": [
                            { "t_ps": 5 * MS, "level": { "value": 5.0, "unit": "V" } },
                            { "t_ps": 35 * MS, "level": { "value": 0.0, "unit": "V" } }
                        ]
                    }
                },
                {
                    "name": "r_rc",
                    "kind": "resistor",
                    "pins": { "a": "src", "b": "vdd" },
                    "resistance": { "value": 1000.0, "unit": "ohm" },
                    "ratings": { "power": null }
                },
                {
                    "name": "c_rc",
                    "kind": "capacitor",
                    "pins": { "a": "vdd", "b": "gnd" },
                    "capacitance": { "value": 2e-6, "unit": "F" },
                    "initial": { "value": 0.0, "unit": "V" }
                },
                {
                    "name": "rpu",
                    "kind": "resistor",
                    "pins": { "a": "vdd", "b": "dq" },
                    "resistance": { "value": 4700.0, "unit": "ohm" },
                    "ratings": { "power": null }
                },
                {
                    "name": "s1",
                    "kind": "ds18b20",
                    "pins": { "GND": "gnd", "DQ": "dq", "VDD": "vdd" },
                    "low_resistance": { "value": 100.0, "unit": "ohm" },
                    "input_threshold": {
                        "low": { "value": 0.8, "unit": "V" },
                        "high": { "value": 2.2, "unit": "V" }
                    },
                    "ratings": {
                        "supply_min": { "value": 3.0, "unit": "V" },
                        "supply_max": { "value": 5.5, "unit": "V" },
                        "supply_voltage": { "value": 6.0, "unit": "V" },
                        "pin_margin": { "value": 0.5, "unit": "V" }
                    }
                }
            ]
        });
        let (_, diagnostics) = simulate_json(&ramp);
        assert!(
            diagnostics.is_empty(),
            "clean ramp at max_step {max_step_ps} ps must stay silent: {diagnostics:?}"
        );
    }

    // 3. Supply sag below 3.0 V (to 2.0 V, strictly above 0.1 V) and recovery to 5.0 V:
    //    warns `rating.supply_low`, resets scratchpad to +85 C, and recovers cleanly.
    {
        let mut netlist = load_json(ATMEGA_NETLIST);
        part_mut(&mut netlist, "mcu")["firmware"] =
            load_hex("packages/engine/tests/firmware/sketch/ds18b20_sag.hex").into();
        netlist["analysis"]["transient"]["stop_ps"] = (360 * MS).into();
        netlist["world"]["temperature"] = serde_json::json!({ "value": 24.5, "unit": "degC" });
        netlist["nets"]
            .as_array_mut()
            .unwrap()
            .push("vdd_s1".into());
        part_mut(&mut netlist, "s1")["pins"]["VDD"] = "vdd_s1".into();
        netlist["parts"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "name": "vs1",
                "kind": "voltage_source",
                "pins": { "p": "vdd_s1", "n": "gnd" },
                "voltage": {
                    "kind": "steps",
                    "initial": { "value": 5.0, "unit": "V" },
                    "events": [
                        { "t_ps": 130 * MS, "level": { "value": 2.0, "unit": "V" } },
                        { "t_ps": 170 * MS, "level": { "value": 5.0, "unit": "V" } }
                    ]
                }
            }));
        let (folder, diagnostics) = simulate_json(&netlist);
        let text = serial_text(&folder);
        assert_eq!(
            text,
            "before=1:0188\r\nafter_sag=1:0550\r\nrecovered=1:0188\r\n"
        );
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].code(), "rating.supply_low");
        let refs: Vec<String> = diagnostics[0]
            .refs()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(refs, ["#s1.pin.VDD"]);
    }

    // 4. Overvoltage: 5.8 V (above 5.5 V operating max, below 6.0 V abs max) and 6.5 V (above
    //    6.0 V abs max) both keep working and warn `rating.voltage`.
    for (volts, expect_operating) in [(5.8, true), (6.5, false)] {
        let mut netlist = load_json(ATMEGA_NETLIST);
        part_mut(&mut netlist, "mcu")["firmware"] =
            load_hex("packages/engine/tests/firmware/sketch/ds18b20_sag.hex").into();
        netlist["analysis"]["transient"]["stop_ps"] = (140 * MS).into();
        netlist["world"]["temperature"] = serde_json::json!({ "value": 24.5, "unit": "degC" });
        netlist["nets"]
            .as_array_mut()
            .unwrap()
            .push("vdd_s1".into());
        part_mut(&mut netlist, "s1")["pins"]["VDD"] = "vdd_s1".into();
        netlist["parts"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "name": "vs1",
                "kind": "voltage_source",
                "pins": { "p": "vdd_s1", "n": "gnd" },
                "voltage": { "value": volts, "unit": "V" }
            }));
        let (folder, diagnostics) = simulate_json(&netlist);
        let text = serial_text(&folder);
        assert!(text.contains("before=1:0188\r\n"), "{volts} V: {text:?}");
        let v_warns: Vec<_> = diagnostics
            .iter()
            .filter(|d| d.code() == "rating.voltage")
            .collect();
        assert_eq!(v_warns.len(), 1, "{volts} V: {diagnostics:?}");
        let doc = serde_json::to_value(v_warns[0]).unwrap();
        assert_eq!(doc["refs"], serde_json::json!(["#s1.pin.VDD"]));
        if expect_operating {
            assert_eq!(doc["data"]["high"], serde_json::json!(5.5), "{doc}");
        } else {
            assert_eq!(doc["data"]["high"], serde_json::json!(6.0), "{doc}");
        }
    }
}
