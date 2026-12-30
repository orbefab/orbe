//! Avia Semiconductor, "24-Bit Analog-to-Digital Converter (ADC) for Weigh Scales", V2.0: the
//! read-out and its timing, the choices of the next conversion, the ends of the scale, both
//! rates, and the power-down.

use orbe_model::{Cx, Device, Drive, Fields, Levels, Readings, Time, Value};

use super::model::{Hx711, OFF_A, RUNNING_A};

const NS: u64 = 1_000;
const US: u64 = 1_000 * NS;
const MS: u64 = 1_000 * US;

const SUPPLY: f64 = 4.3;

struct Bench {
    dev: Hx711,
    now: u64,
    powered: bool,
    /// Volts of `INPA`, `INNA`, `INPB`, `INNB` and `AVDD`.
    volts: [f64; 5],
    broken: Vec<(&'static str, u64)>,
    /// When a reading became ready.
    readings: Vec<u64>,
}

impl Bench {
    /// On from t = 0, with `volts` between the inputs of each channel, round half the supply.
    fn new(fast: bool, a: f64, b: f64) -> Bench {
        let half = SUPPLY / 2.0;
        let mut bench = Bench {
            dev: Hx711::new(&Fields::new(&[("fast", Value::Bool(fast))])).unwrap(),
            now: 0,
            powered: false,
            volts: [
                half + a / 2.0,
                half - a / 2.0,
                half + b / 2.0,
                half - b / 2.0,
                SUPPLY,
            ],
            broken: Vec::new(),
            readings: Vec::new(),
        };
        bench.power(true);
        bench
    }

    fn cx() -> Cx {
        Cx::new(Readings::NONE)
    }

    fn levels(&self, sck: bool) -> Levels {
        Levels::from_slice(&[sck, self.powered])
    }

    fn power(&mut self, on: bool) {
        self.powered = on;
        let levels = self.levels(false);
        self.dev
            .input(&mut Self::cx(), Time::from_ps(self.now), levels);
        if on {
            self.dev.supply_powered(levels);
        } else {
            self.dev.supply_released();
        }
    }

    fn sck(&mut self, high: bool) {
        let mut cx = Self::cx();
        let levels = self.levels(high);
        self.dev.input(&mut cx, Time::from_ps(self.now), levels);
        self.keep(&cx);
    }

    fn keep(&mut self, cx: &Cx) {
        self.broken
            .extend(cx.broken().map(|(rule, at)| (rule, at.as_ps())));
    }

    fn dout(&self) -> bool {
        self.dev.drive().get(0) == Drive::High
    }

    fn feeds(&self) -> bool {
        self.dev.drive().get(1) == Drive::High
    }

    fn run(&mut self, ps: u64) {
        self.now += ps;
        loop {
            let mut cx = Self::cx();
            let Some(stop) = self.dev.run_until(&mut cx, Time::from_ps(self.now)) else {
                break;
            };
            if stop.sample {
                self.dev.sample(&mut cx, stop.at, &self.volts);
                self.readings.push(stop.at.as_ps());
            }
            self.keep(&cx);
        }
    }

    /// `count` pulses of 1 us high and 1 us low, and the bits `DOUT` had in each.
    fn pulses(&mut self, count: usize) -> u32 {
        (0..count).fold(0, |bits, _| {
            self.sck(true);
            self.run(US);
            let bit = u32::from(self.dout());
            self.sck(false);
            self.run(US);
            bits << 1 | bit
        })
    }

    /// Waits for `DOUT` low, then reads with this many pulses.
    fn read(&mut self, pulses: usize) -> i32 {
        for _ in 0..5_000 {
            if !self.dout() {
                let bits = self.pulses(24);
                self.pulses(pulses - 24);
                return (bits << 8).cast_signed() >> 8;
            }
            self.run(100 * US);
        }
        panic!("no reading in half a second");
    }

    fn rules(&self) -> Vec<&'static str> {
        self.broken.iter().map(|&(rule, _)| rule).collect()
    }
}

