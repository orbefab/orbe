//! RTC main timer and the sleep state machine in `RTC_CNTL` (`0x6000_8000`).
//!
//! The 48-bit RTC main timer counts `RC_SLOW_CLK` continuously at [`SLOW_HZ`] (136 kHz nominal,
//! ESP32-S3 TRM v1.8 §7.2.4.3 and IDF v5.5.5 `components/soc/esp32s3/include/soc/clk_tree_defs.h`,
//! `SOC_CLK_RC_SLOW_FREQ_APPROX`), both while the digital core runs and while it is in light
//! sleep. Writing `RTC_CNTL_TIME_UPDATE` (bit 31 of `RTC_CNTL_TIME_UPDATE_REG`) latches the
//! current 48-bit count into `RTC_CNTL_TIME_LOW0_REG` and `RTC_CNTL_TIME_HIGH0_REG`.
//!
//! Writing `RTC_CNTL_SLEEP_EN` (bit 31 of `RTC_CNTL_STATE0_REG`) puts the chip to sleep on
//! `RC_SLOW_CLK`. `RTC_CNTL_DG_WRAP_PD_EN` makes it a deep one, in which the digital core loses its
//! power. The timer, `ext0` and `ext1` wake both modes, and GPIO level wakeup (`GPIO_PINn` /
//! `RTC_GPIO_PINn`) and Wi-Fi TBTT wakeup (`RTC_WIFI_TRIG_EN`) wake light sleep (ESP32-S3 TRM v1.8
//! Table 10.4-3, p. 580). A light sleep that powers part of the chip down, other slow clocks and
//! other wakeup sources end the run loudly with `chip.unsupported_setting`.
//!
//! Hardware wakeup timing follows ESP32-S3 TRM v1.8 §10.4 and IDF v5.5.5
//! `components/esp_hw_support/port/esp32s3/rtc_sleep.c`,
//! `components/esp_hw_support/port/esp32s3/include/soc/rtc.h` and
//! `components/esp_hw_support/sleep_modes.c`:
//! - Minimum sleep duration is `RTC_CNTL_MIN_SLP_VAL` slow-clock cycles (`RTC_CNTL_TIMER5_REG[15:8]`).
//! - When `RTC_CNTL_LIGHT_SLP_REJECT_EN` and timer reject (`RTC_TIMER_TRIG_EN` in
//!   `RTC_CNTL_SLEEP_REJECT_ENA`) are set and the alarm is already due or falls within the
//!   6-cycle sleep-entry preparation window (`RTC_MODULE_SLEEP_PREPARE_CYCLES`), hardware rejects
//!   sleep immediately, setting `RTC_CNTL_SLP_REJECT_INT_RAW` and `RTC_CNTL_SLP_REJECT_CAUSE_REG`.
//! - Otherwise the chip wakes after the alarm fires plus `RTC_CNTL_XTL_BUF_WAIT` (when
//!   `RTC_CNTL_XTL_FORCE_PU` is clear), `RTC_CNTL_CK8M_WAIT` (when `RTC_CNTL_CK8M_FORCE_PU` is
//!   clear) and `RTC_CNTL_WAKEUP_DELAY_CYCLES` (4 slow-clock cycles). A deep sleep adds
//!   `RTC_CNTL_DG_WRAP_POWERUP_TIMER` and `RTC_CNTL_DG_WRAP_WAIT_TIMER`, which power the digital
//!   core up. The boot ROM and the bootloader take no time after it.
//!
//! Register offsets and bitfields come from IDF v5.5.5
//! `components/soc/esp32s3/register/soc/rtc_cntl_reg.h`.

use super::Refused;
use super::clock::{TICK_HZ, Tick};
use super::gpio::Gpio;
use super::sar;
use crate::sleep::{EXT0, EXT1, GPIO, Sleeping, TIMER};

/// `RC_SLOW_CLK` nominal rate in Hz (`SOC_CLK_RC_SLOW_FREQ_APPROX`).
pub(crate) const SLOW_HZ: u64 = 136_000;

const MASK48: u64 = (1 << 48) - 1;
const HALF48: u64 = 1 << 47;

/// Register offsets inside `RTC_CNTL` (`0x6000_8000`).
pub(crate) const SLP_TIMER0: u32 = 0x04;
pub(crate) const SLP_TIMER1: u32 = 0x08;
pub(crate) const TIME_UPDATE: u32 = 0x0c;
pub(crate) const TIME_LOW0: u32 = 0x10;
pub(crate) const TIME_HIGH0: u32 = 0x14;
pub(crate) const STATE0: u32 = 0x18;
pub(crate) const TIMER1: u32 = 0x1c;
pub(crate) const TIMER4: u32 = 0x28;
pub(crate) const TIMER5: u32 = 0x2c;
pub(crate) const WAKEUP_STATE: u32 = 0x3c;
pub(crate) const INT_ENA: u32 = 0x40;
pub(crate) const INT_RAW: u32 = 0x44;
pub(crate) const INT_ST: u32 = 0x48;
pub(crate) const INT_CLR: u32 = 0x4c;
pub(crate) const EXT_WAKEUP_CONF: u32 = 0x64;
pub(crate) const SLP_REJECT_CONF: u32 = 0x68;
pub(crate) const CLK_CONF: u32 = 0x74;
pub(crate) const SDIO_CONF: u32 = 0x7c;
pub(crate) const PWC: u32 = 0x88;
pub(crate) const DIG_PWC: u32 = 0x90;
pub(crate) const EXT_WAKEUP1: u32 = 0xe0;
pub(crate) const EXT_WAKEUP1_STATUS: u32 = 0xe4;
pub(crate) const BROWN_OUT: u32 = 0xe8;
pub(crate) const SLP_REJECT_CAUSE: u32 = 0x128;
pub(crate) const SLP_WAKEUP_CAUSE: u32 = 0x130;
pub(crate) const INT_ENA_W1TS: u32 = 0x138;
pub(crate) const INT_ENA_W1TC: u32 = 0x13c;

