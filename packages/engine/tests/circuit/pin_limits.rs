//! The limits between two pins: a transistor's pairs and a relay's open contact, the current
//! through its closed one, and a supply pin under its ground.

use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::netlist;
use serde_json::{Value, json};

const MS: u64 = 1_000_000_000;

fn volts(volts: f64) -> Value {
    json!({ "value": volts, "unit": "V" })
}

fn source(name: &str, p: &str, voltage: Value) -> Value {
    json!({ "name": name, "kind": "voltage_source", "pins": { "p": p, "n": "gnd" }, "voltage": voltage })
}

fn supply(name: &str, p: &str, level: f64) -> Value {
    source(name, p, volts(level))
}

/// `from` until `at_ps`, then `to`.
fn step(name: &str, p: &str, from: f64, at_ps: u64, to: f64) -> Value {
    let events = json!([{ "t_ps": at_ps, "level": volts(to) }]);
    source(
        name,
        p,
        json!({ "kind": "steps", "initial": volts(from), "events": events }),
    )
}

fn resistor(name: &str, a: &str, b: &str, ohm: f64) -> Value {
    json!({
        "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
        "resistance": { "value": ohm, "unit": "ohm" }, "ratings": { "power": null }
    })
}

/// A 70 ohm, 0.1 H relay coil.
fn coil(a: &str, b: &str) -> Value {
    json!({
        "name": "l1", "kind": "inductor", "pins": { "a": a, "b": b },
        "inductance": { "value": 0.1, "unit": "H" },
        "series_resistance": { "value": 70.0, "unit": "ohm" }
    })
}

fn diode(anode: &str, cathode: &str) -> Value {
    json!({
        "name": "d1", "kind": "diode", "pins": { "anode": anode, "cathode": cathode },
        "saturation_current": { "value": 1e-14, "unit": "A" },
        "emission_coefficient": { "value": 1.0, "unit": "1" },
        "series_resistance": { "value": 1.0, "unit": "ohm" },
        "ratings": { "current": null, "power": null }
    })
}

/// A 2N2222's or a 2N3906's limits on a transistor of `kind`.
fn bjt(kind: &str, collector: &str, base: &str, emitter: &str) -> Value {
    json!({
        "name": "q1", "kind": kind,
        "pins": { "collector": collector, "base": base, "emitter": emitter },
        "saturation_current": { "value": 1e-14, "unit": "A" },
        "forward_beta": { "value": 200.0, "unit": "1" },
        "reverse_beta": { "value": 3.0, "unit": "1" },
        "forward_emission": { "value": 1.0, "unit": "1" },
        "reverse_emission": { "value": 1.0, "unit": "1" },
        "early_voltage": { "value": 100.0, "unit": "V" },
        "base_resistance": { "value": 10.0, "unit": "ohm" },
        "collector_resistance": { "value": 0.3, "unit": "ohm" },
        "emitter_resistance": { "value": 0.2, "unit": "ohm" },
        "base_emitter_capacitance": { "value": 2.5e-11, "unit": "F" },
        "base_collector_capacitance": { "value": 8e-12, "unit": "F" },
        "ratings": {
            "current": null, "power": null,
            "collector_emitter_voltage": volts(40.0),
            "collector_base_voltage": null,
            "emitter_base_voltage": volts(6.0)
        }
    })
}

/// A 55 V, 16 V gate MOSFET of `kind`.
fn fet(name: &str, kind: &str, drain: &str, gate: &str, src: &str) -> Value {
    json!({
        "name": name, "kind": kind,
        "pins": { "drain": drain, "gate": gate, "source": src },
        "transconductance_parameter": { "value": 50.0, "unit": "A/V^2" },
        "threshold_voltage": { "value": 1.5, "unit": "V" },
        "channel_length_modulation": { "value": 0.0, "unit": "1/V" },
        "gate_source_capacitance": { "value": 1.5e-9, "unit": "F" },
        "gate_drain_capacitance": { "value": 1.5e-10, "unit": "F" },
        "drain_source_capacitance": { "value": 3e-10, "unit": "F" },
        "body_diode_forward_voltage": volts(1.3),
        "ratings": {
            "current": null, "power": null,
            "drain_source_voltage": volts(55.0),
            "gate_source_voltage": volts(16.0),
            "drain_gate_voltage": null
        }
    })
}

