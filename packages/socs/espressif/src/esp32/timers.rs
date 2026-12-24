//! The two timer groups: in each, the general timers T0 and T1, the LAC timer behind `esp_timer`,
//! and a watchdog. Group 0 also measures the RTC slow clock.
//!
//! The three timers have one layout. Each counts 64 bits on the APB clock through its divider,
//! where a stored 0 is 65536 and 1 is 2. The first count comes a whole period after a start or a
//! load. A write to the update register latches the count, which the value registers then read.
//! An alarm fires once the count is at or past the alarm in its direction, so one set in the past
//! fires at once. The fire sets the timer's raw bit, clears its alarm enable, and with autoreload
//! loads the count. An interrupt line is the raw bit with its `INT_ENA` bit and its level enable.
//! Counts and the watchdog's stage keep what they have when the APB clock changes.
//!
//! The model refuses an edge interrupt, the LAC timer's `RTC_ONLY`, and a watchdog stage that
//! resets one CPU. A calibration counts crystal cycles over whole cycles of the clock it measures,
//! from that clock's next edge on: the RTC's slow clock, or the 8 MHz oscillator over 256, by
//! which the ROM and the bootloader find the crystal's rate. Both run at their nominal rates. A
//! reset leaves the group measuring one cycle of the latter over and over, so the model holds that
//! result from the reset on. It refuses to start such a repeat, or to measure a 32 kHz crystal.
//!
//! ESP32 TRM v5.5, chapters 18 and 19, and IDF v5.5.5,
//! `components/soc/esp32/register/soc/timer_group_reg.h`.

use super::blocks::Refused;
use super::rtc::{ResetCause, SLOW_HZ};
use super::watchdog::{Act, Watchdog};
use crate::s3::clock::XTAL;
use crate::s3::{TICK_HZ, Tick};

/// `TIMERGROUP0` and `TIMERGROUP1`.
pub(crate) const BASES: [u32; 2] = [0x3ff5_f000, 0x3ff6_0000];
const PARTS: [&str; 2] = ["timer group 0", "timer group 1"];

const EN: u32 = 1 << 31;
const INCREASE: u32 = 1 << 30;
const AUTORELOAD: u32 = 1 << 29;
const DIVIDER_SHIFT: u32 = 13;
const EDGE_INT_EN: u32 = 1 << 12;
const LEVEL_INT_EN: u32 = 1 << 11;
const ALARM_EN: u32 = 1 << 10;
/// `TIMG_LACT_RTC_ONLY`.
const RTC_ONLY: u32 = 1 << 7;

/// Where each timer's registers start, and the reset value of its configuration.
const TIMERS: [(u32, u32); 3] = [
    (0x00, 0x6000_2000),
    (0x24, 0x6000_2000),
    (0x70, 0x6000_2300),
];
/// `TIMG_LACTRTC_REG`, which the LAC timer has between its configuration and its count.
const LACT_RTC: u32 = 0x74;
/// Each timer's bit in the interrupt registers, and the watchdog's.
const BITS: [u32; 3] = [1 << 0, 1 << 1, 1 << 3];
const WDT_BIT: u32 = 1 << 2;

const WDT_CONFIG0: u32 = 0x48;
const WDT_CONFIG1: u32 = 0x4c;
const WDT_FEED: u32 = 0x60;
const WDT_WPROTECT: u32 = 0x64;
pub(crate) const WDT_KEY: u32 = 0x50d8_3aa1;
const WDT_EDGE_INT_EN: u32 = 1 << 22;
const WDT_LEVEL_INT_EN: u32 = 1 << 21;
const WDT_FLASHBOOT: u32 = 1 << 14;

const CAL: u32 = 0x68;
const CAL_VALUE: u32 = 0x6c;
const CAL_START: u32 = 1 << 31;
const CAL_READY: u32 = 1 << 15;
const CAL_CLOCK_SHIFT: u32 = 13;
const CAL_CYCLING: u32 = 1 << 12;