/// `RTC_CNTL_MAIN_TIMER_ALARM_EN` (bit 16 of `RTC_CNTL_SLP_TIMER1_REG`, WO).
const MAIN_TIMER_ALARM_EN: u32 = 1 << 16;
/// `RTC_CNTL_TIME_UPDATE` (bit 31 of `RTC_CNTL_TIME_UPDATE_REG`, WO).
const TIME_UPDATE_BIT: u32 = 1 << 31;
/// Writable configuration bits of `RTC_CNTL_TIME_UPDATE_REG` (bits 27..=29).
const TIME_UPDATE_CONF: u32 = (1 << 29) | (1 << 28) | (1 << 27);

/// `RTC_CNTL_STATE0_REG` fields.
const SLEEP_EN: u32 = 1 << 31;
const SLP_REJECT_CAUSE_CLR: u32 = 1 << 1;
const SW_CPU_INT: u32 = 1 << 0;
const STATE0_KEEP: u32 = (1 << 30) | (1 << 29) | (1 << 28) | (1 << 22);

/// `RTC_CNTL_TIMER1_REG` reset value (TRM v1.8 Register 10.7: PLL=40, XTL=80, CK8M=16, STALL=1, EN=1).
const TIMER1_RESET: u32 = (40 << 24) | (80 << 14) | (0x10 << 6) | (1 << 1) | 1;
/// `RTC_CNTL_TIMER5_REG` reset value (TRM v1.8 Register 10.11: `MIN_SLP_VAL = 0x80`).
const TIMER5_RESET: u32 = 0x80 << 8;

/// `RTC_CNTL_WAKEUP_STATE_REG`: `WAKEUP_ENA` bits `[31:15]`.
const WAKEUP_ENA_SHIFT: u32 = 15;
const WAKEUP_ENA_MASK: u32 = 0x1_ffff;
/// `RTC_WIFI_TRIG_EN` (bit 5 of `WAKEUP_ENA`, ESP32-S3 TRM v1.8 Table 10.4-3, p. 580).
const WIFI: u32 = 1 << 5;
/// The wakeup sources the model does not run, IDF `soc/esp32s3/include/soc/rtc.h`.
const OTHER_SOURCES: [(u32, &str); 7] = [
    (1 << 6 | 1 << 7, "wakeup_uart"),
    (1 << 8, "wakeup_touch"),
    (1 << 9 | 1 << 11 | 1 << 13, "wakeup_ulp"),
    (1 << 10, "wakeup_bluetooth"),
    (1 << 12, "wakeup_crystal_32k"),
    (1 << 14, "wakeup_usb"),
    (1 << 4 | 1 << 15 | 1 << 16, "wakeup_source"),
];

/// `RTC_CNTL_EXT_WAKEUP1_LV` and `RTC_CNTL_EXT_WAKEUP0_LV`.
const EXT1_HIGH: u32 = 1 << 31;
const EXT0_HIGH: u32 = 1 << 30;
/// `RTC_CNTL_EXT_WAKEUP1_STATUS_CLR` and `RTC_CNTL_EXT_WAKEUP1_SEL`.
const EXT1_STATUS_CLR: u32 = 1 << 22;
const EXT1_SEL: u32 = 0x3f_ffff;

/// `RTC_CNTL_SLP_REJECT_CONF_REG` fields.
const DEEP_SLP_REJECT_EN: u32 = 1 << 31;
const LIGHT_SLP_REJECT_EN: u32 = 1 << 30;
const SLEEP_REJECT_ENA_SHIFT: u32 = 12;
const SLEEP_REJECT_ENA_MASK: u32 = 0x3_ffff;

/// `RTC_CNTL_INT_*_REG` bits.
const INT_SLP_WAKEUP: u32 = 1 << 0;
const INT_SLP_REJECT: u32 = 1 << 1;
const INT_BROWN_OUT: u32 = 1 << 9;
const INT_MAIN_TIMER: u32 = 1 << 10;
/// `INT_ENA` bits the model runs. IDF enables this one at start-up.
const INT_ENA_ALLOWED: u32 = INT_BROWN_OUT;

/// `RTC_CNTL_BROWN_OUT_REG`'s `DET`, whether the supply is too low, `ENA` and `RST_ENA`, and its
/// reset value.
const BROWN_OUT_DET: u32 = 1 << 31;
const BROWN_OUT_ENA: u32 = 1 << 30;
const BROWN_OUT_RST_ENA: u32 = 1 << 26;
const BROWN_OUT_RESET: u32 = 0x43ff_0010;

