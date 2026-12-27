//! The BME280 against BST-BME280-DS001-24: the compensation code of §4.2.3 and §8.1, the
//! trimming layout of Table 16, the reset states of Table 18, `ctrl_hum` (§5.4.3, §3.3.1), the
//! measurement time of §9.1, the standby of Table 27, the IIR of §3.4.4, the currents of Table 1
//! and §9.5, and the supply rules of §3.2.

use orbe_model::{Cx, Device, Dir, Fields, I2cTarget, Levels, Quantity, Readings, Time};

use super::model::{
    Bme280, Bme280Sensor, Bmp280, Sensor, adc_for_humidity, adc_for_pressure, adc_for_temperature,
    compensate_humidity, compensate_pressure, compensate_temperature,
};

const MS: u64 = 1_000_000_000;

/// SCK, SDI and CSB high, SDO low, and both supplies up.
const UP: [bool; 6] = [true, true, true, false, true, true];

/// `ctrl_meas` from its fields, Table 22: `osrs_t`, `osrs_p` and `mode`.
fn ctrl_meas(osrs_t: u8, osrs_p: u8, mode: u8) -> u8 {
    (osrs_t << 5) | (osrs_p << 2) | mode
}

/// `config` from its fields, Table 26: `t_sb` and `filter`, with `spi3w_en` off.
fn config(t_sb: u8, filter: u8) -> u8 {
    (t_sb << 5) | (filter << 2)
}

/// §8.1 `bme280_compensate_H_double`, with this model's trimming words read back from Table 16.
fn humidity_double(t_fine: i32, adc_h: i32, h: [f64; 6]) -> f64 {
    let [h1, h2, h3, h4, h5, h6] = h;
    let var = f64::from(t_fine) - 76_800.0;
    let var = (f64::from(adc_h) - (h4 * 64.0 + h5 / 16_384.0 * var))
        * (h2 / 65_536.0 * (1.0 + h6 / 67_108_864.0 * var * (1.0 + h3 / 67_108_864.0 * var)));
    let var = var * (1.0 - h1 * var / 524_288.0);
    var.clamp(0.0, 100.0)
}

struct Bench {
    dev: Bme280,
    temp_c: f64,
    humidity: f64,
    pressure_pa: f64,
    t_ps: u64,
}

impl Bench {
    fn new() -> Bench {
        let mut bench = Bench {
            dev: Bme280::new(&Fields::NONE).unwrap(),
            temp_c: 20.0,
            humidity: 45.0,
            pressure_pa: 101_325.0,
            t_ps: 0,
        };
        bench.levels(UP);
        bench
    }

    fn cx(&self) -> Cx {
        Cx::new(
            Readings::NONE
                .with(Quantity::Temperature, self.temp_c)
                .with(Quantity::Humidity, self.humidity)
                .with(Quantity::Pressure, self.pressure_pa),
        )
    }

    fn levels(&mut self, levels: [bool; 6]) {
        let mut cx = self.cx();
        self.dev.input(
            &mut cx,
            Time::from_ps(self.t_ps),
            Levels::from_slice(&levels),
        );
        assert_eq!(cx.broken(), None);
    }

    fn write_reg(&mut self, reg: u8, val: u8) {
        let mut cx = self.cx();
        let at = Time::from_ps(self.t_ps);
        self.dev.start(&mut cx, at, Dir::Write);
        self.dev.write(&mut cx, at, reg);
        self.dev.write(&mut cx, at, val);
        self.dev.stop(&mut cx, at);
        assert_eq!(cx.broken(), None);
    }

    /// One write transfer of `bytes`, from its START to its STOP.
    fn write_bytes(&mut self, bytes: &[u8]) {
        let mut cx = self.cx();
        let at = Time::from_ps(self.t_ps);
        self.dev.start(&mut cx, at, Dir::Write);
        for &byte in bytes {
            self.dev.write(&mut cx, at, byte);
        }
        self.dev.stop(&mut cx, at);
        assert_eq!(cx.broken(), None);
    }

    fn read(&mut self, reg: u8, n: usize) -> Vec<u8> {
        let mut cx = self.cx();
        let at = Time::from_ps(self.t_ps);
        self.dev.start(&mut cx, at, Dir::Write);
        self.dev.write(&mut cx, at, reg);
        self.dev.start(&mut cx, at, Dir::Read);
        let bytes = (0..n).map(|_| self.dev.read(&mut cx, at)).collect();
        self.dev.stop(&mut cx, at);
        bytes
    }