/// A 70 ohm relay with contacts of 7 A and 28 V.
fn relay() -> Value {
    json!({
        "name": "k1", "kind": "relay",
        "pins": { "coil_a": "coil", "coil_b": "gnd", "com": "com", "no": "no", "nc": "nc" },
        "inductance": { "value": 1e-3, "unit": "H" },
        "coil_resistance": { "value": 70.0, "unit": "ohm" },
        "pull_in_current": { "value": 0.05, "unit": "A" },
        "drop_out_current": { "value": 0.007, "unit": "A" },
        "on_resistance": { "value": 0.1, "unit": "ohm" },
        "off_resistance": { "value": 1e8, "unit": "ohm" },
        "ratings": {
            "contact_current": { "value": 7.0, "unit": "A" },
            "contact_voltage": volts(28.0)
        }
    })
}

/// The build's warnings over `stop_ps`, each as its code, its refs and its message.
fn run(stop_ps: u64, parts: Vec<Value>) -> Vec<Diagnostic> {
    let mut nets: Vec<String> = vec!["gnd".into()];
    for part in &parts {
        for net in part["pins"].as_object().unwrap().values() {
            let net = net.as_str().unwrap().to_string();
            if !nets.contains(&net) {
                nets.push(net);
            }
        }
    }
    let json = json!({
        "version": 1, "seed": 0, "ground": "gnd", "nets": nets, "parts": parts,
        "world": { "temperature": { "value": 25.0, "unit": "degC" } },
        "analysis": { "transient": { "stop_ps": stop_ps, "max_step_ps": 100_000_000, "grid_ps": 100_000_000 } }
    });
    let netlist = netlist::parse(json.to_string().as_bytes()).expect("the netlist parses");
    orbe_engine::simulate(&netlist).diagnostics().to_vec()
}

fn text(found: &[Diagnostic]) -> Vec<String> {
    found
        .iter()
        .map(|d| {
            let refs: Vec<String> = d.refs().iter().map(ToString::to_string).collect();
            format!("{} {}", d.code(), refs.join(" "))
        })
        .collect()
}

/// A relay coil with no diode, switched off by an NPN, kicks its collector to hundreds of volts.
/// The kick is short, so the peak is what counts. A real collector breaks down there and the
/// model's rings, so what the ringing puts on the base is no second warning. With the diode the
/// same build is quiet.
#[test]
fn a_coil_with_no_diode_takes_a_transistor_past_its_collector_limit() {
    let build = |extra: Vec<Value>| {
        let mut parts = vec![
            supply("v1", "vcc", 5.0),
            step("v2", "pin", 5.0, 20 * MS, 0.0),
            resistor("r1", "pin", "base", 1000.0),
            coil("vcc", "low"),
            bjt("npn", "low", "base", "gnd"),
        ];
        parts.extend(extra);
        run(40 * MS, parts)
    };
    let found = build(vec![]);
    assert_eq!(
        text(&found),
        ["rating.voltage #q1.pin.collector #q1.pin.emitter"],
        "{found:?}"
    );
    let Diagnostic::RatingVoltage(excursion) = &found[0] else {
        panic!("{found:?}");
    };
    assert!(excursion.peak > 400.0, "{excursion:?}");
    assert_eq!((excursion.low, excursion.high), (None, Some(40.0)));
    let message = found[0].message_with(&|r| r.to_string());
    assert!(
        message.contains("V over #q1.pin.emitter, outside its 40 V ceiling for "),
        "{message}"
    );
    assert!(build(vec![diode("low", "vcc")]).is_empty());
}

/// A load on a supply of its own puts that supply on the drain while the MOSFET is off. A gate
/// past its limit warns on either side, and a P channel's drain warns below its source.
#[test]
fn a_mosfet_past_its_drain_or_gate_limit_warns() {
    let load = |level: f64, gate: f64| {
        run(
            MS,
            vec![
                supply("v1", "motor", level),
                supply("v2", "gate", gate),
                resistor("r1", "motor", "low", 100.0),
                fet("m1", "nmos", "low", "gate", "gnd"),
            ],
        )
    };
    let drain = ["rating.voltage #m1.pin.drain #m1.pin.source"];
    let gate = ["rating.voltage #m1.pin.gate #m1.pin.source"];
    assert_eq!(text(&load(60.0, 0.0)), drain);
    assert!(load(50.0, 0.0).is_empty());
    assert!(load(60.0, 5.0).is_empty());
    assert_eq!(text(&load(12.0, 18.0)), gate);
    assert_eq!(text(&load(12.0, -18.0)), gate);
    let high_side = |level: f64, gate: f64| {
        run(
            MS,
            vec![
                supply("v1", "motor", level),
                supply("v2", "gate", gate),
                resistor("r1", "high", "gnd", 100.0),
                fet("m1", "pmos", "high", "gate", "motor"),
            ],
        )
    };
    assert_eq!(text(&high_side(60.0, 60.0)), drain);
    assert!(high_side(12.0, 0.0).is_empty());
    assert_eq!(text(&high_side(24.0, 0.0)), gate);
}

