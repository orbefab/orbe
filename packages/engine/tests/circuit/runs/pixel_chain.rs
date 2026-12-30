//! A chain of `ws2812` parts shows the same whichever way its bits go. The same chain runs three
//! times: with every line between two parts on its edges, with the first part on edges and the
//! rest on records, as a chip that toggles its pin runs it, and with records all the way, as a
//! chip whose hardware sends the train does. A 0 A source on a line keeps it on its edges and
//! changes nothing else.

use std::fmt::Write as _;

use orbe_engine::Session;
use orbe_engine::netlist;
use orbe_engine::run_folder;
use orbe_engine::simulate_stats;
use orbe_engine::timestamp::Timestamp;
use orbe_model::Time;
use serde_json::{Value, json};

const US: u64 = 1_000_000;
/// A low longer than this latches.
const RES: u64 = 280 * US;
/// A chip's hardware ends a record at each edge of a level this long, and goes on in the next.
const LONG: u64 = orbe_model::Pulses::LONG_PS;

/// How the bits go.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Edges,
    Records,
    RecordsFromTheChip,
}

/// Timed levels, and when the first starts.
type Train = (u64, Vec<(bool, u64)>);

/// A warning on one line, less its message and when its peak came, which a level that holds
/// does not settle. Volts keep 6 digits.
fn warning(found: &Value) -> String {
    let data = found["data"].as_object().unwrap();
    let data: Vec<String> = (data.iter())
        .filter(|(key, _)| *key != "peak_ps")
        .map(
            |(key, value)| match value.as_f64().filter(|_| value.is_f64()) {
                Some(value) => format!("{key} {value:.6}"),
                None => format!("{key} {value}"),
            },
        )
        .collect();
    format!(
        "{} {} {} {}\n",
        found["code"],
        found["refs"],
        found["t_ps"],
        data.join(", ")
    )
}

struct Chain {
    /// The LEDs of each part, first to last.
    leds: Vec<u16>,
    trains: Vec<Train>,
    /// What each part's supply starts at and the levels it steps to.
    supplies: Vec<(f64, Vec<(u64, f64)>)>,
    /// The resistor from one part to the next, when there is one.
    ohms: Option<f64>,
    /// The part whose output a resistor loads, its ohms and the net it goes to, when one is. One
    /// to ground is rated for so little power that each high it takes warns.
    load: Option<(usize, f64, &'static str)>,
    stop: u64,
}

fn volts(value: f64) -> Value {
    json!({ "value": value, "unit": "V" })
}

fn steps(name: &str, net: &str, initial: f64, events: &[(u64, f64)]) -> Value {
    let events: Vec<Value> = (events.iter())
        .map(|&(at, level)| json!({ "t_ps": at, "level": volts(level) }))
        .collect();
    json!({
        "name": name, "kind": "voltage_source", "pins": { "p": net, "n": "gnd" },
        "voltage": { "kind": "steps", "initial": volts(initial), "events": events },
    })
}

impl Chain {
    fn netlist(&self, way: Way) -> Vec<u8> {
        let stage = json!({
            "high_drop": volts(0.0), "high_resistance": { "value": 50.0, "unit": "ohm" },
            "low_drop": volts(0.0), "low_resistance": { "value": 50.0, "unit": "ohm" },
        });
        let mut nets: Vec<String> = vec!["gnd".into(), "v5".into(), "in0".into()];
        let mut parts = vec![steps("v5", "v5", 5.0, &[])];
        if way == Way::RecordsFromTheChip {
            let events: Vec<Value> = (self.trains.iter())
                .map(|(start, train)| {
                    let pulses: Vec<Value> = (train.iter())
                        .map(|&(level, ps)| json!({ "level": level, "ps": ps }))
                        .collect();
                    json!({ "t_ps": start, "pulses": pulses })
                })
                .collect();
            parts.push(json!({
                "name": "sender", "kind": "pulses_replay", "idle": false, "output": stage,
                "pins": { "VCC": "v5", "GND": "gnd", "OUT": "in0" }, "events": events,
            }));
        } else {
            let mut events = Vec::new();
            for (start, train) in &self.trains {
                let mut at = *start;
                for &(level, ps) in train {
                    events.push((at, if level { 5.0 } else { 0.0 }));
                    at += ps;
                }
            }
            parts.push(steps("sender", "in0", 0.0, &events));
        }
        for (k, (&leds, (initial, events))) in self.leds.iter().zip(&self.supplies).enumerate() {
            nets.push(format!("v{k}"));
            parts.push(steps(
                &format!("supply{k}"),
                &format!("v{k}"),
                *initial,
                events,
            ));
            let mut part = json!({
                "name": format!("led{k:02}"), "kind": "ws2812", "leds": leds,
                "pins": { "VCC": format!("v{k}"), "GND": "gnd", "DIN": format!("in{k}") },
                "input_threshold": {
                    "low": { "value": 0.3, "typical": { "value": 0.5, "unit": "1" }, "unit": "1" },
                    "high": { "value": 0.7, "typical": { "value": 0.5, "unit": "1" }, "unit": "1" },
                },
                "min_supply": volts(3.0),
                "ratings": { "rail_margin": volts(0.5), "supply_voltage": volts(6.0) },
            });
            let load = self.load.filter(|&(loaded, ..)| loaded == k);
            if k + 1 < self.leds.len() || load.is_some() {
                let next = format!("in{}", k + 1);
                let out = if self.ohms.is_some() {
                    format!("out{k}")
                } else {
                    next.clone()
                };
                nets.push(next.clone());
                if let Some(ohms) = self.ohms {
                    nets.push(out.clone());
                    parts.push(json!({
                        "name": format!("r{k}"), "kind": "resistor",
                        "pins": { "a": out, "b": next },
                        "resistance": { "value": ohms, "unit": "ohm" }, "ratings": { "power": null },
                    }));
                }
                if way == Way::Edges {
                    parts.push(json!({
                        "name": format!("wire{k}"), "kind": "current_source",
                        "pins": { "p": next, "n": "gnd" }, "current": { "value": 0.0, "unit": "A" },
                    }));
                }
                if let Some((_, ohms, end)) = load {
                    let rated = (end == "gnd").then(|| json!({ "value": 1e-6, "unit": "W" }));
                    parts.push(json!({
                        "name": "load", "kind": "resistor", "pins": { "a": out, "b": end },
                        "resistance": { "value": ohms, "unit": "ohm" },
                        "ratings": { "power": rated },
                    }));
                }
                part["pins"]["DOUT"] = out.into();
                part["dout"] =
                    json!({ "output": stage, "delay": { "value": 500_000, "unit": "ps" } });
            }
            parts.push(part);
        }
        let netlist = json!({
            "version": 1, "seed": 0, "ground": "gnd", "nets": nets, "parts": parts,
            "analysis": { "transient": {
                "stop_ps": self.stop, "max_step_ps": 50 * US, "grid_ps": 50 * US,
            } },
        });
        serde_json::to_vec(&netlist).unwrap()
    }