/// The reading of `volts` at `gain`, from the full scale of page 4.
fn counts(volts: f64, gain: f64) -> i32 {
    (volts / (0.5 * SUPPLY / gain) * 8_388_608.0).round() as i32
}

#[test]
fn a_reading_is_the_volts_between_the_inputs_with_the_gain_the_last_read_chose() {
    let mut bench = Bench::new(false, 0.002, -0.003);
    assert_eq!(bench.read(25), counts(0.002, 128.0));
    assert_eq!(bench.read(26), counts(0.002, 128.0));
    assert_eq!(bench.read(27), counts(-0.003, 32.0));
    assert_eq!(bench.read(25), counts(0.002, 64.0));
    assert_eq!(bench.read(25), counts(0.002, 128.0));
    // 400 ms after the supply and after each other choice, 100 ms after a read that kept it.
    let at: Vec<u64> = bench.readings.iter().map(|at| at / MS).collect();
    assert_eq!(at, [400, 500, 900, 1300, 1700]);
    assert_eq!(bench.rules(), [""; 0]);
}

#[test]
fn a_bit_is_out_a_tenth_of_a_microsecond_after_its_pulse_and_the_25th_ends_the_read() {
    // The first bit of a negative reading is 1.
    let mut bench = Bench::new(false, -0.002, 0.0);
    bench.run(400 * MS);
    assert!(!bench.dout());
    bench.sck(true);
    bench.run(99 * NS);
    assert!(!bench.dout());
    bench.run(NS);
    assert!(bench.dout());
    bench.sck(false);
    bench.run(US);
    bench.pulses(23);
    bench.pulses(1);
    assert!(bench.dout());
    bench.run(99 * MS);
    assert!(bench.dout());
    bench.run(MS);
    assert!(!bench.dout());
}

#[test]
fn past_full_scale_a_reading_stays_at_its_end() {
    for (volts, end) in [(0.020, 0x7F_FFFF), (-0.020, -0x80_0000)] {
        assert_eq!(Bench::new(false, volts, 0.0).read(25), end);
    }
}

#[test]
fn the_rate_pin_high_reads_80_times_a_second() {
    let mut bench = Bench::new(true, 0.001, 0.0);
    bench.run(100 * MS);
    let at: Vec<u64> = bench.readings.iter().map(|at| at / (100 * US)).collect();
    assert_eq!(at, [500, 625, 750, 875, 1000]);
}

#[test]
fn a_clock_left_high_turns_the_chip_and_the_cell_off_and_it_comes_back_as_it_was() {
    let mut bench = Bench::new(false, 0.002, -0.003);
    bench.read(26);
    bench.sck(true);
    bench.run(60 * US - NS);
    assert!(bench.feeds());
    bench.run(NS);
    assert!(!bench.feeds() && bench.dout());
    assert_eq!(bench.dev.draw().amps, OFF_A);
    bench.run(2_000 * MS);
    bench.sck(false);
    let woke = bench.now;
    bench.run(US);
    assert!(bench.feeds());
    assert_eq!(bench.dev.draw().amps, RUNNING_A);
    // Channel B still, and the first reading takes the settling time.
    assert_eq!(bench.read(25), counts(-0.003, 32.0));
    assert_eq!((bench.readings.last().unwrap() - woke) / MS, 400);
}

#[test]
fn a_lost_supply_starts_it_again_on_channel_a() {
    let mut bench = Bench::new(false, 0.002, -0.003);
    bench.read(26);
    bench.power(false);
    bench.run(MS);
    bench.power(true);
    let on = bench.now;
    assert_eq!(bench.read(25), counts(0.002, 128.0));
    assert_eq!((bench.readings.last().unwrap() - on) / MS, 400);
}

#[test]
fn a_read_that_does_not_wait_gets_no_reading_and_says_so() {
    let mut bench = Bench::new(false, 0.002, 0.0);
    bench.run(10 * MS);
    assert_eq!(bench.pulses(24), 0xFF_FFFF);
    assert_eq!(bench.rules(), ["read_early"]);
    assert_eq!(bench.read(25), counts(0.002, 128.0));

    // Straight after a read, more pulses than any choice has.
    let mut bench = Bench::new(false, 0.002, 0.0);
    bench.read(25);
    assert_eq!(bench.rules(), [""; 0]);
    bench.pulses(25);
    assert_eq!(bench.rules(), ["read_early"]);
}