/// `RTC_CNTL_OPTIONS0_REG`: `RTC_CNTL_XTL_FORCE_PU` (bit 13).
const XTL_FORCE_PU: u32 = 1 << 13;
/// `RTC_CNTL_CLK_CONF_REG` fields the sleep model runs or validates:
/// `ANA_CLK_RTC_SEL` (`[31:30]`), `XTAL_GLOBAL_FORCE_NOGATING` (bit 28), `CK8M_FORCE_PU` (bit 26).
const ANA_CLK_RTC_SEL_SHIFT: u32 = 30;
const XTAL_GLOBAL_FORCE_NOGATING: u32 = 1 << 28;
const CK8M_FORCE_PU: u32 = 1 << 26;
pub(crate) const CLK_CONF_RUN: u32 =
    (3 << ANA_CLK_RTC_SEL_SHIFT) | XTAL_GLOBAL_FORCE_NOGATING | CK8M_FORCE_PU;

/// `RTC_CNTL_SDIO_CONF_REG` fields.
const SDIO_FORCE: u32 = 1 << 22;
const SDIO_PD_EN: u32 = 1 << 21;

/// `RTC_CNTL_PWC_REG` power-down fields.
const RTC_PERI_PD_EN: u32 = 1 << 20;
const RTC_PERI_FORCE_PU: u32 = 1 << 19;
const SLOWMEM_FORCE_LPD: u32 = 1 << 10;
const FASTMEM_FORCE_LPD: u32 = 1 << 7;

/// `RTC_CNTL_DIG_PWC_REG` power-down fields.
const DG_WRAP_PD_EN: u32 = 1 << 31;
const WIFI_PD_EN: u32 = 1 << 30;
const CPU_TOP_PD_EN: u32 = 1 << 29;
const DG_PERI_PD_EN: u32 = 1 << 28;

/// The bits of [`SleepConfig`]'s registers that set up a sleep, which ESP-IDF writes before one and a
/// wake stub counts on for the next.
pub(crate) const SETUP: [(u32, u32); 6] = [
    (super::soc::OPTIONS0, XTL_FORCE_PU),
    (TIMER4, u32::MAX),
    (CLK_CONF, CK8M_FORCE_PU),
    (SDIO_CONF, SDIO_FORCE | SDIO_PD_EN),
    (
        PWC,
        RTC_PERI_PD_EN | RTC_PERI_FORCE_PU | SLOWMEM_FORCE_LPD | FASTMEM_FORCE_LPD,
    ),
    (
        DIG_PWC,
        DG_WRAP_PD_EN | WIFI_PD_EN | CPU_TOP_PD_EN | DG_PERI_PD_EN,
    ),
];

/// Slow-clock cycles spent in the sleep-entry state machine (`RTC_MODULE_SLEEP_PREPARE_CYCLES`,
/// IDF v5.5.5 `sleep_modes.c:246,1550-1554`).
const SLEEP_PREPARE_CYCLES: u64 = 6;
/// Extra slow-clock cycles in the wakeup state machine (`RTC_CNTL_WAKEUP_DELAY_CYCLES`,
/// IDF v5.5.5 `soc/esp32s3/include/soc/rtc.h:106`).
const WAKEUP_DELAY_CYCLES: u64 = 4;

/// What a write to an `RtcSleep` register did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Write {
    /// The register does not belong to `RtcSleep`.
    Unkept,
    /// Stored and handled locally.
    Kept,
    /// The store set `RTC_CNTL_SLEEP_EN`; the caller must validate peripherals and enter or reject.
    SleepRequested,
}

/// Snapshot of the `RTC_CNTL` configuration registers read when entering sleep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SleepConfig {
    pub(crate) options0: u32,
    pub(crate) clk_conf: u32,
    pub(crate) sdio_conf: u32,
    pub(crate) pwc: u32,
    pub(crate) dig_pwc: u32,
    pub(crate) timer4: u32,
}

impl SleepConfig {
    /// Whether the RTC's side of the pads keeps its power in a sleep.
    pub(crate) fn rtc_pads_powered(&self) -> bool {
        self.pwc & RTC_PERI_PD_EN == 0 || self.pwc & RTC_PERI_FORCE_PU != 0
    }
}

/// Result of a validated `RTC_CNTL_SLEEP_EN` store.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Outcome {
    /// Hardware enters the sleep.
    Enter(Sleeping),
    /// Hardware rejected sleep immediately (`SLP_REJECT_INT_RAW` and `SLP_REJECT_CAUSE` set).
    Rejected,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RtcSleep {
    /// 48-bit RTC slow-clock count at `Tick(0)`, and how far into its next cycle it stands there,
    /// in `TICK_HZ`ths of a cycle.
    base: u64,
    phase: u64,
    /// Last latched 48-bit count (`TIME_LOW0` / `TIME_HIGH0`).
    latched: u64,
    time_update: u32,
    /// 48-bit alarm target (`SLP_TIMER0` / `SLP_TIMER1`).
    slp_timer: u64,
    alarm_en: bool,
    state0: u32,
    timer1: u32,
    timer5: u32,
    wakeup_state: u32,
    ext_wakeup_conf: u32,
    ext_wakeup1: u32,
    ext1_status: u32,
    slp_reject_conf: u32,
    int_ena: u32,
    int_raw: u32,
    reject_cause: u32,
    wakeup_cause: u32,
    brown_out: u32,
    /// The supply is at or under [`super::BROWN_OUT_V`].
    under: bool,
}

