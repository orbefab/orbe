//! RTC_CNTL, the RTC controller: resets, their causes, the RTC's stall of each CPU, the RTC
//! timer, the RTC watchdog and the choice of the clocks.
//!
//! A CPU stalls while its two fields read `0x86` together: 2 in `RTC_CNTL_OPTIONS0_REG` and
//! `0x21` in `RTC_CNTL_SW_CPU_STALL_REG`. The reset bits of `RTC_CNTL_OPTIONS0_REG` act when
//! they are written and read 0.
//!
//! The RTC runs on its 150 kHz RC oscillator, at its nominal rate, and the model refuses the
//! others. The RTC timer counts it from power-on, through every reset but the RTC domain's. A
//! store to the update register latches the count at the clock's next edge. The watchdog counts
//! the same clock, and guards the boot from power-on.
//!
//! The brown-out detector looks while the program has it on. It raises its interrupt while the
//! supply stands under the level the program picked, so a clear of the interrupt does not outlast
//! a supply that stays low. The model refuses its reset of the chip, which no Arduino sketch
//! turns on, and leaves out what it does to the flash and the radio.
//!
//! A store of `RTC_CNTL_SLEEP_EN` puts the chip to sleep, light or deep, until one of the sources
//! `RTC_CNTL_WAKEUP_ENA` names is up: the timer, once its count reaches `RTC_CNTL_SLP_VAL`, a pin
//! as `ext0`, pins as `ext1`, and in a light sleep a pin as GPIO. The RTC's own count takes the
//! sleep's times: at least `RTC_CNTL_MIN_SLP_VAL` asleep, and from the source on the waits for the
//! crystal and the 8 MHz oscillator that lost their power, then [`WAKEUP_DELAY`]. A deep sleep adds
//! the wait for the digital core's power. The model takes the sleep to start at the store. A wake by
//! GPIO whose pin is up already is rejected, and the chip runs on. The watchdog rests in a sleep
//! where `RTC_CNTL_WDT_PAUSE_IN_SLP` says so.
//!
//! The model refuses a wake by touch, the ULP, a UART, SDIO, Wi-Fi or Bluetooth.
//!
//! IDF v5.5.5, `components/soc/esp32/register/soc/rtc_cntl_reg.h`,
//! `components/esp_rom/esp32/include/esp32/rom/rtc.h` and
//! `components/esp_hw_support/port/esp32/rtc_sleep.c`.

use super::blocks::Refused;
use super::pins::Pins;
use super::timers::{FAST_HZ, WDT_KEY};
use super::watchdog::{Act, Watchdog};
use crate::s3::clock::{TICK_HZ, XTAL};
use crate::s3::{CoreId, Tick};
use crate::sleep::{EXT0, EXT1, GPIO, Sleeping, TIMER};

pub(crate) const BASE: u32 = 0x3ff4_8000;

/// The nominal rate of the RTC's RC oscillator, `SOC_CLK_RC_SLOW_FREQ_APPROX`.
pub(crate) const SLOW_HZ: u64 = 150_000;
const SLOW: u64 = TICK_HZ / SLOW_HZ;

const OPTIONS0: u32 = 0x00;
const SLP_TIMER0: u32 = 0x04;
const SLP_TIMER1: u32 = 0x08;
const TIME_UPDATE: u32 = 0x0c;
const TIME0: u32 = 0x10;
const TIME1: u32 = 0x14;
const STATE0: u32 = 0x18;
const TIMER1: u32 = 0x1c;
const TIMER4: u32 = 0x28;
const TIMER5: u32 = 0x2c;
const RESET_STATE: u32 = 0x34;
const WAKEUP_STATE: u32 = 0x38;
const INT_ENA: u32 = 0x3c;
const INT_RAW: u32 = 0x40;
const INT_ST: u32 = 0x44;
const INT_CLR: u32 = 0x48;
const EXT_WAKEUP_CONF: u32 = 0x60;
const SLP_REJECT_CONF: u32 = 0x64;
const CLK_CONF: u32 = 0x70;
const WDT_CONFIG0: u32 = 0x8c;
const WDT_FEED: u32 = 0xa0;
const WDT_WPROTECT: u32 = 0xa4;
const SW_CPU_STALL: u32 = 0xac;
const EXT_WAKEUP1: u32 = 0xcc;
const EXT_WAKEUP1_STATUS: u32 = 0xd0;
const BROWN_OUT: u32 = 0xd4;

