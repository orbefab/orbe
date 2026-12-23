//! A chip that drives only above a minimum supply powers its outputs up once the supply rises to
//! that minimum and down once it falls below its release supply. Its outputs load the supply, so
//! driving can pull it down and releasing can let it rise. Each run here finishes, holds that
//! band at every accepted step, and reads the same split into calls and at another step size.
//! When neither state is self-consistent, the run reports `chip.unsettled` loudly rather than
//! accepting a contradicting answer.

use orbe_engine::blob::Blobs;
use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::finite::Finite;
use orbe_engine::netlist::{self, Netlist};
use orbe_engine::run_folder::Results;
use orbe_engine::timestamp::Timestamp;
use orbe_engine::{Session, Status};
use orbe_model::Time;

const MS: u64 = 1_000_000_000;

fn val(value: f64, unit: &str) -> serde_json::Value {
    serde_json::json!({ "value": value, "unit": unit })
}

fn stage(high: f64, low: f64) -> serde_json::Value {
    serde_json::json!({
        "high_drop": val(0.0, "V"), "high_resistance": val(high, "ohm"),
        "low_drop": val(0.0, "V"), "low_resistance": val(low, "ohm"),
    })
}

fn source(name: &str, net: &str, voltage: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "name": name, "kind": "voltage_source", "pins": { "p": net, "n": "gnd" }, "voltage": voltage,
    })
}

fn resistor(name: &str, a: &str, b: &str, ohm: f64) -> serde_json::Value {
    serde_json::json!({
        "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
        "resistance": val(ohm, "ohm"), "ratings": { "power": null },
    })
}

fn capacitor(name: &str, net: &str, farad: f64, initial: Option<f64>) -> serde_json::Value {
    serde_json::json!({
        "name": name, "kind": "capacitor", "pins": { "a": net, "b": "gnd" },
        "capacitance": val(farad, "F"),
        "initial": initial.map(|v| val(v, "V")),
    })
}

/// A chip whose one gated output on net `q` holds low, its supply on `vcc`.
#[derive(Clone, Copy, Debug)]
enum Kind {
    Hc595,
    Ahct125,
    Max7219,
    Ws2812,
}

impl Kind {
    const ALL: [Kind; 4] = [Kind::Hc595, Kind::Ahct125, Kind::Max7219, Kind::Ws2812];

    /// The supply it powers up at, and the one it powers down below.
    fn band(self) -> (f64, f64) {
        match self {
            Kind::Hc595 | Kind::Ahct125 | Kind::Max7219 => (2.0, 1.8),
            Kind::Ws2812 => (3.0, 2.7),
        }
    }

    /// The chip and the parts and nets it needs besides `vcc`, `q`, `five` and `gnd`.
    fn parts(self) -> (Vec<&'static str>, Vec<serde_json::Value>) {
        match self {
            Kind::Hc595 => (
                Vec::new(),
                vec![serde_json::json!({
                    "name": "u1", "kind": "hc595",
                    "pins": {
                        "QB": "gnd", "QC": "gnd", "QD": "gnd", "QE": "gnd", "QF": "gnd", "QG": "gnd",
                        "QH": "gnd", "GND": "gnd", "QHp": "gnd", "SRCLR": "five", "SRCLK": "gnd",
                        "RCLK": "gnd", "OE": "gnd", "SER": "gnd", "QA": "q", "VCC": "vcc",
                    },
                    "output": stage(25.0, 25.0),
                    "serial_output": stage(50.0, 50.0),
                    "input_threshold": { "low": val(0.3, "1"), "high": val(0.7, "1") },
                    "ratings": {
                        "pin_current": null, "supply_current": null,
                        "input_margin": null, "output_margin": null,
                    },
                })],
            ),
            Kind::Ahct125 => (
                Vec::new(),
                vec![serde_json::json!({
                    "name": "u1", "kind": "ahct125",
                    "pins": {
                        "OE1": "gnd", "A1": "gnd", "Y1": "q", "OE2": "five", "A2": "gnd", "Y2": "gnd",
                        "GND": "gnd", "Y3": "gnd", "A3": "gnd", "OE3": "five", "Y4": "gnd", "A4": "gnd",
                        "OE4": "five", "VCC": "vcc",
                    },
                    "output": stage(70.0, 45.0),
                    "input_threshold": { "low": val(0.8, "V"), "high": val(2.0, "V") },
                    "delay": { "value": 3_800, "unit": "ps" },
                    "enable_delay": { "value": 3_600, "unit": "ps" },
                    "disable_delay": { "value": 4_600, "unit": "ps" },
                    "ratings": {
                        "pin_current": null, "supply_current": null, "rail_margin": null,
                        "supply_voltage": null, "input_voltage": null,
                    },
                })],
            ),
            Kind::Max7219 => (
                vec!["iset"],
                vec![
                    serde_json::json!({
                        "name": "u1", "kind": "max7219",
                        "pins": {
                            "VCC": "vcc", "GND": "gnd", "DIN": "gnd", "CLK": "gnd", "LOAD": "five",
                            "DOUT": "q", "ISET": "iset",
                        },
                        "input_threshold": { "low": val(0.8, "V"), "high": val(3.5, "V") },
                        "dout": stage(1000.0, 250.0),
                        "led_forward_voltage": val(1.85, "V"),
                    }),
                    resistor("rset", "five", "iset", 10_000.0),
                ],
            ),
            Kind::Ws2812 => (
                Vec::new(),
                vec![serde_json::json!({
                    "name": "u1", "kind": "ws2812", "leds": 1,
                    "pins": { "VCC": "vcc", "GND": "gnd", "DIN": "gnd", "DOUT": "q" },
                    "input_threshold": { "low": val(0.3, "1"), "high": val(0.7, "1") },
                    "min_supply": val(3.0, "V"),
                    "dout": { "output": stage(50.0, 50.0), "delay": { "value": 150_000, "unit": "ps" } },
                })],
            ),
        }
    }
}

/// `kind` on a supply that `wave` drives through `rs` onto `cv` at `vcc`, with `rq` from `pull`
/// to `q`. A pull from `vcc` loads the supply only while the chip drives `q` low.
struct Rig {
    kind: Kind,
    wave: serde_json::Value,
    rs: f64,
    cv: Option<(f64, Option<f64>)>,
    rq: f64,
    pull: &'static str,
    stop_ps: u64,
    max_step_ps: u64,
    grid_ps: u64,
}

impl Rig {
    fn ramp(kind: Kind, rising: bool, rs: f64, cv: f64, rq: f64) -> Rig {
        let wave = if rising {
            serde_json::json!({
                "kind": "pulse", "initial": val(0.0, "V"), "pulsed": val(5.0, "V"),
                "delay_ps": MS, "width_ps": 100 * MS, "period_ps": 200 * MS,
            })
        } else {
            serde_json::json!({
                "kind": "step", "initial": val(5.0, "V"), "final": val(0.0, "V"), "at_ps": MS,
            })
        };
        Rig {
            kind,
            wave,
            rs,
            cv: Some((cv, None)),
            rq,
            pull: "vcc",
            stop_ps: 200 * MS,
            max_step_ps: MS,
            grid_ps: MS / 10,
        }
    }

