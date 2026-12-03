//! RTC main timer and light-sleep state machine in `RTC_CNTL` (`0x6000_8000`).
//!
//! The 48-bit RTC main timer counts `RC_SLOW_CLK` continuously at [`SLOW_HZ`] (136 kHz nominal,
//! ESP32-S3 TRM v1.8 §7.2.4.3 and IDF v5.5.5 `components/soc/esp32s3/include/soc/clk_tree_defs.h`,
//! `SOC_CLK_RC_SLOW_FREQ_APPROX`), both while the digital core runs and while it is in light
//! sleep. Writing `RTC_CNTL_TIME_UPDATE` (bit 31 of `RTC_CNTL_TIME_UPDATE_REG`) latches the
//! current 48-bit count into `RTC_CNTL_TIME_LOW0_REG` and `RTC_CNTL_TIME_HIGH0_REG`.
//!
//! Writing `RTC_CNTL_SLEEP_EN` (bit 31 of `RTC_CNTL_STATE0_REG`) enters light sleep when the
//! power-down configuration keeps the digital core, CPU, modem, peripherals and flash powered and
//! selects timer wakeup (`RTC_TIMER_TRIG_EN`) on `RC_SLOW_CLK`. Deep sleep, power-domain
//! power-down, other slow clocks and other wakeup sources end the run loudly with
//! `chip.unsupported_setting`.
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
//!   clear) and `RTC_CNTL_WAKEUP_DELAY_CYCLES` (4 slow-clock cycles).
//!
//! Register offsets and bitfields come from IDF v5.5.5
//! `components/soc/esp32s3/register/soc/rtc_cntl_reg.h`.

use super::Refused;
use super::clock::{TICK_HZ, Tick};
use super::sar;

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
pub(crate) const TIMER5: u32 = 0x2c;
pub(crate) const WAKEUP_STATE: u32 = 0x3c;
pub(crate) const INT_ENA: u32 = 0x40;
pub(crate) const INT_RAW: u32 = 0x44;
pub(crate) const INT_ST: u32 = 0x48;
pub(crate) const INT_CLR: u32 = 0x4c;
pub(crate) const SLP_REJECT_CONF: u32 = 0x68;
pub(crate) const CLK_CONF: u32 = 0x74;
pub(crate) const SDIO_CONF: u32 = 0x7c;
pub(crate) const PWC: u32 = 0x88;
pub(crate) const DIG_PWC: u32 = 0x90;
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
/// `RTC_TIMER_TRIG_EN` (IDF `soc/esp32s3/include/soc/rtc.h:678`).
pub(crate) const RTC_TIMER_TRIG_EN: u32 = 1 << 3;

/// `RTC_CNTL_SLP_REJECT_CONF_REG` fields.
const LIGHT_SLP_REJECT_EN: u32 = 1 << 30;
const SLEEP_REJECT_ENA_SHIFT: u32 = 12;
const SLEEP_REJECT_ENA_MASK: u32 = 0x3_ffff;

/// `RTC_CNTL_INT_*_REG` bits.
const INT_SLP_WAKEUP: u32 = 1 << 0;
const INT_SLP_REJECT: u32 = 1 << 1;
const INT_BROWN_OUT: u32 = 1 << 9;
const INT_MAIN_TIMER: u32 = 1 << 10;
/// `INT_ENA` bits the model keeps without ending the run. Brown-out is kept and never raised
/// (IDF enables it at start-up).
const INT_ENA_ALLOWED: u32 = INT_BROWN_OUT;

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
const SLOWMEM_FORCE_LPD: u32 = 1 << 10;
const FASTMEM_FORCE_LPD: u32 = 1 << 7;

/// `RTC_CNTL_DIG_PWC_REG` power-down fields.
const DG_WRAP_PD_EN: u32 = 1 << 31;
const WIFI_PD_EN: u32 = 1 << 30;
const CPU_TOP_PD_EN: u32 = 1 << 29;
const DG_PERI_PD_EN: u32 = 1 << 28;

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
}

