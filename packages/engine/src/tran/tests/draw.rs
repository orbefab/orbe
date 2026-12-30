//! An ESP32-S3 whose part names its `draw` takes from its supply the current of the datasheet row
//! it stands in, as the catalog chip `parts/esp32s3-qfn56` cites them: the stock light-sleep app
//! draws the light-sleep row while it sleeps, its CPU rows while it runs, and the Wi-Fi rows
//! while its radio receives and sends, and ramps between rows. Behind a supply that limits at
//! 50 mA, the stock station sags at 240 MHz and browns out where its radio first receives.

use jsonc_parser::{ParseOptions, parse_to_serde_value};
use serde_json::Value;

use super::active::{run_active, volts};
use super::radio::{NETWORK, stock_wifi_with};
use crate::mcu::espressif::DRAW_RAMP_PS;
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
/// at the voltage on its `VCC`. A step inside a ramp from one row to the next is no row. A run
/// of such steps ends within a ramp of the row step before it, one more for each turn in it,
/// and its current lies between the lowest row's and the highest's.
fn steps(trace: &Trace, rows: &[(String, f64)]) -> Vec<(u64, Option<String>)> {
    let shunt = Ref::Quantity(Name::new("rs").unwrap(), Quantity::I);
    let column = trace.columns().iter().position(|c| *c == shunt).unwrap();
    let chip = volts(trace, "chip");
    let read: Vec<(u64, f64, f64)> = trace
        .column(column)
        .iter()
        .zip(chip)
        .map(|(&current, (at, volts))| (at, current, volts))
        .collect();
    let row_of = |current: f64, volts: f64| {
        rows.iter()
            .find(|(_, amps)| {
                let want = amps * volts / DRAW_AT;
                (current - want).abs() <= 1e-6 * want
            })
            .map(|(row, _)| row.clone())
    };
    // Every conductance a ramp passes lies between the lowest row's and the highest's.
    let (low, high) = rows
        .iter()
        .map(|(_, amps)| amps / DRAW_AT)
        .fold((f64::INFINITY, 0.0f64), |(low, high), g| {
            (low.min(g), high.max(g))
        });
    let steps: Vec<(u64, Option<String>)> = read
        .iter()
        .map(|&(at, current, volts)| (at, row_of(current, volts)))
        .collect();
    let mut k = 0;
    while k < steps.len() {
        if steps[k].1.is_some() {
            k += 1;
            continue;
        }
        let end = (k..steps.len())
            .find(|&j| steps[j].1.is_some())
            .unwrap_or(steps.len());
        assert!(k > 0, "the run starts in a row");
        let from = steps[k - 1].0;
        // A ramp moves one way, so each turn inside the run is a further change.
        let g: Vec<f64> = read[k - 1..end].iter().map(|r| r.1 / r.2).collect();
        let turns = g
            .windows(3)
            .filter(|w| (w[1] - w[0]) * (w[2] - w[1]) < 0.0)
            .count() as u64;
        for &(at, current, volts) in &read[k..end] {
            let span = at - from;
            assert!(
                span < (turns + 1) * DRAW_RAMP_PS,
                "{current} A at {at} ps, {span} ps into a ramp with {turns} turns"
            );
            let g = current / volts;
            assert!(
                (low - 1e-6 * high..=high * (1.0 + 1e-6)).contains(&g),
                "{current} A at {volts} V at {at} ps is outside every row"
            );
        }
        k = end;
    }
    steps
}

