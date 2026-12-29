//! AXP2101 Datasheet V1.4: the start and the stop, the power key, the ADC, the charger, the gauge's
//! interrupts, and the warnings for what the model does not run.

use orbe_model::{
    Cx, Device, Dir, Drive, Fields, I2cTarget, Inputs, Levels, Quantity, Readings, Time, Value,
};

use super::model::{Axp2101, RAILS};

const MS: u64 = 1_000_000_000;

/// The outputs after `SDA`, by their place.
const FROM_VBUS: usize = 0;
const FROM_BAT: usize = 1;
const DCDC1: usize = 2;
const ALDO1: usize = 3;
const IRQ: usize = 5;
const PWROK: usize = 6;

/// `DCDC1` and `ALDO1` at 3.3 V and on, and `ALDO3` at 3.0 V and off.
fn device() -> Axp2101 {
    let mut params: Vec<_> = (RAILS.iter())
        .map(|rail| {
            let mv = match rail.name {
                "DCDC1" | "ALDO1" => 3300,
                "ALDO3" => 3000,
                _ => rail.lowest(),
            };
            (rail.name, Value::Int(mv))
        })
        .collect();
    params.push(("on", Value::Int(0b10_0001)));
    Axp2101::new(&Fields::new(&params)).unwrap()
}

struct Bench {
    dev: Axp2101,
    now: u64,
    vbus: f64,
    bat: f64,
    /// Its capacitor holds it until the outputs change.
    vsys: f64,
    key: bool,
    percent: f64,
    celsius: f64,
    /// Each stop's outputs, when they changed.
    seen: Vec<(u64, [Drive; 8])>,
    unmodeled: Vec<&'static str>,
}

impl Bench {
    fn new(vbus: f64, bat: f64) -> Bench {
        let mut bench = Bench {
            dev: device(),
            now: 0,
            vbus,
            bat,
            vsys: 0.0,
            key: false,
            percent: 80.0,
            celsius: 25.0,
            seen: Vec::new(),
            unmodeled: Vec::new(),
        };
        bench.pins();
        bench
    }

    /// Running, with every interrupt cleared.
    fn on(vbus: f64, bat: f64) -> Bench {
        let mut bench = Bench::new(vbus, bat);
        bench.run(1);
        if vbus < 3.9 {
            bench.hold(600);
        }
        bench.run(200);
        for reg in [0x48, 0x49, 0x4A] {
            bench.write(reg, 0xFF);
        }
        assert_eq!(bench.out(PWROK), Drive::Off);
        bench
    }

    fn cx(&self) -> Cx {
        Cx::new(Readings::NONE.with(Quantity::Temperature, self.celsius))
            .with_inputs(Inputs::NONE.with(0, self.percent / 100.0))
    }

    fn out(&self, k: usize) -> Drive {
        self.dev.drive().get(k)
    }

    fn fed(&self) -> f64 {
        let from = |k, volts| {
            if self.out(k) == Drive::High {
                volts
            } else {
                0.0
            }
        };
        f64::max(from(FROM_VBUS, self.vbus), from(FROM_BAT, self.bat))
    }

    /// The levels of its watches now.
    fn pins(&mut self) {
        let vsys = self.vsys > 2.6;
        let levels = [
            true,
            true,
            vsys,
            self.vbus > 3.8,
            self.bat > 2.45,
            vsys && !self.key,
        ];
        let mut cx = self.cx();
        self.dev.input(
            &mut cx,
            Time::from_ps(self.now),
            Levels::from_slice(&levels),
        );
    }

    fn set(&mut self, change: impl FnOnce(&mut Bench)) {
        change(self);
        self.pins();
    }

    fn run(&mut self, ms: u64) {
        self.run_ps(ms * MS);
    }

    fn run_ps(&mut self, ps: u64) {
        let to = self.now + ps;
        while self.now < to {
            let mut cx = self.cx();
            let Some(stop) = self.dev.run_until(&mut cx, Time::from_ps(to)) else {
                self.now = to;
                break;
            };
            self.now = stop.at.as_ps();
            let volts = [self.bat, self.vbus, self.vsys];
            if stop.sample {
                self.dev.sample(&mut cx, stop.at, &volts);
            }
            let out = [0, 1, 2, 3, 4, 5, 6, 7].map(|k| self.out(k));
            if self.seen.last().is_none_or(|(_, was)| *was != out) {
                self.seen.push((self.now, out));
                self.vsys = self.fed();
                self.pins();
            }
        }
    }