/// Result of a validated `RTC_CNTL_SLEEP_EN` store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Hardware enters light sleep and wakes at `wake` with `cause`.
    Enter { wake: Tick, cause: u32 },
    /// Hardware rejected sleep immediately (`SLP_REJECT_INT_RAW` and `SLP_REJECT_CAUSE` set).
    Rejected,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RtcSleep {
    /// 48-bit RTC slow-clock count at `Tick(0)`.
    base: u64,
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
    slp_reject_conf: u32,
    int_ena: u32,
    int_raw: u32,
    reject_cause: u32,
    wakeup_cause: u32,
}

impl RtcSleep {
    pub(crate) fn new() -> RtcSleep {
        RtcSleep {
            base: 0,
            latched: 0,
            time_update: 0,
            slp_timer: 0,
            alarm_en: false,
            state0: 0,
            timer1: TIMER1_RESET,
            timer5: TIMER5_RESET,
            wakeup_state: 0,
            slp_reject_conf: 0,
            int_ena: 0,
            int_raw: 0,
            reject_cause: 0,
            wakeup_cause: 0,
        }
    }

    /// Whole `RC_SLOW_CLK` cycles elapsed from `Tick(0)` to `now`.
    fn elapsed_slow(now: Tick) -> u64 {
        ((u128::from(now.0) * u128::from(SLOW_HZ)) / u128::from(TICK_HZ)) as u64
    }

    /// The first tick at or after `slow_cycles` whole `RC_SLOW_CLK` cycles from `Tick(0)`.
    fn tick_of_slow(slow_cycles: u64) -> Tick {
        let ticks = (u128::from(slow_cycles) * u128::from(TICK_HZ)).div_ceil(u128::from(SLOW_HZ));
        Tick(u64::try_from(ticks).expect("wake tick fits in u64"))
    }

