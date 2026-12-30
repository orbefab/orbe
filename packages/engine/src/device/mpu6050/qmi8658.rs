//! The QST QMI8658 as an I2C target: three accelerometer axes and three gyroscope axes from the
//! part's live inputs, and its temperature sensor from the world. The host's I2C engine runs `SCL`
//! and `SDA` and hands this device each transfer's bytes.
//!
//! `Sheet` is QST's QMI8658A Datasheet Rev A of 2022-06-20, and each fact names its section or
//! table. The QMI8658C datasheet Rev 0.9 has the same registers. The parts sold as a QMI8658C answer
//! with this sheet's revision, so the model follows this one where the two differ.
//! `docs/engine/netlist.md` lists where they do.
//!
//! What the Sheet leaves open is an estimate, and says so. The public drivers named beside an
//! estimate are SensorLib at 93d109d, ESPHome at 404cf39, NuttX at 6e3fe89 and Waveshare's
//! component at fd97775.
//!
//! Each sensor samples at its output rate, and the registers hold that sample until the next. A
//! read is no part of it, so a read that runs across a sample mixes the two, as the Sheet warns
//! (6.3), unless the host locks the sample (13).
//!
//! The model does not run SPI, the FIFO, the motion engines, self-test, calibration or the filters'
//! delay. An access that turns one of those on, but the filters, warns `chip.unmodeled_feature`
//! once.

use super::axes::{ACCEL_X, AXES, GYRO_X, counts};
use orbe_model::{
    Ack, Cx, Device, Dir, Draw, Drive, Drives, Error, I2cTarget, Levels, Params, Quantity, State,
    Stop, Talk, Time,
};

/// Watch order: SCL, SDA, SA0, the two supplies, then CS. A supply watch turns high once that rail
/// rises to its minimum, and low once it falls below its release level.
pub const WATCH_SCL: usize = 0;
pub const WATCH_SDA: usize = 1;
pub const WATCH_SA0: usize = 2;
pub const WATCH_VDD_MIN: usize = 3;
pub const WATCH_VDDIO_MIN: usize = 4;
pub const WATCH_CS: usize = 5;

/// It drives `INT1` and `INT2`, and pulls `SA0` and `CS` up. The host's I2C engine drives SDA.
pub const OUTPUTS: usize = 4;

/// 7-bit address with `SA0` low, and with `SA0` high or open (16.3.1).
pub const ADDRESS: u8 = 0x6B;
pub const ADDRESS_HIGH: u8 = 0x6A;

/// Ohm, from `SA0` and from `CS` to `VDDIO` (16.3.1 and 5.10.6.12). So an open `CS` is I2C.
pub const PULL_UP_OHM: f64 = 200_000.0;

/// The least operating `VDD` and `VDDIO` (Table 6).
pub const VDD_MIN_V: f64 = 1.71;
/// The part stops once either falls below 90 % of its minimum. The Sheet gives no falling
/// threshold, so the band is a guess.
pub const VDD_RELEASE_V: f64 = 0.9 * VDD_MIN_V;

const MS: u64 = 1_000_000_000;

/// From power-on or a reset until it acknowledges its address, the Sheet's "about 200us Startup
/// Delay" (3.3.1). SensorLib 0.3.3 asks right after its reset and gives up on a chip that is silent
/// for longer.
const SILENT_PS: u64 = MS / 5;
/// From the same moment until it has started. The Sheet says at most 15 ms (Tables 7 and 8), and
/// NuttX and ESPHome wait just that. An estimate a little under it.
const START_PS: u64 = 14 * MS;

/// From a sensor's enable bit to its first sample, the accelerometer's and then the gyroscope's
/// (7.3). The filter needs 3 more periods until the values are right, and the Sheet does not say
/// what they are until then. The model gives them right from the first.
const WAKE_PS: [u64; 2] = [3 * MS, 150 * MS];

/// Hertz, at `aODR` 12 to 15 (Table 22).
const LOW_POWER_HZ: [u64; 4] = [128, 21, 11, 3];