    fn reg(&mut self, reg: u8) -> u8 {
        self.read(reg, 1)[0]
    }

    /// The burst read of §4 from 0xF7 to 0xFE: raw pressure, temperature and humidity.
    fn raw(&mut self) -> (i32, i32, i32) {
        let b: Vec<i32> = self.read(0xF7, 8).into_iter().map(i32::from).collect();
        let p = (b[0] << 12) | (b[1] << 4) | (b[2] >> 4);
        let t = (b[3] << 12) | (b[4] << 4) | (b[5] >> 4);
        let h = (b[6] << 8) | b[7];
        (p, t, h)
    }

    /// Hundredths of a degree, Q24.8 Pa and Q22.10 %RH, as a host that runs §4.2.3 reads them.
    fn compensated(&mut self) -> (i32, i64, i32) {
        let (p, t, h) = self.raw();
        let (temp, t_fine) = compensate_temperature(t);
        (
            temp,
            compensate_pressure(t_fine, p),
            compensate_humidity(t_fine, h),
        )
    }

    fn run_to(&mut self, limit_ps: u64) {
        loop {
            let mut cx = self.cx();
            let Some(stop) = self.dev.run_until(&mut cx, Time::from_ps(limit_ps)) else {
                break;
            };
            assert_eq!(cx.broken(), None);
            self.t_ps = stop.at.as_ps();
        }
        self.t_ps = limit_ps;
    }

    fn measuring(&mut self) -> bool {
        self.reg(0xF3) & 0x08 != 0
    }
}

/// Table 16 lays the words out little-endian, with `dig_H4` and `dig_H5` sharing the nibbles of
/// 0xE5. Reading them back the way the table says gives the words the humidity code runs on,
/// and the raw registers a forced measurement leaves compensate to the world.
#[test]
fn table_16_trimming_reads_back_and_the_registers_compensate_to_the_world() {
    let mut b = Bench::new();
    assert_eq!(b.reg(0xD0), 0x60);
    let t = b.read(0x88, 6);
    assert_eq!(u16::from_le_bytes([t[0], t[1]]), 27_504);
    assert_eq!(i16::from_le_bytes([t[2], t[3]]), 26_435);
    assert_eq!(i16::from_le_bytes([t[4], t[5]]), -1_000);
    let h1 = b.reg(0xA1);
    let e = b.read(0xE1, 7);
    let h2 = i16::from_le_bytes([e[0], e[1]]);
    let h3 = e[2];
    let h4 = (i16::from(e[3] as i8) << 4) | i16::from(e[4] & 0x0F);
    let h5 = (i16::from(e[5] as i8) << 4) | i16::from(e[4] >> 4);
    let h6 = e[6] as i8;
    assert_eq!((h1, h2, h3, h4, h5, h6), (75, 362, 0, 313, 50, 30));

    // ctrl_hum ×1, then forced with temperature ×1 and pressure ×1.
    b.write_reg(0xF2, 0x01);
    b.write_reg(0xF4, 0x25);
    b.run_to(10 * MS);
    let (p, t, h) = b.raw();
    assert_eq!(t, 503_664);
    let (temp, t_fine) = compensate_temperature(t);
    assert_eq!((temp, t_fine), (2_000, 102_380));
    assert!((compensate_pressure(t_fine, p) - 101_325 * 256).abs() < 256);
    assert!((compensate_humidity(t_fine, h) - 45 * 1024).abs() <= 6);
    let words = [
        f64::from(h1),
        f64::from(h2),
        f64::from(h3),
        f64::from(h4),
        f64::from(h5),
        f64::from(h6),
    ];
    assert!((humidity_double(t_fine, h, words) - 45.0).abs() < 0.01);
}

/// §8.1's double-precision code and §4.2.3's 32-bit code agree within 0.01 %RH across the
/// operating range, so the integer path the model inverts is the sheet's humidity. The 32-bit
/// code halves the raw value (`adc_H << 14 >> 15`), so its output steps about 0.011 %RH every
/// two codes, and the nearest step lands within 6/1024 %RH of the world.
#[test]
fn humidity_int32_matches_the_double_formula_across_the_range() {
    let words = [75.0, 362.0, 0.0, 313.0, 50.0, 30.0];
    for temp in [-4_000, 0, 2_500, 6_500, 8_500] {
        let (_, t_fine) = adc_for_temperature(temp);
        for percent in [0, 1, 10, 33, 50, 80, 99, 100] {
            let adc = adc_for_humidity(t_fine, percent * 1024);
            let int = f64::from(compensate_humidity(t_fine, i32::from(adc))) / 1024.0;
            assert!(
                (int - f64::from(percent)).abs() <= 6.0 / 1024.0,
                "{temp} {percent}: {int}"
            );
            let double = humidity_double(t_fine, i32::from(adc), words);
            assert!((int - double).abs() < 0.01, "{temp} {percent}: {double}");
        }
    }
    let (_, t_fine) = adc_for_temperature(2_500);
    assert_eq!(compensate_humidity(t_fine, 0), 0);
    assert_eq!(compensate_humidity(t_fine, 0xFFFF), 100 * 1024);
}