    fn hold(&mut self, ms: u64) {
        self.set(|bench| bench.key = true);
        self.run(ms);
        self.set(|bench| bench.key = false);
        self.run(20);
    }

    fn write(&mut self, reg: u8, byte: u8) {
        let mut cx = self.cx();
        let at = Time::from_ps(self.now);
        self.dev.start(&mut cx, at, Dir::Write);
        self.dev.write(&mut cx, at, reg);
        self.dev.write(&mut cx, at, byte);
        self.dev.stop(&mut cx, at);
        (self.unmodeled).extend(cx.every_unmodeled().map(|(feature, _)| feature));
        self.run_ps(1_000);
    }

    fn read<const N: usize>(&mut self, reg: u8) -> [u8; N] {
        let mut cx = self.cx();
        let at = Time::from_ps(self.now);
        self.dev.start(&mut cx, at, Dir::Write);
        self.dev.write(&mut cx, at, reg);
        self.dev.start(&mut cx, at, Dir::Read);
        let bytes = [(); N].map(|()| self.dev.read(&mut cx, at));
        self.dev.stop(&mut cx, at);
        (self.unmodeled).extend(cx.every_unmodeled().map(|(feature, _)| feature));
        bytes
    }

    fn byte(&mut self, reg: u8) -> u8 {
        self.read::<1>(reg)[0]
    }

    fn word(&mut self, reg: u8) -> u16 {
        u16::from_be_bytes(self.read(reg)) & 0x3FFF
    }

    fn milliamps(&self) -> f64 {
        (self.dev.draw().amps * 1000.0).round()
    }

    /// When output `k` last came to do `drive`, in ms.
    fn when(&self, k: usize, drive: Drive) -> f64 {
        let is = |k: usize, at: usize| self.seen[at].1[k] == drive;
        let at = (0..self.seen.len()).rfind(|&at| is(k, at) && (at == 0 || !is(k, at - 1)));
        self.seen[at.expect("the output did that")].0 as f64 / MS as f64
    }
}

#[test]
fn each_rail_s_codes_are_the_sheet_s() {
    let codes = |name: &str, volts: &[i64]| {
        let rail = RAILS.iter().find(|rail| rail.name == name).unwrap();
        volts.iter().map(|&mv| rail.code(mv)).collect::<Vec<_>>()
    };
    let is = |codes: &[u8]| codes.iter().map(|&code| Some(code)).collect::<Vec<_>>();
    assert_eq!(codes("DCDC1", &[1500, 3300, 3400]), is(&[0, 18, 19]));
    assert_eq!(
        codes("DCDC2", &[500, 900, 1200, 1220, 1540]),
        is(&[0, 40, 0x46, 0x47, 0x57])
    );
    assert_eq!(codes("DCDC4", &[1800, 1840]), is(&[100, 102]));
    assert_eq!(codes("DCDC5", &[1200, 1400, 3700]), is(&[0x19, 0, 23]));
    assert_eq!(codes("ALDO1", &[500, 3300, 3500]), is(&[0, 28, 30]));
    assert_eq!(codes("CPUSLDO", &[1200, 1400]), is(&[14, 18]));
    for (name, volts) in [
        ("DCDC1", 1400),
        ("DCDC1", 3350),
        ("DCDC2", 1210),
        ("ALDO1", 3600),
    ] {
        assert_eq!(codes(name, &[volts]), [None], "{name} at {volts} mV");
    }
}

