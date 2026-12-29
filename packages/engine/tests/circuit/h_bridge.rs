//! A motor driver's bridge: both control tables, the drops of an L298 at its sheet's points, the
//! delays, the heat, the ratings, and what it does with no supply, on a ramp and through a sag.

use orbe_engine::blob::Blobs;
use orbe_engine::diagnostic::Severity;
use orbe_engine::finite::Finite;
use orbe_engine::name::{Name, Ref};
use orbe_engine::netlist::{self, Appended};
use orbe_engine::{Input, Rejected, Session, Setting, Status};
use orbe_model::Time;
use serde_json::{Value, json};

const NS: u64 = 1_000;
const US: u64 = 1_000 * NS;
const MS: u64 = 1_000 * US;

fn val(value: f64, unit: &str) -> Value {
    json!({ "value": value, "unit": unit })
}

fn steps(initial: f64, events: &[(u64, f64)]) -> Value {
    let events: Vec<Value> = (events.iter())
        .map(|&(at, volts)| json!({ "t_ps": at, "level": val(volts, "V") }))
        .collect();
    json!({ "kind": "steps", "initial": val(initial, "V"), "events": events })
}

fn source(name: &str, net: &str, voltage: Value) -> Value {
    json!({ "name": name, "kind": "voltage_source", "pins": { "p": net, "n": "gnd" },
            "voltage": voltage })
}

fn resistor(name: &str, a: &str, b: &str, ohm: f64) -> Value {
    json!({ "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
            "resistance": val(ohm, "ohm"), "ratings": { "power": null } })
}

fn load(from: &str, to: &str, amps: f64) -> Value {
    json!({ "name": "load", "kind": "current_source", "pins": { "p": to, "n": from },
            "current": val(amps, "A") })
}

fn delays(ps: [u64; 4]) -> Value {
    let [source_on, source_off, sink_on, sink_off] =
        ps.map(|ps| json!({ "value": ps, "unit": "ps" }));
    json!({ "source_on": source_on, "source_off": source_off, "sink_on": sink_on,
            "sink_off": sink_off })
}

fn supply(min: f64, release: f64, [off, low, high]: [f64; 3]) -> Value {
    json!({ "min": val(min, "V"), "release": val(release, "V"), "off_current": val(off, "A"),
            "low_current": val(low, "A"), "high_current": val(high, "A") })
}

/// Half an L298, ST DS0218 Rev 5. Its stages meet the source's 1.35 V at 1 A and 2.0 V at 2 A and
/// the sink's 1.2 V and 1.7 V, and its delays are T1 to T8 of the switching table.
fn l298() -> Value {
    json!({
        "name": "u1", "kind": "h_bridge", "control": "half_bridges",
        "pins": { "vs": "vs", "vcc": "vcc", "gnd": "gnd", "enable": "en", "in1": "in1",
                  "in2": "in2", "standby": "en", "out1": "out1", "out2": "out2", "sense": "sense" },
        "source": { "drop": val(0.70, "V"), "resistance": val(0.65, "ohm") },
        "sink": { "drop": val(0.70, "V"), "resistance": val(0.50, "ohm") },
        "input_threshold": {
            "low": { "value": 1.5, "unit": "V", "typical": val(1.9, "V") },
            "high": { "value": 2.3, "unit": "V", "typical": val(1.9, "V") },
        },
        "input_resistance": val(166_667.0, "ohm"),
        "input_delays": delays([2_000 * NS, 1_500 * NS, 1_600 * NS, 700 * NS]),
        "enable_delays": delays([300 * NS, 3_000 * NS, 250 * NS, 2_200 * NS]),
        "vs": supply(4.8, 2.5, [0.001, 0.00325, 0.0125]),
        "vcc": supply(4.5, 2.5, [0.0015, 0.006, 0.00175]),
    })
}

