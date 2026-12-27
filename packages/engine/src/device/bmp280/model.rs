//! The Bosch BMP280 and BME280 as I2C targets: temperature and pressure from the world, and on
//! the BME280 humidity too, compensated with the sheets' trimming values and their 32-bit
//! temperature, 64-bit pressure and 32-bit humidity formulas. The BME280 is register compatible
//! with the BMP280 for pressure and temperature (BST-BME280-DS001-24 §5.2), so one model runs
//! both and [`Sensor`] holds what sets them apart.
//!
//! BST-BMP280-DS001-26. The chip id at `0xD0` is `0x58` (§4.3.1). SDO low selects address
//! `0x76` and SDO high selects `0x77` (§5.2). CSB must be high for I2C; low selects SPI (§5.3),
//! which this model does not run. A `1` in `spi3w_en` asks for 3-wire SPI (§4.3.5), which this
//! model does not run either. The BME280 is the same there (BST-BME280-DS001-24 §5.4.1, §6.1,
//! §6.2), with chip id `0x60`.
//!
//! A write takes pairs of a register address and its data up to the STOP, and a read steps to the
//! next register after each byte (BST-BMP280-DS001-26 §5.2.1 with Figure 7 and §5.2.2,
//! BST-BME280-DS001-24 §6.2.1 with Figure 9 and §6.2.2).
//!
//! The trimming words are the BMP280 compensation example's: `dig_T1` 27504, `dig_T2` 26435,
//! `dig_T3` -1000, `dig_P1` 36477, `dig_P2` -10685, `dig_P3` 3024, `dig_P4` 2855, `dig_P5` 140,
//! `dig_P6` -7, `dig_P7` 15500, `dig_P8` -14600, `dig_P9` 6000. With those, raw temperature
//! 519888 compensates to 25.08 °C (§3.11.3). The BME280's temperature and pressure code
//! (BST-BME280-DS001-24 §4.2.3) is the same, so both chips carry them. Each measurement stores
//! the raw value that compensates back to the world, so a host that runs those formulas reads
//! the world within the sheet's absolute accuracy, ±1 °C and ±1 hPa, and ±3 %RH on the BME280.
//!
//! BMP280 measurement time is the typical of Table 13: `1.5 ms + 2.0 ms * osr_t + 2.0 ms *
//! osr_p`. Standby in normal mode is Table 11. The IIR of §3.3.3 resets when `filter` is
//! written, and the next sample passes through. Writes to `config` while the mode is normal are
//! ignored (§4.3.5) and warn `config_in_normal` once when the write would change `config`. A
//! mode write during a conversion waits until that conversion ends (§3.6.4); a second one before
//! then is ignored. The BME280 follows the same rules (BST-BME280-DS001-24 §3.3.1, §3.4.4,
//! §5.4.6), with its own measurement time, standby table and humidity, on [`Bme280Sensor`].

use std::fmt::Debug;
use std::marker::PhantomData;

use orbe_model::{
    Ack, Cx, Device, Dir, Draw, Drives, Error, I2cTarget, Params, Quantity, State, Stop, Talk, Time,
};

/// Watch order: SCK, SDI, CSB, SDO, then the two supplies. A supply watch turns high once that
/// rail rises to its minimum, and low once it falls below its release level.
pub const WATCH_SCK: usize = 0;
pub const WATCH_SDI: usize = 1;
pub const WATCH_CSB: usize = 2;
pub const WATCH_SDO: usize = 3;
pub const WATCH_VDD_MIN: usize = 4;
pub const WATCH_VDDIO_MIN: usize = 5;

/// BMP280 Table 2 and BME280 Table 1 minimums, the same on both. The part starts once both
/// supplies are at or above them. Past the sheet's 3.6 V maximum it keeps running, as a real
/// part mostly does, and the ratings warn.
pub const VDD_MIN_V: f64 = 1.71;
pub const VDDIO_MIN_V: f64 = 1.2;
/// The part stops once either falls below 90 % of its minimum. The sheets give no falling
/// threshold, so the band is a guess.
pub const VDD_RELEASE_V: f64 = 0.9 * VDD_MIN_V;
pub const VDDIO_RELEASE_V: f64 = 0.9 * VDDIO_MIN_V;