    /// Every latch with its time and colours, the colours at the end, and every warning.
    fn shows(&self, way: Way) -> String {
        let bytes = self.netlist(way);
        let parsed = netlist::parse(&bytes).unwrap_or_else(|e| panic!("{e:?}"));
        let (results, _) = simulate_stats(&parsed);
        let at = Timestamp::from_unix_seconds(0);
        let folder = run_folder::render(&bytes, Some(&parsed), &results, at);
        let file = |name: &str| String::from_utf8(folder.file(name).unwrap().to_vec()).unwrap();
        let observations: Value = serde_json::from_str(&file("observations.json")).unwrap();
        let warnings: Value = serde_json::from_str(&file("diagnostics.json")).unwrap();
        let mut warnings: Vec<String> =
            (warnings.as_array().unwrap().iter()).map(warning).collect();
        warnings.sort_unstable();
        let warnings = warnings.concat();
        format!(
            "{}{}\n{warnings}",
            file("traces/leds.csv"),
            observations["leds"]
        )
    }

    /// The colours and the time of each part's latch at each of `at`, in a session that stops
    /// there, and the warnings at the end.
    fn stepped(&self, way: Way, at: &[u64]) -> String {
        let parsed = netlist::parse(&self.netlist(way)).unwrap();
        let mut session = Session::open(parsed).unwrap();
        let mut shows = String::new();
        for &at in at {
            session.advance_to(Time::from_ps(at));
            for k in 0..self.leds.len() {
                let name = orbe_engine::name::Name::new(&format!("led{k:02}")).unwrap();
                let leds = session.leds(&name).unwrap();
                writeln!(
                    shows,
                    "{at} {k} {:?} {:?}",
                    leds.latched(),
                    leds.chain().pixels
                )
                .unwrap();
            }
        }
        writeln!(
            shows,
            "{}",
            serde_json::to_string(&session.diagnostics()).unwrap()
        )
        .unwrap();
        shows
    }