/// Half an L293D, TI SLRS008D, with the values of the `h-bridge-l293d` circuits. 3 uA runs out of
/// an input at 0 V, typical.
fn l293d() -> Value {
    let input = [800 * NS, 400 * NS, 400 * NS, 800 * NS];
    let mut bridge = l298();
    bridge["source"] = json!({ "drop": val(0.9, "V"), "resistance": val(0.8333, "ohm") });
    bridge["sink"] = json!({ "drop": val(0.7, "V"), "resistance": val(0.8333, "ohm") });
    bridge["clamps"] = json!({ "drop": val(0.7, "V"), "resistance": val(1.0, "ohm") });
    bridge["input_resistance"] = val(1_666_667.0, "ohm");
    bridge["open_input"] = "high".into();
    bridge["input_delays"] = delays(input);
    bridge["enable_delays"] = delays(input);
    bridge["vs"] = supply(4.5, 2.5, [0.0005, 0.0005, 0.0035]);
    bridge["vcc"] = supply(4.5, 2.5, [0.002, 0.00875, 0.00325]);
    bridge
}

/// One TB6612FNG channel, Toshiba 2007-06-30: 0.5 ohm over both of its MOSFETs and body diodes
/// that drop 1 V at 1 A.
fn tb6612() -> Value {
    let quick = [240 * NS, 10 * NS, 60 * NS, 10 * NS];
    json!({
        "name": "u1", "kind": "h_bridge", "control": "in_in_pwm",
        "pins": { "vs": "vs", "vcc": "vcc", "gnd": "gnd", "enable": "en", "in1": "in1",
                  "in2": "in2", "standby": "stby", "out1": "out1", "out2": "out2",
                  "sense": "sense" },
        "source": { "resistance": val(0.25, "ohm") },
        "sink": { "resistance": val(0.25, "ohm") },
        "clamps": { "drop": val(0.8, "V"), "resistance": val(0.2, "ohm") },
        "input_threshold": {
            "low": { "value": 0.3, "unit": "1", "typical": val(0.5, "1") },
            "high": { "value": 0.7, "unit": "1", "typical": val(0.5, "1") },
        },
        "input_resistance": val(200_000.0, "ohm"), "open_input": "low",
        "input_delays": delays(quick), "enable_delays": delays(quick),
        "vs": supply(4.5, 1.9, [1e-7; 3]),
        "vcc": supply(2.7, 1.9, [1e-7, 5.5e-4, 5.5e-4]),
    })
}

/// A bridge on `vs`, `vcc` and four inputs, each from a source or with no wire when null, with
/// `sense` on ground through 1 mohm.
struct Rig {
    bridge: Value,
    vs: Value,
    vcc: Value,
    inputs: [Value; 4],
    extra: Vec<Value>,
    nets: Vec<&'static str>,
    stop_ps: u64,
    max_step_ps: u64,
}

impl Rig {
    /// `levels` are of `en`, `in1`, `in2` and `stby`.
    fn new(bridge: Value, vcc: f64, levels: [bool; 4]) -> Rig {
        Rig {
            bridge,
            vs: val(9.0, "V"),
            vcc: val(vcc, "V"),
            inputs: levels.map(|high| val(if high { vcc } else { 0.0 }, "V")),
            extra: Vec::new(),
            nets: Vec::new(),
            stop_ps: 100 * US,
            max_step_ps: 10 * US,
        }
    }

    fn json(&self) -> String {
        let mut parts = vec![
            source("vs", "vs", self.vs.clone()),
            source("vcc", "vcc", self.vcc.clone()),
            self.bridge.clone(),
            resistor("rs", "sense", "gnd", 1e-3),
        ];
        let inputs = ["en", "in1", "in2", "stby"].into_iter().zip(&self.inputs);
        for (net, wave) in inputs.filter(|(_, wave)| !wave.is_null()) {
            parts.push(source(&format!("v_{net}"), net, wave.clone()));
        }
        parts.extend(self.extra.iter().cloned());
        let mut nets = vec![
            "gnd", "vs", "vcc", "en", "in1", "in2", "stby", "out1", "out2", "sense",
        ];
        nets.extend(&self.nets);
        json!({
            "version": 1, "seed": 0, "ground": "gnd", "nets": nets, "parts": parts,
            "analysis": { "transient": { "stop_ps": self.stop_ps,
                "max_step_ps": self.max_step_ps, "grid_ps": self.max_step_ps } },
        })
        .to_string()
    }

