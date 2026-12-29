//! `esp32s3` parts whose supply goes off and comes back. Each return starts the chip as the first
//! power-up did, with its flash kept and all else forgotten.

use std::fs;

use orbe_model::Time;
use serde_json::{Value, json};

use crate::runs::common::repo;
use orbe_engine::blob::Blobs;
use orbe_engine::name::Ref;
use orbe_engine::{SerialCursor, Session, Status};

const MS: u64 = 1_000_000_000;
const ROM: &str = "packages/scene/rom/esp32s3_rev0_rom.elf";

pub(super) fn volt(value: f64) -> Value {
    json!({ "value": value, "unit": "V" })
}

fn ohm(value: f64) -> Value {
    json!({ "value": value, "unit": "ohm" })
}

/// 3.3 V, then each level of `supply` from its time on, in ms.
fn steps(supply: &[(u64, f64)]) -> Value {
    steps_from(3.3, supply)
}

pub(super) fn steps_from(initial: f64, levels: &[(u64, f64)]) -> Value {
    let events: Vec<Value> = (levels.iter())
        .map(|&(at, level)| json!({ "t_ps": at * MS, "level": volt(level) }))
        .collect();
    json!({ "kind": "steps", "initial": volt(initial), "events": events })
}

/// The stock sketch `sketch` on a chip whose supply takes each level of `supply` at its time, in
/// ms. GPIO4 and TX each sit on a net of its own name.
fn open(sketch: &str, supply: &[(u64, f64)]) -> Session {
    let (netlist, blobs) = circuit(sketch, supply);
    open_netlist(&netlist, &blobs)
}

pub(super) fn open_netlist(netlist: &Value, blobs: &Blobs) -> Session {
    let json = serde_json::to_vec(netlist).unwrap();
    Session::open_json(&json, blobs).unwrap_or_else(|refused| panic!("{refused:?}"))
}

/// The netlist of [`open`]'s circuit and its blobs.
pub(super) fn circuit(sketch: &str, supply: &[(u64, f64)]) -> (Value, Blobs) {
    let fixture = repo("packages/scene/tests/fixtures").join(sketch);
    let mut blobs = Blobs::new();
    let mut blob = |bytes: Vec<u8>| {
        let size = bytes.len();
        json!({ "sha256": blobs.add(bytes.into()).to_string(), "bytes": size })
    };
    let rom = blob(fs::read(repo(ROM)).unwrap());
    let mut partitions = blob(fs::read(fixture.join("partitions.bin")).unwrap());
    let mut app = blob(orbe_scratch::program(&fixture.join("app.bin")));
    partitions["offset"] = json!(0x8000);
    app["offset"] = json!(0x1_0000);
    let netlist = json!({
        "version": 1, "seed": 0,
        "analysis": { "transient": {
            "stop_ps": 60_000 * MS, "max_step_ps": 100 * MS, "grid_ps": 1000 * MS,
        } },
        "ground": "gnd", "nets": ["gnd", "vcc", "GPIO4", "TX"],
        "parts": [
            {
                "name": "v1", "kind": "voltage_source", "pins": { "p": "vcc", "n": "gnd" },
                "voltage": steps(supply),
                "ratings": { "current": null },
            },
            {
                "name": "u1", "kind": "esp32s3",
                "pins": { "VCC": "vcc", "GND": "gnd", "GPIO4": "GPIO4", "GPIO43": "TX" },
                "rom": rom, "firmware": { "flash": [partitions, app] },
                "output": {
                    "high_drop": volt(0.0), "high_resistance": ohm(17.0),
                    "low_drop": volt(0.0), "low_resistance": ohm(17.0),
                },
                "pull_up_resistance": ohm(45_000.0), "pull_down_resistance": ohm(45_000.0),
                "leakage_resistance": ohm(66e6),
                "input_threshold": {
                    "low": { "value": 0.25, "unit": "1" }, "high": { "value": 0.75, "unit": "1" },
                },
            },
        ],
        "network": {
            "ssid": "orbe", "bssid": "02:6f:72:62:65:01", "channel": 6,
            "passphrase": "orbe-password", "epoch_s": 1_773_480_360,
        },
    });
    (netlist, blobs)
}

/// Runs to `ms`, with no fault and nothing to tell.
fn run_to(session: &mut Session, ms: u64) {
    session.advance_to(Time::from_ps(ms * MS));
    assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
    assert_eq!(session.diagnostics(), []);
}

/// What the chip has printed on the port that printed last, without the first `skip` bytes.
pub(super) fn printed(session: &Session, skip: usize) -> String {
    let (bytes, _) = (session.serial_since(SerialCursor::default())).expect("no byte forgotten");
    let port = bytes.last().map(|byte| byte.usart);
    let sent = bytes.iter().filter(|byte| Some(byte.usart) == port);
    let text: Vec<u8> = sent.skip(skip).map(|byte| byte.byte).collect();
    String::from_utf8_lossy(&text).into_owned()
}

