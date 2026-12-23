//! The InvenSense MPU-6050 as an I2C target: three accelerometer axes and three gyroscope axes
//! from the part's live inputs, and its temperature sensor from the world.
//!
//! Two documents. PS-MPU-6000A-00 Revision 3.4 is the product specification and RM-MPU-6000A-00
//! Revision 4.2 the register map. The 7-bit address is `0b110100X`, with `X` the `AD0` level, so
//! `0x68` or `0x69` (PS §9.2). Every register resets to `0x00` but `PWR_MGMT_1`, which resets to
//! `0x40`, and `WHO_AM_I`, which reads `0x68` (RM §3). So the part powers up asleep and its data
//! registers read zero until a sketch clears `SLEEP` (RM §4.28).
//!
//! The user-facing data registers copy the sensors whenever the serial interface is idle, so a
//! burst read of `0x3B..=0x48` reads one sampling instant (RM §4.17 to §4.19). The model takes
//! that copy as each transfer starts. A sample scales by the full-scale range `AFS_SEL` and
//! `FS_SEL` select (PS §6.1 and §6.2, RM §4.4 and §4.5), rounds, and saturates to `i16`.
//! The temperature is `TEMP_OUT / 340 + 36.53` °C (RM §4.18).
//!
//! The model does not run the sample rate, the digital low-pass filter, the FIFO, the DMP, the
//! auxiliary I2C master or bypass, the interrupt pin, FSYNC, low-power cycling, axis standby or
//! self-test. A write that turns one of the last seven on warns `chip.unmodeled_feature` once, so a sketch that
//! counts on one is told.

use orbe_model::{
    Ack, Cx, Device, Dir, Draw, Drives, Error, I2cTarget, Levels, Params, Quantity, State, Stop,
    Time,
};

/// Watch order: SCL, SDA, AD0, then the two supplies. A supply watch turns high once that rail
/// rises to its PS §6.3 minimum, and low once it falls below its release level.
pub const WATCH_SCL: usize = 0;
pub const WATCH_SDA: usize = 1;
pub const WATCH_AD0: usize = 2;
pub const WATCH_VDD_MIN: usize = 3;
pub const WATCH_VLOGIC_MIN: usize = 4;

/// PS §6.3 (p. 14), the MPU-6050's `VDD` from 2.375 V to 3.46 V and `VLOGIC` from 1.71 V to `VDD`.
/// The part starts once both are at or above their minimums. Past the maximum it keeps running,
/// and the ratings warn.
pub const VDD_MIN_V: f64 = 2.375;
pub const VLOGIC_MIN_V: f64 = 1.71;
/// The part stops once either falls below 90 % of its minimum. The sheet gives no falling
/// threshold, so the band is a guess.
pub const VDD_RELEASE_V: f64 = 0.9 * VDD_MIN_V;
pub const VLOGIC_RELEASE_V: f64 = 0.9 * VLOGIC_MIN_V;

/// PS §6.3 (p. 14) typical supply current from `VDD`: gyroscope and accelerometer with the DMP
/// off, 3.8 mA, and full-chip idle, 5 µA, which is sleep.
pub const MEASURING_A: f64 = 3.8e-3;
pub const SLEEP_A: f64 = 5e-6;

/// The device drives no pin of its own. The host's I2C engine drives SDA.
pub const OUTPUTS: usize = 0;

/// 7-bit address with `AD0` low. `AD0` high selects the next address.
pub const ADDRESS: u8 = 0x68;

/// The live inputs, in [`Device::INPUTS`] order: acceleration in g and rotation in degrees per
/// second.
pub const ACCEL_X: usize = 0;
pub const GYRO_X: usize = 3;

const REG_GYRO_CONFIG: u8 = 0x1B;
const REG_ACCEL_CONFIG: u8 = 0x1C;
const REG_FIFO_EN: u8 = 0x23;
const REG_INT_PIN_CFG: u8 = 0x37;
const REG_INT_ENABLE: u8 = 0x38;
const REG_INT_STATUS: u8 = 0x3A;
const REG_ACCEL_XOUT_H: u8 = 0x3B;
const REG_TEMP_OUT_H: u8 = 0x41;
const REG_GYRO_XOUT_H: u8 = 0x43;
const REG_CONFIG: u8 = 0x1A;
const REG_SIGNAL_PATH_RESET: u8 = 0x68;
const REG_USER_CTRL: u8 = 0x6A;
const REG_PWR_MGMT_1: u8 = 0x6B;
const REG_PWR_MGMT_2: u8 = 0x6C;
const REG_FIFO_COUNT_H: u8 = 0x72;
const REG_FIFO_COUNT_L: u8 = 0x73;
const REG_FIFO_R_W: u8 = 0x74;
const REG_WHO_AM_I: u8 = 0x75;