    fn open(&self) -> Session {
        Session::open_json(self.json().as_bytes(), &Blobs::new())
            .unwrap_or_else(|refused| panic!("{refused:?}"))
    }
}

fn read(session: &Session, reference: &str) -> f64 {
    let probe = session.probe().unwrap();
    let reference: Ref = reference.parse().unwrap();
    probe.get(&reference).unwrap().get()
}

fn at(session: &mut Session, at: u64, reference: &str) -> f64 {
    session.advance_to(Time::from_ps(at));
    assert_eq!(session.now().as_ps(), at, "{:?}", session.fault());
    read(session, reference)
}

fn warnings(session: &Session) -> Vec<String> {
    (session.diagnostics().iter())
        .map(|found| {
            let refs: Vec<String> = found.refs().iter().map(ToString::to_string).collect();
            format!("{} {}", found.code(), refs.join(" "))
        })
        .collect()
}

/// `H`, `L` or `Z` of each output, from where 10 kohm to `vs` and to ground leave an open one.
fn outputs(bridge: Value, vcc: f64, levels: [bool; 4]) -> String {
    settled(Rig::new(bridge, vcc, levels)).0
}

/// The outputs of `rig`, as [`outputs`] reads them, and its warnings.
fn settled(mut rig: Rig) -> (String, Vec<String>) {
    for (out, name) in [("out1", "a"), ("out2", "b")] {
        rig.extra
            .push(resistor(&format!("up_{name}"), "vs", out, 10_000.0));
        rig.extra
            .push(resistor(&format!("down_{name}"), out, "gnd", 10_000.0));
    }
    let session = rig.open();
    let level = |net: &str| match read(&session, net) {
        volts if volts > 8.0 => 'H',
        volts if volts < 1.0 => 'L',
        volts if (volts - 4.5).abs() < 1e-3 => 'Z',
        volts => panic!("{net} at {volts} V"),
    };
    let read = [level("#net.out1"), level("#net.out2")].iter().collect();
    (read, warnings(&session))
}

/// L298 figure 6 and L293D's function table: each output follows its input while the enable is
/// high. TB6612FNG's H-SW control function: IN1 and IN2 choose the way, PWM low brakes, both low
/// or STBY low lets go.
#[test]
fn both_control_tables_drive_what_their_sheets_say() {
    let (h, l) = (true, false);
    for (en, in1, in2, want) in [
        (h, h, h, "HH"),
        (h, h, l, "HL"),
        (h, l, h, "LH"),
        (h, l, l, "LL"),
        (l, h, l, "ZZ"),
        (l, l, l, "ZZ"),
    ] {
        assert_eq!(
            outputs(l298(), 5.0, [en, in1, in2, l]),
            want,
            "{en} {in1} {in2}"
        );
    }
    for (pwm, in1, in2, stby, want) in [
        (h, h, h, h, "LL"),
        (l, h, h, h, "LL"),
        (h, l, h, h, "LH"),
        (l, l, h, h, "LL"),
        (h, h, l, h, "HL"),
        (l, h, l, h, "LL"),
        (h, l, l, h, "ZZ"),
        (l, l, l, h, "ZZ"),
        (h, h, l, l, "ZZ"),
    ] {
        let got = outputs(tb6612(), 3.3, [pwm, in1, in2, stby]);
        assert_eq!(got, want, "{pwm} {in1} {in2} {stby}");
    }
}

/// Forward, with one input's wire missing. The L298's sheet does not say what an open input
/// reads, and here it reads low. The L293D's reads high. Both warn. The TB6612FNG's 200 kohm
/// pulls it low, which its sheet guarantees, so it warns of nothing.
#[test]
fn an_open_input_warns_unless_the_chip_pulls_it_down() {
    let (en, in1) = (["net.floating #net.en"], ["net.floating #net.in1"]);
    for (bridge, vcc, open, want, warned) in [
        (l298(), 5.0, 0, "ZZ", &en[..]),
        (l298(), 5.0, 1, "LL", &in1),
        (l293d(), 5.0, 0, "HL", &en),
        (l293d(), 5.0, 1, "HL", &in1),
        (tb6612(), 3.3, 0, "LL", &[]),
        (tb6612(), 3.3, 1, "ZZ", &[]),
    ] {
        let mut rig = Rig::new(bridge, vcc, [true, true, false, true]);
        rig.inputs[open] = Value::Null;
        let (got, found) = settled(rig);
        assert_eq!(got, want, "{vcc} V, input {open}");
        assert_eq!(found, warned, "{vcc} V, input {open}");
    }
}