    /// The lines that differ between the chain on edges and on records sent each of `ways`.
    fn differs(&self, ways: &[Way]) -> Vec<String> {
        let edges = self.shows(Way::Edges);
        assert!(!edges.contains("unsupported"), "{edges}");
        // A chip's own record past the first pin's rating warns as a record, not as a voltage.
        let past_the_first_line = |line: &&str| {
            !(line.contains("#led00.pin.DIN")
                && (line.contains("rating.voltage") || line.contains("chip.link_levels")))
        };
        let mut differs = Vec::new();
        for &way in ways {
            let records = self.shows(way);
            let lines = |shows: &str| -> Vec<String> {
                (shows
                    .lines()
                    .filter(|line| way == Way::Records || past_the_first_line(line)))
                .map(str::to_string)
                .collect()
            };
            let (edges, records) = (lines(&edges), lines(&records));
            if edges.len() != records.len() {
                differs.push(format!("{way:?}: {edges:#?} but {records:#?}"));
            }
            for (edge, record) in edges.iter().zip(&records) {
                if !same_but_1_ps(edge, record) {
                    differs.push(format!("{way:?}: {edge} but {record}"));
                }
            }
        }
        differs
    }
}

/// Whether two lines read the same, with 1 ps to spare on each time. A DOUT that is high when
/// its part loses its supply falls with the supply or 1 ps later, whichever pulls it low.
fn same_but_1_ps(a: &str, b: &str) -> bool {
    let words =
        |line: &str| -> Vec<String> { line.split([' ', ',']).map(str::to_string).collect() };
    let (a, b) = (words(a), words(b));
    let time = |word: &str| word.parse::<u64>().ok().filter(|&ps| ps > 10 * US);
    a.len() == b.len()
        && a.iter().zip(&b).all(|(a, b)| {
            a == b || matches!((time(a), time(b)), (Some(a), Some(b)) if a.abs_diff(b) <= 1)
        })
}

/// Bits with a small generator of its own, so a run repeats.
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }

    fn one_of(&mut self, values: &[u64]) -> u64 {
        values[self.below(values.len() as u64) as usize]
    }
}

/// `bits` bits in their sheet times, but one in `odd` of them has a high or a low at the edge of
/// its window, or past it, up to one that splits the train into records.
fn train(random: &mut Random, bits: u64, odd: u64) -> Vec<(bool, u64)> {
    let mut train = Vec::new();
    for _ in 0..bits {
        let mut high = random.one_of(&[400_000, 800_000]);
        let mut low = 1_250_000 - high;
        if random.below(odd) == 0 {
            high = random.one_of(&[
                149_999, 150_000, 430_000, 430_001, 579_999, 580_000, 1_000_000, 1_000_001, LONG,
            ]);
        }
        if random.below(odd) == 0 {
            low = random.one_of(&[300_000, 20 * US, RES, RES + 1, RES + 5, RES + 500_000, LONG]);
        }
        train.extend([(true, high), (false, low)]);
    }
    train
}

fn width(train: &[(bool, u64)]) -> u64 {
    train.iter().map(|&(_, ps)| ps).sum()
}

const STEADY: (f64, Vec<(u64, f64)>) = (5.0, Vec::new());

fn random_chain(seed: u64) -> (Chain, Random) {
    let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let leds: Vec<u16> = (0..2 + random.below(4))
        .map(|_| 1 + random.below(2) as u16)
        .collect();
    let bits = 24 * u64::from(leds.iter().sum::<u16>());
    let mut trains = Vec::new();
    let mut at = 10 * US;
    for _ in 0..3 {
        let sent = match random.below(3) {
            0 => bits,
            1 => random.below(bits + 30),
            _ => bits + random.below(40),
        };
        let mut levels = train(&mut random, sent.max(1), 40);
        // The gap to the next frame starts the last low, inside the train or after it.
        let gap = random.one_of(&[RES - 2 * US, RES + 1, RES + 20 * US, RES + 60 * US]);
        if random.below(2) == 0 {
            levels.last_mut().unwrap().1 = 100_000;
        }
        let end = at + width(&levels);
        trains.push((at, levels));
        at = end + gap;
    }
    let mut supplies = vec![STEADY; leds.len()];
    for _ in 0..random.below(3) {
        let k = random.below(leds.len() as u64) as usize;
        let off = 20 * US + random.below(at - 20 * US);
        let on = off + random.one_of(&[100_000, 3 * US, 30 * US, 300 * US]) + random.below(US);
        let (low, back) =
            [(0.0, 5.0), (0.0, 4.4), (4.2, 5.0), (3.4, 5.0)][random.below(4) as usize];
        supplies[k] = (5.0, vec![(off, low), (on, back)]);
    }
    let ohms = (random.below(3) == 0).then_some(470.0);
    let chain = Chain {
        leds,
        trains,
        supplies,
        ohms,
        load: None,
        stop: at + 100 * US,
    };
    (chain, random)
}

