//! Two MPU-6050s on the 5 V ATmega328P's I2C scan (`i2c_scan.hex`), with the 4.7 kohm pull-ups
//! moved to a 3.3 V rail and the sensors on a rail of their own. `AD0` low answers at 0x68 and
//! `AD0` high at 0x69 (PS-MPU-6000A-00 Rev 3.4 §9.2). With the sensors' rail at 0 V neither
//! answers, and the only warnings are their bus pins held above `VDD + 0.5 V` (§6.9).

use std::collections::BTreeMap;

use crate::runs::common::repo;

/// One `mpu6050` on the scan's bus, with `AD0` on `ad0` and both supplies on `vmpu`.
fn mpu(name: &str, ad0: &str) -> serde_json::Value {
    let ratio = |value: f64| serde_json::json!({ "value": value, "unit": "1" });
    let volt = |value: f64| serde_json::json!({ "value": value, "unit": "V" });
    serde_json::json!({
        "name": name,
        "kind": "mpu6050",
        "pins": { "VDD": "vmpu", "VLOGIC": "vmpu", "GND": "gnd", "SCL": "pc5", "SDA": "pc4", "AD0": ad0 },
        "low_resistance": { "value": 133.0, "unit": "ohm" },
        "input_threshold": { "low": ratio(0.3), "high": ratio(0.7) },
        "ratings": {
            "supply_voltage": volt(6.0),
            "pin_margin": volt(0.5),
            "supply_min": volt(2.375),
            "io_supply_min": volt(1.71),
            "supply_max": volt(3.46)
        }
    })
}

fn scan(sensor_v: f64) -> (String, serde_json::Value) {
    let path = repo("packages/engine/tests/circuits/atmega-i2c-scan/netlist.json");
    let mut net: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let nets = net["nets"].as_array_mut().unwrap();
    nets.push("v33".into());
    nets.push("vmpu".into());
    net["world"] = serde_json::json!({ "temperature": { "value": 25.0, "unit": "degC" } });
    let parts = net["parts"].as_array_mut().unwrap();
    for part in parts.iter_mut() {
        if part["name"] == "rsda" || part["name"] == "rscl" {
            part["pins"]["a"] = "v33".into();
        }
    }
    parts.push(serde_json::json!({
        "name": "v2",
        "kind": "voltage_source",
        "pins": { "p": "v33", "n": "gnd" },
        "voltage": { "value": 3.3, "unit": "V" }
    }));
    parts.push(serde_json::json!({
        "name": "v3",
        "kind": "voltage_source",
        "pins": { "p": "vmpu", "n": "gnd" },
        "voltage": { "value": sensor_v, "unit": "V" }
    }));
    parts.push(mpu("low", "gnd"));
    parts.push(mpu("high", "vmpu"));
    let bytes = serde_json::to_vec(&net).unwrap();
    let parsed = orbe_engine::netlist::parse(&bytes).unwrap();
    let results = orbe_engine::simulate(&parsed);
    let diagnostics = serde_json::to_value(results.diagnostics()).unwrap();
    let folder = orbe_engine::run_folder::render(
        &bytes,
        Some(&parsed),
        &results,
        orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
    );
    let mut text = BTreeMap::<String, String>::new();
    let csv = std::str::from_utf8(folder.file("traces/serial.csv").unwrap()).unwrap();
    for line in csv.lines().skip(1) {
        let cell: Vec<&str> = line.split(',').collect();
        let byte: u8 = cell[3].parse().unwrap();
        text.entry(cell[1].to_string())
            .or_default()
            .push(char::from(byte));
    }
    (text.remove("u1").unwrap_or_default(), diagnostics)
}

#[test]
fn ad0_low_answers_at_0x68_and_ad0_high_at_0x69() {
    let (text, diagnostics) = scan(3.3);
    assert_eq!(diagnostics, serde_json::json!([]));
    assert_eq!(text, "found 0x68\r\nfound 0x69\r\n");
}

#[test]
fn an_unpowered_mpu6050_answers_nothing_and_warns_only_of_its_bus_pins() {
    let (text, diagnostics) = scan(0.0);
    assert_eq!(text, "no devices\r\n");
    let mut warned: Vec<String> = diagnostics
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let code = d["code"].as_str().unwrap();
            format!("{code} {}", d["refs"][0].as_str().unwrap())
        })
        .collect();
    warned.sort();
    assert_eq!(
        warned,
        [
            "rating.voltage #high.pin.SCL",
            "rating.voltage #high.pin.SDA",
            "rating.voltage #low.pin.SCL",
            "rating.voltage #low.pin.SDA",
        ]
    );
}