/// §9.1's worked example: temperature ×1, pressure ×4, no humidity is 11.5 ms. The library
/// default, ×16 on all three, is 1 + 32 + 32.5 + 32.5 = 98 ms.
#[test]
fn the_measurement_time_is_section_9_1() {
    assert_eq!(Bme280Sensor::phases(1, 4, 0).total_us(), 11_500);
    assert_eq!(Bme280Sensor::phases(16, 16, 16).total_us(), 98_000);
    assert_eq!(Bme280Sensor::phases(0, 0, 0).total_us(), 1_000);

    let mut b = Bench::new();
    b.write_reg(0xF2, 0x00);
    b.write_reg(0xF4, ctrl_meas(0b001, 0b011, 0b01));
    b.run_to(11_500 * 1_000_000 - 1);
    assert!(b.measuring());
    b.run_to(11_500 * 1_000_000);
    assert!(!b.measuring());
    assert_eq!(b.reg(0xF4) & 0b11, 0, "forced returns to sleep");
    let (_, _, h) = b.raw();
    assert_eq!(h, 0x8000, "humidity skipped (Table 20)");

    b.write_reg(0xF2, 0x05);
    b.write_reg(0xF4, ctrl_meas(0b101, 0b101, 0b01));
    b.run_to(b.t_ps + 98 * MS - 1);
    assert!(b.measuring());
    b.run_to(b.t_ps + 1);
    assert!(!b.measuring());
}

/// Table 27: `t_sb` 110 and 111 are 10 ms and 20 ms on the BME280.
#[test]
fn normal_mode_standby_is_table_27() {
    for (code, standby_ms) in [(0b110u8, 10), (0b111, 20), (0b000, 0)] {
        let mut b = Bench::new();
        b.write_reg(0xF5, code << 5);
        b.write_reg(0xF2, 0x01);
        // Normal, temperature ×1, pressure ×1: 1 + 2 + 2.5 + 2.5 = 8 ms.
        b.write_reg(0xF4, ctrl_meas(0b001, 0b001, 0b11));
        let measure = 8 * MS;
        let standby = if code == 0 { MS / 2 } else { standby_ms * MS };
        b.run_to(measure + standby - 1);
        assert!(!b.measuring(), "{code:03b} in standby");
        b.run_to(measure + standby);
        assert!(b.measuring(), "{code:03b} measures again");
    }
}

/// §5.4.3: a `ctrl_hum` write waits for the next `ctrl_meas` write. §3.3.1: while a mode change
/// waits for the measurement to end, a `ctrl_hum` write is ignored.
#[test]
fn ctrl_hum_takes_effect_at_the_next_ctrl_meas_write() {
    let mut b = Bench::new();
    // Normal mode with humidity skipped.
    b.write_reg(0xF4, ctrl_meas(0b001, 0b001, 0b11));
    b.run_to(20 * MS);
    assert_eq!(b.raw().2, 0x8000);

    b.write_reg(0xF2, 0x01);
    assert_eq!(b.reg(0xF2), 0x01, "the register reads back");
    b.run_to(60 * MS);
    assert_eq!(b.raw().2, 0x8000, "not applied without a ctrl_meas write");

    b.run_to(70 * MS);
    while b.measuring() {
        b.run_to(b.t_ps + MS / 10);
    }
    b.write_reg(0xF4, ctrl_meas(0b001, 0b001, 0b11));
    b.run_to(b.t_ps + 20 * MS);
    let (temp, _, humidity) = b.compensated();
    assert_eq!(temp, 2_000);
    assert!((humidity - 45 * 1024).abs() <= 6, "{humidity}");

    // A forced write during a measurement waits, and a ctrl_hum write before it runs is dropped.
    let mut b = Bench::new();
    b.write_reg(0xF2, 0x01);
    b.write_reg(0xF4, ctrl_meas(0b001, 0b001, 0b01));
    b.run_to(MS);
    assert!(b.measuring());
    b.write_reg(0xF4, ctrl_meas(0b001, 0b001, 0b01));
    b.write_reg(0xF2, 0x00);
    assert_eq!(b.reg(0xF2), 0x01, "ignored while the mode change waits");
    b.run_to(30 * MS);
    assert!((b.compensated().2 - 45 * 1024).abs() <= 6);
}