impl RtcSleep {
    pub(crate) fn new() -> RtcSleep {
        RtcSleep {
            base: 0,
            phase: 0,
            latched: 0,
            time_update: 0,
            slp_timer: 0,
            alarm_en: false,
            state0: 0,
            timer1: TIMER1_RESET,
            timer5: TIMER5_RESET,
            wakeup_state: 0,
            ext_wakeup_conf: 0,
            ext_wakeup1: 0,
            ext1_status: 0,
            slp_reject_conf: 0,
            int_ena: 0,
            int_raw: 0,
            reject_cause: 0,
            wakeup_cause: 0,
            brown_out: BROWN_OUT_RESET,
            under: false,
        }
    }

    /// Whole `RC_SLOW_CLK` cycles elapsed from `Tick(0)` to `now`.
    fn elapsed_slow(&self, now: Tick) -> u64 {
        (self.parts(now) / u128::from(TICK_HZ)) as u64
    }

    fn parts(&self, now: Tick) -> u128 {
        u128::from(now.0) * u128::from(SLOW_HZ) + u128::from(self.phase)
    }

    /// Counts on with `Tick(0)` at `now`.
    pub(crate) fn rebase(&mut self, now: Tick) {
        let phase = self.parts(now) % u128::from(TICK_HZ);
        self.base = self.count(now);
        self.phase = phase as u64;
    }

    /// The first tick at or after `slow_cycles` whole `RC_SLOW_CLK` cycles from `Tick(0)`.
    fn tick_of_slow(&self, slow_cycles: u64) -> Tick {
        let parts = u128::from(slow_cycles) * u128::from(TICK_HZ);
        let parts = parts.saturating_sub(u128::from(self.phase));
        let ticks = parts.div_ceil(u128::from(SLOW_HZ));
        Tick(u64::try_from(ticks).expect("wake tick fits in u64"))
    }

    /// The 48-bit RTC main timer count at `now`.
    pub(crate) fn count(&self, now: Tick) -> u64 {
        self.base.wrapping_add(self.elapsed_slow(now)) & MASK48
    }

    /// Restores a boot-captured register word if this block owns `offset`.
    pub(crate) fn restore(&mut self, offset: u32, value: u32) -> bool {
        match offset {
            SLP_TIMER0 => self.slp_timer = (self.slp_timer & !0xffff_ffff) | u64::from(value),
            SLP_TIMER1 => {
                self.slp_timer = (self.slp_timer & 0xffff_ffff) | (u64::from(value & 0xffff) << 32);
                self.alarm_en = value & MAIN_TIMER_ALARM_EN != 0;
            }
            TIME_UPDATE => self.time_update = value & TIME_UPDATE_CONF,
            TIME_LOW0 => {
                self.base = (self.base & !0xffff_ffff) | u64::from(value);
                self.latched = self.base;
            }
            TIME_HIGH0 => {
                self.base = (self.base & 0xffff_ffff) | (u64::from(value & 0xffff) << 32);
                self.latched = self.base;
            }
            STATE0 => self.state0 = value & STATE0_KEEP,
            TIMER1 => self.timer1 = value,
            TIMER5 => self.timer5 = value,
            WAKEUP_STATE => self.wakeup_state = value,
            INT_ENA => self.int_ena = value,
            INT_RAW => self.int_raw = value,
            INT_ST | INT_CLR | INT_ENA_W1TS | INT_ENA_W1TC => {}
            EXT_WAKEUP_CONF => self.ext_wakeup_conf = value,
            EXT_WAKEUP1 => self.ext_wakeup1 = value & EXT1_SEL,
            EXT_WAKEUP1_STATUS => self.ext1_status = value & EXT1_SEL,
            SLP_REJECT_CONF => self.slp_reject_conf = value,
            SLP_REJECT_CAUSE => self.reject_cause = value & 0x3_ffff,
            SLP_WAKEUP_CAUSE => self.wakeup_cause = value & 0x1_ffff,
            BROWN_OUT => self.brown_out = value & !BROWN_OUT_DET,
            _ => return false,
        }
        true
    }

    /// Reads a register owned by `RtcSleep` at `offset` in `RTC_CNTL`.
    pub(crate) fn read(&self, offset: u32) -> Option<u32> {
        Some(match offset {
            SLP_TIMER0 => self.slp_timer as u32,
            SLP_TIMER1 => ((self.slp_timer >> 32) as u32) & 0xffff,
            TIME_UPDATE => self.time_update,
            TIME_LOW0 => self.latched as u32,
            TIME_HIGH0 => ((self.latched >> 32) as u32) & 0xffff,
            STATE0 => self.state0,
            TIMER1 => self.timer1,
            TIMER5 => self.timer5,
            WAKEUP_STATE => self.wakeup_state,
            INT_ENA => self.int_ena,
            INT_RAW => self.int_raw,
            INT_ST => self.int_raw & self.int_ena,
            INT_CLR | INT_ENA_W1TS | INT_ENA_W1TC => 0,
            EXT_WAKEUP_CONF => self.ext_wakeup_conf,
            EXT_WAKEUP1 => self.ext_wakeup1,
            EXT_WAKEUP1_STATUS => self.ext1_status,
            SLP_REJECT_CONF => self.slp_reject_conf,
            SLP_REJECT_CAUSE => self.reject_cause,
            SLP_WAKEUP_CAUSE => self.wakeup_cause,
            BROWN_OUT => self.brown_out | (u32::from(self.browned_out()) * BROWN_OUT_DET),
            _ => return None,
        })
    }