/// Full current at and above the VDD minimum, faded below it.
pub const DRAW_HOLDS_ABOVE_V: f64 = VDD_MIN_V;

/// The device drives no pin of its own. The host's I2C engine drives SDI.
pub const OUTPUTS: usize = 0;

const REG_ID: usize = 0xD0;
const REG_RESET: usize = 0xE0;
const REG_CTRL_HUM: usize = 0xF2;
const REG_STATUS: usize = 0xF3;
const REG_CTRL: usize = 0xF4;
const REG_CONFIG: usize = 0xF5;
const REG_PRESS: usize = 0xF7;
const REG_TEMP: usize = 0xFA;
const REG_HUM: usize = 0xFD;

const SOFT_RESET: u8 = 0xB6;
const MEASURING: u8 = 0x08;

/// 7-bit address with SDO low. SDO high selects the next address.
pub const ADDRESS: u8 = 0x76;

const DIG_T1: i32 = 27504;
const DIG_T2: i32 = 26435;
const DIG_T3: i32 = -1000;
const DIG_P1: i64 = 36477;
const DIG_P2: i64 = -10685;
const DIG_P3: i64 = 3024;
const DIG_P4: i64 = 2855;
const DIG_P5: i64 = 140;
const DIG_P6: i64 = -7;
const DIG_P7: i64 = 15500;
const DIG_P8: i64 = -14600;
const DIG_P9: i64 = 6000;

/// The BME280's humidity trimming words. BST-BME280-DS001-24 gives no example values. These sit
/// inside Table 16's types, and with them the 16-bit raw value spans 0 to 100 %RH in about 18000
/// codes over the whole -40 to 85 °C range, near Table 2's 0.008 %RH resolution.
const DIG_H1: i32 = 75;
const DIG_H2: i32 = 362;
const DIG_H3: i32 = 0;
const DIG_H4: i32 = 313;
const DIG_H5: i32 = 50;
const DIG_H6: i32 = 30;

/// Operating range the raw value is chosen inside: -40 to 85 °C, 300 to 1100 hPa, 0 to 100 %RH.
const TEMP_MIN: f64 = -40.0;
const TEMP_MAX: f64 = 85.0;
const PRESS_MIN: f64 = 30_000.0;
const PRESS_MAX: f64 = 110_000.0;
const HUM_MIN: f64 = 0.0;
const HUM_MAX: f64 = 100.0;

/// What a skipped measurement leaves in its data registers (BMP280 Tables 21 and 22, BME280
/// Tables 20, 23 and 24).
const SKIPPED_20: i32 = 0x80000;
const SKIPPED_16: u16 = 0x8000;

/// One picosecond count of a microsecond.
const US: u64 = 1_000_000;

/// What the part draws its current for during one stretch of a measurement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    /// The BME280's fixed start of each measurement, 1 ms at 205 µA (§9.1, §9.5).
    Overhead,
    Temperature,
    Pressure,
    Humidity,
}

/// The stretches of one measurement in order, each its length in microseconds and its load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phases {
    steps: [(u64, Load); 4],
    len: usize,
}

impl Phases {
    const NONE: Phases = Phases {
        steps: [(0, Load::Overhead); 4],
        len: 0,
    };

    fn push(&mut self, us: u64, load: Load) {
        self.steps[self.len] = (us, load);
        self.len += 1;
    }

    /// The whole measurement time in microseconds.
    pub fn total_us(&self) -> u64 {
        self.steps[..self.len].iter().map(|&(us, _)| us).sum()
    }
}

/// What sets one chip apart: its id, what it reads of the world, its humidity, its timing and
/// its current.
pub trait Sensor: Clone + Copy + Debug + PartialEq + Eq + Send + 'static {
    const CHIP_ID: u8;
    const WORLD: &'static [Quantity];
    /// It has `ctrl_hum`, the humidity trimming words and the `hum` registers.
    const HUMIDITY: bool;
    /// A drop of `VDDIO` alone resets it. The BME280 resets only on `VDD` (§3.2).
    const VDDIO_RESETS: bool;
    const SLEEP_A: f64;
    const STANDBY_A: f64;
    /// `t_sb` standby in microseconds.
    fn standby_us(code: u8) -> u64;
    /// The stretches of a measurement at these oversampling counts. None when nothing runs.
    fn phases(osr_t: u32, osr_p: u32, osr_h: u32) -> Phases;
    /// The current drawn from `VDD` during a stretch with this load.
    fn amps(load: Load) -> f64;
}