/// RM §3 (p. 8): `PWR_MGMT_1` resets to `0x40`, `SLEEP` set, and `WHO_AM_I` reads `0x68`
/// (§4.32), whatever `AD0` is.
const PWR_MGMT_1_RESET: u8 = 0x40;
const WHO_AM_I: u8 = 0x68;

/// RM §4.28 (pp. 40-41) `PWR_MGMT_1`.
const DEVICE_RESET: u8 = 0x80;
const SLEEP: u8 = 0x40;
const CYCLE: u8 = 0x20;
const TEMP_DIS: u8 = 0x08;
const CLKSEL: u8 = 0x07;
/// `CLKSEL` 7 stops the clock and keeps the timing generator in reset.
const CLOCK_STOPPED: u8 = 0x07;

/// RM §4.27 (pp. 38-39) `USER_CTRL`. The reset bits clear themselves. Bit 7, which RM Rev 4.2
/// leaves undocumented, is the DMP's enable in InvenSense's own DMP driver.
const DMP_EN: u8 = 0x80;
const FIFO_EN: u8 = 0x40;
const I2C_MST_EN: u8 = 0x20;
const SELF_CLEARING: u8 = 0x0F;
const SIG_COND_RESET: u8 = 0x01;

/// RM §4.14 (pp. 26-27) `INT_PIN_CFG`.
const FSYNC_INT_EN: u8 = 0x04;
const I2C_BYPASS_EN: u8 = 0x02;

/// RM §4.3 `CONFIG` bits 5:3, `EXT_SYNC_SET`, which latches FSYNC into a data register.
const EXT_SYNC_SET: u8 = 0x38;

/// RM §4.4 and §4.5 (pp. 14-15): the three self-test bits of `GYRO_CONFIG` and `ACCEL_CONFIG`.
const SELF_TEST: u8 = 0xE0;

/// RM §4.16 `INT_STATUS` bit 0, `DATA_RDY_INT`.
const DATA_RDY: u8 = 0x01;

/// The first and last registers of the user-facing data set, `ACCEL_XOUT_H` to `GYRO_ZOUT_L`.
const DATA_LAST: u8 = 0x48;

/// PS §6.2 (p. 13) and RM §4.17 (p. 29): accelerometer sensitivity at `AFS_SEL` 0, ±2 g. Each step of
/// `AFS_SEL` doubles the range and halves this, to 2048 LSB/g at ±16 g.
const ACCEL_LSB_PER_G: f64 = 16_384.0;

/// PS §6.1 (p. 12) and RM §4.19 (p. 31): gyroscope sensitivity for `FS_SEL` 0 to 3, ±250, ±500, ±1000 and
/// ±2000 °/s.
const GYRO_LSB_PER_DPS: [f64; 4] = [131.0, 65.5, 32.8, 16.4];

/// RM §4.18 (p. 30): temperature in °C is `TEMP_OUT / 340 + 36.53`. PS §6.3 gives the same
/// 340 LSB/°C.
const TEMP_LSB_PER_C: f64 = 340.0;
const TEMP_OFFSET_C: f64 = 36.53;

/// The register file and the transfer state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mpu6050 {
    mem: [u8; 128],
    pointer: u8,
    set_pointer: bool,
    /// Both supplies are at or above their PS §6.3 minimums.
    awake: bool,
}

impl State for Mpu6050 {}

impl Mpu6050 {
    const fn power_on() -> Mpu6050 {
        let mut mem = [0u8; 128];
        mem[REG_PWR_MGMT_1 as usize] = PWR_MGMT_1_RESET;
        mem[REG_WHO_AM_I as usize] = WHO_AM_I;
        Mpu6050 {
            mem,
            pointer: 0,
            set_pointer: false,
            awake: false,
        }
    }

    fn reg(&self, reg: u8) -> u8 {
        self.mem[usize::from(reg & 0x7F)]
    }

