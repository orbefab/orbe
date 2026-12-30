//! "DS3231", 19-5170 Rev 10: the calendar in both hour modes, the user buffer, the alarms and
//! their masks, `INT/SQW`, the flags, the thermometer, and what a lost `VCC` and a lost cell do.

use orbe_model::{
    Cx, Device, Dir, Drive, Fields, I2cTarget, Inputs, Levels, Quantity, Readings, Time, Value,
};

use super::model::Ds3231;

const MS: u64 = 1_000_000_000;
const S: u64 = 1_000 * MS;
const CONTROL: u8 = 0x0E;
const STATUS: u8 = 0x0F;

/// 2026-03-14 09:26:53, a Saturday.
const PI_DAY: i64 = 1_773_480_413;

struct Bench {
    dev: Ds3231,
    now: u64,
    vcc: f64,
    cell: bool,
    celsius: f64,
    /// Each change of `INT/SQW`, true where it lets go.
    edges: Vec<(u64, bool)>,
    unmodeled: Vec<&'static str>,
}

impl Bench {
    /// On 5 V from t = 0 with its cell in, and with this time on it, or new.
    fn new(time: Option<i64>) -> Bench {
        let time = time.map(|time| ("time", Value::Int(time)));
        let mut bench = Bench {
            dev: Ds3231::new(&Fields::new(time.as_slice())).unwrap(),
            now: 0,
            vcc: 0.0,
            cell: true,
            celsius: 25.25,
            edges: Vec::new(),
            unmodeled: Vec::new(),
        };
        bench.power(5.0);
        bench
    }

    /// One whose registers hold these bytes from the seconds on.
    fn set(time: [u8; 7]) -> Bench {
        let mut bench = Bench::new(None);
        bench.write(0, &time);
        bench
    }

    fn cx(&self) -> Cx {
        Cx::new(Readings::NONE.with(Quantity::Temperature, self.celsius))
            .with_inputs(Inputs::NONE.with(0, f64::from(u8::from(self.cell))))
    }

    fn at(&self) -> Time {
        Time::from_ps(self.now)
    }

    fn power(&mut self, volts: f64) {
        self.vcc = volts;
        let mut cx = self.cx();
        let levels = [true, true, volts >= 2.3, volts >= 2.575];
        let at = self.at();
        self.dev.input(&mut cx, at, Levels::from_slice(&levels));
    }

    fn released(&self) -> bool {
        self.dev.drive().get(0) == Drive::Off
    }

    fn run(&mut self, ps: u64) {
        self.now += ps;
        let mut cx = self.cx();
        let mut was = self.released();
        while let Some(stop) = self.dev.run_until(&mut cx, self.at()) {
            if self.released() != was {
                was = !was;
                self.edges.push((stop.at.as_ps(), was));
            }
        }
        assert_eq!(self.released(), was, "only a stop moves the pin");
    }

    /// `bytes` into the registers from `reg` on, at one instant, then 1 us.
    fn write(&mut self, reg: u8, bytes: &[u8]) {
        assert!(self.dev.awake());
        let (mut cx, at) = (self.cx(), self.at());
        self.dev.start(&mut cx, at, Dir::Write);
        for &byte in [reg].iter().chain(bytes) {
            self.dev.write(&mut cx, at, byte);
        }
        self.unmodeled
            .extend(cx.every_unmodeled().map(|(feature, _)| feature));
        self.run(1_000_000);
    }

    fn read<const N: usize>(&mut self, reg: u8) -> [u8; N] {
        self.write(reg, &[]);
        let (mut cx, at) = (self.cx(), self.at());
        self.dev.start(&mut cx, at, Dir::Read);
        [(); N].map(|()| self.dev.read(&mut cx, at))
    }

    fn time(&mut self) -> [u8; 7] {
        self.read(0)
    }

    fn byte(&mut self, reg: u8) -> u8 {
        self.read::<1>(reg)[0]
    }

    /// Whether `INT/SQW` is low, once a second, for `seconds`.
    fn lows(&mut self, seconds: usize) -> Vec<bool> {
        (0..seconds)
            .map(|_| {
                self.run(S);
                !self.released()
            })
            .collect()
    }
}