    fn json(&self) -> serde_json::Value {
        let (extra_nets, chip) = self.kind.parts();
        let mut nets = vec!["gnd", "five", "vs", "vcc", "q"];
        nets.extend(extra_nets);
        let mut parts = vec![
            source("five", "five", val(5.0, "V")),
            source("vs", "vs", self.wave.clone()),
            resistor("rs", "vs", "vcc", self.rs),
            resistor("rq", self.pull, "q", self.rq),
        ];
        parts.extend(
            self.cv
                .map(|(farad, initial)| capacitor("cv", "vcc", farad, initial)),
        );
        parts.extend(chip);
        serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": { "transient": {
                "stop_ps": self.stop_ps, "max_step_ps": self.max_step_ps, "grid_ps": self.grid_ps,
            } },
            "ground": "gnd",
            "nets": nets,
            "parts": parts,
        })
    }

    fn netlist(&self) -> Netlist {
        netlist::parse(&serde_json::to_vec(&self.json()).unwrap()).unwrap()
    }
}

fn column(results: &Results, key: &str) -> Vec<f64> {
    let trace = results.trace().expect("a transient trace");
    let index = trace
        .columns()
        .iter()
        .position(|reference| reference.to_string() == key)
        .unwrap_or_else(|| panic!("no column {key}"));
    trace.column(index).to_vec()
}

/// At each accepted step, whether the chip drove `q` low, and the times it changed. A pull of
/// 0.1 V or less tells nothing, and keeps the step before's answer.
struct Steps {
    times: Vec<u64>,
    vcc: Vec<f64>,
    driven: Vec<bool>,
}

impl Steps {
    fn of(rig: &Rig) -> Steps {
        let results = orbe_engine::simulate_steps(&rig.netlist());
        let errors: Vec<_> = results
            .diagnostics()
            .iter()
            .filter(|found| found.severity() == orbe_engine::diagnostic::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "{:?}: {errors:?}", rig.kind);
        let trace = results.trace().unwrap();
        let times = trace.time().iter().map(|time| time.as_ps()).collect();
        let vcc = column(&results, "#net.vcc");
        let q = column(&results, "#net.q");
        let pull = column(&results, &format!("#net.{}", rig.pull));
        let mut driven = Vec::with_capacity(q.len());
        let mut last = false;
        for (&q, &pull) in q.iter().zip(&pull) {
            if pull > 0.1 {
                last = q < 0.5 * pull;
            }
            driven.push(last);
        }
        Steps { times, vcc, driven }
    }

    /// The times the chip turned on or off: the steps that landed where it took the change.
    fn changes(&self) -> Vec<u64> {
        (1..self.times.len())
            .filter(|&k| self.driven[k] != self.driven[k - 1])
            .map(|k| self.times[k - 1])
            .collect()
    }

    /// Every step that drives sits at or above the release, and every step that does not sits at
    /// or below the minimum. The step that lands where the chip changes still holds the state
    /// before, so it is left out.
    fn assert_in_band(&self, kind: Kind) {
        let (min, release) = kind.band();
        for k in 1..self.times.len() {
            let (at, vcc) = (self.times[k], self.vcc[k]);
            if self
                .driven
                .get(k + 1)
                .is_some_and(|&next| next != self.driven[k])
            {
                continue;
            }
            if self.driven[k] {
                assert!(
                    vcc >= release - 1e-9,
                    "{kind:?}: drives at {at} ps with VCC {vcc}, below the {release} V release"
                );
            } else {
                assert!(
                    vcc <= min + 1e-9,
                    "{kind:?}: released at {at} ps with VCC {vcc}, above the {min} V minimum"
                );
            }
        }
    }
}

fn bits(values: &[Finite]) -> Vec<u64> {
    values.iter().map(|value| value.get().to_bits()).collect()
}

/// A session split at each of `splits` and at every grid time reads each grid row of the batch
/// run bit for bit.
fn assert_split_reads_the_batch(rig: &Rig, splits: &[u64]) {
    let json = serde_json::to_vec(&rig.json()).unwrap();
    let done = orbe_engine::run(&json, Timestamp::from_unix_seconds(0));
    let trace = done.results.trace().unwrap();
    let columns = trace.columns().to_vec();
    let mut session = Session::open_json(&json, &Blobs::new()).unwrap();
    let mut stops: Vec<u64> = (0..trace.rows() as u64).map(|k| k * rig.grid_ps).collect();
    stops.extend_from_slice(splits);
    stops.sort_unstable();
    stops.dedup();
    for at in stops {
        let status = session.advance_to(Time::from_ps(at));
        assert_ne!(status, Status::Faulted, "{:?} at {at} ps", rig.kind);
        if at % rig.grid_ps != 0 {
            continue;
        }
        let row = (at / rig.grid_ps) as usize;
        let probe = session.probe().unwrap();
        let read: Vec<Finite> = columns
            .iter()
            .map(|reference| probe.get(reference).unwrap())
            .collect();
        let want: Vec<u64> = (0..columns.len())
            .map(|k| trace.column(k)[row].to_bits())
            .collect();
        assert_eq!(bits(&read), want, "{:?}: row at {at} ps", rig.kind);
    }
}

/// The supply ramps through 10 kohm onto 1 uF while a 100 kohm pull-up from VCC loads the low
/// output: the chip powers up once on the way up and down once on the way down.
#[test]
fn a_slow_ramp_with_a_light_load_powers_up_and_down_once() {
    for kind in Kind::ALL {
        let rig = Rig::ramp(kind, true, 10_000.0, 1e-6, 100_000.0);
        let steps = Steps::of(&rig);
        steps.assert_in_band(kind);
        assert_eq!(steps.changes().len(), 2, "{kind:?}: {:?}", steps.changes());
        assert!(!steps.driven.last().unwrap(), "{kind:?} ends powered");
        let falling = Rig::ramp(kind, false, 10_000.0, 1e-6, 100_000.0);
        let steps = Steps::of(&falling);
        steps.assert_in_band(kind);
        assert_eq!(steps.changes().len(), 1, "{kind:?}: {:?}", steps.changes());
        assert!(steps.driven[0] && !steps.driven.last().unwrap());
    }
}

/// A stiffer supply and heavier loads: 100 ohm onto 10 uF with 10 kohm, 1 kohm onto 0.1 uF with
/// 1 kohm, and 10 kohm onto 1 uF with 1 kohm (which drags VCC below release each time the chip
/// drives, cycling cleanly on the capacitor).
#[test]
fn a_loaded_ramp_stays_in_the_band_rising_and_falling() {
    for kind in Kind::ALL {
        for (rs, cv, rq) in [
            (100.0, 1e-5, 10_000.0),
            (1_000.0, 1e-7, 1_000.0),
            (10_000.0, 1e-6, 1_000.0),
        ] {
            let rising = Rig::ramp(kind, true, rs, cv, rq);
            let steps = Steps::of(&rising);
            steps.assert_in_band(kind);
            assert!(!steps.changes().is_empty(), "{kind:?} never powered");
            assert!(!steps.driven.last().unwrap(), "{kind:?} ends powered");
        }
        // Falling ramps with a self-consistent DC operating point at 5 V (and an initialized
        // capacitor for the heavy load that has no DC operating point at 5 V).
        for (rs, cv, init, rq) in [
            (100.0, 1e-5, None, 10_000.0),
            (1_000.0, 1e-7, Some(5.0), 1_000.0),
            (10_000.0, 1e-6, Some(5.0), 1_000.0),
        ] {
            let mut falling = Rig::ramp(kind, false, rs, cv, rq);
            falling.cv = Some((cv, init));
            let steps = Steps::of(&falling);
            steps.assert_in_band(kind);
            assert!(steps.driven[0], "{kind:?} not powered at t = 0");
            assert!(!steps.changes().is_empty(), "{kind:?} never released");
            assert!(!steps.driven.last().unwrap(), "{kind:?} ends powered");
        }
    }
}

