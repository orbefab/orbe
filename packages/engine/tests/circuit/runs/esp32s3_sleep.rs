//! `esp32s3` parts in a deep sleep: what wakes them, what their pins do and what they draw
//! meanwhile, and what the program finds as it starts again.

use orbe_engine::blob::Blobs;
use orbe_engine::finite::Finite;
use orbe_engine::name::Name;
use orbe_engine::netlist::{self, Appended};
use orbe_engine::{Input, Rejected, SerialCursor, Session, Setting, Status};
use orbe_model::Time;
use serde_json::{Value, json};

use super::esp32s3_power::{circuit, open_netlist, printed, steps_from, volts};

const MS: u64 = 1_000_000_000;
const HOUR: u64 = 3_600_000;
/// The pins the `deepsleep` sketch drives and pulls, each with 1 Mohm to ground.
const DRIVEN: [&str; 7] = [
    "GPIO7", "GPIO8", "GPIO9", "GPIO10", "GPIO38", "GPIO39", "TX",
];

/// The stock `deepsleep` sketch, which sleeps in one way after another. GPIO4 wakes it by `ext0` as
/// it goes high at 1 s and low at 1.5 s, and GPIO5 and GPIO6 by `ext1`, high from 2 s and low from
/// 2.5 s.
fn board(supply: &[(u64, f64)]) -> (Value, Blobs) {
    let (mut netlist, blobs) = circuit("esp32s3-stock-deepsleep", supply);
    netlist["analysis"]["transient"]["stop_ps"] = json!(3 * HOUR * MS);
    let ohm = |value: f64| json!({ "value": value, "unit": "ohm" });
    for pin in ["GPIO5", "GPIO6"].iter().chain(&DRIVEN[..6]) {
        netlist["nets"].as_array_mut().unwrap().push(json!(pin));
        netlist["parts"][1]["pins"][pin] = json!(pin);
    }
    let parts = netlist["parts"].as_array_mut().unwrap();
    for (pin, levels) in [
        ("GPIO4", &[(1000, 3.3), (1500, 0.0)][..]),
        ("GPIO5", &[(2001, 3.3), (2500, 0.0)]),
        ("GPIO6", &[(2000, 3.3)]),
    ] {
        parts.push(json!({
            "name": format!("v_{pin}"), "kind": "voltage_source", "pins": { "p": pin, "n": "gnd" },
            "voltage": steps_from(0.0, levels), "ratings": { "current": null },
        }));
    }
    for pin in DRIVEN {
        parts.push(json!({
            "name": format!("r_{pin}"), "kind": "resistor", "pins": { "a": pin, "b": "gnd" },
            "resistance": ohm(1e6), "ratings": { "power": null },
        }));
    }
    (netlist, blobs)
}

fn open(supply: &[(u64, f64)]) -> Session {
    let (netlist, blobs) = board(supply);
    open_netlist(&netlist, &blobs)
}

fn run_to(session: &mut Session, ms: u64) {
    run_to_ps(session, ms * MS);
}

fn run_to_ps(session: &mut Session, ps: u64) {
    session.advance_to(Time::from_ps(ps));
    assert_eq!(session.status(), Status::Running, "{:?}", session.fault());
}

/// Each line the chip printed, without the clock at its end, and those clocks.
fn starts(session: &Session) -> (Vec<String>, Vec<u64>) {
    let text = printed(session, 0);
    let lines = text.lines().filter_map(|line| line.split_once(", clock "));
    let split = lines.map(|(line, clock)| -> (String, u64) {
        let clock = clock.strip_suffix(" ms").unwrap().parse().unwrap();
        (line.to_string(), clock)
    });
    split.unzip()
}

