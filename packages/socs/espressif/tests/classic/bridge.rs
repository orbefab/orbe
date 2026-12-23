//! The chip on the `orbe-mcu` contract, run as the engine runs it: a level goes back to it after
//! each stop, and a run split anywhere is the same run.

use super::run::random_steps;
use super::{ROMS, Rom, chip, flash};
use orbe_espressif::esp32::{Bridge, TICK_HZ, adc_pad};
use orbe_mcu::{Fault, Frame, Mcu, Setting};
use orbe_model::{Drive, Readings, Time};

const MS: u64 = 1_000_000_000;

fn ms(ms: u64) -> Time {
    Time::from_ps(ms * MS)
}

/// The levels of the nets of `bridge`, each what its pad drives or pulls it to, else what `held`
/// gives, then the supply and `CHIP_PU`, both `on`.
fn levels(bridge: &Bridge, held: &[Option<bool>], on: bool) -> Vec<bool> {
    let drives = bridge.drive().iter().zip(bridge.pulled_down()).zip(held);
    let nets = drives.map(|((drive, _), held)| match (drive, held) {
        (Drive::High, _) => true,
        (Drive::Low, _) => false,
        (_, Some(held)) => *held,
        (pull, None) => *pull == Drive::PullUp,
    });
    nets.map(|level| level && on).chain([on, on]).collect()
}

/// What a run gave its host.
#[derive(Debug, Default, PartialEq)]
struct Told {
    stops: Vec<(Time, Vec<Drive>, Vec<bool>)>,
    frames: Vec<Frame>,
}

impl Told {
    fn text(&self) -> String {
        let bytes = self.frames.iter().filter(|frame| frame.usart == 0);
        String::from_utf8_lossy(&bytes.map(|frame| frame.byte).collect::<Vec<_>>()).into_owned()
    }

    /// When output `k` turned high or low, from the first time it did.
    fn edges(&self, k: usize) -> Vec<(Time, bool)> {
        let mut edges: Vec<(Time, bool)> = Vec::new();
        for (at, drives, _) in &self.stops {
            let level = match drives[k] {
                Drive::High => true,
                Drive::Low => false,
                _ => continue,
            };
            if edges.last().map(|&(_, last)| last) != Some(level) {
                edges.push((*at, level));
            }
        }
        edges
    }
}

struct Host<'a> {
    bridge: Bridge,
    gpios: &'a [u8],
    held: Vec<Option<bool>>,
    on: bool,
    told: Told,
}

