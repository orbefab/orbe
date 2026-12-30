//! What the public drivers ask of a CST9217: its start, the information block, one finger's
//! report, its interrupt, sleep and reset.

use orbe_model::{
    Ack, Cx, Device, Dir, Drive, Event, Fields, I2cTarget, Levels, Readings, Time, Value,
};

use super::model::{BOOT_PS, Cst9217, INT_PULSE_PS, SCAN_PS, START_PS};

const MS: u64 = 1_000_000_000;
const LINES: [bool; 5] = [true; 5];
const RST: usize = 3;
const VCC: usize = 4;

struct Bench {
    dev: Cst9217,
    now: u64,
    levels: [bool; 5],
    /// Each fall of INT.
    calls: Vec<u64>,
    warned: Vec<&'static str>,
}

impl Bench {
    fn new(levels: [bool; 5]) -> Bench {
        let mut bench = Bench {
            dev: Cst9217::new(&Fields::NONE).unwrap(),
            now: 0,
            levels,
            calls: Vec::new(),
            warned: Vec::new(),
        };
        bench.wire(RST, levels[RST]);
        bench
    }

    /// Started, and in the information mode the drivers leave it in.
    fn ready() -> Bench {
        let mut bench = Bench::new(LINES);
        bench.run(START_PS + MS);
        assert_eq!(bench.calls, [START_PS + 1]);
        bench.calls.clear();
        bench.write(&[0xD1, 0x01]);
        bench.run(SCAN_PS - MS);
        bench
    }

    fn call<T>(&mut self, make: impl FnOnce(&mut Cst9217, &mut Cx, Time) -> T) -> T {
        let mut cx = Cx::new(Readings::NONE);
        let made = make(&mut self.dev, &mut cx, Time::from_ps(self.now));
        assert_eq!(cx.broken(), None);
        self.warned
            .extend(cx.every_unmodeled().map(|(feature, _)| feature));
        made
    }

    /// Runs for `ps` more.
    fn run(&mut self, ps: u64) {
        let limit = self.now + ps;
        loop {
            let was = self.int();
            let stop = self.call(|dev, cx, _| dev.run_until(cx, Time::from_ps(limit)));
            let Some(stop) = stop else { break };
            self.now = stop.at.as_ps();
            if !was && self.int() {
                self.calls.push(self.now);
            }
        }
        self.now = limit;
    }

    /// Whether INT is low.
    fn int(&self) -> bool {
        let [int, rst] = [Drive::Low, Drive::PullUp];
        self.dev.drive() == orbe_model::Drives::new([int, rst])
    }

    fn wire(&mut self, line: usize, high: bool) {
        self.levels[line] = high;
        let levels = self.levels;
        self.call(|dev, cx, at| dev.input(cx, at, Levels::from_slice(&levels)));
    }

    fn finger(&mut self, x: i64, y: i64, down: bool) {
        let fields = [
            ("x", Value::Int(x)),
            ("y", Value::Int(y)),
            ("down", Value::Bool(down)),
        ];
        let event = Event::Declared {
            name: "touch",
            fields: Fields::new(&fields),
        };
        self.call(|dev, cx, at| dev.event(cx, at, event));
    }

    fn write(&mut self, bytes: &[u8]) {
        assert_eq!(self.acked(bytes), bytes.len());
    }

    /// How many of `bytes` the chip takes, up to the first it leaves.
    fn acked(&mut self, bytes: &[u8]) -> usize {
        assert!(self.dev.awake(), "it does not answer");
        self.call(|dev, cx, at| {
            dev.start(cx, at, Dir::Write);
            let taken = (bytes.iter())
                .take_while(|&&byte| dev.write(cx, at, byte) == Ack::Yes)
                .count();
            dev.stop(cx, at);
            taken
        })
    }

    fn read<const N: usize>(&mut self, register: u16) -> [u8; N] {
        self.write(&register.to_be_bytes());
        self.call(|dev, cx, at| {
            dev.start(cx, at, Dir::Read);
            let bytes = std::array::from_fn(|_| dev.read(cx, at));
            dev.stop(cx, at);
            bytes
        })
    }

    fn report(&mut self) -> [u8; 7] {
        self.read(0xD000)
    }
}

const NONE: [u8; 7] = [0, 0, 0, 0, 0, 0, 0xAB];

