//! An `atmega328p`'s `ratings` on the documented example of `docs/engine/netlist.md`: each port
//! pin's current, the sums through `VCC` and `GND_8`, and each pin's voltage window.

use std::fs;

use crate::runs::common::repo;
use orbe_engine::Session;
use orbe_engine::diagnostic::{Diagnostic, Excursion, Group, SupplyExcursion, VoltageExcursion};
use orbe_engine::netlist::{self, Average, Basis};
use orbe_engine::timestamp::Timestamp;
use orbe_model::Time;

/// The documented `leakage_resistance`, to each rail.
const LEAKAGE: f64 = 5.5e6;
/// The documented `output.*_resistance`.
const STAGE: f64 = 25.0;

/// A file `docs/engine/netlist.md` documents, in `documented/`.
fn documented(name: &str) -> serde_json::Value {
    let path = format!("packages/engine/tests/circuit/runs/documented/{name}");
    serde_json::from_str(&fs::read_to_string(repo(&path)).unwrap()).unwrap()
}

/// The documented example, its chip rated with the documented `ratings` object.
fn rated() -> serde_json::Value {
    let mut netlist = documented("atmega328p.json");
    let ratings = documented("atmega328p-ratings.json");
    chip(&mut netlist)["ratings"] = ratings["ratings"].clone();
    netlist
}

fn chip(netlist: &mut serde_json::Value) -> &mut serde_json::Value {
    part(netlist, "u1")
}

fn part<'n>(netlist: &'n mut serde_json::Value, name: &str) -> &'n mut serde_json::Value {
    netlist["parts"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["name"] == name)
        .unwrap()
}

fn add(netlist: &mut serde_json::Value, nets: &[&str], parts: serde_json::Value) {
    for net in nets {
        netlist["nets"].as_array_mut().unwrap().push((*net).into());
    }
    netlist["parts"]
        .as_array_mut()
        .unwrap()
        .extend(parts.as_array().unwrap().iter().cloned());
}

fn source(name: &str, p: &str, n: &str, volts: f64) -> serde_json::Value {
    serde_json::json!({
        "name": name, "kind": "voltage_source", "pins": { "p": p, "n": n },
        "voltage": { "value": volts, "unit": "V" }
    })
}

fn resistor(name: &str, a: &str, b: &str, ohm: f64) -> serde_json::Value {
    serde_json::json!({
        "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
        "resistance": { "value": ohm, "unit": "ohm" },
        "ratings": { "power": null }
    })
}

fn run(netlist: &serde_json::Value) -> Vec<Diagnostic> {
    orbe_engine::run(
        netlist.to_string().as_bytes(),
        Timestamp::from_unix_seconds(0),
    )
    .results
    .diagnostics()
    .to_vec()
}

fn currents(found: &[Diagnostic]) -> Vec<&Excursion> {
    found
        .iter()
        .filter_map(|d| match d {
            Diagnostic::RatingCurrent(excursion) => Some(excursion.as_ref()),
            _ => None,
        })
        .collect()
}

fn windows(found: &[Diagnostic]) -> Vec<&VoltageExcursion> {
    found
        .iter()
        .filter_map(|d| match d {
            Diagnostic::RatingVoltage(excursion) => Some(excursion.as_ref()),
            _ => None,
        })
        .collect()
}

fn supplies(found: &[Diagnostic]) -> Vec<&SupplyExcursion> {
    found
        .iter()
        .filter_map(|d| match d {
            Diagnostic::RatingSupplyLow(excursion) => Some(excursion),
            _ => None,
        })
        .collect()
}

fn refs(found: &[Diagnostic]) -> Vec<String> {
    found
        .iter()
        .map(|d| {
            let refs = d.refs();
            let first = refs
                .first()
                .unwrap_or_else(|| panic!("diagnostic without ref: {d:?}"));
            format!("{} {first}", d.code())
        })
        .collect()
}

/// The time constant a DC current rating's RMS filter takes, 10.2 ms.
const TAU_PS: u64 = 10_200_000_000;

/// `ldi r16,0x20`, `out DDRB,r16`, `rjmp .-2`: PB5 an output, low, from cycle 2 on.
const PB5_LOW: &str = ":0600000000E204B9FFCF8D\n:00000001FF\n";

/// `netlist` run to `stop_ps` on its own step.
fn lasting(netlist: &mut serde_json::Value, stop_ps: u64) {
    netlist["analysis"]["transient"]["stop_ps"] = stop_ps.into();
}

/// PB5 high into `load` to ground: the stage and the two leakages against the load.
fn high_into(load: f64) -> f64 {
    let up = 1.0 / STAGE + 1.0 / LEAKAGE;
    let down = 1.0 / LEAKAGE + 1.0 / load;
    5.0 * up / (up + down) / load
}

#[test]
fn the_documented_ratings_are_the_part_files() {
    let ratings = fs::read_to_string(repo(
        "packages/engine/tests/circuit/runs/documented/atmega328p-ratings.json",
    ))
    .unwrap();
    for part in ["atmega328p-dip28", "atmega328p-tqfp32"] {
        let file = fs::read_to_string(repo(&format!("parts/{part}/part.jsonc"))).unwrap();
        for line in ratings.lines().filter(|line| line.contains("\"value\"")) {
            // The part file also says where each value came from, which the netlist does not.
            let value = line
                .trim()
                .trim_end_matches(',')
                .trim_end_matches('}')
                .trim_end();
            assert!(file.contains(value), "{part} lacks {value}");
        }
    }
}

/// `toggle.S` drives PB5 high from 250 ns to 6.5 us and from 12.75 us to 19 us of the 20 us run.
/// Into 47 ohm that is 69 mA, the stage's closed form, for 12.5 us in all: well under 40 mA
/// through a 10.2 ms time constant, as a capacitor's charging pulse is.
#[test]
fn an_overload_shorter_than_the_window_stays_inside_the_pin_rating() {
    let mut netlist = rated();
    part(&mut netlist, "r1")["resistance"]["value"] = 47.0.into();
    assert_eq!(run(&netlist), []);
}

/// The RMS filter's reading after `ps` of a steady `amps` from cold.
fn filled(amps: f64, ps: u64) -> f64 {
    amps * (1.0 - libm::exp(-(ps as f64) / TAU_PS as f64)).sqrt()
}