pub(super) fn volts(session: &Session, net: &str) -> f64 {
    let net: Ref = format!("#net.{net}").parse().unwrap();
    session.probe().unwrap().get(&net).unwrap().get()
}

/// `text` without the sleeps' lengths, whose last microsecond depends on when a start came.
fn without_lengths(text: &str) -> String {
    let words = text.split(' ').filter(|word| !word.starts_with("dt="));
    words.collect::<Vec<_>>().join(" ")
}

/// Cuts the supply of `sketch` at each time of `cuts` for as many ms, to `low` volts, and runs it
/// for `after` ms from each return. What it then prints is what it prints from power-up on.
fn starts_again(sketch: &str, cuts: &[(u64, u64)], low: f64, after: u64) {
    let mut fresh = open(sketch, &[]);
    run_to(&mut fresh, after);
    let want = without_lengths(&printed(&fresh, 0));
    assert!(!want.is_empty(), "{sketch} prints");
    let supply: Vec<(u64, f64)> = (cuts.iter())
        .flat_map(|&(at, off)| [(at, low), (at + off, 3.3)])
        .collect();
    let mut session = open(sketch, &supply);
    for &(at, off) in cuts {
        run_to(&mut session, at);
        let before = printed(&session, 0).len();
        run_to(&mut session, at + off);
        assert_eq!(printed(&session, before), "", "{sketch} prints while off");
        run_to(&mut session, at + off + after);
        let got = without_lengths(&printed(&session, before));
        assert_eq!(got, want, "{sketch}, {at} ms, {off} ms");
    }
}

#[test]
fn an_esp32s3_starts_again_however_long_its_supply_was_off() {
    for off in [1, 100, 10_000] {
        starts_again("esp32s3-stock-serial", &[(250, off)], 0.0, 300);
    }
}

#[test]
fn an_esp32s3_starts_again_each_time_its_supply_returns() {
    starts_again("esp32s3-stock-serial", &[(250, 50), (610, 1)], 0.0, 300);
}

/// The `sendsleep` sketch starts a long SPI and a long RMT transfer 20 ms after it prints. A cut in
/// the middle of them, long or short, leaves the clock and the data low, and the sketch sends its byte
/// anew.
#[test]
fn an_esp32s3_cut_in_the_middle_of_a_transfer_moves_no_pin_and_sends_again() {
    let open = |cuts: Value| {
        let (mut netlist, blobs) = circuit("esp32s3-stock-sendsleep", &[]);
        netlist["parts"][0]["voltage"]["events"] = cuts;
        let nets = [
            "ser", "clock", "latch", "lit", "qa", "qb", "qc", "qd", "qe", "qf", "qg", "qh", "qs",
        ];
        netlist["nets"]
            .as_array_mut()
            .unwrap()
            .extend(nets.map(|net| json!(net)));
        for (pin, net) in [("GPIO11", "ser"), ("GPIO12", "clock"), ("GPIO10", "latch")] {
            netlist["parts"][1]["pins"][pin] = json!(net);
        }
        let stage = json!({
            "high_drop": volt(0.0), "high_resistance": ohm(25.0),
            "low_drop": volt(0.0), "low_resistance": ohm(25.0),
        });
        let parts = netlist["parts"].as_array_mut().unwrap();
        parts.push(json!({
            "name": "v2", "kind": "voltage_source", "pins": { "p": "lit", "n": "gnd" },
            "voltage": volt(3.3), "ratings": { "current": null },
        }));
        parts.push(json!({
            "name": "sr1", "kind": "hc595",
            "pins": {
                "VCC": "lit", "GND": "gnd", "SER": "ser", "SRCLK": "clock", "RCLK": "latch",
                "OE": "gnd", "SRCLR": "lit", "QA": "qa", "QB": "qb", "QC": "qc", "QD": "qd",
                "QE": "qe", "QF": "qf", "QG": "qg", "QH": "qh", "QHp": "qs",
            },
            "output": stage, "serial_output": stage,
            "input_threshold": {
                "low": { "value": 0.3, "unit": "1" }, "high": { "value": 0.7, "unit": "1" },
            },
            "ratings": {
                "pin_current": null, "supply_current": null, "input_margin": null,
                "output_margin": null,
            },
        }));
        for net in ["ser", "clock", "latch", "GPIO4"] {
            parts.push(json!({
                "name": format!("r_{net}"), "kind": "resistor",
                "pins": { "a": net, "b": "gnd" }, "resistance": ohm(10_000.0),
                "ratings": { "power": null },
            }));
        }
        open_netlist(&netlist, &blobs)
    };
    // The first clock after 20 ms belongs to the long transfer.
    let mut whole = open(json!([]));
    run_to(&mut whole, 20);
    let mut at = 20 * MS;
    while volts(&whole, "clock") < 3.0 {
        at += 400_000;
        whole.advance_to(Time::from_ps(at));
    }
    for (into, off) in [(600_337_000, MS), (900_000_123, 50 * MS)] {
        let cut = at + into;
        let mut session = open(json!([
            { "t_ps": cut, "level": volt(0.0) }, { "t_ps": cut + off, "level": volt(3.3) },
        ]));
        for (net, from) in [("clock", cut - 400_000_000), ("GPIO4", cut - 200_000_000)] {
            let highs = (0..100).filter(|step| {
                session.advance_to(Time::from_ps(from + step * 1_300_000));
                volts(&session, net) > 3.0
            });
            assert!(highs.count() > 10, "{net} moves before the cut");
        }
        for step in 1..200 {
            session.advance_to(Time::from_ps(cut + step * 1_300_000));
            for net in ["ser", "clock", "GPIO4"] {
                assert!(volts(&session, net) < 0.1, "{net} after the cut");
            }
        }
        let before = printed(&session, 0).len();
        session.advance_to(Time::from_ps(cut + off + 20 * MS));
        assert_eq!(session.fault(), None);
        assert_eq!(printed(&session, before), "sent 1\n");
        assert!(volts(&session, "qa") > 3.0 && volts(&session, "qb") < 0.1);
    }
}