/// `RTC_CNTL_WAKEUP_ENA` and `RTC_CNTL_WAKEUP_CAUSE`, 11 bits each, with a bit for each source:
/// those of [`crate::sleep`], `components/esp_hw_support/port/esp32/include/soc/rtc.h`.
const WAKEUP_ENA_SHIFT: u32 = 11;
const WAKEUP_CAUSE: u32 = 0x7ff;
/// The sources no model has.
const OTHER_SOURCES: [(u32, &str); 6] = [
    (1 << 4, "a wake from sleep by SDIO"),
    (1 << 5, "a wake from sleep by Wi-Fi"),
    (1 << 6 | 1 << 7, "a wake from sleep by a UART"),
    (1 << 8, "a wake from sleep by a touch pad"),
    (1 << 9, "a wake from sleep by the ULP coprocessor"),
    (1 << 10, "a wake from sleep by Bluetooth"),
];
/// `RTC_CNTL_EXT_WAKEUP1_LV` and `RTC_CNTL_EXT_WAKEUP0_LV`.
const EXT1_HIGH: u32 = 1 << 31;
const EXT0_HIGH: u32 = 1 << 30;
/// `RTC_CNTL_EXT_WAKEUP1_STATUS_CLR` and `RTC_CNTL_EXT_WAKEUP1_SEL`.
const EXT1_STATUS_CLR: u32 = 1 << 18;
const EXT1_SEL: u32 = 0x3_ffff;
/// `RTC_CNTL_DEEP_SLP_REJECT_EN`, `RTC_CNTL_LIGHT_SLP_REJECT_EN`, `RTC_CNTL_SDIO_REJECT_EN` and
/// `RTC_CNTL_GPIO_REJECT_EN`.
const DEEP_REJECT: u32 = 1 << 27;
const LIGHT_REJECT: u32 = 1 << 26;
const SDIO_REJECT: u32 = 1 << 25;
const GPIO_REJECT: u32 = 1 << 24;
/// `RTC_CNTL_SLP_WAKEUP_INT_RAW` and `RTC_CNTL_SLP_REJECT_INT_RAW`.
const WAKEUP_INT: u32 = 1 << 0;
const REJECT_INT: u32 = 1 << 1;
/// Cycles of the slow clock that the wake takes past its waits, `RTC_CNTL_WAKEUP_DELAY_CYCLES`.
const WAKEUP_DELAY: u64 = 7;
/// `RTC_CNTL_XTL_FORCE_PU`, and `RTC_CNTL_CK8M_FORCE_PU` in `RTC_CNTL_CLK_CONF_REG`.
const XTL_FORCE_PU: u32 = 1 << 13;
const CK8M_FORCE_PU: u32 = 1 << 26;

const UPDATE: u32 = 1 << 31;
const TIME_VALID: u32 = 1 << 30;
/// `RTC_CNTL_SLEEP_EN`.
const SLEEP_EN: u32 = 1 << 31;
/// `RTC_CNTL_ULP_CP_SLP_TIMER_EN`, which starts the ULP coprocessor.
const ULP_TIMER_EN: u32 = 1 << 24;
const STATE0_RESET: u32 = 0x3 << 20;
/// `RTC_CNTL_BBPLL_FORCE_PD`.
const BBPLL_FORCE_PD: u32 = 1 << 10;
/// `RTC_CNTL_WDT_INT_ENA` and its fellows.
const WDT_INT: u32 = 1 << 3;
/// `RTC_CNTL_BROWN_OUT_INT_ENA` and its fellows.
const BROWN_OUT_INT: u32 = 1 << 7;
/// `RTC_CNTL_BROWN_OUT_DET`, whether the supply is under the level, `RTC_CNTL_BROWN_OUT_ENA`,
/// `RTC_CNTL_DBROWN_OUT_THRES` and `RTC_CNTL_BROWN_OUT_RST_ENA`.
const BROWN_OUT_DET: u32 = 1 << 31;
const BROWN_OUT_ENA: u32 = 1 << 30;
const BROWN_OUT_LEVEL_SHIFT: u32 = 27;
const BROWN_OUT_RST_ENA: u32 = 1 << 26;
const BROWN_OUT_RESET: u32 = 0x13ff_0000;
/// `RTC_CNTL_ANA_CLK_RTC_SEL`, 0 for the RC oscillator.
const SLOW_SEL: u32 = 0x3 << 30;
/// `RTC_CNTL_FAST_CLK_RTC_SEL`, 0 for the crystal over 4 and 1 for the 8 MHz oscillator, and
/// `RTC_CNTL_CK8M_DIV_SEL`, that oscillator's divider less one.
const FAST_SEL: u32 = 1 << 29;
const FAST_DIV_SHIFT: u32 = 12;
const SOC_CLK_SEL: u32 = 0x3 << 27;
const CLK_CONF_RESET: u32 = 0x2210;
const WDT_EN: u32 = 1 << 31;
const WDT_EDGE_INT_EN: u32 = 1 << 18;
const WDT_LEVEL_INT_EN: u32 = 1 << 17;
const WDT_FLASHBOOT: u32 = 1 << 10;
const WDT_PAUSE_IN_SLP: u32 = 1 << 7;