/// Run on to three time constants, `toggle.S` keeps PB5 high half of each 12.5 us. Into
/// 47 ohm that is 69 mA, the stage's closed form, so its RMS settles toward 69 mA / sqrt(2),
/// 48.8 mA, and first rounds above 40 mA after `tau * ln(48.8^2 / (48.8^2 - 40.05^2))`, 11.2 ms.
#[test]
fn a_port_pin_over_its_current_for_its_window_is_named_with_the_stage_s_rms() {
    let mut netlist = rated();
    part(&mut netlist, "r1")["resistance"]["value"] = 47.0.into();
    lasting(&mut netlist, 3 * TAU_PS);
    let found = run(&netlist);
    assert_eq!(refs(&found), ["rating.current #u1.pin.PB5"]);
    let [pin] = currents(&found)[..] else {
        unreachable!()
    };
    assert_eq!(
        (pin.limit, pin.basis),
        (
            0.04,
            Basis::Sustained {
                tau_ps: TAU_PS,
                average: Average::Rms
            }
        )
    );
    let rms = high_into(47.0) / 2f64.sqrt();
    let reading = filled(rms, 3 * TAU_PS);
    assert!(
        (pin.peak / reading - 1.0).abs() < 0.01,
        "{} against {reading}",
        pin.peak
    );
    let rounds_over = 0.04005;
    let first =
        (TAU_PS as f64 * libm::log(rms * rms / (rms * rms - rounds_over * rounds_over))) as u64;
    assert!(
        pin.first.as_ps().abs_diff(first) < 20_000_000,
        "{:?} against {first}",
        pin.first
    );
    let over = pin.over_ps.unwrap();
    assert!(over.abs_diff(3 * TAU_PS - first) < 20_000_000, "{over}");
    assert_eq!(pin.held_ps, None);
}

/// PB5 held low on the supply's net sinks 5 V across 25 ohm, the 200 mA rating of the ground
/// pin, so only PB5 warns: the ground pin carries its rating and the leakages of the other
/// pins, and its filter reads under that. PB5's RMS is the steady current's filtered from cold.
#[test]
fn a_pin_driving_low_on_the_supply_is_over_and_its_ground_at_its_rating_is_not() {
    let mut netlist = rated();
    chip(&mut netlist)["firmware"] = PB5_LOW.into();
    lasting(&mut netlist, 2 * TAU_PS);
    chip(&mut netlist)["pins"]["PB5"] = "vcc".into();
    part(&mut netlist, "r1")["pins"]["a"] = "vcc".into();
    netlist["nets"]
        .as_array_mut()
        .unwrap()
        .retain(|net| net != "pb5");
    let found = run(&netlist);
    assert_eq!(refs(&found), ["rating.current #u1.pin.PB5"]);
    let [pin] = currents(&found)[..] else {
        unreachable!()
    };
    let reading = filled(5.0 / STAGE + 5.0 / LEAKAGE, 2 * TAU_PS);
    assert!(
        (pin.peak / reading - 1.0).abs() < 1e-3,
        "{} against {reading}",
        pin.peak
    );
}

/// `ports.S` drives every port pin high. Six of them into 120 ohm each carry 34.5 mA, inside
/// the pin rating. With PB5's 4.9 mA into the example's 1 kohm, `VCC` carries 212 mA, plus at
/// most 5 V across the leakage of each of the other pins. Over two time constants its filter
/// reads 0.93 of that, 197 mA, so the run lists it over now at its stop.
#[test]
fn six_pins_inside_their_rating_put_vcc_over_its_own() {
    let mut netlist = rated();
    chip(&mut netlist)["firmware"] =
        fs::read_to_string(repo("packages/engine/tests/firmware/ports.hex"))
            .unwrap()
            .into();
    let loads: Vec<_> = (2..8)
        .map(|k| resistor(&format!("rd{k}"), &format!("pd{k}"), "gnd", 120.0))
        .collect();
    add(&mut netlist, &[], serde_json::Value::Array(loads));
    lasting(&mut netlist, 2 * TAU_PS);
    let found = run(&netlist);
    assert_eq!(refs(&found), ["rating.current #u1.pin.VCC"]);
    let [vcc] = currents(&found)[..] else {
        unreachable!()
    };
    let sum = filled(6.0 * high_into(120.0) + high_into(1000.0), 2 * TAU_PS);
    let most = filled(23.0 * 5.0 / LEAKAGE, 2 * TAU_PS);
    assert!(
        vcc.peak > 0.999 * sum && vcc.peak < sum + most,
        "{} against {sum}",
        vcc.peak
    );
    assert!(high_into(120.0) < 0.04);
}

/// 9 V through 1 kohm into PD2, and -9 V into PD3: PD2 has no clamp to VCC so it holds what the
/// circuit drives, while PD3's ground diode clamps it near -0.63 V. Both are outside -0.5 V to
/// VCC + 0.5 V from the operating point on.
#[test]
fn a_pin_past_either_rail_is_outside_its_window() {
    let mut netlist = rated();
    netlist["analysis"] = serde_json::json!({ "op": {} });
    add(
        &mut netlist,
        &["v9", "vm9"],
        serde_json::json!([
            source("vhi", "v9", "gnd", 9.0),
            resistor("rhi", "v9", "pd2", 1000.0),
            source("vlo", "vm9", "gnd", -9.0),
            resistor("rlo", "vm9", "pd3", 1000.0),
        ]),
    );
    let found = run(&netlist);
    assert_eq!(
        refs(&found),
        ["rating.voltage #u1.pin.PD2", "rating.voltage #u1.pin.PD3"]
    );
    let [high, low] = windows(&found)[..] else {
        unreachable!()
    };
    let held = |volts: f64| (volts / 1000.0 + 5.0 / LEAKAGE) / (1.0 / 1000.0 + 2.0 / LEAKAGE);
    assert_eq!((high.low, high.high), (Some(-0.5), Some(5.5)));
    assert!((high.peak - held(9.0)).abs() < 1e-7, "{}", high.peak);
    assert_eq!((high.first, high.over_ps), (Time::ZERO, None));
    assert_eq!((low.low, low.high), (Some(-0.5), Some(5.5)));
    assert!((-0.65..-0.60).contains(&low.peak), "{}", low.peak);
    assert_eq!((low.first, low.over_ps), (Time::ZERO, None));
    let message = serde_json::to_value(&found[0]).unwrap()["message"].clone();
    assert_eq!(
        message,
        "#u1.pin.PD2 reaches 9 V over the chip's ground, outside its -0.5 V to 5.5 V rating"
    );
}