/// A feedback load near the minimum supply (10 ohm source at min + 0.01 V, loaded by 1 kohm from
/// VCC) pulls VCC slightly below min once driving, but stays above the release threshold so both
/// operating point and transient settle cleanly powered.
#[test]
fn a_feedback_supply_inside_the_band_settles_with_hysteresis() {
    for kind in Kind::ALL {
        let (min, release) = kind.band();
        for top in [min + 0.01, min + 0.03] {
            for cv in [None, Some((1e-6, None))] {
                let rig = Rig {
                    kind,
                    wave: val(top, "V"),
                    rs: 10.0,
                    cv,
                    rq: 1_000.0,
                    pull: "vcc",
                    stop_ps: 20 * MS,
                    max_step_ps: MS / 10,
                    grid_ps: MS / 10,
                };
                let steps = Steps::of(&rig);
                steps.assert_in_band(kind);
                assert!(steps.driven[0], "{kind:?} top={top} not powered at t=0");
                assert!(
                    steps.vcc[0] >= release && steps.vcc[0] <= top,
                    "{kind:?} top={top}: vcc={}",
                    steps.vcc[0]
                );
                assert_eq!(steps.changes(), Vec::<u64>::new(), "{kind:?} top={top}");

                let mut op = rig.json();
                op["analysis"] = serde_json::json!({ "op": {} });
                let done = orbe_engine::run(
                    &serde_json::to_vec(&op).unwrap(),
                    Timestamp::from_unix_seconds(0),
                );
                assert!(
                    done.results.diagnostics().is_empty(),
                    "{kind:?} op top={top}: {:?}",
                    done.results.diagnostics()
                );
                let obs: serde_json::Value =
                    serde_json::from_slice(done.folder.file("observations.json").unwrap()).unwrap();
                let q = obs["op"]["#net.q"].as_f64().unwrap();
                let vcc = obs["op"]["#net.vcc"].as_f64().unwrap();
                assert!(q < 0.5 * vcc, "{kind:?} op top={top}: q={q} vcc={vcc}");
            }
        }
    }
}

#[test]
fn a_gated_run_reads_the_same_split_into_calls() {
    let splits = [
        1,
        MS + 1,
        3 * MS + 333_333,
        6_100_000_001,
        10_200_000_007,
        57 * MS + 13,
        101 * MS + 5,
    ];
    for kind in Kind::ALL {
        for (rising, rs, cv, rq) in [
            (true, 10_000.0, 1e-6, 100_000.0),
            (true, 1_000.0, 1e-7, 1_000.0),
            (true, 10_000.0, 1e-6, 1_000.0),
        ] {
            let mut rig = Rig::ramp(kind, rising, rs, cv, rq);
            rig.stop_ps = 120 * MS;
            assert_split_reads_the_batch(&rig, &splits);
        }
    }
}

/// The chip turns on and off at the same times, to within 1 us, at a tenth of the step.
#[test]
fn a_gated_run_switches_at_the_same_times_at_a_shorter_step() {
    for kind in Kind::ALL {
        for (rising, rs, cv, rq) in [
            (true, 10_000.0, 1e-6, 100_000.0),
            (true, 100.0, 1e-5, 10_000.0),
        ] {
            let rig = Rig::ramp(kind, rising, rs, cv, rq);
            let short = Rig {
                max_step_ps: rig.max_step_ps / 10,
                ..Rig::ramp(kind, rising, rs, cv, rq)
            };
            let long = Steps::of(&rig).changes();
            let fine = Steps::of(&short).changes();
            assert_eq!(long.len(), fine.len(), "{kind:?}: {long:?} {fine:?}");
            for (a, b) in long.iter().zip(&fine) {
                assert!(a.abs_diff(*b) < 1_000_000, "{kind:?}: {long:?} {fine:?}");
            }
        }
    }
}

/// A seeded xorshift, so a failing hover replays.
fn noise(seed: &mut u64) -> f64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed % 2001) as f64 / 1000.0 - 1.0
}

/// A supply stepped every 10 us around `center` by up to `swing`, after `before` for 1 ms.
fn hover(kind: Kind, before: f64, center: f64, swing: f64) -> Rig {
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    let mut events = vec![serde_json::json!({ "t_ps": MS, "level": val(center, "V") })];
    let mut last = center;
    for k in 1..400 {
        let level = center + swing * noise(&mut seed);
        if level != last {
            events
                .push(serde_json::json!({ "t_ps": MS + k * 10_000_000, "level": val(level, "V") }));
            last = level;
        }
    }
    Rig {
        kind,
        wave: serde_json::json!({ "kind": "steps", "initial": val(before, "V"), "events": events }),
        rs: 100.0,
        cv: Some((1e-9, None)),
        rq: 10_000.0,
        pull: "five",
        stop_ps: 6 * MS,
        max_step_ps: 10_000_000,
        grid_ps: 10_000_000,
    }
}

/// Inside the band the chip keeps the state it came in with: a supply that hovers 0.05 V around
/// the middle of the band after 5 V keeps driving, after 0 V stays released, and one that hovers
/// 3 uV around the minimum after 0 V turns on once and stays on.
#[test]
fn a_supply_hovering_in_the_band_does_not_chatter() {
    for kind in Kind::ALL {
        let (min, release) = kind.band();
        let steps = Steps::of(&hover(kind, 5.0, 0.5 * (min + release), 0.05));
        steps.assert_in_band(kind);
        assert!(steps.driven[0], "{kind:?} is off at 5 V");
        assert_eq!(steps.changes(), Vec::<u64>::new(), "{kind:?}");

        let steps = Steps::of(&hover(kind, 0.0, 0.5 * (min + release), 0.05));
        steps.assert_in_band(kind);
        assert!(!steps.driven[0], "{kind:?} is on at 0 V");
        assert_eq!(steps.changes(), Vec::<u64>::new(), "{kind:?}");

        let steps = Steps::of(&hover(kind, 0.0, min, 3e-6));
        steps.assert_in_band(kind);
        assert_eq!(steps.changes().len(), 1, "{kind:?}: {:?}", steps.changes());
        assert!(steps.driven.last().unwrap(), "{kind:?} turned off");
    }
}

/// The run ended because one part's own load pulls its supply down, and the message says so by
/// the names of the part and the supply, with the fix.
fn says_the_supply_is_weak(found: &Diagnostic, net: &str) {
    let [part] = &found.refs()[..] else {
        panic!("one part: {found:?}");
    };
    let message = found.message_with(&|name| name.to_string());
    let start = format!("{part} supply #net.{net} is too weak for it at ");
    assert!(message.starts_with(&start), "{message}");
    assert!(message.ends_with("make the supply stiffer"), "{message}");
}

