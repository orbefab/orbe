//! Random small circuits around a board whose I2C bus sits past its sensor's limit, or holds two
//! modules that pull it up to a rail each, or a module behind a switch. Each tells the same as it
//! is and on its edges, whether or not the engine lets its bus send whole bytes.
//!
//! `RAIL_CIRCUITS=500` runs that many.

use orbe_engine::netlist::parse_with;
use serde_json::{Value, json};

use crate::common::in_parallel;
use crate::i2c_pull_ups::{
    Told, armed, differ, keep_on_edges, module_json, told, told_and_ended, turn, two_buses_json,
};

/// The first circuit. The 40 from here hold two that a looser rule let send whole bytes. One then
/// lost both its warnings, and the other counted up to 5% too much time over.
const FIRST: u64 = 361;

/// SplitMix64.
pub(crate) struct Random(pub(crate) u64);

impl Random {
    /// From 0 to 1.
    pub(crate) fn share(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.share() * n as f64) as usize
    }

    pub(crate) fn one_of<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }

    /// Between `low` and `high`, each decade as often, to three digits.
    pub(crate) fn value(&mut self, low: f64, high: f64) -> f64 {
        let value = low * libm::exp(self.share() * libm::log(high / low));
        format!("{value:.2e}").parse().unwrap()
    }
}

fn value(value: f64, unit: &str) -> Value {
    json!({ "value": value, "unit": unit })
}

/// Parts beside the board's, each under a name of its own.
pub(crate) struct Beside {
    pub(crate) parts: Vec<Value>,
    /// Picoseconds, when the sketch begins to use the bus.
    pub(crate) from: u64,
}

impl Beside {
    pub(crate) fn add(&mut self, kind: &str, pins: Value, rest: Value) {
        let mut part =
            json!({ "name": format!("x{}", self.parts.len()), "kind": kind, "pins": pins });
        let fields = rest.as_object().unwrap().clone();
        part.as_object_mut().unwrap().extend(fields);
        self.parts.push(part);
    }

    pub(crate) fn resistor(&mut self, a: &str, b: &str, ohms: f64) {
        let rest = json!({ "resistance": value(ohms, "ohm"), "ratings": { "power": null } });
        self.add("resistor", json!({ "a": a, "b": b }), rest);
    }

    pub(crate) fn capacitor(&mut self, a: &str, farads: f64) {
        let rest = json!({ "capacitance": value(farads, "F"), "initial": null });
        self.add("capacitor", json!({ "a": a, "b": "GND" }), rest);
    }

    pub(crate) fn source(&mut self, p: &str, n: &str, volts: f64, ohms: f64) {
        let rest = json!({ "voltage": value(volts, "V"), "series_resistance": value(ohms, "ohm") });
        self.add("voltage_source", json!({ "p": p, "n": n }), rest);
    }