/// How long a sensor may be on at a rate that Table 22 does not have. A driver turns the two on one
/// after the other, and the accelerometer's fast rates are there only once the gyroscope is on.
/// SensorLib sets the gyroscope up in between, which takes some milliseconds. An estimate.
const NO_RATE_PS: u64 = 20 * MS;

/// The temperature sensor's period, 8 Hz (Table 18).
const TEMPERATURE_PS: u64 = 125 * MS;

/// Ampere, typical, with the filters off (Tables 15 to 17), at the rates of `aODR` 3 to 8 and of 12
/// to 15 with the accelerometer alone, then of `gODR` 0 to 8 with the gyroscope alone and with both.
const ACCEL_A: [f64; 6] = [182e-6, 155e-6, 142e-6, 134e-6, 133e-6, 132e-6];
const ACCEL_LOW_POWER_A: [f64; 4] = [55e-6, 42e-6, 35e-6, 30e-6];
const GYRO_A: [f64; 9] = [
    908e-6, 861e-6, 748e-6, 689e-6, 659e-6, 656e-6, 654e-6, 653e-6, 651e-6,
];
const BOTH_A: [f64; 9] = [
    1004e-6, 956e-6, 843e-6, 786e-6, 757e-6, 754e-6, 752e-6, 751e-6, 750e-6,
];
/// Started with both sensors off, at a low-power rate too, and powered down (Table 31).
pub const IDLE_A: f64 = 15e-6;
pub const LOW_POWER_A: f64 = 8e-6;
pub const POWER_DOWN_A: f64 = 6e-6;

const REG_WHO_AM_I: u8 = 0x00;
const REG_REVISION: u8 = 0x01;
const REG_CTRL1: u8 = 0x02;
const REG_CTRL2: u8 = 0x03;
const REG_CTRL3: u8 = 0x04;
const REG_CTRL7: u8 = 0x08;
const REG_CTRL8: u8 = 0x09;
const REG_CTRL9: u8 = 0x0A;
const REG_FIFO_CTRL: u8 = 0x14;
const REG_FIFO_DATA: u8 = 0x17;
const REG_STATUSINT: u8 = 0x2D;
const REG_STATUS0: u8 = 0x2E;
const REG_TIMESTAMP: u8 = 0x30;
const REG_TEMP: u8 = 0x33;
const REG_AX: u8 = 0x35;
const REG_GX: u8 = 0x3B;
const REG_FW_VERSION: u8 = 0x49;
const REG_RESET_DONE: u8 = 0x4D;
const REG_USID: u8 = 0x51;
const REG_RESET: u8 = 0x60;

/// Table 21.
const WHO_AM_I: u8 = 0x05;
const REVISION: u8 = 0x7C;
/// `CTRL1` (Table 22). It resets to `BE` alone, which orders the bytes on SPI. Every public driver
/// reads the low byte first over I2C, with `BE` set or clear.
const CTRL1_RESET: u8 = 0x20;
const ADDR_AI: u8 = 0x40;
const INT2_EN: u8 = 0x10;
const INT1_EN: u8 = 0x08;
const SENSOR_DISABLE: u8 = 0x01;
/// `CTRL2` and `CTRL3`: self-test, and a full scale over 16 g.
const SELF_TEST: u8 = 0x80;
const ACCEL_NO_RANGE: u8 = 0x40;
/// `CTRL7`.
const SYNC_SAMPLE: u8 = 0x80;
const DRDY_DIS: u8 = 0x20;
const GYRO_SNOOZE: u8 = 0x10;
/// Reserved in the Sheet. In the QMI8658C's they turn on the AttitudeEngine and the magnetometer it
/// takes in (Tables 24 and 26 there).
const ATTITUDE_ENGINE: u8 = 0x08;
const MAGNETOMETER: u8 = 0x04;
const GYRO_EN: u8 = 0x02;
const ACCEL_EN: u8 = 0x01;
/// `CTRL8`: the handshake on `STATUSINT` alone, and the motion engines.
const HANDSHAKE_STATUS: u8 = 0x80;
const MOTION_ENGINES: u8 = 0x1F;
/// `CTRL9`'s commands that a driver needs to start: the acknowledge, the copy of the ids, the
/// pull-ups, which stay on, and the clock gating a lock asks to turn off (5.10).
const CMD_ACK: u8 = 0x00;
const CMD_COPY_USID: u8 = 0x10;
const CMD_SET_RPU: u8 = 0x11;
const CMD_CLOCK_GATING: u8 = 0x12;
/// `FIFO_CTRL`: a mode other than bypass.
const FIFO_MODE: u8 = 0x03;
/// `STATUSINT`: a command is done, and with `SYNC_SAMPLE` a sample is locked and there.
const CMD_DONE: u8 = 0x80;
const LOCKED: u8 = 0x02;
const AVAILABLE: u8 = 0x01;
/// The one value of `RESET` that does something (5.9). FastIMU writes another at its start.
const SOFT_RESET: u8 = 0xB0;
/// `REG_RESET_DONE` after a reset (7.4). It stays until the next, an estimate: the Sheet says a
/// later command may overwrite it.
const RESET_DONE: u8 = 0x80;

