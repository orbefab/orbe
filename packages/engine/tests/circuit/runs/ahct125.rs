//! A 74AHCT125 on a 5 V supply takes 3.3 V logic on gate 1 and drives a 5 V output, with its
//! delays, its output enable, its TTL levels, its ratings, and its supply, unpowered at t = 0,
//! sagging and returning, and split into calls with inputs that rewind it.

use std::str::FromStr;

use orbe_engine::blob::Blobs;
use orbe_engine::diagnostic::Severity;
use orbe_engine::finite::Finite;
use orbe_engine::name::{Name, Ref};
use orbe_engine::netlist::{self, Appended};
use orbe_engine::{Input, Rejected, Session, Setting, Status};
use orbe_model::Time;

const NS: u64 = 1_000;
const US: u64 = 1_000_000;
const DELAY: u64 = 3_800;
const ENABLE: u64 = 3_600;
const DISABLE: u64 = 4_600;

fn val(value: f64, unit: &str) -> serde_json::Value {
    serde_json::json!({ "value": value, "unit": unit })
}

fn source(name: &str, net: &str, voltage: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "name": name, "kind": "voltage_source", "pins": { "p": net, "n": "gnd" }, "voltage": voltage,
    })
}

fn steps(initial: f64, events: &[(u64, f64)]) -> serde_json::Value {
    let events: Vec<_> = events
        .iter()
        .map(|&(t_ps, volts)| serde_json::json!({ "t_ps": t_ps, "level": val(volts, "V") }))
        .collect();
    serde_json::json!({ "kind": "steps", "initial": val(initial, "V"), "events": events })
}

fn resistor(name: &str, a: &str, b: &str, ohm: f64) -> serde_json::Value {
    serde_json::json!({
        "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
        "resistance": val(ohm, "ohm"), "ratings": { "power": null },
    })
}

/// The part's card values, SCLS264R.
fn rated() -> serde_json::Value {
    serde_json::json!({
        "pin_current": val(0.025, "A"),
        "supply_current": val(0.05, "A"),
        "rail_margin": val(0.5, "V"),
        "supply_voltage": val(7.0, "V"),
        "input_voltage": val(7.0, "V"),
        "supply_min": val(4.5, "V"),
        "supply_max": val(5.5, "V"),
    })
}

/// `u1` with gate 1 on nets `a1`, `oe1` and `y1`, and gates 2 to 4 on `a2`, `oe2` and `y2`
/// and so on. `VCC` on `vcc`.
fn buffer() -> serde_json::Value {
    serde_json::json!({
        "name": "u1", "kind": "ahct125",
        "pins": {
            "OE1": "oe1", "A1": "a1", "Y1": "y1", "OE2": "oe2", "A2": "a2", "Y2": "y2", "GND": "gnd",
            "Y3": "y3", "A3": "a3", "OE3": "oe3", "Y4": "y4", "A4": "a4", "OE4": "oe4", "VCC": "vcc",
        },
        "output": {
            "high_drop": val(0.0, "V"), "high_resistance": val(70.0, "ohm"),
            "low_drop": val(0.0, "V"), "low_resistance": val(45.0, "ohm"),
        },
        "input_threshold": { "low": val(0.8, "V"), "high": val(2.0, "V") },
        "delay": { "value": DELAY, "unit": "ps" },
        "enable_delay": { "value": ENABLE, "unit": "ps" },
        "disable_delay": { "value": DISABLE, "unit": "ps" },
        "ratings": rated(),
    })
}

/// A circuit with the buffer. Sources set `vcc`, `a1` and `oe1`, and every other input sits on
/// ground through 1 kohm. Each output has 10 kohm to ground. A source holds `five` at 5 V for a
/// pull-up in `extra`.
struct Rig {
    vcc: serde_json::Value,
    a1: serde_json::Value,
    oe1: serde_json::Value,
    extra: Vec<serde_json::Value>,
    stop_ps: u64,
}

impl Rig {
    fn new(a1: serde_json::Value) -> Rig {
        Rig {
            vcc: val(5.0, "V"),
            a1,
            oe1: val(0.0, "V"),
            extra: Vec::new(),
            stop_ps: 50 * US,
        }
    }