#[test]
fn a_supply_on_vbus_brings_the_rails_up_and_then_pwrok() {
    let mut bench = Bench::new(5.0, 0.0);
    bench.run(100);
    assert_eq!(bench.when(FROM_VBUS, Drive::High).round(), 0.0);
    for rail in [DCDC1, ALDO1] {
        assert_eq!(bench.when(rail, Drive::PullUp).round(), 10.0);
        assert_eq!(bench.when(rail, Drive::High).round(), 12.0);
    }
    assert_eq!(bench.when(PWROK, Drive::Off).round(), 18.0);
    // Its id, on by `VBUS`, and the rails of the part.
    assert_eq!(bench.byte(0x03), 0x4A);
    assert_eq!(bench.byte(0x20), 0x04);
    assert_eq!((bench.byte(0x80), bench.byte(0x90)), (0x01, 0x01));
    assert_eq!(
        (bench.byte(0x82), bench.byte(0x92), bench.byte(0x94)),
        (18, 28, 25)
    );
    // `VBUS` is good, no battery, the chip is on and does not charge.
    assert_eq!((bench.byte(0x00), bench.byte(0x01)), (0x20, 0x15));
    assert_eq!(bench.unmodeled, [""; 0]);
}

#[test]
fn a_battery_alone_waits_for_the_power_key() {
    let mut bench = Bench::new(0.0, 3.9);
    bench.run(3_000);
    assert_eq!(bench.out(FROM_BAT), Drive::High);
    assert_eq!(bench.out(DCDC1), Drive::Low);
    bench.hold(400);
    bench.run(500);
    assert_eq!(bench.out(DCDC1), Drive::Low);
    bench.hold(600);
    bench.run(100);
    assert_eq!(bench.out(DCDC1), Drive::High);
    assert_eq!(bench.byte(0x20), 0x01);
    // The press that turned it on is no short press.
    assert_eq!(bench.byte(0x49) & 0x0C, 0);
    // On battery: a battery is there and gives current.
    assert_eq!((bench.byte(0x00), bench.byte(0x01)), (0x18, 0x55));
}

#[test]
fn a_press_is_short_long_or_turns_the_rails_off() {
    let mut bench = Bench::on(5.0, 3.9);
    bench.hold(5);
    assert_eq!(bench.byte(0x49), 0);
    bench.hold(300);
    assert_eq!(bench.byte(0x49), 0x08);
    assert_eq!(bench.out(IRQ), Drive::Low);
    bench.write(0x49, 0x08);
    assert_eq!(bench.byte(0x49), 0);
    assert_eq!(bench.out(IRQ), Drive::Off);
    // The edges only show once they are enabled.
    bench.write(0x41, 0xFF);
    bench.set(|bench| bench.key = true);
    bench.run(1_400);
    assert_eq!(bench.byte(0x49), 0x02);
    bench.run(200);
    assert_eq!(bench.byte(0x49), 0x06);
    bench.set(|bench| bench.key = false);
    bench.run(20);
    assert_eq!(bench.byte(0x49), 0x07);
    // 6 s turn it off, and the same hold does not turn it on again.
    bench.set(|bench| bench.key = true);
    let from = bench.now as f64 / MS as f64;
    bench.run(9_000);
    assert_eq!((bench.when(PWROK, Drive::Low) - from).round(), 6_000.0);
    assert_eq!((bench.when(DCDC1, Drive::Low) - from).round(), 6_004.0);
    assert_eq!(bench.byte(0x21), 0x01);
    bench.set(|bench| bench.key = false);
    bench.run(1_000);
    assert_eq!(bench.out(DCDC1), Drive::Low);
    bench.hold(600);
    bench.run(100);
    assert_eq!(bench.out(DCDC1), Drive::High);
}

#[test]
fn software_turns_a_rail_and_the_chip_off_and_starts_it_again() {
    let mut bench = Bench::on(5.0, 3.9);
    bench.write(0x90, 0x00);
    assert_eq!(
        (bench.out(ALDO1), bench.out(DCDC1)),
        (Drive::Low, Drive::High)
    );
    // A restart brings the part's rails back, and its other registers stay.
    bench.write(0x04, 0x5A);
    bench.write(0x10, 0x32);
    assert_eq!(
        (bench.out(PWROK), bench.out(DCDC1)),
        (Drive::Low, Drive::High)
    );
    bench.run(5);
    assert_eq!(bench.out(DCDC1), Drive::Low);
    bench.run(100);
    assert_eq!(
        (bench.out(ALDO1), bench.out(PWROK)),
        (Drive::High, Drive::Off)
    );
    assert_eq!((bench.byte(0x04), bench.byte(0x10)), (0x5A, 0x30));
    // With `VBUS` there it stays off until the key.
    bench.write(0x10, 0x31);
    bench.run(2_000);
    assert_eq!((bench.out(DCDC1), bench.byte(0x21)), (Drive::Low, 0x02));
    bench.hold(600);
    bench.run(100);
    assert_eq!(bench.out(DCDC1), Drive::High);
    assert_eq!(bench.unmodeled, [""; 0]);
}