/// The BMP280, BST-BMP280-DS001-26.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bmp280Sensor;

impl Sensor for Bmp280Sensor {
    const CHIP_ID: u8 = 0x58;
    const WORLD: &'static [Quantity] = &[Quantity::Temperature, Quantity::Pressure];
    const HUMIDITY: bool = false;
    const VDDIO_RESETS: bool = true;
    /// Table 2 typical `IDDSL`.
    const SLEEP_A: f64 = 0.1e-6;
    /// Table 2 typical `IDDSB`.
    const STANDBY_A: f64 = 0.2e-6;

    /// Table 11.
    fn standby_us(code: u8) -> u64 {
        match code & 0b111 {
            0 => 500,
            1 => 62_500,
            2 => 125_000,
            3 => 250_000,
            4 => 500_000,
            5 => 1_000_000,
            6 => 2_000_000,
            _ => 4_000_000,
        }
    }

    /// Table 13's typical, `1500 + 2000 * osr_t + 2000 * osr_p`. The 1.5 ms overhead sits with
    /// the temperature measurement, and pressure follows. With temperature skipped it sits with
    /// pressure. Both skipped is no conversion.
    fn phases(osr_t: u32, osr_p: u32, _osr_h: u32) -> Phases {
        let mut phases = Phases::NONE;
        if osr_t > 0 {
            phases.push(1_500 + 2_000 * u64::from(osr_t), Load::Temperature);
            if osr_p > 0 {
                phases.push(2_000 * u64::from(osr_p), Load::Pressure);
            }
        } else if osr_p > 0 {
            phases.push(1_500 + 2_000 * u64::from(osr_p), Load::Pressure);
        }
        phases
    }

    /// Table 2 typical: `IDDT` while temperature is measured and `Ipeak` while pressure is.
    fn amps(load: Load) -> f64 {
        match load {
            Load::Pressure => 720e-6,
            _ => 325e-6,
        }
    }
}

/// The BME280, BST-BME280-DS001-24.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bme280Sensor;

impl Sensor for Bme280Sensor {
    const CHIP_ID: u8 = 0x60;
    const WORLD: &'static [Quantity] = &[
        Quantity::Temperature,
        Quantity::Humidity,
        Quantity::Pressure,
    ];
    const HUMIDITY: bool = true;
    const VDDIO_RESETS: bool = false;
    /// Table 1 typical `IDDSL`.
    const SLEEP_A: f64 = 0.1e-6;
    /// Table 1 typical `IDDSB`.
    const STANDBY_A: f64 = 0.2e-6;

    /// Table 27. Codes `110` and `111` are 10 and 20 ms, where the BMP280 has 2 and 4 s.
    fn standby_us(code: u8) -> u64 {
        match code & 0b111 {
            0 => 500,
            1 => 62_500,
            2 => 125_000,
            3 => 250_000,
            4 => 500_000,
            5 => 1_000_000,
            6 => 10_000,
            _ => 20_000,
        }
    }

    /// §9.1's typical, in Figure 6's order: `1 + [2 * osr_t] + [2 * osr_p + 0.5] + [2 * osr_h +
    /// 0.5]` ms, each bracket only when that measurement runs. The 1 ms always runs.
    fn phases(osr_t: u32, osr_p: u32, osr_h: u32) -> Phases {
        let mut phases = Phases::NONE;
        phases.push(1_000, Load::Overhead);
        if osr_t > 0 {
            phases.push(2_000 * u64::from(osr_t), Load::Temperature);
        }
        if osr_p > 0 {
            phases.push(2_000 * u64::from(osr_p) + 500, Load::Pressure);
        }
        if osr_h > 0 {
            phases.push(2_000 * u64::from(osr_h) + 500, Load::Humidity);
        }
        phases
    }

    /// Table 1 typical `IDDH`, `IDDP` and `IDDT`, and §9.5's 205 µA for the fixed millisecond.
    fn amps(load: Load) -> f64 {
        match load {
            Load::Overhead => 205e-6,
            Load::Temperature => 350e-6,
            Load::Pressure => 714e-6,
            Load::Humidity => 340e-6,
        }
    }
}