    fn check_int_ena(value: u32) -> Result<(), Refused> {
        if value & sar::INT_BITS != 0 {
            return Err(Refused::Interrupt("SENS"));
        }
        if value & !INT_ENA_ALLOWED != 0 {
            return Err(Refused::Interrupt("RTC_CNTL"));
        }
        Ok(())
    }

    /// Writes a register owned by `RtcSleep` at `offset` in `RTC_CNTL`.
    pub(crate) fn write(&mut self, now: Tick, offset: u32, value: u32) -> Result<Write, Refused> {
        match offset {
            SLP_TIMER0 => {
                self.slp_timer = (self.slp_timer & !0xffff_ffff) | u64::from(value);
            }
            SLP_TIMER1 => {
                self.slp_timer = (self.slp_timer & 0xffff_ffff) | (u64::from(value & 0xffff) << 32);
                if value & MAIN_TIMER_ALARM_EN != 0 {
                    self.alarm_en = true;
                }
            }
            TIME_UPDATE => {
                self.time_update = value & TIME_UPDATE_CONF;
                if value & TIME_UPDATE_BIT != 0 {
                    self.latched = self.count(now);
                }
            }
            TIME_LOW0 | TIME_HIGH0 | INT_RAW | INT_ST | SLP_REJECT_CAUSE | SLP_WAKEUP_CAUSE
            | EXT_WAKEUP1_STATUS => {}
            EXT_WAKEUP_CONF => self.ext_wakeup_conf = value,
            EXT_WAKEUP1 => {
                self.ext_wakeup1 = value & EXT1_SEL;
                if value & EXT1_STATUS_CLR != 0 {
                    self.ext1_status = 0;
                }
            }
            STATE0 => {
                if value & SW_CPU_INT != 0 {
                    return Err(Refused::Register("RTC_CNTL", "sw_cpu_int"));
                }
                if value & SLP_REJECT_CAUSE_CLR != 0 {
                    self.reject_cause = 0;
                }
                self.state0 = value & STATE0_KEEP;
                if value & SLEEP_EN != 0 {
                    return Ok(Write::SleepRequested);
                }
            }
            TIMER1 => self.timer1 = value,
            TIMER5 => self.timer5 = value,
            WAKEUP_STATE => self.wakeup_state = value,
            INT_ENA => {
                Self::check_int_ena(value)?;
                self.int_ena = value;
            }
            INT_ENA_W1TS => {
                let next = self.int_ena | value;
                Self::check_int_ena(next)?;
                self.int_ena = next;
            }
            INT_ENA_W1TC => {
                self.int_ena &= !value;
            }
            INT_CLR => {
                self.int_raw &= !value;
                self.detect();
            }
            BROWN_OUT => {
                self.brown_out = value & !BROWN_OUT_DET;
                self.detect();
            }
            SLP_REJECT_CONF => self.slp_reject_conf = value,
            _ => return Ok(Write::Unkept),
        }
        Ok(Write::Kept)
    }

    /// The supply stands at or under the brown-out level, or over it.
    pub(crate) fn supply(&mut self, under: bool) {
        self.under = under;
        self.detect();
    }

    /// Whether the brown-out detector is on and finds the supply too low.
    fn browned_out(&self) -> bool {
        self.under && self.brown_out & BROWN_OUT_ENA != 0
    }

    /// A clear of the detector's interrupt does not outlast a supply that stays low.
    fn detect(&mut self) {
        if self.browned_out() {
            self.int_raw |= INT_BROWN_OUT;
        }
    }

    /// Whether the detector resets the chip by itself, with no interrupt.
    pub(crate) fn brown_out_resets(&self) -> bool {
        self.brown_out & BROWN_OUT_ENA != 0 && self.brown_out & BROWN_OUT_RST_ENA != 0
    }

    /// `RTC_CNTL`'s interrupt line.
    pub(crate) fn line(&self) -> bool {
        self.int_raw & self.int_ena & INT_ENA_ALLOWED != 0
    }

    /// The bootloader turns the interrupts off and clears them.
    pub(crate) fn clear_interrupts(&mut self) {
        (self.int_ena, self.int_raw) = (0, 0);
        self.detect();
    }

    /// The wakeup sources the program enabled.
    pub(crate) fn sources(&self) -> u32 {
        (self.wakeup_state >> WAKEUP_ENA_SHIFT) & WAKEUP_ENA_MASK
    }

    /// The RTC pads that `ext1` watches, one bit each, while it is enabled.
    pub(crate) fn ext1_pads(&self) -> u32 {
        if self.sources() & EXT1 != 0 {
            self.ext_wakeup1
        } else {
            0
        }
    }

