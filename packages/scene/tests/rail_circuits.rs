//! Random small circuits around a board whose I2C bus sits past its sensor's limit. Each tells the
//! same as it is and on its edges, whether or not the engine lets its bus send whole bytes.
//!
//! `RAIL_CIRCUITS=500` runs that many.

use orbe_engine::netlist::parse_with;
use serde_json::{Value, json};

use crate::common::in_parallel;
use crate::i2c_pull_ups::{armed, differ, keep_on_edges, module_json, told};

/// The first circuit. The 40 from here hold two that a looser rule let send whole bytes. One then
/// lost both its warnings, and the other counted up to 5% too much time over.
const FIRST: u64 = 361;

/// SplitMix64.
struct Random(u64);

impl Random {
    /// From 0 to 1.
    fn share(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn below(&mut self, n: usize) -> usize {
        (self.share() * n as f64) as usize
    }

    fn one_of<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }

    /// Between `low` and `high`, each decade as often, to three digits.
    fn value(&mut self, low: f64, high: f64) -> f64 {
        let value = low * libm::exp(self.share() * libm::log(high / low));
        format!("{value:.2e}").parse().unwrap()
    }
}

fn value(value: f64, unit: &str) -> Value {
    json!({ "value": value, "unit": unit })
}

/// Parts beside the board's, each under a name of its own.
struct Beside {
    parts: Vec<Value>,
}

impl Beside {
    fn add(&mut self, kind: &str, pins: Value, rest: Value) {
        let mut part =
            json!({ "name": format!("x{}", self.parts.len()), "kind": kind, "pins": pins });
        let fields = rest.as_object().unwrap().clone();
        part.as_object_mut().unwrap().extend(fields);
        self.parts.push(part);
    }

    fn resistor(&mut self, a: &str, b: &str, ohms: f64) {
        let rest = json!({ "resistance": value(ohms, "ohm"), "ratings": { "power": null } });
        self.add("resistor", json!({ "a": a, "b": b }), rest);
    }

    fn capacitor(&mut self, a: &str, farads: f64) {
        let rest = json!({ "capacitance": value(farads, "F"), "initial": null });
        self.add("capacitor", json!({ "a": a, "b": "GND" }), rest);
    }

    fn source(&mut self, p: &str, n: &str, volts: f64, ohms: f64) {
        let rest = json!({ "voltage": value(volts, "V"), "series_resistance": value(ohms, "ohm") });
        self.add("voltage_source", json!({ "p": p, "n": n }), rest);
    }

    fn junction(&mut self, kind: &str, anode: &str, cathode: &str) {
        // A 1N5819's law, or a red LED's.
        let (amps, emission, ohms) = match kind {
            "led" => (6.711e-10, 4.427, 2.115),
            _ => (2.1308e-6, 0.97642, 0.091562),
        };
        let rest = json!({ "saturation_current": value(amps, "A"),
            "emission_coefficient": value(emission, "1"), "series_resistance": value(ohms, "ohm"),
            "ratings": { "current": null, "power": null } });
        self.add(kind, json!({ "anode": anode, "cathode": cathode }), rest);
    }

    /// A button or a slide switch that moves while the sketch reads the sensor.
    fn switch(&mut self, random: &mut Random, a: &str, b: &str) {
        let [first, then] = random.one_of(&[["open", "closed"], ["closed", "open"]]);
        let at = 66_150_000_000 + random.below(600_000_000) as u64;
        let rest = json!({ "on_resistance": value(0.1, "ohm"), "off_resistance": value(1e9, "ohm"),
            "initial": first, "bounce": null, "events": [{ "t_ps": at, "state": then }] });
        self.add("switch", json!({ "a": a, "b": b }), rest);
    }