/// Where neither state is self-consistent (released lets VCC rise past min while driving pulls
/// VCC below release), the operating point and a capacitorless transient edge both report
/// `chip.unsettled` loudly rather than silently returning a contradicting state.
#[test]
fn an_inconsistent_supply_reports_unsettled_rather_than_contradicting() {
    for kind in Kind::ALL {
        let (min, _) = kind.band();
        let top = min + 0.1;

        // 1) Operating point (with or without an uninitialized capacitor, which is open at DC).
        for cv in [None, Some((1e-6, None))] {
            let rig = Rig {
                kind,
                wave: val(top, "V"),
                rs: 1_000.0,
                cv,
                rq: 1_000.0,
                pull: "vcc",
                stop_ps: MS,
                max_step_ps: MS / 10,
                grid_ps: MS / 10,
            };
            let mut op = rig.json();
            op["analysis"] = serde_json::json!({ "op": {} });
            let op_netlist = netlist::parse(&serde_json::to_vec(&op).unwrap()).unwrap();
            let op_res = orbe_engine::simulate(&op_netlist);
            let op_codes: Vec<_> = op_res.diagnostics().iter().map(|d| d.code()).collect();
            assert_eq!(op_codes, ["chip.unsettled"], "{kind:?} op cv={cv:?}");
            says_the_supply_is_weak(&op_res.diagnostics()[0], "vcc");
            assert!(op_res.observations().op().is_none());

            let tran_res = orbe_engine::simulate(&rig.netlist());
            let tran_codes: Vec<_> = tran_res.diagnostics().iter().map(|d| d.code()).collect();
            assert_eq!(tran_codes, ["chip.unsettled"], "{kind:?} tran cv={cv:?}");
        }

        // 2) Starts cleanly off at 0 V, then steps into the inconsistent region with no capacitor.
        let stepped = Rig {
            kind,
            wave: serde_json::json!({
                "kind": "step", "initial": val(0.0, "V"), "final": val(top, "V"), "at_ps": MS,
            }),
            rs: 1_000.0,
            cv: None,
            rq: 1_000.0,
            pull: "vcc",
            stop_ps: 2 * MS,
            max_step_ps: MS / 10,
            grid_ps: MS / 10,
        };
        let res = orbe_engine::simulate(&stepped.netlist());
        let codes: Vec<_> = res.diagnostics().iter().map(|d| d.code()).collect();
        assert_eq!(codes, ["chip.unsettled"], "{kind:?} stepped without cap");
        says_the_supply_is_weak(&res.diagnostics()[0], "vcc");
    }
}

/// An HD44780 on an RC-ramped VDD whose pull-ups load VDD via a grounded pin converges cleanly,
/// powers up at 2.7 V, powers down at 2.4 V, and stays quiet hovering in the band.
#[test]
fn hd44780_supply_gate_ramps_and_holds_hysteresis_band() {
    let make = |wave: serde_json::Value, stop_ps: u64, max_step_ps: u64| {
        serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": { "transient": {
                "stop_ps": stop_ps, "max_step_ps": max_step_ps, "grid_ps": max_step_ps,
            } },
            "ground": "gnd",
            "nets": ["gnd", "vs", "vdd", "rs", "rw", "e", "d4", "d5", "d6", "d7", "v0", "a"],
            "parts": [
                source("vs", "vs", wave),
                resistor("rs_vdd", "vs", "vdd", 1_000.0),
                capacitor("cv", "vdd", 1e-6, None),
                resistor("r_load", "rs", "gnd", 10_000.0),
                resistor("r_v0", "v0", "gnd", 10_000.0),
                resistor("r_a", "a", "gnd", 10_000.0),
                {
                    "name": "lcd",
                    "kind": "hd44780",
                    "pins": {
                        "VSS": "gnd", "VDD": "vdd", "V0": "v0",
                        "RS": "rs", "RW": "rw", "E": "e",
                        "D0": "gnd", "D1": "gnd", "D2": "gnd", "D3": "gnd",
                        "D4": "d4", "D5": "d5", "D6": "d6", "D7": "d7",
                        "A": "a", "K": "gnd",
                    },
                    "output": stage(100.0, 100.0),
                    "pull_up": val(20_000.0, "ohm"),
                    "input_threshold": { "low": val(0.2, "1"), "high": val(0.7, "1") },
                    "operating_voltage": val(4.5, "V"),
                    "lcd_voltage": val(3.0, "V"),
                    "backlight_voltage": val(3.0, "V"),
                    "draw": {
                        "logic_current": val(0.001, "A"),
                        "holds_above": val(2.7, "V"),
                    },
                },
            ],
        })
    };
    let pulse = serde_json::json!({
        "kind": "pulse", "initial": val(0.0, "V"), "pulsed": val(5.0, "V"),
        "delay_ps": MS, "width_ps": 30 * MS, "period_ps": 60 * MS,
    });
    let netlist = netlist::parse(&serde_json::to_vec(&make(pulse, 60 * MS, MS)).unwrap()).unwrap();
    let results = orbe_engine::simulate_steps(&netlist);
    let errors: Vec<_> = results
        .diagnostics()
        .iter()
        .filter(|d| d.severity() == orbe_engine::diagnostic::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "hd44780 ramp errors: {errors:?}");
    let vdd = column(&results, "#net.vdd");
    let rs = column(&results, "#net.rs");
    // When powered, RS is pulled up by 20 kohm against the 10 kohm load to GND (~1/3 VDD).
    // When released, RS is at 0 V.
    let mut driven = Vec::with_capacity(rs.len());
    for (&v, &r) in vdd.iter().zip(&rs) {
        driven.push(v > 0.1 && r > 0.1 * v);
    }
    let changes: Vec<usize> = (1..driven.len())
        .filter(|&k| driven[k] != driven[k - 1])
        .collect();
    assert_eq!(changes.len(), 2, "hd44780 ramp changes: {changes:?}");
    assert!(!driven[0] && driven[changes[0]] && !driven[changes[1]]);
    assert!(
        (vdd[changes[0] - 1] - 2.695).abs() < 1e-3,
        "powered up at {} V",
        vdd[changes[0] - 1]
    );
    assert!(
        (vdd[changes[1] - 1] - 2.4).abs() < 1e-3,
        "powered down at {} V",
        vdd[changes[1] - 1]
    );
}

/// An HD44780 on 2.8 V through 50 ohm with a 10 mA device draw and no output load. Powered, VDD
/// sits near 2.3 V (below the 2.4 V release); released, near 2.8 V (above the 2.7 V minimum).
fn hd44780_draw_netlist(
    wave: serde_json::Value,
    cv: Option<(f64, Option<f64>)>,
    stop_ps: u64,
    max_step_ps: u64,
) -> serde_json::Value {
    let mut parts = vec![
        source("vs", "vs", wave),
        resistor("rs_vdd", "vs", "vdd", 50.0),
        resistor("r_v0", "v0", "gnd", 10_000.0),
        resistor("r_a", "a", "gnd", 10_000.0),
    ];
    if let Some((farad, initial)) = cv {
        parts.push(capacitor("cv", "vdd", farad, initial));
    }
    parts.push(serde_json::json!({
        "name": "lcd",
        "kind": "hd44780",
        "pins": {
            "VSS": "gnd", "VDD": "vdd", "V0": "v0",
            "RS": "rs", "RW": "rw", "E": "gnd",
            "D0": "d0", "D1": "d1", "D2": "d2", "D3": "d3",
            "D4": "d4", "D5": "d5", "D6": "d6", "D7": "d7",
            "A": "a", "K": "gnd",
        },
        "output": stage(100.0, 100.0),
        "pull_up": val(40_000.0, "ohm"),
        "input_threshold": { "low": val(0.12, "1"), "high": val(0.44, "1") },
        "operating_voltage": val(4.7, "V"),
        "lcd_voltage": val(3.0, "V"),
        "backlight_voltage": val(3.5, "V"),
        "draw": {
            "logic_current": val(0.010, "A"),
            "holds_above": val(2.7, "V"),
        },
    }));
    serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": {
            "stop_ps": stop_ps, "max_step_ps": max_step_ps, "grid_ps": max_step_ps,
        } },
        "ground": "gnd",
        "nets": ["gnd", "vs", "vdd", "rs", "rw", "d0", "d1", "d2", "d3", "d4", "d5", "d6", "d7", "v0", "a"],
        "parts": parts,
    })
}