/// The 8 MHz oscillator's nominal rate, `SOC_CLK_RC_FAST_FREQ_APPROX`.
pub(crate) const FAST_HZ: u64 = 8_500_000;

const INT_ENA: u32 = 0x98;
const INT_RAW: u32 = 0x9c;
const INT_ST: u32 = 0xa0;
const INT_CLR: u32 = 0xa4;

/// Whether a store to the register at `offset` only latches a count for a later read.
pub(crate) fn quiet(offset: u32) -> bool {
    matches!(offset, 0x0c | 0x30 | 0x80)
}

/// One 64-bit counter.
#[derive(Clone, Debug)]
struct Timer {
    config: u32,
    load: u64,
    alarm: u64,
    latched: u64,
    /// The count at `since`, with the APB clocks `spent` toward the next.
    count: u64,
    spent: u64,
    since: Tick,
    /// When the alarm fires.
    due: Option<Tick>,
}

impl Timer {
    fn new(config: u32) -> Timer {
        Timer {
            config,
            load: 0,
            alarm: 0,
            latched: 0,
            count: 0,
            spent: 0,
            since: Tick(0),
            due: None,
        }
    }

    fn divider(&self) -> u64 {
        match (self.config >> DIVIDER_SHIFT) & 0xffff {
            0 => 65_536,
            1 => 2,
            divider => divider.into(),
        }
    }

    /// Brings the count to `now`, and `since` to the last APB clock before it.
    fn advance(&mut self, now: Tick, apb: u64) {
        if self.config & EN == 0 {
            self.since = self.since.max(now);
        } else {
            let passed = now.0.saturating_sub(self.since.0) / apb;
            self.since.0 += passed * apb;
            let clocks = self.spent + passed;
            let counts = clocks / self.divider();
            self.spent = clocks % self.divider();
            self.count = if self.config & INCREASE != 0 {
                self.count.wrapping_add(counts)
            } else {
                self.count.wrapping_sub(counts)
            };
        }
    }

    /// Sets when the alarm fires, from the count at `since`.
    fn aim(&mut self, apb: u64) {
        self.due = None;
        if self.config & (EN | ALARM_EN) != EN | ALARM_EN {
            return;
        }
        let ahead = if self.config & INCREASE != 0 {
            self.alarm.saturating_sub(self.count)
        } else {
            self.count.saturating_sub(self.alarm)
        };
        self.due = ahead
            .checked_mul(self.divider())
            .and_then(|clocks| clocks.saturating_sub(self.spent).checked_mul(apb))
            .and_then(|ticks| self.since.0.checked_add(ticks))
            .map(Tick);
    }

    fn set(&mut self, count: u64, at: Tick) {
        (self.count, self.spent, self.since) = (count, 0, at);
    }

    /// Fires the alarm if it is due by `now`.
    fn settle(&mut self, now: Tick) -> bool {
        let Some(due) = self.due.filter(|&due| due <= now) else {
            return false;
        };
        self.due = None;
        self.config &= !ALARM_EN;
        if self.config & AUTORELOAD != 0 {
            self.set(self.load, due);
        }
        true
    }

    /// The register `word` words after the configuration's.
    fn read(&self, word: u32) -> Option<u32> {
        Some(match word {
            0 => self.config,
            1 => self.latched as u32,
            2 => (self.latched >> 32) as u32,
            4 => self.alarm as u32,
            5 => (self.alarm >> 32) as u32,
            6 => self.load as u32,
            7 => (self.load >> 32) as u32,
            3 | 8 => 0,
            _ => return None,
        })
    }

    fn write(&mut self, now: Tick, apb: u64, word: u32, value: u32) -> bool {
        self.advance(now, apb);
        let low = |old: u64| old & !0xffff_ffff | u64::from(value);
        let high = |old: u64| old & 0xffff_ffff | u64::from(value) << 32;
        match word {
            0 => {
                if self.config & EN == 0 {
                    self.spent = 0;
                }
                self.config = value;
                self.spent %= self.divider();
            }
            1 | 2 => {}
            3 => {
                self.latched = self.count;
                return true;
            }
            4 => self.alarm = low(self.alarm),
            5 => self.alarm = high(self.alarm),
            6 => self.load = low(self.load),
            7 => self.load = high(self.load),
            8 => self.set(self.load, now),
            _ => return false,
        }
        self.aim(apb);
        true
    }
}

