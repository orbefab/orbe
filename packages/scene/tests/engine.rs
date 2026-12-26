//! The first-target netlist runs in the engine with the button pressed from 116 ms to 216 ms,
//! and lights the LED to the values measured with the Nano's 5V pin one USB diode drop under 5 V.

use orbe_model::Time;

use orbe_engine::netlist::Contact;

use crate::common;

use orbe_engine::blob::Blobs;
use orbe_engine::name::{Name, Ref};

use orbe_engine::{Input, Session, Setting, Status};
use orbe_scene::Files;

/// The values while pressed, with the Nano's 5V pin at 4.75 V behind its USB diode, to the
/// digits recorded then.
const D13_PRESSED_V: f64 = 4.40056561;
const LED1_PRESSED_A: f64 = 0.0112918673;

fn ms(ms: u64) -> Time {
    Time::from_ps(ms * 1_000_000_000)
}

fn read(session: &Session, r: &str) -> f64 {
    session
        .probe()
        .unwrap()
        .get(&r.parse::<Ref>().unwrap())
        .unwrap_or_else(|| panic!("no column {r}"))
        .get()
}

#[test]
fn pressing_the_button_lights_led1() {
    let project = common::project("nano-button");
    let netlist = orbe_scene::read(&Files::disk(), &project.path().join("scene.jsonc")).unwrap();
    let mut session = Session::open_json(netlist.json.as_bytes(), &Blobs::new()).unwrap();
    // The Nano starts the sketch 66 ms after power-on, so each moment is 66 ms past it.
    for (at, contact) in [(116, Contact::Closed), (216, Contact::Open)] {
        let input = Input {
            part: Name::new("btn1").unwrap(),
            at: ms(at),
            setting: Setting::Contact(contact),
        };
        session.apply(&input).unwrap();
    }

    assert_eq!(session.advance_to(ms(106)), Status::Running);
    let (d13_open, led1_open) = (read(&session, "#net.nano__D13"), read(&session, "#led1.i"));
    assert_eq!(session.advance_to(ms(166)), Status::Running);
    let (d13, led1, d2) = (
        read(&session, "#net.nano__D13"),
        read(&session, "#led1.i"),
        read(&session, "#net.nano__D2"),
    );
    assert_eq!(session.advance_to(ms(266)), Status::Running);
    let (d13_released, led1_released) =
        (read(&session, "#net.nano__D13"), read(&session, "#led1.i"));
    let diagnostics: Vec<String> = session
        .diagnostics()
        .iter()
        .map(|d| serde_json::to_string(d).unwrap())
        .collect();

    println!("106 ms: D13 {d13_open} V, led1 {led1_open} A");
    println!("166 ms: D13 {d13} V, D2 {d2} V, led1 {led1} A");
    println!("266 ms: D13 {d13_released} V, led1 {led1_released} A");
    println!("diagnostics: {diagnostics:#?}");

    assert!(
        session.fault().is_none(),
        "the run faulted: {:?}",
        session.fault()
    );
    assert!(
        (d13 - D13_PRESSED_V).abs() < 5e-8,
        "D13 while pressed is {d13} V"
    );
    assert!(
        (led1 - LED1_PRESSED_A).abs() < 5e-11,
        "led1 while pressed is {led1} A"
    );
    assert!(
        d13_open < 1e-3 && led1_open < 1e-9,
        "the LED is lit before the press"
    );
    assert!(
        d13_released < 1e-3 && led1_released < 1e-9,
        "the LED is lit after the release"
    );
    let errors: Vec<&String> = diagnostics
        .iter()
        .filter(|d| d.contains("\"severity\":\"error\""))
        .collect();
    assert!(errors.is_empty(), "errors: {errors:?}");
}

/// The reader writes every finite whole number as a JSON integer. Each engine example netlist
/// that reads as written still reads with its whole numbers made integers, so every float field
/// those examples cover takes an integer.
#[test]
fn the_engine_reads_whole_numbers_as_integers() {
    fn integers(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Number(n) => {
                if let Some(f) = n
                    .as_f64()
                    .filter(|f| n.is_f64() && f.fract() == 0.0 && f.abs() < 9e15)
                {
                    *value = serde_json::json!(f as i64);
                }
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(integers),
            serde_json::Value::Object(map) => map.values_mut().for_each(integers),
            _ => {}
        }
    }
    let examples = common::repo().join("packages/engine/tests/circuits");
    let mut kinds = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(examples).unwrap() {
        let path = entry.unwrap().path().join("netlist.json");
        let Ok(text) = std::fs::read(&path) else {
            continue;
        };
        if orbe_engine::netlist::parse(&text).is_err() {
            continue;
        }
        let mut json: serde_json::Value = serde_json::from_slice(&text).unwrap();
        integers(&mut json);
        let changed = serde_json::to_vec(&json).unwrap();
        if let Err(found) = orbe_engine::netlist::parse(&changed) {
            panic!("{}: {found:?}", path.display());
        }
        for part in json["parts"].as_array().unwrap() {
            kinds.insert(part["kind"].as_str().unwrap().to_string());
        }
    }
    for kind in [
        "resistor",
        "capacitor",
        "led",
        "switch",
        "atmega328p",
        "voltage_source",
    ] {
        assert!(kinds.contains(kind), "no example covers {kind}: {kinds:?}");
    }
    println!("kinds read with integers: {kinds:?}");
}

