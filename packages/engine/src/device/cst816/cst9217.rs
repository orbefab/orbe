//! The Hynitron CST9217 touch controller as a device: its start-up, the registers and commands
//! its public drivers use, its touch report, `INT`, `RST` and sleep. The host's I2C engine runs
//! `SCL` and `SDA` and hands this device each transfer's bytes.
//!
//! Each fact below names where it comes from.
//!
//! - `Sheet` is Hynitron's CST9217 datasheet V1.0 of 2022-08-11, in Chinese, as `docs/CST9217.pdf`
//!   of ScripTerasu/cst92xx-touch-driver at 0e4cede38d. It has the supply, the scan rate, the
//!   start and the ways out of sleep, but no register and no command.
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
    Ack, Cx, Device, Dir, Drive, Drives, Error, Event, I2cTarget, Levels, Params, State, Stop, Time,
};

use super::finger::{IntPulse, Point};

/// Watch order: SCL, SDA, INT, which the model does not read, RST, then the supply.
pub const WATCH_SCL: usize = 0;
pub const WATCH_SDA: usize = 1;
pub const WATCH_RST: usize = 3;
pub const WATCH_VCC_MIN: usize = 4;

/// It drives `INT`, and pulls `RST` up.
pub const OUTPUTS: usize = 2;

/// Its outputs, in order.
const OUT_INT: usize = 0;
const OUT_RST: usize = 1;

/// 7-bit address (Sheet, section 10.4).
pub const ADDRESS: u8 = 0x5A;

/// The glass its firmware is set up for, in points. Every board with public code for it reads 466
/// by 466 here.
pub const GLASS: [u16; 2] = [466, 466];

/// Ohm, from `RST` to `VCC`. The Sheet (section 10.5) says that `RST` has its own pull-up and may
/// be left open, and gives no value. An estimate: a microcontroller's own pull-up.
pub const RST_PULL_UP_OHM: f64 = 50_000.0;

/// The part runs once `VCC` reaches this, the least of its range (Sheet, sections 2 and 8).
pub const VCC_MIN_V: f64 = 2.8;
/// The part stops once `VCC` falls below 90 % of that. The Sheet (section 10.5) says a low supply
/// resets it, and gives no threshold, so the band is a guess.
pub const VCC_RELEASE_V: f64 = 0.9 * VCC_MIN_V;

/// From the end of a reset or from power-on until it answers on I2C. This half of the start comes
/// from the drivers: `SensorLib` and `ESPHome` wait 30 ms and then need its answer. The time is an
/// estimate, the CST3240 manual's 10 ms of bootloader and 15 ms of start.
pub const BOOT_PS: u64 = 25_000_000_000;

/// From the same moment until it has started: `INT` falls once, with or without a finger, and it
/// scans from then on. This half comes from the Sheet (section 10.5), whose two drawings and table
/// give 100 ms, typical, after power-on and after a reset.
pub const START_PS: u64 = 100_000_000_000;

/// From one scan of the glass to the next, and so from one report to the next while a finger is
/// down: 100 a second, typical (Sheet, section 2). The slower scan a chip falls back to when
/// nothing touches it is not modelled.
pub const SCAN_PS: u64 = 10_000_000_000;

/// How long `INT` stays low after the 1 ps fall. Neither the Sheet nor the public drivers give a
/// width; an estimate, taking the sister CST816S's default `IrqPluseWidth` of 1 ms.
pub const INT_PULSE_PS: u64 = 1_000_000_000;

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
    /// On since this time, it does not answer before [`BOOT_PS`].
    Booting(Time),
    /// On since this time, it answers, and does not scan before [`START_PS`].
    Starting(Time),
    /// It scans every [`SCAN_PS`] from this time.
    Running(Time),
    /// It takes the wake command alone. `RST` or a new supply ends it too.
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
    /// No read of the report has begun since it landed.
    unread: bool,
    /// The last mode command, 0 after a reset.
    mode: u8,
    pointer: u16,
    writing: Writing,
    int: IntPulse,
}

impl State for Cst9217 {}

const NO_REPORT: [u8; 7] = [0, 0, 0, 0, 0, 0, MARK];

/// `ps` after `at`.
fn after(at: Time, ps: u64) -> Time {
    Time::from_ps(at.as_ps().saturating_add(ps))
}