/// DS0218 table 4: a source drop of 1.35 V at 1 A and 2.0 V at 2 A, and a sink drop of 1.2 V and
/// 1.7 V. The TB6612FNG's 0.5 ohm typical is over both of its MOSFETs.
#[test]
fn the_drops_meet_their_sheets_points() {
    for (bridge, vcc, amps, high, low) in [
        (l298(), 5.0, 1.0, 1.35, 1.2),
        (l298(), 5.0, 2.0, 2.0, 1.7),
        (tb6612(), 3.3, 1.0, 0.25, 0.25),
    ] {
        let mut rig = Rig::new(bridge, vcc, [true, true, false, true]);
        rig.extra.push(load("out1", "out2", amps));
        let session = rig.open();
        let volts = |net: &str| read(&session, net);
        let source = volts("#net.vs") - volts("#net.out1");
        let sink = volts("#net.out2") - volts("#net.sense");
        assert!((source - high).abs() < 1e-6, "{source} V at {amps} A");
        assert!((sink - low).abs() < 1e-6, "{sink} V at {amps} A");
    }
}

/// A bipolar stage passes nothing back, so a current pushed into an output that is high finds no
/// way but a diode. A MOSFET stage takes it.
#[test]
fn only_a_mosfet_stage_conducts_backwards() {
    let mut rig = Rig::new(tb6612(), 3.3, [true, true, false, true]);
    rig.extra.push(load("out2", "out1", 0.5));
    let session = rig.open();
    let back = read(&session, "#net.out1") - read(&session, "#net.vs");
    assert!((back - 0.125).abs() < 1e-6, "{back} V over vs");

    let mut rig = Rig::new(l298(), 5.0, [true, true, false, true]);
    rig.extra.push(resistor("up", "high", "out1", 1_000.0));
    rig.extra.push(source("v_high", "high", val(12.0, "V")));
    rig.nets.push("high");
    let session = rig.open();
    let out = read(&session, "#net.out1");
    assert!(
        (out - 12.0).abs() < 1e-3,
        "out1 at {out} V takes a current back"
    );
}

/// Each edge of `in1` and of `en` against DS0218's T1 to T8, to the picosecond: the output has not
/// moved 1 ps before its delay and has 1 ps after it.
#[test]
fn each_stage_turns_after_its_own_delay() {
    let mut rig = Rig::new(l298(), 5.0, [true, false, false, false]);
    rig.inputs[1] = steps(0.0, &[(10 * US, 5.0), (30 * US, 0.0)]);
    rig.inputs[0] = steps(5.0, &[(50 * US, 0.0), (70 * US, 5.0)]);
    rig.extra = vec![
        resistor("up", "vs", "out1", 1_000.0),
        resistor("down", "out1", "gnd", 1_000.0),
    ];
    let mut session = rig.open();
    // From low, half the supply, high, half, low, then off and low again by `en`.
    let (open, driven) = (4.5, 1.0);
    for (when, from_open) in [
        (10 * US + 700 * NS, false),
        (10 * US + 2_000 * NS, true),
        (30 * US + 1_500 * NS, false),
        (30 * US + 1_600 * NS, true),
        (50 * US + 2_200 * NS, false),
        (70 * US + 250 * NS, true),
    ] {
        let before = at(&mut session, when - 1, "#net.out1");
        let after = at(&mut session, when + 1, "#net.out1");
        let [first, then] = [before, after].map(|volts| (volts - open).abs() < 1e-3);
        assert_eq!(
            (first, then),
            (from_open, !from_open),
            "{before} V, {after} V at {when} ps"
        );
        let driven_to = if from_open { after } else { before };
        assert!(
            (driven_to - open).abs() > driven,
            "{driven_to} V at {when} ps"
        );
    }
}