#[test]
fn a_set_clock_counts_from_its_time_and_a_new_one_says_it_lost_its_power() {
    let mut set = Bench::new(Some(PI_DAY));
    assert_eq!(set.time(), [0x53, 0x26, 0x09, 6, 0x14, 0x03, 0x26]);
    assert_eq!(set.byte(STATUS) & 0x80, 0);
    set.run(7 * S);
    assert_eq!(set.time()[..2], [0x00, 0x27]);

    // "Power Control": 01/01/00 01 00:00:00, and the POR rows of both registers.
    let mut new = Bench::new(None);
    assert_eq!(new.time(), [0, 0, 0, 1, 1, 1, 0]);
    assert_eq!(new.read(CONTROL), [0x1C, 0x88]);
    // The flag stays until a 0 is written, and a 1 does not set it.
    new.run(5 * S);
    assert_eq!(new.byte(0), 0x05);
    new.write(STATUS, &[0x08]);
    new.write(STATUS, &[0x8B]);
    assert_eq!(new.byte(STATUS), 0x08);
}

#[test]
fn the_calendar_rolls_over_in_both_hour_modes() {
    for (from, to) in [
        // 24 hours: a minute, an hour, a day, a week.
        (
            [0x59, 0x09, 0x09, 7, 9, 1, 0x26],
            [0, 0x10, 0x09, 7, 9, 1, 0x26],
        ),
        (
            [0x59, 0x59, 0x19, 2, 9, 1, 0x26],
            [0, 0, 0x20, 2, 9, 1, 0x26],
        ),
        (
            [0x59, 0x59, 0x23, 7, 9, 1, 0x26],
            [0, 0, 0, 1, 0x10, 1, 0x26],
        ),
        // 12 hours: 9 to 10, 11 AM to 12 PM, 12 PM to 1 PM, 11 PM to 12 AM, 12 AM to 1 AM.
        (
            [0x59, 0x59, 0x49, 1, 9, 1, 0x26],
            [0, 0, 0x50, 1, 9, 1, 0x26],
        ),
        (
            [0x59, 0x59, 0x51, 1, 9, 1, 0x26],
            [0, 0, 0x72, 1, 9, 1, 0x26],
        ),
        (
            [0x59, 0x59, 0x72, 1, 9, 1, 0x26],
            [0, 0, 0x61, 1, 9, 1, 0x26],
        ),
        (
            [0x59, 0x59, 0x71, 1, 9, 1, 0x26],
            [0, 0, 0x52, 2, 0x10, 1, 0x26],
        ),
        (
            [0x59, 0x59, 0x52, 1, 9, 1, 0x26],
            [0, 0, 0x41, 1, 9, 1, 0x26],
        ),
        // The ends of months, February in and out of a leap year, and 2000, a leap year.
        (
            [0x59, 0x59, 0x23, 1, 0x30, 4, 0x26],
            [0, 0, 0, 2, 1, 5, 0x26],
        ),
        (
            [0x59, 0x59, 0x23, 1, 0x30, 1, 0x26],
            [0, 0, 0, 2, 0x31, 1, 0x26],
        ),
        (
            [0x59, 0x59, 0x23, 1, 0x28, 2, 0x26],
            [0, 0, 0, 2, 1, 3, 0x26],
        ),
        (
            [0x59, 0x59, 0x23, 1, 0x28, 2, 0x28],
            [0, 0, 0, 2, 0x29, 2, 0x28],
        ),
        (
            [0x59, 0x59, 0x23, 1, 0x29, 2, 0x28],
            [0, 0, 0, 2, 1, 3, 0x28],
        ),
        ([0x59, 0x59, 0x23, 1, 0x28, 2, 0], [0, 0, 0, 2, 0x29, 2, 0]),
        // The year, and the century bit both ways.
        (
            [0x59, 0x59, 0x23, 5, 0x31, 0x12, 0x26],
            [0, 0, 0, 6, 1, 1, 0x27],
        ),
        (
            [0x59, 0x59, 0x23, 5, 0x31, 0x12, 0x99],
            [0, 0, 0, 6, 1, 0x81, 0],
        ),
        (
            [0x59, 0x59, 0x23, 5, 0x31, 0x92, 0x99],
            [0, 0, 0, 6, 1, 1, 0],
        ),
    ] {
        let mut bench = Bench::set(from);
        assert_eq!(bench.time(), from);
        bench.run(S);
        assert_eq!(bench.time(), to, "after {from:02x?}");
    }
}