    pub(crate) fn junction(&mut self, kind: &str, anode: &str, cathode: &str) {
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
        let at = self.from + 50_000_000 + random.below(600_000_000) as u64;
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
    pub(crate) fn plain(&mut self, random: &mut Random) {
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

    /// Pull-ups of a maker's own, to either rail.
    pub(crate) fn pull_ups(&mut self, random: &mut Random) {
        let rail = random.one_of(&["b__3V3", "b__5V"]);
        let ohms = random.value(2.2e3, 1e5);
        for line in ["b__A4", "b__A5"] {
            self.resistor(rail, line, ohms);
        }
    }

    /// A supply on `VIN` and a load on 5 V that together take the Nano's regulator to between 80%
    /// and 160% of the 1.1 W it may turn to heat. Its heat has some time to build up, so the
    /// warning comes at any moment or not at all.
    fn near_power(&mut self, random: &mut Random) {
        let ohms = random.value(45.0, 300.0);
        let amps = 5.0 / ohms + 0.04;
        let watts = random.value(0.9, 1.8);
        let volts = format!("{:.3}", (5.0 + watts / amps).min(24.0));
        self.source("b__VIN", "GND", volts.parse().unwrap(), 1.7);
        self.resistor("b__5V", "GND", ohms);
    }

    /// A weak supply on `VIN`, and loads that only the sketch or the user turns on together: between
    /// high and low pins, or from two high pins and from a button to ground.
    fn loads(&mut self, random: &mut Random) {
        self.source("b__VIN", "GND", 9.8, 12.0);
        let button = random.below(2) == 0;
        let ends = if button {
            ["GND", "GND"]
        } else {
            ["b__D6", "b__D7"]
        };
        for (pin, end) in ["b__D3", "b__D4"].into_iter().zip(ends) {
            let ohms = random.value(120.0, 250.0);
            self.resistor(pin, end, ohms);
        }
        if button {
            let ohms = random.value(100.0, 200.0);
            self.resistor("b__5V", "load", ohms);
            self.press("load", self.from + 500_000_000);
        }
    }

    /// A weak supply on `VIN` that one button pulls into dropout, and a load on 5 V that another one
    /// turns on. Pressed together, the load takes less than alone. Only the load's is pressed.
    fn sags(&mut self, random: &mut Random) {
        let (inside, ohms) = (random.value(5.0, 12.0), random.value(12.0, 30.0));
        let alone = 5.0 / ohms + 0.07;
        let volts = 6.5 + 2.5 * random.share() + inside * alone;
        // `VIN` with both pressed, and what the regulator takes from it then.
        let low = 5.2 + 0.8 * random.share();
        let sagged = (low - 1.1) / ohms + 0.07;
        let sag = low / ((volts - low) / inside - sagged);
        self.source("b__VIN", "GND", volts, inside);
        self.resistor("b__VIN", "sag", sag);
        self.resistor("b__5V", "load", ohms);
        self.press("load", 1_000_000_000);
        // After the run.
        self.press("sag", 2 * self.from);
    }

    /// Something straight on a pin the sketch drives high: a button to ground, a capacitor or a
    /// source, with the board fed near what its regulator may turn to heat.
    fn shorts(&mut self, random: &mut Random) {
        self.source("b__VIN", "GND", random.value(9.0, 10.5), 1.7);
        match random.below(3) {
            0 => self.press("b__D3", self.from + 500_000_000),
            1 => self.capacitor("b__D3", random.value(1e-5, 1e-3)),
            _ => self.source("b__D3", "GND", random.value(3.0, 4.5), 1.7),
        }
    }

    /// A button from `net` to ground, pressed at `at`.
    fn press(&mut self, net: &str, at: u64) {
        let rest = json!({ "on_resistance": value(0.1, "ohm"), "off_resistance": value(1e9, "ohm"),
            "initial": "open", "bounce": null, "events": [{ "t_ps": at, "state": "closed" }] });
        self.add("switch", json!({ "a": net, "b": "GND" }), rest);
    }

    /// A divider on `A0` within a sixth of a count of where its reading turns, some of the times
    /// with a capacitor.
    fn divider(&mut self, random: &mut Random) {
        let down = random.value(3e3, 3e4);
        let count = 400.0 + random.below(300) as f64 + (random.share() - 0.5) / 3.0;
        self.resistor("b__5V", "b__A0", down * (1024.0 / count - 1.0));
        self.resistor("b__A0", "GND", down);
        if random.below(2) == 0 {
            self.capacitor("b__A0", random.one_of(&[1e-7, 1e-6, 1e-5]));
        }
    }

    /// The reset button, pressed while the sketch runs and let go some of the times.
    fn reset(&mut self, random: &mut Random, lasts: u64) {
        let at = self.from + (random.share() * 0.9 * lasts as f64) as u64;
        let held = (random.share() * lasts as f64) as u64;
        let rest = json!({ "on_resistance": value(0.1, "ohm"), "off_resistance": value(1e9, "ohm"),
            "initial": "open", "bounce": null, "events": [{ "t_ps": at, "state": "closed" },
                { "t_ps": at + held + 1, "state": "open" }] });
        self.add("switch", json!({ "a": "b__RESET", "b": "GND" }), rest);
    }

    /// What a maker puts on the module's own pins, the board's supply input and its free pins, some
    /// of the times: a strap pulled by one resistor or a divider, a capacitor on `VIN`, a button
    /// from a pin to ground, or a switch from a rail to a pin or a load.
    fn more(&mut self, random: &mut Random, straps: &[String]) {
        let rail = random.one_of(&["b__3V3", "b__5V"]);
        match random.below(8) {
            0 | 1 if !straps.is_empty() => {
                let strap = &straps[random.below(straps.len())];
                let up = random.value(200.0, 1e5);
                self.resistor(rail, strap, up);
                if random.below(3) > 0 {
                    let down = random.value(200.0, 1e5);
                    self.resistor(strap, "GND", down);
                }
            }
            2 => {
                let farads = random.value(1e-7, 1e-3);
                self.capacitor("b__VIN", farads);
            }
            3 => self.switch(random, "b__D2", "GND"),
            4 => {
                let free = format!("n{}", self.parts.len());
                let ohms = random.value(100.0, 1e5);
                self.switch(random, rail, &free);
                self.resistor(&free, random.one_of(&["GND", "b__D2"]), ohms);
            }
            _ => {}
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

/// A board with its modules and its sketch.
struct Base {
    json: Value,
    blobs: orbe_engine::blob::Blobs,
    /// Its lines, and what an Uno's nets are called on it.
    nets: &'static [[&'static str; 2]],
    /// Picoseconds, when its sketch begins to use the bus, and how long a circuit runs from there.
    pub(crate) from: u64,
    lasts: u64,
}

/// What a DevKitC calls the nets a circuit names.
const DEVKITC: &[[&str; 2]] = &[
    ["b__A4", "b__GPIO8"],
    ["b__A5", "b__GPIO9"],
    ["b__D9", "b__GPIO4"],
    ["b__D2", "b__GPIO5"],
    ["b__A0", "b__GPIO6"],
    ["b__D0", "b__GPIO7"],
    ["b__RESET", "b__RST"],
];

impl Base {
    /// An ATmega328P's board, whose sketches start at 66.1 ms, past its bootloader.
    fn avr(board: &str, parts: &str, wires: &str, sketch: &str, lasts: u64) -> Base {
        let (json, blobs) = module_json(board, parts, wires, sketch);
        Base {
            json,
            blobs,
            nets: &[],
            from: 66_100_000_000,
            lasts,
        }
    }

    fn net(&self, net: &str) -> String {
        let own = self.nets.iter().find(|[avr, _]| *avr == net);
        own.map_or(net, |[_, own]| own).to_string()
    }

    /// The modules' pins that set an address or a bus, by net.
    fn straps(&self) -> Vec<String> {
        let nets = self.json["nets"].as_array().unwrap().iter();
        let nets = nets.map(|net| net.as_str().unwrap().to_string());
        let straps = |net: &String| {
            ["__AD0", "__SDO", "__CSB"]
                .iter()
                .any(|pin| net.ends_with(pin))
        };
        nets.filter(straps).collect()
    }

    /// The circuit with `beside` it.
    fn with(&self, mut beside: Beside, vin: bool) -> Value {
        let mut json = self.json.clone();
        if vin {
            let parts = json["parts"].as_array_mut().unwrap();
            parts.retain(|part| part["name"] != "usb__host");
        }
        for part in &mut beside.parts {
            for net in part["pins"].as_object_mut().unwrap().values_mut() {
                *net = self.net(net.as_str().unwrap()).into();
                let nets = json["nets"].as_array_mut().unwrap();
                if !nets.contains(net) {
                    nets.push(net.clone());
                }
            }
        }
        json["parts"].as_array_mut().unwrap().extend(beside.parts);
        json["analysis"]["transient"]["stop_ps"] = (self.from + self.lasts).into();
        json
    }

    /// How the circuit differs on its edges. `None` when it runs on them as it is, so there is
    /// nothing to compare.
    fn differs(&self, seed: u64, mut json: Value) -> Option<Option<String>> {
        let netlist = parse_with(json.to_string().as_bytes(), &self.blobs)
            .unwrap_or_else(|e| panic!("circuit {seed}: {e:?}"));
        if !armed(&netlist) {
            return None;
        }
        let beside: Vec<String> = (json["parts"].as_array().unwrap().iter())
            .filter(|part| part["name"].as_str().unwrap().starts_with('x'))
            .map(|part| part.to_string())
            .collect();
        let mut whole = json.clone();
        let (mut found, _): (Told, _) = told(&whole, &self.blobs);
        let [sda, scl] = ["b__A4", "b__A5"].map(|line| self.net(line));
        keep_on_edges(&mut json, [&sda, &scl]);
        let (mut edges, records, ended) = told_and_ended(&json, &self.blobs);
        assert!(!records);
        // An ESP32-S3 refuses a short pulse on a line, except on a bus it knows has no supply. On
        // edges alone it knows of none, so the two tell the same up to there.
        if let Some(ended) = ended.filter(|ended| ended["data"]["setting"] == "glitch") {
            let before = ended["t_ps"].as_u64().unwrap() - 1;
            for (json, told_before) in [(&mut whole, &mut found), (&mut json, &mut edges)] {
                json["analysis"]["transient"]["stop_ps"] = before.into();
                *told_before = told(json, &self.blobs).0;
            }
        }
        let differs = differ(&found, &edges);
        Some(differs.map(|by| format!("circuit {seed}, {by}\n  {}", beside.join("\n  "))))
    }
}

/// How many circuits a test runs, `few` of them unless the environment says.
fn count(few: u64) -> u64 {
    std::env::var("RAIL_CIRCUITS").map_or(few, |n| n.parse().unwrap())
}

/// Fails when a circuit differs, or when too few send whole bytes to tell anything.
fn assert_same(ran: Vec<Option<Option<String>>>) {
    let count = ran.len();
    let whole = ran.iter().flatten().count();
    let wrong: Vec<String> = ran.into_iter().flatten().flatten().collect();
    println!(
        "{whole} of {count} circuits send whole bytes, {} differ",
        wrong.len()
    );
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    assert!(whole * 5 > count, "only {whole} circuits send whole bytes");
}

/// A Nano or an Uno that reads a sensor on its `3V3`, with up to three parts or groups of parts
/// beside it.
fn circuit(seed: u64, bases: &[Base]) -> (Value, usize) {
    let mut random = Random(seed);
    // Three Nanos to one Uno.
    let base = random.one_of(&[0, 0, 1, 1, 0, 1, 2, 2]);
    let mut beside = Beside {
        parts: Vec::new(),
        from: bases[base].from,
    };
    // From `VIN` instead of the USB socket.
    let vin = base < 2 && random.below(4) == 0;
    if vin {
        let volts = random.value(6.0, 24.0);
        beside.source("b__VIN", "GND", volts, 1.7);
    }
    for _ in 0..random.below(3) {
        beside.plain(&mut random);
    }
    if random.below(2) == 0 {
        beside.other(&mut random);
    }
    beside.more(&mut random, &bases[base].straps());
    (bases[base].with(beside, vin), base)
}

#[test]
fn a_bus_past_a_limit_tells_the_same_as_on_its_edges_whatever_is_beside_it() {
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
        Base::avr(board, &parts, &wires, "i2c_by_hand", 800_000_000)
    });
    let seeds: Vec<u64> = (FIRST..FIRST + count(40)).collect();
    assert_same(in_parallel(&seeds, |&seed| {
        let (json, base) = circuit(seed, &bases);
        bases[base].differs(seed, json)
    }));
}

/// Two modules on one bus, a display and a sensor or two sensors, each with pull-ups to a rail of
/// its own, on an Uno and a Nano whose sketch `lasts` that long.
fn pairs(sketch: &str, lasts: u64) -> Vec<Base> {
    let pairs = [
        ("oled-ssd1306-128x64", "5V", "gy-521", "5V"),
        ("oled-sh1106-128x64", "3V3", "gy-521", "3V3"),
        ("oled-ssd1306-128x64", "5V", "gy-521", "3V3"),
        ("oled-sh1106-128x64", "5V", "gy-bmp280", "3V3"),
        ("gy-521", "3V3", "gy-bme280", "3V3"),
        ("gy-521", "5V", "gy-bmp280", "3V3"),
        ("lcd1602-i2c", "5V", "gy-521", "5V"),
        ("lcd1602-i2c", "3V3", "gy-521", "3V3"),
    ];
    (pairs.iter())
        .flat_map(|pair| ["nano", "uno"].map(|board| (board, pair)))
        .map(|(board, (m, m_rail, n, n_rail))| {
            let parts = format!(r#""m": {{ "type": "{m}" }}, "n": {{ "type": "{n}" }}"#);
            let wires = format!(
                r#"["b.{m_rail}", "m.VCC"], ["b.{n_rail}", "n.VCC"], ["b.GND", "n.GND"],
                ["b.A5", "n.SCL"], ["b.A4", "n.SDA"]"#
            );
            Base::avr(board, &parts, &wires, sketch, lasts)
        })
        .collect()
}

/// The same on an ESP32-S3 DevKitC, whose sketch reads the GY-521 every 0.9 ms from 9.3 ms on.
fn devkitc_pairs(from: u64, lasts: u64) -> impl Iterator<Item = Base> {
    let beside = ["oled-ssd1306-128x64", "oled-sh1106-128x64", "gy-bme280"];
    beside.into_iter().map(move |beside| {
        let (json, blobs) = two_buses_json(
            &[("fed", "gy-521"), ("m", beside)],
            "b.GPIO9-fed.SCL b.GPIO8-fed.SDA b.3V3-fed.VCC b.GND-fed.GND \
             b.GPIO9-m.SCL b.GPIO8-m.SDA b.3V3-m.VCC b.GND-m.GND",
        );
        Base {
            json,
            blobs,
            nets: DEVKITC,
            from,
            lasts,
        }
    })
}

/// The first circuit of two modules. Of the 40 from here 19 send whole bytes.
const FIRST_PAIR: u64 = 161;

#[test]
fn two_modules_with_a_rail_each_tell_the_same_as_on_their_edges() {
    let mut bases = pairs("i2c_display_and_sensor", 1_400_000_000);
    bases.extend(devkitc_pairs(29_000_000_000, 5_000_000_000));
    let seeds: Vec<u64> = (FIRST_PAIR..FIRST_PAIR + count(40)).collect();
    assert_same(in_parallel(&seeds, |&seed| {
        let mut random = Random(seed);
        let base = &bases[random.below(bases.len())];
        let mut beside = Beside {
            parts: Vec::new(),
            from: base.from,
        };
        for _ in 0..random.below(3) {
            match random.below(4) {
                0 => beside.pull_ups(&mut random),
                _ => beside.plain(&mut random),
            }
        }
        if random.below(3) == 0 {
            beside.other(&mut random);
        }
        beside.more(&mut random, &base.straps());
        base.differs(seed, base.with(beside, false))
    }));
}

/// One module on a Nano whose sketch `lasts` that long.
fn singles(sketch: &str, lasts: u64) -> impl Iterator<Item = Base> {
    let modules = [
        ("gy-521", "5V"),
        ("lcd1602-i2c", "5V"),
        ("gy-bmp280", "3V3"),
    ];
    modules.into_iter().map(move |(module, rail)| {
        let parts = format!(r#""m": {{ "type": "{module}" }}"#);
        let wires = format!(r#"["b.{rail}", "m.VCC"]"#);
        Base::avr("nano", &parts, &wires, sketch, lasts)
    })
}

/// A GY-521 behind a switch `k` on a Nano, an Uno and a DevKitC. A display's rail climbs between
/// its transfers on a bus of one module, which a switch then shows.
fn switched() -> Vec<Base> {
    let avrs = ["nano", "uno"].map(|board| {
        let switch = r#""k": { "type": "tactile-switch-6mm", "bounce": null }"#;
        let parts = format!(r#""m": {{ "type": "gy-521" }}, {switch}"#);
        let wires = r#"["b.5V", "k.a"], ["k.b", "m.VCC"]"#;
        let lasts = 16_000_000_000;
        Base::avr(board, &parts, wires, "i2c_display_and_sensor", lasts)
    });
    let (json, blobs) = two_buses_json(
        &[("m", "gy-521"), ("k", "tactile-switch-6mm")],
        "b.GPIO9-m.SCL b.GPIO8-m.SDA b.GND-m.GND b.3V3-k.a k.b-m.VCC",
    );
    let devkitc = Base {
        json,
        blobs,
        nets: DEVKITC,
        from: 9_300_000_000,
        lasts: 16_000_000_000,
    };
    avrs.into_iter().chain([devkitc]).collect()
}

/// A switch in a module's supply, open or closed at first and moved once or twice, tells the same
/// as on the edges.
#[test]
fn a_switch_in_a_modules_supply_tells_the_same_whenever_it_moves() {
    let bases = switched();
    let seeds: Vec<u64> = (0..count(20)).collect();
    assert_same(in_parallel(&seeds, |&seed| {
        let mut random = Random(seed);
        let base = &bases[random.below(bases.len())];
        let mut beside = Beside {
            parts: Vec::new(),
            from: base.from,
        };
        if random.below(2) == 0 {
            beside.plain(&mut random);
        }
        let mut json = base.with(beside, false);
        let [first, then] = random.one_of(&[["open", "closed"], ["closed", "open"]]);
        let at = base.from / 1000 + random.below(8_000_000) as u64;
        let back = at + 1000 + random.below(8_000_000) as u64;
        let moves = [(at, then), (back, first)];
        turn(&mut json, first, &moves[..1 + random.below(2)]);
        base.differs(seed, json)
    }));
}

/// The first circuit near a limit, with a reset or with an analog reading. Before the build looked
/// at a regulator's power, some of the 40 from here sent whole bytes and warned about it 20 us late.
const FIRST_EVENT: u64 = 90;

/// Two modules on a board from `VIN` that takes the regulator near its power, or one or two with a
/// reset pressed at any moment of the sketch, or with a sketch that reads an analog voltage after
/// its transfers. One module's bus has one rail, and its lows don't count toward that power.
#[test]
fn a_regulator_near_its_power_a_reset_and_an_analog_reading_tell_the_same_as_on_the_edges() {
    let displays = pairs("i2c_display_and_sensor", 1_400_000_000);
    let one: Vec<Base> = singles("i2c_display_and_sensor", 1_400_000_000).collect();
    // Every other board of a pair is a Nano.
    let from_vin: Vec<&Base> = displays.iter().step_by(2).collect();
    let devkitcs: Vec<Base> = devkitc_pairs(9_300_000_000, 1_000_000_000).collect();
    // As many DevKitCs as Nanos and Unos.
    let resets = (displays.iter().chain(&one)).chain(devkitcs.iter().cycle().take(displays.len()));
    let resets: Vec<&Base> = resets.collect();
    let mut analog = pairs("i2c_then_analog", 3_000_000_000);
    analog.extend(singles("i2c_then_analog", 3_000_000_000));
    let analog: Vec<&Base> = analog.iter().collect();
    let seeds: Vec<u64> = (FIRST_EVENT..FIRST_EVENT + count(40)).collect();
    assert_same(in_parallel(&seeds, |&seed| {
        let mut random = Random(seed);
        let event = random.below(3);
        let bases = [&from_vin, &resets, &analog][event];
        let at = random.below(bases.len());
        let base = bases[at];
        let mut beside = Beside {
            parts: Vec::new(),
            from: base.from,
        };
        if random.below(2) == 0 {
            beside.plain(&mut random);
        }
        match event {
            0 => beside.near_power(&mut random),
            1 => beside.reset(&mut random, base.lasts),
            _ => {}
        }
        beside.more(&mut random, &base.straps());
        // Beside a large capacitor, one module's bus leaves such a reading up to 0.5 mV off.
        if event == 2 && at >= displays.len() {
            beside.parts.retain(|part| part["kind"] != "capacitor");
        }
        base.differs(seed, base.with(beside, event == 0))
    }));
}

/// Sets `rating` of the Nano's regulator where its `reading` passes both ways on the edges between 1
/// and 3 ms after `from`, `share` of the way up.
fn rate_the_regulator(
    json: &mut Value,
    blobs: &orbe_engine::blob::Blobs,
    from: u64,
    share: f64,
    [reading, rating]: [&str; 2],
) {
    let mut edges = json.clone();
    keep_on_edges(&mut edges, ["b__A4", "b__A5"]);
    let netlist = parse_with(edges.to_string().as_bytes(), blobs).unwrap();
    let mut session = orbe_engine::Session::open(netlist).unwrap();
    let [mut least, mut most] = [f64::INFINITY, 0.0];
    for at in (from + 1_000_000_000..from + 3_000_000_000).step_by(50_000_000) {
        session.advance_to(orbe_model::Time::from_ps(at));
        let probe = session.probe().unwrap();
        let input = probe.refs().iter().position(|of| of.to_string() == reading);
        let now = probe.values()[input.unwrap()].get();
        (least, most) = (least.min(now), most.max(now));
    }
    let mut parts = json["parts"].as_array_mut().unwrap().iter_mut();
    let regulator = parts.find(|part| part["name"] == "b__regulator").unwrap();
    regulator["ratings"][rating]["value"] = (least + share * (most - least)).into();
}

/// Puts a switch `k` between the ground of module `m` and the board's.
fn switch_the_ground(json: &mut Value, random: &mut Random, from: u64) {
    let parts = json["parts"].as_array_mut().unwrap();
    let own = |part: &&mut Value| part["name"].as_str().unwrap().starts_with("m__");
    for part in parts.iter_mut().filter(own) {
        for net in part["pins"].as_object_mut().unwrap().values_mut() {
            if net == "GND" {
                *net = "m_ground".into();
            }
        }
    }
    let at = from + random.below(2_000_000) as u64 * 1000;
    let back = at + random.below(1_500_000) as u64 * 1000 + 1000;
    parts.push(json!({ "name": "k", "kind": "switch", "pins": { "a": "m_ground", "b": "GND" },
        "on_resistance": value(0.1, "ohm"), "off_resistance": value(1e9, "ohm"), "initial": "closed",
        "bounce": null, "events": [{ "t_ps": at, "state": "open" }, { "t_ps": back, "state": "closed" }] }));
    json["nets"].as_array_mut().unwrap().push("m_ground".into());
}

/// Two modules on a Nano whose sketch holds two pins high and two low, with what only one state of
/// the pins and the buttons brings to a limit: the regulator's input, a weak `VIN` that one button
/// pulls down while another loads 5 V, the edge of an analog reading, or a module with no ground. Or
/// a button, a capacitor or a source sits straight on a pin. Before the build counted those, 3 of the
/// 24 from 190 differed.
#[test]
fn a_limit_that_one_state_of_the_pins_or_a_button_reaches_tells_the_same_as_on_the_edges() {
    let displays = pairs("i2c_with_pins", 4_000_000_000);
    let bases = [&displays[0], &displays[4], &displays[12]];
    let seeds: Vec<u64> = (190..190 + count(24)).collect();
    assert_same(in_parallel(&seeds, |&seed| {
        let mut random = Random(seed);
        let base = random.one_of(&bases);
        let mut beside = Beside {
            parts: Vec::new(),
            from: base.from,
        };
        let limit = random.below(16);
        match limit {
            0..=4 => beside.loads(&mut random),
            5..=8 => beside.divider(&mut random),
            10..=12 => beside.sags(&mut random),
            13.. => beside.shorts(&mut random),
            _ => {}
        }
        let mut json = base.with(beside, !(5..10).contains(&limit));
        if limit < 3 {
            let input = ["#net.b__VIN", "input_voltage"];
            rate_the_regulator(&mut json, &base.blobs, base.from, random.share(), input);
        }
        if (10..=12).contains(&limit) {
            let (share, power) = (3.0 * random.share() - 1.0, ["#b__regulator.p", "power"]);
            rate_the_regulator(&mut json, &base.blobs, base.from, share, power);
        }
        if limit == 9 {
            switch_the_ground(&mut json, &mut random, base.from);
        }
        base.differs(seed, json)
    }));
}