    fn transistor(&mut self, collector: &str, base: &str) {
        // A 2N2222's.
        let rest = json!({ "saturation_current": value(8.095e-15, "A"),
            "forward_beta": value(173.2, "1"), "reverse_beta": value(0.2704, "1"),
            "forward_emission": value(1.0, "1"), "reverse_emission": value(1.0, "1"),
            "early_voltage": value(100.0, "V"), "base_resistance": value(5.707, "ohm"),
            "collector_resistance": value(1.531, "ohm"), "emitter_resistance": value(0.867, "ohm"),
            "base_emitter_capacitance": value(8e-12, "F"),
            "base_collector_capacitance": value(4e-12, "F"),
            "ratings": { "current": null, "power": null } });
        let pins = json!({ "collector": collector, "base": base, "emitter": "GND" });
        self.add("npn", pins, rest);
    }

    /// Something a bus past a limit may have beside it and still send whole bytes.
    fn plain(&mut self, random: &mut Random) {
        let rail = random.one_of(&["b__3V3", "b__5V"]);
        match random.below(3) {
            0 => {
                let farads = random.value(1e-7, 1e-3);
                self.capacitor(rail, farads);
            }
            // Up to all that a Nano's `3V3` gives, 34.8 mA.
            1 => {
                let ohms = random.value(95.0, 1e5);
                self.resistor(rail, "GND", ohms);
            }
            // Weak ones, which leave the lines past the limit.
            _ => {
                for line in ["b__A4", "b__A5"] {
                    let ohms = random.value(47e3, 1e6);
                    self.resistor("b__3V3", line, ohms);
                }
            }
        }
    }

    /// Something else on a rail, or between a rail and somewhere.
    fn other(&mut self, random: &mut Random) {
        let rail = random.one_of(&["b__3V3", "b__5V"]);
        let free = format!("n{}", self.parts.len());
        let free = free.as_str();
        let ohms = random.value(20.0, 2e4);
        match random.one_of(&[0, 0, 1, 1, 2, 2, 3, 4, 5, 6]) {
            // A second supply behind a resistor, from the rail's own voltage to 24 V, or one far
            // below ground that takes as much.
            0 => {
                let own = if rail == "b__3V3" { 3.3 } else { 5.0 };
                let volts = random.value(own, 24.0);
                let inside = random.value(0.1, 200.0);
                let below = random.below(2) == 0;
                let volts = if below { -10.0 * volts } else { volts };
                self.source(free, "GND", volts, inside);
                self.resistor(free, rail, if below { 10.0 * ohms } else { ohms });
            }
            // One that a button joins to the rail through a diode, and a capacitor slows.
            1 => {
                let on = format!("{free}s");
                let volts = random.value(3.3, 24.0);
                self.source(free, "GND", volts, 1.7);
                self.switch(random, free, &on);
                let lift = format!("{free}d");
                self.resistor(&on, &lift, ohms);
                self.junction("diode", &lift, rail);
                let farads = random.value(1e-8, 1e-5);
                self.capacitor(&lift, farads);
            }
            // One that hangs from the rail and sits under it, beside a load.
            2 => {
                let volts = -random.value(5.0, 50.0);
                self.source(free, rail, volts, 100.0);
                self.resistor(free, "GND", 10.0 * ohms);
                let load = random.value(40.0, 200.0);
                self.resistor(rail, "GND", load);
            }
            3 => {
                self.resistor(rail, free, ohms);
                self.switch(random, free, "GND");
            }
            4 => {
                let from = random.one_of(&["b__3V3", "b__5V", "b__D9"]);
                self.resistor(from, free, ohms);
                self.junction("led", free, "GND");
            }
            5 => {
                let base = format!("{free}b");
                self.resistor(rail, free, ohms);
                self.resistor(random.one_of(&["b__5V", "b__D9"]), &base, 1e4);
                self.transistor(free, &base);
            }
            // A resistor anywhere.
            _ => {
                let nets = [
                    "b__3V3", "b__5V", "b__D9", "b__D2", "b__A0", "b__RESET", "b__D0",
                ];
                let a = random.one_of(&nets);
                let b = random.one_of(&["GND", "b__3V3", "b__5V"]);
                if a != b {
                    self.resistor(a, b, ohms);
                }
            }
        }
    }
}