/// Cause 2 is `ext0`, 3 `ext1` and 4 the timer. Reset 8 is a deep sleep, and 3 the software's, as at
/// each power-on. The chip counts its boots in RTC memory and its starts in RAM, and runs the
/// sketch's wake stub before its tenth, which sleeps twice more.
#[test]
fn an_esp32s3_wakes_from_deep_sleep_by_its_timer_and_its_pins() {
    let mut session = open(&[]);
    run_to(&mut session, 3300);
    let want = [
        "boot 1, start 1, reset 3, cause 0, ext1 0, stubs 0, up 3 ms",
        "boot 2, start 1, reset 8, cause 4, ext1 0, stubs 0, up 3 ms",
        "boot 3, start 1, reset 8, cause 2, ext1 0, stubs 0, up 3 ms",
        "boot 4, start 1, reset 8, cause 2, ext1 0, stubs 0, up 3 ms",
        "boot 5, start 1, reset 8, cause 3, ext1 40, stubs 0, up 3 ms",
        "boot 6, start 1, reset 8, cause 3, ext1 20, stubs 0, up 3 ms",
        "boot 7, start 1, reset 8, cause 4, ext1 0, stubs 0, up 3 ms",
        "boot 8, start 1, reset 8, cause 4, ext1 0, stubs 0, up 3 ms",
        "boot 9, start 1, reset 8, cause 4, ext1 0, stubs 0, up 3 ms",
        "boot 10, start 1, reset 8, cause 4, ext1 0, stubs 3, up 3 ms",
    ];
    let (lines, clocks) = starts(&session);
    assert_eq!(lines, want);
    // GPIO4 woke the third and the fourth, 500 ms apart.
    assert_eq!(clocks[3] - clocks[2], 500);
    let first = clocks[1] - clocks[0];
    assert!(
        (100..130).contains(&first),
        "{first} ms from start to start"
    );
    assert_eq!(session.diagnostics(), []);
}

/// The sketch sleeps for an hour from its tenth start, and from its eleventh with nothing on that
/// could wake it.
#[test]
fn an_hour_of_an_esp32s3s_deep_sleep_passes_at_once_and_one_without_a_wake_goes_on() {
    let mut session = open(&[]);
    run_to(&mut session, HOUR + 3000);
    let (lines, _) = starts(&session);
    assert_eq!(lines.len(), 10, "asleep");
    run_to(&mut session, HOUR + 4000);
    let (lines, clocks) = starts(&session);
    assert_eq!(lines.len(), 11, "awake");
    let hour = clocks[10] - clocks[9];
    assert!((HOUR..HOUR + 30).contains(&hour), "{hour} ms");
    run_to(&mut session, 3 * HOUR - 1);
    assert_eq!(starts(&session).0.len(), 11);
    assert_eq!(session.diagnostics(), []);
}

/// What the held, the RTC's and the other pins do in the sleeps after the sixth start and on.
/// `gpio_deep_sleep_hold_en` holds every pad, and IDF first lets go of each that has no hold of its
/// own but for the console's.
#[test]
fn an_esp32s3s_pins_let_go_in_a_deep_sleep_unless_it_holds_them() {
    let mut session = open(&[]);
    for (ms, sleep, high) in [
        (
            2550,
            "with gpio_deep_sleep_hold_en",
            &["GPIO7", "GPIO38", "TX"][..],
        ),
        (2680, "with gpio_hold_en alone", &["GPIO7"]),
        (2800, "with the RTC pins powered", &["GPIO9", "GPIO10"]),
        (2920, "with no hold", &[]),
    ] {
        run_to(&mut session, ms);
        for pin in DRIVEN {
            let volts = volts(&session, pin);
            let want = high.contains(&pin);
            assert!(
                if want { volts > 3.0 } else { volts < 0.1 },
                "{pin} at {volts} V, {sleep}"
            );
        }
    }
}

