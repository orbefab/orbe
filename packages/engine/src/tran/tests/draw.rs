//! An ESP32-S3 whose part names its `draw` takes from its supply the current of the datasheet row
//! it stands in, as the catalog chip `parts/esp32s3-qfn56` cites them: the stock light-sleep app
//! draws the light-sleep row while it sleeps, its CPU rows while it runs, and the Wi-Fi rows
//! while its radio receives and sends. Behind a supply that limits at 50 mA, the stock station
//! sags at 240 MHz and browns out where its radio first receives.

use jsonc_parser::{ParseOptions, parse_to_serde_value};
use serde_json::Value;

use super::active::{run_active, volts};
use super::radio::{NETWORK, stock_wifi_with};
use crate::name::{Name, Quantity, Ref};
use crate::trace::Trace;

const MS: u64 = 1_000_000_000;
/// The supply the sheet measures each current at, Section 5.6.1.
const DRAW_AT: f64 = 3.3;
/// The ESP-IDF brown-out level the chip stops at.
const BROWN_OUT: f64 = 2.44;

/// The catalog chip's `draw`, its `source` keys dropped as the scene drops them.
fn draw() -> Value {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("parts/esp32s3-qfn56/part.jsonc")).unwrap();
    let mut part = parse_to_serde_value(&text, &ParseOptions::default()).unwrap();
    strip(&mut part);
    part["model"]["draw"].take()
}

fn strip(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.remove("source");
            map.values_mut().for_each(strip);
        }
        Value::Array(items) => items.iter_mut().for_each(strip),
        _ => {}
    }
}

/// Each row of `draw` by its path, such as `cpu.mhz_240.idle`, and its current at 3.3 V.
fn rows(draw: &Value) -> Vec<(String, f64)> {
    let mut rows = Vec::new();
    let mut walk = vec![(String::new(), draw)];
    while let Some((path, value)) = walk.pop() {
        if let Some(amps) = value.get("value") {
            rows.push((path, amps.as_f64().unwrap()));
            continue;
        }
        for (key, value) in value.as_object().unwrap() {
            let path = if path.is_empty() {
                key.clone()
            } else {
                format!("{path}.{key}")
            };
            walk.push((path, value));
        }
    }
    rows
}

fn amps(rows: &[(String, f64)], path: &str) -> f64 {
    rows.iter().find(|(name, _)| name == path).unwrap().1
}

/// The chip fed through a 10 mOhm shunt `rs` from `vdd` to its own net `chip`, with `draw`.
fn shunted(netlist: &mut Value, draw: &Value) {
    netlist["nets"].as_array_mut().unwrap().push("chip".into());
    netlist["parts"][1]["pins"]["VCC"] = "chip".into();
    netlist["parts"][1]["draw"] = draw.clone();
    netlist["parts"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "rs", "kind": "resistor", "pins": { "a": "vdd", "b": "chip" },
            "resistance": { "value": 0.01, "unit": "ohm" }, "ratings": { "power": null }
        }));
}

/// Each accepted step's time, and the row of `rows` the chip's current through `rs` there is,
/// at the voltage on its `VCC`.
fn steps(trace: &Trace, rows: &[(String, f64)]) -> Vec<(u64, String)> {
    let shunt = Ref::Quantity(Name::new("rs").unwrap(), Quantity::I);
    let column = trace.columns().iter().position(|c| *c == shunt).unwrap();
    let chip = volts(trace, "chip");
    trace
        .column(column)
        .iter()
        .zip(chip)
        .map(|(&current, (at, volts))| {
            let (row, _) = rows
                .iter()
                .find(|(_, amps)| {
                    let want = amps * volts / DRAW_AT;
                    (current - want).abs() <= 1e-6 * want
                })
                .unwrap_or_else(|| panic!("{current} A at {volts} V at {at} ps is no row"));
            (at, row.clone())
        })
        .collect()
}

/// How long the steps stand in `row`, each step from its time to the next one's.
fn time_in(steps: &[(u64, String)], row: &str) -> u64 {
    steps
        .windows(2)
        .filter(|pair| pair[1].1 == row)
        .map(|pair| pair[1].0 - pair[0].0)
        .sum()
}

