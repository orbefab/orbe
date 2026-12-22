//! What stock sketches send to the pads of the classic ESP32, and read back from them.

use super::run::{MS, on_both_roms, sketch, split};
use orbe_espressif::esp32::{TICK_HZ, Tick};

/// The ticks of one clock of the 80 MHz APB clock, and of the 1 MHz `REF_TICK`.
const APB: u64 = TICK_HZ / 80_000_000;
const REF: u64 = TICK_HZ / 1_000_000;

/// One pulse: its rise, how long it is high, and the time to the next rise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pulse {
    at: Tick,
    high: u64,
    period: u64,
}

/// The pulses that `edges` make between `from` and `to`, in ms.
fn pulses(edges: &[(Tick, bool)], from: u64, to: u64) -> Vec<Pulse> {
    let within = |at: Tick| (from * MS..to * MS).contains(&at.0);
    let threes = edges.windows(3).filter(|three| three[0].1);
    threes
        .filter(|three| within(three[0].0) && within(three[2].0))
        .map(|three| Pulse {
            at: three[0].0,
            high: three[1].0.0 - three[0].0.0,
            period: three[2].0.0 - three[0].0.0,
        })
        .collect()
}

/// The one length and period of the pulses between `from` and `to` ms, and how many there are.
pub fn steady(edges: &[(Tick, bool)], from: u64, to: u64) -> (u64, u64, usize) {
    let pulses = pulses(edges, from, to);
    let first = *pulses.first().expect("a pulse");
    for pulse in &pulses {
        let same = (pulse.high, pulse.period) == (first.high, first.period);
        assert!(same, "{pulse:?} after {first:?}");
    }
    (first.high, first.period, pulses.len())
}

/// The time `counts` of a timer with `divider`, in 256ths, take on a clock of `clock` ticks.
fn counts(clock: u64, divider: u64, counts: u64) -> u64 {
    (counts * divider / 256) * clock
}

const PWM: [u8; 8] = [2, 4, 5, 18, 19, 21, 22, 23];

#[test]
fn the_led_pwm_keeps_the_manuals_formula_on_every_pad() {
    on_both_roms(|rom| {
        let seen = sketch(rom, "pwm", &PWM, &[], 3_700);
        let app = seen.app();
        assert_eq!(app[0], "5000 20000 256");
        // The sketch's `millis` start about 96 ms after power-on.
        let [two, four, five, eighteen, nineteen, slow, tone, fast] =
            PWM.map(|pad| seen.edges(pad));

        // `analogWrite` at 1 kHz and 8 bits runs on `REF_TICK`, divided by 1000 / 256.
        let kilohertz = |duty| (counts(REF, 1000, duty), counts(REF, 1000, 256));
        let (high, period, count) = steady(&two, 98, 122);
        assert_eq!((high, period), kilohertz(64));
        assert!(count > 15, "{count}");
        // The duty changes at an overflow, so no pulse is cut and no period is short.
        let (high, period, _) = steady(&two, 124, 145);
        assert_eq!((high, period), kilohertz(65));
        let all = pulses(&two, 98, 145);
        assert!(all.iter().all(|pulse| pulse.period == period), "{all:?}");

        // Two channels of one timer rise together, at 5 kHz and then at 10 kHz.
        let (high, period, _) = steady(&four, 104, 122);
        assert_eq!((high, period), (counts(APB, 4000, 256), TICK_HZ / 5000));
        assert_eq!(steady(&five, 104, 122).0, counts(APB, 4000, 1));
        let rises = |edges| pulses(edges, 104, 122).into_iter().map(|pulse| pulse.at);
        assert!(rises(&four).eq(rises(&five)));
        let (high, period, _) = steady(&four, 124, 3_700);
        assert_eq!((high, period), (counts(APB, 2000, 256), TICK_HZ / 10_000));
        assert!(five.last().unwrap().0 < Tick(190 * MS), "detached");

        // A low-speed channel on two pads, one inverted: 80 MHz over 15.625 and 256.
        let (high, period, _) = steady(&eighteen, 104, 146);
        assert_eq!((high, period), (counts(APB, 4000, 51), TICK_HZ / 20_000));
        let after = |edges: &[(Tick, bool)], flip| {
            let late = edges.iter().filter(|edge| edge.0 > Tick(104 * MS));
            late.map(|&(at, level)| (at, level ^ flip))
                .collect::<Vec<_>>()
        };
        assert_eq!(after(&eighteen, false), after(&nineteen, true));

        // 0% and 100% have no edges at all.
        for edges in [&two, &eighteen] {
            assert_eq!(edges.last().unwrap(), &(edges[edges.len() - 1].0, true));
            let off = edges[edges.len() - 1].0.0 - edges[edges.len() - 2].0.0;
            assert!((19 * MS..21 * MS).contains(&off), "{off}");
        }

        // A period of 1 s, whose first pulse comes at the third overflow.
        assert_eq!(slow.len(), 2, "{slow:?}");
        assert_eq!(slow[1].0.0 - slow[0].0.0, TICK_HZ / 2);

        // `tone` at 440 Hz: 1 MHz over 568 / 256 and 1024, high for 511 counts.
        let (high, period, _) = steady(&tone, 98, 146);
        assert_eq!(
            (high, period),
            (counts(REF, 568, 511), counts(REF, 568, 1024))
        );
        // 40 MHz is one APB clock high and one low.
        let (high, period, count) = steady(&fast, 180, 200);
        assert_eq!((high, period), (APB, 2 * APB));
        assert!(count > 37_000, "{count}");
    });
}