/// At 3 ms the sketch has not started yet.
#[test]
fn an_esp32s3_whose_supply_goes_off_as_it_starts_starts_again() {
    starts_again("esp32s3-stock-serial", &[(3, 1)], 0.0, 300);
}

/// 2.3 V turns the chip off, and only 3.0 V starts it.
#[test]
fn an_esp32s3_starts_again_after_a_dip_that_turns_it_off() {
    starts_again("esp32s3-stock-serial", &[(250, 20)], 2.3, 300);
}

/// The sketch stays up from its seventh start on, which its count in RTC memory says. IDF's detector
/// is set to 2.44 V. Its handler prints and restarts the chip, which it finds too low again until
/// the supply is back.
#[test]
fn a_short_dip_browns_an_esp32s3_out_and_it_keeps_its_rtc_memory() {
    let supply = [(3000, 2.35), (3020, 3.3), (3200, 2.42), (3220, 3.3)];
    let mut session = open("esp32s3-stock-crash", &supply);
    session.advance_to(Time::from_ps(3000 * MS));
    let mut read = printed(&session, 0);
    assert!(read.ends_with("start 7, reason 4\nup\r\n"), "{read}");
    for (until, back) in [(3200, "8, reason 9"), (3400, "9, reason 9")] {
        session.advance_to(Time::from_ps(until * MS));
        assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
        let text = printed(&session, read.len());
        let (low, up) = text.split_once("start ").expect("starts again");
        assert!(low.contains("Brownout detector was triggered"), "{text}");
        assert_eq!(up, format!("{back}\nup\r\n"), "{text}");
        read = printed(&session, 0);
    }
}

/// The sketch sleeps from soon after its start to 50 ms later, and twice more.
#[test]
fn an_esp32s3_starts_again_from_a_light_sleep() {
    for at in [40, 150] {
        starts_again("esp32s3-stock-lightsleep", &[(at, 10)], 0.0, 540);
    }
}

/// By 2.5 s the sketch has joined its network and has its address, and it joins again.
#[test]
fn an_esp32s3_starts_again_from_wi_fi() {
    starts_again("esp32s3-stock-station", &[(2500, 100)], 0.0, 4000);
}

/// A task on each core prints every 10 ms.
#[test]
fn an_esp32s3_with_both_cores_busy_starts_again() {
    let circuit = repo("packages/engine/tests/circuits/esp32s3-dualcore");
    let mut netlist: Value =
        serde_json::from_slice(&fs::read(circuit.join("netlist.json")).unwrap()).unwrap();
    let mut blobs = Blobs::new();
    blobs.add(fs::read(repo(ROM)).unwrap().into());
    for file in fs::read_dir(circuit.join("blobs")).unwrap() {
        blobs.add(fs::read(file.unwrap().path()).unwrap().into());
    }
    let mut run = |supply: &[(u64, f64)], ms| {
        netlist["parts"][0]["voltage"] = steps(supply);
        let json = serde_json::to_vec(&netlist).unwrap();
        let mut session = Session::open_json(&json, &blobs).unwrap();
        run_to(&mut session, ms);
        printed(&session, 0)
    };
    let (whole, first) = (run(&[], 250), run(&[], 100));
    let ticks = |text: &str| -> Vec<String> {
        let lines = text.lines().filter(|line| line.starts_with("core "));
        lines.map(str::to_string).collect()
    };
    assert_eq!(ticks(&whole).len(), 40);
    assert!(first.contains("core 0 tick 2") && first.contains("core 1 tick 2"));
    let cut = run(&[(100, 0.0), (101, 3.3)], 351);
    assert_eq!(ticks(&cut[first.len()..]), ticks(&whole));
}