/// A pulse shorter than the sink's 0.7 us turn-off, and one longer than it but shorter than the
/// source's 2 us turn-on. The first never reaches the output. The second lets go of it and
/// takes it again.
#[test]
fn a_pulse_shorter_than_a_delay_never_reaches_the_output() {
    let mut rig = Rig::new(l298(), 5.0, [true, false, false, false]);
    let (short, longer) = (10 * US, 30 * US);
    rig.inputs[1] = steps(
        0.0,
        &[
            (short, 5.0),
            (short + 600 * NS, 0.0),
            (longer, 5.0),
            (longer + 1_800 * NS, 0.0),
        ],
    );
    rig.extra.push(resistor("up", "vs", "out1", 1_000.0));
    let mut session = rig.open();
    for step in 1..60 {
        let volts = at(&mut session, short + step * 100 * NS, "#net.out1");
        assert!(volts < 1.0, "out1 at {volts} V");
    }
    assert!(at(&mut session, longer + 1_000 * NS, "#net.out1") > 8.9);
    assert!(at(&mut session, longer + 3_300 * NS, "#net.out1") > 8.9);
    assert!(at(&mut session, longer + 3_500 * NS, "#net.out1") < 1.0);
}

fn motor() -> Value {
    json!({
        "name": "m1", "kind": "dc_motor", "pins": { "a": "out1", "b": "out2" },
        "resistance": val(7.692, "ohm"), "inductance": val(0.001, "H"),
        "loss_resistance": val(1000.0, "ohm"), "motor_constant": val(0.007723, "V*s/rad"),
        "inertia": val(1.8e-7, "kg*m^2"), "friction_torque": val(0.0001699, "N*m"),
    })
}

fn diode(name: &str, anode: &str, cathode: &str) -> Value {
    json!({
        "name": name, "kind": "diode", "pins": { "anode": anode, "cathode": cathode },
        "saturation_current": val(9.4334e-8, "A"), "emission_coefficient": val(2.0844, "1"),
        "series_resistance": val(0.0317, "ohm"), "ratings": { "current": null, "power": null },
    })
}

fn diodes() -> Vec<Value> {
    vec![
        diode("d1", "out1", "vs"),
        diode("d2", "out2", "vs"),
        diode("d3", "gnd", "out1"),
        diode("d4", "gnd", "out2"),
    ]
}

/// PWM on `en` with a motor across the outputs, `in1` falling halfway.
fn chopped(bridge: Value, vcc: f64) -> Rig {
    let mut rig = Rig::new(bridge, vcc, [true, true, false, true]);
    rig.vs = val(6.0, "V");
    rig.inputs[0] = json!({
        "kind": "pulse", "initial": val(0.0, "V"), "pulsed": val(vcc, "V"),
        "delay_ps": 100 * US, "width_ps": 500 * US, "period_ps": MS,
    });
    rig.inputs[1] = steps(vcc, &[(5 * MS + 300 * US, 0.0)]);
    rig.extra = vec![motor()];
    if rig.bridge.get("clamps").is_none() {
        rig.extra.extend(diodes());
    }
    rig.stop_ps = 10 * MS;
    rig.max_step_ps = 20 * US;
    rig
}

/// Every watt a source gives is burned or stored somewhere: the parts' powers add up to nothing
/// at every accepted step, with the bridge's own among them.
#[test]
fn the_heat_in_the_bridge_balances_the_power_of_the_other_parts() {
    for (bridge, vcc) in [(l298(), 5.0), (tb6612(), 3.3)] {
        let netlist = netlist::parse(chopped(bridge, vcc).json().as_bytes()).unwrap();
        let results = orbe_engine::simulate_steps(&netlist);
        assert!(
            results.diagnostics().is_empty(),
            "{:?}",
            results.diagnostics()
        );
        let trace = results.trace().unwrap();
        let powers: Vec<&[f64]> = (trace.columns().iter().enumerate())
            .filter(|(_, column)| column.to_string().ends_with(".p"))
            .map(|(k, _)| trace.column(k))
            .collect();
        assert!(trace.rows() > 1_000);
        for row in 0..trace.rows() {
            let sum: f64 = powers.iter().map(|column| column[row]).sum();
            let size: f64 = powers.iter().map(|column| column[row].abs()).sum();
            assert!(
                sum.abs() < 1e-6 * size + 1e-9,
                "{sum} W of {size} at row {row}"
            );
        }
    }
}

