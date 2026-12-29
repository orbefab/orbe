//! QMI8658A Datasheet Rev A: the start, the ranges, the output rates, the data-ready flag and pin,
//! the time stamp, `CTRL9`'s handshake, the lock, and the warnings for what the model does not run.

use orbe_model::{
    Cx, Device, Dir, Drive, Fields, I2cTarget, Inputs, Levels, Quantity, Readings, Time,
};

use crate::device::mpu6050::model::qmi8658::{IDLE_A, LOW_POWER_A, POWER_DOWN_A, Qmi8658};

const US: u64 = 1_000_000;
const MS: u64 = 1_000 * US;

struct Bench {
    dev: Qmi8658,
    now: u64,
    axes: [f64; 6],
    celsius: f64,
    /// Every rise of `INT2`.
    rises: Vec<u64>,
    broken: Vec<&'static str>,
    unmodeled: Vec<&'static str>,
}

impl Bench {
    /// Powered just after the run starts, with `SA0` low and `CS` high.
    fn new() -> Bench {
        let mut bench = Bench {
            dev: Qmi8658::new(&Fields::NONE).unwrap(),
            now: 1,
            axes: [0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            celsius: 25.0,
            rises: Vec::new(),
            broken: Vec::new(),
            unmodeled: Vec::new(),
        };
        bench.power(true);
        bench
    }

    /// Started, with `ADDR_AI` set as every driver sets it.
    fn started() -> Bench {
        let mut bench = Bench::new();
        bench.run(20 * MS);
        bench.write(0x02, 0x40);
        bench
    }

    fn cx(&self) -> Cx {
        let mut inputs = Inputs::NONE;
        for (k, value) in self.axes.iter().enumerate() {
            inputs = inputs.with(k, *value);
        }
        Cx::new(Readings::NONE.with(Quantity::Temperature, self.celsius)).with_inputs(inputs)
    }

    fn keep(&mut self, cx: &Cx) {
        self.broken.extend(cx.broken().map(|(rule, _)| rule));
        (self.unmodeled).extend(cx.every_unmodeled().map(|(feature, _)| feature));
    }

    fn at(&self) -> Time {
        Time::from_ps(self.now)
    }

    fn power(&mut self, on: bool) {
        let mut cx = self.cx();
        let levels = [true, true, false, on, on, true];
        let at = self.at();
        self.dev.input(&mut cx, at, Levels::from_slice(&levels));
    }

    fn int(&self, pin: usize) -> Drive {
        self.dev.drive().get(pin)
    }

    /// Runs on for `ps`.
    fn run(&mut self, ps: u64) {
        self.now += ps;
        let mut cx = self.cx();
        let mut was = self.int(1);
        while let Some(stop) = self.dev.run_until(&mut cx, self.at()) {
            let is = self.int(1);
            if is == Drive::High && was != Drive::High {
                self.rises.push(stop.at.as_ps());
            }
            was = is;
        }
        self.keep(&cx);
    }

    /// One transfer of `bytes`, the register address first.
    fn send(&mut self, bytes: &[u8]) {
        let mut cx = self.cx();
        self.dev.start(&mut cx, self.at(), Dir::Write);
        for &byte in bytes {
            self.dev.write(&mut cx, self.at(), byte);
        }
        self.dev.stop(&mut cx, self.at());
        self.keep(&cx);
        self.run(US);
    }

    fn write(&mut self, reg: u8, byte: u8) {
        self.send(&[reg, byte]);
    }

    fn read<const N: usize>(&mut self, reg: u8) -> [u8; N] {
        self.send(&[reg]);
        let mut cx = self.cx();
        self.dev.start(&mut cx, self.at(), Dir::Read);
        let bytes = [(); N].map(|()| self.dev.read(&mut cx, self.at()));
        self.dev.stop(&mut cx, self.at());
        self.keep(&cx);
        bytes
    }

    fn byte(&mut self, reg: u8) -> u8 {
        self.read::<1>(reg)[0]
    }

    fn words<const N: usize>(&mut self, reg: u8) -> [i16; N] {
        let mut words = [0; N];
        self.send(&[reg]);
        let mut cx = self.cx();
        self.dev.start(&mut cx, self.at(), Dir::Read);
        for word in &mut words {
            let bytes = [(); 2].map(|()| self.dev.read(&mut cx, self.at()));
            *word = i16::from_le_bytes(bytes);
        }
        self.dev.stop(&mut cx, self.at());
        self.keep(&cx);
        words
    }

    fn stamp(&mut self) -> u32 {
        let [a, b, c] = self.read(0x30);
        u32::from_le_bytes([a, b, c, 0])
    }

    /// Nothing broke a rule or asked for more than the model has.
    fn quiet(&self) {
        assert_eq!((&self.broken[..], &self.unmodeled[..]), (&[][..], &[][..]));
    }
}

#[test]
fn it_answers_after_200_us_and_has_started_after_14_ms() {
    let mut bench = Bench::new();
    bench.run(200 * US - 1);
    assert!(!bench.dev.awake());
    bench.run(1);
    assert!(bench.dev.awake());
    assert_eq!(bench.byte(0x00), 0x05, "WHO_AM_I");
    assert_eq!(bench.byte(0x4D), 0x00, "the reset is not over");
    bench.write(0x02, 0x40);
    assert_eq!(bench.byte(0x02), 0x20, "a write this early is dropped");
    assert_eq!(bench.broken, ["init_write"]);
    bench.run(14 * MS);
    assert_eq!(bench.byte(0x4D), 0x80);
    bench.write(0x02, 0x40);
    assert_eq!(bench.byte(0x02), 0x40);
    assert_eq!(bench.read(0x00), [0x05, 0x7C], "the chip and its revision");
    assert_eq!(bench.dev.draw().amps, IDLE_A);
}

/// The run starts where the sketch does, after a boot that is longer than the chip's start.
#[test]
fn powered_as_the_run_starts_it_has_started() {
    let mut bench = Bench::new();
    bench.now = 0;
    bench.dev = Qmi8658::new(&Fields::NONE).unwrap();
    bench.power(true);
    assert_eq!(bench.byte(0x4D), 0x80);
    bench.write(0x02, 0x60);
    assert_eq!(bench.byte(0x02), 0x60);
    bench.quiet();
}

#[test]
fn a_burst_repeats_one_register_until_the_address_moves_on() {
    let mut bench = Bench::new();
    bench.run(20 * MS);
    assert_eq!(bench.read(0x00), [0x05; 3]);
    bench.write(0x02, 0x60);
    assert_eq!(bench.read(0x00), [0x05, 0x7C, 0x60]);
}

#[test]
fn each_range_scales_by_its_sensitivity() {
    for code in 0..8u8 {
        let mut bench = Bench::started();
        let accel = code & 3;
        bench.write(0x03, accel << 4 | 3);
        bench.write(0x04, code << 4 | 3);
        bench.write(0x08, 0x03);
        bench.axes = [1.0, -1.0, 0.5, 10.0, -10.0, 15.0];
        bench.run(200 * MS);
        let g = 16_384 >> accel;
        let dps = 2_048 >> code;
        assert_eq!(
            bench.words(0x35),
            [g, -g, g / 2, 10 * dps, -10 * dps, 15 * dps],
            "aFS {accel}, gFS {code}"
        );
        bench.quiet();
    }
}

#[test]
fn a_reading_past_the_range_holds_at_the_ends() {
    let mut bench = Bench::started();
    bench.write(0x03, 0x03);
    bench.write(0x04, 0x03);
    bench.write(0x08, 0x03);
    bench.axes = [2.0, -3.0, 1.9, 2048.0, -17.0, 15.9];
    bench.run(200 * MS);
    assert_eq!(
        bench.words(0x35),
        [i16::MAX, i16::MIN, 31_130, i16::MAX, i16::MIN, 32_563]
    );
}

/// The registers hold a sample until the next, and `STATUS0` tells of a new one once.
#[test]
fn a_sample_stays_until_the_next_one() {
    let mut bench = Bench::started();
    // 31.25 Hz, the accelerometer alone. The first sample comes 3 ms later.
    bench.write(0x03, 0x08);
    bench.write(0x08, 0x01);
    bench.run(3 * MS - 10 * US);
    assert_eq!(bench.byte(0x2E), 0, "it is waking up");
    assert_eq!(bench.words(0x39), [0]);
    bench.run(10 * US);
    assert_eq!(bench.byte(0x2E), 0x01);
    assert_eq!(bench.byte(0x2E), 0x00);
    assert_eq!(bench.stamp(), 1);
    bench.axes[2] = -1.0;
    bench.run(20 * MS);
    assert_eq!(bench.words(0x39), [16_384], "the sample before the turn");
    bench.run(12 * MS);
    assert_eq!(bench.words(0x39), [-16_384]);
    assert_eq!(bench.stamp(), 2);
    bench.quiet();
}

#[test]
fn every_rate_makes_its_samples() {
    let second = |ctrl2: u8, ctrl3: u8, ctrl7: u8| {
        let mut bench = Bench::started();
        bench.write(0x03, ctrl2);
        bench.write(0x04, ctrl3);
        bench.write(0x08, ctrl7);
        // Past the turn-on and the 3 periods of the slowest rate.
        bench.run(1500 * MS);
        let before = bench.stamp();
        bench.run(1000 * MS - 2 * US);
        bench.quiet();
        bench.stamp() - before
    };
    let near = |got: u32, rate: f64, what: &str| {
        assert!((f64::from(got) - rate).abs() <= 1.0, "{what}: {got}");
    };
    for (code, rate) in [(3, 1000.0), (4, 500.0), (5, 250.0), (6, 125.0), (7, 62.5)] {
        near(second(code, 0, 0x01), rate, "the accelerometer");
    }
    for (code, rate) in [(8, 31.25), (12, 128.0), (13, 21.0), (14, 11.0), (15, 3.0)] {
        near(second(code, 0, 0x01), rate, "the accelerometer");
    }
    for code in 0..=8 {
        let rate = 7174.4 / f64::from(1 << code);
        near(second(0, code, 0x02), rate, "the gyroscope");
        near(second(8, code, 0x03), rate, "the faster of both");
        near(second(code, 8, 0x03), rate, "the faster of both");
    }
}

/// The Sheet's times from an enable bit to `INT2` (7.3), at the slowest rates: 3 ms, then 150 ms for
/// the gyroscope, whose first sample starts the clock of both again.
#[test]
fn the_first_samples_come_once_each_sensor_is_awake() {
    let near = |got: u64, ms: f64| {
        let got = got as f64 / MS as f64;
        assert!((got - ms).abs() < 0.02, "{got} ms, not {ms} ms");
    };
    // The accelerometer alone, the gyroscope alone, both, and the gyroscope 1 ms after.
    let first = |writes: &[u8], rate: u8| {
        let mut bench = Bench::started();
        bench.write(0x02, 0x50);
        bench.write(0x03, rate);
        bench.write(0x04, 0x08);
        let on = bench.now;
        for &ctrl7 in writes {
            bench.write(0x08, ctrl7);
            bench.run(MS);
        }
        let mut flags = [None; 2];
        while flags[usize::from(writes.last() != Some(&0x01))].is_none() {
            bench.run(10 * US);
            let status = bench.byte(0x2E);
            for (k, flag) in flags.iter_mut().enumerate() {
                if status >> k & 1 == 1 {
                    flag.get_or_insert(bench.now - on);
                }
            }
        }
        bench.run(100 * MS);
        bench.quiet();
        let rises: Vec<u64> = bench.rises.iter().map(|at| at - on).collect();
        (flags, rises)
    };
    let period = 1000.0 / 28.025;
    let (flags, rises) = first(&[0x01], 0x08);
    near(flags[0].unwrap(), 3.0);
    near(rises[0], 3.0);
    near(rises[1], 35.0);
    let (flags, rises) = first(&[0x02], 0x08);
    near(flags[1].unwrap(), 150.0);
    near(rises[0], 150.0);
    near(rises[1], 150.0 + period);
    let (flags, rises) = first(&[0x03], 0x08);
    near(flags[0].unwrap(), 3.0);
    near(flags[1].unwrap(), 150.0);
    near(rises[0], 3.0);
    near(rises[3], 3.0 + 3.0 * period);
    near(rises[4], 150.0);
    near(rises[5], 150.0 + period);
    let (flags, _) = first(&[0x01, 0x03], 0x00);
    near(flags[0].unwrap(), 3.0);
    near(flags[1].unwrap(), 151.0);
}

/// Turned on while the gyroscope runs, the accelerometer joins its clock.
#[test]
fn the_accelerometer_joins_a_running_gyroscope() {
    let mut bench = Bench::started();
    bench.write(0x03, 0x03);
    bench.write(0x04, 0x03);
    bench.write(0x08, 0x02);
    bench.run(200 * MS);
    bench.write(0x08, 0x03);
    bench.byte(0x2E);
    bench.run(2900 * US);
    assert_eq!(bench.byte(0x2E), 0x02);
    bench.run(2 * MS);
    assert_eq!(bench.byte(0x2E), 0x03);
    bench.quiet();
}

/// At two rates each sensor has its own flag, and the pin pulses for the faster one.
#[test]
fn two_rates_keep_one_clock() {
    let mut bench = Bench::started();
    bench.write(0x02, 0x50);
    bench.write(0x03, 0x04);
    bench.write(0x04, 0x06);
    bench.write(0x08, 0x03);
    bench.run(300 * MS);
    bench.byte(0x2E);
    bench.rises.clear();
    let (mut accel, mut gyro) = (0, 0);
    for _ in 0..1000 {
        bench.run(100 * US);
        let status = bench.byte(0x2E);
        accel += u32::from(status & 1);
        gyro += u32::from(status >> 1);
    }
    assert!((45..=46).contains(&accel), "448.4 Hz in 101 ms: {accel}");
    assert!((11..=12).contains(&gyro), "112.1 Hz in 101 ms: {gyro}");
    assert_eq!(bench.rises.len(), accel as usize);
}

#[test]
fn int2_pulses_at_each_sample_once_it_is_on() {
    let mut bench = Bench::started();
    bench.write(0x03, 0x03);
    bench.write(0x08, 0x01);
    bench.run(50 * MS);
    assert_eq!(bench.int(1), Drive::Off, "it floats after a reset");
    bench.write(0x02, 0x50);
    bench.rises.clear();
    bench.run(10 * MS);
    assert_eq!(bench.rises.len(), 10);
    for pair in bench.rises.windows(2) {
        assert_eq!(pair[1] - pair[0], MS);
    }
    let last = *bench.rises.last().unwrap();
    bench.run(last + MS + 1 - bench.now);
    assert_eq!(bench.int(1), Drive::High);
    assert_eq!(bench.byte(0x2D), 0x01, "STATUSINT has the pin's level");
    bench.run(MS / 2);
    assert_eq!(bench.int(1), Drive::Low);
    assert_eq!(bench.byte(0x2D), 0x00);
    // `DRDY_DIS` keeps the samples and stops the pulses.
    bench.write(0x08, 0x21);
    bench.byte(0x2E);
    bench.rises.clear();
    bench.run(10 * MS);
    assert!(bench.rises.is_empty());
    assert_eq!(bench.byte(0x2E), 0x01);
    bench.write(0x08, 0x00);
    bench.run(US);
    assert_eq!(bench.int(1), Drive::Low, "off, the pin rests low");
}

/// SensorLib's start: the command, `CmdDone`, the acknowledge, and the ids it copied.
#[test]
fn ctrl9_shakes_hands_on_the_status_bit_or_on_int1() {
    let mut bench = Bench::started();
    bench.write(0x09, 0x80);
    bench.write(0x0A, 0x10);
    assert_eq!(bench.byte(0x2D), 0x80);
    assert_eq!(bench.byte(0x2D), 0x80, "a read does not clear it");
    bench.write(0x0A, 0x00);
    assert_eq!(bench.byte(0x2D), 0x00);
    assert_ne!(bench.read(0x49), [0; 3], "the firmware's version");
    assert_ne!(bench.read(0x51), [0; 6], "the chip's own number");
    // With the handshake on the pin, INT1 is high until the acknowledge.
    bench.write(0x02, 0x48);
    bench.write(0x09, 0x00);
    assert_eq!(bench.int(0), Drive::Low);
    bench.write(0x0A, 0x12);
    assert_eq!(bench.int(0), Drive::High);
    assert_eq!(bench.byte(0x2D), 0x82);
    bench.write(0x0A, 0x00);
    assert_eq!(bench.int(0), Drive::Low);
    bench.quiet();
}

/// `STATUSINT` locks a sample in the sync mode, and the last byte of it ends the lock.
#[test]
fn the_lock_holds_a_sample_until_it_is_read() {
    let mut bench = Bench::started();
    bench.write(0x03, 0x03);
    bench.write(0x08, 0x81);
    bench.run(20 * MS);
    assert_eq!(bench.byte(0x2D), 0x01, "there is a sample");
    assert_eq!(bench.byte(0x2D), 0x03, "and it is locked");
    bench.axes[2] = -1.0;
    bench.run(20 * MS);
    assert_eq!(bench.words(0x39), [16_384]);
    assert_eq!(bench.byte(0x2D), 0x00, "the lock is over");
    bench.run(2 * MS);
    assert_eq!(bench.words(0x39), [-16_384]);
}

/// Two transfers for the two bytes of a value give the bytes of two samples if one lands between.
#[test]
fn two_bytes_read_apart_can_be_of_two_samples() {
    let mut bench = Bench::started();
    bench.write(0x03, 0x03);
    bench.write(0x08, 0x01);
    bench.axes[0] = 255.0 / 16_384.0;
    bench.run(20 * MS);
    let high = bench.byte(0x36);
    let low = bench.byte(0x35);
    assert_eq!(i16::from_le_bytes([low, high]), 255);
    let high = bench.byte(0x36);
    bench.axes[0] = 256.0 / 16_384.0;
    bench.run(2 * MS);
    let low = bench.byte(0x35);
    assert_eq!(i16::from_le_bytes([low, high]), 0);
    assert_eq!(bench.words(0x35), [256]);
}

#[test]
fn the_temperature_is_in_256ths_of_a_degree() {
    let mut bench = Bench::started();
    assert_eq!(bench.words(0x33), [0], "no reading with both sensors off");
    bench.write(0x03, 0x03);
    bench.write(0x08, 0x01);
    for celsius in [25.5, -40.0, 85.0] {
        bench.celsius = celsius;
        bench.run(130 * MS);
        assert_eq!(bench.words(0x33), [(celsius * 256.0) as i16]);
    }
}

#[test]
fn a_reset_and_a_lost_supply_start_it_again() {
    for reset in [true, false] {
        let mut bench = Bench::started();
        bench.write(0x02, 0x58);
        bench.write(0x03, 0x23);
        bench.write(0x08, 0x01);
        bench.run(50 * MS);
        assert_ne!(bench.words(0x39), [0]);
        if reset {
            bench.write(0x60, 0xB0);
        } else {
            bench.power(false);
            bench.run(MS);
            assert!(!bench.dev.awake());
            bench.power(true);
        }
        assert!(!bench.dev.awake(), "it does not answer at first");
        assert_eq!((bench.int(0), bench.int(1)), (Drive::Off, Drive::Off));
        bench.run(2 * MS);
        assert_eq!(bench.byte(0x4D), 0x00);
        bench.run(13 * MS);
        assert_eq!(bench.byte(0x4D), 0x80);
        for (reg, value) in [(0x02, 0x20), (0x03, 0), (0x08, 0), (0x39, 0), (0x2E, 0)] {
            assert_eq!(bench.byte(reg), value, "register {reg:#04x}");
        }
        bench.quiet();
    }
}

#[test]
fn a_new_rate_starts_the_clock_and_a_new_range_does_not() {
    let mut bench = Bench::started();
    bench.write(0x03, 0x03);
    bench.write(0x08, 0x01);
    bench.run(50 * MS);
    let before = bench.stamp();
    assert!(before > 40);
    bench.write(0x03, 0x23);
    bench.run(5 * MS);
    assert_eq!(bench.words(0x39), [4_096]);
    assert!(bench.stamp() >= before + 5, "the count goes on");
    bench.write(0x03, 0x24);
    bench.byte(0x2E);
    bench.run(MS);
    assert_eq!(bench.byte(0x2E), 0);
    // Off and on again, the count starts from 0. At 500 Hz the samples are 3 ms and 5 ms later.
    bench.write(0x08, 0x00);
    bench.write(0x08, 0x01);
    bench.run(6 * MS);
    assert_eq!(bench.stamp(), 2);
}

#[test]
fn it_draws_its_typical_current() {
    let mut bench = Bench::started();
    bench.write(0x03, 0x03);
    bench.write(0x04, 0x04);
    for (ctrl7, microamps) in [(0x01, 182.0), (0x02, 659.0), (0x03, 786.0)] {
        bench.write(0x08, ctrl7);
        assert!((bench.dev.draw().amps - microamps * 1e-6).abs() < 1e-9);
    }
    bench.write(0x03, 0x0F);
    bench.write(0x08, 0x01);
    assert!((bench.dev.draw().amps - 30e-6).abs() < 1e-9);
    bench.write(0x08, 0x00);
    assert_eq!(
        bench.dev.draw().amps,
        LOW_POWER_A,
        "both off at a low-power rate"
    );
    bench.write(0x08, 0x01);
    bench.write(0x02, 0x41);
    assert_eq!(bench.dev.draw().amps, POWER_DOWN_A);
    bench.byte(0x2E);
    bench.run(1000 * MS);
    assert_eq!(bench.byte(0x2E), 0, "powered down, it samples nothing");
}

#[test]
fn what_the_model_does_not_run_says_so() {
    for (reg, byte) in [
        (0x03, 0x83),
        (0x03, 0x43),
        (0x04, 0x83),
        (0x08, 0x04),
        (0x09, 0x01),
        (0x0A, 0x05),
        (0x0A, 0x0D),
        (0x14, 0x02),
    ] {
        let mut bench = Bench::started();
        bench.write(reg, byte);
        assert_eq!(
            bench.unmodeled,
            ["motion_access"],
            "{reg:#04x} = {byte:#04x}"
        );
    }
    // `aODR` 0 has no rate with the accelerometer alone, so it gives no samples.
    let mut bench = Bench::started();
    bench.write(0x08, 0x01);
    bench.run(100 * MS);
    assert_eq!(bench.byte(0x2E), 0);
    assert_eq!(bench.unmodeled, ["motion_access"]);
    // Drivers turn one sensor on after the other, and code 0 is a rate of both.
    let mut bench = Bench::started();
    bench.write(0x08, 0x01);
    bench.run(MS);
    bench.write(0x08, 0x03);
    bench.run(200 * MS);
    assert_eq!(bench.byte(0x2E), 0x03);
    bench.quiet();
    // Two registers in one write.
    let mut bench = Bench::started();
    bench.send(&[0x03, 0x03, 0x03]);
    assert_eq!(bench.read(0x03), [0x03, 0x00]);
    assert_eq!(bench.unmodeled, ["motion_access"]);
    let mut bench = Bench::started();
    bench.byte(0x17);
    assert_eq!(bench.unmodeled, ["motion_access"]);
}

/// Waveshare's component offers the bit as `QMI8658_ENABLE_AE`. The readings go on beside it.
#[test]
fn the_attitude_engine_says_so_by_name() {
    let mut bench = Bench::started();
    bench.write(0x03, 0x03);
    bench.write(0x04, 0x03);
    bench.write(0x08, 0x0B);
    assert_eq!(bench.unmodeled, ["attitude_engine"]);
    bench.run(200 * MS);
    assert_eq!(bench.words(0x39), [16_384]);
}

/// FastIMU writes FFh at its start, waits, and goes on.
#[test]
fn a_reset_value_that_does_nothing_says_nothing() {
    let mut bench = Bench::started();
    bench.write(0x03, 0x23);
    bench.write(0x60, 0xFF);
    assert!(bench.dev.awake());
    bench.run(100 * MS);
    assert_eq!(bench.byte(0x03), 0x23);
    bench.quiet();
}