#[test]
fn a_date_is_right_across_a_century() {
    for (time, want) in [
        (946_684_800, [0, 0, 0, 6, 1, 1, 0]),
        (1_709_251_199, [0x59, 0x59, 0x23, 4, 0x29, 2, 0x24]),
        (1_767_225_600, [0, 0, 0, 4, 1, 1, 0x26]),
        (4_102_444_799, [0x59, 0x59, 0x23, 4, 0x31, 0x12, 0x99]),
    ] {
        assert_eq!(Bench::new(Some(time)).time(), want);
    }
}

#[test]
fn a_read_is_of_one_instant_and_the_seconds_restart_the_count() {
    let mut bench = Bench::set([0x59, 0x59, 0x23, 1, 0x31, 0x12, 0x26]);
    bench.write(0, &[]);
    let (mut cx, at) = (bench.cx(), bench.at());
    bench.dev.start(&mut cx, at, Dir::Read);
    let seconds = bench.dev.read(&mut cx, at);
    bench.run(S);
    let at = bench.at();
    // The second rolled over inside the read, which goes on from the buffer.
    let rest = [(); 6].map(|()| bench.dev.read(&mut cx, at));
    assert_eq!((seconds, rest), (0x59, [0x59, 0x23, 1, 0x31, 0x12, 0x26]));
    // The pointer wraps from 12h to 00h, where the buffer takes the time of that moment.
    let wrapped: [u8; 13] = [(); 13].map(|()| bench.dev.read(&mut cx, at));
    assert_eq!(wrapped[12], 0);
    assert_eq!(
        [(); 6].map(|()| bench.dev.read(&mut cx, at)),
        [0, 0, 2, 1, 1, 0x27]
    );

    // 0.7 s into a second, a write of the seconds begins a whole one.
    bench.run(700 * MS);
    bench.write(0, &[0x10]);
    bench.run(999 * MS);
    assert_eq!(bench.byte(0), 0x10);
    bench.run(MS);
    assert_eq!(bench.byte(0), 0x11);
}

#[test]
fn each_mask_of_alarm_1_fires_when_it_should() {
    // Monday the 9th, 08:59:58. `A1M4` to `A1M1`, and `DY/DT`, as Table 2 lists them.
    let start = [0x58, 0x59, 0x08, 1, 9, 1, 0x26];
    for (alarm, fires, stays) in [
        // Once a second.
        ([0x80, 0x80, 0x80, 0x80], vec![1, 2, 3], vec![]),
        // At second 01, at 00:01 past each hour, at 09:00:01.
        ([0x01, 0x80, 0x80, 0x80], vec![3], vec![1, 2, 4]),
        ([0x01, 0x00, 0x80, 0x80], vec![3], vec![1, 2, 4]),
        ([0x01, 0x00, 0x09, 0x80], vec![3], vec![1, 2, 4]),
        // On the 9th, and on a Monday, day 1.
        ([0x01, 0x00, 0x09, 0x09], vec![3], vec![1, 2, 4]),
        ([0x01, 0x00, 0x09, 0x41], vec![3], vec![1, 2, 4]),
        // Another hour, date and day.
        ([0x01, 0x00, 0x10, 0x80], vec![], vec![1, 2, 3, 4]),
        ([0x01, 0x00, 0x09, 0x10], vec![], vec![1, 2, 3, 4]),
        ([0x01, 0x00, 0x09, 0x42], vec![], vec![1, 2, 3, 4]),
    ] {
        let mut bench = Bench::set(start);
        bench.write(0x07, &alarm);
        for second in 1..=4 {
            bench.write(STATUS, &[0]);
            bench.run(S);
            let flags = bench.byte(STATUS) & 0b11;
            assert!(
                !fires.contains(&second) || flags == 1,
                "{alarm:02x?} at {second}"
            );
            assert!(
                !stays.contains(&second) || flags == 0,
                "{alarm:02x?} at {second}"
            );
        }
    }
}