/// The stock light-sleep app sleeps 50, 150 and 300 ms on a timer, then starts Wi-Fi and scans.
/// Every step's current is one row of the part's `draw`. The app stands in light sleep for the
/// 500 ms it asked for less the wake-up time ESP-IDF takes off each sleep, at 240 MHz in between,
/// and in the Wi-Fi rows once it scans.
#[test]
fn the_stock_light_sleep_app_draws_the_row_it_stands_in() {
    let draw = draw();
    let rows = rows(&draw);
    let netlist = stock_wifi_with("esp32s3-stock-lightsleep", NETWORK, 1_500, |netlist| {
        shunted(netlist, &draw);
    });
    let (trace, diagnostics) = run_active(&netlist, Vec::new());
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let steps = steps(&trace, &rows);
    let asleep = time_in(&steps, "light_sleep");
    assert!(
        (480 * MS..=500 * MS).contains(&asleep),
        "{asleep} ps in light sleep"
    );
    for row in [
        "cpu.mhz_240.idle",
        "cpu.mhz_240.one_core",
        "wifi_rx",
        "wifi_tx.dsss",
    ] {
        assert!(time_in(&steps, row) > 0, "never in {row}");
    }
    assert_eq!(amps(&rows, "light_sleep"), 240e-6);
    assert_eq!(amps(&rows, "wifi_tx.dsss"), 0.34);
}

/// A 3.3 V regulator that limits at 50 mA. The sheet's busiest CPU row, 66.2 mA at 240 MHz, sags
/// it to about 2.5 V, over the 2.44 V brown-out, and its receive row, 88 mA, to about 1.9 V,
/// under it. So the chip browns out at the step its radio first receives, and the run ends when
/// the supply comes back.
#[test]
fn a_supply_limited_to_50_ma_browns_out_where_the_radio_first_receives() {
    let draw = draw();
    let rows = rows(&draw);
    let netlist = stock_wifi_with("esp32s3-stock-station", NETWORK, 100, |netlist| {
        shunted(netlist, &draw);
    });
    let (trace, _) = run_active(&netlist, Vec::new());
    let steps = steps(&trace, &rows);
    // A step's row is what the chip drew up to it, so the radio starts receiving at the step
    // before the first one in a Wi-Fi row.
    let first = steps
        .iter()
        .position(|(_, row)| row.starts_with("wifi"))
        .expect("the radio receives");
    assert_eq!(steps[first].1, "wifi_rx");
    assert!(
        steps[..first].iter().all(|(_, row)| row.starts_with("cpu")),
        "{steps:?}"
    );
    let receives = steps[first - 1].0;

    let netlist = stock_wifi_with("esp32s3-stock-station", NETWORK, 100, |netlist| {
        netlist["nets"].as_array_mut().unwrap().push("v5".into());
        netlist["parts"][0]["pins"]["p"] = "v5".into();
        netlist["parts"][0]["voltage"]["value"] = 5.0.into();
        netlist["parts"][1]["draw"] = draw.clone();
        netlist["parts"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "name": "reg", "kind": "linear_regulator",
                "pins": { "in": "v5", "out": "vdd", "gnd": "gnd" },
                "output_voltage": { "value": 3.3, "unit": "V" },
                "line_regulation": { "value": 0.00165, "unit": "1" },
                "output_resistance": { "value": 0.6060606060606061, "unit": "ohm" },
                "dropout_voltage": { "value": 0.001, "unit": "V" },
                "dropout_resistance": { "value": 2.5, "unit": "ohm" },
                "current_limit": { "value": 0.05, "unit": "A" },
                "quiescent_current": { "value": 1e-6, "unit": "A" },
                "ground_current_ratio": { "value": 0.0, "unit": "1" },
                "ratings": { "current": null, "power": null }
            }));
    });
    let (trace, diagnostics) = run_active(&netlist, Vec::new());
    let vdd = volts(&trace, "vdd");
    let (browns, _) = *vdd
        .iter()
        .find(|&&(_, volts)| volts <= BROWN_OUT)
        .expect("a brown-out");
    assert!(
        browns > receives && browns - receives <= 1_000,
        "browns out at {browns} ps, receives from {receives} ps"
    );
    let lowest = vdd
        .iter()
        .take_while(|&&(at, _)| at <= receives)
        .map(|&(_, volts)| volts)
        .fold(f64::INFINITY, f64::min);
    assert!(
        (BROWN_OUT..2.55).contains(&lowest),
        "{lowest} V before the radio"
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code()).collect();
    assert_eq!(codes.last(), Some(&"chip.power_on_restart"), "{codes:?}");
}