#[test]
fn it_answers_once_it_has_started_and_says_what_it_is() {
    let mut bench = Bench::new(LINES);
    bench.run(BOOT_PS - 1);
    assert!(!bench.dev.awake());
    bench.run(1);
    bench.write(&[0xD1, 0x01]);
    // SensorLib's and Waveshare's reads.
    let [low, high] = 466u16.to_le_bytes();
    assert_eq!(bench.read(0xD1F8), [low, high, low, high]);
    assert_eq!(bench.read::<4>(0xD1FC)[2..], [0xCA, 0xCA]);
    assert_eq!(bench.read::<4>(0xD204)[2..], [0x17, 0x92]);
    assert_ne!(bench.read::<8>(0xD208)[..4], [0xA5; 4]);
    assert_eq!(bench.report(), NONE);
    assert_eq!(bench.read::<30>(0xD000)[7..], [0; 23], "ESPHome's read");
    assert!(bench.warned.is_empty(), "{:?}", bench.warned);
    // Waveshare sends the command again as data. NuttX goes on to the normal mode.
    bench.write(&[0xD1, 0x01, 0xD1, 0x01]);
    bench.write(&[0xD1, 0x09]);
    assert!(bench.warned.is_empty(), "{:?}", bench.warned);
    assert_eq!(bench.read::<4>(0xD1FC), [0; 4], "it reads in one mode");
    assert_eq!(bench.warned, ["touch_access"]);
}

/// The Sheet's section 10.5: INT falls once after power-on and after a reset, finger or not.
#[test]
fn it_calls_once_when_it_has_started_and_scans_from_then_on() {
    for down in [false, true] {
        let mut bench = Bench::new(LINES);
        bench.finger(8, 9, down);
        bench.run(START_PS + 1);
        assert_eq!(bench.calls, [START_PS + 1]);
        assert!(bench.int(), "INT is low right after the fall");
        assert_eq!(bench.report(), NONE, "it has not scanned");
        bench.run(INT_PULSE_PS - 1);
        assert!(bench.int(), "INT stays low through its 1 ms pulse");
        bench.run(1);
        assert!(!bench.int(), "INT releases after INT_PULSE_PS");
        bench.run(35 * MS - INT_PULSE_PS);
        let scans = [1, 2, 3].map(|scan| START_PS + scan * SCAN_PS + 1);
        assert_eq!(bench.calls[1..], scans[..if down { 3 } else { 0 }]);
    }
}

#[test]
fn a_finger_is_a_report_at_each_scan_and_its_lift_one_more() {
    let mut bench = Bench::ready();
    let start = bench.now;
    bench.run(4 * MS);
    bench.finger(0x1D1, 0x0A3, true);
    bench.run(6 * MS - 1);
    assert_eq!(bench.report(), NONE, "no scan has seen it yet");
    bench.run(20 * MS);
    assert_eq!(bench.report(), [0x06, 0x1D, 0x0A, 0x13, 0, 1, 0xAB]);
    bench.finger(0, 0, false);
    bench.run(30 * MS);
    assert_eq!(bench.report(), [0x00, 0x1D, 0x0A, 0x13, 0, 1, 0xAB]);
    let scans = [1, 2, 3].map(|scan| start + scan * SCAN_PS + 1);
    assert_eq!(bench.calls, scans, "INT falls 1 ps after each");
    assert!(!bench.int());
}

#[test]
fn a_press_between_two_scans_is_missed_and_one_as_long_as_a_scan_never_is() {
    for phase in 0..10 {
        let mut bench = Bench::ready();
        bench.run(phase * MS + MS / 2);
        bench.finger(9, 9, true);
        bench.run(MS / 4);
        bench.finger(9, 9, false);
        bench.run(20 * MS);
        assert_eq!((bench.calls.len(), bench.report()), (0, NONE), "{phase}");
        bench.finger(9, 9, true);
        bench.run(SCAN_PS);
        assert_eq!(bench.report()[0], 0x06, "{phase}");
        bench.finger(9, 9, false);
        bench.run(SCAN_PS);
        assert_eq!((bench.calls.len(), bench.report()[0]), (2, 0), "{phase}");
    }
}

/// `ABh` in the first byte says the host has read this report.
#[test]
fn a_read_report_is_marked_until_the_next() {
    let mut bench = Bench::ready();
    bench.finger(1, 2, true);
    bench.run(SCAN_PS);
    assert_eq!(bench.report()[0], 0x06);
    bench.write(&[0xD0, 0x00, 0xAB]);
    assert_eq!(bench.report(), [0xAB, 0, 0, 0x12, 0, 1, 0xAB]);
    bench.run(SCAN_PS);
    assert_eq!(bench.report()[0], 0x06);
    // A report with the same bytes lands between the read and its mark, so it stays to be read,
    // and a read of another register does not count.
    bench.run(SCAN_PS);
    bench.read::<4>(0xD1F8);
    bench.write(&[0xD0, 0x00, 0xAB]);
    assert_eq!(bench.report()[0], 0x06);
    // So does the lift.
    bench.finger(1, 2, false);
    bench.run(SCAN_PS);
    bench.write(&[0xD0, 0x00, 0xAB]);
    assert_eq!(bench.report()[0], 0x00);
    bench.write(&[0xD0, 0x00, 0xAB]);
    assert_eq!(bench.report()[0], 0xAB);
    assert!(bench.warned.is_empty());
}

