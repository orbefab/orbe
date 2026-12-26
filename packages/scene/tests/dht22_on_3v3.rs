//! A DHT22 on the ESP32-S3-DevKitC-1's 3V3 pin, wired as a maker wires it. The regulator holds
//! that pin a little under 3.3 V, the least supply the sensor's sheet guarantees. The sensor
//! starts there, answers a read with the scene's temperature and humidity, and its supply does not
//! warn.

use crate::common;

use std::fs;

use orbe_engine::Session;
use orbe_engine::name::Ref;
use orbe_model::Time;
use orbe_scene::Files;
use serde_json::Value;

const US: u64 = 1_000_000;
const MS: u64 = 1_000 * US;

/// Pulls the data line low from 2.1 s for 1 ms, the start a sketch's library sends.
const START: &str = r#"{
  "format": 1,
  "pins": { "a": [1], "b": [2] },
  "model": {
    "kind": "switch",
    "pins": { "a": "a", "b": "b" },
    "on_resistance": { "value": 10.0, "unit": "ohm", "source": "user" },
    "off_resistance": { "value": 1e9, "unit": "ohm", "source": "user" },
    "initial": "open",
    "events": [
      { "t_ps": 2100000000000, "state": "closed" },
      { "t_ps": 2101000000000, "state": "open" }
    ],
    "bounce": null
  }
}
"#;

const SCENE: &str = r#"{
  "format": 4,
  "parts": {
    "board": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
    "usb": { "type": "usb-cable-micro-b" },
    "dht": { "type": "dht22" },
    "start": { "type": "./start" }
  },
  "wires": [
    ["board.3V3", "dht.VDD"], ["board.GND", "dht.GND"], ["board.GPIO4", "dht.DATA"],
    ["dht.DATA", "start.a"], ["board.GND", "start.b"]
  ],
  "ground": "board.GND",
  "world": { "temperature": 23.4, "humidity": 61.7 },
  "layout": { "board": { "at": [0, 0, 0] }, "usb": { "mate": "board.j2" } }
}"#;

#[test]
fn a_dht22_on_the_devkitc_3v3_pin_reads_with_no_warning() {
    let project = common::project("esp32s3-devkitc");
    let dir = project.path();
    fs::create_dir_all(dir.join("start")).unwrap();
    fs::write(dir.join("start").join("part.jsonc"), START).unwrap();
    fs::write(dir.join("scene.jsonc"), SCENE).unwrap();
    let netlist = orbe_scene::read(&Files::disk(), &dir.join("scene.jsonc"))
        .unwrap_or_else(|found| panic!("{found:#?}"));
    let mut session = Session::open_json(netlist.json.as_bytes(), &netlist.blobs).unwrap();
    let read: Value = serde_json::from_str(&netlist.json).unwrap();
    let parts = read["parts"].as_array().unwrap();
    let sensor = parts.iter().find(|part| part["kind"] == "dht22").unwrap();
    let [supply, data] = ["VCC", "DATA"].map(|pin| -> Ref {
        let net = sensor["pins"][pin].as_str().unwrap();
        format!("#net.{net}").parse().unwrap()
    });

    // The start ends at 2.101 s. The sensor takes the line 30 us later and answers for 5 ms: one
    // high of 80 us, then one for each of 40 bits, 26 us for a 0 and 70 us for a 1.
    let end = 2_101 * MS;
    session.advance_to(Time::from_ps(end));
    let rail = session.probe().unwrap().get(&supply).unwrap().get();
    assert!((3.28..3.3).contains(&rail), "the rail is at {rail} V");
    let mut highs = Vec::new();
    let mut since = None;
    for us in (0..6_000).step_by(4) {
        session.advance_to(Time::from_ps(end + us * US));
        let high = session.probe().unwrap().get(&data).unwrap().get() > 0.5 * rail;
        match (high, since) {
            (true, None) => since = Some(us),
            (false, Some(from)) => {
                highs.push(us - from);
                since = None;
            }
            _ => {}
        }
    }
    assert_eq!(
        highs.len(),
        42,
        "the wait, the answer and 40 bits: {highs:?}"
    );
    let sent = (highs[2..].iter()).fold(0u64, |bits, &us| bits << 1 | u64::from(us > 48));
    assert_eq!((sent >> 24, sent >> 8 & 0xffff), (617, 234), "{highs:?}");
    // The board's card accepts the one warning about its own RGB LED on 3.3 V.
    let warned: Vec<String> = (session.diagnostics().iter())
        .flat_map(|found| found.refs())
        .map(|part| part.to_string())
        .collect();
    assert_eq!(warned, ["#board__led.pin.VCC"]);
}
