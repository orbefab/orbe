//! Replays the edges `scripts/tone-cases.sh` recorded through [`Log::hz`], as a live session
//! would read them every 100 us, and writes each reading for the buzzer tests to judge. The
//! tests in `tests.rs` read recorded edges the same way.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::path::PathBuf;

use orbe_engine::logic::{Change, Level as EngineLevel};
use orbe_engine::name::{Name, Ref};
use orbe_model::Time;

use super::{Log, Meter, Track};

/// The pins the recorded sketches play on, each its own signal.
const PINS: [usize; 4] = [3, 5, 8, 9];
const STEP_PS: u64 = 100_000_000;

/// The coil follows the switch: on while any pin is high. Each edge and each sample adds a
/// probe of it, so the coil swings whenever a pin moves.
fn coil(meter: &mut Meter, at: u64, high: &[bool]) {
    let volts = if high.iter().any(|h| *h) { 5.0 } else { 0.0 };
    if meter.coil.back().is_some_and(|&(t, _, _)| t >= at) {
        meter.coil.pop_back();
    }
    meter.coil.push_back((at, volts, volts));
    let oldest = at.saturating_sub(2 * super::REST_PS);
    while meter.coil.get(1).is_some_and(|&(t, _, _)| t <= oldest) {
        meter.coil.pop_front();
    }
}

/// What `hz` reads at `now` after `edges`, each a pin, its time in ps and whether it rises,
/// on a coil that follows the switch, with each of [`PINS`] its own signal.
pub(super) fn read(edges: &[(usize, u64, bool)], now: u64) -> f64 {
    let mut log = Log {
        meters: vec![Meter {
            path: "bz".to_string(),
            reading: "hz".to_string(),
            column: Ref::Part(Name::new("bz").unwrap()),
            tracks: PINS.iter().map(|&pin| Track::new(pin)).collect(),
            coil: VecDeque::new(),
            area: None,
        }],
    };
    let mut high = [false; 4];
    let mut batch = Vec::new();
    for &(pin, at, rise) in edges.iter().filter(|e| e.1 <= now) {
        high[PINS.iter().position(|p| *p == pin).unwrap()] = rise;
        coil(&mut log.meters[0], at, &high);
        batch.push(Change {
            at: Time::from_ps(at),
            signal: pin,
            level: if rise {
                EngineLevel::High
            } else {
                EngineLevel::Low
            },
        });
    }
    log.note_edges(&batch, now);
    coil(&mut log.meters[0], now, &high);
    log.hz(0, now)
}

#[test]
#[ignore = "a harness that scripts/tone-cases.sh runs"]
fn replay_tone_cases() {
    let dir = PathBuf::from(std::env::var("TONE_CASES_DIR").expect("TONE_CASES_DIR"));
    let build = std::env::var("TONE_CASES_BUILD").expect("TONE_CASES_BUILD");
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let Some(name) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".edges"))
        else {
            continue;
        };
        let out = dir.join(format!("{name}.{build}.reads"));
        if out.exists() {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let mut edges: Vec<(u64, usize, bool)> = Vec::new();
        let mut end = 0;
        for line in text.lines() {
            let f: Vec<&str> = line.split(' ').collect();
            match f[..] {
                ["edge", pin, at, high] => {
                    let pin: usize = pin.parse().unwrap();
                    if PINS.contains(&pin) {
                        edges.push((at.parse().unwrap(), pin, high == "1"));
                    }
                }
                ["end", at] => end = at.parse().unwrap(),
                _ => {}
            }
        }
        edges.sort_by_key(|e| e.0);
        let mut log = Log {
            meters: vec![Meter {
                path: "bz".to_string(),
                reading: "hz".to_string(),
                column: Ref::Part(Name::new("bz").unwrap()),
                tracks: PINS.iter().map(|&pin| Track::new(pin)).collect(),
                coil: VecDeque::new(),
                area: None,
            }],
        };
        let mut high = [false; 4];
        let mut next = 0;
        let mut reads = String::new();
        let mut now = STEP_PS;
        while now <= end {
            let mut batch = Vec::new();
            while next < edges.len() && edges[next].0 <= now {
                let (at, pin, rise) = edges[next];
                high[PINS.iter().position(|p| *p == pin).unwrap()] = rise;
                coil(&mut log.meters[0], at, &high);
                batch.push(Change {
                    at: Time::from_ps(at),
                    signal: pin,
                    level: if rise {
                        EngineLevel::High
                    } else {
                        EngineLevel::Low
                    },
                });
                next += 1;
            }
            log.note_edges(&batch, now);
            coil(&mut log.meters[0], now, &high);
            let _ = writeln!(reads, "{now} {}", log.hz(0, now));
            now += STEP_PS;
        }
        std::fs::write(out, reads).unwrap();
        eprintln!("replayed {name} as {build}");
    }
}