#[test]
fn a_reset_clears_the_chip_and_finds_the_finger_still_there() {
    let mut bench = Bench::ready();
    bench.finger(300, 301, true);
    bench.run(SCAN_PS + 2);
    assert!(bench.int());
    bench.wire(RST, false);
    assert!(!bench.dev.awake());
    bench.run(1);
    assert!(!bench.int(), "INT lets go 1 ps later");
    bench.run(50 * MS);
    bench.wire(RST, true);
    let from = bench.now;
    bench.run(BOOT_PS);
    assert_eq!(bench.report(), NONE);
    bench.run(START_PS - BOOT_PS + SCAN_PS);
    assert_eq!(bench.report()[..4], [0x06, 18, 18, 0xCD]);
    bench.run(1);
    let start = from + START_PS;
    assert_eq!(bench.calls[1..], [start + 1, start + SCAN_PS + 1]);
}

#[test]
fn asleep_it_neither_reports_nor_calls_until_a_reset() {
    let mut bench = Bench::ready();
    // SensorLib's way in: a mode it checks, the information mode, then sleep.
    for mode in [0x1E, 0x01] {
        bench.write(&[0xD1, mode]);
        assert_eq!(bench.read::<4>(0x0002)[1], mode);
    }
    bench.write(&[0xD1, 0x05]);
    bench.finger(5, 5, true);
    bench.run(100 * MS);
    // Not the report's address, nor another command.
    assert_eq!(bench.acked(&[0xD0, 0x00]), 0);
    assert_eq!(bench.acked(&[0xD1, 0x01]), 1);
    assert!(bench.calls.is_empty());
    bench.wire(RST, false);
    bench.run(MS);
    bench.wire(RST, true);
    bench.run(START_PS + SCAN_PS + 1);
    assert_eq!(bench.report()[0], 0x06);
    assert_eq!(bench.calls.len(), 2);
    assert!(bench.warned.is_empty());
}

/// Espressif's driver wakes a CST9220 with the normal mode's command.
#[test]
fn the_normal_mode_s_command_wakes_it() {
    for lifted in [false, true] {
        let mut bench = Bench::ready();
        bench.finger(5, 6, true);
        bench.run(SCAN_PS);
        bench.write(&[0xD1, 0x05]);
        if lifted {
            bench.finger(5, 6, false);
        }
        bench.run(100 * MS);
        assert_eq!(bench.calls.len(), 1);
        bench.write(&[0xD1, 0x09]);
        assert_eq!(bench.read::<4>(0x0002)[1], 0x09);
        let from = bench.now;
        bench.run(SCAN_PS + 1);
        assert_eq!(bench.calls[1..], [from + SCAN_PS + 1]);
        assert_eq!(bench.report()[0], if lifted { 0 } else { 0x06 });
        assert!(bench.warned.is_empty());
    }
}

#[test]
fn what_the_model_does_not_have_warns() {
    let write = |bytes: &[u8]| {
        let mut bench = Bench::ready();
        bench.write(bytes);
        bench.warned
    };
    // The factory, raw and gesture modes, the bootloader, and a report no driver writes.
    for bytes in [
        &[0xD1, 0x14][..],
        &[0xD1, 0x0A],
        &[0xD1, 0x02],
        &[0xA0, 0x01, 0xAA],
        &[0xD0, 0x00, 0x00],
    ] {
        assert_eq!(write(bytes), ["touch_access"], "{bytes:02X?}");
    }
    for register in [0xD040, 0xD1F4, 0xA002, 0x0009] {
        let mut bench = Bench::ready();
        assert_eq!(bench.read(register), [0], "{register:04X}");
        assert_eq!(bench.warned, ["touch_access"], "{register:04X}");
    }
}

#[test]
fn without_a_supply_it_does_nothing_and_a_new_supply_starts_it_afresh() {
    let mut bench = Bench::new([true, true, true, true, false]);
    bench.finger(7, 7, true);
    bench.run(100 * MS);
    assert!(!bench.dev.awake() && !bench.int());
    bench.wire(VCC, true);
    bench.run(START_PS + SCAN_PS + 2);
    assert!(bench.dev.awake() && bench.int());
    bench.write(&[0xD1, 0x01]);
    bench.wire(VCC, false);
    assert!(!bench.dev.awake());
    bench.run(MS);
    assert!(!bench.int());
    bench.wire(VCC, true);
    bench.run(BOOT_PS);
    assert_eq!(bench.read::<2>(0x0002), [0, 0], "its mode is gone");
    assert_eq!(bench.report(), NONE);
}

#[test]
fn a_run_split_into_calls_is_the_same_run() {
    let run = |step: u64| {
        let mut bench = Bench::new(LINES);
        bench.finger(3, 4, true);
        for _ in 0..150 * MS / step {
            bench.run(step);
        }
        (bench.calls, bench.dev)
    };
    let whole = run(150 * MS);
    assert_eq!(whole.0.len(), 5);
    for step in [MS / 100, MS / 10, 5 * MS] {
        assert_eq!(run(step), whole, "{step}");
    }
}