/// Table 18's reset states after the soft reset of §5.4.2, which keeps the part on the bus.
#[test]
fn soft_reset_restores_table_18() {
    let mut b = Bench::new();
    b.write_reg(0xF2, 0x05);
    b.write_reg(0xF5, 0x90);
    b.write_reg(0xF4, 0xB7);
    b.run_to(200 * MS);
    b.write_reg(0xE0, 0xB6);
    assert!(b.dev.awake());
    for (reg, reset) in [
        (0xD0, 0x60),
        (0xE0, 0x00),
        (0xF2, 0x00),
        (0xF3, 0x00),
        (0xF4, 0x00),
        (0xF5, 0x00),
        (0xF7, 0x80),
        (0xF8, 0x00),
        (0xF9, 0x00),
        (0xFA, 0x80),
        (0xFB, 0x00),
        (0xFC, 0x00),
        (0xFD, 0x80),
        (0xFE, 0x00),
    ] {
        assert_eq!(b.reg(reg), reset, "{reg:#04x}");
    }
}

/// §3.4.4: the IIR filters temperature and pressure, and humidity passes straight through: the
/// raw humidity after a step is the world's at once. A host compensates it with the filtered
/// temperature's `t_fine`, so while temperature lags its humidity reads off by that lag, as on
/// the real part.
#[test]
fn the_iir_filter_leaves_humidity_alone() {
    let mut b = Bench::new();
    b.write_reg(0xF5, config(0b000, 0b100));
    b.write_reg(0xF2, 0x01);
    b.write_reg(0xF4, ctrl_meas(0b001, 0b001, 0b11));
    b.run_to(8 * MS);
    assert_eq!(b.compensated().0, 2_000);
    b.temp_c = 40.0;
    b.humidity = 80.0;
    b.run_to(8 * MS + 8 * MS + MS / 2);
    let (_, t, h) = b.raw();
    let (_, t_fine) = adc_for_temperature(4_000);
    assert_eq!(h, i32::from(adc_for_humidity(t_fine, 80 * 1024)));
    let (temp, t_fine) = compensate_temperature(t);
    assert!(
        (2_000..2_200).contains(&temp),
        "coefficient 16 lags: {temp}"
    );
    assert!(compensate_humidity(t_fine, h) < 80 * 1024);
}

/// Table 1's currents through a forced ×1 measurement, in §9.5's order: 205 µA for the first
/// millisecond, then `IDDT`, `IDDP` and `IDDH`, then `IDDSL`.
#[test]
fn the_draw_follows_each_stretch_of_a_measurement() {
    let mut b = Bench::new();
    assert_eq!(b.dev.draw().amps, 0.1e-6);
    b.write_reg(0xF2, 0x01);
    b.write_reg(0xF4, ctrl_meas(0b001, 0b001, 0b01));
    for (at_us, amps) in [
        (0, 205e-6),
        (999, 205e-6),
        (1_000, 350e-6),
        (2_999, 350e-6),
        (3_000, 714e-6),
        (5_499, 714e-6),
        (5_500, 340e-6),
        (7_999, 340e-6),
        (8_000, 0.1e-6),
    ] {
        b.run_to(at_us * 1_000_000);
        assert_eq!(b.dev.draw().amps, amps, "{at_us} us");
    }
    b.write_reg(0xF4, ctrl_meas(0b001, 0b001, 0b11));
    b.run_to(b.t_ps + 8 * MS);
    assert_eq!(b.dev.draw().amps, 0.2e-6, "standby in normal mode");
}