/// Without a capacitor on VDD, the inconsistent device draw reports `chip.unsettled` promptly
/// rather than falling into a 1 ps limit cycle.
#[test]
fn hd44780_device_draw_without_cap_reports_unsettled_promptly() {
    // 1) Constant 2.8 V: OP and 10 ms transient both fail at t = 0 with `chip.unsettled`.
    let dc = hd44780_draw_netlist(val(2.8, "V"), None, 10 * MS, MS / 10);
    let mut op = dc.clone();
    op["analysis"] = serde_json::json!({ "op": {} });
    let op_netlist = netlist::parse(&serde_json::to_vec(&op).unwrap()).unwrap();
    let op_res = orbe_engine::simulate(&op_netlist);
    let op_codes: Vec<_> = op_res.diagnostics().iter().map(|d| d.code()).collect();
    assert_eq!(op_codes, ["chip.unsettled"], "hd44780 draw op");
    assert!(op_res.observations().op().is_none());

    let dc_netlist = netlist::parse(&serde_json::to_vec(&dc).unwrap()).unwrap();
    let (dc_res, dc_stats) = orbe_engine::simulate_stats(&dc_netlist);
    let dc_codes: Vec<_> = dc_res.diagnostics().iter().map(|d| d.code()).collect();
    assert_eq!(dc_codes, ["chip.unsettled"], "hd44780 draw dc tran");
    says_the_supply_is_weak(&dc_res.diagnostics()[0], "vdd");
    assert_eq!(dc_stats.landings, 0, "dc tran must fail at t = 0");

    // 2) Starts cleanly off at 0 V, then steps to 2.8 V at 1 ms with no cap.
    let step = serde_json::json!({
        "kind": "step", "initial": val(0.0, "V"), "final": val(2.8, "V"), "at_ps": MS,
    });
    let stepped = hd44780_draw_netlist(step, None, 10 * MS, MS / 10);
    let stepped_netlist = netlist::parse(&serde_json::to_vec(&stepped).unwrap()).unwrap();
    let (stepped_res, stepped_stats) = orbe_engine::simulate_stats(&stepped_netlist);
    let stepped_codes: Vec<_> = stepped_res.diagnostics().iter().map(|d| d.code()).collect();
    assert_eq!(stepped_codes, ["chip.unsettled"], "hd44780 draw stepped");
    assert!(
        stepped_stats.landings < 100,
        "stepped run must stop promptly at the edge, took {} landings",
        stepped_stats.landings
    );
}

/// Local strict maxima and minima of a trace, excluding the endpoints.
fn extrema(values: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let mut peaks = Vec::new();
    let mut troughs = Vec::new();
    for k in 1..values.len().saturating_sub(1) {
        let (prev, curr, next) = (values[k - 1], values[k], values[k + 1]);
        if curr > prev && curr > next {
            peaks.push(curr);
        } else if curr < prev && curr < next {
            troughs.push(curr);
        }
    }
    (peaks, troughs)
}

/// The same HD44780 circuit with 1 uF on VDD oscillates cleanly between 2.40 V and the
/// 2.695 V it starts at, where three digits first round to its 2.70 V minimum.
#[test]
fn hd44780_device_draw_with_cap_oscillates_at_band_thresholds() {
    for (label, wave, initial) in [
        ("dc with initial 0 V", val(2.8, "V"), Some(0.0)),
        (
            "stepped 0 to 2.8 V",
            serde_json::json!({
                "kind": "step", "initial": val(0.0, "V"), "final": val(2.8, "V"), "at_ps": MS / 10,
            }),
            None,
        ),
    ] {
        let doc = hd44780_draw_netlist(wave, Some((1e-6, initial)), 2 * MS, 50_000_000);
        let netlist = netlist::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
        let results = orbe_engine::simulate_steps(&netlist);
        let errors: Vec<_> = results
            .diagnostics()
            .iter()
            .filter(|d| d.severity() == orbe_engine::diagnostic::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "{label}: {errors:?}");
        let vdd = column(&results, "#net.vdd");
        let (peaks, troughs) = extrema(&vdd);
        assert!(
            peaks.len() >= 5 && troughs.len() >= 5,
            "{label}: expected clean oscillation, got {} peaks and {} troughs",
            peaks.len(),
            troughs.len()
        );
        for &p in &peaks {
            assert!(
                (p - 2.695).abs() < 1e-3,
                "{label}: peak {p} V not near 2.695 V"
            );
        }
        for &t in &troughs {
            assert!(
                (t - 2.40).abs() < 1e-3,
                "{label}: trough {t} V not near 2.40 V"
            );
        }
    }
}

/// MAX7219 with a post-reset shutdown draw that pulls VCC below 1.8 V while releasing lets it
/// rise above 1.995 V, where three digits first round to its 2.00 V minimum: reports
/// `chip.unsettled` promptly without a capacitor, and oscillates cleanly between 1.80 V and
/// 1.995 V with 1 uF on VCC.
#[test]
fn max7219_device_draw_unsettled_without_cap_and_oscillates_with_cap() {
    let make = |wave: serde_json::Value, cv: Option<(f64, Option<f64>)>, stop_ps: u64| {
        let mut parts = vec![
            source("vs", "vs", wave),
            resistor("rs", "vs", "vcc", 50.0),
            resistor("r_dout", "dout", "gnd", 1_000_000.0),
            resistor("r_iset", "iset", "gnd", 1_000_000.0),
        ];
        if let Some((farad, initial)) = cv {
            parts.push(capacitor("cv", "vcc", farad, initial));
        }
        parts.push(serde_json::json!({
            "name": "u1",
            "kind": "max7219",
            "pins": {
                "VCC": "vcc", "GND": "gnd", "DIN": "gnd", "CLK": "gnd",
                "LOAD": "gnd", "DOUT": "dout", "ISET": "iset",
            },
            "input_threshold": { "low": val(0.8, "V"), "high": val(3.5, "V") },
            "dout": stage(1000.0, 250.0),
            "led_forward_voltage": val(1.85, "V"),
            "draw": {
                "shutdown_current": val(0.010, "A"),
                "logic_current": val(0.010, "A"),
                "holds_above": val(2.0, "V"),
            },
        }));
        serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": { "transient": {
                "stop_ps": stop_ps, "max_step_ps": 50_000_000u64, "grid_ps": 50_000_000u64,
            } },
            "ground": "gnd",
            "nets": ["gnd", "vs", "vcc", "dout", "iset"],
            "parts": parts,
        })
    };

    let no_cap = make(val(2.1, "V"), None, 10 * MS);
    let (res, stats) = orbe_engine::simulate_stats(
        &netlist::parse(&serde_json::to_vec(&no_cap).unwrap()).unwrap(),
    );
    let codes: Vec<_> = res.diagnostics().iter().map(|d| d.code()).collect();
    assert_eq!(codes, ["chip.unsettled"], "max7219 draw without cap");
    says_the_supply_is_weak(&res.diagnostics()[0], "vcc");
    assert_eq!(
        stats.landings, 0,
        "max7219 inconsistent draw must fail at t = 0"
    );

    let with_cap = make(val(2.1, "V"), Some((1e-6, Some(0.0))), 2 * MS);
    let results = orbe_engine::simulate_steps(
        &netlist::parse(&serde_json::to_vec(&with_cap).unwrap()).unwrap(),
    );
    let errors: Vec<_> = results
        .diagnostics()
        .iter()
        .filter(|d| d.severity() == orbe_engine::diagnostic::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "max7219 draw with cap: {errors:?}");
    let vcc = column(&results, "#net.vcc");
    let (peaks, troughs) = extrema(&vcc);
    assert!(
        peaks.len() >= 5 && troughs.len() >= 5,
        "max7219 expected clean oscillation, got {} peaks and {} troughs",
        peaks.len(),
        troughs.len()
    );
    for &p in &peaks {
        assert!(
            (p - 1.995).abs() < 1e-3,
            "max7219 peak {p} V not near 1.995 V"
        );
    }
    for &t in &troughs {
        assert!(
            (t - 1.80).abs() < 1e-3,
            "max7219 trough {t} V not near 1.80 V"
        );
    }
}