/// The register file, the conversion in progress, and the IIR memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bosch<S: Sensor> {
    mem: [u8; 256],
    pointer: u8,
    /// The next byte written is a register address, as the first of each pair is.
    set_pointer: bool,
    /// Oversampling the conversion in progress was started with.
    started_t: u32,
    started_p: u32,
    started_h: u32,
    /// `osrs_h` as of the last `ctrl_meas` write that took effect (BME280 §5.4.3).
    hum_code: u8,
    measuring_until: Option<Time>,
    /// The stretches of the conversion in progress, the one it is in, and when that one ends.
    /// `None` in the last stretch.
    phases: Phases,
    phase: usize,
    phase_until: Option<Time>,
    standby_until: Option<Time>,
    /// The first `ctrl_meas` write during a conversion. A later one is ignored.
    pending_ctrl: Option<u8>,
    filter_t: Option<i32>,
    filter_p: Option<i32>,
    /// `t_fine` from the last temperature conversion, for a reading that skips it.
    t_fine: i32,
    /// Both supplies are at or above their minimums, so the part answers on I2C.
    awake: bool,
    /// The supplies that keep the registers are up: both on the BMP280, `VDD` on the BME280.
    alive: bool,
    sensor: PhantomData<S>,
}

/// The BMP280's register file and conversion.
pub type Bmp280 = Bosch<Bmp280Sensor>;
/// The BME280's register file and conversion.
pub type Bme280 = Bosch<Bme280Sensor>;

impl<S: Sensor> State for Bosch<S> {}

impl<S: Sensor> Bosch<S> {
    fn power_on() -> Bosch<S> {
        let mut mem = [0u8; 256];
        // Little-endian calibration, BMP280 Table 17 and BME280 Table 16.
        let calib: [(usize, u16); 12] = [
            (0x88, DIG_T1 as u16),
            (0x8A, DIG_T2 as u16),
            (0x8C, DIG_T3 as u16),
            (0x8E, DIG_P1 as u16),
            (0x90, DIG_P2 as u16),
            (0x92, DIG_P3 as u16),
            (0x94, DIG_P4 as u16),
            (0x96, DIG_P5 as u16),
            (0x98, DIG_P6 as u16),
            (0x9A, DIG_P7 as u16),
            (0x9C, DIG_P8 as u16),
            (0x9E, DIG_P9 as u16),
        ];
        for (at, word) in calib {
            mem[at] = word as u8;
            mem[at + 1] = (word >> 8) as u8;
        }
        mem[REG_ID] = S::CHIP_ID;
        mem[REG_PRESS] = 0x80;
        mem[REG_TEMP] = 0x80;
        if S::HUMIDITY {
            // BME280 Table 16: H4 is 0xE4 and the low nibble of 0xE5, H5 the high nibble of
            // 0xE5 and 0xE6.
            mem[0xA1] = DIG_H1 as u8;
            mem[0xE1] = DIG_H2 as u8;
            mem[0xE2] = (DIG_H2 >> 8) as u8;
            mem[0xE3] = DIG_H3 as u8;
            mem[0xE4] = (DIG_H4 >> 4) as u8;
            mem[0xE5] = ((DIG_H4 & 0x0F) | ((DIG_H5 & 0x0F) << 4)) as u8;
            mem[0xE6] = (DIG_H5 >> 4) as u8;
            mem[0xE7] = DIG_H6 as u8;
            // Table 18's reset state of `hum`.
            mem[REG_HUM] = 0x80;
        }
        Bosch {
            mem,
            pointer: 0,
            set_pointer: false,
            started_t: 0,
            started_p: 0,
            started_h: 0,
            hum_code: 0,
            measuring_until: None,
            phases: Phases::NONE,
            phase: 0,
            phase_until: None,
            standby_until: None,
            pending_ctrl: None,
            filter_t: None,
            filter_p: None,
            t_fine: 0,
            awake: false,
            alive: false,
            sensor: PhantomData,
        }
    }