#[test]
fn alarm_2_fires_on_a_whole_minute() {
    let start = [0x58, 0x59, 0x08, 1, 9, 1, 0x26];
    for (alarm, fires) in [
        ([0x80, 0x80, 0x80], true),
        ([0x00, 0x80, 0x80], true),
        ([0x00, 0x09, 0x80], true),
        ([0x00, 0x09, 0x09], true),
        ([0x00, 0x09, 0x41], true),
        ([0x01, 0x80, 0x80], false),
        ([0x00, 0x08, 0x80], false),
        ([0x00, 0x09, 0x42], false),
    ] {
        let mut bench = Bench::set(start);
        bench.write(0x0B, &alarm);
        bench.run(S);
        assert_eq!(bench.byte(STATUS) & 0b11, 0, "{alarm:02x?}");
        bench.run(S);
        assert_eq!(
            bench.byte(STATUS) & 0b11,
            if fires { 2 } else { 0 },
            "{alarm:02x?}"
        );
    }
}

#[test]
fn an_alarm_pulls_int_low_until_its_flag_is_cleared() {
    let mut bench = Bench::new(Some(PI_DAY));
    bench.write(0x07, &[0x55, 0x80, 0x80, 0x80]);
    // The flag alone does not move the pin. Its enable bit does, and so does the flag after it.
    bench.run(3 * S);
    assert_eq!(bench.byte(STATUS) & 1, 1);
    assert!(bench.released());
    bench.write(CONTROL, &[0b101]);
    assert!(!bench.released());
    bench.write(STATUS, &[0]);
    assert!(bench.released());
    bench.edges.clear();
    bench.run(62 * S);
    assert_eq!(
        bench.edges,
        [(62 * S, false)],
        "09:27:55 is 62 s after 09:26:53"
    );
}

#[test]
fn the_square_wave_has_the_four_rates_and_falls_with_the_second() {
    let mut bench = Bench::new(Some(PI_DAY));
    for (bits, hz) in [(0, 1), (0x08, 1_024), (0x10, 4_096), (0x18, 8_192)] {
        bench.write(CONTROL, &[bits]);
        bench.run(S - bench.now % S);
        bench.edges.clear();
        bench.run(S);
        let from = bench.now - S;
        assert_eq!(bench.edges.len(), 2 * hz, "{hz} Hz");
        assert_eq!(bench.edges[0], (from + S / (2 * hz as u64), true));
        assert_eq!(bench.edges[2 * hz - 1], (from + S, false));
    }
    // "The 1Hz square-wave output transitions high 500ms after the seconds data transfer."
    bench.write(CONTROL, &[0]);
    bench.run(300 * MS);
    bench.edges.clear();
    let at = bench.now;
    bench.write(0, &[0]);
    bench.run(S);
    assert_eq!(bench.edges[..2], [(at + 500 * MS, true), (at + S, false)]);
    bench.write(CONTROL, &[0x1C]);
    assert!(bench.released());
}

#[test]
fn it_measures_at_the_start_each_64_s_and_when_asked() {
    let mut set = Bench::new(Some(PI_DAY));
    // "00011001 01b = +25.25°C"
    assert_eq!(set.read(0x11), [0b0001_1001, 0b0100_0000]);
    set.celsius = -10.6;
    set.run(60 * S);
    assert_eq!(set.byte(0x11), 25);
    set.run(5 * S);
    // -10.5, the nearest quarter.
    assert_eq!(set.read(0x11), [0b1111_0101, 0b1000_0000]);

    set.celsius = 40.0;
    set.write(CONTROL, &[0x3C]);
    assert_eq!(set.read(CONTROL), [0x3C, 0x08], "`BSY` comes 2 ms later");
    set.run(3 * MS);
    assert_eq!(set.read(CONTROL), [0x3C, 0x0C]);
    set.run(125 * MS);
    assert_eq!(set.read::<4>(CONTROL), [0x1C, 0x08, 0, 40]);

    // A new chip reads 0 °C until its first conversion, 2 s after its supply.
    let mut new = Bench::new(None);
    new.run(2 * S);
    assert_eq!(new.byte(0x11), 0);
    new.run(200 * MS);
    assert_eq!(new.byte(0x11), 25);
}