    /// The enabled sources that are up at `now`.
    fn up(&self, now: Tick, gpio: &Gpio, wifi_wake: Option<Tick>) -> u32 {
        let timer = self.alarm_en && !(1..HALF48).contains(&self.until_alarm(now));
        let ext0 = gpio.wakes_ext0(self.ext_wakeup_conf & EXT0_HIGH != 0);
        let wifi = wifi_wake.is_some_and(|at| at <= now);
        let up = [
            (TIMER, timer),
            (EXT0, ext0),
            (EXT1, self.ext1_up(gpio) != 0),
            (GPIO, gpio.wakes_light_sleep()),
            (WIFI, wifi),
        ];
        let up = up.iter().filter(|(_, up)| *up);
        up.fold(0, |bits, (source, _)| bits | source) & self.sources()
    }

    fn ext1_up(&self, gpio: &Gpio) -> u32 {
        gpio.wakes_ext1(self.ext1_pads(), self.ext_wakeup_conf & EXT1_HIGH != 0)
    }

    /// The sources that are up at `now`, in a sleep. The pads that `ext1` finds stay in its status.
    pub(crate) fn wakes(&mut self, now: Tick, gpio: &Gpio, wifi_wake: Option<Tick>) -> u32 {
        let up = self.up(now, gpio, wifi_wake);
        if up & EXT1 != 0 {
            self.ext1_status = self.ext1_up(gpio);
        }
        up
    }

    /// The slow-clock cycles from `now` to the alarm, modulo 2^48, so a past alarm is far ahead.
    fn until_alarm(&self, now: Tick) -> u64 {
        self.slp_timer.wrapping_sub(self.count(now)) & MASK48
    }

    /// Validates a sleep request at `now` against the current `RTC_CNTL` configuration and returns
    /// whether the chip falls asleep or rejects that immediately. Unmodeled sleep modes,
    /// power-down domains, slow clocks or wakeup sources return their refusal setting name.
    pub(crate) fn start_sleep(
        &mut self,
        now: Tick,
        cfg: SleepConfig,
        gpio: &Gpio,
        wifi_wake: Option<Tick>,
    ) -> Result<Outcome, &'static str> {
        let deep = cfg.dig_pwc & DG_WRAP_PD_EN != 0;
        // What a deep sleep turns off anyway.
        let light = [
            (cfg.dig_pwc & WIFI_PD_EN != 0, "modem_pd"),
            (cfg.dig_pwc & CPU_TOP_PD_EN != 0, "cpu_pd"),
            (cfg.dig_pwc & DG_PERI_PD_EN != 0, "dig_peri_pd"),
            (cfg.pwc & RTC_PERI_PD_EN != 0, "rtc_peri_pd"),
            (
                cfg.sdio_conf & SDIO_PD_EN != 0 && cfg.sdio_conf & SDIO_FORCE == 0,
                "vddsdio_pd",
            ),
        ];
        let sources = self.sources();
        let always = [
            (
                cfg.pwc & (SLOWMEM_FORCE_LPD | FASTMEM_FORCE_LPD) != 0,
                "rtc_mem_pd",
            ),
            (
                (cfg.clk_conf >> ANA_CLK_RTC_SEL_SHIFT) & 3 != 0,
                "slow_clock",
            ),
            (sources & TIMER != 0 && !self.alarm_en, "timer_not_armed"),
            (
                sources & EXT0 != 0 && !cfg.rtc_pads_powered(),
                "ext0_unpowered",
            ),
            // ESP-IDF only supports GPIO wakeup (`RTC_GPIO_TRIG_EN`) in light sleep on ESP32-S3.
            (deep && sources & GPIO != 0, "wakeup_gpio"),
            // Wi-Fi wakeup (`RTC_WIFI_TRIG_EN`) is light-sleep only (TRM v1.8 Table 10.4-3, p. 580).
            (deep && sources & WIFI != 0, "wakeup_wifi"),
        ];
        let others = OTHER_SOURCES.map(|(bits, name)| (sources & bits != 0, name));
        let refused = light.into_iter().filter(|_| !deep);
        let refused = refused.chain(always).chain(others).find(|&(is, _)| is);
        if let Some((_, setting)) = refused {
            return Err(setting);
        }

        let delta = self.until_alarm(now);
        let past = !(1..HALF48).contains(&delta);
        let mut up = self.up(now, gpio, wifi_wake);
        if past || delta <= SLEEP_PREPARE_CYCLES {
            up |= sources & TIMER;
        }
        let reject = if deep {
            DEEP_SLP_REJECT_EN
        } else {
            LIGHT_SLP_REJECT_EN
        };
        let up = up & (self.slp_reject_conf >> SLEEP_REJECT_ENA_SHIFT) & SLEEP_REJECT_ENA_MASK;
        if self.slp_reject_conf & reject != 0 && up != 0 {
            self.int_raw |= INT_SLP_REJECT;
            self.reject_cause = up;
            self.pass_alarm(up);
            return Ok(Outcome::Rejected);
        }