    fn set(&mut self, reg: u8, byte: u8) {
        self.mem[usize::from(reg & 0x7F)] = byte;
    }

    /// Whether the sensors sample: powered, out of sleep, and with a running clock.
    fn sampling(&self) -> bool {
        let power = self.reg(REG_PWR_MGMT_1);
        self.awake && power & SLEEP == 0 && power & CLKSEL != CLOCK_STOPPED
    }

    fn put(&mut self, reg: u8, value: i16) {
        let [high, low] = value.to_be_bytes();
        self.set(reg, high);
        self.set(reg + 1, low);
    }

    /// RM §4.17 to §4.19: the user-facing registers copy the sensors while the serial interface
    /// is idle, which is just before a transfer starts.
    fn sample(&mut self, cx: &Cx) {
        if !self.sampling() {
            return;
        }
        let afs_sel = (self.reg(REG_ACCEL_CONFIG) >> 3) & 0b11;
        let accel_lsb = ACCEL_LSB_PER_G / f64::from(1u8 << afs_sel);
        let fs_sel = (self.reg(REG_GYRO_CONFIG) >> 3) & 0b11;
        let gyro_lsb = GYRO_LSB_PER_DPS[usize::from(fs_sel)];
        for axis in 0..3u8 {
            let at = REG_ACCEL_XOUT_H + 2 * axis;
            self.put(
                at,
                saturate(cx.input(ACCEL_X + usize::from(axis)) * accel_lsb),
            );
            let at = REG_GYRO_XOUT_H + 2 * axis;
            self.put(
                at,
                saturate(cx.input(GYRO_X + usize::from(axis)) * gyro_lsb),
            );
        }
        if self.reg(REG_PWR_MGMT_1) & TEMP_DIS == 0 {
            let celsius = cx.world(Quantity::Temperature);
            self.put(
                REG_TEMP_OUT_H,
                saturate((celsius - TEMP_OFFSET_C) * TEMP_LSB_PER_C),
            );
        }
    }

    /// RM §4.28. `DEVICE_RESET` puts every register back to its reset value and clears itself.
    /// `CYCLE` out of sleep is the low-power accelerometer mode, which is not modelled.
    fn write_power(&mut self, cx: &mut Cx, at: Time, byte: u8) {
        if byte & DEVICE_RESET != 0 {
            *self = Mpu6050 {
                awake: self.awake,
                ..Mpu6050::power_on()
            };
            return;
        }
        if byte & CYCLE != 0 && byte & SLEEP == 0 {
            cx.unmodeled("low_power", at);
        }
        self.set(REG_PWR_MGMT_1, byte);
    }

    /// RM §4.27. A set `SIG_COND_RESET` clears the sensor registers.
    fn write_user_ctrl(&mut self, cx: &mut Cx, at: Time, byte: u8) {
        if byte & DMP_EN != 0 {
            cx.unmodeled("dmp", at);
        }
        if byte & FIFO_EN != 0 {
            cx.unmodeled("fifo", at);
        }
        if byte & I2C_MST_EN != 0 {
            cx.unmodeled("aux_i2c", at);
        }
        if byte & SIG_COND_RESET != 0 {
            for reg in REG_ACCEL_XOUT_H..=DATA_LAST {
                self.set(reg, 0);
            }
        }
        self.set(REG_USER_CTRL, byte & !SELF_CLEARING);
    }