#[test]
fn fades_step_evenly_and_interrupt_at_the_end() {
    on_both_roms(|rom| {
        let seen = sketch(rom, "fade", &[2, 4, 5], &[], 300);
        let app = seen.app();
        assert_eq!(app[0], "fading");
        assert!(
            app[1].starts_with("3 ends after 51 ms: 1024 100 200"),
            "{app:?}"
        );
        assert_eq!(app[2], "down to 0");
        // 5 kHz and 10 bits, up in 200 periods of 40 ms. The last step lands on 100%.
        let up = pulses(&seen.edges(2), 0, 300);
        assert!(up.iter().all(|pulse| pulse.period == TICK_HZ / 5_000));
        assert!(up.windows(2).all(|pair| pair[0].high < pair[1].high));
        let length = seen.edges(2).last().unwrap().0.0 - up[0].at.0;
        assert!((40 * MS..41 * MS).contains(&length), "{length}");
        // 4 kHz and 12 bits, down from 100% to 100 in 30 ms.
        let down = pulses(&seen.edges(4), 0, 300);
        assert!(down.windows(2).all(|pair| pair[0].high >= pair[1].high));
        assert_eq!(down.last().unwrap().high, counts(APB, 1250, 100));
    });
}

#[test]
fn servos_hold_and_change_their_pulse() {
    on_both_roms(|rom| {
        let seen = sketch(rom, "servo", &[18, 19], &[], 500);
        assert_eq!(seen.app().last().unwrap(), "done");
        // 50 Hz and 10 bits, on `REF_TICK` over 5000 / 256: a step of 19.5 us.
        let step = |duty| counts(REF, 5000, duty);
        for (pad, before, after) in [(18, 74, 122), (19, 51, 87)] {
            let pulses = pulses(&seen.edges(pad), 0, 500);
            assert!(pulses.iter().all(|pulse| pulse.period == TICK_HZ / 50));
            assert_eq!(pulses[0].high, step(before), "{pad}: {pulses:?}");
            assert_eq!(
                pulses.last().unwrap().high,
                step(after),
                "{pad}: {pulses:?}"
            );
        }
    });
}

/// `edges` after `from` ms, with each level turned over.
fn inverse(edges: &[(Tick, bool)], from: u64) -> Vec<(Tick, bool)> {
    let late = edges.iter().filter(|edge| edge.0.0 > from * MS);
    late.map(|&(at, level)| (at, !level)).collect()
}

#[test]
fn both_motor_pwms_drive_their_pads() {
    on_both_roms(|rom| {
        let seen = sketch(rom, "motor", &[18, 25, 26], &[], 230);
        assert_eq!(seen.app(), ["started", "changed"]);
        // The sketch's counts are 1 us and 0.1 us, and a new compare value waits for 0.
        const US: u64 = TICK_HZ / 1_000_000;
        let widths = |pad| {
            let pulses = pulses(&seen.edges(pad), 0, 230);
            let mut widths: Vec<_> = pulses.iter().map(|p| (p.high, p.period)).collect();
            widths.dedup();
            widths
        };
        assert_eq!(
            widths(18),
            [(1500 * US, 20_000 * US), (2000 * US, 20_000 * US)]
        );
        assert_eq!(widths(25), [(10 * US, 50 * US), (35 * US, 50 * US)]);
        let high = seen.edges(25);
        let low = seen.edges(26);
        let late: Vec<_> = low
            .iter()
            .filter(|edge| edge.0.0 > 120 * MS)
            .copied()
            .collect();
        assert_eq!(inverse(&high, 120), late);
    });
}

#[test]
fn a_sketch_reads_its_own_pwm() {
    on_both_roms(|rom| {
        let app = sketch(rom, "pwmread", &[], &[], 300).app();
        assert_eq!(app[0], "high 249 us, low 749 us");
        assert_eq!(app[2], "off reads 0, on reads 1");
    });
}

#[test]
fn a_run_with_pwm_is_the_same_however_it_is_split() {
    std::thread::scope(|scope| {
        scope.spawn(|| split("pwm", &PWM, &[], 230));
        scope.spawn(|| split("fade", &[2, 4], &[], 200));
        scope.spawn(|| split("motor", &[18, 25], &[], 200));
        scope.spawn(|| split("pwmread", &[5], &[], 200));
    });
}