/// `TIMG_RTCCALICFG_REG`'s measurement of the slow clock.
#[derive(Clone, Copy, Debug, Default)]
struct Calibration {
    config: u32,
    ready: Option<Tick>,
    value: u32,
}

impl Calibration {
    /// The crystal cycles in `cycles` of a clock of `rate` over `over`.
    fn value(cycles: u64, rate: u64, over: u64) -> u32 {
        (cycles * over * (TICK_HZ / XTAL) / rate) as u32
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Group {
    index: usize,
    /// Ticks for each APB clock.
    apb: u64,
    timers: [Timer; 3],
    lact_rtc: u32,
    dog: Watchdog,
    /// The watchdog raised its interrupt, and nothing has fed it since.
    dog_unfed: bool,
    wdt_config: [u32; 2],
    unlocked: u32,
    calibration: Calibration,
    enabled: u32,
    raw: u32,
}

impl Group {
    /// Group `index` as a reset at `now` leaves it, on an APB clock of `apb` ticks. Flash boot
    /// protection runs group 0's watchdog from there.
    pub(crate) fn new(index: usize, now: Tick, apb: u64) -> Group {
        let mut group = Group {
            index,
            apb,
            timers: TIMERS.map(|(_, config)| Timer::new(config)),
            lact_rtc: 0,
            dog: Watchdog::new(apb, [0x018c_ba80, 0x07ff_ffff, 0x000f_ffff, 0x000f_ffff]),
            dog_unfed: false,
            wdt_config: [0x0004_c000, 0x0001_0000],
            unlocked: WDT_KEY,
            calibration: Calibration {
                config: 0x0001_3000,
                ready: None,
                value: Calibration::value(1, FAST_HZ, 256),
            },
            enabled: 0,
            raw: 0,
        };
        let acts = group.acts(group.wdt_config[0]).expect("the reset value");
        group.dog.run(now, acts);
        group
    }

    /// Stops the watchdog, as a reset of the group through DPORT does. IDF resets group 0 for
    /// `esp_timer` and leaves its flash boot protection bit set, and that chip runs on.
    pub(crate) fn hold(&mut self, now: Tick) {
        self.dog.run(now, None);
    }

    fn acts(&self, config: u32) -> Result<Option<[Act; 4]>, Refused> {
        let system = [ResetCause::Timer0Watchdog, ResetCause::Timer1Watchdog][self.index];
        let mut acts = [Act::Nothing; 4];
        for (stage, act) in acts.iter_mut().enumerate() {
            *act = match (config >> (29 - 2 * stage)) & 0x3 {
                0 => Act::Nothing,
                1 => Act::Interrupt,
                2 if config & EN == 0 => Act::Nothing,
                2 => {
                    let what = "a watchdog stage that resets one CPU";
                    return Err(Refused::Setting(PARTS[self.index], what));
                }
                _ => Act::Reset(system),
            };
        }
        let flashboot = self.index == 0 && config & WDT_FLASHBOOT != 0;
        if flashboot {
            acts[0] = Act::Reset(system);
        }
        Ok((config & EN != 0 || flashboot).then_some(acts))
    }

    pub(crate) fn settle(&mut self, now: Tick) {
        for (timer, bit) in self.timers.iter_mut().zip(BITS) {
            if timer.settle(now) {
                self.raw |= bit;
            }
        }
        if self.dog.settle(now) {
            self.raw |= WDT_BIT;
            self.dog_unfed = true;
        }
    }

    /// Changes the APB clock at `now`.
    pub(crate) fn reclock(&mut self, now: Tick, apb: u64) {
        self.settle(now);
        for timer in &mut self.timers {
            timer.advance(now, self.apb);
            timer.since = now;
            timer.aim(apb);
        }
        self.dog.reclock(now, apb);
        self.apb = apb;
    }

    /// Leaves out the ticks from `from`, to which the group has settled, to `to`, for which its
    /// clock stood.
    pub(crate) fn pause(&mut self, from: Tick, to: Tick) {
        let delta = to.0 - from.0;
        for timer in &mut self.timers {
            timer.advance(from, self.apb);
            timer.since.0 += delta;
            timer.aim(self.apb);
        }
        self.dog.pause(delta);
    }

    /// Whether a timer or the watchdog counts.
    pub(crate) fn counts(&self) -> bool {
        self.timers.iter().any(|timer| timer.config & EN != 0) || self.dog.resets_at().is_some()
    }

    /// Whether its watchdog raised its interrupt, and no store has fed it since.
    pub(crate) fn dog_unfed(&self) -> bool {
        self.dog_unfed
    }

    /// The interrupt lines that are high: T0's, T1's, the watchdog's and the LAC timer's.
    pub(crate) fn lines(&self) -> u32 {
        let pending = self.raw & self.enabled;
        if pending == 0 {
            return 0;
        }
        let mut lines = 0;
        for (timer, bit) in self.timers.iter().zip(BITS) {
            if timer.config & LEVEL_INT_EN != 0 {
                lines |= pending & bit;
            }
        }
        if self.wdt_config[0] & WDT_LEVEL_INT_EN != 0 {
            lines |= pending & WDT_BIT;
        }
        lines
    }

    /// When a line may rise next.
    pub(crate) fn next_event(&self) -> Option<Tick> {
        let waits = |bit: u32| self.enabled & bit != 0;
        let timers = self.timers.iter().zip(BITS);
        let dog = self.dog.interrupts_at().filter(|_| waits(WDT_BIT));
        timers
            .filter(|&(_, bit)| waits(bit))
            .filter_map(|(timer, _)| timer.due)
            .chain(dog)
            .min()
    }

    pub(crate) fn resets_at(&self) -> Option<(Tick, ResetCause)> {
        self.dog.resets_at()
    }

    /// The timer whose registers hold `offset`, and which of them it is.
    fn timer(offset: u32) -> Option<(usize, u32)> {
        match offset {
            0x00..0x24 => Some((0, offset / 4)),
            0x24..0x48 => Some((1, (offset - 0x24) / 4)),
            0x70 => Some((2, 0)),
            0x78..0x98 => Some((2, (offset - 0x74) / 4)),
            _ => None,
        }
    }

    pub(crate) fn read(&mut self, now: Tick, offset: u32) -> Option<u32> {
        self.settle(now);
        if let Some((timer, word)) = Self::timer(offset) {
            return self.timers[timer].read(word);
        }
        Some(match offset {
            LACT_RTC => self.lact_rtc,
            WDT_CONFIG0 | WDT_CONFIG1 => self.wdt_config[(offset - WDT_CONFIG0) as usize / 4],
            0x50..=0x5c => self.dog.holds[(offset - 0x50) as usize / 4],
            WDT_FEED => 0,
            WDT_WPROTECT => self.unlocked,
            CAL => {
                let done = self.calibration.ready.is_some_and(|ready| ready <= now);
                self.calibration.config | if done { CAL_READY } else { 0 }
            }
            CAL_VALUE => self.calibration.value << 7,
            INT_ENA => self.enabled,
            INT_RAW => self.raw,
            INT_ST => self.lines(),
            INT_CLR => 0,
            _ => return None,
        })
    }

    pub(crate) fn write(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
    ) -> Option<Result<(), Refused>> {
        self.settle(now);
        let refused = |what| Some(Err(Refused::Setting(PARTS[self.index], what)));
        if let Some((timer, word)) = Self::timer(offset) {
            if word == 0 && value & EDGE_INT_EN != 0 {
                return refused("a timer's edge interrupt");
            }
            if (timer, word) == (2, 0) && value & RTC_ONLY != 0 {
                return refused("the LAC timer on the RTC clock");
            }
            let kept = self.timers[timer].write(now, self.apb, word, value);
            self.settle(now);
            return kept.then_some(Ok(()));
        }
        match offset {
            WDT_CONFIG0..=WDT_FEED if self.unlocked != WDT_KEY => {}
            WDT_CONFIG0 => {
                if value & WDT_EDGE_INT_EN != 0 {
                    return refused("the watchdog's edge interrupt");
                }
                match self.acts(value) {
                    Ok(acts) => self.dog.run(now, acts),
                    Err(refused) => return Some(Err(refused)),
                }
                self.wdt_config[0] = value;
            }
            WDT_CONFIG1 => {
                self.dog.prescale(now, value >> 16);
                self.wdt_config[1] = value;
            }
            0x50..=0x5c => self.dog.holds[(offset - 0x50) as usize / 4] = value,
            WDT_FEED => {
                self.dog.feed(now);
                self.dog_unfed = false;
            }
            WDT_WPROTECT => self.unlocked = value,
            LACT_RTC => self.lact_rtc = value,
            CAL if self.index != 0 => return None,
            CAL => return Some(self.calibrate(now, value)),
            INT_ENA => self.enabled = value & 0xf,
            INT_CLR => self.raw &= !value,
            _ => return None,
        }
        Some(Ok(()))
    }

    fn calibrate(&mut self, now: Tick, value: u32) -> Result<(), Refused> {
        let starts = value & CAL_START != 0 && self.calibration.config & CAL_START == 0;
        self.calibration.config = value & !CAL_READY;
        if value & CAL_START == 0 {
            self.calibration.ready = None;
        }
        if !starts {
            return Ok(());
        }
        // The clock's rate, and what its cycles are divided by.
        let (rate, over) = match value >> CAL_CLOCK_SHIFT & 0x3 {
            _ if value & CAL_CYCLING != 0 => {
                let what = "a clock calibration that repeats";
                return Err(Refused::Setting(PARTS[self.index], what));
            }
            0 => (SLOW_HZ, 1),
            1 => (FAST_HZ, 256),
            _ => {
                let what = "a calibration against a 32 kHz crystal";
                return Err(Refused::Setting(PARTS[self.index], what));
            }
        };
        let cycles = u64::from((value >> 16) & 0x7fff);
        let edge = |n: u64| (n * TICK_HZ * over).div_ceil(rate);
        let next = now.0 * rate / (TICK_HZ * over) + 1;
        self.calibration.ready = Some(Tick(edge(next + cycles)));
        self.calibration.value = Calibration::value(cycles, rate, over);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLOW: u64 = TICK_HZ / SLOW_HZ;
    const APB: u64 = 6;

    fn group() -> Group {
        Group::new(1, Tick(0), APB)
    }

    fn write(group: &mut Group, now: u64, offset: u32, value: u32) {
        group.write(Tick(now), offset, value).unwrap().unwrap();
    }

    fn count(group: &mut Group, now: u64, timer: u32) -> u32 {
        write(group, now, timer + 0x0c, 1);
        group.read(Tick(now), timer + 0x04).unwrap()
    }

    #[test]
    fn a_timer_counts_and_reloads_at_its_alarm() {
        let mut group = group();
        write(&mut group, 0, 0x10, 1000);
        write(&mut group, 0, INT_ENA, 1);
        let config = EN | INCREASE | AUTORELOAD | 80 << DIVIDER_SHIFT | LEVEL_INT_EN | ALARM_EN;
        write(&mut group, 0, 0x00, config);
        assert_eq!(count(&mut group, 479, 0), 0);
        assert_eq!(count(&mut group, 480, 0), 1);
        assert_eq!(group.next_event(), Some(Tick(480_000)));
        group.settle(Tick(480_480));
        assert_eq!(group.lines(), 1);
        assert_eq!(count(&mut group, 480_480, 0), 1, "it loaded 0 at the alarm");
        assert_eq!(group.read(Tick(480_480), 0), Some(config & !ALARM_EN));
        write(&mut group, 480_500, INT_CLR, 1);
        assert_eq!(group.lines(), 0);
        write(&mut group, 480_500, 0x00, config);
        assert_eq!(group.next_event(), Some(Tick(960_000)), "a steady period");
    }

    #[test]
    fn the_lac_timer_fires_at_once_on_an_alarm_in_the_past() {
        let mut group = group();
        let config = EN | INCREASE | 40 << DIVIDER_SHIFT | LEVEL_INT_EN;
        write(&mut group, 0, INT_ENA, 0xf);
        write(&mut group, 0, 0x84, u32::MAX);
        write(&mut group, 0, 0x88, u32::MAX);
        write(&mut group, 0, 0x70, config | ALARM_EN);
        assert_eq!(group.next_event(), None, "past the end of time");
        write(&mut group, 24_000, 0x70, config);
        write(&mut group, 24_000, 0x88, 0);
        write(&mut group, 24_000, 0x84, 99);
        write(&mut group, 24_000, 0x70, config | ALARM_EN);
        assert_eq!(group.lines(), 1 << 3);
        write(&mut group, 24_010, 0x80, 1);
        assert_eq!(group.read(Tick(30_000), 0x78), Some(100), "latched");
        assert!(group.write(Tick(0), 0x70, RTC_ONLY).unwrap().is_err());
    }

    #[test]
    fn counts_carry_over_a_clock_change() {
        let mut group = group();
        write(&mut group, 0, 0x24, EN | INCREASE | 80 << DIVIDER_SHIFT);
        group.reclock(Tick(4_800 + 240), 12);
        assert_eq!(count(&mut group, 4_800 + 240 + 479, 0x24), 10);
        assert_eq!(count(&mut group, 4_800 + 240 + 480, 0x24), 11);
    }

    #[test]
    fn a_calibration_ends_on_a_slow_clock_edge() {
        let mut group = Group::new(0, Tick(0), APB);
        write(&mut group, 10, CAL, 0);
        write(&mut group, 10, CAL, CAL_START | 100 << 16);
        assert_eq!(
            group.read(Tick(101 * SLOW - 1), CAL).unwrap() & CAL_READY,
            0
        );
        assert_ne!(group.read(Tick(101 * SLOW), CAL).unwrap() & CAL_READY, 0);
        assert_eq!(group.read(Tick(0), CAL_VALUE), Some(26_666 << 7));
        write(&mut group, 11, CAL, 0);
        write(&mut group, 12, CAL, CAL_START | 10 << 16 | 1 << 13);
        assert_eq!(group.read(Tick(0), CAL_VALUE), Some(12_047 << 7));
        write(&mut group, 13, CAL, 0);
        let other = group.write(Tick(14), CAL, CAL_START | 2 << 13);
        assert!(other.unwrap().is_err());
    }

    #[test]
    fn the_watchdog_needs_its_key_and_refuses_to_reset_one_cpu() {
        let mut group = group();
        assert_eq!(group.resets_at(), None, "only group 0 guards the boot");
        assert!(Group::new(0, Tick(0), 12).resets_at().is_some());
        write(&mut group, 0, WDT_CONFIG1, 40_000 << 16);
        write(&mut group, 0, 0x50, 600);
        let reset = (Tick(600 * 40_000 * APB), ResetCause::Timer1Watchdog);
        write(&mut group, 0, WDT_CONFIG0, EN | 3 << 29);
        assert_eq!(group.resets_at(), Some(reset));
        write(&mut group, 0, WDT_WPROTECT, 0);
        write(&mut group, 9, WDT_FEED, 1);
        assert_eq!(group.resets_at(), Some(reset), "locked");
        write(&mut group, 9, WDT_WPROTECT, WDT_KEY);
        write(&mut group, 9, WDT_FEED, 1);
        assert_eq!(group.resets_at().unwrap().0, Tick(reset.0.0 + 9));
        let one = group.write(Tick(9), WDT_CONFIG0, EN | 2 << 29);
        assert!(one.unwrap().is_err());
    }
}