/// With both rails at 0 V the inputs may be high: the outputs drive nothing, the bridge draws
/// nothing from its supplies, and nothing warns. With one rail missing it drives nothing either.
#[test]
fn a_bridge_with_no_supply_drives_nothing() {
    for (vs, vcc) in [(0.0, 0.0), (9.0, 0.0), (0.0, 5.0)] {
        let mut rig = Rig::new(l298(), 5.0, [true, true, false, false]);
        (rig.vs, rig.vcc) = (val(vs, "V"), val(vcc, "V"));
        rig.nets.push("five");
        rig.extra = vec![
            source("v_five", "five", val(5.0, "V")),
            resistor("a", "five", "out1", 10_000.0),
            resistor("b", "five", "out2", 10_000.0),
        ];
        let mut session = rig.open();
        for when in [0, 50 * US, 100 * US] {
            if when > 0 {
                session.advance_to(Time::from_ps(when));
            }
            for out in ["#net.out1", "#net.out2"] {
                let volts = read(&session, out);
                assert!(
                    (volts - 5.0).abs() < 1e-3,
                    "{out} at {volts} V on {vs} V and {vcc} V"
                );
            }
        }
        for (rail, volts) in [("#vs.i", vs), ("#vcc.i", vcc)] {
            let amps = read(&session, rail).abs();
            assert!(volts > 0.0 || amps < 1e-9, "{rail} gives {amps} A at 0 V");
        }
        assert_eq!(warnings(&session), Vec::<String>::new());
    }
}

/// Both rails rise and fall through an RC, at a fine and a coarse step. `out1` goes high once,
/// where `vs` passes the 4.8 V minimum, and lets go once, below the 2.5 V release, and a clean
/// power cycle warns of nothing.
#[test]
fn a_slow_ramp_turns_it_on_once_and_off_once_and_warns_of_nothing() {
    for max_step_ps in [20 * US, 2 * MS] {
        let mut rig = Rig::new(l298(), 5.0, [true, true, false, false]);
        rig.nets.push("feed");
        rig.bridge["pins"]["vs"] = "rail".into();
        rig.nets.push("rail");
        rig.extra = vec![
            source("v_feed", "feed", steps(0.0, &[(MS, 9.0), (60 * MS, 0.0)])),
            resistor("r_feed", "feed", "rail", 10.0),
            json!({ "name": "c1", "kind": "capacitor", "pins": { "a": "rail", "b": "gnd" },
                    "capacitance": val(1e-3, "F"), "initial": null }),
            resistor("down", "out1", "gnd", 10_000.0),
        ];
        rig.stop_ps = 120 * MS;
        rig.max_step_ps = max_step_ps;
        let netlist = netlist::parse(rig.json().as_bytes()).unwrap();
        let results = orbe_engine::simulate_steps(&netlist);
        assert!(
            results.diagnostics().is_empty(),
            "{:?}",
            results.diagnostics()
        );
        let trace = results.trace().unwrap();
        let column = |name: &str| {
            let k = trace.columns().iter().position(|c| c.to_string() == name);
            trace.column(k.unwrap())
        };
        let (rail, out) = (column("#net.rail"), column("#net.out1"));
        let driven: Vec<bool> = out.iter().map(|&volts| volts > 1.0).collect();
        let flips: Vec<usize> = (1..driven.len())
            .filter(|&k| driven[k] != driven[k - 1])
            .collect();
        assert_eq!(flips.len(), 2, "{flips:?}");
        let [up, down] = [flips[0], flips[1]].map(|k| rail[k]);
        assert!((4.79..4.81).contains(&up), "on at {up} V");
        assert!((2.4..2.51).contains(&down), "off at {down} V");
    }
}