#[test]
fn a_read_that_stops_short_is_dropped_after_a_conversion_and_says_so() {
    let mut bench = Bench::new(false, 0.002, 0.0);
    bench.run(450 * MS);
    bench.pulses(24);
    bench.run(100 * MS);
    assert_eq!(bench.rules(), [""; 0]);
    bench.run(100 * MS);
    assert_eq!(bench.rules(), ["read_short"]);
    assert_eq!(bench.read(25), counts(0.002, 128.0));
}

#[test]
fn a_reading_nobody_takes_gives_way_to_the_next() {
    let mut bench = Bench::new(false, 0.002, 0.0);
    bench.run(450 * MS);
    bench.volts[0] += 0.001;
    bench.run(100 * MS);
    assert!(!bench.dout());
    assert_eq!(bench.read(25), counts(0.003, 128.0));
}

#[test]
fn an_input_near_a_rail_breaks_the_common_mode_range() {
    let mut bench = Bench::new(false, 0.002, 0.0);
    bench.volts[1] = 1.1;
    // The default power-on conversion on channel A does not warn before a sketch chooses it.
    bench.read(25);
    assert_eq!(bench.rules(), [""; 0]);
    // Once chosen with 25 pulses, the next conversion warns.
    bench.read(25);
    assert_eq!(bench.rules(), ["common_mode"]);

    // The other channel is not read, so its open inputs say nothing.
    let mut bench = Bench::new(false, 0.002, 0.0);
    bench.volts[2..4].fill(0.0);
    bench.read(25);
    bench.read(25);
    assert_eq!(bench.rules(), [""; 0]);

    // Channel B only: unwired A (at 0 V) stays silent when the first read picks B, and after
    // a supply cut resets the chip.
    let mut bench = Bench::new(false, 0.0, -0.003);
    bench.volts[0..2].fill(0.0);
    bench.read(26);
    assert_eq!(bench.read(26), counts(-0.003, 32.0));
    assert_eq!(bench.rules(), [""; 0]);
    bench.power(false);
    bench.run(MS);
    bench.power(true);
    bench.read(26);
    assert_eq!(bench.read(26), counts(-0.003, 32.0));
    assert_eq!(bench.rules(), [""; 0]);
}

#[test]
fn power_down_straight_after_27_pulses_warns_nothing_and_keeps_a64() {
    let mut bench = Bench::new(false, 0.002, -0.003);
    bench.read(27);
    bench.sck(true);
    bench.run(60 * US);
    assert!(!bench.feeds() && bench.dout());
    assert_eq!(bench.rules(), [""; 0]);
    bench.sck(false);
    bench.run(US);
    assert_eq!(bench.read(25), counts(0.002, 64.0));
    assert_eq!(bench.rules(), [""; 0]);
}

#[test]
fn re_powering_with_clock_high_does_not_restore_a_choice_from_before_power_loss() {
    let mut bench = Bench::new(false, 0.002, -0.003);
    bench.read(26);
    bench.power(false);
    bench.run(MS);
    bench.powered = true;
    let high = bench.levels(true);
    bench
        .dev
        .input(&mut Bench::cx(), Time::from_ps(bench.now), high);
    bench.dev.supply_powered(high);
    bench.run(60 * US);
    assert!(!bench.feeds());
    bench.sck(false);
    bench.run(US);
    assert_eq!(bench.read(25), counts(0.002, 128.0));
}

#[test]
fn a_run_in_steps_is_the_run_in_one_call() {
    let mut whole = Bench::new(true, 0.001, 0.0);
    let mut steps = Bench::new(true, 0.001, 0.0);
    whole.run(300 * MS);
    (0..3_000).for_each(|_| steps.run(100 * US));
    assert_eq!(whole.readings, steps.readings);
    assert!(whole.dev == steps.dev);
}
