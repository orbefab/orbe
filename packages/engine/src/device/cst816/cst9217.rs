//! The Hynitron CST9217 touch controller as a device: its start-up, the registers and commands
//! its public drivers use, its touch report, `INT`, `RST` and sleep. The host's I2C engine runs
//! `SCL` and `SDA` and hands this device each transfer's bytes.
//!
//! No CST9217 datasheet is public, so each fact below names where it comes from.
//!
//! - `SensorLib` is lewisxhe/SensorLib at 93d109d, `TouchDrvCST92xx`.
//! - `Waveshare` is waveshareteam/Waveshare-ESP32-components at fd97775,
//!   `esp_lcd_touch_cst9217`, on Espressif's `esp_lcd_touch`.
//! - `Espressif` is espressif/esp-iot-solution at 1ca60f6, `esp_lcd_touch_cst9220`.
//! - `ESPHome` is esphome/esphome at 404cf39, `cst9220`.
//! - `NuttX` is apache/nuttx at cb2fab7, `cst92xx.c`.
//! - `Hynitron` is the maker's own `hyn_cst92xx.c`, in Xinyuan-LilyGO/T-Display-S3-Long at
//!   3deece8.
//! - `CST3240` and `CST328` are the sheets of two sister chips with the same commands and report:
//!   the CST3240 Application Manual 1.0 and datasheet V1.0, and the CST328 datasheet.
//!
//! What none of them settles is an estimate, and says so.
//!
//! The model reports one finger. It does not run gestures, buttons, a second finger, the raw and
//! factory modes, the low-power modes, or the bootloader that takes new firmware. An access to one
//! of those warns `chip.unmodeled_feature` once and does nothing.

use orbe_model::{
    Ack, Cx, Device, Dir, Drives, Error, Event, I2cTarget, Levels, Params, State, Stop, Time,
};

use super::finger::{IntPulse, Point};

/// Watch order: SCL, SDA, INT, which the model does not read, RST, then the supply.
pub const WATCH_SCL: usize = 0;
pub const WATCH_SDA: usize = 1;
pub const WATCH_RST: usize = 3;
pub const WATCH_VCC_MIN: usize = 4;

/// It drives one output of its own, `INT`.
pub const OUTPUTS: usize = 1;

/// 7-bit address, the default of every driver above.
pub const ADDRESS: u8 = 0x5A;

/// The glass its firmware is set up for, in points. Every board with public code for it reads 466
/// by 466 here.
pub const GLASS: [u16; 2] = [466, 466];

/// The part runs once `VCC` reaches this. An estimate: the CST328 runs from 2.7 V and the CST3240
/// from 2.8 V.
pub const VCC_MIN_V: f64 = 2.7;
/// The part stops once `VCC` falls below 90 % of that. No sheet gives a falling threshold, so the
/// band is a guess.
pub const VCC_RELEASE_V: f64 = 0.9 * VCC_MIN_V;

/// From reset or power-on until it answers on I2C. An estimate: the CST3240 manual's 10 ms of
/// bootloader and 15 ms of start. `SensorLib` and `ESPHome` wait 30 ms and then need its answer.
pub const BOOT_PS: u64 = 25_000_000_000;

/// From one scan of the glass to the next, and so from one report to the next while a finger is
/// down. An estimate, 100 scans a second. The slower scan a chip falls back to when nothing
/// touches it is not modelled.
pub const SCAN_PS: u64 = 10_000_000_000;

/// The first bytes of a report, and what they are: finger 0's id and event, X and Y bits 11 to
/// 4, their bits 3 to 0, pressure, the finger count, and a fixed mark (CST3240 and CST328).
const REPORT: u16 = 0xD000;
/// The last byte `ESPHome` reads, the longest read of the drivers.
const REPORT_LAST: u16 = 0xD01D;
/// An event of a finger that is down. A finger that left has event 0.
const DOWN: u8 = 0x06;
/// The fixed mark. A host also writes it at [`REPORT`] to say it has read the report.
const MARK: u8 = 0xAB;

/// The commands, written as a register address alone (CST328, Register appendix).
const COMMAND: u8 = 0xD1;
const INFO: u8 = 0x01;
const SLEEP: u8 = 0x05;
const NORMAL: u8 = 0x09;
/// `SensorLib` sends it before [`SLEEP`] and calls it a debug mode.
const BEFORE_SLEEP: u8 = 0x1E;