const PART: &str = "the RTC controller";

const OPTIONS0_RESET: u32 = 0x1c49_2000;
const SW_SYS_RST: u32 = 1 << 31;
const SW_PROCPU_RST: u32 = 1 << 5;
const SW_APPCPU_RST: u32 = 1 << 4;
/// `RTC_CNTL_PROCPU_STAT_VECTOR_SEL` and `RTC_CNTL_APPCPU_STAT_VECTOR_SEL`, set at reset. The
/// model starts both CPUs at the ROM's vector, which is what they pick.
const STAT_VECTOR_SEL: u32 = 0x3 << 12;

/// Why a CPU last left reset, as the ROM prints it after `rst:`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ResetCause {
    PowerOn = 1,
    /// `RTC_CNTL_SW_SYS_RST`.
    Software = 3,
    /// A wake from a deep sleep.
    DeepSleep = 5,
    /// A stage of timer group 0's watchdog that resets the system.
    Timer0Watchdog = 7,
    /// The same of timer group 1's.
    Timer1Watchdog = 8,
    /// A stage of the RTC watchdog that resets the system.
    RtcWatchdog = 9,
    /// `RTC_CNTL_SW_PROCPU_RST` or `RTC_CNTL_SW_APPCPU_RST`, as `ESP.restart()` uses them.
    SoftwareCpu = 12,
    /// The PRO CPU reset the APP CPU through DPORT.
    AppCpu = 14,
    /// A stage of the RTC watchdog that resets the RTC domain with everything else.
    RtcWatchdogRtc = 16,
}

/// What a store to RTC_CNTL asks of the cores.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Steer {
    pub(crate) system: bool,
    /// The PRO CPU's reset, then the APP CPU's.
    pub(crate) cpu: [bool; 2],
    /// A stall field changed.
    pub(crate) hold: bool,
    /// The chip goes to sleep.
    pub(crate) sleep: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Rtc {
    options0: u32,
    sw_cpu_stall: u32,
    causes: [ResetCause; 2],
    clk_conf: u32,
    /// The reset of the domain, from which its timer counts.
    since: Tick,
    /// The timer's count at the last update, and when it shows.
    latched: (u64, Tick),
    dog: Watchdog,
    wdt_config0: u32,
    unlocked: u32,
    enabled: u32,
    raw: u32,
    brown_out: u32,
    /// `RTC_CNTL_SLP_TIMER0_REG` and `RTC_CNTL_SLP_TIMER1_REG`.
    slp_val: [u32; 2],
    /// `RTC_CNTL_TIMER1_REG`, `RTC_CNTL_TIMER4_REG` and `RTC_CNTL_TIMER5_REG`, the waits.
    waits: [u32; 3],
    /// `RTC_CNTL_WAKEUP_STATE_REG`, with the cause of the last wake.
    wakeup: u32,
    ext_wakeup: u32,
    reject: u32,
    ext1: u32,
    ext1_status: u32,
    /// Bit `k` is level `k` of the brown-out detector, which the supply stands under.
    under: u8,
}

impl Rtc {
    /// The controller after a reset of its domain at `now`.
    pub(crate) fn new(now: Tick) -> Rtc {
        let mut rtc = Rtc {
            options0: OPTIONS0_RESET,
            sw_cpu_stall: 0,
            causes: [ResetCause::PowerOn; 2],
            clk_conf: CLK_CONF_RESET,
            since: now,
            latched: (0, Tick(u64::MAX)),
            dog: Watchdog::new(SLOW, [128_000, 80_000, 0xfff, 0xfff]),
            wdt_config0: 0x4c80,
            unlocked: WDT_KEY,
            enabled: 0,
            raw: 0,
            brown_out: BROWN_OUT_RESET,
            slp_val: [0; 2],
            waits: [0x2814_0403, 0x1020_0a08, 0x1214_8001],
            wakeup: 0x6000,
            ext_wakeup: 0,
            reject: 0,
            ext1: 0,
            ext1_status: 0,
            under: 0,
        };
        let acts = Rtc::acts(rtc.wdt_config0).expect("the reset value");
        rtc.dog.run(now, acts);
        rtc
    }

    /// A reset of the digital core at `now`, which puts the CPU back on the crystal. The
    /// watchdog counts on. A stage of it that has run out took part in the reset, and gives way
    /// to the next.
    pub(crate) fn reset_core(&mut self, now: Tick) {
        self.settle(now);
        self.dog.pass_reset(now);
        self.clk_conf &= !SOC_CLK_SEL;
    }

    pub(crate) fn note_reset(&mut self, id: CoreId, cause: ResetCause) {
        self.causes[id as usize] = cause;
    }

    pub(crate) fn cause(&self, id: CoreId) -> ResetCause {
        self.causes[id as usize]
    }