    fn json(&self) -> serde_json::Value {
        let mut parts = vec![
            source("vcc", "vcc", self.vcc.clone()),
            source("a1", "a1", self.a1.clone()),
            source("oe1", "oe1", self.oe1.clone()),
            source("five", "five", val(5.0, "V")),
            buffer(),
        ];
        for net in ["a2", "a3", "a4", "oe2", "oe3", "oe4"] {
            parts.push(resistor(&format!("r_{net}"), net, "gnd", 1_000.0));
        }
        for net in ["y1", "y2", "y3", "y4"] {
            parts.push(resistor(&format!("load_{net}"), net, "gnd", 10_000.0));
        }
        parts.extend(self.extra.iter().cloned());
        serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": { "transient": {
                "stop_ps": self.stop_ps, "max_step_ps": US, "grid_ps": US,
            } },
            "ground": "gnd",
            "nets": [
                "gnd", "vcc", "five", "a1", "a2", "a3", "a4", "oe1", "oe2", "oe3", "oe4",
                "y1", "y2", "y3", "y4",
            ],
            "parts": parts,
        })
    }

    fn open(&self) -> Session {
        let json = self.json();
        Session::open_json(json.to_string().as_bytes(), &Blobs::new())
            .unwrap_or_else(|err| panic!("{err:?}\n{json}"))
    }
}

fn read(session: &Session, reference: &str) -> f64 {
    session
        .probe()
        .unwrap()
        .get(&Ref::from_str(reference).unwrap())
        .unwrap_or_else(|| panic!("{reference} is not a column"))
        .get()
}

fn y1_at(session: &mut Session, at: u64) -> f64 {
    let status = session.advance_to(Time::from_ps(at));
    assert_ne!(status, Status::Faulted, "{:?}", session.fault());
    read(session, "#net.y1")
}

/// Each warning as its code and its refs.
fn warnings(session: &Session) -> Vec<String> {
    session
        .diagnostics()
        .iter()
        .map(|found| {
            let refs: Vec<String> = found.refs().iter().map(ToString::to_string).collect();
            format!("{} {}", found.code(), refs.join(" "))
        })
        .collect()
}

#[test]
fn a_3v3_input_drives_the_5v_output_a_delay_later() {
    let edge = 10 * US;
    let fall = 20 * US;
    let mut session = Rig::new(steps(0.0, &[(edge, 3.3), (fall, 0.0)])).open();
    assert!(y1_at(&mut session, edge - NS) < 0.01);
    assert!(y1_at(&mut session, edge + DELAY - 100) < 0.01);
    let high = y1_at(&mut session, edge + DELAY + 100);
    // 5 V through the 70 ohm stage into 10 kohm.
    let want = 5.0 * 10_000.0 / 10_070.0;
    assert!((high - want).abs() < 1e-3, "Y1 is {high} V, want {want}");
    assert!(y1_at(&mut session, fall + DELAY - 100) > 4.9);
    assert!(y1_at(&mut session, fall + DELAY + 100) < 0.01);
    assert_eq!(warnings(&session), Vec::<String>::new());
}

#[test]
fn output_enable_high_lets_the_pull_up_take_the_output() {
    let mut rig = Rig::new(val(0.0, "V"));
    let off = 10 * US;
    let on = 20 * US;
    rig.oe1 = steps(0.0, &[(off, 3.3), (on, 0.0)]);
    rig.extra = vec![resistor("pull", "five", "y1", 10_000.0)];
    let mut session = rig.open();
    assert!(y1_at(&mut session, off - NS) < 0.05);
    assert!(y1_at(&mut session, off + DISABLE - 100) < 0.05);
    // Released, the pull-up and the load split 5 V in half.
    let released = y1_at(&mut session, off + DISABLE + 100);
    assert!((released - 2.5).abs() < 1e-6, "Y1 is {released} V");
    assert!((y1_at(&mut session, on + ENABLE - 100) - 2.5).abs() < 1e-6);
    assert!(y1_at(&mut session, on + ENABLE + 100) < 0.05);
    assert_eq!(warnings(&session), Vec::<String>::new());
}

/// The inputs switch at the card's volts over ground, whatever the supply, and hold their level
/// between the two.
#[test]
fn inputs_read_ttl_levels_and_hold_between_them() {
    let at = |k: u64| k * 10 * US;
    let mut session = Rig::new(steps(
        0.0,
        &[(at(1), 1.9), (at(2), 2.1), (at(3), 1.0), (at(4), 0.7)],
    ))
    .open();
    assert!(y1_at(&mut session, at(2) - NS) < 0.01, "1.9 V reads low");
    assert!(y1_at(&mut session, at(3) - NS) > 4.9, "2.1 V reads high");
    assert!(y1_at(&mut session, at(4) - NS) > 4.9, "1.0 V keeps it high");
    assert!(
        y1_at(&mut session, at(4) + DELAY + 100) < 0.01,
        "0.7 V reads low"
    );
}