/// `vs` sags to 4 V, under the minimum and over the release: it warns and keeps driving. It
/// falls to 2 V, where both outputs let go at once, and comes back.
#[test]
fn a_sag_warns_and_a_drop_lets_go_until_the_supply_returns() {
    let mut rig = Rig::new(l298(), 5.0, [true, true, false, false]);
    rig.vs = steps(9.0, &[(MS, 4.0), (2 * MS, 2.0), (3 * MS, 9.0)]);
    rig.extra.push(resistor("down", "out1", "gnd", 10_000.0));
    rig.stop_ps = 4 * MS;
    let mut session = rig.open();
    assert!(at(&mut session, MS - US, "#net.out1") > 8.0);
    assert!(at(&mut session, 2 * MS - US, "#net.out1") > 3.0);
    assert!(at(&mut session, 2 * MS + 1, "#net.out1") < 1e-3);
    // The outputs come back after the enable's delay.
    assert!(at(&mut session, 3 * MS + 299 * NS, "#net.out1") < 1e-3);
    assert!(at(&mut session, 3 * MS + 301 * NS, "#net.out1") > 8.0);
    assert_eq!(warnings(&session), ["rating.supply_low #u1.pin.vs"]);
}

/// A supply that carries the bridge off and not on: 9 V behind 300 ohm, where the L298 with its
/// outputs on takes the rail under its release. The run neither fails to settle nor drives.
#[test]
fn a_supply_too_weak_to_start_from_settles() {
    let mut rig = Rig::new(l298(), 5.0, [true, true, false, false]);
    rig.nets.push("rail");
    rig.bridge["pins"]["vs"] = "rail".into();
    rig.extra = vec![
        resistor("r_weak", "vs", "rail", 300.0),
        resistor("across", "out1", "out2", 10.0),
        json!({ "name": "c1", "kind": "capacitor", "pins": { "a": "rail", "b": "gnd" },
                "capacitance": val(1e-6, "F"), "initial": null }),
    ];
    rig.stop_ps = MS;
    let mut session = rig.open();
    session.advance_to(Time::from_ps(MS));
    assert_eq!(session.status(), Status::Stopped, "{:?}", session.fault());
    let found = warnings(&session);
    assert!(
        found.contains(&"rating.supply_low #u1.pin.vs".to_string()),
        "{found:?}"
    );
}

/// A stalled motor's worth of current, 2.4 A for 60 ms, against 2 A sustained, 9 V on a 7 V input,
/// an undriven middle level on another, and 3 V across the sense resistor. Each names its pin.
#[test]
fn it_warns_of_its_output_current_its_inputs_and_its_sense_pin() {
    let mut bridge = l298();
    bridge["ratings"] = json!({
        "output_current": { "value": 2.0, "unit": "A", "basis":
            { "sustained": { "average": "mean", "tau": val(0.0102, "s"), "peak": val(3.0, "A") } } },
        "power": { "value": 5.0, "unit": "W" },
        "vs_voltage": val(50.0, "V"), "vcc_voltage": val(7.0, "V"),
        "input_voltage": val(7.0, "V"), "input_below_gnd": val(0.3, "V"),
        "sense_voltage": val(2.3, "V"), "sense_below_gnd": val(1.0, "V"),
    });
    let mut rig = Rig::new(bridge.clone(), 5.0, [true, true, false, false]);
    rig.vs = val(20.0, "V");
    rig.extra.push(load("out1", "out2", 1.9));
    rig.stop_ps = 60 * MS;
    rig.max_step_ps = MS;
    let mut session = rig.open();
    session.advance_to(Time::from_ps(60 * MS));
    assert_eq!(warnings(&session), ["rating.power #u1.p"]);

    let mut rig = Rig::new(bridge, 5.0, [true, true, false, false]);
    rig.vs = val(20.0, "V");
    rig.inputs[1] = val(9.0, "V");
    rig.inputs[2] = steps(0.0, &[(10 * MS, 1.8)]);
    rig.extra = vec![
        load("out1", "out2", 2.4),
        resistor("rs2", "low", "gnd", 1.25),
    ];
    rig.nets.push("low");
    rig.bridge["pins"]["sense"] = "low".into();
    rig.stop_ps = 60 * MS;
    rig.max_step_ps = MS;
    let mut session = rig.open();
    session.advance_to(Time::from_ps(60 * MS));
    let found = warnings(&session);
    for want in [
        "rating.current #u1.pin.out1",
        "rating.current #u1.pin.out2",
        "rating.power #u1.p",
        "rating.voltage #u1.pin.in1",
        "rating.voltage #u1.pin.sense",
        "chip.input_level #u1.pin.in2",
    ] {
        assert!(
            found.iter().any(|line| line.starts_with(want)),
            "{want} not in {found:?}"
        );
    }
}