/// §3.2: the part is off until both supplies are up, a drop of `VDD` resets it, and a drop of
/// `VDDIO` alone does not, though the bus goes quiet meanwhile. The BMP280 resets on either.
#[test]
fn vdd_resets_the_part_and_vddio_alone_does_not() {
    let mut b = Bench {
        dev: Bme280::new(&Fields::NONE).unwrap(),
        temp_c: 20.0,
        humidity: 45.0,
        pressure_pa: 101_325.0,
        t_ps: 0,
    };
    b.levels([false, false, false, false, false, false]);
    assert!(!b.dev.awake());
    assert_eq!(b.dev.draw().amps, 0.1e-6, "off, it draws as on powering up");
    b.levels(UP);
    b.write_reg(0xF5, 0x90);

    b.levels([true, true, true, false, true, false]);
    assert!(!b.dev.awake(), "no I2C without VDDIO");
    assert_eq!(b.dev.draw().amps, 0.1e-6, "VDD still draws");
    b.levels(UP);
    assert_eq!(b.reg(0xF5), 0x90, "kept across a VDDIO drop");

    b.levels([true, true, true, false, false, true]);
    assert_eq!(b.dev.draw().amps, 0.1e-6);
    b.levels(UP);
    assert_eq!(b.reg(0xF5), 0x00, "a VDD drop resets");

    let mut bmp = Bmp280::new(&Fields::NONE).unwrap();
    let readings = Readings::NONE
        .with(Quantity::Temperature, 20.0)
        .with(Quantity::Pressure, 101_325.0);
    let mut cx = Cx::new(readings);
    bmp.input(&mut cx, Time::ZERO, Levels::from_slice(&UP));
    bmp.start(&mut cx, Time::ZERO, Dir::Write);
    bmp.write(&mut cx, Time::ZERO, 0xF5);
    bmp.write(&mut cx, Time::ZERO, 0x90);
    bmp.input(
        &mut cx,
        Time::ZERO,
        Levels::from_slice(&[true, true, true, false, true, false]),
    );
    bmp.input(&mut cx, Time::ZERO, Levels::from_slice(&UP));
    bmp.start(&mut cx, Time::ZERO, Dir::Write);
    bmp.write(&mut cx, Time::ZERO, 0xF5);
    bmp.start(&mut cx, Time::ZERO, Dir::Read);
    assert_eq!(
        bmp.read(&mut cx, Time::ZERO),
        0x00,
        "the BMP280 resets on VDDIO"
    );
}

/// A run split at every limit, from the many stops of normal mode down to one call, ends in the
/// same state.
#[test]
fn a_split_run_matches_one_call() {
    let start = |b: &mut Bench| {
        b.write_reg(0xF5, config(0b110, 0b010));
        b.write_reg(0xF2, 0x03);
        b.write_reg(0xF4, ctrl_meas(0b010, 0b011, 0b11));
    };
    let mut whole = Bench::new();
    start(&mut whole);
    whole.run_to(500 * MS);

    for chunk_us in [1, 333, 7_777, 100_000] {
        let mut split = Bench::new();
        start(&mut split);
        let mut t = 0;
        while t < 500 * MS {
            t = (t + chunk_us * 1_000_000).min(500 * MS);
            split.run_to(t);
        }
        assert_eq!(split.dev, whole.dev, "chunks of {chunk_us} us");
    }
}

/// The inverses give back the world's value at the ends of the operating range.
#[test]
fn the_inverses_reach_the_ends_of_the_range() {
    for temp in [-4_000, 8_500] {
        let (adc, t_fine) = adc_for_temperature(temp);
        assert_eq!(compensate_temperature(adc).0, temp);
        for pascals in [30_000, 110_000] {
            let p = adc_for_pressure(t_fine, pascals);
            assert!((compensate_pressure(t_fine, p) - pascals * 256).abs() < 256);
        }
        for percent in [0, 100] {
            let h = adc_for_humidity(t_fine, percent * 1024);
            assert_eq!(compensate_humidity(t_fine, i32::from(h)), percent * 1024);
        }
    }
}

/// BST-BME280-DS001-24 §6.2.1 and Figure 9: a write of more than one register sends pairs of a
/// register address and its data, "not auto-incremented".
#[test]
fn a_write_of_several_registers_takes_address_and_data_pairs() {
    let (hum, conf, meas) = (0x01, config(4, 4), ctrl_meas(2, 5, 0));
    let mut b = Bench::new();
    b.write_bytes(&[0xF2, hum, 0xF5, conf, 0xF4, meas]);
    assert_eq!((b.reg(0xF2), b.reg(0xF5), b.reg(0xF4)), (hum, conf, meas));

    // One address with two data bytes: the third byte is the address of a pair with no data.
    let mut b = Bench::new();
    b.write_bytes(&[0xF4, meas, conf]);
    assert_eq!((b.reg(0xF4), b.reg(0xF5)), (meas, 0x00));
}