        let mut waits = WAKEUP_DELAY_CYCLES;
        if cfg.options0 & XTL_FORCE_PU == 0 {
            waits += u64::from((self.timer1 >> 14) & 0x3ff);
        }
        if cfg.clk_conf & CK8M_FORCE_PU == 0 {
            waits += u64::from((self.timer1 >> 6) & 0xff);
        }
        if deep {
            waits += u64::from(cfg.timer4 >> 25) + u64::from((cfg.timer4 >> 16) & 0x1ff);
        }
        Ok(Outcome::Enter(self.asleep(now, deep, waits, wifi_wake)))
    }

    /// The chip as it falls asleep at `now`, to run again `waits` slow-clock cycles after what
    /// wakes it.
    pub(crate) fn asleep(
        &self,
        now: Tick,
        deep: bool,
        waits: u64,
        wifi_wake: Option<Tick>,
    ) -> Sleeping {
        let least = u64::from((self.timer5 >> 8) & 0xff);
        let least = self.tick_of_slow(self.elapsed_slow(now) + least);
        let timer = match self.until_alarm(now) {
            _ if self.sources() & TIMER == 0 => None,
            cycles @ 1..HALF48 => Some(self.tick_of_slow(self.elapsed_slow(now) + cycles)),
            _ => Some(now),
        };
        let wifi = wifi_wake.filter(|_| !deep && self.sources() & WIFI != 0);
        let alarm = [timer, wifi].into_iter().flatten().min();
        let least = least.0.saturating_sub(now.0).max(1);
        Sleeping::new(deep, now, least, alarm, waits)
    }

    /// The tick the chip in `asleep` runs again, when something wakes it at `at`.
    pub(crate) fn runs(&self, asleep: &Sleeping, at: Tick) -> Tick {
        self.tick_of_slow(self.elapsed_slow(at) + asleep.takes)
    }

    /// Updates interrupt raw bits and wakeup cause when the chip wakes for `sources`. The
    /// bootloader turns the interrupts off and clears them after a `deep` sleep.
    pub(crate) fn finish_wake(&mut self, sources: u32, deep: bool) {
        self.wakeup_cause = sources & WAKEUP_ENA_MASK;
        self.int_raw |= INT_SLP_WAKEUP;
        self.pass_alarm(sources);
        if deep {
            self.clear_interrupts();
        }
    }

    /// The alarm went off where `sources` have the timer.
    fn pass_alarm(&mut self, sources: u32) {
        if sources & TIMER != 0 {
            self.int_raw |= INT_MAIN_TIMER;
            self.alarm_en = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sleep::Next;

    fn light_cfg() -> SleepConfig {
        SleepConfig {
            options0: 0,
            clk_conf: 0,
            sdio_conf: 0,
            pwc: 0,
            dig_pwc: 0,
            timer4: 0,
        }
    }

    /// How the sleep `cfg` asks for at tick 0 ends, with no pad up.
    fn next(rtc: &mut RtcSleep, cfg: SleepConfig) -> Next {
        let gpio = Gpio::new(&[]);
        let Outcome::Enter(mut asleep) = rtc.start_sleep(Tick(0), cfg, &gpio, None).unwrap() else {
            panic!("the chip rejects the sleep");
        };
        while let Next::Look(at) = asleep.next() {
            asleep.look(at, rtc.wakes(at, &gpio, None), rtc.runs(&asleep, at));
        }
        asleep.next()
    }

    /// A clear does not outlast a supply that stays low, and a detector turned off finds nothing.
    #[test]
    fn the_brown_out_detector_interrupts_while_the_supply_is_low() {
        let mut rtc = RtcSleep::new();
        let write = |rtc: &mut RtcSleep, offset, value| {
            assert_eq!(rtc.write(Tick(0), offset, value), Ok(Write::Kept));
        };
        write(&mut rtc, INT_ENA, INT_BROWN_OUT);
        assert!(!rtc.line());
        rtc.supply(true);
        assert!(rtc.line());
        assert_eq!(rtc.read(BROWN_OUT), Some(BROWN_OUT_RESET | BROWN_OUT_DET));
        write(&mut rtc, INT_CLR, INT_BROWN_OUT);
        assert!(rtc.line(), "still low");
        rtc.supply(false);
        assert!(rtc.line(), "not cleared yet");
        write(&mut rtc, INT_CLR, INT_BROWN_OUT);
        assert!(!rtc.line());
        write(&mut rtc, BROWN_OUT, 0);
        rtc.supply(true);
        assert!(!rtc.line(), "off");
        assert!(!rtc.brown_out_resets());
        write(&mut rtc, BROWN_OUT, BROWN_OUT_ENA | BROWN_OUT_RST_ENA);
        assert!(rtc.brown_out_resets());
    }

    #[test]
    fn rtc_timer_advances_at_136_khz_and_latches_on_time_update() {
        let mut rtc = RtcSleep::new();
        rtc.restore(TIME_LOW0, 0x000f_e22c);
        rtc.restore(TIME_HIGH0, 0);
        assert_eq!(rtc.read(TIME_LOW0), Some(0x000f_e22c));
        assert_eq!(rtc.read(TIME_HIGH0), Some(0));

        // 1 second = 480,000,000 ticks = 136,000 slow-clock cycles.
        let one_s = Tick(TICK_HZ);
        assert_eq!(
            rtc.write(one_s, TIME_UPDATE, TIME_UPDATE_BIT),
            Ok(Write::Kept)
        );
        assert_eq!(rtc.read(TIME_UPDATE), Some(0));
        assert_eq!(rtc.read(TIME_LOW0), Some(0x000f_e22c + SLOW_HZ as u32));
        assert_eq!(rtc.read(TIME_HIGH0), Some(0));
    }

    #[test]
    fn timer_wakeup_adds_xtl_ck8m_and_wakeup_delay() {
        let mut rtc = RtcSleep::new();
        // Set TIMER1 as rtc_sleep_low_init does: XTL_BUF_WAIT = 34 (~250 us), CK8M_WAIT = 4.
        rtc.write(Tick(0), TIMER1, (1 << 24) | (34 << 14) | (4 << 6) | 3)
            .unwrap();
        rtc.write(Tick(0), TIMER5, 2 << 8).unwrap();
        rtc.write(Tick(0), WAKEUP_STATE, TIMER << WAKEUP_ENA_SHIFT)
            .unwrap();
        // Arm timer for 13,600 cycles (100 ms).
        rtc.write(Tick(0), SLP_TIMER0, 13_600).unwrap();
        rtc.write(Tick(0), SLP_TIMER1, MAIN_TIMER_ALARM_EN).unwrap();

        let wake = |rtc: &RtcSleep, slow| Next::Wake(rtc.tick_of_slow(slow), TIMER);
        let light = next(&mut rtc, light_cfg());
        let expected = 13_600 + 34 + 4 + WAKEUP_DELAY_CYCLES;
        assert_eq!(light, wake(&rtc, expected));

        // A deep sleep powers the digital core up too, `rtc_init`'s one cycle and one more.
        let deep = SleepConfig {
            dig_pwc: DG_WRAP_PD_EN,
            timer4: 0x0201_0201,
            ..light_cfg()
        };
        assert_eq!(next(&mut rtc, deep), wake(&rtc, expected + 2));

        // With XTAL and CK8M forced on, neither wait applies.
        let cfg_on = SleepConfig {
            options0: XTL_FORCE_PU,
            clk_conf: CK8M_FORCE_PU,
            ..light_cfg()
        };
        let on = next(&mut rtc, cfg_on);
        assert_eq!(on, wake(&rtc, 13_600 + WAKEUP_DELAY_CYCLES));
    }

    #[test]
    fn past_or_imminent_timer_rejects_when_light_sleep_reject_enabled() {
        let mut rtc = RtcSleep::new();
        rtc.write(Tick(0), WAKEUP_STATE, TIMER << WAKEUP_ENA_SHIFT)
            .unwrap();
        rtc.write(
            Tick(0),
            SLP_REJECT_CONF,
            LIGHT_SLP_REJECT_EN | (TIMER << SLEEP_REJECT_ENA_SHIFT),
        )
        .unwrap();
        // Target 4 cycles ahead (within 6-cycle prepare window).
        rtc.write(Tick(0), SLP_TIMER0, 4).unwrap();
        rtc.write(Tick(0), SLP_TIMER1, MAIN_TIMER_ALARM_EN).unwrap();

        let outcome = rtc.start_sleep(Tick(0), light_cfg(), &Gpio::new(&[]), None);
        assert!(matches!(outcome, Ok(Outcome::Rejected)));
        assert_eq!(
            rtc.read(INT_RAW).unwrap() & (INT_SLP_REJECT | INT_MAIN_TIMER),
            INT_SLP_REJECT | INT_MAIN_TIMER
        );
        assert_eq!(rtc.read(SLP_REJECT_CAUSE), Some(TIMER));
        rtc.write(Tick(0), STATE0, SLP_REJECT_CAUSE_CLR).unwrap();
        assert_eq!(rtc.read(SLP_REJECT_CAUSE), Some(0));
    }

    #[test]
    fn a_sleep_nothing_would_wake_goes_on_and_a_timer_with_no_alarm_is_refused() {
        let mut rtc = RtcSleep::new();
        assert_eq!(next(&mut rtc, light_cfg()), Next::Never);
        rtc.write(Tick(0), WAKEUP_STATE, TIMER << WAKEUP_ENA_SHIFT)
            .unwrap();
        let outcome = rtc.start_sleep(Tick(0), light_cfg(), &Gpio::new(&[]), None);
        assert_eq!(outcome.err(), Some("timer_not_armed"));
    }

    #[test]
    fn a_wakeup_source_no_model_has_is_refused_by_name() {
        for (sources, name) in OTHER_SOURCES {
            for source in (0..17).map(|bit| 1 << bit).filter(|bit| sources & bit != 0) {
                let mut rtc = RtcSleep::new();
                rtc.write(Tick(0), WAKEUP_STATE, source << WAKEUP_ENA_SHIFT)
                    .unwrap();
                let outcome = rtc.start_sleep(Tick(0), light_cfg(), &Gpio::new(&[]), None);
                assert_eq!(outcome.err(), Some(name));
            }
        }
    }

    #[test]
    fn the_timer_counts_on_through_a_new_tick_0() {
        let mut rtc = RtcSleep::new();
        let mut on = rtc.clone();
        rtc.rebase(Tick(1_000_003));
        for later in [0, 1, 3_526, 3_527, 480_000_000] {
            let at = Tick(1_000_003 + later);
            assert_eq!(rtc.count(Tick(later)), on.count(at), "{later}");
        }
        on.rebase(Tick(7));
        assert_eq!(on.tick_of_slow(1), Tick(3_530 - 7));
    }
}