/// A base pulled under its emitter past the 6 V an emitter-base junction holds, and the same
/// on a PNP the other way up.
#[test]
fn a_base_pulled_past_the_emitter_limit_warns() {
    let build = |kind: &str, base: f64| {
        run(
            MS,
            vec![
                supply("v1", "vb", base),
                resistor("r1", "vb", "base", 1000.0),
                resistor("r2", "low", "gnd", 1000.0),
                bjt(kind, "low", "base", "gnd"),
            ],
        )
    };
    let warned = ["rating.voltage #q1.pin.emitter #q1.pin.base"];
    assert_eq!(text(&build("npn", -9.0)), warned);
    // The junction breaks down a volt past its limit, so a harder pull only adds what its current
    // drops over the base's 10 ohm.
    let Diagnostic::RatingVoltage(held) = &build("npn", -30.0)[0] else {
        panic!("a base at -30 V is past its limit");
    };
    assert!((held.peak - 7.28).abs() < 0.01, "{held:?}");
    assert!(build("npn", -5.0).is_empty());
    assert_eq!(text(&build("pnp", 9.0)), warned);
    assert!(build("pnp", 5.0).is_empty());
}

/// Two MOSFETs switch a motor's coil with a gap where both are off. Their body diodes carry the
/// coil's current through the gap and hold the node a volt past the rails.
#[test]
fn body_diodes_take_the_kick_of_a_dead_time() {
    let found = run(
        12 * MS,
        vec![
            supply("v1", "vcc", 12.0),
            step("v2", "high", 0.0, 5 * MS, 12.0),
            step("v3", "low", 0.0, 6 * MS, 12.0),
            fet("m1", "pmos", "mid", "high", "vcc"),
            fet("m2", "nmos", "mid", "low", "gnd"),
            coil("mid", "gnd"),
        ],
    );
    assert_eq!(found, []);
}

/// A contact that switches 12 V at 10 A is over its 7 A and says so on the contact that is
/// closed. 60 V across it while it is open is over its 28 V, and 24 V at 5 A is inside both.
#[test]
fn a_relay_contact_past_its_current_or_its_voltage_warns() {
    let build = |level: f64, ohm: f64| {
        run(
            200 * MS,
            vec![
                step("v1", "coil", 0.0, 50 * MS, 5.0),
                supply("v2", "com", level),
                resistor("r1", "no", "gnd", ohm),
                resistor("r2", "nc", "gnd", 1e6),
                relay(),
            ],
        )
    };
    let hot = build(12.0, 1.1);
    assert_eq!(text(&hot), ["rating.current #k1.pin.no"], "{hot:?}");
    let high = build(60.0, 1000.0);
    assert_eq!(
        text(&high),
        [
            "rating.voltage #k1.pin.no #k1.pin.com",
            "rating.voltage #k1.pin.nc #k1.pin.com",
        ],
        "{high:?}"
    );
    assert!(build(24.0, 4.7).is_empty());
}

/// A contact that opens on a coil's current arcs on a real relay. The model has no arc, so the
/// kick it reads there is not the contact's voltage, and it is over within a millisecond.
#[test]
fn the_kick_of_a_coil_on_an_opening_contact_is_not_the_contacts_voltage() {
    let found = run(
        100 * MS,
        vec![
            step("v1", "coil", 5.0, 50 * MS, 0.0),
            supply("v2", "com", 12.0),
            coil("no", "gnd"),
            resistor("r2", "nc", "gnd", 1e6),
            relay(),
        ],
    );
    assert!(found.is_empty(), "{found:?}");
}