    pub(crate) fn stalled(&self, id: CoreId) -> bool {
        let (low, high) = match id {
            CoreId::Pro => (2, 26),
            CoreId::App => (0, 20),
        };
        (self.options0 >> low) & 0x3 == 0x2 && (self.sw_cpu_stall >> high) & 0x3f == 0x21
    }

    /// `RTC_CNTL_SOC_CLK_SEL`: 0 the crystal, 1 the PLL, 2 the 8 MHz oscillator, 3 the audio PLL.
    pub(crate) fn cpu_clock(&self) -> u32 {
        (self.clk_conf & SOC_CLK_SEL) >> 27
    }

    /// The rate of `RTC_FAST_CLK`'s source, and its divider.
    pub(crate) fn fast_clock(&self) -> (u64, u64) {
        if self.clk_conf & FAST_SEL == 0 {
            (TICK_HZ / XTAL, 4)
        } else {
            let divider = self.clk_conf >> FAST_DIV_SHIFT & 0x7;
            (FAST_HZ, u64::from(divider) + 1)
        }
    }

    /// Whether the CPU's PLL has its power.
    pub(crate) fn pll_powered(&self) -> bool {
        self.options0 & BBPLL_FORCE_PD == 0
    }

    fn acts(config: u32) -> Result<Option<[Act; 4]>, Refused> {
        let mut acts = [Act::Nothing; 4];
        for (stage, act) in acts.iter_mut().enumerate() {
            *act = match (config >> (28 - 3 * stage)) & 0x7 {
                0 => Act::Nothing,
                1 => Act::Interrupt,
                3 => Act::Reset(ResetCause::RtcWatchdog),
                4 => Act::Reset(ResetCause::RtcWatchdogRtc),
                _ if config & WDT_EN == 0 => Act::Nothing,
                _ => {
                    let what = "a watchdog stage that resets one CPU";
                    return Err(Refused::Setting(PART, what));
                }
            };
        }
        let flashboot = config & WDT_FLASHBOOT != 0;
        if flashboot {
            acts[0] = Act::Reset(ResetCause::RtcWatchdogRtc);
        }
        Ok((config & WDT_EN != 0 || flashboot).then_some(acts))
    }

    pub(crate) fn settle(&mut self, now: Tick) {
        if self.dog.settle(now) {
            self.raw |= WDT_INT;
        }
    }

    /// The brown-out levels the supply stands under, bit `k` for level `k`.
    pub(crate) fn under(&self) -> u8 {
        self.under
    }

    /// The supply stands under the levels of `under` from `now` on.
    pub(crate) fn supply(&mut self, now: Tick, under: u8) {
        self.settle(now);
        self.under = under;
        self.detect();
    }

    /// Whether the detector is on and the supply is under its level.
    fn browned_out(&self) -> bool {
        let level = self.brown_out >> BROWN_OUT_LEVEL_SHIFT & 0x7;
        self.brown_out & BROWN_OUT_ENA != 0 && self.under >> level & 1 != 0
    }

    fn detect(&mut self) {
        if self.browned_out() {
            self.raw |= BROWN_OUT_INT;
        }
    }

    /// The interrupts that hold its line high, `RTC_CNTL_INT_ST_REG`.
    fn status(&self) -> u32 {
        let level = self.wdt_config0 & WDT_LEVEL_INT_EN != 0;
        self.raw & self.enabled & if level { u32::MAX } else { !WDT_INT }
    }

    /// Whether its interrupt line is high.
    pub(crate) fn line(&self) -> bool {
        self.status() != 0
    }

    /// When its line may rise next.
    pub(crate) fn next_event(&self) -> Option<Tick> {
        let waits = self.enabled & WDT_INT != 0;
        self.dog.interrupts_at().filter(|_| waits)
    }

    pub(crate) fn resets_at(&self) -> Option<(Tick, ResetCause)> {
        self.dog.resets_at()
    }

    /// The sources that may wake the chip, or what one of them would take that no model has.
    pub(crate) fn wake_sources(&self) -> Result<u32, Refused> {
        let enabled = self.wakeup >> WAKEUP_ENA_SHIFT & WAKEUP_CAUSE;
        match (OTHER_SOURCES.iter()).find(|&(source, _)| enabled & source != 0) {
            Some(&(_, what)) => Err(Refused::Setting(PART, what)),
            None => Ok(enabled),
        }
    }

    /// Those of [`Rtc::wake_sources`] that are up at `now`, with the pads as `pins` has them.
    pub(crate) fn up(&self, now: Tick, pins: &Pins) -> u32 {
        let enabled = self.wakeup >> WAKEUP_ENA_SHIFT;
        let ext0 = || pins.wakes_ext0(self.ext_wakeup & EXT0_HIGH != 0);
        let up = |source| match source {
            EXT0 => ext0(),
            EXT1 => self.ext1_up(pins) != 0,
            GPIO => pins.wakes_light_sleep(),
            _ => self.alarm().is_none_or(|alarm| alarm <= now),
        };
        let sources = [EXT0, EXT1, GPIO, TIMER].into_iter();
        let sources = sources.filter(|source| enabled & source != 0);
        sources
            .filter(|&source| up(source))
            .fold(0, |bits, source| bits | source)
    }