/// A seeded xorshift, so a failing chunking replays.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// A motor on each bridge, advanced in seeded calls with `in1` and `en` set at their ends, some
/// inside a delay still pending. A setting rewinds the run to its time. Each grid row the session
/// passes, and its warnings, are those of one batch run of the same settings, bit for bit.
#[test]
fn a_split_run_with_inputs_reads_the_batch_of_its_settings() {
    let grid = 5 * US;
    for (seed, bridge, vcc) in [(7, l298(), 5.0), (42, l298(), 5.0), (2026, tb6612(), 3.3)] {
        let mut rig = Rig::new(bridge, vcc, [true, true, false, true]);
        rig.extra = vec![motor()];
        rig.extra.extend(diodes());
        rig.stop_ps = 400 * US;
        rig.max_step_ps = grid;
        let json = rig.json();
        let mut landed = netlist::parse(json.as_bytes()).unwrap();
        let mut session = rig.open();
        let mut rng = Rng(seed);
        let sources = ["v_en", "v_in1"].map(|name| Name::new(name).unwrap());
        let mut read: Vec<(u64, Vec<u64>)> = Vec::new();
        let row = |session: &Session| {
            let probe = session.probe().unwrap();
            let values = probe.values().iter().map(|value| value.get().to_bits());
            (probe.at().as_ps(), values.collect())
        };
        loop {
            let target = session.now().as_ps()
                + match rng.below(3) {
                    0 => 1 + rng.below(4 * US),
                    1 => 1 + rng.below(100 * NS),
                    _ => 1 + rng.below(30 * US),
                };
            let mut next = (session.now().as_ps() / grid + 1) * grid;
            while next < target && session.status() == Status::Running {
                session.advance_to(Time::from_ps(next));
                read.push(row(&session));
                next += grid;
            }
            if session.status() == Status::Running {
                session.advance_to(Time::from_ps(target));
            }
            if session.status() != Status::Running {
                break;
            }
            let part = sources[rng.below(2) as usize].clone();
            let value = Finite::new([0.0, vcc][rng.below(2) as usize]).unwrap();
            let field = "voltage".to_string();
            let setting = Setting::Level {
                field: field.clone(),
                value,
            };
            let input = Input {
                part: part.clone(),
                at: session.now(),
                setting,
            };
            match session.apply(&input) {
                Ok(applied) => {
                    let id = landed.part_id(&part).unwrap();
                    landed.append(id, applied.at, Appended::Level { field, value });
                }
                Err(Rejected::NoChange) => {}
                Err(other) => panic!("seed {seed}: {other:?}"),
            }
        }
        assert_eq!(session.status(), Status::Stopped, "seed {seed}");
        let results = orbe_engine::simulate(&landed);
        let batch: Vec<_> = (results.diagnostics().iter())
            .filter(|found| {
                found.severity() == Severity::Warning && found.code() != "trace.row_interpolated"
            })
            .cloned()
            .collect();
        assert_eq!(session.diagnostics(), batch, "seed {seed}: warnings");
        let trace = results.trace().unwrap();
        assert!(read.len() > 50, "seed {seed}: {} rows", read.len());
        for (at, values) in read {
            let k = (at / grid) as usize;
            assert_eq!(trace.time()[k].as_ps(), at, "seed {seed}");
            let want: Vec<u64> = (0..values.len())
                .map(|c| trace.column(c)[k].to_bits())
                .collect();
            assert_eq!(values, want, "seed {seed}: row at {at} ps");
        }
    }
}