/// The firmware version and the chip's own number, which land in the registers with a reset
/// (5.10.6.11). Estimates. A driver prints them.
const FW_VERSION: [u8; 3] = [1, 0, 0];
const USID: [u8; 6] = [1, 2, 3, 4, 5, 6];

/// Counts for each g at ±2 g and for each degree per second at ±16 dps (Tables 7 and 8). Each step
/// of `aFS` and `gFS` doubles the range and halves this.
const ACCEL_LSB_PER_G: f64 = 16_384.0;
const GYRO_LSB_PER_DPS: f64 = 2_048.0;
/// `TEMP` is in 1/256 °C (3.9).
const TEMP_LSB_PER_C: f64 = 256.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// No supply.
    Off,
    /// Reset at this time, it does not answer before [`SILENT_PS`].
    Silent(Time),
    /// Reset at this time, it answers, and takes no write before [`START_PS`].
    Starting(Time),
    Ready,
}

/// The sensors' common clock, at the faster of their rates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Clock {
    /// Tick 0.
    since: Time,
    /// Its period is `period.0 / period.1` ps.
    period: (u64, u64),
    /// How many periods each sensor's own is, for one that samples: the accelerometer's, then the
    /// gyroscope's.
    every: [Option<u64>; 2],
    /// The next tick.
    tick: u64,
    /// The gyroscope's first sample, on a clock that started with the accelerometer's. The clock
    /// starts again there, as both rates come from the gyroscope's then.
    restart: Option<Time>,
}

impl Clock {
    fn span(&self, ticks: u64) -> u64 {
        let (num, den) = self.period;
        (u128::from(num) * u128::from(ticks) / u128::from(den)) as u64
    }

    fn next(&self) -> Time {
        after(self.since, self.span(self.tick))
    }

    /// Moves to the tick at [`next`](Self::next), and gives its number. A tick less than a period
    /// before the restart gives way to it, so the pulses on `INT2` stay apart.
    fn step(&mut self) -> u64 {
        let tick = self.tick;
        self.tick += 1;
        self.make_way();
        tick
    }