/// Chains of two to five parts, frames of too few, enough and too many bits, bits at the edges
/// of their times and past them, resets inside a frame, and supplies that go, come back or sag
/// anywhere in it.
#[test]
fn a_chain_shows_the_same_on_records_as_on_edges() {
    let count = std::env::var("CHAINS").map_or(40, |n| n.parse().unwrap());
    let wrong: Vec<String> = (1..=count)
        .flat_map(|seed| {
            let ways = [Way::Records, Way::RecordsFromTheChip];
            let differs = random_chain(seed).0.differs(&ways);
            differs
                .into_iter()
                .map(move |line| format!("chain {seed}, {line}"))
        })
        .collect();
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// A pull-up lifts the line of a part that lost its power, so the part after it hears a high that
/// no message brings, and the chain shows what it shows on edges.
#[test]
fn a_pulled_up_line_rises_when_the_part_before_it_loses_its_power() {
    let wrong: Vec<String> = (1..=12)
        .flat_map(|seed| {
            let (mut chain, mut random) = random_chain(seed);
            let k = random.below(chain.leds.len() as u64 - 1) as usize;
            let (start, frame) = &chain.trains[1];
            let off = start + random.below(width(frame));
            chain.supplies[k] = (5.0, vec![(off, 0.0), (off + 30 * US, 5.0)]);
            chain.load = Some((k, 10_000.0, "v5"));
            let differs = chain.differs(&[Way::Records]);
            differs
                .into_iter()
                .map(move |line| format!("chain {seed}, {line}"))
        })
        .collect();
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// A pull-down and a buzzer take a current from a line and have ratings, which no message shows.
/// So a chain with one on any output, the last one too, warns what it warns on edges.
#[test]
fn a_resistor_to_ground_takes_what_it_takes_on_edges() {
    let mut random = Random(5);
    let frame = train(&mut random, 96, u64::MAX);
    let mut wrong = Vec::new();
    for ohms in [42.0, 10_000.0] {
        for loaded in 0..3 {
            let chain = Chain {
                leds: vec![1; 3],
                trains: vec![(10 * US, frame.clone())],
                supplies: vec![STEADY; 3],
                ohms: None,
                load: Some((loaded, ohms, "gnd")),
                stop: 500 * US,
            };
            assert!(chain.shows(Way::Edges).contains("rating.power"));
            let differs = chain.differs(&[Way::Records]);
            wrong.extend(
                (differs.into_iter()).map(|line| format!("{ohms} ohm on {loaded}, {line}")),
            );
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Another part's supply that goes at the picosecond a line rises ends no message there, so the
/// bit that rise begins still counts, with a pull-up on the line and without.
#[test]
fn a_supply_that_goes_as_a_line_rises_loses_no_bit() {
    let mut random = Random(3);
    let frame = train(&mut random, 96, u64::MAX);
    let start = 10 * US;
    let mut wrong = Vec::new();
    for load in [None, Some((1, 10_000.0, "v5"))] {
        for bit in [50, 61, 75] {
            for lines in [1, 2] {
                let rise = start + width(&frame[..2 * bit]) + lines * 500_000;
                let mut supplies = vec![STEADY; 4];
                supplies[3] = (5.0, vec![(rise, 0.0)]);
                let chain = Chain {
                    leds: vec![1; 4],
                    trains: vec![(start, frame.clone())],
                    supplies,
                    ohms: None,
                    load,
                    stop: 500 * US,
                };
                let differs = chain.differs(&[Way::Records, Way::RecordsFromTheChip]);
                wrong.extend(
                    (differs.into_iter())
                        .map(|line| format!("{load:?}, bit {bit}, line {lines}, {line}")),
                );
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// A session that stops anywhere inside a frame, and goes on, shows what one call shows.
#[test]
fn a_session_stopped_inside_a_frame_goes_on_to_the_same_colours() {
    let count = std::env::var("CHAINS").map_or(12, |n| n.parse().unwrap());
    for seed in 1..=count {
        let (chain, mut random) = random_chain(seed);
        let mut at: Vec<u64> = (0..30).map(|_| random.below(chain.stop)).collect();
        at.push(chain.stop);
        at.sort_unstable();
        for way in [Way::Records, Way::RecordsFromTheChip] {
            let split = chain.stepped(way, &at);
            let whole = chain.stepped(way, &at[at.len() - 1..]);
            let tail = |shows: &str| -> Vec<String> {
                let lines: Vec<&str> = shows.lines().collect();
                lines[lines.len() - chain.leds.len() - 1..]
                    .iter()
                    .map(|l| l.to_string())
                    .collect()
            };
            assert_eq!(tail(&split), tail(&whole), "chain {seed}, {way:?}");
        }
    }
}