/// A lit WS2812 that browns out on a capacitorless supply step resets as part of the release
/// switch and stays powered and dark on its post-reset idle draw (both without `DOUT`, and with
/// `DOUT` pulled to `VCC` through 1 kohm), rather than falsely reporting `chip.unsettled`.
#[test]
fn ws2812_lit_brown_out_without_cap_resets_and_stays_powered_dark() {
    let mut din_events = Vec::new();
    let mut t = 10_000_000u64; // 10 us
    // 24 '1' bits (0xFFFFFF, full white = 36 mA channel + 1 mA idle = 37 mA).
    for _ in 0..24 {
        din_events.push(serde_json::json!({ "t_ps": t, "level": val(5.0, "V") }));
        t += 700_000; // 700 ns high ('1')
        din_events.push(serde_json::json!({ "t_ps": t, "level": val(0.0, "V") }));
        t += 550_000; // 550 ns low
    }
    let step_at = t + 400_000_000; // 400 us after last bit -> latched
    let stop_ps = step_at + MS;

    for with_dout in [false, true] {
        let mut nets = vec!["gnd", "vs", "vcc", "din"];
        let mut parts = vec![
            source(
                "vs",
                "vs",
                serde_json::json!({
                    "kind": "step", "initial": val(5.0, "V"), "final": val(3.1, "V"), "at_ps": step_at,
                }),
            ),
            resistor("rs", "vs", "vcc", 20.0),
            source(
                "v_din",
                "din",
                serde_json::json!({
                    "kind": "steps", "initial": val(0.0, "V"), "events": din_events,
                }),
            ),
        ];
        let mut px = serde_json::json!({
            "name": "px",
            "kind": "ws2812",
            "leds": 1,
            "pins": { "VCC": "vcc", "GND": "gnd", "DIN": "din" },
            "input_threshold": { "low": val(0.3, "1"), "high": val(0.7, "1") },
            "min_supply": val(3.0, "V"),
            "draw": {
                "channel_current": val(0.012, "A"),
                "idle_current": val(0.001, "A"),
                "holds_above": val(3.0, "V"),
            },
        });
        if with_dout {
            nets.push("dout");
            parts.push(resistor("r_dout", "vcc", "dout", 1_000.0));
            px["pins"]["DOUT"] = serde_json::json!("dout");
            px["dout"] = serde_json::json!({
                "output": stage(50.0, 50.0),
                "delay": { "value": 150_000, "unit": "ps" },
            });
        }
        parts.push(px);
        let doc = serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": { "transient": {
                "stop_ps": stop_ps, "max_step_ps": 100_000_000u64, "grid_ps": 100_000_000u64,
            } },
            "ground": "gnd",
            "nets": nets,
            "parts": parts,
        });

        let json = serde_json::to_vec(&doc).unwrap();
        let netlist = netlist::parse(&json).unwrap();
        let mut session = Session::open(netlist).unwrap();
        let px_name = orbe_engine::name::Name::new("px").unwrap();
        let vcc_ref: orbe_engine::name::Ref = "#net.vcc".parse().unwrap();

        // Just before the step: lit full white, VCC sagging under 37 mA.
        assert_ne!(
            session.advance_to(Time::from_ps(step_at - 10_000_000)),
            Status::Faulted,
            "with_dout={with_dout}"
        );
        let vcc_before = session.probe().unwrap().get(&vcc_ref).unwrap().get();
        let want_before = if with_dout {
            (5.0 / 20.0 - 0.037) / (1.0 / 20.0 + 1.0 / 1050.0)
        } else {
            4.26
        };
        assert!(
            (vcc_before - want_before).abs() < 1e-3,
            "with_dout={with_dout}: before VCC {vcc_before} vs {want_before}"
        );
        assert_eq!(
            session.leds(&px_name).unwrap().chain().pixels,
            vec![[255, 255, 255]]
        );

        // Through the step to the end: resets to dark, stays powered at 1 mA draw, no diagnostic.
        assert_ne!(
            session.advance_to(Time::from_ps(stop_ps)),
            Status::Faulted,
            "with_dout={with_dout}"
        );
        assert!(
            session.diagnostics().is_empty(),
            "with_dout={with_dout}: {:?}",
            session.diagnostics()
        );
        let vcc_after = session.probe().unwrap().get(&vcc_ref).unwrap().get();
        let i_total = (3.1 - vcc_after) / 20.0;
        if with_dout {
            let dout_ref: orbe_engine::name::Ref = "#net.dout".parse().unwrap();
            let v_dout = session.probe().unwrap().get(&dout_ref).unwrap().get();
            assert!(
                v_dout < 0.25,
                "with_dout=true: DOUT should drive low (powered), got {v_dout} V"
            );
            let want_after = (3.1 / 20.0 - 0.001) / (1.0 / 20.0 + 1.0 / 1050.0);
            assert!(
                (vcc_after - want_after).abs() < 1e-3,
                "with_dout=true: final VCC {vcc_after} vs {want_after}"
            );
            let i_draw = i_total - (vcc_after - v_dout) / 1_000.0;
            assert!(
                (i_draw - 0.001).abs() < 1e-5,
                "with_dout=true: final draw {i_draw} A"
            );
        } else {
            assert!(
                (vcc_after - 3.08).abs() < 1e-3,
                "with_dout=false: final VCC {vcc_after} V"
            );
            assert!(
                (i_total - 0.001).abs() < 1e-5,
                "with_dout=false: final draw {i_total} A"
            );
        }
        assert_eq!(
            session.leds(&px_name).unwrap().chain().pixels,
            vec![[0, 0, 0]],
            "with_dout={with_dout}: pixel must clear on release"
        );
        assert_eq!(
            session.leds(&px_name).unwrap().latched(),
            None,
            "with_dout={with_dout}: latch time must clear on release"
        );

        // No 1 ps sag to ~2.43 V: every accepted step after the voltage step stays above 3.0 V.
        let stepped = orbe_engine::simulate_steps(&netlist::parse(&json).unwrap());
        assert!(
            stepped.diagnostics().is_empty(),
            "with_dout={with_dout}: {:?}",
            stepped.diagnostics()
        );
        let trace = stepped.trace().unwrap();
        let vcc_steps = column(&stepped, "#net.vcc");
        for (time, &v) in trace.time().iter().zip(&vcc_steps) {
            if time.as_ps() > step_at {
                assert!(
                    v > 3.0,
                    "with_dout={with_dout}: VCC dipped to {v} V at {} ps (1 ps lag?)",
                    time.as_ps()
                );
            }
        }
    }

    // Confirm the re-powered pixel still receives DIN and latches a new dim frame after brown-out.
    let mut follow_events = din_events;
    let mut t2 = step_at + 100_000_000; // 100 us after brown-out
    let frame2 = 0x100000u32; // G=0x10, R=0, B=0 (~1.75 mA total -> VCC ~3.065 V)
    for bit in (0..24).rev() {
        let high_ps = if (frame2 >> bit) & 1 != 0 {
            700_000
        } else {
            300_000
        };
        follow_events.push(serde_json::json!({ "t_ps": t2, "level": val(5.0, "V") }));
        t2 += high_ps;
        follow_events.push(serde_json::json!({ "t_ps": t2, "level": val(0.0, "V") }));
        t2 += 550_000;
    }
    let follow_stop = t2 + 400_000_000;
    let follow_doc = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": {
            "stop_ps": follow_stop, "max_step_ps": 100_000_000u64, "grid_ps": 100_000_000u64,
        } },
        "ground": "gnd",
        "nets": ["gnd", "vs", "vcc", "din"],
        "parts": [
            source("vs", "vs", serde_json::json!({
                "kind": "step", "initial": val(5.0, "V"), "final": val(3.1, "V"), "at_ps": step_at,
            })),
            resistor("rs", "vs", "vcc", 20.0),
            source("v_din", "din", serde_json::json!({
                "kind": "steps", "initial": val(0.0, "V"), "events": follow_events,
            })),
            {
                "name": "px",
                "kind": "ws2812",
                "leds": 1,
                "pins": { "VCC": "vcc", "GND": "gnd", "DIN": "din" },
                "input_threshold": { "low": val(0.3, "1"), "high": val(0.7, "1") },
                "min_supply": val(3.0, "V"),
                "draw": {
                    "channel_current": val(0.012, "A"),
                    "idle_current": val(0.001, "A"),
                    "holds_above": val(3.0, "V"),
                },
            },
        ],
    });
    let mut follow =
        Session::open(netlist::parse(&serde_json::to_vec(&follow_doc).unwrap()).unwrap()).unwrap();
    let px_name = orbe_engine::name::Name::new("px").unwrap();
    assert_ne!(
        follow.advance_to(Time::from_ps(follow_stop)),
        Status::Faulted
    );
    assert!(
        follow.diagnostics().is_empty(),
        "{:?}",
        follow.diagnostics()
    );
    assert_eq!(
        follow.leds(&px_name).unwrap().chain().pixels,
        vec![[0x10, 0x00, 0x00]]
    );
    assert!(
        follow
            .leds(&px_name)
            .unwrap()
            .latched()
            .is_some_and(|at| at.as_ps() > step_at)
    );
}