/// `SensorLib` reads four bytes here to see that a mode took, and wants the mode in the second.
const MODE: u16 = 0x0002;
const MODE_LOW: u16 = 0x0003;
const MODE_LAST: u16 = 0x0005;

/// The information block, which reads in the information mode. Its bytes are const tables, because
/// rustc 1.98.1 for AArch64 can lose an array that is built where it is indexed.
const RESOLUTION: u16 = 0xD1F8;
const CHECK_CODE_LAST: u16 = 0xD1FF;
/// The glass, X then Y, and the check code `CACA4E20h`, each low byte first. The high half of the
/// code is what `SensorLib`, `ESPHome` and `NuttX` check. The low half, a boot timer, is what one
/// real board read.
const SIZE_AND_CHECK_CODE: [u8; 8] = {
    let [x, y] = GLASS;
    let ([a, b], [c, d]) = (x.to_le_bytes(), y.to_le_bytes());
    [a, b, c, d, 0x20, 0x4E, 0xCA, 0xCA]
};
const PROJECT: u16 = 0xD204;
const CHECKSUM_LAST: u16 = 0xD20F;
/// The project number, the chip type `9217h`, the version and the checksum, each low byte first.
/// All but the type are estimates. A driver prints them. `SensorLib` and `NuttX` refuse a version
/// of `0xA5A5A5A5`, a chip with no firmware.
const IDS: [u8; 12] = [0x01, 0x00, 0x17, 0x92, 0, 0, 0, 0x01, 0, 0, 0, 0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// `RST` low, or no supply.
    Off,
    /// It answers from this time on.
    Booting(Time),
    /// It scans every [`SCAN_PS`] from this time.
    Running(Time),
    /// Only `RST` or a new supply ends it.
    Asleep,
}

/// What a write transfer's bytes are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Writing {
    High,
    Low(u8),
    /// Bytes for the register at the pointer.
    Data,
    /// Bytes after a command, which some drivers send twice in one transfer.
    Ignored,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cst9217 {
    phase: Phase,
    /// The finger on the glass, which is there whether the chip runs or not.
    finger: Point,
    /// The next scan. One is due while a finger is down or a lift is unreported.
    scan: Option<Time>,
    /// The last report had the finger down.
    reported_down: bool,
    report: [u8; 7],
    /// The report as it was when the read running now began.
    reading: [u8; 7],
    /// The last mode command, 0 after a reset.
    mode: u8,
    pointer: u16,
    writing: Writing,
    int: IntPulse,
}

impl State for Cst9217 {}

const NO_REPORT: [u8; 7] = [0, 0, 0, 0, 0, 0, MARK];

impl Cst9217 {
    const fn off(finger: Point, int: IntPulse) -> Cst9217 {
        Cst9217 {
            phase: Phase::Off,
            finger,
            scan: None,
            reported_down: false,
            report: NO_REPORT,
            reading: NO_REPORT,
            mode: 0,
            pointer: 0,
            writing: Writing::High,
            int,
        }
    }

    /// The first scan after `at`, for a finger that is down.
    fn plan(&mut self, at: Time) {
        let Phase::Running(since) = self.phase else {
            return;
        };
        if self.finger.down && self.scan.is_none() {
            let past = (at.as_ps() - since.as_ps()) / SCAN_PS;
            self.scan = Some(Time::from_ps(since.as_ps() + (past + 1) * SCAN_PS));
        }
    }

    /// One scan. A finger that is down is a report at each. A lift is one more, with event 0 and
    /// the last point. A finger that came and went since the last scan is none.
    fn scan(&mut self, at: Time) {
        self.scan = None;
        let Point { x, y, down } = self.finger;
        if !down && !self.reported_down {
            return;
        }
        self.report = [
            if down { DOWN } else { 0 },
            (x >> 4) as u8,
            (y >> 4) as u8,
            ((x & 0xF) << 4 | (y & 0xF)) as u8,
            0,
            1,
            MARK,
        ];
        self.reported_down = down;
        self.int.pulse(at);
        self.plan(at);
    }

    fn command(&mut self, cx: &mut Cx, at: Time, command: u8) {
        match command {
            INFO | NORMAL | BEFORE_SLEEP => self.mode = command,
            SLEEP => {
                self.phase = Phase::Asleep;
                self.scan = None;
            }
            _ => cx.unmodeled("touch_access", at),
        }
    }