#[test]
fn a_lost_supply_falls_back_on_the_battery_or_clears_the_chip() {
    let mut bench = Bench::on(5.0, 3.9);
    bench.write(0x04, 0x5A);
    bench.set(|bench| bench.vbus = 0.0);
    bench.run(10);
    assert_eq!(
        (bench.out(FROM_VBUS), bench.out(FROM_BAT)),
        (Drive::Off, Drive::High)
    );
    assert_eq!((bench.out(DCDC1), bench.byte(0x04)), (Drive::High, 0x5A));
    assert_eq!(bench.byte(0x49), 0x40);
    bench.set(|bench| bench.vbus = 5.0);
    bench.run(10);
    assert_eq!(bench.byte(0x49), 0x80);
    bench.set(|bench| (bench.vbus, bench.bat) = (0.0, 0.0));
    bench.run(10);
    assert_eq!(
        (bench.out(DCDC1), bench.out(PWROK)),
        (Drive::Low, Drive::Off)
    );
    bench.set(|bench| bench.vbus = 5.0);
    bench.run(100);
    assert_eq!((bench.out(PWROK), bench.byte(0x04)), (Drive::Off, 0));
}

#[test]
fn the_adc_reads_the_pins_that_are_enabled() {
    let mut bench = Bench::on(5.0, 3.912);
    bench.write(0x18, 0x08);
    assert_eq!((bench.word(0x34), bench.word(0x36)), (3912, 1000));
    assert_eq!([0x38, 0x3A, 0x3C].map(|reg| bench.word(reg)), [0; 3]);
    bench.write(0x30, 0x1F);
    bench.run(2);
    assert_eq!(
        [0x38, 0x3A, 0x3C].map(|reg| bench.word(reg)),
        [5000, 5000, 7214]
    );
    // A channel that is off keeps its value.
    bench.write(0x30, 0x1E);
    bench.set(|bench| (bench.bat, bench.celsius) = (3.7, 42.0));
    bench.run(200);
    assert_eq!((bench.word(0x34), bench.word(0x3C)), (3912, 6874));
    // Whatever is left on `VBUS` once the cable is out.
    bench.set(|bench| bench.vbus = 3.7);
    bench.run(2);
    assert_eq!(bench.word(0x38), 16372);
}

#[test]
fn the_charger_steps_its_current_with_the_battery_and_ends_at_its_target() {
    let mut bench = Bench::on(5.0, 1.5);
    let mut at = |bat: f64| {
        bench.set(|bench| bench.bat = bat);
        bench.run(200);
        (bench.byte(0x01), bench.milliamps())
    };
    assert_eq!(at(1.5), (0x30, 10.0));
    assert_eq!(at(2.8), (0x31, 125.0));
    assert_eq!(at(3.8), (0x32, 300.0));
    assert_eq!(at(4.2), (0x14, 0.0));
    assert_eq!(at(4.15), (0x14, 0.0));
    assert_eq!(bench.byte(0x4A), 0x10);
    bench.set(|bench| bench.bat = 4.05);
    bench.run(200);
    assert_eq!((bench.byte(0x01), bench.byte(0x4A)), (0x32, 0x08));
    for (code, amps) in [(0, 0.0), (8, 200.0), (11, 500.0), (16, 1000.0)] {
        bench.write(0x62, code);
        bench.run(2);
        assert_eq!(bench.milliamps(), amps);
    }
    bench.write(0x18, 0x08);
    bench.run(2);
    assert_eq!((bench.byte(0x01), bench.milliamps()), (0x15, 0.0));
    // The charger lifts a pin with no battery to `VBUS`, which tells that there is none.
    bench.write(0x18, 0x0A);
    bench.write(0x49, 0xFF);
    bench.set(|bench| bench.bat = 4.9);
    bench.run(200);
    assert_eq!((bench.byte(0x00), bench.milliamps()), (0x20, 0.0));
    assert_eq!((bench.byte(0x49), bench.byte(0xA4)), (0x10, 0));
    // A supply too close to the battery charges nothing.
    bench.set(|bench| (bench.vbus, bench.bat) = (4.1, 4.0));
    bench.run(200);
    assert_eq!(bench.milliamps(), 0.0);
}