    fn ext1_up(&self, pins: &Pins) -> u32 {
        pins.wakes_ext1(self.ext1, self.ext_wakeup & EXT1_HIGH != 0)
    }

    /// The pads that wake the chip as `ext1`, a bit for each by the RTC's number of it.
    pub(crate) fn ext1_pads(&self) -> u32 {
        self.ext1
    }

    /// When the timer's count reaches its alarm, unless that is past the end of time.
    fn alarm(&self) -> Option<Tick> {
        let count = u64::from(self.slp_val[1] & 0xffff) << 32 | u64::from(self.slp_val[0]);
        let ticks = count.checked_mul(SLOW)?.checked_add(self.since.0);
        ticks.map(Tick)
    }

    /// Whether `RTC_CNTL_SLP_REJECT_CONF_REG` keeps the chip from a sleep that a pin would end at
    /// once, as a wake by GPIO, and notes that it did.
    pub(crate) fn rejects(&mut self, now: Tick, deep: bool, pins: &Pins) -> Result<bool, Refused> {
        let sleep = if deep { DEEP_REJECT } else { LIGHT_REJECT };
        if self.reject & sleep == 0 {
            return Ok(false);
        }
        if self.reject & SDIO_REJECT != 0 {
            let what = "a sleep that SDIO may reject";
            return Err(Refused::Setting(PART, what));
        }
        let rejects = self.reject & GPIO_REJECT != 0 && self.up(now, pins) & GPIO != 0;
        self.raw |= u32::from(rejects) * REJECT_INT;
        Ok(rejects)
    }

    /// The chip as it falls asleep at `now`.
    pub(crate) fn sleep(&self, now: Tick, deep: bool) -> Sleeping {
        let [timer1, timer4, timer5] = self.waits;
        let field = |word: u32, low: u32, bits: u32| u64::from(word >> low & ((1 << bits) - 1));
        let mut waits = WAKEUP_DELAY;
        if self.options0 & XTL_FORCE_PU == 0 {
            waits += field(timer1, 14, 10);
        }
        if self.clk_conf & CK8M_FORCE_PU == 0 {
            waits += field(timer1, 6, 8);
        }
        if deep {
            waits += field(timer4, 25, 7) + field(timer4, 16, 9);
        }
        let least = field(timer5, 8, 8) * SLOW;
        let timer = self.wakeup >> WAKEUP_ENA_SHIFT & TIMER != 0;
        let alarm = self.alarm().filter(|_| timer);
        Sleeping::new(deep, now, least, alarm, waits)
    }

    /// Notes the pads that are up as `ext1` is, as one wakes the chip.
    pub(crate) fn note_ext1(&mut self, pins: &Pins) {
        self.ext1_status = self.ext1_up(pins);
    }

    /// The chip wakes at `to` for `sources` from the sleep it fell into at `from`.
    pub(crate) fn wake(&mut self, from: Tick, to: Tick, sources: u32) {
        if self.rests_asleep() {
            self.dog.pause(to.0 - from.0);
        }
        self.settle(to);
        self.wakeup = self.wakeup & !WAKEUP_CAUSE | sources;
        self.raw |= WAKEUP_INT;
    }

    /// Whether the watchdog's count stands in a sleep.
    fn rests_asleep(&self) -> bool {
        self.wdt_config0 & WDT_PAUSE_IN_SLP != 0
    }

    /// As [`Rtc::resets_at`], in a sleep.
    pub(crate) fn resets_asleep(&self) -> Option<(Tick, ResetCause)> {
        self.resets_at().filter(|_| !self.rests_asleep())
    }