/// A MAX7219 in display test (30 mA logic draw, 1 mA shutdown) whose capacitorless supply steps
/// from 5 V to 2.3 V through 20 ohm resets to shutdown as part of the release switch and settles
/// powered at 2.28 V and 1 mA with no diagnostics.
#[test]
fn max7219_display_test_brown_out_without_cap_resets_to_shutdown() {
    // Shift 0x0F01 (display test on) over SPI while VCC = 5 V, then step source to 2.3 V.
    let mut din_events = Vec::new();
    let mut clk_events = Vec::new();
    let mut load_events = Vec::new();
    let mut t = 1_000_000u64; // 1 us
    let step = 1_000_000u64; // 1 us
    load_events.push(serde_json::json!({ "t_ps": t, "level": val(0.0, "V") }));
    t += step;
    let mut din_high = false;
    for bit in (0..16).rev() {
        let high = (0x0F01u16 >> bit) & 1 != 0;
        if high != din_high {
            din_events.push(
                serde_json::json!({ "t_ps": t, "level": val(if high { 5.0 } else { 0.0 }, "V") }),
            );
            din_high = high;
        }
        t += step;
        clk_events.push(serde_json::json!({ "t_ps": t, "level": val(5.0, "V") }));
        t += step;
        clk_events.push(serde_json::json!({ "t_ps": t, "level": val(0.0, "V") }));
        t += step;
    }
    load_events.push(serde_json::json!({ "t_ps": t, "level": val(5.0, "V") }));
    t += 2 * step;
    let step_at = t + 20_000_000;
    let stop_ps = step_at + MS;

    let doc = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": {
            "stop_ps": stop_ps, "max_step_ps": 100_000_000u64, "grid_ps": 100_000_000u64,
        } },
        "ground": "gnd",
        "nets": ["gnd", "vs", "vcc", "din", "clk", "load", "dout", "iset"],
        "parts": [
            source("vs", "vs", serde_json::json!({
                "kind": "step", "initial": val(5.0, "V"), "final": val(2.3, "V"), "at_ps": step_at,
            })),
            resistor("rs", "vs", "vcc", 20.0),
            source("v_din", "din", serde_json::json!({
                "kind": "steps", "initial": val(0.0, "V"), "events": din_events,
            })),
            source("v_clk", "clk", serde_json::json!({
                "kind": "steps", "initial": val(0.0, "V"), "events": clk_events,
            })),
            source("v_load", "load", serde_json::json!({
                "kind": "steps", "initial": val(5.0, "V"), "events": load_events,
            })),
            resistor("r_dout", "dout", "gnd", 1_000_000.0),
            resistor("r_iset", "iset", "gnd", 1_000_000.0),
            {
                "name": "u1",
                "kind": "max7219",
                "pins": {
                    "VCC": "vcc", "GND": "gnd", "DIN": "din", "CLK": "clk",
                    "LOAD": "load", "DOUT": "dout", "ISET": "iset",
                },
                "input_threshold": { "low": val(0.8, "V"), "high": val(3.5, "V") },
                "dout": stage(1000.0, 250.0),
                "led_forward_voltage": val(1.85, "V"),
                "draw": {
                    "shutdown_current": val(0.001, "A"),
                    "logic_current": val(0.030, "A"),
                    "holds_above": val(2.0, "V"),
                },
            },
        ],
    });

    let netlist = netlist::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let mut session = Session::open(netlist).unwrap();
    let u1 = orbe_engine::name::Name::new("u1").unwrap();
    let vcc_ref: orbe_engine::name::Ref = "#net.vcc".parse().unwrap();

    // Before the step: display test active, drawing 30 mA -> VCC = 4.40 V.
    assert_ne!(
        session.advance_to(Time::from_ps(step_at - 5_000_000)),
        Status::Faulted
    );
    let vcc_before = session.probe().unwrap().get(&vcc_ref).unwrap().get();
    assert!(
        (vcc_before - 4.40).abs() < 1e-3,
        "before VCC {vcc_before} V"
    );
    let before_panel = session.display(&u1).unwrap().panel();
    assert!(before_panel.flags.display_on);
    assert_eq!(before_panel.settings.get("display_test"), Some(1));

    // After the step: reset to shutdown, powered at 2.28 V and 1 mA, no diagnostics.
    assert_ne!(session.advance_to(Time::from_ps(stop_ps)), Status::Faulted);
    assert!(
        session.diagnostics().is_empty(),
        "{:?}",
        session.diagnostics()
    );
    let vcc_after = session.probe().unwrap().get(&vcc_ref).unwrap().get();
    assert!((vcc_after - 2.28).abs() < 1e-3, "final VCC {vcc_after} V");
    let i_after = (2.3 - vcc_after) / 20.0;
    assert!((i_after - 0.001).abs() < 1e-5, "final draw {i_after} A");
    let after_display = session.display(&u1).unwrap();
    let after_panel = after_display.panel();
    assert!(
        !after_panel.flags.display_on,
        "must be blank after reset to shutdown"
    );
    assert!(after_panel.flags.sleep, "must be in shutdown");
    assert!(!after_panel.flags.reset, "must remain powered at 2.28 V");
    assert_eq!(after_panel.settings.get("display_test"), Some(0));
    assert!(
        after_display.image().iter().all(|&b| b == 0),
        "frame must be blank"
    );

    // No 1 ps sag to ~1.73 V: every accepted step after the voltage step stays at ~2.28 V.
    let stepped =
        orbe_engine::simulate_steps(&netlist::parse(&serde_json::to_vec(&doc).unwrap()).unwrap());
    assert!(
        stepped.diagnostics().is_empty(),
        "{:?}",
        stepped.diagnostics()
    );
    let trace = stepped.trace().unwrap();
    let vcc_steps = column(&stepped, "#net.vcc");
    for (time, &v) in trace.time().iter().zip(&vcc_steps) {
        if time.as_ps() > step_at {
            assert!(
                (v - 2.28).abs() < 1e-3,
                "max7219 VCC dipped to {v} V at {} ps (1 ps lag?)",
                time.as_ps()
            );
        }
    }
}