/// With `VCC` at 0 V from t = 0 and 3.3 V on `A1`, `Y1` stays on its load at 0 V and nothing
/// warns: the input's ceiling is 7 V over ground, not `VCC` plus a margin.
#[test]
fn unpowered_at_t0_drives_nothing_and_stays_quiet() {
    let mut rig = Rig::new(val(3.3, "V"));
    rig.vcc = val(0.0, "V");
    let mut session = rig.open();
    for at in [0, 1, 10 * US, 40 * US] {
        let y1 = y1_at(&mut session, at);
        assert!(y1.abs() < 1e-9, "Y1 is {y1} V at {at} ps");
    }
    assert!(read(&session, "#net.y2").abs() < 1e-9);
    assert_eq!(warnings(&session), Vec::<String>::new());
}

/// The supply sags to 4 V, under the 4.5 V minimum and over the 2 V the part drives from: it
/// warns and keeps buffering. Then it falls to 1 V, where the outputs go open and the pull-up
/// lifts `Y1` past `VCC` plus 0.5 V, which warns too, and comes back to 5 V, where `Y1` takes
/// `A1` at once.
#[test]
fn a_sag_warns_keeps_buffering_and_a_drop_releases_until_the_supply_returns() {
    let ms = 1_000 * US;
    let mut rig = Rig::new(steps(0.0, &[(2 * ms, 3.3)]));
    rig.vcc = steps(
        5.0,
        &[(ms, 4.0), (3 * ms, 5.0), (4 * ms, 1.0), (5 * ms, 5.0)],
    );
    rig.extra = vec![resistor("pull", "five", "y1", 10_000.0)];
    rig.stop_ps = 6 * ms;
    let mut session = rig.open();
    assert!(y1_at(&mut session, ms - US) < 0.05);
    assert!(
        y1_at(&mut session, 2 * ms - US) < 0.05,
        "still drives low at 4 V"
    );
    // 4 V through 70 ohm against the 10 kohm load and the 10 kohm pull from 5 V.
    let sagged = y1_at(&mut session, 2 * ms + US);
    assert!((3.9..4.1).contains(&sagged), "Y1 is {sagged} V at 4 V");
    let down = y1_at(&mut session, 4 * ms + US);
    assert!((down - 2.5).abs() < 1e-6, "Y1 is {down} V with VCC at 1 V");
    let back = y1_at(&mut session, 5 * ms + 1);
    assert!(back > 4.9, "Y1 is {back} V once VCC returns");
    assert_eq!(
        warnings(&session),
        ["rating.supply_low #u1.pin.VCC", "rating.voltage #u1.pin.Y1"]
    );
}

/// Four outputs high into 22 ohm each pass the 25 mA pin and the 50 mA supply ratings.
#[test]
fn four_outputs_into_22_ohm_warn_on_each_pin_and_the_supply() {
    let mut rig = Rig::new(val(3.3, "V"));
    for net in ["y1", "y2", "y3", "y4"] {
        rig.extra
            .push(resistor(&format!("short_{net}"), net, "gnd", 22.0));
    }
    let mut json = rig.json();
    // Every input high.
    for part in json["parts"].as_array_mut().unwrap() {
        if ["r_a2", "r_a3", "r_a4"].contains(&part["name"].as_str().unwrap()) {
            part["pins"]["b"] = "a1".into();
        }
    }
    let mut session = Session::open_json(json.to_string().as_bytes(), &Blobs::new()).unwrap();
    session.advance_to(Time::from_ps(50 * US));
    let found = warnings(&session);
    // The outputs source from `VCC` into loads on ground, so only `VCC` carries the sum.
    for pin in ["Y1", "Y2", "Y3", "Y4", "VCC"] {
        let want = format!("rating.current #u1.pin.{pin}");
        assert!(found.contains(&want), "{want} missing from {found:?}");
    }
}