/// Pressing the reset switch charges the 100 nF DTR auto-reset capacitor through the CH340G's
/// 300 ohm output resistance instead of an ideal 0 V source from the 5 V rail. Neither the Uno
/// (whose `c_reset` is simulated) nor a Nano with a 100 nF reset capacitor spikes the rail or
/// browns out the MCU; the MCU resets only through RESET.
#[test]
fn pressing_reset_does_not_spike_the_5v_rail_through_dtr() {
    // 1. Uno R3 compatible board (CH340G + simulated 100 nF c_reset).
    let uno_project = common::project("nano-button");
    std::fs::copy(
        common::repo().join("blocks/uno-button-led/scene.jsonc"),
        uno_project.path().join("scene.jsonc"),
    )
    .unwrap();
    let uno_netlist =
        orbe_scene::read(&Files::disk(), &uno_project.path().join("scene.jsonc")).unwrap();
    let mut uno = Session::open_json(uno_netlist.json.as_bytes(), &Blobs::new()).unwrap();

    // Advance past startup and press btn1 to prove the sketch is running.
    uno.apply(&Input {
        part: Name::new("btn1").unwrap(),
        at: ms(100),
        setting: Setting::Contact(Contact::Closed),
    })
    .unwrap();
    assert_eq!(uno.advance_to(ms(110)), Status::Running);
    assert!(read(&uno, "#led1.i") > 0.005, "sketch did not light led1");
    let v5_before = read(&uno, "#net.uno__5V");
    assert!(v5_before > 4.95, "uno 5V idle was {v5_before} V");

    // Press the Uno's reset switch at 110 ms and sample finely across the charge transient.
    let t_press_ps: u64 = 110 * 1_000_000_000;
    uno.apply(&Input {
        part: Name::new("uno__sw_reset").unwrap(),
        at: Time::from_ps(t_press_ps),
        setting: Setting::Contact(Contact::Closed),
    })
    .unwrap();
    let mut uno_min_v5 = f64::INFINITY;
    let mut uno_max_dtr_i = 0.0_f64;
    let mut uno_max_sw_i = 0.0_f64;
    let mut uno_max_usb_i = 0.0_f64;
    for dt_ns in [
        1_u64, 2, 5, 10, 20, 50, 100, 500, 1_000, 10_000, 100_000, 1_000_000,
    ] {
        assert_eq!(
            uno.advance_to(Time::from_ps(t_press_ps + dt_ns * 1_000)),
            Status::Running
        );
        uno_min_v5 = uno_min_v5.min(read(&uno, "#net.uno__5V"));
        uno_max_dtr_i = uno_max_dtr_i.max(read(&uno, "#uno__usb_serial__host_dtr.i").abs());
        uno_max_sw_i = uno_max_sw_i.max(read(&uno, "#uno__sw_reset.i").abs());
        uno_max_usb_i = uno_max_usb_i.max(read(&uno, "#usb__host.i").abs());
    }
    println!(
        "uno reset press: min 5V = {uno_min_v5:.6} V, max |dtr| = {uno_max_dtr_i:.6} A, max |sw_reset| = {uno_max_sw_i:.6} A, max |usb| = {uno_max_usb_i:.6} A"
    );
    assert!(
        uno_min_v5 > 4.95,
        "uno 5V dipped to {uno_min_v5} V on reset press"
    );
    assert!(
        uno_max_dtr_i > 0.010 && uno_max_dtr_i < 0.020,
        "uno DTR current was {uno_max_dtr_i} A (expected ~16.6 mA through 300 ohm)"
    );
    assert!(
        uno_max_usb_i < 0.100,
        "uno USB current spiked to {uno_max_usb_i} A"
    );
    assert!(
        read(&uno, "#net.uno__RESET") < 0.05,
        "RESET was not pulled low while sw_reset closed"
    );
    assert!(
        read(&uno, "#led1.i") < 1e-6,
        "MCU did not reset via RESET while sw_reset closed"
    );

    // Release reset and confirm RESET returns high with no supply/current warnings.
    uno.apply(&Input {
        part: Name::new("uno__sw_reset").unwrap(),
        at: ms(115),
        setting: Setting::Contact(Contact::Open),
    })
    .unwrap();
    assert_eq!(uno.advance_to(ms(125)), Status::Running);
    assert!(
        read(&uno, "#net.uno__RESET") > 4.5,
        "RESET did not return high after release"
    );
    let uno_diags: Vec<String> = uno
        .diagnostics()
        .iter()
        .map(|d| serde_json::to_string(d).unwrap())
        .collect();
    for code in ["rating.supply_low", "rating.current"] {
        assert!(
            uno_diags.iter().all(|d| !d.contains(code)),
            "uno emitted {code} on reset press: {uno_diags:#?}"
        );
    }

    // 2. Nano board (CH340G): host_dtr carries 300 ohm series_resistance, so even with a 100 nF
    // reset capacitor wired between DTR and RESET, pressing sw_reset cannot spike or brown out 5V.
    let nano_project = common::project("nano-button");
    let nano_netlist =
        orbe_scene::read(&Files::disk(), &nano_project.path().join("scene.jsonc")).unwrap();
    let mut nano_json: serde_json::Value = serde_json::from_str(&nano_netlist.json).unwrap();
    let dtr_part = nano_json["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "nano__usb_serial__host_dtr")
        .expect("nano__usb_serial__host_dtr");
    assert_eq!(dtr_part["series_resistance"]["value"].as_f64(), Some(300.0));
    assert_eq!(dtr_part["series_resistance"]["unit"].as_str(), Some("ohm"));
    let dtr_net = dtr_part["pins"]["p"].as_str().unwrap().to_string();
    nano_json["parts"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "nano__c_reset_probe",
            "kind": "capacitor",
            "pins": { "a": dtr_net, "b": "nano__RESET" },
            "capacitance": { "value": 1e-7, "unit": "F" },
            "initial": null
        }));
    let nano_bytes = serde_json::to_vec(&nano_json).unwrap();
    let mut nano = Session::open_json(&nano_bytes, &Blobs::new()).unwrap();
    assert_eq!(nano.advance_to(ms(100)), Status::Running);
    let nano_press_ps: u64 = 100 * 1_000_000_000;
    nano.apply(&Input {
        part: Name::new("nano__sw_reset").unwrap(),
        at: Time::from_ps(nano_press_ps),
        setting: Setting::Contact(Contact::Closed),
    })
    .unwrap();
    let mut nano_min_v5 = f64::INFINITY;
    let mut nano_max_dtr_i = 0.0_f64;
    let mut nano_max_usb_i = 0.0_f64;
    for dt_ns in [1_u64, 2, 5, 10, 20, 50, 100, 1_000, 10_000, 100_000] {
        assert_eq!(
            nano.advance_to(Time::from_ps(nano_press_ps + dt_ns * 1_000)),
            Status::Running
        );
        nano_min_v5 = nano_min_v5.min(read(&nano, "#net.nano__5V"));
        nano_max_dtr_i = nano_max_dtr_i.max(read(&nano, "#nano__usb_serial__host_dtr.i").abs());
        nano_max_usb_i = nano_max_usb_i.max(read(&nano, "#usb__host.i").abs());
    }
    println!(
        "nano reset press (with 100 nF c_reset): min 5V = {nano_min_v5:.6} V, max |dtr| = {nano_max_dtr_i:.6} A, max |usb| = {nano_max_usb_i:.6} A"
    );
    assert!(
        nano_min_v5 > 4.70,
        "nano 5V dipped to {nano_min_v5} V on reset press"
    );
    assert!(
        nano_max_dtr_i > 0.010 && nano_max_dtr_i < 0.020,
        "nano DTR current was {nano_max_dtr_i} A (expected ~15.8 mA through 300 ohm)"
    );
    assert!(
        nano_max_usb_i < 0.060,
        "nano USB current spiked to {nano_max_usb_i} A"
    );
    let nano_diags: Vec<String> = nano
        .diagnostics()
        .iter()
        .map(|d| serde_json::to_string(d).unwrap())
        .collect();
    for code in ["rating.supply_low", "rating.current"] {
        assert!(
            nano_diags.iter().all(|d| !d.contains(code)),
            "nano emitted {code} on reset press: {nano_diags:#?}"
        );
    }
}
