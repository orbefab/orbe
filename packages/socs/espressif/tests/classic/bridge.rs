//! The chip on the `orbe-mcu` contract, run as the engine runs it: a level goes back to it after
//! each stop, and a run split anywhere is the same run.

use super::run::{on_both_roms, random_steps};
use super::{ROMS, Rom, chip, flash};
use crate::UART0;
use orbe_espressif::esp32::{BROWN_OUT_V, Bridge, Load, Speed, TICK_HZ, Tick, adc_pad};
use orbe_mcu::{Crash, Fault, Frame, I2cHold, Mcu, Note, Sent, SentKind, Setting};
use orbe_model::{Drive, Readings, Time};

const MS: u64 = 1_000_000_000;

fn ms(ms: u64) -> Time {
    Time::from_ps(ms * MS)
}

/// The levels of the nets of `bridge`, each what its pad drives or pulls it to, else what `held`
/// gives, then the supply, whether its `volts` are over each brown-out level, and `CHIP_PU`, which
/// is up with the supply while `enabled`.
fn levels(
    bridge: &Bridge,
    held: &[Option<bool>],
    on: bool,
    volts: f64,
    enabled: bool,
) -> Vec<bool> {
    let drives = bridge.drive().iter().zip(bridge.pulled_down()).zip(held);
    let nets = drives.map(|((drive, _), held)| match (drive, held) {
        (Drive::High, _) => true,
        (Drive::Low, _) => false,
        (_, Some(held)) => *held,
        (pull, None) => *pull == Drive::PullUp,
    });
    let over = BROWN_OUT_V.map(|level| on && volts > level);
    let nets = nets.map(|level| level && on);
    let powers = [on].into_iter().chain(over).chain([on && enabled]);
    nets.chain(powers).collect()
}

/// What a run gave its host.
#[derive(Debug, Default, PartialEq)]
struct Told {
    stops: Vec<(Time, Vec<Drive>, Vec<bool>)>,
    frames: Vec<Frame>,
    /// Each load it moved to, and when.
    loads: Vec<(Time, Load)>,
    /// Each record, whose targets answer nothing.
    records: Vec<Sent>,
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
    enabled: bool,
    volts: f64,
    told: Told,
}