/// A sensor like the TMP36, whose part rates no reversed supply.
fn sensor(vs: &str, gnd: &str) -> Value {
    json!({
        "name": "s1", "kind": "analog_temp_sensor",
        "pins": { "vs": vs, "vout": "out", "gnd": gnd },
        "output_voltage": volts(0.75),
        "output_resistance": { "value": 60.0, "unit": "ohm" },
        "quiescent_current": { "value": 5e-5, "unit": "A" },
        "ratings": { "supply_min": volts(2.7), "supply_max": volts(5.5), "supply_voltage": volts(7.0) }
    })
}

/// A MOSFET that switches a sensor's ground pushes that ground over its supply for a moment, as
/// its gate rises and it does not conduct yet. The sensor's own diode takes the charge. A supply
/// wired backwards reaches the sensor through the MOSFET's body diode, and that is a reversal.
#[test]
fn a_switched_ground_dips_without_a_reversal() {
    let build = |supply: Value| {
        run(
            4 * MS,
            vec![
                supply,
                step("v2", "pin", 0.0, MS, 5.0),
                resistor("r1", "pin", "gate", 10_000.0),
                fet("m1", "nmos", "low", "gate", "gnd"),
                resistor("r2", "out", "low", 1e6),
                sensor("vcc", "low"),
            ],
        )
    };
    // Off, the sensor has no supply, and it says so in both.
    let low = "rating.supply_low #s1.pin.vs";
    assert_eq!(text(&build(supply("v1", "vcc", 5.0))), [low]);
    let reversed = text(&build(step("v1", "vcc", 5.0, 3 * MS, -5.0)));
    assert!(
        reversed.contains(&"rating.supply_reversed #s1.pin.vs".to_string()),
        "{reversed:?}"
    );
}

/// A sensor's supply dips under its ground each time a transistor lets go of it, and its data
/// pin's pull-up takes that pin along. However often that happens, the supply explains the pin, and
/// a microcontroller's leakage may hold it a little past the supply. It does not explain a pin that
/// is under ground at another time, or further past the dip than the sheet lets it sit past a rail.
#[test]
fn a_pin_that_dips_with_its_supply_is_quiet_however_often() {
    const DIP: u64 = MS / 10;
    let levels = |name: &str, net: &str, spells: &[(u64, u64, f64)]| {
        let events: Vec<Value> = (spells.iter())
            .flat_map(|&(from, to, level)| [(from, level), (to, 0.0)])
            .map(|(at, level)| json!({ "t_ps": at, "level": volts(level) }))
            .collect();
        let wave = json!({ "kind": "steps", "initial": volts(0.0), "events": events });
        source(name, net, wave)
    };
    // The supply dips once a millisecond, and `pin` drives the data pin.
    let build = |dips: u64, pin: &[(u64, u64, f64)]| {
        let rail: Vec<_> = (1..=dips).map(|k| (k * MS, k * MS + DIP, -0.56)).collect();
        let sensor = json!({
            "name": "s1", "kind": "ds18b20",
            "pins": { "GND": "gnd", "DQ": "dq", "VDD": "vdd" },
            "low_resistance": { "value": 100.0, "unit": "ohm" },
            "input_threshold": { "low": volts(0.8), "high": volts(2.2) },
            "ratings": {
                "supply_min": volts(3.0), "supply_max": volts(5.5), "supply_voltage": volts(6.0),
                "pin_margin": volts(0.5)
            }
        });
        let data = if pin.is_empty() {
            resistor("r1", "vdd", "dq", 4_700.0)
        } else {
            levels("v2", "dq", pin)
        };
        text(&run(
            (dips.max(3) + 1) * MS,
            vec![levels("v1", "vdd", &rail), data, sensor],
        ))
    };
    for dips in [1, 2, 3, 40] {
        assert_eq!(build(dips, &[]), [""; 0], "{dips} dips");
    }
    let within = |k: u64, level: f64| (k * MS + DIP / 4, k * MS + DIP / 2, level);
    for level in [-0.53, -0.57, -1.05] {
        let pin = [within(1, level), within(3, level)];
        assert_eq!(build(3, &pin), [""; 0], "{level} V");
    }
    let named = ["rating.voltage #s1.pin.DQ"];
    for (what, pin) in [
        (
            "between two dips",
            (2 * MS + 5 * DIP, 2 * MS + 6 * DIP, -0.70),
        ),
        ("before a dip", (2 * MS - DIP, 2 * MS + DIP / 2, -0.53)),
        ("after a dip", (2 * MS + DIP / 2, 2 * MS + 2 * DIP, -0.53)),
        ("over two dips", (MS + DIP / 2, 2 * MS + DIP / 2, -0.53)),
        ("further past a dip than its margin", within(2, -1.07)),
    ] {
        assert_eq!(build(3, &[pin]), named, "{what}");
        assert_eq!(build(1, &[pin]), named, "{what}, with one dip");
    }
}