/// The flash keeps what the sketch wrote, so each start counts one more.
#[test]
fn an_esp32s3_keeps_its_flash_while_its_supply_is_off() {
    let mut session = open("esp32s3-stock-preferences", &[(300, 0.0), (400, 3.3)]);
    run_to(&mut session, 300);
    let first = printed(&session, 0);
    assert!(first.contains("prefs count=1 signed=-42"), "{first}");
    run_to(&mut session, 700);
    let second = printed(&session, first.len());
    assert!(second.contains("prefs count=2 signed=-42"), "{second}");
}

/// The sketch counts its starts in RTC memory and prints why it started, 1 for a power-on. Each
/// crash keeps the count and the loss of the supply does not.
#[test]
fn an_esp32s3_forgets_its_rtc_memory_and_starts_as_from_power_on() {
    let mut session = open("esp32s3-stock-crash", &[(410, 0.0), (411, 3.3)]);
    session.advance_to(Time::from_ps(410 * MS));
    let first = printed(&session, 0);
    assert!(first.contains("start 2, reason 4"), "{first}");
    session.advance_to(Time::from_ps(450 * MS));
    assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
    let second = printed(&session, first.len());
    assert!(second.starts_with("start 1, reason 1\n"), "{second}");
}

/// The supply goes in the middle of the core dump of the sketch's second crash. The next start finds
/// half a dump, logs that and sets its baud with the line still on its way out.
#[test]
fn an_esp32s3_starts_again_after_a_cut_in_the_middle_of_a_core_dump() {
    let mut session = open("esp32s3-stock-crash", &[(280, 0.0), (281, 3.3)]);
    session.advance_to(Time::from_ps(280 * MS));
    let first = printed(&session, 0);
    session.advance_to(Time::from_ps(320 * MS));
    assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
    let second = printed(&session, first.len());
    let (log, start) = second.split_once("start ").expect("starts again");
    assert!(log.contains("esp_core_dump_flash: Core du"), "{second}");
    assert!(start.starts_with("1, reason 1\n"), "{second}");
}

/// A chip with no supply holds none of its pins: each settles where its leakage leaves it.
#[test]
fn an_esp32s3_lets_go_of_its_pins_while_its_supply_is_off() {
    let mut session = open("esp32s3-stock-lightsleep", &[(20, 0.0), (30, 3.3)]);
    run_to(&mut session, 20);
    assert!(volts(&session, "GPIO4") > 3.2 && volts(&session, "TX") > 3.2);
    for at in [21, 29] {
        run_to(&mut session, at);
        assert!(volts(&session, "GPIO4") < 0.01, "at {at} ms");
        assert!(volts(&session, "TX") < 0.01, "at {at} ms");
    }
    run_to(&mut session, 50);
    assert!(volts(&session, "GPIO4") > 3.2 && volts(&session, "TX") > 3.2);
}

/// One call and calls at random times give one run, over a brown-out too.
#[test]
fn an_esp32s3_run_in_any_steps_is_the_same_run_over_its_power_cycles() {
    let supply = [
        (150, 2.44),
        (160, 3.3),
        (163, 0.0),
        (164, 3.3),
        (400, 0.0),
        (420, 3.3),
    ];
    for sketch in ["esp32s3-stock-serial", "esp32s3-stock-lightsleep"] {
        let mut whole = open(sketch, &supply);
        run_to(&mut whole, 600);
        let mut split = open(sketch, &supply);
        let mut step = 7_654_321;
        while split.now() < Time::from_ps(600 * MS) {
            step = (step * 48_271) % 0x7fff_ffff;
            let to = split.now().as_ps() + step * 4;
            split.advance_to(Time::from_ps(to.min(600 * MS)));
            let _ = split.probe();
        }
        let sent = |session: &Session| {
            let (bytes, _) = session.serial_since(SerialCursor::default()).unwrap();
            let bytes = bytes.iter().map(|byte| (byte.at, byte.byte));
            bytes.collect::<Vec<_>>()
        };
        assert_eq!(sent(&split), sent(&whole), "{sketch}");
        assert_eq!(split.diagnostics(), whole.diagnostics());
        assert_eq!(volts(&split, "GPIO4"), volts(&whole, "GPIO4"), "{sketch}");
    }
}