/// `RESET` may reach 13 V and `VCC` 6 V. Every other pin's ceiling follows `VCC`, so a 6.5 V
/// supply puts only `VCC` outside.
#[test]
fn reset_and_vcc_take_their_own_ceilings() {
    let at_reset = |volts: f64| {
        let mut netlist = rated();
        netlist["analysis"] = serde_json::json!({ "op": {} });
        add(
            &mut netlist,
            &[],
            serde_json::json!([source("vr", "pc6", "gnd", volts)]),
        );
        refs(&run(&netlist))
    };
    assert_eq!(at_reset(12.0), Vec::<String>::new());
    assert_eq!(at_reset(14.0), ["rating.voltage #u1.pin.PC6"]);

    let mut netlist = rated();
    netlist["analysis"] = serde_json::json!({ "op": {} });
    part(&mut netlist, "v1")["voltage"]["value"] = 6.5.into();
    let found = run(&netlist);
    assert_eq!(refs(&found), ["rating.voltage #u1.pin.VCC"]);
    assert_eq!(windows(&found)[0].high, Some(6.0));
}

/// Between accepted steps a session checks the chip's pins at the probe, its filter running
/// to the probe. PB5 carries 69 mA into 47 ohm half of each 12.5 us, so it is over now while
/// its filter has not crossed 40 mA. That filter, toward 49 mA RMS, crosses at about 11 ms.
#[test]
fn a_session_checks_the_pins_at_its_probe() {
    let mut netlist = rated();
    part(&mut netlist, "r1")["resistance"]["value"] = 47.0.into();
    lasting(&mut netlist, 2 * TAU_PS);
    let mut session =
        Session::open(netlist::parse(netlist.to_string().as_bytes()).unwrap()).unwrap();
    let over_at = |session: &mut Session, ps: u64| {
        session.advance_to(Time::from_ps(ps));
        let probe = session.probe().unwrap();
        assert_eq!(probe.at(), Time::from_ps(ps));
        let over = session.over_ratings(&probe);
        let now: Vec<bool> = over.iter().map(Diagnostic::over_now).collect();
        (refs(&over), now)
    };
    assert_eq!(
        over_at(&mut session, 5_100_333_333),
        (vec!["rating.current #u1.pin.PB5".to_string()], vec![true])
    );
    assert_eq!(
        over_at(&mut session, 15_300_333_333),
        (vec!["rating.current #u1.pin.PB5".to_string()], vec![false])
    );
}

#[test]
fn esp32s3_pin_and_supply_voltage_windows_warn_past_datasheet_limits() {
    let mut netlist: serde_json::Value = serde_json::from_slice(
        &fs::read(repo(
            "packages/engine/tests/circuits/esp32s3-blink/netlist.json",
        ))
        .unwrap(),
    )
    .unwrap();
    netlist["analysis"] = serde_json::json!({ "op": {} });
    let s3 = part(&mut netlist, "u1");
    s3["ratings"] = serde_json::json!({
        "rail_margin": { "value": 0.3, "unit": "V" },
        "supply_voltage": { "value": 3.6, "unit": "V" },
    });
    s3["pins"]["GPIO4"] = "gpio4".into();
    s3["pins"]["GPIO5"] = "gpio5".into();
    add(
        &mut netlist,
        &["gpio4", "gpio5", "v5", "vm1"],
        serde_json::json!([
            source("vhi", "v5", "gnd", 5.0),
            resistor("rhi", "v5", "gpio4", 1000.0),
            source("vlo", "vm1", "gnd", -0.8),
            resistor("rlo", "vm1", "gpio5", 1000.0),
        ]),
    );
    let mut blobs = orbe_engine::blob::Blobs::new();
    for entry in fs::read_dir(repo("packages/engine/tests/circuits/esp32s3-blink/blobs")).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            blobs.add(fs::read(path).unwrap().into());
        }
    }
    let parsed = netlist::parse_with(netlist.to_string().as_bytes(), &blobs).unwrap();
    let found = orbe_engine::simulate(&parsed).diagnostics().to_vec();
    assert_eq!(
        refs(&found),
        [
            "rating.voltage #u1.pin.GPIO4",
            "rating.voltage #u1.pin.GPIO5"
        ]
    );
    let [high, low] = windows(&found)[..] else {
        unreachable!()
    };
    assert_eq!(high.low, Some(-0.3));
    assert!((high.high.unwrap() - 3.6).abs() < 1e-12, "{:?}", high.high);
    assert!((high.peak - 5.0).abs() < 1e-3, "{}", high.peak);
    assert_eq!(low.low, Some(-0.3));
    assert!((low.high.unwrap() - 3.6).abs() < 1e-12, "{:?}", low.high);
    assert!((-0.65..-0.60).contains(&low.peak), "{}", low.peak);

    // Supply above 3.6 V warns on VCC only when GPIOs sit within VCC + 0.3 V.
    part(&mut netlist, "v1")["voltage"]["value"] = 3.8.into();
    part(&mut netlist, "vhi")["voltage"]["value"] = 3.3.into();
    part(&mut netlist, "vlo")["voltage"]["value"] = 0.0.into();
    let parsed = netlist::parse_with(netlist.to_string().as_bytes(), &blobs).unwrap();
    let found = orbe_engine::simulate(&parsed).diagnostics().to_vec();
    assert_eq!(refs(&found), ["rating.voltage #u1.pin.VCC"]);
    assert_eq!(windows(&found)[0].high, Some(3.6));
}