/// The ground of a module behind an off transistor rests at its supply. Newton comes to it from
/// past the drop of the module's own diode, and must not stop at that drop.
#[test]
fn a_module_behind_an_off_transistor_rests_at_its_supply() {
    let module = json!({
        "name": "u1", "kind": "hc_sr04",
        "pins": { "VCC": "vcc", "TRIG": "low", "ECHO": "echo", "GND": "low" },
        "output": {
            "high_drop": volts(0.0), "high_resistance": { "value": 100.0, "unit": "ohm" },
            "low_drop": volts(0.0), "low_resistance": { "value": 100.0, "unit": "ohm" }
        },
        "input_threshold": { "low": volts(0.8), "high": volts(2.0) },
        "distance": { "value": 1.0, "unit": "m" },
        "ratings": { "supply_min": volts(4.5), "supply_max": volts(5.5) }
    });
    let doc = json!({
        "version": 1, "seed": 0, "analysis": { "op": {} }, "ground": "gnd",
        "nets": ["gnd", "vcc", "base", "low", "echo"],
        "parts": [
            supply("v1", "vcc", 5.0),
            resistor("r1", "base", "gnd", 10_000.0),
            bjt("npn", "low", "base", "gnd"),
            module,
        ]
    });
    let netlist = netlist::parse(doc.to_string().as_bytes()).expect("the netlist parses");
    let results = orbe_engine::simulate(&netlist);
    let op = results.observations().op().expect("an operating point");
    let low = op.values[&"#net.low".parse().unwrap()].get();
    assert!((low - 5.0).abs() < 0.01, "{low} V");
}

/// A regulator, a temperature sensor and a motion sensor with their supply and ground swapped.
/// Each says so once. The motion sensor's module has a diode in series, so it only does not work.
#[test]
fn a_reversed_supply_warns_on_every_part_with_a_supply_pin() {
    let pir = |vcc: &str, gnd: &str| {
        json!({
            "name": "p1", "kind": "hc_sr501",
            "pins": { "VCC": vcc, "OUT": "out", "GND": gnd },
            "output_high": volts(3.3),
            "output_resistance": { "value": 1000.0, "unit": "ohm" },
            "warmup": { "value": 1, "unit": "ps" },
            "delay": { "value": 5_000_000_000_000_u64, "unit": "ps" },
            "retrigger": true,
            "motion": { "value": 0, "unit": "1" },
            "ratings": { "supply_min": volts(4.5), "supply_max": volts(20.0) }
        })
    };
    let build = |part: Value, level: f64| {
        let load = resistor("r1", "out", "gnd", 1e6);
        run(MS, vec![supply("v1", "vcc", level), load, part])
    };
    let swapped = build(sensor("gnd", "vcc"), 5.0);
    assert_eq!(text(&swapped), ["rating.supply_reversed #s1.pin.vs"]);
    assert_eq!(
        swapped[0].message_with(&|r| r.to_string()),
        "#s1.pin.vs supply is reversed, at -5 V over its ground, below the -0.3 V orbe allows a part that rates none for 1000000000 ps"
    );
    let blocked = build(pir("gnd", "vcc"), 5.0);
    assert_eq!(text(&blocked), ["rating.supply_reversed #p1.pin.VCC"]);
    let message = blocked[0].message_with(&|r| r.to_string());
    assert!(
        message.ends_with("; its series diode blocks the current, so the part does not work"),
        "{message}"
    );
    // A 3.3 V rail wired backwards counts. The dip a transistor leaves as it lets go does not.
    let low = build(pir("gnd", "vcc"), 3.3);
    assert_eq!(text(&low), ["rating.supply_reversed #p1.pin.VCC"]);
    assert!(build(pir("gnd", "vcc"), 1.82).is_empty());
    // Off, with no wire or with both on ground, is not reversed.
    assert!(build(sensor("vcc", "gnd"), 0.0).is_empty());
    assert!(build(pir("vcc", "gnd"), -0.2).is_empty());
}