impl<'a> Host<'a> {
    fn new(rom: &Rom, flash: Vec<u8>, gpios: &'a [u8], on: bool) -> Host<'a> {
        let mut chip = chip(rom, flash, gpios);
        chip.follow_load();
        let mut host = Host {
            bridge: Bridge::new(chip, gpios.to_vec()),
            gpios,
            held: vec![None; gpios.len()],
            on,
            enabled: true,
            volts: 3.3,
            told: Told::default(),
        };
        host.settle(Time::ZERO);
        host
    }

    /// Hands the chip its nets' levels at `at`.
    fn settle(&mut self, at: Time) {
        let levels = levels(&self.bridge, &self.held, self.on, self.volts, self.enabled);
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
                let load = Load::ALL[usize::from(self.bridge.load())];
                if self.told.loads.last().is_none_or(|&(_, last)| last != load) {
                    self.told.loads.push((stop.at, load));
                }
                if stop.record {
                    let records = &mut self.told.records;
                    self.bridge.take_sent(|sent| records.push(sent));
                    let kind = records.last().map(|sent| &sent.kind);
                    if matches!(kind, Some(SentKind::I2c { i2c, .. }) if i2c.reads()) {
                        self.bridge.answered(stop.at, &[0xff]);
                    }
                }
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

/// The flash goes on with an erase while `CHIP_PU` holds the chip in reset, so the ROM that starts
/// then finds no program. Losing its supply ends the erase, and the program starts at once.
#[test]
fn a_reset_by_chip_pu_in_an_erase_starts_into_a_busy_flash() {
    on_both_roms(|rom| {
        let mut asked = Host::new(rom, flash("mishaps"), &[3], true);
        asked.held = vec![Some(true)];
        asked.settle(Time::ZERO);
        let mut at = Time::ZERO;
        // The letter that erases a sector, which takes 40 ms.
        for (tick, _, level) in UART0.send(3, Tick(160 * TICK_HZ / 1000), b"e") {
            let next = Time::from_ps(
                (u128::from(tick.0) * 1_000_000_000_000 / u128::from(TICK_HZ)) as u64,
            );
            asked.run(at, next, whole);
            asked.held = vec![Some(level)];
            asked.settle(next);
            at = next;
        }
        asked.run(at, ms(175), whole);
        assert_eq!(asked.told.text().matches("ready 1").count(), 1);

        let busy = if rom.name == ROMS[0].name {
            "flash read err, 1000"
        } else {
            "invalid header: 0xffffffff"
        };
        for (supply, waits) in [(true, true), (false, false)] {
            let mut host = Host {
                bridge: asked.bridge.clone(),
                gpios: asked.gpios,
                held: asked.held.clone(),
                on: supply,
                enabled: false,
                volts: 3.3,
                told: Told::default(),
            };
            host.settle(ms(175));
            host.run(ms(175), ms(180), whole);
            (host.on, host.enabled) = (true, true);
            host.settle(ms(180));
            host.run(ms(180), ms(1500), whole);
            let text = host.told.text();
            assert_eq!(host.bridge.fault(), None, "{}: {text}", rom.name);
            assert_eq!(text.contains(busy), waits, "{}: {text}", rom.name);
            assert_eq!(text.matches("ready").count(), 1, "{}: {text}", rom.name);
        }
    });
}

fn whole() -> u64 {
    u64::MAX / 1_000_000
}

/// The sketch `name` through `end` with nets on `gpios`, whole, in random steps, and by a copy that
/// runs ahead of it and is put back, all one run. `tell` has its records asked for.
fn one_run(name: &str, gpios: &[u8], end: Time, tell: Tell) -> Told {
    let start = || {
        let mut host = Host::new(&ROMS[1], flash(name), gpios, true);
        tell(&mut host.bridge);
        host
    };
    let mut first = start();
    first.run(Time::ZERO, end, whole);
    assert_eq!(first.bridge.fault(), None, "{name}: {}", first.told.text());
    for seed in 1..=2 {
        let mut split = start();
        split.run(Time::ZERO, end, random_steps(seed));
        assert!(split.told == first.told, "{name}, seed {seed}");
        assert!(split.bridge.same_run(&first.bridge), "{name}, seed {seed}");
    }
    let runs = |clock, running| Load::Cpu { clock, running };
    let loads: Vec<Load> = first.told.loads.iter().map(|&(_, load)| load).collect();
    assert_eq!(loads[0], runs(Speed::Mhz40, 1), "{name}: {loads:?}");
    assert!(loads.contains(&runs(Speed::Mhz240, 1)), "{name}: {loads:?}");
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
    first.told
}

/// Asks a bridge for records.
type Tell = fn(&mut Bridge);

/// Has the strip's second output told whole, or Wire's own bus.
fn strip(bridge: &mut Bridge) {
    bridge.tell([&[], &[], &[]], &[1]);
}

fn wire(bridge: &mut Bridge) {
    let hold = I2cHold {
        min_low_ps: 300_001,
        target_hold_ps: 300_000,
    };
    bridge.hold_i2c(&[(1, 0)], hold, &[]);
}

#[test]
fn a_run_with_records_is_the_same_run_split_anywhere_or_put_back() {
    let sketches: [(&str, &[u8], u64, Tell); 2] = [
        ("pixels", &[4, 18], 180, strip),
        ("wire", &[21, 22], 160, wire),
    ];
    std::thread::scope(|scope| {
        for (name, gpios, end, tell) in sketches {
            scope.spawn(move || {
                let told = one_run(name, gpios, ms(end), tell);
                assert!(told.records.len() > 1, "{name}");
                let ends = |sent: &Sent| told.stops.iter().any(|stop| stop.0 == sent.end);
                assert!(told.records.iter().all(ends));
            });
        }
    });
}

/// A run that ends in the middle of a send has the sent part of it, one that ends on nothing under
/// way has none.
#[test]
fn a_run_that_ends_inside_a_send_has_what_came_by_then() {
    let start = |name, gpios, tell: Tell| {
        let mut host = Host::new(&ROMS[1], flash(name), gpios, true);
        tell(&mut host.bridge);
        host
    };
    let flying = |mut host: Host<'_>, at: Time| {
        host.run(Time::ZERO, at, whole);
        let mut ahead = host.bridge.clone();
        ahead.run_until(ms(5000));
        host.bridge.in_flight(&ahead, at)
    };
    let mut whole_run = start("pixels", &[4, 18], strip);
    whole_run.run(Time::ZERO, ms(180), whole);
    let first = &whole_run.told.records[0];
    let SentKind::Pulses { pulses: all, .. } = &first.kind else {
        panic!("{first:?}");
    };
    let middle = Time::from_ps(first.start.as_ps() + 500_100_000);
    let cut = flying(start("pixels", &[4, 18], strip), middle);
    let [cut] = &cut[..] else {
        panic!("{cut:?}");
    };
    let SentKind::Pulses { pulses, output: 1 } = &cut.kind else {
        panic!("{cut:?}");
    };
    assert_eq!(
        (cut.start, cut.end.as_ps()),
        (first.start, middle.as_ps() + 1)
    );
    let last = pulses.pulses.len() - 1;
    assert!(last > 300, "{last}");
    assert_eq!(pulses.pulses[..last], all.pulses[..last]);
    let lasts: u64 = pulses.pulses.iter().map(|&(_, lasts)| lasts).sum();
    assert!(lasts.abs_diff(500_100_000) < 3000, "{lasts}");
    let before = Time::from_ps(first.start.as_ps() - 1);
    assert_eq!(flying(start("pixels", &[4, 18], strip), before), []);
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
            scope.spawn(move || one_run(name, gpios, ms(end), |_| ()));
        }
    });
}