/// The catalog ESP32-S3's `model`, without the `source` each value carries, or the typical
/// supply minimum beside its rating, which is card data the scene reader drops.
fn esp32s3_model() -> serde_json::Value {
    fn strip(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                map.remove("source");
                if map.contains_key("value") {
                    map.remove("typical");
                }
                map.values_mut().for_each(strip);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let text = fs::read_to_string(repo("parts/esp32s3-qfn56/part.jsonc")).unwrap();
    let mut part =
        jsonc_parser::parse_to_serde_value(&text, &jsonc_parser::ParseOptions::default()).unwrap();
    strip(&mut part);
    part["model"].take()
}

/// The blink example drives GPIO21 high. Shorted to `GND` through 1 ohm, the pin's 16.5 ohm high
/// stage passes 3.3 V / 17.5 ohm, 189 mA, over the 40 mA its sheet characterizes, and the run
/// names the pin. `VCC` carries that and the chip's own draw, under its 1.5 A.
#[test]
fn an_esp32s3_gpio_shorted_through_1_ohm_warns_its_pin_current() {
    let mut netlist: serde_json::Value = serde_json::from_slice(
        &fs::read(repo(
            "packages/engine/tests/circuits/esp32s3-blink/netlist.json",
        ))
        .unwrap(),
    )
    .unwrap();
    let model = esp32s3_model();
    let s3 = part(&mut netlist, "u1");
    s3["ratings"] = model["ratings"].clone();
    s3["draw"] = model["draw"].clone();
    netlist["nets"] = serde_json::json!(["gnd", "gpio21", "vcc"]);
    netlist["parts"]
        .as_array_mut()
        .unwrap()
        .retain(|part| part["name"] == "v1" || part["name"] == "u1");
    add(
        &mut netlist,
        &[],
        serde_json::json!([resistor("r1", "gpio21", "gnd", 1.0)]),
    );
    let mut blobs = orbe_engine::blob::Blobs::new();
    for entry in fs::read_dir(repo("packages/engine/tests/circuits/esp32s3-blink/blobs")).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            blobs.add(fs::read(path).unwrap().into());
        }
    }
    let parsed = netlist::parse_with(netlist.to_string().as_bytes(), &blobs).unwrap();
    let found = orbe_engine::simulate(&parsed).diagnostics().to_vec();
    assert_eq!(refs(&found), ["rating.current #u1.pin.GPIO21"]);
    let [pin] = currents(&found)[..] else {
        unreachable!()
    };
    assert_eq!((pin.limit, pin.characterized), (0.04, true));
    let high = 3.3 / (16.5 + 1.0);
    assert!((pin.sample - high).abs() < 1e-3, "{}", pin.sample);
    assert!(pin.peak > 0.04 && pin.peak <= high + 1e-3, "{}", pin.peak);
}

#[test]
fn ssd1306_hd44780_and_ws2812_pin_and_supply_voltage_windows_warn() {
    let netlist = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "op": {} },
        "ground": "gnd",
        "nets": ["gnd", "v3", "v5", "vm1", "scl", "sda", "res", "din"],
        "parts": [
            source("v3", "v3", "gnd", 3.3),
            source("v5", "v5", "gnd", 5.0),
            source("vm1", "vm1", "gnd", -0.8),
            resistor("rscl", "v5", "scl", 1000.0),
            resistor("rsda", "vm1", "sda", 1000.0),
            resistor("rres", "v3", "res", 1000.0),
            resistor("rdin", "v5", "din", 1000.0),
            {
                "name": "oled",
                "kind": "ssd1306",
                "pins": { "VDD": "v3", "VSS": "gnd", "SCL": "scl", "SDA": "sda", "RES": "res" },
                "address": 60,
                "low_drop": { "value": 0.0, "unit": "V" },
                "low_resistance": { "value": 133.333, "unit": "ohm" },
                "input_threshold": {
                    "low": { "value": 0.2, "unit": "1" },
                    "high": { "value": 0.8, "unit": "1" }
                },
                "ratings": {
                    "rail_margin": { "value": 0.3, "unit": "V" },
                    "supply_voltage": { "value": 4.0, "unit": "V" }
                }
            },
            {
                "name": "lcd",
                "kind": "hd44780_i2c",
                "pins": { "VCC": "v3", "GND": "gnd", "SCL": "scl", "SDA": "sda" },
                "address": 39,
                "low_drop": { "value": 0.0, "unit": "V" },
                "low_resistance": { "value": 133.333, "unit": "ohm" },
                "input_threshold": {
                    "low": { "value": 0.3, "unit": "1" },
                    "high": { "value": 0.7, "unit": "1" }
                },
                "ratings": {
                    "rail_margin": { "value": 0.5, "unit": "V" },
                    "supply_voltage": { "value": 7.0, "unit": "V" }
                }
            },
            {
                "name": "px",
                "kind": "ws2812",
                "pins": { "VCC": "v3", "GND": "gnd", "DIN": "din" },
                "leds": 1,
                "input_threshold": {
                    "low": { "value": 0.3, "unit": "1" },
                    "high": { "value": 0.7, "unit": "1" }
                },
                "ratings": {
                    "rail_margin": { "value": 0.5, "unit": "V" },
                    "supply_voltage": { "value": 5.5, "unit": "V" }
                }
            }
        ]
    });
    let mut found = refs(&run(&netlist));
    found.sort();
    assert_eq!(
        found,
        [
            "rating.voltage #lcd.pin.SCL",
            "rating.voltage #lcd.pin.SDA",
            "rating.voltage #oled.pin.SCL",
            "rating.voltage #oled.pin.SDA",
            "rating.voltage #px.pin.DIN",
        ]
    );
}