    pub(crate) fn read(&mut self, now: Tick, offset: u32) -> Option<u32> {
        self.settle(now);
        let (count, shows) = self.latched;
        Some(match offset {
            OPTIONS0 => self.options0,
            TIME_UPDATE => u32::from(shows <= now) * TIME_VALID,
            TIME0 => count as u32,
            TIME1 => (count >> 32) as u32 & 0xffff,
            STATE0 => STATE0_RESET,
            RESET_STATE => STAT_VECTOR_SEL | (self.causes[1] as u32) << 6 | self.causes[0] as u32,
            INT_ENA => self.enabled,
            INT_ST => self.status(),
            INT_RAW => self.raw,
            INT_CLR | WDT_FEED => 0,
            SLP_TIMER0 | SLP_TIMER1 => self.slp_val[(offset - SLP_TIMER0) as usize / 4],
            TIMER1 | TIMER4 | TIMER5 => self.waits[wait(offset)],
            WAKEUP_STATE => self.wakeup,
            EXT_WAKEUP_CONF => self.ext_wakeup,
            SLP_REJECT_CONF => self.reject,
            EXT_WAKEUP1 => self.ext1,
            EXT_WAKEUP1_STATUS => self.ext1_status,
            CLK_CONF => self.clk_conf,
            WDT_CONFIG0 => self.wdt_config0,
            0x90..=0x9c => self.dog.holds[(offset - 0x90) as usize / 4],
            WDT_WPROTECT => self.unlocked,
            SW_CPU_STALL => self.sw_cpu_stall,
            BROWN_OUT => self.brown_out | (u32::from(self.browned_out()) * BROWN_OUT_DET),
            _ => return None,
        })
    }

    pub(crate) fn write(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
    ) -> Option<Result<Steer, Refused>> {
        self.settle(now);
        let refused = |what| Some(Err(Refused::Setting(PART, what)));
        let before = [CoreId::Pro, CoreId::App].map(|id| self.stalled(id));
        let mut steer = Steer::default();
        match offset {
            OPTIONS0 => {
                steer.system = value & SW_SYS_RST != 0;
                steer.cpu = [SW_PROCPU_RST, SW_APPCPU_RST].map(|bit| value & bit != 0);
                self.options0 = value & !(SW_SYS_RST | SW_PROCPU_RST | SW_APPCPU_RST);
            }
            TIME_UPDATE if value & UPDATE != 0 => {
                let edge = Tick((now.0 / SLOW + 1) * SLOW);
                self.latched = ((edge.0 - self.since.0) / SLOW, edge);
            }
            TIME_UPDATE => {}
            STATE0 if value & SLEEP_EN != 0 => steer.sleep = true,
            STATE0 if value & ULP_TIMER_EN != 0 => {
                return Some(Err(Refused::Setting("the ULP coprocessor", "a run")));
            }
            STATE0 if value != STATE0_RESET => {
                return refused("a wake of the ULP coprocessor or the touch pads by its timer");
            }
            STATE0 => {}
            RESET_STATE if value & STAT_VECTOR_SEL != STAT_VECTOR_SEL => {
                return refused("a reset vector in RTC memory");
            }
            RESET_STATE => {}
            INT_ENA if value & !(WDT_INT | BROWN_OUT_INT) != 0 => {
                return refused("an interrupt other than the watchdog's and the brown-out's");
            }
            INT_ENA => self.enabled = value,
            INT_CLR => {
                self.raw &= !value;
                self.detect();
            }
            SLP_TIMER0 | SLP_TIMER1 => self.slp_val[(offset - SLP_TIMER0) as usize / 4] = value,
            TIMER1 | TIMER4 | TIMER5 => self.waits[wait(offset)] = value,
            WAKEUP_STATE => self.wakeup = value & !WAKEUP_CAUSE | self.wakeup & WAKEUP_CAUSE,
            EXT_WAKEUP_CONF => self.ext_wakeup = value,
            SLP_REJECT_CONF => self.reject = value,
            EXT_WAKEUP1 => {
                self.ext1 = value & EXT1_SEL;
                if value & EXT1_STATUS_CLR != 0 {
                    self.ext1_status = 0;
                }
            }
            CLK_CONF if value & SLOW_SEL != 0 => {
                return refused("a slow clock other than the 150 kHz oscillator");
            }
            CLK_CONF => self.clk_conf = value,
            WDT_CONFIG0..=WDT_FEED if self.unlocked != WDT_KEY => {}
            WDT_CONFIG0 if value & WDT_EDGE_INT_EN != 0 => {
                return refused("the watchdog's edge interrupt");
            }
            WDT_CONFIG0 => {
                match Rtc::acts(value) {
                    Ok(acts) => self.dog.run(now, acts),
                    Err(refused) => return Some(Err(refused)),
                }
                self.wdt_config0 = value;
            }
            0x90..=0x9c => self.dog.holds[(offset - 0x90) as usize / 4] = value,
            WDT_FEED => self.dog.feed(now),
            WDT_WPROTECT => self.unlocked = value,
            SW_CPU_STALL => self.sw_cpu_stall = value,
            BROWN_OUT if value & BROWN_OUT_ENA != 0 && value & BROWN_OUT_RST_ENA != 0 => {
                return refused("a reset of the chip by the brown-out detector");
            }
            BROWN_OUT => {
                self.brown_out = value & !BROWN_OUT_DET;
                self.detect();
            }
            _ => return None,
        }
        steer.hold = before != [CoreId::Pro, CoreId::App].map(|id| self.stalled(id));
        Some(Ok(steer))
    }
}

