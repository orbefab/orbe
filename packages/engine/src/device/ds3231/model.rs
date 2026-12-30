//! The Maxim DS3231 clock as an I2C target: its time and date, both alarms, `INT/SQW` and its
//! thermometer, as "DS3231", 19-5170 Rev 10, 3/15 says. Names in quotes are that sheet's headings.
//!
//! It runs on `VCC`, or on the cell behind `VBAT`, which is the live input `cell`. On the cell
//! alone it counts, compares its alarms and measures, and takes nothing on I2C. The sheet lets the
//! bare chip answer on its cell ("I2C Interface"), and the boards sold with it pull their bus up
//! to `VCC`, which is low then. With neither supply it loses everything.
//!
//! With the field `time` it has been counting on its cell since before t = 0. Without it the chip
//! is new: it starts at 2000-01-01 00:00:00 when `VCC` first comes up, with the oscillator-stop
//! flag set ("Power Control", "Status Register").
//!
//! The clock keeps exact time, inside the sheet's 2 ppm, so the aging register changes nothing.

use orbe_model::{
    Ack, Cx, Device, Dir, Draw, Drive, Drives, Error, I2cTarget, Levels, Params, Quantity, State,
    Stop, Time,
};

pub const WATCH_SCL: usize = 0;
pub const WATCH_SDA: usize = 1;
/// High once `VCC` reaches [`VCC_MIN_V`], low once it falls below [`VCC_RELEASE_V`].
pub const WATCH_VCC_MIN: usize = 2;
/// High while `VCC` is above [`VPF_V`].
pub const WATCH_VPF: usize = 3;

/// Index of the live input `cell` in [`Device::INPUTS`].
pub const CELL: usize = 0;

/// "I2C Serial Data Bus", 1101000.
pub const ADDRESS: u8 = 0x68;
/// The EEPROM the common modules carry beside the chip, with its address pads open. Nothing
/// models it.
pub const EEPROM_ADDRESS: u8 = 0x57;

/// "Recommended Operating Conditions", the least `VCC`.
pub const VCC_MIN_V: f64 = 2.3;
/// The sheet gives no level at which the chip stops on `VCC`. A guess, 90 % of its minimum.
pub const VCC_RELEASE_V: f64 = 0.9 * VCC_MIN_V;
/// "Electrical Characteristics", power-fail voltage, typical.
pub const VPF_V: f64 = 2.575;

/// "Typical Operating Characteristics", standby supply current: about 85 uA at 3.3 V and 120 uA at
/// 5 V. One figure between the two stands for both.
const STANDBY_A: f64 = 100e-6;

/// The device drives `INT/SQW`. The host's I2C engine drives `SDA`.
pub const OUTPUTS: usize = 1;

const S: u64 = 1_000_000_000_000;
const MS: u64 = 1_000_000_000;

/// "Power Control": the first measurement comes about 2 s after `VCC` does, then one each 64 s.
const FIRST_CONVERSION_PS: u64 = 2 * S;
const CONVERSION_CYCLE_PS: u64 = 64 * S;
/// "AC Electrical Characteristics", temperature conversion time, typical.
const CONVERSION_PS: u64 = 125 * MS;
/// "Control Register", `CONV`: `BSY` follows a conversion the user started about 2 ms later.
const BUSY_DELAY_PS: u64 = 2 * MS;

const TIME_REGS: usize = 7;
const ALARM_1: usize = 0x07;
const ALARM_2: usize = 0x0B;
const CONTROL: usize = 0x0E;
const STATUS: usize = 0x0F;
const AGING: usize = 0x10;
const TEMP: usize = 0x11;
const REGS: usize = 0x13;

// `CONTROL`. `A1IE` and `A2IE` are bits 0 and 1, where `STATUS` has `A1F` and `A2F`.
const EOSC: u8 = 0x80;
const BBSQW: u8 = 0x40;
const CONV: u8 = 0x20;
const INTCN: u8 = 0x04;
// `STATUS`.
const OSF: u8 = 0x80;
const EN32KHZ: u8 = 0x08;
const BSY: u8 = 0x04;
const ALARMS: u8 = 0x03;

/// The registers after the first power: "Figure 1", "Power Control" and each register's POR row.
/// The sheet leaves the alarms undefined. Zeros match no date.
const POWER_ON: [u8; REGS] = {
    let mut regs = [0; REGS];
    (regs[3], regs[4], regs[5]) = (1, 1, 1);
    regs[CONTROL] = 0x1C;
    regs[STATUS] = OSF | EN32KHZ;
    regs
};

/// The edges in a second at each `RS2` and `RS1`: 1 Hz, 1.024 kHz, 4.096 kHz and 8.192 kHz.
const SQUARE_EDGES: [u64; 4] = [2, 2_048, 8_192, 16_384];