#[test]
fn supply_min_warns_between_unpowered_floor_and_minimum_and_stays_silent_off_or_in_range() {
    let at_clock = |clock_hz: u32, volts: f64| {
        let mut netlist = rated();
        netlist["analysis"] = serde_json::json!({ "op": {} });
        chip(&mut netlist)["clock_hz"] = serde_json::json!({ "value": clock_hz, "unit": "Hz" });
        chip(&mut netlist)["ratings"]["supply_min"] = serde_json::json!({
            "value": 1.8, "unit": "V"
        });
        part(&mut netlist, "v1")["voltage"]["value"] = volts.into();
        run(&netlist)
    };

    // Unpowered at 0 V or at the 0.1 V floor stays silent.
    assert_eq!(at_clock(16_000_000, 0.0), []);
    assert_eq!(at_clock(16_000_000, 0.1), []);

    // At 16 MHz the ATmega328P safe operating area requires 3.78 V (DS40002061B Figure 29-1).
    let found = at_clock(16_000_000, 3.3);
    assert_eq!(refs(&found), ["rating.supply_low #u1.pin.VCC"]);
    let [low] = supplies(&found)[..] else {
        unreachable!()
    };
    assert_eq!(low.min, 3.78);
    assert_eq!(low.clock_hz, Some(16_000_000));
    assert!((low.voltage - 3.3).abs() < 1e-9, "{}", low.voltage);
    assert_eq!(
        (low.first, low.peak_at, low.over_ps),
        (Time::ZERO, Time::ZERO, None)
    );
    let json = serde_json::to_value(&found[0]).unwrap();
    assert_eq!(
        json["message"],
        "#u1.pin.VCC supply drops to 3.3 V over the chip's ground, below its 3.78 V minimum at 16 MHz"
    );
    assert_eq!(json["data"]["clock_hz"], 16_000_000);

    // Just above the 0.1 V floor also warns.
    let barely = at_clock(16_000_000, 0.15);
    assert_eq!(refs(&barely), ["rating.supply_low #u1.pin.VCC"]);

    // At or above the 16 MHz minimum stays silent.
    assert_eq!(at_clock(16_000_000, 3.78), []);
    assert_eq!(at_clock(16_000_000, 5.0), []);

    // Safe operating area curve across frequencies: <=4 MHz -> 1.8 V, 8 MHz -> 2.4 V,
    // 10 MHz -> 2.7 V, 20 MHz -> 4.5 V.
    for (hz, min, label) in [
        (4_000_000, 1.8, "4 MHz"),
        (8_000_000, 2.4, "8 MHz"),
        (10_000_000, 2.7, "10 MHz"),
        (20_000_000, 4.5, "20 MHz"),
    ] {
        assert_eq!(at_clock(hz, min), [], "{label} at {min} V");
        let under = at_clock(hz, min - 0.1);
        assert_eq!(refs(&under), ["rating.supply_low #u1.pin.VCC"], "{label}");
        let [low] = supplies(&under)[..] else {
            unreachable!()
        };
        assert!((low.min - min).abs() < 1e-9, "{label}: {}", low.min);
        assert_eq!(low.clock_hz, Some(hz));
        let msg = serde_json::to_value(&under[0]).unwrap()["message"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(msg.ends_with(&format!("minimum at {label}")), "{msg}");
    }
}

/// Multiple transient brown-outs merge into one warning per supply pin, reporting the lowest
/// voltage seen across all dips and the total time spent below minimum.
#[test]
fn repeated_supply_dips_merge_into_one_warning_at_the_lowest_voltage() {
    let netlist = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": {
            "transient": {
                "stop_ps": 10_000_000_000u64,
                "max_step_ps": 500_000_000u64,
                "grid_ps": 500_000_000u64
            }
        },
        "world": {
            "temperature": { "value": 25.0, "unit": "degC" },
            "humidity": { "value": 50.0, "unit": "%RH" }
        },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "data"],
        "parts": [
            {
                "name": "v1",
                "kind": "voltage_source",
                "pins": { "p": "vcc", "n": "gnd" },
                "voltage": {
                    "kind": "steps",
                    "initial": { "value": 5.0, "unit": "V" },
                    "events": [
                        { "t_ps": 1_000_000_000u64, "level": { "value": 2.5, "unit": "V" } },
                        { "t_ps": 3_000_000_000u64, "level": { "value": 5.0, "unit": "V" } },
                        { "t_ps": 5_000_000_000u64, "level": { "value": 1.6, "unit": "V" } },
                        { "t_ps": 7_000_000_000u64, "level": { "value": 5.0, "unit": "V" } }
                    ]
                }
            },
            resistor("rp", "vcc", "data", 10_000.0),
            {
                "name": "dht",
                "kind": "dht22",
                "pins": { "VCC": "vcc", "GND": "gnd", "DATA": "data" },
                "low_resistance": { "value": 100.0, "unit": "ohm" },
                "input_threshold": {
                    "low": { "value": 0.3, "unit": "1" },
                    "high": { "value": 0.7, "unit": "1" }
                },
                "ratings": { "supply_min": { "value": 3.3, "unit": "V" } }
            }
        ]
    });
    let found = run(&netlist);
    assert_eq!(refs(&found), ["rating.supply_low #dht.pin.VCC"]);
    let [low] = supplies(&found)[..] else {
        unreachable!()
    };
    assert_eq!(low.min, 3.3);
    assert!((low.voltage - 1.6).abs() < 1e-6, "{}", low.voltage);
    assert!(low.first.as_ps() >= 1_000_000_000 && low.first.as_ps() <= 2_000_000_000);
    assert!(low.peak_at.as_ps() >= 5_000_000_000 && low.peak_at.as_ps() <= 7_000_000_000);
    assert!(low.over_ps.unwrap() >= 3_000_000_000, "{:?}", low.over_ps);
}