    /// Asleep, in the standby between normal-mode measurements, or measuring. Off, it draws what
    /// it draws on powering up, asleep. The sheets give no draw there, and with one load on both
    /// sides of the start no supply can fall back under it.
    fn supply_amps(&self) -> f64 {
        if self.measuring_until.is_some() {
            S::amps(self.phases.steps[self.phase].1)
        } else if self.standby_until.is_some() {
            S::STANDBY_A
        } else {
            S::SLEEP_A
        }
    }

    fn store(&mut self, base: usize, adc: i32) {
        let raw = (adc.clamp(0, 0xF_FFFF) as u32) << 4;
        self.mem[base] = (raw >> 16) as u8;
        self.mem[base + 1] = (raw >> 8) as u8;
        self.mem[base + 2] = raw as u8;
    }

    fn store_humidity(&mut self, adc: u16) {
        self.mem[REG_HUM] = (adc >> 8) as u8;
        self.mem[REG_HUM + 1] = adc as u8;
    }

    /// Every data register of a measurement that skipped them all.
    fn store_skipped(&mut self) {
        self.store(REG_TEMP, SKIPPED_20);
        self.store(REG_PRESS, SKIPPED_20);
        if S::HUMIDITY {
            self.store_humidity(SKIPPED_16);
        }
    }

    fn capture(&mut self, cx: &Cx) {
        let (temp, pressure) = world_sample(cx);
        if self.started_t == 0 {
            self.store(REG_TEMP, SKIPPED_20);
        } else {
            let (adc, t_fine) = adc_for_temperature(temp);
            self.t_fine = t_fine;
            let coeff = filter_coeff(self.mem[REG_CONFIG]);
            let adc = iir(&mut self.filter_t, coeff, adc);
            self.store(REG_TEMP, adc);
        }
        if self.started_p == 0 {
            self.store(REG_PRESS, SKIPPED_20);
        } else {
            let adc = adc_for_pressure(self.t_fine, pressure);
            let coeff = filter_coeff(self.mem[REG_CONFIG]);
            let adc = iir(&mut self.filter_p, coeff, adc);
            self.store(REG_PRESS, adc);
        }
        if S::HUMIDITY {
            // BME280 §3.4.4: humidity has no IIR filter.
            let adc = if self.started_h == 0 {
                SKIPPED_16
            } else {
                adc_for_humidity(self.t_fine, humidity_sample(cx))
            };
            self.store_humidity(adc);
        }
    }

    fn kick(&mut self, at: Time) {
        let mode = self.mem[REG_CTRL] & 0b11;
        if mode == 0 {
            return;
        }
        self.started_t = osr_count(self.mem[REG_CTRL] >> 5);
        self.started_p = osr_count(self.mem[REG_CTRL] >> 2);
        self.started_h = if S::HUMIDITY {
            osr_count(self.hum_code)
        } else {
            0
        };
        let phases = S::phases(self.started_t, self.started_p, self.started_h);
        if phases.len == 0 {
            self.store_skipped();
            self.after_conversion(at);
            return;
        }
        self.mem[REG_STATUS] |= MEASURING;
        self.phases = phases;
        self.phase = 0;
        self.phase_until = if phases.len > 1 {
            after(at, phases.steps[0].0)
        } else {
            None
        };
        self.measuring_until = after(at, phases.total_us());
    }

    /// A `ctrl_meas` write takes effect, and with it the `ctrl_hum` written before it (BME280
    /// §5.4.3).
    fn take_ctrl(&mut self, at: Time, byte: u8) {
        self.mem[REG_CTRL] = byte;
        if S::HUMIDITY {
            self.hum_code = self.mem[REG_CTRL_HUM] & 0b111;
        }
        self.kick(at);
    }

    fn after_conversion(&mut self, at: Time) {
        if let Some(byte) = self.pending_ctrl.take() {
            self.take_ctrl(at, byte);
            return;
        }
        let mode = self.mem[REG_CTRL] & 0b11;
        if mode == 0b11 {
            self.standby_until = after(at, S::standby_us(self.mem[REG_CONFIG] >> 5));
        } else if mode != 0 {
            self.mem[REG_CTRL] &= !0b11;
        }
    }

    fn finish(&mut self, cx: &Cx, at: Time) {
        self.measuring_until = None;
        self.phase_until = None;
        self.phase = 0;
        self.mem[REG_STATUS] &= !MEASURING;
        self.capture(cx);
        self.after_conversion(at);
    }