/// Days of each month, from January.
const DAYS: [u8; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ds3231 {
    regs: [u8; REGS],
    /// The time registers as the last START, or the pointer's last wrap to 0, found them.
    buffer: [u8; TIME_REGS],
    pointer: usize,
    /// The next byte written is a register address.
    set_pointer: bool,
    cell: bool,
    vcc: bool,
    above_vpf: bool,
    /// It has a time to keep. A chip that lost both supplies, or never had `VCC`, does not.
    alive: bool,
    /// When the second it is in began. `None` while its oscillator stands still.
    second: Option<Time>,
    next_conversion: Time,
    /// When `BSY` shows the conversion in progress, and when it ends.
    converting: Option<(Time, Time)>,
    /// `INT/SQW` pulls low.
    low: bool,
    reached: Time,
}

impl State for Ds3231 {}

fn after(at: Time, ps: u64) -> Time {
    Time::from_ps(at.as_ps().saturating_add(ps))
}

fn bcd(value: u8) -> u8 {
    ((value / 10) << 4) | (value % 10)
}

fn binary(bcd: u8) -> u8 {
    (bcd >> 4) * 10 + (bcd & 0x0F)
}

/// The time registers at `unix`, seconds from 1970-01-01 00:00:00, in 24-hour mode. The day of
/// the week is 1 on a Monday, as RTClib writes it. The sheet leaves its meaning to the user.
fn registers_at(unix: u64) -> [u8; TIME_REGS] {
    let (mut days, seconds) = (unix / 86_400, unix % 86_400);
    let weekday = (days + 3) % 7 + 1;
    let leap = |year: u64| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    let mut year = 1970;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let mut month = 0;
    loop {
        let length = u64::from(DAYS[month]) + u64::from(month == 1 && leap(year));
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    [
        seconds % 60,
        seconds / 60 % 60,
        seconds / 3600,
        weekday,
        days + 1,
        month as u64 + 1,
        year % 100,
    ]
    .map(|field| bcd(field as u8))
}

impl Ds3231 {
    fn off(cell: bool) -> Ds3231 {
        Ds3231 {
            regs: POWER_ON,
            buffer: [0; TIME_REGS],
            pointer: 0,
            set_pointer: false,
            cell,
            vcc: false,
            above_vpf: false,
            alive: false,
            second: None,
            next_conversion: Time::ZERO,
            converting: None,
            low: false,
            reached: Time::ZERO,
        }
    }

    /// `VCC` or the cell changed at `at`.
    fn supplies(&mut self, at: Time) {
        if !self.vcc && !self.cell {
            *self = Ds3231 {
                low: self.low,
                reached: self.reached,
                ..Ds3231::off(false)
            };
            return;
        }
        // "Power Control": a chip that only just got its cell waits for `VCC`.
        self.alive |= self.vcc;
        // "Control Register": `EOSC` stops the oscillator on the cell alone.
        let runs = self.alive && (self.vcc || self.regs[CONTROL] & EOSC == 0);
        if runs && self.second.is_none() {
            self.second = Some(at);
            self.next_conversion = after(at, FIRST_CONVERSION_PS);
        } else if !runs && self.second.take().is_some() {
            self.regs[STATUS] |= OSF;
            self.converting = None;
        }
    }

    /// The second a square wave on `INT/SQW` counts from and its edges in one, or `None` while the
    /// pin is an alarm output, off, or without an oscillator ("Control Register").
    fn square(&self) -> Option<(Time, u64)> {
        let edges = SQUARE_EDGES[usize::from(self.regs[CONTROL] >> 3 & 0b11)];
        let second = self.second?;
        (self.enabled() && self.regs[CONTROL] & INTCN == 0).then_some((second, edges))
    }

    /// "Control Register", `BBSQW`: without it the pin lets go below the power-fail voltage.
    fn enabled(&self) -> bool {
        self.above_vpf || self.regs[CONTROL] & BBSQW != 0
    }

    /// Whether `INT/SQW` pulls low at `at`. A square wave falls as the second begins and, at 1 Hz,
    /// rises 500 ms later ("Clock and Calendar").
    fn pulls(&self, at: Time) -> bool {
        if let Some((second, edges)) = self.square() {
            return passed(second, at, edges).is_multiple_of(2);
        }
        let control = self.regs[CONTROL];
        self.enabled() && control & INTCN != 0 && control & self.regs[STATUS] & ALARMS != 0
    }

    /// What happens next by itself.
    fn due(&self) -> Option<Time> {
        let second = after(self.second?, S);
        let edge = self.square().map(|(from, edges)| {
            let edge = passed(from, self.reached, edges) + 1;
            after(from, edge * S / edges)
        });
        let done = self.converting.map(|(_, done)| done);
        [Some(second), Some(self.next_conversion), done, edge]
            .into_iter()
            .flatten()
            .min()
    }

    /// Runs what is due at `at`.
    fn act(&mut self, cx: &Cx, at: Time) {
        if self.converting.is_some_and(|(_, done)| done == at) {
            self.measure(cx);
        }
        if self.next_conversion == at {
            self.next_conversion = after(at, CONVERSION_CYCLE_PS);
            self.converting = self.converting.or(Some((at, after(at, CONVERSION_PS))));
        }
        if self.second.is_some_and(|second| after(second, S) == at) {
            self.second = Some(at);
            self.tick();
            self.compare();
        }
    }

    /// "Temperature Registers": 0.25 °C a step, in two's complement from the top of `11h`.
    fn measure(&mut self, cx: &Cx) {
        let quarters = (cx.world(Quantity::Temperature).clamp(-40.0, 85.0) * 4.0).round() as i16;
        self.regs[TEMP..].copy_from_slice(&(quarters << 6).to_be_bytes());
        self.regs[CONTROL] &= !CONV;
        self.converting = None;
    }

    /// One second on the time registers ("Clock and Calendar").
    fn tick(&mut self) {
        let mut up = |reg: usize, last: u8, first: u8| {
            let value = binary(self.regs[reg]);
            self.regs[reg] = bcd(if value >= last { first } else { value + 1 });
            value >= last
        };
        if !(up(0, 59, 0) && up(1, 59, 0)) {
            return;
        }
        let hours = self.regs[2];
        let midnight = if hours & 0x40 == 0 {
            let last = binary(hours) >= 23;
            self.regs[2] = if last { 0 } else { bcd(binary(hours) + 1) };
            last
        } else {
            // 12-hour mode: 11 turns to 12 with the other half of the day, and 12 to 1.
            let hour = binary(hours & 0x1F);
            let half = hours & 0x20 ^ if hour == 11 { 0x20 } else { 0 };
            self.regs[2] = 0x40 | half | bcd(if hour >= 12 { 1 } else { hour + 1 });
            hour == 11 && half == 0
        };
        if !midnight {
            return;
        }
        self.regs[3] = self.regs[3] % 7 + 1;
        // "with leap-year compensation valid up to 2100", so each fourth year.
        let month = binary(self.regs[5] & 0x1F);
        let leap = month == 2 && binary(self.regs[6]).is_multiple_of(4);
        let days = DAYS[usize::from(month.clamp(1, 12)) - 1] + u8::from(leap);
        let date = binary(self.regs[4]);
        self.regs[4] = bcd(if date >= days { 1 } else { date + 1 });
        if date < days {
            return;
        }
        let century = self.regs[5] & 0x80;
        self.regs[5] = century | bcd(if month >= 12 { 1 } else { month + 1 });
        if month >= 12 {
            let year = binary(self.regs[6]);
            self.regs[6] = bcd(if year >= 99 { 0 } else { year + 1 });
            self.regs[5] ^= if year >= 99 { 0x80 } else { 0 };
        }
    }

    /// "Alarms", Table 2: the match is tested as a second begins. Bit 7 leaves a register out, and
    /// bit 6 of the last one picks the day of the week over the date.
    fn compare(&mut self) {
        let time = &self.regs[..TIME_REGS];
        let fits = |alarm: u8, now: u8| alarm & 0x80 != 0 || alarm & 0x7F == now;
        let day = |alarm: u8| match alarm & 0x40 {
            0 => fits(alarm, time[4]),
            _ => fits(alarm & !0x40, time[3]),
        };
        let [seconds, minutes, hours, date] = [0, 1, 2, 3].map(|k| self.regs[ALARM_1 + k]);
        let first =
            fits(seconds, time[0]) && fits(minutes, time[1]) && fits(hours, time[2]) && day(date);
        let [minutes, hours, date] = [0, 1, 2].map(|k| self.regs[ALARM_2 + k]);
        let second = time[0] == 0 && fits(minutes, time[1]) && fits(hours, time[2]) && day(date);
        self.regs[STATUS] |= u8::from(first) | u8::from(second) << 1;
    }

    fn write_register(&mut self, cx: &mut Cx, at: Time, byte: u8) {
        let old = self.regs[self.pointer];
        self.regs[self.pointer] = match self.pointer {
            0 => {
                // The countdown chain starts again, and with it the square wave.
                self.second = Some(at);
                byte & 0x7F
            }
            1 | 2 => byte & 0x7F,
            3 => byte & 0x07,
            4 => byte & 0x3F,
            5 => byte & 0x9F,
            CONTROL => {
                if byte & CONV != 0 && self.converting.is_none() {
                    self.converting = Some((after(at, BUSY_DELAY_PS), after(at, CONVERSION_PS)));
                }
                // `CONV` stays set until the conversion ends.
                byte | old & CONV
            }
            STATUS => {
                if byte & !old & EN32KHZ != 0 {
                    cx.unmodeled("output_32khz", at);
                }
                // The flags take only a 0.
                byte & EN32KHZ | byte & old & (OSF | ALARMS)
            }
            // The year, the alarms and the aging offset.
            6..CONTROL | AGING => byte,
            _ => old,
        };
    }

    fn advance(&mut self) {
        self.pointer = (self.pointer + 1) % REGS;
        if self.pointer == 0 {
            self.latch();
        }
    }

    fn latch(&mut self) {
        self.buffer.copy_from_slice(&self.regs[..TIME_REGS]);
    }
}

/// How many of the `edges` in the second that began at `from` are over at `at`. Edge `k` comes
/// `k / edges` seconds in, cut to a picosecond.
fn passed(from: Time, at: Time, edges: u64) -> u64 {
    ((at.as_ps().saturating_sub(from.as_ps()) + 1) * edges - 1) / S
}

impl Device for Ds3231 {
    const WORLD: &'static [Quantity] = &[Quantity::Temperature];
    const INPUTS: &'static [&'static str] = &["cell"];

    /// `time` is seconds from 1970-01-01 00:00:00 on this clock at t = 0, and `cell` whether the
    /// cell is in then.
    fn new(params: &Params<'_>) -> Result<Ds3231, Error> {
        let mut device = Ds3231::off(params.bool("cell").unwrap_or(true));
        if let Some(time) = params.int("time") {
            let time = u64::try_from(time).map_err(|_| Error("ds3231 time is negative"))?;
            device.regs[..TIME_REGS].copy_from_slice(&registers_at(time));
            device.regs[STATUS] = EN32KHZ;
            device.alive = true;
            device.second = Some(Time::ZERO);
            // It measured on its cell before, so its first reading is there at once.
            device.next_conversion = Time::from_ps(CONVERSION_CYCLE_PS);
            device.converting = Some((Time::ZERO, Time::from_ps(1)));
        }
        Ok(device)
    }

    fn run_until(&mut self, cx: &mut Cx, limit: Time) -> Option<Stop> {
        let stop = |at| {
            Some(Stop {
                at,
                sample: false,
                record: false,
            })
        };
        let cell = cx.input(CELL) != 0.0;
        let next = after(self.reached, 1);
        if next <= limit && (cell != self.cell || self.pulls(self.reached) != self.low) {
            // A write, a supply or the cell changed at `reached`. The pin follows 1 ps later.
            if cell != self.cell {
                self.cell = cell;
                self.supplies(self.reached);
            }
            self.low = self.pulls(self.reached);
            self.reached = next;
            return stop(next);
        }
        while let Some(at) = self.due().filter(|&at| at <= limit) {
            self.act(cx, at);
            self.reached = at;
            if self.pulls(at) != self.low {
                self.low = !self.low;
                return stop(at);
            }
        }
        self.reached = limit;
        None
    }

    fn drive(&self) -> Drives {
        Drives::new([if self.low { Drive::Low } else { Drive::Off }])
    }

    fn draw(&self) -> Draw {
        Draw {
            amps: STANDBY_A,
            holds_above_v: VCC_MIN_V,
        }
    }

    fn input(&mut self, _cx: &mut Cx, at: Time, levels: Levels) {
        self.above_vpf = levels.high(WATCH_VPF);
        let vcc = levels.high(WATCH_VCC_MIN);
        if vcc != self.vcc {
            self.vcc = vcc;
            self.supplies(at);
        }
    }
}

impl I2cTarget for Ds3231 {
    fn awake(&self) -> bool {
        self.vcc
    }

    fn start(&mut self, _cx: &mut Cx, _at: Time, dir: Dir) {
        self.set_pointer = dir == Dir::Write;
        self.latch();
    }

    fn write(&mut self, cx: &mut Cx, at: Time, byte: u8) -> Ack {
        if self.set_pointer {
            self.set_pointer = false;
            self.pointer = usize::from(byte) % REGS;
        } else {
            self.write_register(cx, at, byte);
            self.advance();
        }
        Ack::Yes
    }

    fn read(&mut self, _cx: &mut Cx, at: Time) -> u8 {
        let mut byte = match self.buffer.get(self.pointer) {
            Some(&byte) => byte,
            None => self.regs[self.pointer],
        };
        if self.pointer == STATUS && self.converting.is_some_and(|(busy, _)| at >= busy) {
            byte |= BSY;
        }
        self.advance();
        byte
    }

    fn talked_beside(&mut self, cx: &mut Cx, at: Time) {
        cx.unmodeled("module_eeprom", at);
    }
}