    fn write_reg(&mut self, cx: &mut Cx, at: Time, reg: u8, byte: u8) {
        match reg {
            REG_PWR_MGMT_1 => self.write_power(cx, at, byte),
            REG_USER_CTRL => self.write_user_ctrl(cx, at, byte),
            REG_PWR_MGMT_2 => {
                if byte != 0 {
                    cx.unmodeled("low_power", at);
                }
                self.set(reg, byte);
            }
            REG_GYRO_CONFIG | REG_ACCEL_CONFIG => {
                if byte & SELF_TEST != 0 {
                    cx.unmodeled("self_test", at);
                }
                self.set(reg, byte);
            }
            REG_CONFIG => {
                if byte & EXT_SYNC_SET != 0 {
                    cx.unmodeled("interrupt", at);
                }
                self.set(reg, byte);
            }
            REG_FIFO_EN => {
                if byte != 0 {
                    cx.unmodeled("fifo", at);
                }
                self.set(reg, byte);
            }
            REG_INT_PIN_CFG => {
                if byte & I2C_BYPASS_EN != 0 {
                    cx.unmodeled("aux_i2c", at);
                }
                if byte & FSYNC_INT_EN != 0 {
                    cx.unmodeled("interrupt", at);
                }
                self.set(reg, byte);
            }
            REG_INT_ENABLE => {
                if byte != 0 {
                    cx.unmodeled("interrupt", at);
                }
                self.set(reg, byte);
            }
            // Bank select, memory start address, memory read/write and program start: the DMP's
            // memory, which the register map leaves undocumented.
            0x6D..=0x70 => cx.unmodeled("dmp", at),
            REG_FIFO_R_W => cx.unmodeled("fifo", at),
            // The status, data, FIFO count and identity registers are read-only.
            // SIGNAL_PATH_RESET resets the analog paths and keeps the sensor registers (RM §4.26).
            REG_INT_STATUS..=0x60
            | REG_SIGNAL_PATH_RESET
            | REG_FIFO_COUNT_H
            | REG_FIFO_COUNT_L
            | REG_WHO_AM_I => {}
            // Configuration the model keeps without running it, such as the sample rate divider,
            // the low-pass filter and the auxiliary master's slave registers.
            _ => self.set(reg, byte),
        }
    }
}

/// Rounded to the nearest count, and held to the register's `i16` range.
fn saturate(counts: f64) -> i16 {
    counts
        .round()
        .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
}

impl Device for Mpu6050 {
    const WORLD: &'static [Quantity] = &[Quantity::Temperature];
    const INPUTS: &'static [&'static str] = &[
        "accel_x", "accel_y", "accel_z", "gyro_x", "gyro_y", "gyro_z",
    ];

    fn new(_params: &Params<'_>) -> Result<Mpu6050, Error> {
        Ok(Mpu6050::power_on())
    }

    fn run_until(&mut self, _cx: &mut Cx, _limit: Time) -> Option<Stop> {
        None
    }

    fn drive(&self) -> Drives {
        Drives::OFF
    }

    /// Off, it draws what it draws on powering up, faded below the minimum. The sheet gives no
    /// draw there, and with one load on both sides of the start no supply can fall back under it.
    fn draw(&self) -> Draw {
        let amps = if self.sampling() {
            MEASURING_A
        } else {
            SLEEP_A
        };
        Draw {
            amps,
            holds_above_v: VDD_MIN_V,
        }
    }

    /// With either supply down the part is off: it does nothing, and the next power-up starts
    /// from the reset values, asleep.
    fn input(&mut self, _cx: &mut Cx, _at: Time, levels: Levels) {
        let powered = levels.high(WATCH_VDD_MIN) && levels.high(WATCH_VLOGIC_MIN);
        if self.awake && !powered {
            *self = Mpu6050::power_on();
        }
        self.awake = powered;
    }
}

impl I2cTarget for Mpu6050 {
    fn awake(&self) -> bool {
        self.awake
    }

    fn start(&mut self, cx: &mut Cx, _at: Time, dir: Dir) {
        self.sample(cx);
        if dir == Dir::Write {
            self.set_pointer = true;
        }
    }

    fn write(&mut self, cx: &mut Cx, at: Time, byte: u8) -> Ack {
        if self.set_pointer {
            self.pointer = byte & 0x7F;
            self.set_pointer = false;
            return Ack::Yes;
        }
        let reg = self.pointer;
        self.pointer = (self.pointer + 1) & 0x7F;
        self.write_reg(cx, at, reg, byte);
        Ack::Yes
    }

    /// The pointer moves on after each byte. `INT_STATUS` reads `DATA_RDY_INT` set while the
    /// sensors sample, since each transfer starts on a fresh copy. The FIFO stays empty.
    fn read(&mut self, cx: &mut Cx, at: Time) -> u8 {
        let reg = self.pointer;
        self.pointer = (self.pointer + 1) & 0x7F;
        match reg {
            REG_INT_STATUS => {
                if self.sampling() {
                    DATA_RDY
                } else {
                    0
                }
            }
            REG_FIFO_COUNT_H | REG_FIFO_COUNT_L => 0,
            REG_FIFO_R_W => {
                cx.unmodeled("fifo", at);
                0
            }
            0x6D..=0x70 => {
                cx.unmodeled("dmp", at);
                0
            }
            _ => self.reg(reg),
        }
    }
}
