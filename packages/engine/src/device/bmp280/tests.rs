//! The compensation formulas, Table 13's measurement times, §4.3.5 `config` write rules,
//! and §3.3.3 Table 6 / Table 11 IIR filter and standby timing.

use orbe_model::{Cx, Device, Dir, Fields, I2cTarget, Levels, Quantity, Readings, Time};

use super::model::{
    Bmp280, Bmp280Sensor, Sensor, compensate_pressure, compensate_temperature, osr_count,
};

fn measure_us(osr_t: u32, osr_p: u32) -> u64 {
    Bmp280Sensor::phases(osr_t, osr_p, 0).total_us()
}

#[test]
fn table_13_typicals_are_the_measurement_time() {
    let rows = [
        (1, 1, 5_500),
        (2, 1, 7_500),
        (4, 1, 11_500),
        (8, 1, 19_500),
        (16, 2, 37_500),
    ];
    for (osr_p, osr_t, us) in rows {
        assert_eq!(measure_us(osr_t, osr_p), us, "×{osr_p}/×{osr_t}");
    }
    assert_eq!(osr_count(0), 0);
    assert_eq!(osr_count(5), 16);
    assert_eq!(osr_count(7), 16);
    assert_eq!(measure_us(0, 0), 0);
}

/// BST-BMP280-DS001-26 §3.12 on p. 23 works raw 519888 to 25.08 °C with `t_fine` 128422, and raw
/// 415148 through the §3.11.3 64-bit code on p. 22. That code returns Q24.8 25767233. The example
/// prints 25767236 and notes that integer results may differ slightly. Table 2 on p. 7 ends the
/// operating range at -40 °C, +85 °C and 300 hPa. 300 hPa is 7680000 in that Q24.8 return.
#[test]
fn published_raw_values_compensate_to_the_sheet() {
    assert_eq!(compensate_temperature(519_888), (2_508, 128_422));
    assert_eq!(compensate_pressure(128_422, 415_148), 25_767_233);
    assert_eq!(compensate_temperature(313_696).0, -4_000);
    assert_eq!(compensate_temperature(712_456).0, 8_500);
    assert_eq!(compensate_pressure(128_422, 829_551), 7_680_000);
}

struct Bench {
    dev: Bmp280,
    temp_c: f64,
    pressure_pa: f64,
    t_ps: u64,
}

impl Bench {
    fn new(temp_c: f64, pressure_pa: f64) -> Bench {
        let mut dev = Bmp280::new(&Fields::NONE).unwrap();
        let mut cx = Cx::new(
            Readings::NONE
                .with(Quantity::Temperature, temp_c)
                .with(Quantity::Pressure, pressure_pa),
        );
        // SCK, SDI, CSB high; SDO low (0x76); VDD and VDDIO above Table 2 minimums.
        dev.input(
            &mut cx,
            Time::ZERO,
            Levels::from_slice(&[true, true, true, false, true, true]),
        );
        assert_eq!(cx.broken(), None);
        Bench {
            dev,
            temp_c,
            pressure_pa,
            t_ps: 0,
        }
    }

    fn cx(&self) -> Cx {
        Cx::new(
            Readings::NONE
                .with(Quantity::Temperature, self.temp_c)
                .with(Quantity::Pressure, self.pressure_pa),
        )
    }