/// How long the steps stand in `row`, each step from its time to the next one's.
fn time_in(steps: &[(u64, Option<String>)], row: &str) -> u64 {
    steps
        .windows(2)
        .filter(|pair| pair[1].1.as_deref() == Some(row))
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
/// under it. So the chip browns out inside the ramp to its receive row, where the radio first
/// receives, starts again when the supply comes back, and browns out there again.
#[test]
fn a_supply_limited_to_50_ma_browns_out_where_the_radio_first_receives() {
    let draw = draw();
    let rows = rows(&draw);
    let netlist = stock_wifi_with("esp32s3-stock-station", NETWORK, 100, |netlist| {
        shunted(netlist, &draw);
    });
    let (trace, _) = run_active(&netlist, Vec::new());
    let steps = steps(&trace, &rows);
    // The draw ramps from the CPU row it stood in to the receive row from the last step in that
    // CPU row, where the radio starts to receive.
    let wifi = |row: &Option<String>| row.as_deref().is_some_and(|row| row.starts_with("wifi"));
    let first = steps
        .iter()
        .position(|(_, row)| wifi(row))
        .expect("the radio receives");
    assert_eq!(steps[first].1.as_deref(), Some("wifi_rx"));
    assert!(
        steps[..first]
            .iter()
            .all(|(_, row)| row.as_deref().is_none_or(|row| row.starts_with("cpu"))),
        "{steps:?}"
    );
    let ramp = steps[..first]
        .iter()
        .rposition(|(_, row)| row.is_some())
        .expect("a CPU row first");
    let receives = steps[ramp].0;

    let netlist = stock_wifi_with("esp32s3-stock-station", NETWORK, 100, |netlist| {
        netlist["nets"].as_array_mut().unwrap().push("v5".into());
        netlist["parts"][0]["pins"]["p"] = "v5".into();
        netlist["parts"][0]["voltage"]["value"] = 5.0.into();
        netlist["parts"][1]["draw"] = draw.clone();
        netlist["parts"][1]["ratings"] = serde_json::json!({
            "pin_current": { "value": 0.04, "unit": "A", "characterized": true },
            "supply_current": { "value": 1.5, "unit": "A" },
            "rail_margin": { "value": 0.3, "unit": "V" },
            "supply_voltage": { "value": 3.6, "unit": "V" },
            "supply_min": { "value": 3.0, "unit": "V" }
        });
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
        browns > receives && browns - receives < DRAW_RAMP_PS,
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
    let falls = vdd
        .windows(2)
        .filter(|pair| pair[0].1 > BROWN_OUT && pair[1].1 <= BROWN_OUT)
        .count();
    assert!(falls > 1, "browns out {falls} times");
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code()).collect();
    assert_eq!(codes, ["rating.supply_low", "regulator.current_limit"]);
}

/// The stock light-sleep app with the catalog `draw`, advanced in seeded chunks that end on the
/// step about to land, 1 ps either side of it, or a stride on, reads the batch run at every row
/// a chunk ends on and writes the same results, through each ramp into and out of light sleep.
#[test]
fn a_ramping_draw_in_chunks_reads_the_batch() {
    use super::session::{Rng, assert_same_folder, batch, finish};
    use crate::session::{BUDGET, State};
    use orbe_model::Time;

    let draw = draw();
    let netlist = stock_wifi_with("esp32s3-stock-lightsleep", NETWORK, 400, |netlist| {
        shunted(netlist, &draw);
    });
    let batch = batch(&netlist, BUDGET);
    let trace = batch.trace().unwrap();
    let mut session = super::fixtures::open(&netlist, Vec::new(), BUDGET);
    let mut rng = Rng(7);
    let mut on_rows = 0;
    while let State::Running { now, next, .. } = &session.state {
        let (now, landing) = (now.as_ps(), next.at.as_ps());
        let to = match rng.below(5) {
            0 => landing,
            1 => landing - 1,
            2 => landing + 1,
            3 => now + 1 + rng.below(10_000_000),
            _ => now + 1 + rng.below(20 * MS),
        };
        session.advance_to(Time::from_ps(to));
        let probe = session.probe().unwrap();
        let at = probe.at();
        if let Ok(k) = trace.time().binary_search(&at) {
            for (j, value) in probe.values().iter().enumerate() {
                assert_eq!(
                    value.get().to_bits(),
                    trace.column(j)[k].to_bits(),
                    "{} at {at:?}",
                    trace.columns()[j]
                );
            }
            on_rows += 1;
        }
    }
    assert!(on_rows > 0, "no chunk ended on a row");
    assert_same_folder(b"", &netlist, &finish(session), &batch);
}