/// Table 5-10 of the ESP32-S3 Series Datasheet v2.2 gives 7 uA for a deep sleep. A part without the
/// row draws its light sleep's.
#[test]
fn an_esp32s3_draws_its_deep_sleep_row_asleep() {
    let amp = |value: f64| json!({ "value": value, "unit": "A" });
    let row = json!({ "idle": amp(0.02), "one_core": amp(0.03), "two_cores": amp(0.04) });
    let mut draw = json!({
        "off": amp(1e-6), "light_sleep": amp(240e-6), "deep_sleep": amp(7e-6), "wifi_rx": amp(0.088),
        "wifi_tx": { "dsss": amp(0.34), "ofdm": amp(0.29), "ht": amp(0.28) },
        "cpu": { "mhz_40": row, "mhz_80": row, "mhz_160": row, "mhz_240": row },
    });
    for (deep_sleep, want) in [(true, 7e-6), (false, 240e-6)] {
        let (mut netlist, blobs) = board(&[]);
        if !deep_sleep {
            draw.as_object_mut().unwrap().remove("deep_sleep");
        }
        netlist["parts"][1]["draw"] = draw.clone();
        let mut session = open_netlist(&netlist, &blobs);
        run_to(&mut session, 600);
        let supply = "#v1.i".parse().unwrap();
        let drawn = session.probe().unwrap().get(&supply).unwrap().get().abs();
        // The pins and the resistors on them leak no more than 1 uA.
        assert!((want..want + 1e-6).contains(&drawn), "{drawn} A");
    }
}

/// The chip forgets its RTC memory with its supply, in a sleep too.
#[test]
fn an_esp32s3_whose_supply_goes_in_a_deep_sleep_starts_as_from_power_on() {
    let mut session = open(&[(500, 0.0), (600, 3.3)]);
    run_to(&mut session, 650);
    let (lines, _) = starts(&session);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(
        lines[2].starts_with("boot 1, start 1, reset 1, cause 0,"),
        "{lines:?}"
    );
}

/// The chip joins its network anew after each second asleep, and dims its LED only awake.
#[test]
fn an_esp32s3_sleeps_deeply_after_wi_fi_and_joins_again() {
    let (netlist, blobs) = circuit("esp32s3-stock-wifisleep", &[]);
    let mut session = open_netlist(&netlist, &blobs);
    run_to(&mut session, 9000);
    let text = printed(&session, 0);
    let boots: Vec<&str> = text.split("boot ").skip(1).collect();
    assert!(boots.len() > 1, "{text}");
    assert!(boots[0].contains("ip 192.168.1.100"), "{text}");
    assert!(boots[1].starts_with("2, reset 8, cause 4\n"), "{text}");
    assert!(boots[1].contains("ip 192.168.1.100"), "{text}");
    assert_eq!(session.diagnostics(), []);
}

/// An ESP-IDF program, on the USB console. It ends in a sleep with nothing to wake it, which its
/// supply ends at 2 s and `CHIP_PU` at 3 s.
#[test]
fn an_esp_idf_program_sleeps_for_good_until_its_supply_or_chip_pu_starts_it() {
    let supply = [(2000, 0.0), (2100, 3.3)];
    let (mut netlist, blobs) = circuit("esp32s3-idf-deepsleep", &supply);
    netlist["nets"].as_array_mut().unwrap().push(json!("EN"));
    netlist["parts"][1]["pins"]["CHIP_PU"] = json!("EN");
    let ohm = |value: f64| json!({ "value": value, "unit": "ohm" });
    netlist["parts"].as_array_mut().unwrap().extend([
        json!({
            "name": "v_GPIO4", "kind": "voltage_source", "pins": { "p": "GPIO4", "n": "gnd" },
            "voltage": steps_from(3.3, &[(1000, 0.0)]), "ratings": { "current": null },
        }),
        json!({
            "name": "r1", "kind": "resistor", "pins": { "a": "vcc", "b": "EN" },
            "resistance": ohm(1e4), "ratings": { "power": null },
        }),
        json!({
            "name": "sw1", "kind": "switch", "pins": { "a": "EN", "b": "gnd" },
            "on_resistance": ohm(1.0), "off_resistance": ohm(1e9), "initial": "open",
            "events": [
                { "t_ps": 3000 * MS, "state": "closed" },
                { "t_ps": 3010 * MS, "state": "open" },
            ],
            "bounce": null,
        }),
    ]);
    let mut session = open_netlist(&netlist, &blobs);
    for (end, starts) in [(2000, 3), (3000, 6), (4000, 9)] {
        run_to(&mut session, end);
        let text = printed(&session, 0);
        assert_eq!(text.matches("\nboot ").count(), starts, "{text}");
    }
    assert_eq!(session.diagnostics(), []);
    let text = printed(&session, 0);
    let boots: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("boot "))
        .collect();
    for again in [boots[3], boots[6]] {
        assert_eq!(again, "boot 1, reset 1, cause 0, slept 0 ms");
    }
    assert_eq!(boots[0], "boot 1, reset 3, cause 0, slept 0 ms");
    assert!(
        boots[1].starts_with("boot 2, reset 8, cause 4, slept 2"),
        "{text}"
    );
    assert!(
        boots[2].starts_with("boot 3, reset 8, cause 3, slept 7"),
        "{text}"
    );
}