    fn write_reg(&mut self, reg: u8, val: u8) -> Option<(&'static str, Time)> {
        let mut cx = self.cx();
        let at = Time::from_ps(self.t_ps);
        self.dev.start(&mut cx, at, Dir::Write);
        self.dev.write(&mut cx, at, reg);
        self.dev.write(&mut cx, at, val);
        self.dev.stop(&mut cx, at);
        cx.broken()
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

    fn read_reg(&mut self, reg: u8) -> u8 {
        let mut cx = self.cx();
        let at = Time::from_ps(self.t_ps);
        self.dev.start(&mut cx, at, Dir::Write);
        self.dev.write(&mut cx, at, reg);
        self.dev.start(&mut cx, at, Dir::Read);
        let byte = self.dev.read(&mut cx, at);
        self.dev.stop(&mut cx, at);
        byte
    }

    fn read_temp_c100(&mut self) -> i32 {
        let mut cx = self.cx();
        let at = Time::from_ps(self.t_ps);
        self.dev.start(&mut cx, at, Dir::Write);
        self.dev.write(&mut cx, at, 0xFA);
        self.dev.start(&mut cx, at, Dir::Read);
        let msb = i32::from(self.dev.read(&mut cx, at));
        let lsb = i32::from(self.dev.read(&mut cx, at));
        let xlsb = i32::from(self.dev.read(&mut cx, at));
        self.dev.stop(&mut cx, at);
        let adc_t = (msb << 12) | (lsb << 4) | (xlsb >> 4);
        compensate_temperature(adc_t).0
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
}

#[test]
fn config_write_in_normal_mode_warns_only_when_changed_and_sleep_or_forced_stays_silent() {
    let mut b = Bench::new(20.0, 101_325.0);

    // Sleep mode: silent and takes effect.
    assert_eq!(b.write_reg(0xF5, 0x10), None);
    assert_eq!(b.read_reg(0xF5), 0x10);

    // Forced mode (0b01): silent and takes effect.
    assert_eq!(b.write_reg(0xF4, 0x55), None);
    assert_eq!(b.write_reg(0xF5, 0x20), None);
    assert_eq!(b.read_reg(0xF5), 0x20);
    b.run_to(40_000_000_000);
    assert_eq!(b.read_reg(0xF4) & 0b11, 0, "forced returns to sleep");

    // Normal mode (0b11): unchanged config write is silent.
    assert_eq!(b.write_reg(0xF4, 0x57), None);
    assert_eq!(b.write_reg(0xF5, 0x20), None);
    assert_eq!(b.read_reg(0xF5), 0x20);

    // Normal mode (0b11): changing config is ignored and warns `config_in_normal`.
    b.t_ps = 41_000_000_000;
    assert_eq!(
        b.write_reg(0xF5, 0x90),
        Some(("config_in_normal", Time::from_ps(41_000_000_000)))
    );
    assert_eq!(b.read_reg(0xF5), 0x20, "config stays unchanged");
}

#[test]
fn filter_x16_and_500ms_standby_step_response_matches_table_6_and_11() {
    const US: u64 = 1_000_000;
    const MEASURE_PS: u64 = 37_500 * US; // Table 13: 1.5 + 2*2 + 2*16 = 37.5 ms
    const STANDBY_PS: u64 = 500_000 * US; // Table 11: t_sb = 100 -> 500 ms
    const CYCLE_PS: u64 = MEASURE_PS + STANDBY_PS;

    let mut b = Bench::new(20.0, 101_325.0);
    assert_eq!(b.write_reg(0xF4, 0x00), None); // sleep
    assert_eq!(b.write_reg(0xF5, 0x90), None); // t_sb = 500 ms, filter = x16
    assert_eq!(b.write_reg(0xF4, 0x57), None); // normal, osrs_t = x2, osrs_p = x16

    // First conversion completes at t_measure = 37.5 ms.
    b.run_to(MEASURE_PS - 1);
    assert_eq!(b.read_reg(0xF3) & 0x08, 0x08, "still measuring");
    b.run_to(MEASURE_PS);
    assert_eq!(b.read_reg(0xF3) & 0x08, 0, "conversion finished");
    assert_eq!(b.read_temp_c100(), 2_000);

    // Step world temperature from 20 C to 85 C during standby.
    b.temp_c = 85.0;
    // Standby lasts the full 500 ms before the next conversion finishes at MEASURE_PS + CYCLE_PS.
    b.run_to(MEASURE_PS + STANDBY_PS);
    assert_eq!(b.read_temp_c100(), 2_000, "unchanged during 500 ms standby");

    let mut samples = Vec::new();
    for n in 1..=22u64 {
        b.run_to(MEASURE_PS + n * CYCLE_PS);
        samples.push(b.read_temp_c100());
    }
    // §3.3.3 IIR (coeff 16): (15 * old + adc(85 C)) / 16.
    assert_eq!(samples[0], 2_409); // sample 1: 24.09 C (ideal 24.06 C)
    assert_eq!(samples[1], 2_792); // sample 2: 27.92 C (ideal 27.87 C)
    assert_eq!(samples[2], 3_151); // sample 3: 31.51 C (ideal 31.44 C)
    assert_eq!(samples[3], 3_487); // sample 4: 34.87 C (ideal 34.79 C)
    // Table 6: 22 samples to reach >= 75% of step response (20 + 0.75 * 65 = 68.75 C).
    assert_eq!(samples[20], 6_833);
    assert!(
        samples[20] < 6_875,
        "sample 21 is under 75%: {}",
        samples[20]
    );
    assert_eq!(samples[21], 6_937);
    assert!(
        samples[21] >= 6_875,
        "sample 22 reaches >= 75%: {}",
        samples[21]
    );
}

/// BST-BMP280-DS001-26 §5.2.1 and Figure 7: a write of more than one register sends pairs of a
/// register address and its data, "not auto-incremented".
#[test]
fn a_write_of_several_registers_takes_address_and_data_pairs() {
    let mut b = Bench::new(20.0, 101_325.0);
    b.write_bytes(&[0xF5, 0x90, 0xF4, 0x57]);
    assert_eq!((b.read_reg(0xF5), b.read_reg(0xF4)), (0x90, 0x57));

    // One address with two data bytes: the third byte is the address of a pair with no data.
    let mut b = Bench::new(20.0, 101_325.0);
    b.write_bytes(&[0xF4, 0x54, 0x90]);
    assert_eq!((b.read_reg(0xF4), b.read_reg(0xF5)), (0x54, 0x00));
}

/// BST-BMP280-DS001-26 §4.3.2: writing `0xB6` to `reset` runs "the complete power-on-reset
/// procedure". The supplies stay up, so the part keeps answering I2C, and every register reads
/// its Table 18 reset state.
#[test]
fn soft_reset_restores_table_18_and_keeps_answering() {
    let mut b = Bench::new(20.0, 101_325.0);
    assert_eq!(b.write_reg(0xF5, 0x90), None);
    assert_eq!(b.write_reg(0xF4, 0x57), None);
    b.run_to(40_000_000_000);
    assert_eq!(b.read_temp_c100(), 2_000);

    assert_eq!(b.write_reg(0xE0, 0xB6), None);
    assert!(b.dev.awake(), "the supplies are up, so I2C still answers");
    for (reg, reset) in [
        (0xD0, 0x58),
        (0xE0, 0x00),
        (0xF3, 0x00),
        (0xF4, 0x00),
        (0xF5, 0x00),
        (0xF7, 0x80),
        (0xF8, 0x00),
        (0xF9, 0x00),
        (0xFA, 0x80),
        (0xFB, 0x00),
        (0xFC, 0x00),
    ] {
        assert_eq!(b.read_reg(reg), reset, "{reg:#04x}");
    }

    // A forced measurement after the reset runs as after power-on.
    b.temp_c = 25.0;
    assert_eq!(b.write_reg(0xF4, 0x25), None);
    b.run_to(80_000_000_000);
    assert_eq!(b.read_temp_c100(), 2_500);
}