    fn at_register(&self, register: u16) -> Option<u8> {
        let from = |first: u16| usize::from(register - first);
        Some(match register {
            REPORT..=REPORT_LAST => self.reading.get(from(REPORT)).copied().unwrap_or(0),
            MODE_LOW => self.mode,
            MODE..=MODE_LAST => 0,
            RESOLUTION..=CHECK_CODE_LAST if self.mode == INFO => {
                SIZE_AND_CHECK_CODE[from(RESOLUTION)]
            }
            PROJECT..=CHECKSUM_LAST if self.mode == INFO => IDS[from(PROJECT)],
            _ => return None,
        })
    }
}

impl Device for Cst9217 {
    fn new(_params: &Params<'_>) -> Result<Cst9217, Error> {
        let up = Point {
            x: 0,
            y: 0,
            down: false,
        };
        Ok(Cst9217::off(up, IntPulse::released()))
    }

    fn run_until(&mut self, _cx: &mut Cx, limit: Time) -> Option<Stop> {
        let boot = match self.phase {
            Phase::Booting(until) => Some(until),
            _ => None,
        };
        let at = [boot, self.scan, self.int.next()]
            .into_iter()
            .flatten()
            .min()
            .filter(|&at| at <= limit)?;
        self.int.run(at);
        if boot == Some(at) {
            self.phase = Phase::Running(at);
            self.plan(at);
        }
        if self.scan == Some(at) {
            self.scan(at);
        }
        Some(Stop {
            at,
            sample: false,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        Drives::new([self.int.drive()])
    }

    /// `RST` low or a lost supply clears all but the finger, which is still on the glass, and
    /// releases `INT` 1 ps later.
    fn input(&mut self, _cx: &mut Cx, at: Time, levels: Levels) {
        let on = levels.high(WATCH_VCC_MIN) && levels.high(WATCH_RST);
        if !on && self.phase != Phase::Off {
            self.int.release(at);
            *self = Cst9217::off(self.finger, self.int);
        } else if on && self.phase == Phase::Off {
            self.phase = Phase::Booting(Time::from_ps(at.as_ps().saturating_add(BOOT_PS)));
        }
    }

    /// A `touch` moves the finger. The next scan sees it. A lift keeps the last point.
    fn event(&mut self, _cx: &mut Cx, at: Time, event: Event<'_>) {
        let Event::Declared {
            name: "touch",
            fields,
        } = event
        else {
            return;
        };
        match Point::of(fields) {
            Some(point) if point.down => self.finger = point,
            Some(_) => self.finger.down = false,
            None => return,
        }
        self.plan(at);
    }
}

impl I2cTarget for Cst9217 {
    fn awake(&self) -> bool {
        matches!(self.phase, Phase::Running(_))
    }

    /// A report lands in the registers at a scan, and a read that is running then gives the one
    /// it began on. An estimate.
    fn start(&mut self, _cx: &mut Cx, _at: Time, dir: Dir) {
        match dir {
            Dir::Write => self.writing = Writing::High,
            Dir::Read => self.reading = self.report,
        }
    }

    /// Two bytes of register address, high first, then data. A `D1h` address below `D140h` is a
    /// command and needs no data.
    fn write(&mut self, cx: &mut Cx, at: Time, byte: u8) -> Ack {
        match self.writing {
            Writing::High => self.writing = Writing::Low(byte),
            Writing::Low(COMMAND) if byte < 0x40 => {
                self.writing = Writing::Ignored;
                self.command(cx, at, byte);
            }
            Writing::Low(high) => {
                self.writing = Writing::Data;
                self.pointer = u16::from_be_bytes([high, byte]);
            }
            Writing::Data => {
                if self.pointer != REPORT || byte != MARK {
                    cx.unmodeled("touch_access", at);
                } else if self.reading == self.report {
                    // The host has read this report, and the first byte says so until the next. A
                    // report that landed since the read stays new, which is an estimate.
                    self.report[0] = MARK;
                }
                self.pointer = self.pointer.wrapping_add(1);
            }
            Writing::Ignored => {}
        }
        Ack::Yes
    }

    fn read(&mut self, cx: &mut Cx, at: Time) -> u8 {
        let register = self.pointer;
        self.pointer = self.pointer.wrapping_add(1);
        self.at_register(register).unwrap_or_else(|| {
            cx.unmodeled("touch_access", at);
            0
        })
    }
}