/// Core 1 sleeps while core 0 runs on past the time the chip takes to draw for one core, and then
/// core 0 changes the clock, by way of the 40 MHz crystal. The chip draws for one core at 240 MHz in between, wherever a run is
/// split.
#[test]
fn a_core_that_sleeps_before_a_clock_change_draws_the_same_however_the_run_splits() {
    let told = one_run("clocks", &[1], ms(220), |_| ());
    assert!(told.text().ends_with("slept\r\n"), "{}", told.text());
    let cpu = |clock, running| Load::Cpu { clock, running };
    let rounds = told.loads.windows(3).filter(|three| {
        let loads = [three[0].1, three[1].1, three[2].1];
        let alone = three[2].0.as_ps() - three[1].0.as_ps();
        loads
            == [
                cpu(Speed::Mhz240, 2),
                cpu(Speed::Mhz240, 1),
                cpu(Speed::Mhz40, 1),
            ]
            && (250_000_000..350_000_000).contains(&alone)
    });
    assert_eq!(rounds.count(), 3, "{:?}", told.loads);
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

/// The Arduino core sets the detector to level 0, 2.43 V, and its handler restarts the chip.
#[test]
fn a_supply_under_the_brown_out_level_restarts_the_chip_until_it_is_back() {
    let mut host = Host::new(&ROMS[1], flash("blink"), &[1, 2], true);
    host.run(Time::ZERO, ms(300), whole);
    let said = |host: &Host| {
        let text = host.told.text();
        let says = text.matches("Brownout detector was triggered").count();
        assert_eq!(host.bridge.fault(), None, "{text}");
        (says, text.matches("ets Jul 29 2019").count())
    };
    host.volts = 2.45;
    host.settle(ms(300));
    host.run(ms(300), ms(600), whole);
    assert_eq!(said(&host), (0, 1), "over level 0");
    host.volts = 2.4;
    host.settle(ms(600));
    host.run(ms(600), ms(610), whole);
    assert_eq!(said(&host), (1, 2), "{}", host.told.text());
    host.run(ms(610), ms(1000), whole);
    let (says, starts) = said(&host);
    assert!(says >= 3 && starts == says + 1, "{says} {starts}");
    host.volts = 3.3;
    host.settle(ms(1000));
    host.run(ms(1000), ms(2500), whole);
    let (after, starts) = said(&host);
    assert!(after <= says + 1 && starts <= after + 1, "{after} {starts}");
    let highs = host.told.edges(1);
    assert!(highs.last().unwrap().0 > ms(1000), "{highs:?}");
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

/// `crashes` restarts itself and then crashes in seven ways, on either core. Each crash is one note
/// of its kind, and the restart is none. They outlast the chip's power.
#[test]
fn each_crash_of_a_sketch_is_told_once_by_its_kind() {
    let mut host = Host::new(&ROMS[1], flash("crashes"), &[2], true);
    host.run(Time::ZERO, ms(10_000), whole);
    assert_eq!(host.bridge.fault(), None);
    let text = host.told.text();
    assert!(text.contains("step 8 after reason 6"), "{text}");
    let told = |host: &Host, through| -> Vec<(Crash, u8, bool, u32)> {
        let notes = host.bridge.notes(through).into_iter();
        notes
            .map(|(_, note)| match note {
                Note::Crashed {
                    kind,
                    core,
                    pc,
                    times,
                } => (kind, core, pc.is_some(), times),
                note => panic!("{note:?}"),
            })
            .collect()
    };
    let crashes = [
        (Crash::Exception("StoreProhibited"), 1, true, 1),
        (Crash::Exception("IllegalInstruction"), 1, true, 1),
        (Crash::Exception("IntegerDivideByZero"), 1, true, 1),
        (Crash::Exception("InstrFetchProhibited"), 1, true, 1),
        (Crash::StackCanary, 1, true, 1),
        (Crash::InterruptWatchdog, 1, true, 1),
        (Crash::TaskWatchdog, 0, false, 1),
    ];
    assert_eq!(told(&host, ms(10_000)), crashes, "{text}");
    assert_eq!(told(&host, ms(10)), []);
    host.on = false;
    host.settle(ms(10_000));
    host.run(ms(10_000), ms(10_100), whole);
    assert_eq!(told(&host, ms(10_100)), crashes);
}

/// The `naps` sketch falls asleep for good on a `z`. Its supply starts it again, and so does
/// `CHIP_PU`.
#[test]
fn a_sleep_with_nothing_to_wake_it_lasts_until_the_supply_or_chip_pu_starts_it() {
    for supply in [true, false] {
        let mut host = Host::new(&ROMS[1], flash("naps"), &[3], true);
        host.held = vec![Some(true)];
        host.run(Time::ZERO, ms(200), whole);
        let mut now = ms(200);
        let start = Tick(200 * TICK_HZ / 1000);
        for (at, _, level) in UART0.send(3, start, b"z") {
            let ps = u128::from(at.0) * 1_000_000_000_000 / u128::from(TICK_HZ);
            let at = Time::from_ps(ps as u64);
            host.run(now, at, whole);
            host.held = vec![Some(level)];
            host.settle(at);
            now = at;
        }
        host.run(now, ms(300), whole);
        let asleep = host.told.text();
        assert_eq!(asleep.matches("boot 1, ").count(), 1, "{asleep}");
        assert_eq!(host.told.loads.last().unwrap().1, Load::DeepSleep);
        host.run(ms(300), ms(5000), whole);
        assert_eq!(host.told.text(), asleep, "still asleep");

        for up in [false, true] {
            if supply {
                host.on = up;
            } else {
                host.enabled = up;
            }
            let at = if up { 5010 } else { 5000 };
            host.settle(ms(at));
            host.run(ms(at), ms(if up { 5300 } else { 5010 }), whole);
        }
        let text = host.told.text();
        assert_eq!(text.matches("boot 1, ").count(), 2, "{text}");
        assert_eq!(host.bridge.fault(), None);
        assert_eq!(host.bridge.notes(ms(5300)), []);
    }
}