    fn write_ctrl(&mut self, at: Time, byte: u8) {
        if self.measuring_until.is_some() {
            if self.pending_ctrl.is_none() {
                self.pending_ctrl = Some(byte);
            }
            return;
        }
        self.standby_until = None;
        self.take_ctrl(at, byte);
    }

    /// BME280 §3.3.1: while a mode write waits for the conversion to end, a `ctrl_hum` write is
    /// ignored. Otherwise it is kept, and the next `ctrl_meas` write applies it.
    fn write_ctrl_hum(&mut self, byte: u8) {
        if self.pending_ctrl.is_none() {
            self.mem[REG_CTRL_HUM] = byte & 0b111;
        }
    }

    /// §4.3.5: a write in normal mode may be ignored. Sleep and forced take it. A write in normal
    /// mode that would change `config` warns `config_in_normal` once and is dropped; one that
    /// leaves `config` unchanged stays silent. A change of `filter` clears the IIR memory.
    /// `spi3w_en` names 3-wire SPI, which is not modelled.
    fn write_config(&mut self, cx: &mut Cx, at: Time, byte: u8) {
        if self.mem[REG_CTRL] & 0b11 == 0b11 {
            if byte != self.mem[REG_CONFIG] {
                cx.broke("config_in_normal", at);
            }
            return;
        }
        let old = (self.mem[REG_CONFIG] >> 2) & 0b111;
        let new = (byte >> 2) & 0b111;
        self.mem[REG_CONFIG] = byte;
        if old != new {
            self.filter_t = None;
            self.filter_p = None;
        }
        if byte & 1 == 1 {
            cx.unmodeled("spi3w", at);
        }
    }
}

impl<S: Sensor> Device for Bosch<S> {
    const WORLD: &'static [Quantity] = S::WORLD;

    fn new(_params: &Params<'_>) -> Result<Bosch<S>, Error> {
        Ok(Bosch::power_on())
    }