/// Passive chips (`ne555`), op-amps (`op_amp`), and dual-supply devices (`bmp280` VDD + VDDIO)
/// all use the same shared `rating.supply_low` rule.
#[test]
fn supply_min_covers_passive_chips_op_amps_and_dual_supply_devices() {
    let netlist = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "op": {} },
        "world": {
            "temperature": { "value": 25.0, "unit": "degC" },
            "pressure": { "value": 101325.0, "unit": "Pa" }
        },
        "ground": "gnd",
        "nets": [
            "gnd", "v2", "v1", "v15",
            "t_tr", "t_out", "t_rst", "t_cv", "t_th", "t_dis",
            "op_in", "op_out",
            "sck", "sdi", "csb", "sdo"
        ],
        "parts": [
            source("v2", "v2", "gnd", 2.0),
            source("v1", "v1", "gnd", 1.0),
            source("v15", "v15", "gnd", 1.5),
            resistor("rt1", "v2", "t_rst", 10_000.0),
            resistor("rt2", "v2", "t_tr", 10_000.0),
            resistor("rt3", "gnd", "t_th", 10_000.0),
            resistor("rt4", "gnd", "t_cv", 10_000.0),
            resistor("rt5", "v2", "t_dis", 10_000.0),
            resistor("rt6", "gnd", "t_out", 10_000.0),
            resistor("ro1", "gnd", "op_in", 10_000.0),
            resistor("rb1", "v1", "sck", 10_000.0),
            resistor("rb2", "v1", "sdi", 10_000.0),
            resistor("rb3", "v1", "csb", 10_000.0),
            resistor("rb4", "gnd", "sdo", 10_000.0),
            {
                "name": "timer",
                "kind": "ne555",
                "pins": {
                    "gnd": "gnd", "trig": "t_tr", "out": "t_out", "reset": "t_rst",
                    "cont": "t_cv", "thres": "t_th", "disch": "t_dis", "vcc": "v2"
                },
                "ladder_resistance": { "value": 5000.0, "unit": "ohm" },
                "reset_threshold": { "value": 0.7, "unit": "V" },
                "discharge": {
                    "on_resistance": { "value": 10.0, "unit": "ohm" },
                    "off_resistance": { "value": 1.0e8, "unit": "ohm" }
                },
                "supply_resistance": { "value": 1666.0, "unit": "ohm" },
                "output": {
                    "high_drop": { "value": 1.7, "unit": "V" },
                    "high_resistance": { "value": 10.0, "unit": "ohm" },
                    "low_drop": { "value": 0.1, "unit": "V" },
                    "low_resistance": { "value": 10.0, "unit": "ohm" }
                },
                "ratings": { "supply_min": { "value": 4.5, "unit": "V" } }
            },
            {
                "name": "amp",
                "kind": "op_amp",
                "pins": { "in_p": "op_in", "in_n": "op_out", "out": "op_out", "vcc": "v2", "gnd": "gnd" },
                "gain_bandwidth": { "value": 700_000.0, "unit": "Hz" },
                "slew_rate": { "value": 300_000.0, "unit": "V/s" },
                "open_loop_gain": { "value": 100_000.0, "unit": "1" },
                "input_bias_current": { "value": 20.0e-9, "unit": "A" },
                "swing_high": { "value": 1.5, "unit": "V" },
                "swing_low": { "value": 0.005, "unit": "V" },
                "output_resistance": { "value": 50.0, "unit": "ohm" },
                "short_circuit_current": { "value": 0.04, "unit": "A" },
                "supply_current": { "value": 0.0005, "unit": "A" },
                "input_headroom": { "value": 0.0, "unit": "V" },
                "ratings": { "supply_min": { "value": 3.0, "unit": "V" } }
            },
            {
                "name": "bmp",
                "kind": "bmp280",
                "pins": {
                    "VDD": "v15", "VDDIO": "v1", "GND": "gnd",
                    "SCK": "sck", "SDI": "sdi", "CSB": "csb", "SDO": "sdo"
                },
                "low_resistance": { "value": 100.0, "unit": "ohm" },
                "input_threshold": {
                    "low": { "value": 0.3, "unit": "1" },
                    "high": { "value": 0.7, "unit": "1" }
                },
                "ratings": {
                    "pin_margin": { "value": 0.3, "unit": "V" },
                    "supply_voltage": { "value": 4.25, "unit": "V" },
                    "supply_min": { "value": 1.71, "unit": "V" },
                    "io_supply_min": { "value": 1.2, "unit": "V" }
                }
            }
        ]
    });
    let mut found = refs(&run(&netlist));
    found.sort();
    assert_eq!(
        found,
        [
            "rating.supply_low #amp.pin.vcc",
            "rating.supply_low #bmp.pin.VDD",
            "rating.supply_low #bmp.pin.VDDIO",
            "rating.supply_low #timer.pin.vcc",
        ]
    );
}

