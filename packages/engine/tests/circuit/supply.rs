//! The USB supply cut, a brown-out and a load step on the 3V3 header of the Arduino Nano and the
//! ESP32-S3-DevKitC-1, each running its button Block's firmware. The boards' grounded rail
//! capacitors carry the header through each. Every read is held to a run of the same netlist
//! with no step over 100 ns.

use std::fs;
use std::path::PathBuf;

use orbe_engine::blob::Blobs;
use orbe_engine::netlist;
use orbe_model::Time;
use serde_json::{Value, json};

/// A ten-thousandth of the header's 3.3 V: a tenth of the bar a reading is held to against a
/// run with no step over 100 ns, 0.1% of the column's span.
const WITHIN: f64 = 3.3e-4;

#[derive(Clone, Copy)]
enum Board {
    Nano,
    DevKitC,
}

impl Board {
    fn netlist(self) -> Value {
        let name = match self {
            Board::Nano => "nano",
            Board::DevKitC => "devkitc",
        };
        let path = repo(&format!("packages/engine/tests/circuit/supply/{name}.json"));
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    /// The header's 3V3 net.
    fn header(self) -> &'static str {
        match self {
            Board::Nano => "nano__3V3",
            Board::DevKitC => "board__3V3",
        }
    }

    /// The Nano's sketch is in its netlist. The DevKitC-1 boots the ESP32-S3's ROM and reads
    /// the Block's flash image.
    fn blobs(self) -> Blobs {
        let mut blobs = Blobs::new();
        if let Board::DevKitC = self {
            for file in [
                "parts/esp32s3-qfn56/esp32s3_rev0_rom.elf",
                "blocks/devkitc-button-led/build/button.ino.bin",
                "blocks/devkitc-button-led/build/button.ino.partitions.bin",
            ] {
                blobs.add(fs::read(repo(file)).unwrap().into());
            }
        }
        blobs
    }
}