    fn run_until(&mut self, cx: &mut Cx, limit: Time) -> Option<Stop> {
        let next = [self.phase_until, self.measuring_until, self.standby_until]
            .into_iter()
            .flatten()
            .min();
        let at = next.filter(|&at| at <= limit)?;
        if self.phase_until == Some(at) {
            self.phase += 1;
            self.phase_until = if self.phase + 1 < self.phases.len {
                after(at, self.phases.steps[self.phase].0)
            } else {
                None
            };
        }
        if self.measuring_until == Some(at) {
            self.finish(cx, at);
        } else if self.standby_until == Some(at) {
            self.standby_until = None;
            self.kick(at);
        }
        Some(Stop {
            at,
            sample: false,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        Drives::OFF
    }

    fn draw(&self) -> Draw {
        Draw {
            amps: self.supply_amps(),
            holds_above_v: DRAW_HOLDS_ABOVE_V,
        }
    }

    /// CSB low is SPI mode while the part is powered, and the host holds the I2C engine there. A
    /// supply below its minimum is not that mode: the part is off, so it does nothing and the
    /// next power-up starts from reset. The BME280 keeps its registers while only `VDDIO` is down (BST-BME280-DS001-24 §3.2) and
    /// answers again when it returns.
    fn input(&mut self, _cx: &mut Cx, _at: Time, levels: orbe_model::Levels) {
        let vdd = levels.high(WATCH_VDD_MIN);
        let powered = vdd && levels.high(WATCH_VDDIO_MIN);
        let alive = if S::VDDIO_RESETS { powered } else { vdd };
        if self.alive && !alive {
            *self = Bosch::power_on();
        }
        self.alive = alive;
        self.awake = powered;
    }
}

impl<S: Sensor> I2cTarget for Bosch<S> {
    fn awake(&self) -> bool {
        self.awake
    }

    fn start(&mut self, _cx: &mut Cx, _at: Time, dir: Dir) {
        if dir == Dir::Write {
            self.set_pointer = true;
        }
    }

    fn write(&mut self, cx: &mut Cx, at: Time, byte: u8) -> Ack {
        if self.set_pointer {
            self.pointer = byte;
            self.set_pointer = false;
            return Ack::Yes;
        }
        self.set_pointer = true;
        match usize::from(self.pointer) {
            REG_CTRL => self.write_ctrl(at, byte),
            REG_CONFIG => self.write_config(cx, at, byte),
            REG_CTRL_HUM if S::HUMIDITY => self.write_ctrl_hum(byte),
            // §4.3.2: the power-on-reset procedure. The supplies stay up, so the part stays awake.
            REG_RESET if byte == SOFT_RESET => {
                *self = Bosch {
                    set_pointer: true,
                    awake: self.awake,
                    alive: self.alive,
                    ..Bosch::power_on()
                }
            }
            _ => {}
        }
        Ack::Yes
    }

    fn read(&mut self, _cx: &mut Cx, _at: Time) -> u8 {
        let byte = self.mem[usize::from(self.pointer)];
        self.pointer = self.pointer.wrapping_add(1);
        byte
    }

    /// In SPI mode the part answers no I2C address, which is a wiring mistake for a sketch that
    /// sends one. A sketch that talks SPI to it is right, and this model answers none.
    fn talked_while_held(&mut self, cx: &mut Cx, at: Time, talk: Talk) {
        match talk {
            Talk::Address => cx.broke("spi", at),
            Talk::Spi => cx.unmodeled("spi", at),
        }
    }
}

/// Temperature in 0.01 °C and pressure in Pa, clamped to the operating range.
fn world_sample(cx: &Cx) -> (i32, i64) {
    let temp = cx.world(Quantity::Temperature).clamp(TEMP_MIN, TEMP_MAX);
    let pressure = cx.world(Quantity::Pressure).clamp(PRESS_MIN, PRESS_MAX);
    ((temp * 100.0).round() as i32, pressure.round() as i64)
}

/// Relative humidity in Q22.10 %RH, clamped to the operating range.
fn humidity_sample(cx: &Cx) -> i32 {
    let humidity = cx.world(Quantity::Humidity).clamp(HUM_MIN, HUM_MAX);
    (humidity * 1024.0).round() as i32
}

fn after(at: Time, us: u64) -> Option<Time> {
    at.as_ps()
        .checked_add(us.checked_mul(US)?)
        .map(Time::from_ps)
}

/// Oversampling count for an `osrs` code. `000` skips. `101` and above are ×16 (BMP280 Tables
/// 21 and 22, BME280 Tables 20, 23 and 24).
pub(crate) fn osr_count(code: u8) -> u32 {
    match code & 0b111 {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 4,
        4 => 8,
        _ => 16,
    }
}

/// IIR coefficient, BMP280 Table 6 and BME280 Table 28. Off is a pass-through. Codes past 16
/// stay at 16.
fn filter_coeff(config: u8) -> i32 {
    match (config >> 2) & 0b111 {
        0 => 1,
        1 => 2,
        2 => 4,
        3 => 8,
        _ => 16,
    }
}

/// §3.3.3. A cleared memory, and a coefficient of 1, pass `adc` through and that value becomes
/// the memory. A write that changes `filter` clears it before the next sample.
fn iir(memory: &mut Option<i32>, coeff: i32, adc: i32) -> i32 {
    let out = match (*memory, coeff) {
        (Some(old), coeff) if coeff > 1 => (old * (coeff - 1) + adc) / coeff,
        _ => adc,
    };
    *memory = Some(out);
    out
}

/// BMP280 §3.11.3 `bmp280_compensate_T_int32`, the same as BME280 §4.2.3
/// `BME280_compensate_T_int32`. Returns hundredths of a degree and `t_fine`.
pub(crate) fn compensate_temperature(adc_t: i32) -> (i32, i32) {
    let var1 = (((adc_t >> 3) - (DIG_T1 << 1)) * DIG_T2) >> 11;
    let var2 = (((((adc_t >> 4) - DIG_T1) * ((adc_t >> 4) - DIG_T1)) >> 12) * DIG_T3) >> 14;
    let t_fine = var1 + var2;
    let temp = (t_fine * 5 + 128) >> 8;
    (temp, t_fine)
}

/// BMP280 §3.11.3 `bmp280_compensate_P_int64`, the same as BME280 §4.2.3
/// `BME280_compensate_P_int64`. Pressure in Q24.8 pascals.
pub(crate) fn compensate_pressure(t_fine: i32, adc_p: i32) -> i64 {
    let var1 = i64::from(t_fine) - 128_000;
    let mut var2 = var1 * var1 * DIG_P6;
    var2 += (var1 * DIG_P5) << 17;
    var2 += DIG_P4 << 35;
    let mut var1 = ((var1 * var1 * DIG_P3) >> 8) + ((var1 * DIG_P2) << 12);
    var1 = (((1_i64 << 47) + var1) * DIG_P1) >> 33;
    if var1 == 0 {
        return 0;
    }
    let mut p = 1_048_576 - i64::from(adc_p);
    p = (((p << 31) - var2) * 3125) / var1;
    let var1 = (DIG_P9 * (p >> 13) * (p >> 13)) >> 25;
    let var2 = (DIG_P8 * p) >> 19;
    ((p + var1 + var2) >> 8) + (DIG_P7 << 4)
}

/// BME280 §4.2.3 `bme280_compensate_H_int32`. Humidity in Q22.10 %RH. The sheet's code is 32-bit
/// and fits it over the operating range with these trimming words. This runs it in 64 bits, which
/// gives the same result there and cannot overflow on a raw value outside it.
pub(crate) fn compensate_humidity(t_fine: i32, adc_h: i32) -> i32 {
    let (h1, h2, h3, h4, h5, h6) = (
        i64::from(DIG_H1),
        i64::from(DIG_H2),
        i64::from(DIG_H3),
        i64::from(DIG_H4),
        i64::from(DIG_H5),
        i64::from(DIG_H6),
    );
    let v = i64::from(t_fine) - 76_800;
    let scale = (((((v * h6) >> 10) * (((v * h3) >> 11) + 32_768)) >> 10) + 2_097_152) * h2;
    let mut v = ((((i64::from(adc_h) << 14) - (h4 << 20) - (h5 * v)) + 16_384) >> 15)
        * ((scale + 8_192) >> 14);
    v -= ((((v >> 15) * (v >> 15)) >> 7) * h1) >> 4;
    let v = v.clamp(0, 419_430_400);
    (v >> 12) as i32
}

/// The raw temperature whose compensated hundredths are `hundredths`, and its `t_fine`.
pub(crate) fn adc_for_temperature(hundredths: i32) -> (i32, i32) {
    let mut lo = 0i32;
    let mut hi = 0xF_FFFF;
    let mut best = (i32::MAX, 0i32, 0i32);
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let (got, t_fine) = compensate_temperature(mid);
        let err = (got - hundredths).abs();
        if err < best.0 || (err == best.0 && mid < best.1) {
            best = (err, mid, t_fine);
        }
        if got < hundredths {
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    (best.1, best.2)
}

/// The raw pressure whose compensated Q24.8 value is nearest `pascals` * 256.
pub(crate) fn adc_for_pressure(t_fine: i32, pascals: i64) -> i32 {
    let target = pascals.saturating_mul(256);
    let mut lo = 0i32;
    let mut hi = 0xF_FFFF;
    let increasing = compensate_pressure(t_fine, hi) > compensate_pressure(t_fine, lo);
    let mut best = (i64::MAX, 0i32);
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let got = compensate_pressure(t_fine, mid);
        let err = (got - target).abs();
        if err < best.0 {
            best = (err, mid);
        }
        if got == target {
            return mid;
        }
        if (got < target) == increasing {
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    best.1
}

/// The lowest raw humidity whose compensated Q22.10 value is nearest `q10`. The compensation
/// rises with the raw value and holds flat at 0 and 100 %RH, so the nearest is the first code
/// at or above `q10` or the one before it.
pub(crate) fn adc_for_humidity(t_fine: i32, q10: i32) -> u16 {
    let mut lo = 0i32;
    let mut hi = 0x1_0000;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if compensate_humidity(t_fine, mid) < q10 {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let above = lo.min(0xFFFF);
    let below = (lo - 1).max(0);
    let err = |adc: i32| (compensate_humidity(t_fine, adc) - q10).abs();
    let nearest = if err(below) <= err(above) {
        below
    } else {
        above
    };
    // The first code of a flat run, so 0 %RH is raw 0's run start and the search is stable.
    let flat = compensate_humidity(t_fine, nearest);
    let mut first = nearest;
    while first > 0 && compensate_humidity(t_fine, first - 1) == flat {
        first -= 1;
    }
    first as u16
}