    fn make_way(&mut self) {
        let next = after(self.next(), self.span(1));
        if let Some(at) = self.restart.take_if(|at| *at < next) {
            (self.since, self.tick) = (at, 0);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Qmi8658 {
    phase: Phase,
    mem: [u8; 128],
    pointer: u8,
    set_pointer: bool,
    /// The byte before this one in a write went to a register too.
    burst: bool,
    /// When each sensor's enable bit was set.
    on: [Option<Time>; 2],
    clock: Option<Clock>,
    /// A sensor is on at a rate that Table 22 does not have, and has had [`NO_RATE_PS`] at this
    /// time.
    no_rate: Option<Time>,
    /// The next refresh of the temperature.
    temperature: Time,
    /// Samples since the accelerometer started.
    count: u32,
    /// A sample landed since the last lock's end, and the host has locked it.
    available: bool,
    locked: bool,
    command_done: bool,
    /// `DRDY` is high until this time.
    ready_until: Option<Time>,
    /// `INT1` and `INT2`.
    pins: [Drive; 2],
    /// A write or a lost supply changes the pins at this time.
    settle: Option<Time>,
    /// The soft reset a write asked for, at this time.
    reset: Option<Time>,
}

impl State for Qmi8658 {}

/// `ps` after `at`.
fn after(at: Time, ps: u64) -> Time {
    Time::from_ps(at.as_ps().saturating_add(ps))
}

impl Qmi8658 {
    const fn at_reset(phase: Phase, pins: [Drive; 2]) -> Qmi8658 {
        let mut mem = [0u8; 128];
        mem[REG_WHO_AM_I as usize] = WHO_AM_I;
        mem[REG_REVISION as usize] = REVISION;
        mem[REG_CTRL1 as usize] = CTRL1_RESET;
        Qmi8658 {
            phase,
            mem,
            pointer: 0,
            set_pointer: false,
            burst: false,
            on: [None; 2],
            clock: None,
            no_rate: None,
            temperature: Time::ZERO,
            count: 0,
            available: false,
            locked: false,
            command_done: false,
            ready_until: None,
            pins,
            settle: None,
            reset: None,
        }
    }

    fn started(&mut self) {
        self.phase = Phase::Ready;
        self.put(REG_RESET_DONE, &[RESET_DONE]);
        self.put(REG_FW_VERSION, &FW_VERSION);
        self.put(REG_USID, &USID);
    }

    fn reg(&self, reg: u8) -> u8 {
        self.mem[usize::from(reg & 0x7F)]
    }

    fn has(&self, reg: u8, bits: u8) -> bool {
        self.reg(reg) & bits != 0
    }

    fn put(&mut self, reg: u8, bytes: &[u8]) {
        let first = usize::from(reg);
        self.mem[first..first + bytes.len()].copy_from_slice(bytes);
    }

    /// The step of a full scale in `CTRL2` or `CTRL3`.
    fn scale(&self, reg: u8) -> f64 {
        f64::from(1u8 << ((self.reg(reg) >> 4) & 0b111))
    }

    /// `INT1`, then `INT2`, as the registers set them. `INT1` has the handshake of `CTRL9`, and
    /// `INT2` a pulse for each sample (6.1 to 6.3).
    fn levels(&self) -> [bool; 2] {
        let handshake = !self.has(REG_CTRL8, HANDSHAKE_STATUS) || self.has(REG_CTRL7, SYNC_SAMPLE);
        [
            self.command_done && handshake,
            self.ready_until.is_some() && !self.has(REG_CTRL7, DRDY_DIS),
        ]
    }

    /// Both pins float until `CTRL1` turns them on (6), and drive both ways then.
    fn drives(&self) -> [Drive; 2] {
        let [int1, int2] = self.levels();
        [(INT1_EN, int1), (INT2_EN, int2)].map(|(enable, high)| {
            match (self.has(REG_CTRL1, enable), high) {
                (false, _) => Drive::Off,
                (true, false) => Drive::Low,
                (true, true) => Drive::High,
            }
        })
    }

    /// Sets the clock by `CTRL1`, `CTRL2`, `CTRL3` and `CTRL7`. A write that leaves the sensors and
    /// their rates as they are keeps it running.
    fn plan(&mut self, at: Time) {
        let powered = |bit| !self.has(REG_CTRL1, SENSOR_DISABLE) && self.has(REG_CTRL7, bit);
        let enabled = [powered(ACCEL_EN), powered(GYRO_EN)];
        if enabled[0] && self.on[0].is_none() || self.on == [None; 2] {
            // PlonkWatch's notes on a real board have the count start again with the accelerometer.
            self.count = 0;
            (self.available, self.locked) = (false, false);
        }
        for (on, enabled) in self.on.iter_mut().zip(enabled) {
            *on = enabled.then(|| on.unwrap_or(at));
        }
        let code = |reg| u32::from(self.reg(reg) & 0x0F);
        let (accel, gyro) = (code(REG_CTRL2), code(REG_CTRL3));
        // `None` for a rate that Table 22 does not have. With the gyroscope on, both rates are
        // halves of its 7174.4 Hz.
        let shared = |code: u32| (code <= 8).then_some((10_000_000_000_000 << code, 71_744));
        let rates = match enabled {
            [_, true] => [shared(accel).filter(|_| enabled[0]), shared(gyro)],
            [true, false] => [
                match accel {
                    3..=8 => Some((MS << (accel - 3), 1)),
                    12..=15 => Some((1000 * MS, LOW_POWER_HZ[accel as usize - 12])),
                    _ => None,
                },
                None,
            ],
            [false, false] => [None; 2],
        };
        self.no_rate = (0..2)
            .any(|k| enabled[k] && rates[k].is_none())
            .then(|| self.no_rate.unwrap_or(after(at, NO_RATE_PS)));
        let senses = [true, !self.has(REG_CTRL7, GYRO_SNOOZE)];
        let period = (rates.iter().flatten().copied()).min_by_key(|&(num, _): &(u64, u64)| num);
        // The end of a sensor's wake-up, if it is still to come.
        let waking = [0, 1].map(|k| {
            let end = self.on[k].map(|on| after(on, WAKE_PS[k]));
            end.filter(|&end| rates[k].is_some() && end > at)
        });
        let clock = period.map(|period| {
            let mut clock = Clock {
                since: at,
                period,
                every: [0, 1].map(|k| {
                    rates[k]
                        .filter(|_| senses[k])
                        .map(|(num, _)| num / period.0)
                }),
                tick: 1,
                restart: None,
            };
            let first = match (rates, waking) {
                ([Some(_), _], [first, restart]) => {
                    clock.restart = restart;
                    // With the gyroscope awake, the clock is its own and the accelerometer joins.
                    first.filter(|_| rates[1].is_none() || restart.is_some())
                }
                (_, [_, first]) => first,
            };
            if let Some(first) = first {
                (clock.since, clock.tick) = (first, 0);
            }
            clock.make_way();
            clock
        });
        let same = |a: &Clock, b: &Clock| (a.period, a.every) == (b.period, b.every);
        if !matches!((&self.clock, &clock), (Some(a), Some(b)) if same(a, b)) {
            self.clock = clock;
            self.ready_until = None;
            self.temperature = at;
        }
    }

    /// One tick of the clock at `at`. A sensor that is due copies its inputs into its registers,
    /// unless the host has the last sample locked, which drops this one (13.2.3).
    fn sample(&mut self, cx: &Cx, at: Time, mut clock: Clock) {
        let tick = clock.step();
        self.clock = Some(clock);
        let due = [0, 1].map(|k| {
            clock.every[k].zip(self.on[k]).is_some_and(|(every, on)| {
                tick.is_multiple_of(every) && at >= after(on, WAKE_PS[k])
            })
        });
        if due == [false; 2] || self.locked {
            return;
        }
        let sensors = [
            (REG_AX, ACCEL_X, ACCEL_LSB_PER_G / self.scale(REG_CTRL2)),
            (REG_GX, GYRO_X, GYRO_LSB_PER_DPS / self.scale(REG_CTRL3)),
        ];
        for (k, (reg, input, per_unit)) in sensors.into_iter().enumerate() {
            if !due[k] {
                continue;
            }
            for axis in 0..3u8 {
                let value = counts(cx.input(input + usize::from(axis)), per_unit);
                self.put(reg + 2 * axis, &value.to_le_bytes());
            }
            self.mem[usize::from(REG_STATUS0)] |= 1 << k;
        }
        if at >= self.temperature {
            let value = counts(cx.world(Quantity::Temperature), TEMP_LSB_PER_C);
            self.put(REG_TEMP, &value.to_le_bytes());
            self.temperature = after(at, TEMPERATURE_PS);
        }
        self.count = self.count.wrapping_add(1);
        self.put(REG_TIMESTAMP, &self.count.to_le_bytes()[..3]);
        self.available = true;
        // How long the pulse lasts depends on the rate (6.3), which gives no number. The host has
        // the high level to read in. Half a period, an estimate.
        self.ready_until = Some(after(at, clock.span(1) / 2));
    }

    fn write_reg(&mut self, cx: &mut Cx, at: Time, reg: u8, byte: u8) {
        if self.phase != Phase::Ready {
            // The Sheet allows no write before the start is over (3.3.1).
            cx.broke("init_write", at);
            return;
        }
        // A burst write to these is not supported (16.1).
        let off = match reg {
            REG_CTRL1..=REG_CTRL9 if self.burst => true,
            REG_CTRL2 => byte & (SELF_TEST | ACCEL_NO_RANGE) != 0,
            REG_CTRL3 => byte & SELF_TEST != 0,
            REG_CTRL7 => byte & MAGNETOMETER != 0,
            REG_CTRL8 => byte & MOTION_ENGINES != 0,
            REG_CTRL9 => !matches!(
                byte,
                CMD_ACK | CMD_COPY_USID | CMD_SET_RPU | CMD_CLOCK_GATING
            ),
            REG_FIFO_CTRL => byte & FIFO_MODE != 0,
            _ => false,
        };
        if off {
            cx.unmodeled("motion_access", at);
        }
        if reg == REG_CTRL7 && !self.burst && byte & ATTITUDE_ENGINE != 0 {
            cx.unmodeled("attitude_engine", at);
        }
        match reg {
            REG_CTRL1..=REG_CTRL9 if self.burst => return,
            REG_CTRL2 => self.put(reg, &[byte & !ACCEL_NO_RANGE]),
            // A command is done at once, an estimate. `CMD_ACK` ends its handshake (5.9).
            REG_CTRL9 => {
                self.command_done = byte != CMD_ACK;
                self.put(reg, &[byte]);
            }
            REG_CTRL1..=REG_FIFO_CTRL => self.put(reg, &[byte]),
            REG_RESET if byte == SOFT_RESET => self.reset = Some(after(at, 1)),
            // The rest are read-only.
            _ => return,
        }
        if matches!(reg, REG_CTRL1 | REG_CTRL2 | REG_CTRL3 | REG_CTRL7) {
            self.plan(at);
        }
        self.settle = Some(after(at, 1));
    }

    /// Reading `STATUSINT` locks a sample in the sync mode, and reading the last byte of the
    /// enabled sensors ends the lock (13.2.3). The lock takes hold at once, where the Sheet has 2 us
    /// to 270 us (13.3).
    fn status(&mut self) -> u8 {
        let done = if self.command_done { CMD_DONE } else { 0 };
        if !self.has(REG_CTRL7, SYNC_SAMPLE) {
            let [int1, int2] = self.levels().map(u8::from);
            return done | int1 << 1 | int2;
        }
        let locked = if self.locked { LOCKED } else { 0 };
        self.locked = self.available;
        done | locked | if self.available { AVAILABLE } else { 0 }
    }
}

impl Device for Qmi8658 {
    const WORLD: &'static [Quantity] = &[Quantity::Temperature];
    const INPUTS: &'static [&'static str] = &AXES;

    fn new(_params: &Params<'_>) -> Result<Qmi8658, Error> {
        Ok(Qmi8658::at_reset(Phase::Off, [Drive::Off; 2]))
    }

    fn run_until(&mut self, cx: &mut Cx, limit: Time) -> Option<Stop> {
        let start = match self.phase {
            Phase::Silent(on) => Some(after(on, SILENT_PS)),
            Phase::Starting(on) => Some(after(on, START_PS)),
            Phase::Off | Phase::Ready => None,
        };
        let sample = self.clock.map(|clock| clock.next());
        let ends = [self.ready_until, self.no_rate, self.settle, self.reset];
        let at = (ends.into_iter().chain([start, sample]).flatten())
            .min()
            .filter(|&at| at <= limit)?;
        if self.reset == Some(at) {
            *self = Qmi8658::at_reset(Phase::Silent(at), self.pins);
        } else if start == Some(at) {
            match self.phase {
                Phase::Silent(on) => self.phase = Phase::Starting(on),
                _ => self.started(),
            }
        }
        if self.ready_until == Some(at) {
            self.ready_until = None;
        }
        if self.no_rate == Some(at) {
            self.no_rate = None;
            cx.unmodeled("motion_access", at);
        }
        if let Some(clock) = self.clock.filter(|clock| clock.next() == at) {
            self.sample(cx, at, clock);
        }
        self.settle = self.settle.filter(|&due| due != at);
        self.pins = self.drives();
        Some(Stop {
            at,
            sample: false,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        let [int1, int2] = self.pins;
        Drives::new([int1, int2, Drive::PullUp, Drive::PullUp])
    }

    /// Off, it draws what it draws on powering up, faded below the minimum.
    fn draw(&self) -> Draw {
        let code = |reg| usize::from(self.reg(reg) & 0x0F);
        let (accel, gyro) = (code(REG_CTRL2), code(REG_CTRL3));
        let at = |table: &[f64], code: usize| table.get(code).copied().unwrap_or(IDLE_A);
        let amps = match self.on {
            [Some(_), Some(_)] => at(&BOTH_A, gyro.min(accel)),
            [None, Some(_)] => at(&GYRO_A, gyro),
            [Some(_), None] if accel >= 12 => at(&ACCEL_LOW_POWER_A, accel - 12),
            [Some(_), None] => at(&ACCEL_A, accel.wrapping_sub(3)),
            [None, None] if self.has(REG_CTRL1, SENSOR_DISABLE) => POWER_DOWN_A,
            [None, None] if accel >= 12 => LOW_POWER_A,
            [None, None] => IDLE_A,
        };
        Draw {
            amps,
            holds_above_v: VDD_MIN_V,
        }
    }

    /// With either supply down the part is off, lets go of its pins 1 ps later, and starts from the
    /// reset values when both are back.
    ///
    /// Powered as the run starts, it has started too. A run starts at the sketch's first
    /// instruction, with none of the time a board spends in its boot ROM and its bootloader, which is
    /// longer than this part's start. Drivers that do not reset the part count on that.
    fn input(&mut self, _cx: &mut Cx, at: Time, levels: Levels) {
        let powered = levels.high(WATCH_VDD_MIN) && levels.high(WATCH_VDDIO_MIN);
        if powered && self.phase == Phase::Off {
            self.phase = Phase::Silent(at);
            if at == Time::ZERO {
                self.started();
            }
        } else if !powered && self.phase != Phase::Off {
            *self = Qmi8658::at_reset(Phase::Off, self.pins);
            self.settle = Some(after(at, 1));
        }
    }
}

impl I2cTarget for Qmi8658 {
    fn awake(&self) -> bool {
        matches!(self.phase, Phase::Starting(_) | Phase::Ready)
    }

    fn start(&mut self, _cx: &mut Cx, _at: Time, dir: Dir) {
        self.set_pointer = dir == Dir::Write;
        self.burst = false;
    }

    fn write(&mut self, cx: &mut Cx, at: Time, byte: u8) -> Ack {
        if self.set_pointer {
            self.set_pointer = false;
            self.pointer = byte & 0x7F;
            return Ack::Yes;
        }
        self.write_reg(cx, at, self.pointer, byte);
        self.burst = true;
        self.advance();
        Ack::Yes
    }

    fn read(&mut self, cx: &mut Cx, at: Time) -> u8 {
        let reg = self.pointer;
        self.advance();
        let accel_alone = self.on[1].is_none();
        match reg {
            REG_STATUSINT => return self.status(),
            REG_FIFO_DATA => cx.unmodeled("motion_access", at),
            _ => {}
        }
        let byte = self.reg(reg);
        // A read clears `STATUS0` (5.5).
        if reg == REG_STATUS0 {
            self.put(reg, &[0]);
        }
        let last = if accel_alone { REG_AX } else { REG_GX } + 5;
        if reg == last && self.locked {
            (self.locked, self.available) = (false, false);
        }
        byte
    }

    /// `CS` low is SPI (16.2).
    fn talked_while_held(&mut self, cx: &mut Cx, at: Time, _talk: Talk) {
        cx.unmodeled("motion_access", at);
    }
}

impl Qmi8658 {
    /// The register address moves on after a byte once `ADDR_AI` is set (16.1).
    fn advance(&mut self) {
        if self.has(REG_CTRL1, ADDR_AI) {
            self.pointer = (self.pointer + 1) & 0x7F;
        }
    }
}
