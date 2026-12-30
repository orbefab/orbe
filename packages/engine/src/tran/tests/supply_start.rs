//! Every catalog chip at every steady supply from 0.2 V to over its minimum either starts or
//! gives `rating.supply_low`. A part that does neither would be silent for no reason a maker
//! could see. And no supply, however weak, has one switch on and off faster than a circuit can.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use jsonc_parser::{ParseOptions, parse_to_serde_value};
use serde_json::{Value, json};

use super::spi::jedec_id_program;
use crate::active::{Actives, SupplyGate};
use crate::blob::Blobs;
use crate::chip::State;
use crate::diagnostic::Diagnostic;
use crate::mna::Solver;
use crate::name::Ref;
use crate::netlist::parse_with;
use crate::newton::{Circuit, Conditions, Iterate};
use crate::op;
use crate::ratings::{SUPPLY_UNPOWERED_V, least_quiet_supply};
use crate::session::{BUDGET, Budget};
use crate::tran::Rows;

/// How a chip shows that its supply started it.
#[derive(Clone, Copy)]
enum Start {
    /// Its model has no supply level. It runs at any supply.
    Always,
    /// The supply gate the host keeps for it, and the watches named here, each high.
    Gate(&'static [usize]),
    /// The watches named here, each high.
    Watches(&'static [usize]),
    /// Its watches from this one from the end on, each high.
    Last(usize),
    /// Its sampled supply at or over this.
    Sampled(f64),
}

/// How the chip of `kind` starts, or `None` for a kind that is no chip with a supply.
fn start(kind: &str) -> Option<Start> {
    use crate::device::*;
    Some(match kind {
        // Its brown-out level and its power-on reset.
        "atmega328p" => Start::Last(2),
        "esp32s3" => Start::Last(1),
        // Its supply's level, and each of its brown-out detector's, all below it.
        "esp32" => Start::Last(1 + orbe_espressif::esp32::BROWN_OUT_V.len()),
        "ahct125" => Start::Gate(&[ahct125::model::WATCH_SUPPLY]),
        "bmp280" | "bme280" => {
            Start::Watches(&[bmp280::model::WATCH_VDD_MIN, bmp280::model::WATCH_VDDIO_MIN])
        }
        "dht22" => Start::Gate(&[dht22::model::WATCH_SUPPLY]),
        "ds18b20" | "hc_sr04" | "sd_card" => Start::Gate(&[]),
        "hc595" => Start::Gate(&[hc595::model::WATCH_SUPPLY]),
        "hc_sr501" => Start::Gate(&[hc_sr501::model::WATCH_SUPPLY]),
        "hd44780" => Start::Gate(&[hd44780::model::WATCH_VDD]),
        "hd44780_i2c" => Start::Watches(&[hd44780::model::backpack::WATCH_VDD]),
        "max7219" => Start::Gate(&[max7219::model::WATCH_SUPPLY]),
        "mpu6050" => Start::Watches(&[
            mpu6050::model::WATCH_VDD_MIN,
            mpu6050::model::WATCH_VLOGIC_MIN,
        ]),
        "sg90" => Start::Sampled(sg90::model::FLOOR_V),
        "sh1106" | "ssd1306" => Start::Watches(&[ssd1306::model::WATCH_VDD]),
        "st7789" | "ili9341" | "gc9a01" => Start::Watches(&[tft::model::WATCH_VCC]),
        "ws2812" => Start::Gate(&[ws2812::model::WATCH_SUPPLY]),
        // Its latch has no supply level: RESET is read over GND, and OUT follows VCC at any volts.
        "ne555" => Start::Always,
        "qmi8658" => Start::Watches(&[
            mpu6050::model::qmi8658::WATCH_VDD_MIN,
            mpu6050::model::qmi8658::WATCH_VDDIO_MIN,
        ]),
        "axp2101" => Start::Watches(&[axp2101::model::WATCH_VSYS]),
        "ds3231" => Start::Watches(&[ds3231::model::WATCH_VCC_MIN]),
        "hx711" => Start::Gate(&[hx711::model::WATCH_SUPPLY]),
        "ir_receiver" => Start::Gate(&[]),
        "neo6m" => Start::Watches(&[neo6m::model::WATCH_SUPPLY]),
        "cst9217" => Start::Watches(&[cst816::model::cst9217::WATCH_VCC_MIN]),
        "cst816" | "st77916" | "co5300" | "quadrature_encoder" | "detent_knob" => Start::Always,
        "analog_temp_sensor" | "capacitor" | "changeover_switch" | "contact" | "dc_motor"
        | "diode" | "h_bridge" | "inductor" | "led" | "linear_regulator" | "load_cell" | "nmos"
        | "npn" | "op_amp" | "pmos" | "pnp" | "potentiometer" | "relay" | "resistor" | "switch"
        | "voltage_source" | "zener" | "ir_remote" => {
            return None;
        }
        _ => panic!("say how a {kind} starts"),
    })
}

/// Drops what only a scene reads. A switch point keeps its `typical`.
fn strip(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.remove("source");
            map.remove("pin_capacitance");
            for (name, value) in map.iter_mut() {
                strip(value);
                if let Value::Object(limit) = value
                    && !matches!(name.as_str(), "low" | "high")
                {
                    limit.remove("typical");
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(strip),
        _ => {}
    }
}

/// The ROM and the flash of a classic ESP32, which starts from the bootloader, the partition table
/// and a sketch that blinks.
fn esp32_blink(blobs: &mut Blobs) -> [Value; 2] {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut blob = |file: &str| {
        let path = root.join(file);
        let bytes = std::fs::read(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()));
        json!({ "bytes": bytes.len(), "sha256": blobs.add(bytes.into()).to_string() })
    };
    let rom = blob("packages/scene/rom/esp32_rev300_rom.elf");
    let flash = [
        (0x1000, "bootloader.bin"),
        (0x8000, "partitions.bin"),
        (0x1_0000, "blink/blink.ino.bin"),
    ]
    .map(|(offset, file)| {
        let mut region = blob(&format!(
            "packages/socs/espressif/tests/fixtures/esp32/{file}"
        ));
        region["offset"] = json!(offset);
        region
    });
    [rom, json!({ "flash": flash })]
}

/// The catalog's chips with a supply: each part's name, its engine part on nets of its own
/// pins' names, and how it starts.
fn catalog(blobs: &mut Blobs) -> Vec<(String, Value, Start)> {
    let parts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../parts");
    let elf = jedec_id_program().elf();
    let firmware = json!({ "elf": { "bytes": elf.len(), "sha256": format!("{}", blobs.add(Arc::from(elf))) } });
    let [esp32_rom, esp32_firmware] = esp32_blink(blobs);
    let mut found = Vec::new();
    for folder in std::fs::read_dir(parts).unwrap() {
        let folder = folder.unwrap();
        let Ok(text) = std::fs::read_to_string(folder.path().join("part.jsonc")) else {
            continue;
        };
        let mut part = parse_to_serde_value::<Value>(&text, &ParseOptions::default()).unwrap();
        strip(&mut part);
        let Some(model) = part.get("model").cloned() else {
            continue;
        };
        let models = if model.get("kind").is_some() {
            vec![model]
        } else {
            model.as_object().unwrap().values().cloned().collect()
        };
        for mut chip in models {
            let kind = chip["kind"].as_str().unwrap().to_string();
            let Some(start) = start(&kind) else {
                continue;
            };
            // A microcontroller's `pins` name only the ones its package calls otherwise. An
            // ESP32 may leave any pin but its supply out, and its reset pin then holds nothing.
            let own = chip.get("pins").and_then(Value::as_object);
            let package = part["pins"].as_object().unwrap();
            let pins: serde_json::Map<String, Value> = own
                .into_iter()
                .flat_map(|own| own.keys())
                .chain(package.keys().filter(|&pin| {
                    let named = own.is_some_and(|own| own.values().any(|name| name == pin));
                    match kind.as_str() {
                        "atmega328p" => !named,
                        "esp32" | "esp32s3" => matches!(pin.as_str(), "VCC" | "GND"),
                        _ => false,
                    }
                }))
                .map(|pin| (pin.clone(), pin.to_lowercase().into()))
                .collect();
            chip["pins"] = pins.into();
            chip["name"] = "u1".into();
            // What a scene sets when the maker says nothing.
            for param in part
                .get("params")
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|all| all.values())
            {
                let field = param["sets"]
                    .as_str()
                    .and_then(|sets| sets.strip_prefix('/'))
                    .filter(|field| !field.contains('/'));
                let (Some(field), default) = (field, &param["default"]) else {
                    continue;
                };
                if let Some(on) = default.as_bool() {
                    // A live one is an input that may change as time runs, on from the start here.
                    chip[field] = if param["live"] == true {
                        json!({ "value": f64::from(on), "unit": "1" })
                    } else {
                        default.clone()
                    };
                } else if let Some(number) = default.as_f64() {
                    chip[field] = if param["unit"] == "s" {
                        json!({ "value": (number * 1e12) as u64, "unit": "ps" })
                    } else {
                        json!({ "value": default, "unit": param["unit"] })
                    };
                }
            }
            match kind.as_str() {
                "esp32s3" => chip["firmware"] = firmware.clone(),
                "esp32" => {
                    chip["rom"] = esp32_rom.clone();
                    chip["firmware"] = esp32_firmware.clone();
                }
                // `rjmp .-2`.
                "atmega328p" => {
                    chip["firmware"] = ":02000000FFCF30\n:00000001FF\n".into();
                }
                "hc_sr501" => chip["motion"] = json!({ "value": 0.0, "unit": "1" }),
                _ => {}
            }
            found.push((folder.file_name().into_string().unwrap(), chip, start));
        }
    }
    found
}

/// `chip` with `pin` at `volts` and every other supply pin at 1.1 times `min`, its other pins on
/// 100 kohm to ground.
fn bench(chip: &Value, supplies: &[(String, f64)], pin: &str, volts: f64) -> Value {
    let mut chip = chip.clone();
    let mut nets = BTreeSet::from(["gnd".to_string()]);
    let mut parts = Vec::new();
    for (name, net) in chip["pins"].as_object_mut().unwrap() {
        if name.starts_with("GND") || name == "VSS" || name == "AGND" {
            *net = "gnd".into();
            continue;
        }
        nets.insert(name.to_lowercase());
        let net = net.clone();
        parts.push(match supplies.iter().find(|(supply, _)| supply == name) {
            Some((supply, min)) => json!({
                "name": format!("v_{}", name.to_lowercase()), "kind": "voltage_source",
                "pins": { "p": net, "n": "gnd" },
                "voltage": { "unit": "V", "value": if supply == pin { volts } else { 1.1 * min } },
            }),
            None => json!({
                "name": format!("r_{}", name.to_lowercase()), "kind": "resistor",
                "pins": { "a": net, "b": "gnd" },
                "resistance": { "value": 1e5, "unit": "ohm" }, "ratings": { "power": null },
            }),
        });
    }
    parts.push(chip);
    json!({
        "version": 1, "seed": 0, "analysis": { "op": {} }, "ground": "gnd",
        "nets": nets, "parts": parts,
        "world": {
            "temperature": { "value": 25.0, "unit": "degC" },
            "humidity": { "value": 50.0, "unit": "%RH" },
            "pressure": { "value": 101_325.0, "unit": "Pa" },
        },
    })
}

/// Whether the chip's supply started it at t = 0, and the pins `rating.supply_low` names.
fn settled(netlist: &Value, blobs: &Blobs, start: Start) -> (bool, Vec<String>) {
    let netlist = parse_with(netlist.to_string().as_bytes(), blobs)
        .unwrap_or_else(|found| panic!("{found:?}\n{netlist}"));
    let circuit = Circuit::new(netlist.clone()).unwrap();
    let cores = Actives::power_on(&circuit);
    let settled = op::settle(
        &circuit,
        &mut Solver::new(&circuit.layout),
        Conditions::NOMINAL,
        Iterate::initial(&circuit),
        None,
        circuit.power_on(),
        &cores,
        &[],
        None,
        op::OP_BUDGET,
    )
    .unwrap();
    let levels = settled.levels.of(circuit.active_watches(0));
    let gate = circuit.gate_states()[0].map(|slot| settled.chips[slot]);
    let on = |watches: &[usize]| watches.iter().all(|&watch| levels[watch]);
    let started = match start {
        Start::Always => true,
        Start::Gate(watches) => {
            matches!(gate, Some(State::Supply(SupplyGate { on: true, .. }))) && on(watches)
        }
        Start::Watches(watches) => gate.is_none() && on(watches),
        Start::Last(count) => levels[levels.len() - count..].iter().all(|&level| level),
        Start::Sampled(floor) => {
            circuit.actives[0].samples[0].at(&settled.iterate.solution) >= floor
        }
    };
    let mut found = Vec::new();
    op::run(&netlist, &mut found);
    let warned = found
        .iter()
        .filter_map(|found| match found {
            Diagnostic::RatingSupplyLow(low) => match &low.pin {
                Ref::Pin(_, pin) => Some(pin.as_str().to_string()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    (started, warned)
}

/// From 0.2 V, each 0.1 V to under the minimum, then each 1 mV from 2 % under it to 1 % over it,
/// and a microvolt each side of the least supply that gives no warning.
fn sweep(min: f64) -> Vec<f64> {
    let quiet = least_quiet_supply(min);
    (2..)
        .map(|tenth| f64::from(tenth) * 0.1)
        .take_while(|&volts| volts < 0.98 * min)
        .chain(
            (0..)
                .map(|step| 0.98 * min + f64::from(step) * 1e-3)
                .take_while(|&volts| volts < 1.01 * min),
        )
        .chain([quiet - 1e-6, quiet, quiet + 1e-6, min])
        .collect()
}

/// Each supply pin `rating.supply_low` judges on `chip`, with its minimum.
fn supply_mins(chip: &Value, blobs: &Blobs) -> Vec<(String, f64)> {
    let plain = parse_with(bench(chip, &[], "", 0.0).to_string().as_bytes(), blobs)
        .unwrap_or_else(|found| panic!("{chip}: {found:?}"));
    let rated = plain
        .parts()
        .find_map(|(_, part)| match &part.model {
            crate::netlist::Model::Chip(chip) => crate::chip::pin_ratings(chip),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{chip} has ratings"));
    let mins = rated.supply_mins.iter();
    mins.map(|min| (min.pin.to_string(), min.min)).collect()
}

#[test]
fn every_chip_starts_or_says_its_supply_is_low() {
    let mut blobs = Blobs::new();
    let catalog = catalog(&mut blobs);
    assert!(catalog.len() >= 24, "{} chips", catalog.len());
    let mut silent = Vec::new();
    for (part, chip, start) in &catalog {
        if matches!(start, Start::Always) {
            continue;
        }
        let supplies = supply_mins(chip, &blobs);
        if supplies.is_empty() {
            silent.push(format!("{part} names no least supply"));
        }
        for (pin, min) in &supplies {
            let mut quiet: Vec<f64> = sweep(*min)
                .into_iter()
                .filter(|&volts| {
                    let (started, warned) =
                        settled(&bench(chip, &supplies, pin, volts), &blobs, *start);
                    !started && !warned.contains(pin)
                })
                .collect();
            quiet.sort_by(f64::total_cmp);
            if let (Some(low), Some(high)) = (quiet.first(), quiet.last()) {
                silent.push(format!(
                    "{part} {pin}, least {min} V: silent {low} to {high} V"
                ));
            }
        }
    }
    silent.sort();
    assert!(silent.is_empty(), "{}", silent.join("\n"));
}

/// `bench` for `stop_ps`, with `ohm` between the source of `pin` and the chip, and `farad` across
/// the chip's side of it.
fn weak(chip: &Value, supplies: &[(String, f64)], at: (&str, f64), ohm: f64, farad: f64) -> Value {
    let (pin, volts) = at;
    let mut netlist = bench(chip, supplies, pin, volts);
    netlist["analysis"] = json!({ "transient": {
        "stop_ps": WEAK_PS, "max_step_ps": WEAK_PS / 10, "grid_ps": WEAK_PS / 10,
    } });
    netlist["nets"].as_array_mut().unwrap().push("feed".into());
    let parts = netlist["parts"].as_array_mut().unwrap();
    let name = format!("v_{}", pin.to_lowercase());
    let source = parts.iter_mut().find(|part| part["name"] == *name).unwrap();
    let net = std::mem::replace(&mut source["pins"]["p"], "feed".into());
    parts.push(json!({
        "name": "r_feed", "kind": "resistor", "pins": { "a": "feed", "b": net },
        "resistance": { "value": ohm, "unit": "ohm" }, "ratings": { "power": null },
    }));
    if farad > 0.0 {
        parts.push(json!({
            "name": "c_feed", "kind": "capacitor", "pins": { "a": net, "b": "gnd" },
            "capacitance": { "value": farad, "unit": "F" }, "initial": null,
        }));
    }
    netlist
}

const WEAK_PS: u64 = 200_000;

/// The steps a chip may take in [`WEAK_PS`] on a weak supply. One that turns on and off at each
/// picosecond takes 200 000. A supply gate that closes 16 times in a row ends the run at about
/// 50, and a chip that runs from power-on stops for its own work.
const WEAK_STEPS: usize = 1_000;

/// On a supply behind each decade of resistance up to an open switch's 100 Mohm, bare and with
/// 1 uF, every chip starts, none switches on and off at the solver's pace, and one its supply
/// cannot carry says so.
#[test]
fn no_chip_chatters_on_a_supply_too_weak_for_it() {
    let mut blobs = Blobs::new();
    let mut wrong = Vec::new();
    for (part, chip, start) in catalog(&mut blobs) {
        if matches!(start, Start::Always) {
            continue;
        }
        let supplies = supply_mins(&chip, &blobs);
        for (pin, min) in &supplies {
            let ohms = (0..=8).map(|exponent| libm::exp10(f64::from(exponent)));
            let cases = ohms.flat_map(|ohm| {
                [1.002, 1.05, 1.5].map(|over| [(ohm, over * min, 0.0), (ohm, over * min, 1e-6)])
            });
            wrong.extend(cases.flatten().find_map(|(ohm, volts, farad)| {
                let netlist = weak(&chip, &supplies, (pin, volts), ohm, farad);
                let netlist = parse_with(netlist.to_string().as_bytes(), &blobs)
                    .unwrap_or_else(|found| panic!("{part}: {found:?}\n{netlist}"));
                let found = crate::simulate_steps(&netlist);
                let codes = || found.diagnostics().iter().map(Diagnostic::code);
                let case = format!("{part} {pin} at {volts:.4} V through {ohm} ohm, {farad} F");
                let Some(trace) = found.trace() else {
                    let codes: Vec<_> = codes().collect();
                    return Some(format!("{case}: does not start, {codes:?}"));
                };
                let rail = format!("#net.{}", pin.to_lowercase());
                let rail = (trace.columns().iter())
                    .position(|column| column.to_string() == rail)
                    .unwrap_or_else(|| panic!("{part} has no {rail}"));
                let least = (trace.column(rail).iter()).fold(f64::INFINITY, |a, &b| a.min(b));
                let said =
                    codes().any(|code| matches!(code, "rating.supply_low" | "chip.supply_cycling"));
                // A supply at 0.1 V or less counts as switched off, and is silent.
                let low = least > SUPPLY_UNPOWERED_V && least < least_quiet_supply(*min) - 1e-5;
                let steps = trace.time().len();
                if steps > WEAK_STEPS {
                    Some(format!("{case}: {steps} steps"))
                } else if low && !said {
                    Some(format!("{case}: silent at {least} V"))
                } else {
                    None
                }
            }));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The supply rises to 0.8 V over the part's minimum and falls back to 0 V, through a resistance
/// its draw drops millivolts to volts across. The part starts once and stops once.
#[test]
fn a_supply_ramped_through_a_series_resistance_switches_a_chip_once() {
    const STEP_PS: u64 = crate::netlist::MIN_GAP_PS;
    let mut blobs = Blobs::new();
    let catalog = catalog(&mut blobs);
    for (part, pin, ohms) in [
        ("hd44780-1602-i2c", "VCC", [0.1, 1.0, 10.0]),
        ("mpu6050", "VDD", [1e3, 1e4, 1e5]),
        ("bmp280", "VDD", [1e4, 1e5, 1e6]),
        ("bme280", "VDD", [1e4, 1e5, 1e6]),
    ] {
        let (_, chip, _) = catalog.iter().find(|(name, ..)| name == part).unwrap();
        let supplies = supply_mins(chip, &blobs);
        let min = supplies.iter().find(|(name, _)| name == pin).unwrap().1;
        let up = ((min + 0.8) / 0.02).ceil() as u64;
        let events: Vec<Value> = (1..=2 * up)
            .map(|k| {
                let volts = 0.02 * k.min(2 * up - k) as f64;
                json!({ "t_ps": k * STEP_PS, "level": { "value": volts, "unit": "V" } })
            })
            .collect();
        for ohm in ohms {
            let mut netlist = weak(chip, &supplies, (pin, 0.0), ohm, 0.0);
            netlist["analysis"]["transient"]["stop_ps"] = json!((2 * up + 1) * STEP_PS);
            let source = format!("v_{}", pin.to_lowercase());
            let mut parts = netlist["parts"].as_array_mut().unwrap().iter_mut();
            parts.find(|part| part["name"] == *source).unwrap()["voltage"] = json!({
                "kind": "steps", "initial": { "value": 0.0, "unit": "V" }, "events": events,
            });
            let netlist = parse_with(netlist.to_string().as_bytes(), &blobs)
                .unwrap_or_else(|found| panic!("{part}: {found:?}"));
            let found = crate::simulate_steps(&netlist);
            let steps = found.trace().expect("a transient trace").time().len();
            assert!(steps < 40 * up as usize, "{part}, {ohm} ohm: {steps} steps");
        }
    }
}

/// An SG90 holds at 5 mA, enough to pull a weak supply back under the 3.0 V it follows from. Were
/// that draw to stop there, a capacitor on the supply would switch it at every picosecond and the
/// run would not end. The supply starts charged, or ramps up to 3.8 V and down over 21 ms.
#[test]
fn a_servo_on_a_weak_supply_with_a_capacitor_does_not_chatter() {
    const MS: u64 = 1_000_000_000;
    let mut blobs = Blobs::new();
    let catalog = catalog(&mut blobs);
    let (_, chip, _) = (catalog.iter().find(|(name, ..)| name == "servo-sg90")).unwrap();
    let supplies = supply_mins(chip, &blobs);
    let ramp: Vec<Value> = (1..=210u64)
        .map(|k| {
            let volts = 3.8 * k.min(210 - k) as f64 / 105.0;
            json!({ "t_ps": k * MS / 10, "level": { "value": volts, "unit": "V" } })
        })
        .collect();
    let ramp = json!({
        "kind": "steps", "initial": { "value": 0.0, "unit": "V" }, "events": ramp,
    });
    let steady = |volts: f64| json!({ "value": volts, "unit": "V" });
    let mut stuck = Vec::new();
    for (volts, ohm, farad, stop) in [
        (steady(3.3), 100.0, 1e-6, 10 * MS),
        (steady(5.0), 1e3, 1e-7, 10 * MS),
        (steady(5.0), 1e3, 1e-6, 10 * MS),
        (ramp.clone(), 100.0, 1e-6, 22 * MS),
        (ramp, 1e3, 1e-6, 22 * MS),
    ] {
        let mut netlist = weak(chip, &supplies, ("VCC", 0.0), ohm, farad);
        netlist["analysis"]["transient"] =
            json!({ "stop_ps": stop, "max_step_ps": MS, "grid_ps": MS });
        let mut parts = netlist["parts"].as_array_mut().unwrap().iter_mut();
        parts.find(|part| part["name"] == "v_vcc").unwrap()["voltage"] = volts.clone();
        let netlist = parse_with(netlist.to_string().as_bytes(), &blobs)
            .unwrap_or_else(|found| panic!("{found:?}\n{netlist}"));
        let budget = Budget {
            steps: 20_000,
            ..BUDGET
        };
        let (found, _) = crate::simulate_budget(&netlist, Rows::Grid, budget);
        let codes: Vec<&str> = found.diagnostics().iter().map(Diagnostic::code).collect();
        let kind = volts["kind"].as_str().unwrap_or("steady");
        // At 100 ohm the ramp carries the 5 mA past 3.0 V and back, a normal power cycle.
        if codes.contains(&"solver.step_limit") || !codes.iter().any(|c| c.ends_with("supply_low"))
        {
            stuck.push(format!("{kind}, {ohm} ohm, {farad} F: {codes:?}"));
        }
    }
    assert!(stuck.is_empty(), "{}", stuck.join("\n"));
}

/// The start level is where the rating rounds a supply to the minimum. Under a minimum that rounds
/// to a power of ten the digit is finer, and the level sits a little lower than it has to.
#[test]
fn the_least_quiet_supply_is_where_the_rating_goes_quiet() {
    use crate::diagnostic::significant;
    for min in [
        1.2, 1.65, 1.71, 2.0, 2.375, 2.7, 3.0, 3.3, 3.7, 4.5, 9.99, 12.0,
    ] {
        let quiet = least_quiet_supply(min);
        assert!(
            significant(quiet + 1e-9) >= significant(min),
            "{min}: {quiet}"
        );
        assert!(
            significant(quiet - 1e-9) < significant(min),
            "{min}: {quiet}"
        );
    }
    assert!((least_quiet_supply(10.0) - 9.95).abs() < 1e-9);
}