/// The tick the chip in `asleep` runs again, when something wakes it at `at`.
pub(crate) fn runs(asleep: &Sleeping, at: Tick) -> Tick {
    Tick(at.0 + asleep.takes * SLOW)
}

/// The place in [`Rtc::waits`] of the register at `offset`.
fn wait(offset: u32) -> usize {
    match offset {
        TIMER1 => 0,
        TIMER4 => 1,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sleep::Next;

    #[test]
    fn a_cpu_stalls_on_its_own_two_fields() {
        let mut rtc = Rtc::new(Tick(0));
        rtc.write(Tick(0), OPTIONS0, OPTIONS0_RESET | 2 << 2)
            .unwrap()
            .unwrap();
        assert!(!rtc.stalled(CoreId::Pro), "one field alone");
        let steer = rtc
            .write(Tick(0), SW_CPU_STALL, 0x21 << 26)
            .unwrap()
            .unwrap();
        assert!(steer.hold && rtc.stalled(CoreId::Pro));
        assert!(!rtc.stalled(CoreId::App));
        rtc.write(Tick(0), OPTIONS0, OPTIONS0_RESET | 2)
            .unwrap()
            .unwrap();
        rtc.write(Tick(0), SW_CPU_STALL, 0x21 << 20)
            .unwrap()
            .unwrap();
        assert!(rtc.stalled(CoreId::App) && !rtc.stalled(CoreId::Pro));
    }

    #[test]
    fn a_reset_bit_acts_once_and_reads_0() {
        let mut rtc = Rtc::new(Tick(0));
        let steer = rtc.write(Tick(0), OPTIONS0, OPTIONS0_RESET | SW_APPCPU_RST);
        assert_eq!(steer.unwrap().unwrap().cpu, [false, true]);
        assert_eq!(rtc.read(Tick(0), OPTIONS0), Some(OPTIONS0_RESET));
        assert_eq!(rtc.read(Tick(0), RESET_STATE), Some(0x3041), "power-on");
        rtc.note_reset(CoreId::Pro, ResetCause::SoftwareCpu);
        assert_eq!(rtc.read(Tick(0), RESET_STATE), Some(0x304c));
    }

    #[test]
    fn the_timer_shows_at_the_next_edge_of_the_slow_clock() {
        let mut rtc = Rtc::new(Tick(0));
        rtc.write(Tick(10 * SLOW + 1), TIME_UPDATE, UPDATE);
        assert_eq!(rtc.read(Tick(11 * SLOW - 1), TIME_UPDATE), Some(0));
        assert_eq!(rtc.read(Tick(11 * SLOW), TIME_UPDATE), Some(TIME_VALID));
        assert_eq!(rtc.read(Tick(20 * SLOW), TIME0), Some(11));
    }

    /// ESP-IDF's Arduino setting: level 0, the interrupt and no reset.
    #[test]
    fn the_brown_out_detector_interrupts_while_the_supply_is_under_its_level() {
        let on = BROWN_OUT_ENA | 0x3ff << 16;
        let mut rtc = Rtc::new(Tick(0));
        let write = |rtc: &mut Rtc, offset, value| {
            rtc.write(Tick(0), offset, value).unwrap().unwrap();
        };
        write(&mut rtc, INT_ENA, BROWN_OUT_INT);
        rtc.supply(Tick(0), 0xff);
        assert!(!rtc.line(), "off");
        rtc.supply(Tick(0), 0xfe);
        write(&mut rtc, BROWN_OUT, on);
        assert!(!rtc.line(), "over level 0");
        rtc.supply(Tick(0), 0xff);
        assert!(rtc.line());
        assert_eq!(rtc.read(Tick(0), INT_ST), Some(BROWN_OUT_INT));
        assert_eq!(rtc.read(Tick(0), BROWN_OUT), Some(on | BROWN_OUT_DET));
        write(&mut rtc, INT_CLR, BROWN_OUT_INT);
        assert!(rtc.line(), "still under it");
        rtc.supply(Tick(0), 0xfe);
        assert!(rtc.line(), "until a clear");
        write(&mut rtc, INT_CLR, BROWN_OUT_INT);
        assert!(!rtc.line());
        write(&mut rtc, BROWN_OUT, on | 1 << BROWN_OUT_LEVEL_SHIFT);
        assert!(rtc.line(), "under level 1");
        let reset = rtc.write(Tick(0), BROWN_OUT, on | BROWN_OUT_RST_ENA);
        assert!(reset.unwrap().is_err());
    }

    #[test]
    fn the_watchdog_guards_the_boot_and_the_sleep_bit_asks() {
        let mut rtc = Rtc::new(Tick(0));
        let guard = Some((Tick(128_000 * SLOW), ResetCause::RtcWatchdogRtc));
        assert_eq!(rtc.resets_at(), guard);
        let mut write = |offset, value| rtc.write(Tick(0), offset, value).unwrap();
        write(WDT_CONFIG0, 0).unwrap();
        assert!(write(STATE0, STATE0_RESET | SLEEP_EN).unwrap().sleep);
        assert!(write(INT_ENA, 1 << 8).is_err());
        assert!(write(CLK_CONF, CLK_CONF_RESET | 1 << 30).is_err());
        assert!(write(WDT_CONFIG0, WDT_EN | 2 << 28).is_err());
        assert_eq!(rtc.resets_at(), None);
    }

    /// The timer wakes the chip at its count, 7 cycles and the waits of each part that lost its
    /// power later, and the count shows as the cause.
    #[test]
    fn the_timer_ends_a_sleep_at_its_count_and_past_its_waits() {
        let mut rtc = Rtc::new(Tick(0));
        let write = |rtc: &mut Rtc, offset, value| {
            rtc.write(Tick(0), offset, value).unwrap().unwrap();
        };
        write(&mut rtc, SLP_TIMER0, 5000);
        write(&mut rtc, WAKEUP_STATE, TIMER << WAKEUP_ENA_SHIFT);
        write(&mut rtc, TIMER1, 20 << 14 | 3 << 6);
        write(&mut rtc, TIMER4, 2 << 25 | 40 << 16);
        write(&mut rtc, TIMER5, 128 << 8);
        let from = Tick(1000 * SLOW);
        let ends = |rtc: &Rtc, deep| {
            let mut asleep = rtc.sleep(from, deep);
            assert_eq!(asleep.next(), Next::Look(Tick(1128 * SLOW)));
            asleep.look(Tick(1128 * SLOW), 0, runs(&asleep, Tick(1128 * SLOW)));
            assert_eq!(asleep.next(), Next::Look(Tick(5000 * SLOW)));
            assert_eq!(rtc.up(Tick(5000 * SLOW - 1), &Pins::new()), 0);
            let up = rtc.up(Tick(5000 * SLOW), &Pins::new());
            asleep.look(Tick(5000 * SLOW), up, runs(&asleep, Tick(5000 * SLOW)));
            asleep.next()
        };
        let forced = rtc.options0 & XTL_FORCE_PU != 0;
        let crystal = if forced { 0 } else { 20 };
        let light = Next::Wake(Tick((5000 + 7 + 3 + crystal) * SLOW), TIMER);
        let deep = Next::Wake(Tick((5000 + 7 + 3 + crystal + 42) * SLOW), TIMER);
        assert_eq!([ends(&rtc, false), ends(&rtc, true)], [light, deep]);
        rtc.wake(from, Tick(5052 * SLOW), TIMER);
        assert_eq!(
            rtc.read(Tick(5052 * SLOW), WAKEUP_STATE).unwrap() & WAKEUP_CAUSE,
            TIMER
        );
        assert_eq!(rtc.read(Tick(5052 * SLOW), INT_RAW), Some(WAKEUP_INT));
    }

    #[test]
    fn a_wake_source_no_model_has_is_refused_by_name() {
        for (source, what) in OTHER_SOURCES {
            let mut rtc = Rtc::new(Tick(0));
            rtc.write(Tick(0), WAKEUP_STATE, source << WAKEUP_ENA_SHIFT);
            assert!(rtc.wake_sources().unwrap_err().to_string().contains(what));
        }
    }

    #[test]
    fn a_pin_already_up_rejects_a_light_sleep_and_the_watchdog_may_rest() {
        let mut rtc = Rtc::new(Tick(0));
        let mut pins = Pins::new();
        // `GPIO_PIN3_REG` on GPIO3, whose pull-up has it high.
        pins.write(0x88 + 12, 1 << 10 | 5 << 7, 4).unwrap().unwrap();
        rtc.write(Tick(0), WAKEUP_STATE, GPIO << WAKEUP_ENA_SHIFT);
        assert!(!rtc.rejects(Tick(0), false, &pins).unwrap(), "off");
        rtc.write(Tick(0), SLP_REJECT_CONF, LIGHT_REJECT | GPIO_REJECT);
        assert!(!rtc.rejects(Tick(0), true, &pins).unwrap(), "a deep one");
        assert!(rtc.rejects(Tick(0), false, &pins).unwrap());
        assert_eq!(rtc.read(Tick(0), INT_RAW), Some(REJECT_INT));

        let (reset, _) = rtc.resets_at().unwrap();
        assert_eq!(rtc.resets_asleep().is_some(), !rtc.rests_asleep());
        rtc.wdt_config0 |= WDT_PAUSE_IN_SLP;
        assert_eq!(rtc.resets_asleep(), None);
        rtc.wake(Tick(0), Tick(500 * SLOW), GPIO);
        assert_eq!(rtc.resets_at().unwrap().0, Tick(reset.0 + 500 * SLOW));
    }
}