#[test]
fn supply_power_cycles_stay_silent_while_sags_incomplete_turn_on_and_open_ends_warn() {
    let dht_steps = |stop_ps: u64, initial: f64, events: &[(u64, f64)]| {
        let events: Vec<_> = events
            .iter()
            .map(|&(t_ps, level)| {
                serde_json::json!({ "t_ps": t_ps, "level": { "value": level, "unit": "V" } })
            })
            .collect();
        serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": {
                "transient": {
                    "stop_ps": stop_ps,
                    "max_step_ps": 500_000_000u64,
                    "grid_ps": 500_000_000u64
                }
            },
            "world": {
                "temperature": { "value": 25.0, "unit": "degC" },
                "humidity": { "value": 50.0, "unit": "%RH" }
            },
            "ground": "gnd",
            "nets": ["gnd", "vcc", "data"],
            "parts": [
                {
                    "name": "v1",
                    "kind": "voltage_source",
                    "pins": { "p": "vcc", "n": "gnd" },
                    "voltage": {
                        "kind": "steps",
                        "initial": { "value": initial, "unit": "V" },
                        "events": events
                    }
                },
                resistor("rp", "vcc", "data", 10_000.0),
                {
                    "name": "dht",
                    "kind": "dht22",
                    "pins": { "VCC": "vcc", "GND": "gnd", "DATA": "data" },
                    "low_resistance": { "value": 100.0, "unit": "ohm" },
                    "input_threshold": {
                        "low": { "value": 0.3, "unit": "1" },
                        "high": { "value": 0.7, "unit": "1" }
                    },
                    "ratings": { "supply_min": { "value": 3.3, "unit": "V" } }
                }
            ]
        })
    };
    const MS: u64 = 1_000_000_000;

    // Clean power-up (Off -> Low -> On) stays silent.
    let ramp_up = dht_steps(10 * MS, 0.0, &[(2 * MS, 1.0), (4 * MS, 2.5), (6 * MS, 5.0)]);
    assert_eq!(run(&ramp_up), []);

    // Clean power-down (On -> Low -> Off) stays silent.
    let ramp_down = dht_steps(10 * MS, 5.0, &[(2 * MS, 2.5), (4 * MS, 1.0), (6 * MS, 0.0)]);
    assert_eq!(run(&ramp_down), []);

    // Power-up followed by a sag warns only with the sag's voltage and time, not the turn-on.
    let up_then_sag = dht_steps(
        14 * MS,
        0.0,
        &[(2 * MS, 0.5), (4 * MS, 5.0), (8 * MS, 2.4), (10 * MS, 5.0)],
    );
    let found = run(&up_then_sag);
    assert_eq!(refs(&found), ["rating.supply_low #dht.pin.VCC"]);
    let [low] = supplies(&found)[..] else {
        unreachable!()
    };
    assert!((low.voltage - 2.4).abs() < 1e-6, "{}", low.voltage);
    assert!(low.first.as_ps() >= 8 * MS, "{:?}", low.first);

    // Incomplete turn-on (Off -> Low -> Off without reaching min) warns.
    let incomplete = dht_steps(10 * MS, 0.0, &[(2 * MS, 2.0), (6 * MS, 0.0)]);
    let found = run(&incomplete);
    assert_eq!(refs(&found), ["rating.supply_low #dht.pin.VCC"]);
    let [low] = supplies(&found)[..] else {
        unreachable!()
    };
    assert!((low.voltage - 2.0).abs() < 1e-6, "{}", low.voltage);

    // Starting in the low band warns even if the rail later climbs into range or falls to 0 V.
    let start_to_on = dht_steps(6 * MS, 2.2, &[(2 * MS, 5.0)]);
    assert_eq!(refs(&run(&start_to_on)), ["rating.supply_low #dht.pin.VCC"]);
    let start_to_off = dht_steps(6 * MS, 2.2, &[(2 * MS, 0.0)]);
    assert_eq!(
        refs(&run(&start_to_off)),
        ["rating.supply_low #dht.pin.VCC"]
    );

    // Ending in the low band warns at run end (from Off or from On).
    let end_from_off = dht_steps(6 * MS, 0.0, &[(2 * MS, 2.2)]);
    assert_eq!(
        refs(&run(&end_from_off)),
        ["rating.supply_low #dht.pin.VCC"]
    );
    let end_from_on = dht_steps(6 * MS, 5.0, &[(2 * MS, 2.2)]);
    assert_eq!(refs(&run(&end_from_on)), ["rating.supply_low #dht.pin.VCC"]);

    // A sub-microsecond dip (or upward glitch) inside a longer low-supply episode does not replace
    // the held voltage, while a level held for at least 1 us does: after recovery it names the
    // dip's depth, and on a later plateau it names that plateau.
    const NS: u64 = 1_000;
    const US: u64 = 1_000_000;
    let brief_dip = dht_steps(4 * MS, 3.0, &[(MS, 1.5), (MS + 100 * NS, 5.0)]);
    let found = run(&brief_dip);
    let [low] = supplies(&found)[..] else {
        panic!("expected one supply_low: {found:?}");
    };
    assert!((low.voltage - 3.0).abs() < 1e-6, "{}", low.voltage);
    assert_eq!(low.over_ps, Some(MS + 100 * NS));

    let brief_upward = dht_steps(4 * MS, 1.5, &[(MS, 3.0), (MS + 100 * NS, 5.0)]);
    let found = run(&brief_upward);
    let [low] = supplies(&found)[..] else {
        panic!("expected one supply_low: {found:?}");
    };
    assert!((low.voltage - 1.5).abs() < 1e-6, "{}", low.voltage);

    let held_dip_recover = dht_steps(4 * MS, 3.0, &[(MS, 1.5), (MS + 2 * US, 5.0)]);
    let found = run(&held_dip_recover);
    let [low] = supplies(&found)[..] else {
        panic!("expected one supply_low: {found:?}");
    };
    assert!((low.voltage - 1.5).abs() < 1e-6, "{}", low.voltage);
    assert_eq!(low.over_ps, Some(MS + 2 * US));

    let held_dip_plateau = dht_steps(4 * MS, 3.0, &[(MS, 1.5), (MS + 2 * US, 3.0)]);
    let found = run(&held_dip_plateau);
    let [low] = supplies(&found)[..] else {
        panic!("expected one supply_low: {found:?}");
    };
    assert!((low.voltage - 3.0).abs() < 1e-6, "{}", low.voltage);
    assert_eq!(low.over_ps, Some(4 * MS));

    // A held episode beats a sub-microsecond episode in either order, while over_ps sums both.
    let short_then_held = dht_steps(
        6 * MS,
        5.0,
        &[
            (MS, 1.5),
            (MS + 100 * NS, 5.0),
            (2 * MS, 2.8),
            (4 * MS, 5.0),
        ],
    );
    let found = run(&short_then_held);
    let [low] = supplies(&found)[..] else {
        panic!("expected one supply_low: {found:?}");
    };
    assert!((low.voltage - 2.8).abs() < 1e-6, "{}", low.voltage);
    assert_eq!(low.over_ps, Some(2 * MS + 100 * NS));

    let held_then_short = dht_steps(
        6 * MS,
        5.0,
        &[
            (MS, 2.8),
            (3 * MS, 5.0),
            (4 * MS, 1.5),
            (4 * MS + 100 * NS, 5.0),
        ],
    );
    let found = run(&held_then_short);
    let [low] = supplies(&found)[..] else {
        panic!("expected one supply_low: {found:?}");
    };
    assert!((low.voltage - 2.8).abs() < 1e-6, "{}", low.voltage);
    assert_eq!(low.over_ps, Some(2 * MS + 100 * NS));
}

/// PB5 on the line of a display module whose rail its own 3.3 V regulator holds, with `program`
/// on the chip. The panel sleeps, so its rail climbs with what comes in through the module's
/// 4.7 kohm pull-up. `RES` hangs on the rail behind another.
fn display_module(program: &str) -> serde_json::Value {
    let mut netlist = rated();
    netlist["parts"]
        .as_array_mut()
        .unwrap()
        .retain(|part| part["name"] != "r1");
    let value = |value: f64, unit: &str| serde_json::json!({ "value": value, "unit": unit });
    let parts = serde_json::json!([
        {
            "name": "oled__u1", "kind": "linear_regulator",
            "pins": { "in": "vcc", "out": "vdd", "gnd": "gnd" },
            "output_voltage": value(3.3, "V"), "line_regulation": value(0.00165, "1"),
            "output_resistance": value(0.6, "ohm"), "dropout_voltage": value(0.001, "V"),
            "dropout_resistance": value(2.5, "ohm"), "current_limit": value(0.2, "A"),
            "quiescent_current": value(1e-6, "A"), "ground_current_ratio": value(0.0, "1"),
            "ratings": { "current": null, "power": null }
        },
        {
            "name": "oled__display", "kind": "ssd1306",
            "pins": { "VDD": "vdd", "VSS": "gnd", "SCL": "scl", "SDA": "pb5", "RES": "res" },
            "address": 60, "low_drop": value(0.0, "V"), "low_resistance": value(133.0, "ohm"),
            "input_threshold": { "low": value(0.2, "1"), "high": value(0.8, "1") },
            "ratings": { "rail_margin": value(0.3, "V"), "supply_voltage": value(4.0, "V") }
        },
        resistor("oled__r1", "vdd", "pb5", 4.7e3),
        resistor("oled__r2", "vdd", "scl", 4.7e3),
        resistor("oled__r3", "vdd", "res", 4.7e3),
        resistor("oled__load", "vdd", "gnd", 1e6)
    ]);
    add(&mut netlist, &["vdd", "scl", "res"], parts);
    chip(&mut netlist)["firmware"] = program.into();
    netlist
}

/// An `led` or a `diode` that drops 0.6 V to 0.9 V at the few microamps a sleeping panel draws.
fn junction(kind: &str, anode: &str, cathode: &str) -> serde_json::Value {
    let value = |value: f64, unit: &str| serde_json::json!({ "value": value, "unit": unit });
    let emission = if kind == "led" { 1.7 } else { 1.0 };
    serde_json::json!({
        "name": "d9", "kind": kind, "pins": { "anode": anode, "cathode": cathode },
        "saturation_current": value(1e-14, "A"), "emission_coefficient": value(emission, "1"),
        "series_resistance": value(1.0, "ohm"), "ratings": { "current": null, "power": null }
    })
}