    /// The 48-bit RTC main timer count at `now`.
    pub(crate) fn count(&self, now: Tick) -> u64 {
        self.base.wrapping_add(Self::elapsed_slow(now)) & MASK48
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
            SLP_REJECT_CONF => self.slp_reject_conf = value,
            SLP_REJECT_CAUSE => self.reject_cause = value & 0x3_ffff,
            SLP_WAKEUP_CAUSE => self.wakeup_cause = value & 0x1_ffff,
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
            SLP_REJECT_CONF => self.slp_reject_conf,
            SLP_REJECT_CAUSE => self.reject_cause,
            SLP_WAKEUP_CAUSE => self.wakeup_cause,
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
            TIME_LOW0 | TIME_HIGH0 | INT_RAW | INT_ST | SLP_REJECT_CAUSE | SLP_WAKEUP_CAUSE => {}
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
            }
            SLP_REJECT_CONF => self.slp_reject_conf = value,
            _ => return Ok(Write::Unkept),
        }
        Ok(Write::Kept)
    }

    /// Validates a sleep request at `now` against the current `RTC_CNTL` configuration and returns
    /// whether the chip enters light sleep (with its exact wakeup tick) or rejects immediately.
    /// Unmodeled sleep modes, power-down domains, slow clocks or wakeup sources return their
    /// refusal setting name.
    pub(crate) fn start_sleep(
        &mut self,
        now: Tick,
        cfg: SleepConfig,
    ) -> Result<Outcome, &'static str> {
        if cfg.dig_pwc & DG_WRAP_PD_EN != 0 {
            return Err("deep_sleep");
        }
        if cfg.dig_pwc & WIFI_PD_EN != 0 {
            return Err("modem_pd");
        }
        if cfg.dig_pwc & CPU_TOP_PD_EN != 0 {
            return Err("cpu_pd");
        }
        if cfg.dig_pwc & DG_PERI_PD_EN != 0 {
            return Err("dig_peri_pd");
        }
        if cfg.pwc & RTC_PERI_PD_EN != 0 {
            return Err("rtc_peri_pd");
        }
        if cfg.pwc & (SLOWMEM_FORCE_LPD | FASTMEM_FORCE_LPD) != 0 {
            return Err("rtc_mem_pd");
        }
        if cfg.sdio_conf & SDIO_PD_EN != 0 && cfg.sdio_conf & SDIO_FORCE == 0 {
            return Err("vddsdio_pd");
        }
        if (cfg.clk_conf >> ANA_CLK_RTC_SEL_SHIFT) & 3 != 0 {
            return Err("slow_clock");
        }

        let wakeup_ena = (self.wakeup_state >> WAKEUP_ENA_SHIFT) & WAKEUP_ENA_MASK;
        if wakeup_ena == 0 {
            return Err("no_wakeup");
        }
        if wakeup_ena != RTC_TIMER_TRIG_EN {
            return Err("wakeup_source");
        }
        if !self.alarm_en {
            return Err("timer_not_armed");
        }

        let now_slow = self.count(now);
        let delta = self.slp_timer.wrapping_sub(now_slow) & MASK48;
        let past_or_soon = delta == 0 || delta >= HALF48 || delta <= SLEEP_PREPARE_CYCLES;
        let reject_ena = (self.slp_reject_conf >> SLEEP_REJECT_ENA_SHIFT) & SLEEP_REJECT_ENA_MASK;
        if self.slp_reject_conf & LIGHT_SLP_REJECT_EN != 0
            && reject_ena & RTC_TIMER_TRIG_EN != 0
            && past_or_soon
        {
            self.int_raw |= INT_SLP_REJECT | INT_MAIN_TIMER;
            self.reject_cause = RTC_TIMER_TRIG_EN;
            self.alarm_en = false;
            return Ok(Outcome::Rejected);
        }

        let min_slp = u64::from((self.timer5 >> 8) & 0xff);
        let sleep_cycles = if delta >= HALF48 {
            min_slp
        } else {
            delta.max(min_slp)
        };
        let xtal_fpu = cfg.options0 & XTL_FORCE_PU != 0;
        let ck8m_fpu = cfg.clk_conf & CK8M_FORCE_PU != 0;
        let xtl_wait = if xtal_fpu {
            0
        } else {
            u64::from((self.timer1 >> 14) & 0x3ff)
        };
        let ck8m_wait = if ck8m_fpu {
            0
        } else {
            u64::from((self.timer1 >> 6) & 0xff)
        };
        let wake_slow =
            Self::elapsed_slow(now) + sleep_cycles + xtl_wait + ck8m_wait + WAKEUP_DELAY_CYCLES;
        let wake = Self::tick_of_slow(wake_slow).max(Tick(now.0 + 1));
        Ok(Outcome::Enter {
            wake,
            cause: RTC_TIMER_TRIG_EN,
        })
    }

    /// Updates interrupt raw bits and wakeup cause when the chip exits light sleep.
    pub(crate) fn finish_wake(&mut self, cause: u32) {
        self.wakeup_cause = cause & WAKEUP_ENA_MASK;
        self.int_raw |= INT_SLP_WAKEUP | INT_MAIN_TIMER;
        self.alarm_en = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light_cfg() -> SleepConfig {
        SleepConfig {
            options0: 0,
            clk_conf: 0,
            sdio_conf: 0,
            pwc: 0,
            dig_pwc: 0,
        }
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
        rtc.write(Tick(0), WAKEUP_STATE, RTC_TIMER_TRIG_EN << WAKEUP_ENA_SHIFT)
            .unwrap();
        // Arm timer for 13,600 cycles (100 ms).
        rtc.write(Tick(0), SLP_TIMER0, 13_600).unwrap();
        rtc.write(Tick(0), SLP_TIMER1, MAIN_TIMER_ALARM_EN).unwrap();

        let outcome = rtc.start_sleep(Tick(0), light_cfg()).unwrap();
        let expected_slow = 13_600 + 34 + 4 + WAKEUP_DELAY_CYCLES;
        assert_eq!(
            outcome,
            Outcome::Enter {
                wake: RtcSleep::tick_of_slow(expected_slow),
                cause: RTC_TIMER_TRIG_EN,
            }
        );

        // With XTAL and CK8M forced on, neither wait applies.
        let cfg_on = SleepConfig {
            options0: XTL_FORCE_PU,
            clk_conf: CK8M_FORCE_PU,
            ..light_cfg()
        };
        let outcome_on = rtc.start_sleep(Tick(0), cfg_on).unwrap();
        assert_eq!(
            outcome_on,
            Outcome::Enter {
                wake: RtcSleep::tick_of_slow(13_600 + WAKEUP_DELAY_CYCLES),
                cause: RTC_TIMER_TRIG_EN,
            }
        );
    }

    #[test]
    fn past_or_imminent_timer_rejects_when_light_sleep_reject_enabled() {
        let mut rtc = RtcSleep::new();
        rtc.write(Tick(0), WAKEUP_STATE, RTC_TIMER_TRIG_EN << WAKEUP_ENA_SHIFT)
            .unwrap();
        rtc.write(
            Tick(0),
            SLP_REJECT_CONF,
            LIGHT_SLP_REJECT_EN | (RTC_TIMER_TRIG_EN << SLEEP_REJECT_ENA_SHIFT),
        )
        .unwrap();
        // Target 4 cycles ahead (within 6-cycle prepare window).
        rtc.write(Tick(0), SLP_TIMER0, 4).unwrap();
        rtc.write(Tick(0), SLP_TIMER1, MAIN_TIMER_ALARM_EN).unwrap();

        assert_eq!(rtc.start_sleep(Tick(0), light_cfg()), Ok(Outcome::Rejected));
        assert_eq!(
            rtc.read(INT_RAW).unwrap() & (INT_SLP_REJECT | INT_MAIN_TIMER),
            INT_SLP_REJECT | INT_MAIN_TIMER
        );
        assert_eq!(rtc.read(SLP_REJECT_CAUSE), Some(RTC_TIMER_TRIG_EN));
        rtc.write(Tick(0), STATE0, SLP_REJECT_CAUSE_CLR).unwrap();
        assert_eq!(rtc.read(SLP_REJECT_CAUSE), Some(0));
    }

    #[test]
    fn unmodeled_sleep_modes_and_wakeups_are_refused() {
        let setup = |wakeup: u32, arm: bool| {
            let mut rtc = RtcSleep::new();
            rtc.write(Tick(0), WAKEUP_STATE, wakeup << WAKEUP_ENA_SHIFT)
                .unwrap();
            if arm {
                rtc.write(Tick(0), SLP_TIMER0, 1000).unwrap();
                rtc.write(Tick(0), SLP_TIMER1, MAIN_TIMER_ALARM_EN).unwrap();
            }
            rtc
        };

        assert_eq!(
            setup(RTC_TIMER_TRIG_EN, true).start_sleep(
                Tick(0),
                SleepConfig {
                    dig_pwc: DG_WRAP_PD_EN,
                    ..light_cfg()
                }
            ),
            Err("deep_sleep")
        );
        assert_eq!(
            setup(RTC_TIMER_TRIG_EN, true).start_sleep(
                Tick(0),
                SleepConfig {
                    dig_pwc: WIFI_PD_EN,
                    ..light_cfg()
                }
            ),
            Err("modem_pd")
        );
        assert_eq!(
            setup(RTC_TIMER_TRIG_EN, true).start_sleep(
                Tick(0),
                SleepConfig {
                    dig_pwc: CPU_TOP_PD_EN,
                    ..light_cfg()
                }
            ),
            Err("cpu_pd")
        );
        assert_eq!(
            setup(RTC_TIMER_TRIG_EN, true).start_sleep(
                Tick(0),
                SleepConfig {
                    dig_pwc: DG_PERI_PD_EN,
                    ..light_cfg()
                }
            ),
            Err("dig_peri_pd")
        );
        assert_eq!(
            setup(RTC_TIMER_TRIG_EN, true).start_sleep(
                Tick(0),
                SleepConfig {
                    pwc: RTC_PERI_PD_EN,
                    ..light_cfg()
                }
            ),
            Err("rtc_peri_pd")
        );
        assert_eq!(
            setup(RTC_TIMER_TRIG_EN, true).start_sleep(
                Tick(0),
                SleepConfig {
                    sdio_conf: SDIO_PD_EN,
                    ..light_cfg()
                }
            ),
            Err("vddsdio_pd")
        );
        assert_eq!(
            setup(RTC_TIMER_TRIG_EN, true).start_sleep(
                Tick(0),
                SleepConfig {
                    clk_conf: 1 << ANA_CLK_RTC_SEL_SHIFT,
                    ..light_cfg()
                }
            ),
            Err("slow_clock")
        );
        assert_eq!(
            setup(0, true).start_sleep(Tick(0), light_cfg()),
            Err("no_wakeup")
        );
        assert_eq!(
            setup(RTC_TIMER_TRIG_EN | (1 << 2), true).start_sleep(Tick(0), light_cfg()),
            Err("wakeup_source")
        );
        assert_eq!(
            setup(RTC_TIMER_TRIG_EN, false).start_sleep(Tick(0), light_cfg()),
            Err("timer_not_armed")
        );
    }
}