/// A supply of 6 V is over the 5.5 V operating maximum, and 7.5 V on `A1` is over the 7 V
/// input rating. Both warn, and the part keeps buffering.
#[test]
fn a_6v_supply_and_a_7v5_input_warn() {
    let mut rig = Rig::new(val(7.5, "V"));
    rig.vcc = val(6.0, "V");
    let mut session = rig.open();
    assert!(y1_at(&mut session, 10 * US) > 5.9);
    let found = warnings(&session);
    assert!(
        found.iter().any(|line| line.ends_with("#u1.pin.VCC")),
        "{found:?}"
    );
    assert!(
        found.contains(&"rating.voltage #u1.pin.A1".to_string()),
        "{found:?}"
    );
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

/// A session advanced in seeded calls, with `A1` and `OE1` set at call ends so the run rewinds
/// to each, reads at every grid row it passes what a batch run of the netlist with each setting
/// appended holds there, and the batch's warnings, bit for bit. Some settings land inside a delay
/// still pending. A setting rewinds the run only to its own time, so a row read before it is
/// final.
#[test]
fn a_split_run_with_inputs_reads_the_batch_of_its_landings() {
    let grid = US;
    for seed in [1, 7, 42, 2026] {
        let mut rig = Rig::new(val(0.0, "V"));
        rig.stop_ps = 200 * US;
        rig.extra = vec![resistor("pull", "five", "y1", 10_000.0)];
        let json = rig.json().to_string();
        let mut landed = netlist::parse(json.as_bytes()).unwrap();
        let mut session = Session::open_json(json.as_bytes(), &Blobs::new()).unwrap();
        let mut rng = Rng(seed);
        let sources = [Name::new("a1").unwrap(), Name::new("oe1").unwrap()];
        let mut read: Vec<(Time, Vec<(Ref, u64)>)> = Vec::new();
        let row = |session: &Session| {
            let probe = session.probe().unwrap();
            let columns = probe
                .refs()
                .iter()
                .zip(probe.values())
                .map(|(column, value)| (column.clone(), value.get().to_bits()))
                .collect();
            (probe.at(), columns)
        };
        read.push(row(&session));
        loop {
            let stride = match rng.below(4) {
                0 => 1 + rng.below(DELAY),
                1 => 1 + rng.below(10 * NS),
                _ => 1 + rng.below(20 * US),
            };
            let target = session.now().as_ps() + stride;
            let mut status = Status::Running;
            let mut next = (session.now().as_ps() / grid + 1) * grid;
            while next < target && status == Status::Running {
                status = session.advance_to(Time::from_ps(next));
                if session.now().as_ps() == next {
                    read.push(row(&session));
                }
                next += grid;
            }
            if status == Status::Running {
                status = session.advance_to(Time::from_ps(target));
            }
            if status != Status::Running {
                break;
            }
            let part = &sources[rng.below(2) as usize];
            let volts = Finite::new([0.0, 1.0, 3.3][rng.below(3) as usize]).unwrap();
            let input = Input {
                part: part.clone(),
                at: session.now(),
                setting: Setting::Level {
                    field: "voltage".to_string(),
                    value: volts,
                },
            };
            match session.apply(&input) {
                Ok(applied) => {
                    let id = landed.part_id(part).unwrap();
                    landed.append(
                        id,
                        applied.at,
                        Appended::Level {
                            field: "voltage".to_string(),
                            value: volts,
                        },
                    );
                }
                Err(Rejected::NoChange) => {}
                Err(other) => panic!("seed {seed}: {other:?}"),
            }
            if session.now().as_ps().is_multiple_of(grid) {
                read.push(row(&session));
            }
        }
        assert_eq!(session.status(), Status::Stopped, "seed {seed}");
        if read.last().map(|(at, _)| *at) != Some(session.now()) {
            read.push(row(&session));
        }
        let results = orbe_engine::simulate(&landed);
        let batch: Vec<_> = results
            .diagnostics()
            .iter()
            .filter(|found| {
                found.severity() == Severity::Warning && found.code() != "trace.row_interpolated"
            })
            .cloned()
            .collect();
        assert_eq!(session.diagnostics(), batch, "seed {seed}: warnings");
        let trace = results.trace().unwrap();
        let rows: Vec<u64> = read.iter().map(|(at, _)| at.as_ps()).collect();
        let want: Vec<u64> = (0..trace.rows() as u64).map(|k| k * grid).collect();
        assert_eq!(rows, want, "seed {seed}: rows read");
        for (at, columns) in &read {
            let k = trace.time().iter().position(|t| t == at).unwrap();
            assert_eq!(columns.len(), trace.columns().len(), "seed {seed}");
            for (column, bits) in columns {
                let j = trace.columns().iter().position(|c| c == column).unwrap();
                assert_eq!(
                    *bits,
                    trace.column(j)[k].to_bits(),
                    "seed {seed}: {column} at {} ps",
                    at.as_ps()
                );
            }
        }
    }
}