impl Cst9217 {
    const fn off(finger: Point, int: IntPulse) -> Cst9217 {
        Cst9217 {
            phase: Phase::Off,
            finger,
            scan: None,
            reported_down: false,
            report: NO_REPORT,
            reading: NO_REPORT,
            unread: false,
            mode: 0,
            pointer: 0,
            writing: Writing::High,
            int,
        }
    }

    /// The first scan after `at`, for a finger that is down or a lift that is unreported.
    fn plan(&mut self, at: Time) {
        let Phase::Running(since) = self.phase else {
            return;
        };
        if (self.finger.down || self.reported_down) && self.scan.is_none() {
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
        self.unread = true;
        self.reported_down = down;
        self.int.pulse(at, INT_PULSE_PS);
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

    /// A write's byte while it sleeps. It takes [`NORMAL`] alone, which wakes it, and leaves any
    /// other byte unacknowledged. The Sheet (section 10.2) says a wake command or a reset ends the
    /// sleep and does not name the command. `Espressif` sends this one to the CST9220.
    /// `SensorLib` and `Hynitron` reset the chip.
    fn write_asleep(&mut self, at: Time, byte: u8) -> Ack {
        match (self.writing, byte) {
            (Writing::High, COMMAND) => self.writing = Writing::Low(byte),
            (Writing::Low(_), NORMAL) => {
                self.writing = Writing::Ignored;
                self.mode = NORMAL;
                self.phase = Phase::Running(at);
                self.plan(at);
            }
            _ => return Ack::No,
        }
        Ack::Yes
    }

    fn at_register(&self, register: u16) -> Option<u8> {
        if self.phase == Phase::Asleep {
            return None;
        }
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
        let start = match self.phase {
            Phase::Booting(on) => Some(after(on, BOOT_PS)),
            Phase::Starting(on) => Some(after(on, START_PS)),
            _ => None,
        };
        let at = [start, self.scan, self.int.next()]
            .into_iter()
            .flatten()
            .min()
            .filter(|&at| at <= limit)?;
        self.int.run(at);
        if start == Some(at) {
            if let Phase::Booting(on) = self.phase {
                self.phase = Phase::Starting(on);
            } else {
                self.phase = Phase::Running(at);
                self.int.pulse(at, INT_PULSE_PS);
                self.plan(at);
            }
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
        let mut drives = [Drive::Off; OUTPUTS];
        drives[OUT_INT] = self.int.drive();
        drives[OUT_RST] = Drive::PullUp;
        Drives::new(drives)
    }

    /// `RST` low or a lost supply clears all but the finger, which is still on the glass, and
    /// releases `INT` 1 ps later.
    fn input(&mut self, _cx: &mut Cx, at: Time, levels: Levels) {
        let on = levels.high(WATCH_VCC_MIN) && levels.high(WATCH_RST);
        if !on && self.phase != Phase::Off {
            self.int.release(at);
            *self = Cst9217::off(self.finger, self.int);
        } else if on && self.phase == Phase::Off {
            self.phase = Phase::Booting(at);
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
        !matches!(self.phase, Phase::Off | Phase::Booting(_))
    }

    /// A report lands in the registers at a scan, and a read that is running then gives the one
    /// it began on. An estimate.
    fn start(&mut self, _cx: &mut Cx, _at: Time, dir: Dir) {
        match dir {
            Dir::Write => self.writing = Writing::High,
            Dir::Read => {
                self.reading = self.report;
                if (REPORT..=REPORT_LAST).contains(&self.pointer) {
                    self.unread = false;
                }
            }
        }
    }

    /// Two bytes of register address, high first, then data. A `D1h` address below `D140h` is a
    /// command and needs no data.
    fn write(&mut self, cx: &mut Cx, at: Time, byte: u8) -> Ack {
        if self.phase == Phase::Asleep {
            return self.write_asleep(at, byte);
        }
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
                } else if !self.unread {
                    // The host has read this report, and the first byte says so until the next. A
                    // report that landed since the read stays new, also when it has the same
                    // bytes. All of it is an estimate, since the drivers disagree: `ESPHome` says
                    // the mark gives invalid reports during a long press and never sends it,
                    // `Waveshare` does not send it either, and `NuttX` and `Espressif` say that
                    // reports stop without it.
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