/// A WS2812 with both `draw` and a `DOUT` pull-up load whose post-reset state (1 mA idle draw
/// plus `DOUT` driving low through 100 ohm to `VCC`) still pulls `VCC` below release (2.7 V)
/// while releasing lets it rise above 3.0 V genuinely has no consistent state and reports
/// `chip.unsettled`.
#[test]
fn ws2812_post_reset_load_without_cap_reports_unsettled() {
    let doc = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": {
            "stop_ps": 2 * MS, "max_step_ps": MS / 10, "grid_ps": MS / 10,
        } },
        "ground": "gnd",
        "nets": ["gnd", "vs", "vcc", "dout"],
        "parts": [
            source("vs", "vs", serde_json::json!({
                "kind": "step", "initial": val(0.0, "V"), "final": val(3.1, "V"), "at_ps": MS,
            })),
            resistor("rs", "vs", "vcc", 50.0),
            resistor("r_dout", "vcc", "dout", 100.0),
            {
                "name": "px",
                "kind": "ws2812",
                "leds": 1,
                "pins": { "VCC": "vcc", "GND": "gnd", "DIN": "gnd", "DOUT": "dout" },
                "input_threshold": { "low": val(0.3, "1"), "high": val(0.7, "1") },
                "min_supply": val(3.0, "V"),
                "dout": { "output": stage(50.0, 50.0), "delay": { "value": 150_000, "unit": "ps" } },
                "draw": {
                    "channel_current": val(0.012, "A"),
                    "idle_current": val(0.001, "A"),
                    "holds_above": val(3.0, "V"),
                },
            },
        ],
    });
    let (res, stats) =
        orbe_engine::simulate_stats(&netlist::parse(&serde_json::to_vec(&doc).unwrap()).unwrap());
    let codes: Vec<_> = res.diagnostics().iter().map(|d| d.code()).collect();
    assert_eq!(codes, ["chip.unsettled"], "ws2812 post-reset load");
    says_the_supply_is_weak(&res.diagnostics()[0], "vcc");
    assert!(
        stats.landings < 100,
        "must stop promptly at the edge, took {} landings",
        stats.landings
    );
}

/// A 74HC595 with `QA` latched high into a heavy ground load whose capacitorless supply steps
/// from 5 V to 2.1 V through 50 ohm resets its registers on release and settles powered at 2.1 V
/// with `QA` driving low and no diagnostics (matching `ws2812` and `max7219` brown-out resets).
#[test]
fn hc595_latched_high_brown_out_without_cap_resets_and_stays_powered_low() {
    let step_at = MS;
    let stop_ps = 2 * MS;
    let doc = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": {
            "stop_ps": stop_ps, "max_step_ps": 100_000_000u64, "grid_ps": 100_000_000u64,
        } },
        "ground": "gnd",
        "nets": ["gnd", "vs", "vcc", "srclk", "rclk", "qa"],
        "parts": [
            source("vs", "vs", serde_json::json!({
                "kind": "step", "initial": val(5.0, "V"), "final": val(2.1, "V"), "at_ps": step_at,
            })),
            resistor("rs", "vs", "vcc", 50.0),
            resistor("r_qa", "qa", "gnd", 100.0),
            source("v_srclk", "srclk", serde_json::json!({
                "kind": "steps", "initial": val(0.0, "V"),
                "events": [
                    { "t_ps": 100_000_000u64, "level": val(5.0, "V") },
                    { "t_ps": 120_000_000u64, "level": val(0.0, "V") },
                ],
            })),
            source("v_rclk", "rclk", serde_json::json!({
                "kind": "steps", "initial": val(0.0, "V"),
                "events": [
                    { "t_ps": 300_000_000u64, "level": val(5.0, "V") },
                    { "t_ps": 320_000_000u64, "level": val(0.0, "V") },
                ],
            })),
            {
                "name": "u1",
                "kind": "hc595",
                "pins": {
                    "QB": "gnd", "QC": "gnd", "QD": "gnd", "QE": "gnd", "QF": "gnd", "QG": "gnd",
                    "QH": "gnd", "GND": "gnd", "QHp": "gnd", "SRCLR": "vcc", "SRCLK": "srclk",
                    "RCLK": "rclk", "OE": "gnd", "SER": "vcc", "QA": "qa", "VCC": "vcc",
                },
                "output": stage(25.0, 25.0),
                "serial_output": stage(50.0, 50.0),
                "input_threshold": { "low": val(0.3, "1"), "high": val(0.7, "1") },
                "ratings": {
                    "pin_current": null, "supply_current": null,
                    "input_margin": null, "output_margin": null,
                },
            },
        ],
    });
    let netlist = netlist::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let mut session = Session::open(netlist).unwrap();
    let vcc_ref: orbe_engine::name::Ref = "#net.vcc".parse().unwrap();
    let qa_ref: orbe_engine::name::Ref = "#net.qa".parse().unwrap();

    // Before the step: QA is latched high into 100 ohm -> VCC = 5 * 125 / 175 ~ 3.571 V.
    assert_ne!(
        session.advance_to(Time::from_ps(step_at - 100_000_000)),
        Status::Faulted
    );
    let vcc_before = session.probe().unwrap().get(&vcc_ref).unwrap().get();
    let qa_before = session.probe().unwrap().get(&qa_ref).unwrap().get();
    assert!(
        (vcc_before - 5.0 * 125.0 / 175.0).abs() < 1e-3,
        "before VCC {vcc_before}"
    );
    assert!(
        (qa_before - 5.0 * 100.0 / 175.0).abs() < 1e-3,
        "before QA {qa_before}"
    );

    // At the step: QA high would pull VCC to 2.1 * 125 / 175 = 1.50 V < 1.8 V, so release resets
    // storage to 0 and re-powering drives QA low (0 V) with VCC at 2.10 V and no diagnostics.
    assert_ne!(session.advance_to(Time::from_ps(stop_ps)), Status::Faulted);
    assert!(
        session.diagnostics().is_empty(),
        "{:?}",
        session.diagnostics()
    );
    let vcc_after = session.probe().unwrap().get(&vcc_ref).unwrap().get();
    let qa_after = session.probe().unwrap().get(&qa_ref).unwrap().get();
    assert!((vcc_after - 2.1).abs() < 1e-3, "after VCC {vcc_after}");
    assert!(qa_after.abs() < 1e-3, "after QA {qa_after}");

    // No 1 ps dip after the step: every accepted step past `step_at` sits at 2.1 V.
    let stepped =
        orbe_engine::simulate_steps(&netlist::parse(&serde_json::to_vec(&doc).unwrap()).unwrap());
    assert!(
        stepped.diagnostics().is_empty(),
        "{:?}",
        stepped.diagnostics()
    );
    let trace = stepped.trace().unwrap();
    let vcc_steps = column(&stepped, "#net.vcc");
    for (time, &v) in trace.time().iter().zip(&vcc_steps) {
        if time.as_ps() > step_at {
            assert!(
                (v - 2.1).abs() < 1e-3,
                "hc595 VCC dipped to {v} V at {} ps (1 ps lag?)",
                time.as_ps()
            );
        }
    }
}