fn repo(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

fn volts(value: f64) -> Value {
    json!({ "value": value, "unit": "V" })
}

const MS: u64 = 1_000_000_000;

fn stop(netlist: &mut Value, stop_ms: u64, grid_ps: u64) {
    netlist["analysis"]["transient"] = json!({
        "grid_ps": grid_ps,
        "max_step_ps": 10 * MS,
        "stop_ps": stop_ms * MS,
    });
}

fn usb(netlist: &mut Value) -> &mut Value {
    let parts = netlist["parts"].as_array_mut().unwrap();
    parts.iter_mut().find(|p| p["name"] == "usb__host").unwrap()
}

/// The USB supply drops from 5 V to 0 V at 80 ms.
fn cut(board: Board) -> Value {
    let mut netlist = board.netlist();
    usb(&mut netlist)["voltage"] = json!({
        "kind": "step", "initial": volts(5.0), "final": volts(0.0), "at_ps": 80 * MS,
    });
    stop(&mut netlist, 120, 10_000_000);
    netlist
}

/// The USB supply falls 30 mV each millisecond from 21 ms to 120 ms, from 5 V to 2 V.
fn brownout(board: Board) -> Value {
    let mut netlist = board.netlist();
    let events: Vec<Value> = (1..=100)
        .map(|i| json!({ "t_ps": (20 + i) * MS, "level": volts(5.0 - 0.03 * i as f64) }))
        .collect();
    usb(&mut netlist)["voltage"] =
        json!({ "kind": "steps", "initial": volts(5.0), "events": events });
    stop(&mut netlist, 140, 100_000_000);
    netlist
}

/// 10 ohm from the header to ground, switched in at 5 ms.
fn load_step(board: Board) -> Value {
    let mut netlist = board.netlist();
    let ground = netlist["ground"].clone();
    netlist["nets"]
        .as_array_mut()
        .unwrap()
        .push(json!("load_mid"));
    let parts = netlist["parts"].as_array_mut().unwrap();
    parts.push(json!({
        "name": "load_r", "kind": "resistor", "pins": { "a": board.header(), "b": "load_mid" },
        "resistance": { "value": 10.0, "unit": "ohm" }, "ratings": { "power": null },
    }));
    parts.push(json!({
        "name": "load_sw", "kind": "switch", "pins": { "a": "load_mid", "b": ground },
        "on_resistance": { "value": 0.1, "unit": "ohm" },
        "off_resistance": { "value": 1e9, "unit": "ohm" },
        "initial": "open", "events": [{ "t_ps": 5 * MS, "state": "closed" }], "bounce": null,
    }));
    stop(&mut netlist, 15, 10_000_000);
    netlist
}

/// Runs `netlist` on `board` and holds the header to `reads`, each a time in microseconds and
/// its volts, and the lowest the header's envelope reads over the run to `lowest`.
fn holds(board: Board, netlist: &Value, reads: &[(u64, f64)], lowest: f64) {
    let stop_ps = netlist["analysis"]["transient"]["stop_ps"].as_u64();
    let bytes = serde_json::to_vec(netlist).unwrap();
    let netlist = netlist::parse_with(&bytes, &board.blobs()).unwrap();
    let results = orbe_engine::simulate(&netlist);
    let trace = results.trace().expect("a transient trace");
    let end = trace.end().map(Time::as_ps);
    assert_eq!(end, stop_ps, "{:?}", results.diagnostics());
    let header = format!("#net.{}", board.header()).parse().unwrap();
    let index = trace.columns().iter().position(|r| *r == header).unwrap();
    let column = trace.column(index);
    for &(us, volts) in reads {
        let at = trace
            .time()
            .binary_search(&Time::from_ps(us * 1_000_000))
            .unwrap();
        let read = column[at];
        assert!(
            (read - volts).abs() <= WITHIN,
            "{us} us reads {read} V, not {volts} V"
        );
    }
    let low = trace
        .min_column(index)
        .iter()
        .copied()
        .fold(f64::INFINITY, f64::min);
    assert!(
        (low - lowest).abs() <= WITHIN,
        "the header falls to {low} V, not {lowest} V"
    );
}

#[test]
fn a_cut_nano_holds_its_header_at_2_85_v_for_10_us_and_drains_it_in_a_millisecond() {
    let reads = [
        (79_990, 3.295_207),
        (80_010, 2.849_132),
        (80_100, 0.769_451),
        (81_000, 0.000_002),
        (90_000, 0.0),
        (120_000, 0.0),
    ];
    holds(Board::Nano, &cut(Board::Nano), &reads, 0.0);
}

#[test]
fn a_cut_devkitc_holds_its_header_at_3_29_v_and_drains_it_to_1_9_v_in_40_ms() {
    let reads = [
        (79_990, 3.299_932),
        (80_010, 3.291_567),
        (80_100, 3.217_205),
        (81_000, 2.566_963),
        (90_000, 2.304_855),
        (120_000, 1.899_110),
    ];
    holds(Board::DevKitC, &cut(Board::DevKitC), &reads, 1.899_110);
}

#[test]
fn a_browning_out_nano_follows_its_supply_down() {
    let reads = [
        (20_000, 3.295_207),
        (50_000, 3.203_428),
        (80_000, 2.301_508),
        (100_000, 1.720_948),
        (120_000, 1.131_412),
        (140_000, 1.102_028),
    ];
    holds(Board::Nano, &brownout(Board::Nano), &reads, 1.102_028);
}

#[test]
fn a_browning_out_devkitc_holds_3_3_v_until_its_regulator_drops_out() {
    let reads = [
        (20_000, 3.299_932),
        (50_000, 3.299_921),
        (80_000, 3.211_690),
        (100_000, 2.615_540),
        (120_000, 2.227_335),
        (140_000, 1.998_304),
    ];
    holds(Board::DevKitC, &brownout(Board::DevKitC), &reads, 1.998_304);
}

#[test]
fn a_load_step_pulls_the_nano_s_header_down_to_its_serial_chip_s_limit() {
    let reads = [
        (4_990, 3.295_207),
        (5_010, 0.349_576),
        (5_100, 0.349_451),
        (15_000, 0.349_451),
    ];
    holds(Board::Nano, &load_step(Board::Nano), &reads, 0.349_451);
}

#[test]
fn a_load_step_moves_the_devkitc_s_header_by_a_millivolt() {
    let reads = [
        (4_990, 3.299_937),
        (5_010, 3.299_120),
        (5_100, 3.299_037),
        (15_000, 3.299_116),
    ];
    holds(
        Board::DevKitC,
        &load_step(Board::DevKitC),
        &reads,
        3.299_037,
    );
}