impl<'a> Host<'a> {
    fn new(rom: &Rom, flash: Vec<u8>, gpios: &'a [u8], on: bool) -> Host<'a> {
        let chip = chip(rom, flash, gpios);
        let mut host = Host {
            bridge: Bridge::new(chip, gpios.to_vec()),
            gpios,
            held: vec![None; gpios.len()],
            on,
            told: Told::default(),
        };
        host.settle(Time::ZERO);
        host
    }

    /// Hands the chip its nets' levels at `at`.
    fn settle(&mut self, at: Time) {
        let levels = levels(&self.bridge, &self.held, self.on);
        self.bridge.input(at, &levels);
    }

    /// Runs through `end` in the steps `step` gives, in ticks.
    fn run(&mut self, from: Time, end: Time, mut step: impl FnMut() -> u64) {
        let mut reached = from;
        while reached < end {
            let step = u128::from(step()) * 1_000_000_000_000 / u128::from(TICK_HZ);
            let limit = u128::from(reached.as_ps()) + step.max(1);
            let limit = Time::from_ps(limit.min(u128::from(end.as_ps())) as u64);
            let stop = self.bridge.run_until(limit);
            reached = stop.map_or(limit, |stop| stop.at);
            if let Some(stop) = stop {
                if stop.sample {
                    let pads = self.gpios.iter().filter(|&&gpio| adc_pad(gpio));
                    let volts: Vec<f64> = pads.map(|&gpio| 0.05 * f64::from(gpio)).collect();
                    self.bridge.sample(stop.at, &volts, &Readings::NONE);
                }
                let drives = self.bridge.drive().to_vec();
                let downs = self.bridge.pulled_down().to_vec();
                self.told.stops.push((stop.at, drives, downs));
                self.settle(stop.at);
            }
            let Host { bridge, told, .. } = self;
            bridge.deliver(reached, |frame| told.frames.push(frame), |_| ());
            if self.bridge.fault().is_some() {
                break;
            }
        }
    }
}

fn whole() -> u64 {
    u64::MAX / 1_000_000
}

/// The sketch `name` through `end` with nets on `gpios`, whole, in random steps, and by a copy that
/// runs ahead of it and is put back, all one run.
fn one_run(name: &str, gpios: &[u8], end: Time) {
    let start = || Host::new(&ROMS[1], flash(name), gpios, true);
    let mut first = start();
    first.run(Time::ZERO, end, whole);
    assert_eq!(first.bridge.fault(), None, "{name}: {}", first.told.text());
    for seed in 1..=2 {
        let mut split = start();
        split.run(Time::ZERO, end, random_steps(seed));
        assert!(split.told == first.told, "{name}, seed {seed}");
        assert!(split.bridge.same_run(&first.bridge), "{name}, seed {seed}");
    }
    // The engine runs a copy ahead, and puts it back where a net moved behind it.
    let mut kept = start();
    let mut ahead = kept.bridge.clone();
    let mut steps = random_steps(3);
    let mut reached = Time::ZERO;
    while reached < end {
        let next = Time::from_ps((reached.as_ps() + steps() * 2000).min(end.as_ps()));
        ahead.run_until(Time::from_ps(next.as_ps() + 3 * MS));
        kept.run(reached, next, whole);
        ahead.clone_from(&kept.bridge);
        std::mem::swap(&mut kept.bridge, &mut ahead);
        reached = next;
    }
    assert!(kept.told == first.told, "{name}, put back");
    assert!(kept.bridge.same_run(&first.bridge), "{name}, put back");
}

#[test]
fn a_run_split_anywhere_or_put_back_is_the_same_run() {
    let analog = [
        0, 2, 4, 12, 13, 14, 15, 25, 26, 27, 32, 33, 34, 35, 36, 37, 38, 39,
    ];
    let sketches: [(&str, &[u8], u64); 5] = [
        ("blink", &[1, 2], 1200),
        ("analog", &analog, 200),
        ("fade", &[2, 4, 5], 200),
        ("motor", &[18, 25, 26], 180),
        ("pixels", &[4, 18], 180),
    ];
    std::thread::scope(|scope| {
        for (name, gpios, end) in sketches {
            scope.spawn(move || one_run(name, gpios, ms(end)));
        }
    });
}

#[test]
fn a_sketch_blinks_and_prints_as_each_byte_ends() {
    let mut host = Host::new(&ROMS[1], flash("blink"), &[1, 2], true);
    assert_eq!(host.bridge.drive(), [Drive::High, Drive::Off]);
    assert_eq!(
        host.bridge.pulled_down(),
        [false, true],
        "GPIO2 at power-on"
    );
    host.run(Time::ZERO, ms(2600), whole);
    let edges = host.told.edges(1);
    // `pinMode` puts out a low first.
    let levels: Vec<bool> = edges.iter().map(|&(_, level)| level).collect();
    assert_eq!(levels, [false, true, false, true]);
    for pair in edges[1..].windows(2) {
        let apart = pair[1].0.as_ps() - pair[0].0.as_ps();
        assert!(apart.abs_diff(1000 * MS) < MS, "{edges:?}");
    }
    assert!(host.told.text().starts_with("ets Jul 29 2019 12:21:46"));
    let frames = &host.told.frames;
    // Ten bits at 115200 baud.
    let (start, end) = (frames[0].start.as_ps(), frames[0].end.as_ps());
    assert!(
        (end - start).abs_diff(86_805_555) < 1_000_000,
        "{start} {end}"
    );
    for frame in frames.iter().filter(|frame| frame.usart == 0) {
        let falls = host.told.stops.iter().any(|(at, ..)| *at == frame.start);
        assert!(falls, "no stop at the start bit of {frame:?}");
        assert!(host.told.stops.iter().any(|(at, ..)| *at == frame.end));
    }
    assert!(host.bridge.started() && host.bridge.drove(1));
}

#[test]
fn the_chip_is_off_without_its_supply_and_starts_over_when_it_returns() {
    let mut host = Host::new(&ROMS[1], flash("blink"), &[1, 2], false);
    host.run(Time::ZERO, ms(50), whole);
    assert_eq!(host.bridge.drive(), [Drive::Off; 2]);
    assert_eq!(host.bridge.pulled_down(), [false; 2]);
    assert_eq!(host.told.stops.len(), 1, "the pads let go 1 ps in");

    host.on = true;
    host.settle(ms(50));
    host.run(ms(50), ms(1300), whole);
    let first = host.told.edges(1);
    assert!(!first.is_empty() && host.bridge.started());

    host.on = false;
    host.settle(ms(1300));
    host.run(ms(1300), ms(1400), whole);
    assert_eq!(host.bridge.drive(), [Drive::Off; 2]);
    assert!(host.bridge.started(), "the program ran before");
    let frames = host.told.frames.len();

    host.on = true;
    host.settle(ms(1400));
    host.run(ms(1400), ms(2650), whole);
    let again = host.told.edges(1);
    // The low that lands again joins the low before the power went.
    let highs = |edges: &[(Time, bool)], from: u64| {
        let mut highs = edges.iter().filter(|&&(at, level)| level && at >= ms(from));
        highs.next().expect("a high").0.as_ps() - from * MS
    };
    assert_eq!(
        highs(&first, 50),
        highs(&again, 1400),
        "as long as the first start"
    );
    let text = host.told.text();
    assert_eq!(text.matches("ets Jul 29 2019").count(), 2, "{text}");
    assert_eq!(text.matches("rst:0x1 (POWERON_RESET)").count(), 2, "{text}");
    assert!(host.told.frames.len() > frames);
}

#[test]
fn a_strapping_pin_at_the_wrong_level_ends_the_run_by_its_name() {
    for (pad, level) in [(0, false), (12, true)] {
        let pads = [pad];
        let mut host = Host::new(&ROMS[1], flash("blink"), &pads, true);
        host.held = vec![Some(level)];
        host.settle(Time::ZERO);
        host.run(Time::ZERO, ms(100), whole);
        let (at, fault) = host.bridge.fault().expect("a fault");
        let pin = ["GPIO0", "GPIO12"][usize::from(pad == 12)];
        assert_eq!(fault, Fault::Strap { pin, high: level });
        assert!(at < ms(1), "{at:?}");
    }
    // GPIO15 low keeps the ROM quiet, and starts the sketch.
    let mut host = Host::new(&ROMS[1], flash("blink"), &[2, 15], true);
    host.held = vec![None, Some(false)];
    host.settle(Time::ZERO);
    host.run(Time::ZERO, ms(1300), whole);
    assert_eq!(host.bridge.fault(), None);
    let text = host.told.text();
    assert!(!text.contains("ets Jul 29 2019"), "{text}");
    assert!(!host.told.edges(0).is_empty());
}

#[test]
fn what_the_model_refuses_ends_the_run_with_its_name() {
    let mut host = Host::new(&ROMS[1], flash("analog"), &[36], true);
    host.run(Time::ZERO, ms(300), whole);
    let (_, fault) = host.bridge.fault().expect("a fault");
    let Fault::UnsupportedSetting {
        peripheral,
        setting,
        ..
    } = fault
    else {
        panic!("{fault:?}");
    };
    let asked = Setting::Asked("a conversion of a pin with no net");
    assert_eq!((peripheral, setting), ("the ADC (SENS)", asked));
}