/// A Nano or an Uno that reads a sensor on its `3V3`, with up to three parts or groups of parts
/// beside it.
fn circuit(seed: u64, bases: &[(Value, orbe_engine::blob::Blobs)]) -> (Value, usize) {
    let mut random = Random(seed);
    // Three Nanos to one Uno.
    let base = random.one_of(&[0, 0, 1, 1, 0, 1, 2, 2]);
    let mut json = bases[base].0.clone();
    let mut beside = Beside { parts: Vec::new() };
    // From `VIN` instead of the USB socket.
    if base < 2 && random.below(4) == 0 {
        let parts = json["parts"].as_array_mut().unwrap();
        parts.retain(|part| part["name"] != "usb__host");
        let volts = random.value(6.0, 24.0);
        beside.source("b__VIN", "GND", volts, 1.7);
    }
    for _ in 0..random.below(3) {
        beside.plain(&mut random);
    }
    if random.below(2) == 0 {
        beside.other(&mut random);
    }
    for part in &beside.parts {
        for net in part["pins"].as_object().unwrap().values() {
            let nets = json["nets"].as_array_mut().unwrap();
            if !nets.contains(net) {
                nets.push(net.clone());
            }
        }
    }
    json["parts"].as_array_mut().unwrap().extend(beside.parts);
    // The sketch reads the sensor from 66.1 ms.
    json["analysis"]["transient"]["stop_ps"] = 66_900_000_000u64.into();
    (json, base)
}

#[test]
fn a_bus_past_a_limit_tells_the_same_as_on_its_edges_whatever_is_beside_it() {
    let count = std::env::var("RAIL_CIRCUITS").map_or(40, |n| n.parse().unwrap());
    let load = r#", "load": { "type": "resistor-axial", "resistance": "30k" }"#;
    let bases = [
        ("nano", "gy-bmp280", "", ""),
        ("nano", "gy-bme280", "", ""),
        (
            "uno",
            "gy-bmp280",
            load,
            r#", ["b.3V3", "load.a"], ["load.b", "b.GND"]"#,
        ),
    ]
    .map(|(board, module, parts, wires)| {
        let parts = format!(r#""m": {{ "type": "{module}" }}{parts}"#);
        let wires = format!(r#"["b.3V3", "m.VCC"]{wires}"#);
        module_json(board, &parts, &wires, "i2c_by_hand")
    });
    let seeds: Vec<u64> = (FIRST..FIRST + count).collect();
    // A circuit on its edges as it is has nothing to compare.
    let ran = in_parallel(&seeds, |&seed| {
        let (mut json, base) = circuit(seed, &bases);
        let blobs = &bases[base].1;
        let netlist = parse_with(json.to_string().as_bytes(), blobs)
            .unwrap_or_else(|e| panic!("circuit {seed}: {e:?}"));
        if !armed(&netlist) {
            return None;
        }
        let beside: Vec<String> = (json["parts"].as_array().unwrap().iter())
            .filter(|part| part["name"].as_str().unwrap().starts_with('x'))
            .map(|part| part.to_string())
            .collect();
        let (found, _) = told(&json, blobs);
        keep_on_edges(&mut json);
        let (edges, records) = told(&json, blobs);
        assert!(!records);
        let differs = differ(&found, &edges);
        Some(differs.map(|by| format!("circuit {seed}, {by}\n  {}", beside.join("\n  "))))
    });
    let whole = ran.iter().flatten().count();
    let wrong: Vec<String> = ran.into_iter().flatten().flatten().collect();
    println!(
        "{whole} of {count} circuits send whole bytes, {} differ",
        wrong.len()
    );
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    assert!(
        whole * 5 > seeds.len(),
        "only {whole} circuits send whole bytes"
    );
}