#[test]
fn a_low_battery_raises_its_warnings_once() {
    let mut bench = Bench::on(5.0, 3.9);
    assert_eq!(bench.byte(0xA4), 80);
    let mut at = |percent: f64| {
        bench.percent = percent;
        bench.run(200);
        let raised = bench.byte(0x48);
        bench.write(0x48, 0xFF);
        (bench.byte(0xA4), raised)
    };
    assert_eq!(at(80.0), (80, 0));
    assert_eq!(at(16.0), (16, 0x10));
    assert_eq!(at(14.0), (14, 0x90));
    assert_eq!(at(13.0), (13, 0x10));
    assert_eq!(at(0.0), (0, 0x50));
}

/// Registers, and the byte each one takes.
type Writes = &'static [(u8, u8)];

#[test]
fn what_the_model_does_not_run_says_so() {
    let cases: [(Writes, &[&str]); 14] = [
        // A rail with no pin that goes on, and its voltage before that.
        (&[(0x94, 20), (0x90, 0x05)], &["power_rail"]),
        // The voltage of a rail that runs, and the one it has.
        (&[(0x82, 10)], &["power_rail"]),
        (&[(0x82, 18), (0x80, 0x01), (0x90, 0x00)], &[]),
        (&[(0x16, 1)], &["power_charger"]),
        (
            &[(0x16, 5), (0x15, 6), (0x61, 2), (0x62, 10), (0x63, 0x11)],
            &[],
        ),
        (&[(0x63, 0x01)], &["power_charger"]),
        (&[(0x17, 0x04)], &["power_gauge"]),
        (&[(0xA2, 0x00)], &[]),
        (&[(0x26, 0x01)], &["power_access"]),
        (&[(0x18, 0x0B)], &["power_access"]),
        (&[(0x24, 0x01)], &["power_access"]),
        (&[(0xE0, 0x01)], &["power_access"]),
        (
            &[
                (0x50, 0x10),
                (0x69, 0x05),
                (0x27, 0x10),
                (0x25, 0x1B),
                (0x30, 0x3F),
            ],
            &[],
        ),
        (
            &[(0x04, 0xFF), (0x13, 0x01), (0x14, 0x20), (0x6A, 0x07)],
            &[],
        ),
    ];
    for (writes, warnings) in cases {
        let mut bench = Bench::on(5.0, 3.9);
        for &(reg, byte) in writes {
            bench.write(reg, byte);
        }
        assert_eq!(bench.unmodeled, warnings, "{writes:02X?}");
    }
    let mut bench = Bench::on(5.0, 3.9);
    bench.read::<2>(0xA1);
    assert_eq!(bench.unmodeled, [""; 0]);
    assert_eq!(bench.byte(0xA5), 0);
    assert_eq!(bench.unmodeled, ["power_access"]);
}

#[test]
fn a_run_in_pieces_is_the_same_run() {
    let whole = |step: u64| {
        let mut bench = Bench::new(0.0, 3.9);
        let run = |bench: &mut Bench, ms: u64| {
            for _ in 0..ms * MS / step {
                bench.run_ps(step);
            }
        };
        run(&mut bench, 50);
        bench.set(|bench| bench.key = true);
        run(&mut bench, 700);
        bench.set(|bench| (bench.key, bench.vbus) = (false, 5.0));
        run(&mut bench, 300);
        bench.set(|bench| bench.vbus = 0.0);
        run(&mut bench, 150);
        (bench.seen.clone(), bench.dev.drive(), bench.dev.draw())
    };
    assert_eq!(whole(50 * MS), whole(MS / 4));
}