/// `rjmp .-2`: every pin off.
const PINS_OFF: &str = ":02000000FFCF30\n:00000001FF\n";
/// `ldi r16,0x20`, `out PORTB,r16`, `rjmp .-2`: PB5 an input with its pull-up on.
const PB5_PULLED_UP: &str = ":0600000000E205B9FFCF8C\n:00000001FF\n";
/// `ldi r16,0x20`, `out PORTB,r16`, `out DDRB,r16`, `rjmp .-2`: PB5 an output, high.
const PB5_HIGH: &str = ":0800000000E205B904B9FFCFCD\n:00000001FF\n";

/// The group of the warning on the module's supply pin, which reaches over its 4 V.
fn rail_group(netlist: &serde_json::Value) -> Group {
    let found = run(netlist);
    let vdd = found
        .iter()
        .find(|d| d.code() == "rating.voltage" && d.refs()[0].to_string().ends_with(".VDD"));
    vdd.unwrap_or_else(|| panic!("no warning on VDD: {found:?}"))
        .group()
}

/// Only the chip's own pull-up, or a resistor of a pull-up's size, lifts the rail.
#[test]
fn a_module_s_rail_that_only_pull_ups_lift_is_a_margin_warning() {
    let found = run(&display_module(PB5_PULLED_UP));
    assert_eq!(refs(&found), ["rating.voltage #oled__display.pin.VDD"]);
    assert_eq!(found[0].group(), Group::Margin);
    let json = serde_json::to_value(&found[0]).unwrap();
    assert_eq!(json["data"]["pulled_up"], true);
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("above its 4 V rating"), "{message}");

    let mut outside = display_module(PINS_OFF);
    add(
        &mut outside,
        &[],
        serde_json::json!([resistor("r9", "vcc", "scl", 4.7e3)]),
    );
    assert_eq!(rail_group(&outside), Group::Margin);
}

/// A small resistor in series with the pull-up changes nothing, on either side of it, and neither
/// does a diode the board's own supply comes in through.
#[test]
fn a_pull_up_s_place_on_the_way_to_a_module_s_rail_does_not_matter() {
    for [first, second] in [[4.7e3, 100.0], [100.0, 4.7e3]] {
        let mut netlist = display_module(PINS_OFF);
        let parts = serde_json::json!([
            resistor("r8", "vcc", "x", first),
            resistor("r9", "x", "scl", second)
        ]);
        add(&mut netlist, &["x"], parts);
        assert_eq!(rail_group(&netlist), Group::Margin, "{first} ohm first");
    }
    let mut behind = display_module(PINS_OFF);
    part(&mut behind, "v1")["pins"]["p"] = "usb".into();
    let parts = serde_json::json!([
        junction("diode", "usb", "vcc"),
        resistor("r9", "vcc", "scl", 1e3)
    ]);
    add(&mut behind, &["usb"], parts);
    assert_eq!(rail_group(&behind), Group::Margin);
}

/// A pin that drives high, with or without a resistor, a wire, a smaller
/// resistor than a pull-up, one straight to the rail and a second supply each stay a build problem, beside the
/// chip's own pull-up too.
#[test]
fn a_module_s_rail_that_anything_else_lifts_stays_a_build_problem() {
    assert_eq!(rail_group(&display_module(PB5_HIGH)), Group::BuildProblem);
    let mut behind = display_module(PB5_HIGH);
    part(&mut behind, "oled__display")["pins"]["SDA"] = "sda".into();
    part(&mut behind, "oled__r1")["pins"]["b"] = "sda".into();
    add(
        &mut behind,
        &["sda"],
        serde_json::json!([resistor("r9", "pb5", "sda", 2.2e3)]),
    );
    assert_eq!(rail_group(&behind), Group::BuildProblem);
    for part in [
        resistor("r9", "vcc", "scl", 0.1),
        resistor("r9", "vcc", "scl", 680.0),
        resistor("r9", "vcc", "vdd", 4.7e3),
        source("v9", "scl", "gnd", 4.8),
    ] {
        let mut wrong = display_module(PB5_PULLED_UP);
        add(&mut wrong, &[], serde_json::json!([part]));
        assert_eq!(rail_group(&wrong), Group::BuildProblem, "{part}");
    }
}

/// An LED, a diode or a transistor on the line stays a build problem on either side of a resistor
/// of a pull-up's size.
#[test]
fn a_module_s_rail_behind_more_than_resistors_stays_a_build_problem() {
    for kind in ["led", "diode"] {
        for parts in [
            [resistor("r9", "vcc", "x", 1e3), junction(kind, "x", "scl")],
            [junction(kind, "vcc", "x"), resistor("r9", "x", "scl", 1e3)],
        ] {
            let mut wrong = display_module(PINS_OFF);
            add(&mut wrong, &["x"], serde_json::json!(parts));
            assert_eq!(rail_group(&wrong), Group::BuildProblem, "{parts:?}");
        }
    }
    // On a line below the rail, while the chip's pull-up on the other one lifts it.
    let mut low = display_module(PB5_PULLED_UP);
    let parts = serde_json::json!([
        resistor("r8", "x", "gnd", 1e3),
        junction("diode", "x", "scl"),
        resistor("r9", "scl", "gnd", 1e6)
    ]);
    add(&mut low, &["x"], parts);
    assert_eq!(rail_group(&low), Group::BuildProblem);
    // A level shifter the wrong way round: its own pull-up to 5 V on the module's side.
    let fixture = "packages/engine/tests/circuit/fixtures/nmos-off/netlist.json";
    let mut shifter: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(repo(fixture)).unwrap()).unwrap();
    let mut nmos = part(&mut shifter, "m1").clone();
    nmos["pins"] = serde_json::json!({ "drain": "x", "gate": "vcc", "source": "scl" });
    let mut wrong = display_module(PINS_OFF);
    let parts = serde_json::json!([
        resistor("r8", "vcc", "scl", 1e4),
        nmos,
        resistor("r9", "low", "x", 1e4),
        source("v9", "low", "gnd", 3.3)
    ]);
    add(&mut wrong, &["x", "low"], parts);
    assert_eq!(rail_group(&wrong), Group::BuildProblem);
}