/// One call and calls at random times give one run, over every way it sleeps.
#[test]
fn an_esp32s3_run_in_any_steps_is_the_same_run_over_its_deep_sleeps() {
    let (mut whole, mut split) = (open(&[]), open(&[]));
    run_to(&mut whole, 3300);
    let mut step = 7_654_321;
    while split.now() < Time::from_ps(3300 * MS) {
        step = (step * 48_271) % 0x7fff_ffff;
        let to = split.now().as_ps() + step * 4;
        split.advance_to(Time::from_ps(to.min(3300 * MS)));
        let _ = split.probe();
    }
    assert_same(&split, &whole);
}

fn assert_same(one: &Session, other: &Session) {
    let sent = |session: &Session| {
        let (bytes, _) = session.serial_since(SerialCursor::default()).unwrap();
        let bytes = bytes.iter().map(|byte| (byte.at, byte.byte));
        bytes.collect::<Vec<_>>()
    };
    assert_eq!(sent(one), sent(other));
    assert_eq!(one.diagnostics(), other.diagnostics());
    for pin in DRIVEN {
        assert_eq!(volts(one, pin), volts(other, pin), "{pin}");
    }
}

/// A wake pin set by hand between two calls takes the chip back from the step it has run ahead,
/// asleep or awake. The run is then the one with the same levels in its netlist.
#[test]
fn an_esp32s3_goes_back_in_its_deep_sleeps_and_on_as_the_same_run() {
    let (netlist, blobs) = board(&[]);
    let mut landed =
        netlist::parse_with(&serde_json::to_vec(&netlist).unwrap(), &blobs).expect("a netlist");
    let mut session = open(&[]);
    let mut random = 7_654_321;
    let mut below = |n: u64| {
        random = random * 48_271 % 0x7fff_ffff;
        random % n
    };
    let mut set = 0;
    while session.now() < Time::from_ps(3300 * MS) {
        let to = session.now().as_ps() + 1 + below(60 * MS);
        run_to_ps(&mut session, to.min(3300 * MS));
        let part = ["v_GPIO4", "v_GPIO5", "v_GPIO6"][below(3) as usize];
        let part = Name::new(part).unwrap();
        let value = Finite::new([0.0, 3.3][below(2) as usize]).unwrap();
        let field = "voltage".to_string();
        let setting = Setting::Level { field, value };
        let at = session.now();
        let input = Input { part, at, setting };
        match session.apply(&input) {
            Ok(applied) => {
                let field = "voltage".to_string();
                let id = landed.part_id(&input.part).unwrap();
                landed.append(id, applied.at, Appended::Level { field, value });
                set += 1;
            }
            Err(Rejected::NoChange) => {}
            Err(other) => panic!("{other:?}"),
        }
    }
    let mut whole = Session::open(landed).unwrap();
    run_to(&mut whole, 3300);
    let (lines, _) = starts(&whole);
    assert!(set > 30 && lines.len() > 8, "{set} set, {lines:?}");
    assert_same(&session, &whole);
}