#[test]
fn it_counts_on_its_cell_and_starts_over_without_it() {
    let mut bench = Bench::new(Some(PI_DAY));
    bench.write(0x07, &[0x55, 0x80, 0x80, 0x80]);
    bench.write(CONTROL, &[0b101]);
    bench.power(0.0);
    assert!(!bench.dev.awake());
    // An alarm in the dark sets its flag. The pin follows once `VCC` is back, since `BBSQW` is 0.
    assert_eq!(bench.lows(7), [false; 7]);
    bench.power(5.0);
    bench.run(1_000);
    assert!(!bench.released());
    assert_eq!(bench.time()[..2], [0x00, 0x27]);
    assert_eq!(
        bench.byte(STATUS),
        0x09,
        "no oscillator stop, and the alarm"
    );

    // The cell alone comes out and goes back in with `VCC` up, and nothing changes.
    bench.cell = false;
    bench.run(S);
    bench.cell = true;
    bench.run(S);
    assert_eq!(bench.byte(0), 0x02);

    bench.power(0.0);
    bench.run(S);
    bench.cell = false;
    bench.run(S);
    bench.cell = true;
    bench.run(100 * S);
    assert!(bench.released());
    bench.power(5.0);
    assert_eq!(bench.time(), [0, 0, 0, 1, 1, 1, 0]);
    assert_eq!(bench.read(CONTROL), [0x1C, 0x88]);
}

#[test]
fn the_battery_bits_choose_what_runs_on_the_cell() {
    // `BBSQW` keeps the alarm on `INT` below the power-fail voltage.
    let mut bench = Bench::new(Some(PI_DAY));
    bench.write(0x07, &[0x55, 0x80, 0x80, 0x80]);
    bench.write(CONTROL, &[0b0100_0101]);
    bench.power(0.0);
    assert_eq!(bench.lows(4), [false, true, true, true]);

    // Between 2.3 V and 2.575 V the chip answers, and `INT` needs `BBSQW` too.
    bench.power(2.4);
    assert!(bench.dev.awake() && !bench.released());
    bench.write(CONTROL, &[0b101]);
    assert!(bench.released());

    // `EOSC` stops the clock on the cell, and the flag says so.
    bench.write(CONTROL, &[0x84]);
    let before = bench.time();
    bench.power(0.0);
    bench.run(100 * S);
    bench.power(5.0);
    assert_eq!(bench.time(), before);
    assert_eq!(bench.byte(STATUS) & 0x80, 0x80);
}

#[test]
fn the_32_khz_output_warns_when_a_sketch_turns_it_on() {
    let mut bench = Bench::new(Some(PI_DAY));
    // A driver that clears a flag writes the bit back as it read it.
    bench.write(STATUS, &[0x08]);
    bench.write(STATUS, &[0x00]);
    assert!(bench.unmodeled.is_empty());
    bench.write(STATUS, &[0x08]);
    assert_eq!(bench.unmodeled, ["output_32khz"]);
}

#[test]
fn a_run_split_anywhere_is_the_same_run() {
    let script = |limits: &[u64]| {
        let mut bench = Bench::new(Some(PI_DAY));
        let to = |bench: &mut Bench, end: u64| {
            for &limit in limits.iter().filter(|&&limit| limit < end) {
                if limit > bench.now {
                    bench.run(limit - bench.now);
                }
            }
            bench.run(end - bench.now);
        };
        bench.write(CONTROL, &[0]);
        to(&mut bench, 3 * S);
        bench.write(0x07, &[0x80; 4]);
        bench.write(CONTROL, &[0b0100_0101]);
        to(&mut bench, 5 * S);
        bench.power(0.0);
        to(&mut bench, 6 * S + 7);
        bench.write_flags_after_power();
        bench.cell = false;
        to(&mut bench, 8 * S);
        bench.power(0.0);
        to(&mut bench, 9 * S);
        bench.power(5.0);
        to(&mut bench, 75 * S);
        (bench.edges.clone(), bench.dev.clone())
    };
    let whole = script(&[]);
    let mut limits: Vec<u64> = (whole.0.iter())
        .flat_map(|&(at, _)| [at - 1, at, at + 1])
        .collect();
    assert_eq!(whole, script(&limits));
    limits = (1..700).map(|k| k * 107 * MS).collect();
    assert_eq!(whole, script(&limits));
}

impl Bench {
    fn write_flags_after_power(&mut self) {
        self.power(5.0);
        self.write(STATUS, &[0]);
    }
}
