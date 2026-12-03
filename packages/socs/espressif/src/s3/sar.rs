//! The SAR ADCs' RTC controllers in SENS, which run one-shot conversions of ADC1 and ADC2 as
//! IDF's `adc_oneshot` driver starts them, and ADC2's hardware arbiter (`APB_SARADC_APB_ADC_ARB_CTRL_REG`)
//! sharing SAR ADC2 with the Wi-Fi PHY's PWDET controller.
//!
//! IDF v5.5.5's `adc_oneshot_read` on the ESP32-S3 goes through `hal/adc_oneshot_hal.c` and
//! `hal/esp32s3/include/hal/adc_ll.h`: it sets the reader's clock divider to 1, the output
//! uninverted, the channel's attenuation, the channel as the only bit of `SARn_EN_PAD`, and the
//! RTC controller with `MEASn_START_FORCE` and `SARn_EN_PAD_FORCE`. It writes `DREF` 4 and the
//! unit's initial code through the analog I2C, then clears and sets `MEASn_START_SAR` and polls
//! `MEASn_DONE_SAR` before it reads `MEASn_DATA_SAR`. ADC2 also gets the arbiter's default,
//! `ADC_ARBITER_CONFIG_DEFAULT`: fixed priority with `WIFI_PRIORITY = 2 > RTC_PRIORITY = 1 >
//! APB_PRIORITY = 0` and no forced grant (`0x1910`). Channel `n` of ADC1 is GPIO `n + 1` and of
//! ADC2 GPIO `n + 11`, `soc/esp32s3/include/soc/adc_channel.h`.
//!
//! Per TRM v1.8 §39.3.8, when PWDET has higher priority than RTC (or the arbiter is masked to
//! PWDET with `GRANT_FORCE | WIFI_FORCE`), an RTC start while PWDET is active does not start a
//! conversion and reports flag `2'b01` (`ADC_LL_RTC_CTRL_UNSELECTED`, `0x4000`) in bits 15:14 of
//! `SENS_MEAS2_DATA_SAR`; a PWDET start while RTC is converting interrupts the conversion and
//! reports flag `2'b10` (`ADC_LL_RTC_CTRL_BREAK`, `0x8000`). IDF's `adc_oneshot_hal_convert`
//! checks `flag == 0` (`adc_oneshot_ll_raw_check_valid`), sets `*out_raw = -1` on nonzero flag,
//! and `adc_oneshot_read` returns `ESP_ERR_TIMEOUT`. Fair arbitration (`FIX_PRIORITY = 0`) under
//! PWDET contention, equal fixed priorities, priority 3, invalid forced-grant masks,
//! `APB_PRIORITY != 0`, and an unmasked arbiter with `APB_CLK <= 8 MHz` are refused by name.
//!
//! A rising `MEASn_START_SAR` samples the pad at its tick, through the host, and the code is the
//! one [`Curve`] gives that voltage at the channel's attenuation. `MEASn_DONE_SAR` rises and the
//! code shows in `MEASn_DATA_SAR` [`CYCLES`]`[unit]` cycles of the SAR clock later: RTC_FAST_CLK
//! over `SARn_CLK_DIV` (559 cycles / ~31.9 us for ADC1 and 532 cycles / ~30.4 us for ADC2 at
//! 17.5 MHz / divider 1, fitted to the 45.0 us / 10,808-cycle ADC1 and 43.6 us / 10,457-cycle
//! ADC2 `adc_oneshot_read` measured on an ESP32-S3 DevKitC-1 rev v0.2, vs 14.7 us / 3,531 cycles
//! at 25 cycles; one divider cannot separate SAR sample time from slow SENS bus access).
//! RTC_FAST_CLK is XTAL_D2, 20 MHz, or RC_FAST over `RTC_CNTL_CK8M_DIV_SEL + 1`, 17.5 MHz
//! undivided, as `RTC_CNTL_FAST_CLK_RTC_SEL` picks (TRM 7.2.4.4 and Register 10.25,
//! `SOC_CLK_RC_FAST_FREQ_APPROX`). The TRM (39.3.2) says the digital controller's divider must be
//! at least 2 and gives no bound for the RTC controllers'; IDF sets 1, and the model runs it.
//!
//! Every setting the firmware can make here that changes what a conversion does and that the
//! model does not run ends the run, at the store that makes it or at the start it would change.

use super::analog::Analog;
use super::clock::Tick;
use super::curve::{self, Curve};
use super::efuse::EfuseSet;

/// SENS's offset in the RTC block.
pub(crate) const SENS: u32 = 0x800;
/// `APB_SARADC_APB_ADC_ARB_CTRL_REG`, in APB_SARADC.
pub(crate) const ARB_CTRL: u32 = 0x38;
/// `RTC_CNTL_RTC_CLK_CONF_REG`, in RTC_CNTL.
pub(crate) const CLK_CONF: u32 = 0x74;
/// `RTC_CNTL_INT_ENA_RTC_REG`'s `SARADC1_INT_ENA`, `TSENS_INT_ENA` and `SARADC2_INT_ENA`.
pub(crate) const INT_ENA: u32 = 0x40;
pub(crate) const INT_BITS: u32 = 1 << 11 | 1 << 12 | 1 << 14;

/// SENS's registers the model keeps, as offsets in SENS, with their reset values from
/// `soc/esp32s3/register/soc/sens_reg.h`.
const RESET: [(u32, u32); 17] = [
    (READER1, 0x2004_0002),
    (MEAS1_CTRL1, 0),
    (MEAS1_CTRL2, 0),
    (MEAS1_MUX, 0),
    (ATTEN1, 0xffff_ffff),
    (AMP_CTRL1, 0x000a_000a),
    (AMP_CTRL2, 0x000a_0000),
    (AMP_CTRL3, 0x0073_38f3),
    (READER2, 0x4005_0002),
    (MEAS2_CTRL1, 0x0702_0200),
    (MEAS2_CTRL2, 0),
    (MEAS2_MUX, 0),
    (ATTEN2, 0xffff_ffff),
    (POWER, 0),
    (SLAVE_ADDR1, 0),
    (CLK_GATE, 0),
    (RESET_CONF, 0),
];
const READER1: u32 = 0x00;
const MEAS1_CTRL1: u32 = 0x08;
const MEAS1_CTRL2: u32 = 0x0c;
const MEAS1_MUX: u32 = 0x10;
const ATTEN1: u32 = 0x14;
const AMP_CTRL1: u32 = 0x18;
const AMP_CTRL2: u32 = 0x1c;
const AMP_CTRL3: u32 = 0x20;
const READER2: u32 = 0x24;
const MEAS2_CTRL1: u32 = 0x2c;
const MEAS2_CTRL2: u32 = 0x30;
const MEAS2_MUX: u32 = 0x34;
const ATTEN2: u32 = 0x38;
/// `SENS_SAR_POWER_XPD_SAR_REG`.
const POWER: u32 = 0x3c;
const SLAVE_ADDR1: u32 = 0x40;
/// `SENS_SAR_PERI_CLK_GATE_CONF_REG`.
pub(crate) const CLK_GATE: u32 = 0x104;
/// `SENS_SAR_PERI_RESET_CONF_REG`.
pub(crate) const RESET_CONF: u32 = 0x108;

/// `SARn_DATA_INV`, `SARn_SAMPLE_NUM` and `SARn_CLK_GATED` of each reader, and
/// `SAR2_WAIT_ARB_CYCLE`.
const DATA_INV: [u32; 2] = [1 << 28, 1 << 29];
const SAMPLE_NUM: u32 = 0xff << 19;
const CLK_GATED: u32 = 1 << 18;
const WAIT_ARB_CYCLE: u32 = 0b11 << 16;
const CLK_DIV: u32 = 0xff;
/// `MEASn_CTRL2`'s fields.
const EN_PAD_FORCE: u32 = 1 << 31;
const EN_PAD_SHIFT: u32 = 19;
const EN_PAD: u32 = 0xfff << EN_PAD_SHIFT;
const START_FORCE: u32 = 1 << 18;
const START_SAR: u32 = 1 << 17;
const DONE: u32 = 1 << 16;
const DATA: u32 = 0xffff;
/// `SAR1_DIG_FORCE` and `SAR2_RTC_FORCE`.
const MUX_FORCE: u32 = 1 << 31;
/// `SARCLK_EN` and `FORCE_XPD_SAR`, which IDF's `sar_ctrl_ll_set_power_mode` sets to 3 for a
/// one-shot read, `hal/esp32s3/include/hal/sar_ctrl_ll.h`.
const SARCLK_EN: u32 = 1 << 31;
const FORCE_XPD_SAR: u32 = 0b11 << 29;
const XPD_ON: u32 = 0b11 << 29;
/// `SARADC_CLK_EN` and `SARADC_RESET`.
pub(crate) const SARADC_BIT: u32 = 1 << 30;
/// `TSENS_CLK_EN` and `TSENS_RESET`.
pub(crate) const TSENS_BIT: u32 = 1 << 29;
/// `SENS_IOMUX_CLK_EN` in `SENS_SAR_PERI_CLK_GATE_CONF_REG`, the RTC IO MUX's clock.
pub(crate) const IOMUX_CLK_EN: u32 = 1 << 31;
/// `SARADC_MEAS_STATUS`, which reads 0, and the I2C slave addresses, which have no effect here.
pub(crate) const SLAVE_ADDRS: u32 = 0x003f_ffff;
/// `APB_SARADC_APB_ADC_ARB_CTRL_REG` fields, `soc/esp32s3/register/soc/apb_saradc_reg.h` and
/// TRM v1.8 Register 39.63.
const FIX_PRIORITY: u32 = 1 << 12;
const WIFI_PRIORITY_SHIFT: u32 = 10;
const RTC_PRIORITY_SHIFT: u32 = 8;
const APB_PRIORITY_SHIFT: u32 = 6;
const PRIORITY_MASK: u32 = 0b11;
const GRANT_FORCE: u32 = 1 << 5;
const WIFI_FORCE: u32 = 1 << 4;
const RTC_FORCE: u32 = 1 << 3;
const APB_FORCE: u32 = 1 << 2;
const ARB_RESERVED: u32 = !(0x1fff & !0b11);
/// `APB_SARADC_APB_ADC_ARB_CTRL_REG`'s reset value: `WIFI_PRIORITY = 2`, `RTC_PRIORITY = 1`.
const ARB_RESET: u32 = 0x900;
/// Data flags in bits 15:14 of `SENS_MEAS2_DATA_SAR` (TRM v1.8 §39.3.8, `hal/adc_ll.h`).
const FLAG_UNSELECTED: u16 = 0b01 << 14;
const FLAG_BREAK: u16 = 0b10 << 14;
/// Ticks per APB cycle at 8 MHz (`480 MHz / 8 MHz = 60`). Per TRM v1.8 §39.3.8, the arbiter
/// must be masked (`GRANT_FORCE = 1`) when `APB_CLK <= 8 MHz` (`apb_ticks >= 60`).
const ARB_MAX_APB_TICKS: u64 = TICK_HZ / 8_000_000;

/// `RTC_CNTL_FAST_CLK_RTC_SEL` and `RTC_CNTL_CK8M_DIV_SEL`. The first resets to 0, XTAL_D2.
const FAST_RC: u32 = 1 << 29;
const CK8M_DIV_SEL_SHIFT: u32 = 12;
const RC_FAST_HZ: u64 = 17_500_000;
const XTAL_D2_HZ: u64 = 20_000_000;
const TICK_HZ: u64 = 480_000_000;
/// SAR clock cycles a conversion takes per unit (`[ADC1, ADC2]`): ~31.9 us and ~30.4 us at
/// 17.5 MHz / div 1, fitted to the 45.0 us / 10,808-cycle ADC1 and 43.6 us / 10,457-cycle ADC2
/// `adc_oneshot_read` measured on an ESP32-S3 DevKitC-1 rev v0.2.
const CYCLES: [u64; 2] = [559, 532];

/// The SAR ADC block in the analog I2C, its host 1, and its registers,
/// `soc/esp32s3/include/soc/regi2c_saradc.h`.
const I2C_SAR_ADC: u8 = 0x69;
/// The low and high byte of each unit's initial code, the high byte's bits 3 to 0.
const INITIAL_CODE: [(u8, u8); 2] = [(0x0, 0x1), (0x3, 0x4)];
/// Each unit's `DREF`, bits 6 to 4, which IDF's `adc_ll_calibration_init` sets to 4.
const DREF: [u8; 2] = [0x2, 0x5];
/// `ADC_SAR1_SAMPLE_CYCLE`, bits 2 to 0 of register 2.
const SAMPLE_CYCLE: u8 = 0x2;
/// Register 7: `ADC_SARn_ENCAL_GND` at bits 5 and 7, and `DTEST_RTC`, `ENT_TSENS`, `ENT_RTC`
/// and `ENCAL_REF` at bits 0 to 4.
const TEST: u8 = 0x7;
const ENCAL_GND: [u8; 2] = [1 << 5, 1 << 7];
const TEST_MUX: u8 = 0x1f;

/// What a conversion needs from the rest of the chip.
pub(crate) struct Context<'a> {
    pub(crate) efuse: &'a EfuseSet,
    pub(crate) analog: &'a Analog,
    /// `RTC_CNTL_RTC_CLK_CONF_REG`, if the model keeps it.
    pub(crate) clk_conf: Option<u32>,
    /// Ticks per APB clock cycle (`clock.source.apb()`), for the ADC2 arbiter's > 8 MHz rule.
    pub(crate) apb_ticks: u64,
    /// The tick at or after the start tick at which the Wi-Fi PHY's PWDET controller is active or
    /// next scheduled to take SAR ADC2 (`Radio::pwdet_preempt_at`), if any.
    pub(crate) pwdet_preempt_at: Option<Tick>,
    pub(crate) netted: &'a [u8],
}

/// Decoded state of ADC2's hardware arbiter (`APB_SARADC_APB_ADC_ARB_CTRL_REG`, TRM v1.8 §39.3.8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arbiter {
    /// Masked (`GRANT_FORCE = 1`) to RTC: RTC runs unconditionally.
    ForceRtc,
    /// Masked (`GRANT_FORCE = 1`) to PWDET: RTC does not start (`FLAG_UNSELECTED`).
    ForceWifi,
    /// Fixed priority (`FIX_PRIORITY = 1`), RTC priority > Wi-Fi priority.
    FixRtcWins,
    /// Fixed priority (`FIX_PRIORITY = 1`), Wi-Fi priority > RTC priority (IDF default).
    FixWifiWins,
    /// Fair / cyclic arbitration (`FIX_PRIORITY = 0`, reset value): runs when PWDET is idle,
    /// refuses `arbiter_fair` on contention.
    Fair,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    /// Waiting for the host to sample `pad` through `curve`.
    Pending { pad: u8, curve: Curve },
    /// Sampled 12-bit code (`flag = 0b00`), or `FLAG_UNSELECTED` (`0x4000`).
    Ready(u16),
}

/// A pending or realized mid-conversion PWDET preemption of ADC2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Preempt {
    /// Fixed-priority or forced-Wi-Fi preemption at `at` (`FLAG_BREAK`).
    Break(Tick),
    /// Fair-mode contention scheduled at `at` (refused as `arbiter_fair` when `at` arrives).
    Fair(Tick),
}

impl Preempt {
    fn at(self) -> Tick {
        match self {
            Preempt::Break(at) | Preempt::Fair(at) => at,
        }
    }
}

/// A conversion that started (or was blocked by the arbiter with `FLAG_UNSELECTED`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Conversion {
    /// Natural completion tick of the conversion (or start tick for `FLAG_UNSELECTED`).
    end: Tick,
    /// Pending or realized mid-conversion PWDET preemption (`< end`), if any.
    preempt: Option<Preempt>,
    outcome: Outcome,
}

impl Conversion {
    fn done_at(&self) -> Tick {
        self.preempt.map_or(self.end, Preempt::at)
    }

    fn result(&self) -> u16 {
        if self.preempt.is_some() {
            FLAG_BREAK
        } else {
            let Outcome::Ready(code) = self.outcome else {
                panic!("the host gave the sample before the conversion ended");
            };
            code
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Unit {
    /// `MEASn_DATA_SAR` before the last conversion ended.
    data: u16,
    last: Option<Conversion>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sar {
    words: [u32; RESET.len()],
    arb_ctrl: u32,
    units: [Unit; 2],
    /// Last valid single channel written to `SAR2_EN_PAD`. Used if `rom_pwdet_sar2_init` clears
    /// `SAR2_EN_PAD` on core 0 between `adc_oneshot_hal_setup` and `adc_oneshot_hal_convert` so
    /// the conversion still samples that pad rather than returning 0.
    sar2_last_channel: Option<u32>,
}

impl Sar {
    pub(crate) fn new() -> Sar {
        Sar {
            words: RESET.map(|(_, value)| value),
            arb_ctrl: ARB_RESET,
            units: [Unit::default(); 2],
            sar2_last_channel: None,
        }
    }

    fn index(offset: u32) -> Option<usize> {
        RESET.iter().position(|&(at, _)| at == offset)
    }

    fn word(&self, offset: u32) -> u32 {
        self.words[Self::index(offset).expect("a kept register")]
    }

    /// The unit whose conversion `MEASn_CTRL2` at `offset` starts.
    fn unit_of(offset: u32) -> Option<usize> {
        match offset {
            MEAS1_CTRL2 => Some(0),
            MEAS2_CTRL2 => Some(1),
            _ => None,
        }
    }

    /// Whether `unit` converts at `now`.
    fn converting(&self, unit: usize, now: Tick) -> bool {
        self.units[unit]
            .last
            .is_some_and(|last| now < last.done_at())
    }

    /// SENS's register at `offset` at `now`, `None` for one the model does not keep.
    pub(crate) fn read(&self, now: Tick, offset: u32) -> Option<u32> {
        let word = self.words[Self::index(offset)?];
        let Some(unit) = Self::unit_of(offset) else {
            return Some(word);
        };
        let state = &self.units[unit];
        let (done, data) = match state.last {
            Some(last) if now >= last.done_at() => (DONE, last.result()),
            _ => (0, state.data),
        };
        Some(word & !(DONE | DATA) | done | u32::from(data))
    }

    pub(crate) fn arb_ctrl(&self) -> u32 {
        self.arb_ctrl
    }

    pub(crate) fn write_arb_ctrl(&mut self, now: Tick, value: u32) -> Result<(), &'static str> {
        if self.converting(1, now) && value != self.arb_ctrl {
            return Err("change_while_converting");
        }
        self.arb_ctrl = value;
        Ok(())
    }

    /// Decodes ADC2's arbiter at `apb_ticks`, or names the setting the model does not run.
    fn arbiter(&self, apb_ticks: u64) -> Result<Arbiter, &'static str> {
        if self.arb_ctrl & ARB_RESERVED != 0 {
            return Err("arbiter");
        }
        if self.arb_ctrl & GRANT_FORCE != 0 {
            return match self.arb_ctrl & (WIFI_FORCE | RTC_FORCE | APB_FORCE) {
                RTC_FORCE => Ok(Arbiter::ForceRtc),
                WIFI_FORCE => Ok(Arbiter::ForceWifi),
                _ => Err("arbiter"),
            };
        }
        if apb_ticks >= ARB_MAX_APB_TICKS {
            return Err("arbiter_clock");
        }
        if (self.arb_ctrl >> APB_PRIORITY_SHIFT) & PRIORITY_MASK != 0 {
            return Err("arbiter");
        }
        let wifi = (self.arb_ctrl >> WIFI_PRIORITY_SHIFT) & PRIORITY_MASK;
        let rtc = (self.arb_ctrl >> RTC_PRIORITY_SHIFT) & PRIORITY_MASK;
        if wifi > 2 || rtc > 2 {
            return Err("arbiter");
        }
        if self.arb_ctrl & FIX_PRIORITY == 0 {
            return Ok(Arbiter::Fair);
        }
        if wifi > rtc {
            Ok(Arbiter::FixWifiWins)
        } else if rtc > wifi {
            Ok(Arbiter::FixRtcWins)
        } else {
            Err("arbiter")
        }
    }

    /// Computes the pending preemption of an ADC2 conversion running to `end` at `now`, given
    /// `preempt` (`Radio::pwdet_preempt_at(now)`).
    fn pending_preempt(
        arbiter: Arbiter,
        now: Tick,
        end: Tick,
        preempt: Option<Tick>,
    ) -> Result<Option<Preempt>, &'static str> {
        let Some(at) = preempt.filter(|&at| at < end) else {
            return Ok(None);
        };
        match arbiter {
            Arbiter::FixWifiWins | Arbiter::ForceWifi => Ok(Some(Preempt::Break(at))),
            Arbiter::ForceRtc | Arbiter::FixRtcWins => Ok(None),
            Arbiter::Fair if at <= now => Err("arbiter_fair"),
            Arbiter::Fair => Ok(Some(Preempt::Fair(at))),
        }
    }

    /// Recomputes any in-progress ADC2 conversion's pending preemption at `now` from `preempt`
    /// (`Radio::pwdet_preempt_at(now)`). A preemption that has already landed (`done_at <= now`)
    /// is final; while the conversion still runs (`now < done_at`), clearing or moving PWDET's
    /// next start updates or cancels the pending preemption. Returns `Err("arbiter_fair")` if
    /// fair mode contends immediately at `now`.
    pub(crate) fn sync_pwdet(
        &mut self,
        now: Tick,
        preempt: Option<Tick>,
        apb_ticks: u64,
    ) -> Result<(), &'static str> {
        debug_assert!(preempt.is_none_or(|at| at >= now));
        if !self.converting(1, now) {
            return Ok(());
        }
        let end = self.units[1].last.expect("converting").end;
        let arbiter = self.arbiter(apb_ticks)?;
        let next = Self::pending_preempt(arbiter, now, end, preempt)?;
        self.units[1].last.as_mut().expect("converting").preempt = next;
        Ok(())
    }

    /// The tick at which a scheduled fair-mode PWDET contention will refuse ADC2 if still armed.
    pub(crate) fn fair_contention(&self) -> Option<Tick> {
        match self.units[1].last.and_then(|last| last.preempt) {
            Some(Preempt::Fair(at)) => Some(at),
            _ => None,
        }
    }

    /// Checks an APB clock change at `now` while ADC2 converts with an unmasked arbiter.
    pub(crate) fn reclock(&self, now: Tick, apb_ticks: u64) -> Result<(), &'static str> {
        if self.converting(1, now)
            && self.arb_ctrl & GRANT_FORCE == 0
            && apb_ticks >= ARB_MAX_APB_TICKS
        {
            return Err("arbiter_clock");
        }
        Ok(())
    }

    pub(crate) fn tsens_clocked(&self) -> bool {
        self.word(CLK_GATE) & TSENS_BIT != 0
    }

    pub(crate) fn tsens_reset(&self) -> bool {
        self.word(RESET_CONF) & TSENS_BIT != 0
    }

    /// Writes SENS's register at `offset` at `now`. `Ok(Some(pad))` when the write starts a
    /// conversion that samples GPIO `pad` now, `Ok(None)` when it starts none, and `Err` with
    /// the setting the model does not run, writing nothing. `Err(None)` for a register the model
    /// does not keep.
    pub(crate) fn write(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
        context: &Context,
    ) -> Result<Option<u8>, Option<&'static str>> {
        let index = Self::index(offset).ok_or(None)?;
        let before = self.words[index];
        let value = match offset {
            MEAS1_CTRL2 | MEAS2_CTRL2 => value & !(DONE | DATA),
            MEAS2_CTRL1 => value & !0b111,
            SLAVE_ADDR1 => value & SLAVE_ADDRS,
            _ => value,
        };
        if let Some(setting) = self.refused(offset, before, value, now) {
            return Err(Some(setting));
        }
        let started = match Self::unit_of(offset) {
            Some(unit) if value & START_SAR != 0 && before & START_SAR == 0 => {
                self.start(unit, value, now, context).map_err(Some)?
            }
            _ => None,
        };
        self.words[index] = value;
        if offset == MEAS2_CTRL2 {
            let pads = (value & EN_PAD) >> EN_PAD_SHIFT;
            if pads.count_ones() == 1 && pads.trailing_zeros() <= 9 {
                self.sar2_last_channel = Some(pads.trailing_zeros());
            } else if pads != 0 {
                self.sar2_last_channel = None;
            }
        } else if offset == RESET_CONF && value & SARADC_BIT != 0 {
            self.sar2_last_channel = None;
        }
        Ok(started)
    }

    /// The setting a write of `value` over `before` at `offset` makes that the model does not
    /// run, if any.
    fn refused(&self, offset: u32, before: u32, value: u32, now: Tick) -> Option<&'static str> {
        let reader = |unit: usize| {
            if value & DATA_INV[unit] != 0 {
                Some("data_inv")
            } else if value & SAMPLE_NUM != 0 {
                Some("sample_num")
            } else if value & CLK_GATED == 0 {
                Some("clk_gated")
            } else if unit == 1 && value & WAIT_ARB_CYCLE != 1 << 16 {
                Some("wait_arb_cycle")
            } else {
                None
            }
        };
        let reset = Self::index(offset).map(|index| RESET[index].1);
        let setting = match offset {
            READER1 => reader(0),
            READER2 => reader(1),
            MEAS1_CTRL1 | AMP_CTRL1 | AMP_CTRL2 | AMP_CTRL3 => {
                (Some(value) != reset).then_some("amplifier")
            }
            MEAS2_CTRL1 => (Some(value) != reset).then_some("pwdet"),
            MEAS1_MUX => (value & MUX_FORCE != 0).then_some("dig_controller"),
            MEAS2_MUX => (value & MUX_FORCE != 0).then_some("rtc_force"),
            POWER => (value & SARCLK_EN != 0).then_some("sarclk_en"),
            _ => None,
        };
        if setting.is_some() {
            return setting;
        }
        // A conversion keeps its unit's settings, the power and the clock until it ends, except
        // that `rom_pwdet_sar2_init` (ROM `0x4003_6470`) clears `SAR2_EN_PAD` on core 0 without
        // holding the ADC2 software lock while another core's conversion is already in flight
        // after sampling its pad.
        let unit_registers = [
            [READER1, MEAS1_CTRL2, MEAS1_MUX, ATTEN1],
            [READER2, MEAS2_CTRL2, MEAS2_MUX, ATTEN2],
        ];
        let shared = match offset {
            POWER => value & FORCE_XPD_SAR != before & FORCE_XPD_SAR,
            CLK_GATE | RESET_CONF => value & SARADC_BIT != before & SARADC_BIT,
            _ => false,
        };
        let pwdet_clear_pad = offset == MEAS2_CTRL2 && value == before & !EN_PAD;
        let busy = (0..2).any(|unit| {
            self.converting(unit, now)
                && (shared
                    || unit_registers[unit].contains(&offset)
                        && value != before
                        && !(unit == 1 && pwdet_clear_pad))
        });
        busy.then_some("change_while_converting")
    }

    /// Starts a conversion of `unit` with `MEASn_CTRL2` at `ctrl2`, returning `Ok(Some(pad))` when
    /// it samples GPIO `pad` now, `Ok(None)` when the arbiter blocked without needing a sample, or
    /// `Err` naming the setting the model does not run.
    fn start(
        &mut self,
        unit: usize,
        ctrl2: u32,
        now: Tick,
        context: &Context,
    ) -> Result<Option<u8>, &'static str> {
        // A start while the unit converts changes its `MEASn_CTRL2`, which `refused` ends first.
        debug_assert!(!self.converting(unit, now));
        if ctrl2 & START_FORCE == 0 || ctrl2 & EN_PAD_FORCE == 0 {
            return Err("ulp_controller");
        }
        let pads = (ctrl2 & EN_PAD) >> EN_PAD_SHIFT;
        // During Wi-Fi PHY init, channel switches, and modem-sleep wakes, `rom_pwdet_sar2_init`
        // (ROM `0x4003_6470`) clears `SAR2_EN_PAD` on core 0 without taking the ADC2 lock. If it
        // lands between `adc_oneshot_hal_setup` and `adc_oneshot_hal_convert`, the conversion
        // starts with `EN_PAD == 0` and on the chip still returns the configured pad's code
        // without error (measured on an ESP32-S3 DevKitC-1 rev v0.2: 0 raw-0 reads in 1.57M
        // conversions with GPIO12 at 3.3 V).
        let channel = if pads == 0 && unit == 1 {
            self.sar2_last_channel.ok_or("channels")?
        } else if pads.count_ones() != 1 || pads.trailing_zeros() > 9 {
            return Err("channels");
        } else {
            pads.trailing_zeros()
        };
        let pad = (channel + 1 + 10 * unit as u32) as u8;
        if !context.netted.contains(&pad) {
            return Err("pad_no_net");
        }
        if self.word(POWER) & FORCE_XPD_SAR != XPD_ON {
            return Err("power");
        }
        if self.word(CLK_GATE) & SARADC_BIT == 0 {
            return Err("clock_off");
        }
        if self.word(RESET_CONF) & SARADC_BIT != 0 {
            return Err("held_in_reset");
        }
        let reader = [READER1, READER2][unit];
        let divider = u64::from(self.word(reader) & CLK_DIV);
        if divider == 0 {
            return Err("clk_div");
        }
        let arbiter = if unit == 1 {
            Some(self.arbiter(context.apb_ticks)?)
        } else {
            None
        };
        let byte = |reg| context.analog.byte(I2C_SAR_ADC, reg);
        let atten = (self.word([ATTEN1, ATTEN2][unit]) >> (2 * channel) & 0b11) as usize;
        let curve = Curve::new(context.efuse, unit, atten).ok_or("calibration")?;
        let (low, high) = INITIAL_CODE[unit];
        let code = u32::from(byte(high) & 0xf) << 8 | u32::from(byte(low));
        if Some(code) != curve::initial_code(context.efuse, unit, atten) {
            return Err("initial_code");
        }
        if byte(DREF[unit]) >> 4 & 0b111 != 4 {
            return Err("dref");
        }
        if unit == 0 && byte(SAMPLE_CYCLE) & 0b111 != 0 {
            return Err("sample_cycle");
        }
        let test = byte(TEST);
        if test & ENCAL_GND[unit] != 0 {
            return Err("internal_ground");
        }
        if test & TEST_MUX != 0 {
            return Err("test_mux");
        }
        debug_assert!(context.pwdet_preempt_at.is_none_or(|at| at >= now));
        let pwdet_active = context.pwdet_preempt_at == Some(now);
        if let Some(arbiter) = arbiter {
            match arbiter {
                Arbiter::ForceWifi => {
                    self.record_outcome(
                        unit,
                        Conversion {
                            end: now,
                            preempt: None,
                            outcome: Outcome::Ready(FLAG_UNSELECTED),
                        },
                    );
                    return Ok(None);
                }
                Arbiter::FixWifiWins if pwdet_active => {
                    self.record_outcome(
                        unit,
                        Conversion {
                            end: now,
                            preempt: None,
                            outcome: Outcome::Ready(FLAG_UNSELECTED),
                        },
                    );
                    return Ok(None);
                }
                Arbiter::Fair if pwdet_active => return Err("arbiter_fair"),
                _ => {}
            }
        }
        let clk_conf = context.clk_conf.unwrap_or(0);
        let (hz, divided) = if clk_conf & FAST_RC != 0 {
            (
                RC_FAST_HZ,
                u64::from(clk_conf >> CK8M_DIV_SEL_SHIFT & 0b111) + 1,
            )
        } else {
            (XTAL_D2_HZ, 1)
        };
        let ticks = (CYCLES[unit] * divider * divided * TICK_HZ).div_ceil(hz);
        let end = Tick(now.0 + ticks);
        let preempt = match arbiter {
            Some(arbiter) => Self::pending_preempt(arbiter, now, end, context.pwdet_preempt_at)?,
            None => None,
        };
        self.record_outcome(
            unit,
            Conversion {
                end,
                preempt,
                outcome: Outcome::Pending { pad, curve },
            },
        );
        Ok(Some(pad))
    }

    /// Moves any finished conversion's result into `data` and installs `conversion` as the active one.
    fn record_outcome(&mut self, unit: usize, conversion: Conversion) {
        let state = &mut self.units[unit];
        if let Some(last) = state.last {
            state.data = last.result();
        }
        state.last = Some(conversion);
    }

    /// Gives each conversion waiting for its sample the code at its pad's `volts`.
    pub(crate) fn sample(&mut self, volts: impl Fn(u8) -> f64) {
        for unit in &mut self.units {
            if let Some(last) = unit.last.as_mut()
                && let Outcome::Pending { pad, curve } = last.outcome
            {
                last.outcome = Outcome::Ready(curve.code(volts(pad) * 1000.0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// IDF's analog I2C writes for ADC1 at `atten` on the synthetic set.
    fn analog(unit: usize, atten: usize) -> Analog {
        let set = EfuseSet::default();
        let code = curve::initial_code(&set, unit, atten).expect("calibrated");
        let mut analog = Analog::default();
        let (low, high) = INITIAL_CODE[unit];
        for (reg, byte) in [
            (DREF[unit], 4 << 4),
            (high, (code >> 8) as u8),
            (low, code as u8),
        ] {
            let word = u32::from(I2C_SAR_ADC) | u32::from(reg) << 8 | u32::from(byte) << 16;
            analog.write(4, word | 1 << 24);
        }
        analog
    }

    /// The SENS writes of IDF's one-shot read of ADC1 channel 5 at `atten`, up to the start.
    fn setup(sar: &mut Sar, atten: u32, context: &Context) {
        let at = Tick(0);
        let writes = [
            (CLK_GATE, SARADC_BIT),
            (POWER, XPD_ON),
            (READER1, 0x2004_0001),
            (ATTEN1, !(0b11 << 10) | atten << 10),
            (MEAS1_CTRL2, 1 << (EN_PAD_SHIFT + 5)),
            (MEAS1_MUX, 0),
            (
                MEAS1_CTRL2,
                EN_PAD_FORCE | 1 << (EN_PAD_SHIFT + 5) | START_FORCE,
            ),
        ];
        for (offset, value) in writes {
            assert_eq!(
                sar.write(at, offset, value, context),
                Ok(None),
                "{offset:#x}"
            );
        }
    }

    const APB_80MHZ: u64 = TICK_HZ / 80_000_000;
    const APB_8MHZ: u64 = TICK_HZ / 8_000_000;

    fn ctx<'a>(
        efuse: &'a EfuseSet,
        analog: &'a Analog,
        clk_conf: Option<u32>,
        netted: &'a [u8],
    ) -> Context<'a> {
        Context {
            efuse,
            analog,
            clk_conf,
            apb_ticks: APB_80MHZ,
            pwdet_preempt_at: None,
            netted,
        }
    }

    const CTRL2: u32 = EN_PAD_FORCE | 1 << (EN_PAD_SHIFT + 5) | START_FORCE;

    #[test]
    fn a_conversion_samples_its_pad_and_shows_its_code_after_sar_cycles() {
        let set = EfuseSet::default();
        let analog = analog(0, 3);
        let context = ctx(&set, &analog, Some(0x30c8_069c), &[6]);
        let mut sar = Sar::new();
        setup(&mut sar, 3, &context);
        let start = Tick(1000);
        assert_eq!(
            sar.write(start, MEAS1_CTRL2, CTRL2 | START_SAR, &context),
            Ok(Some(6))
        );
        sar.sample(|pad| if pad == 6 { 1.65 } else { 0.0 });
        // 559 cycles of 17.5 MHz is 15,333 ticks of 480 MHz (~31.9 us).
        let end = Tick(start.0 + 15_333);
        let ctrl2 = |at| sar.read(at, MEAS1_CTRL2).expect("kept");
        assert_eq!(ctrl2(Tick(end.0 - 1)) & (DONE | DATA), 0);
        let code = Curve::new(&set, 0, 3).expect("calibrated").code(1650.0);
        assert_eq!(ctrl2(end) & (DONE | DATA), DONE | u32::from(code));
        assert_eq!(sar.read(end, SLAVE_ADDR1), Some(0), "meas_status reads 0");
    }

    /// The divider and RTC_FAST_CLK's source and divider set the conversion's length.
    #[test]
    fn the_sar_clock_sets_the_length() {
        let set = EfuseSet::default();
        let analog = analog(0, 3);
        for (clk_conf, divider, ticks) in [
            (Some(0x30c8_069c), 1, 15_333),
            (Some(0x30c8_069c), 2, 30_666),
            (Some(0x30c8_069c | 1 << CK8M_DIV_SEL_SHIFT), 1, 30_666),
            (None, 1, 13_416),
        ] {
            let context = ctx(&set, &analog, clk_conf, &[6]);
            let mut sar = Sar::new();
            setup(&mut sar, 3, &context);
            sar.write(Tick(0), READER1, 0x2004_0000 | divider, &context)
                .expect("a divider");
            let start = Tick(10);
            sar.write(start, MEAS1_CTRL2, CTRL2 | START_SAR, &context)
                .expect("a start");
            sar.sample(|_| 0.5);
            let done = |at: u64| sar.read(Tick(at), MEAS1_CTRL2).expect("kept") & DONE != 0;
            assert!(
                !done(start.0 + ticks - 1) && done(start.0 + ticks),
                "{ticks}"
            );
        }
    }

    /// Each start-time setting the model does not run ends the run, and the write starts nothing.
    #[test]
    fn a_start_with_a_setting_the_model_does_not_run_is_refused() {
        let set = EfuseSet::default();
        let good = analog(0, 3);
        let mut ground = good.clone();
        ground.write(4, 0x0120_0769);
        let mut tsens = good.clone();
        tsens.write(4, 0x0104_0769);
        let mut dref = good.clone();
        dref.write(4, 0x0130_0269);
        let mut cycle = good.clone();
        cycle.write(4, 0x0141_0269);
        let wrong_code = analog(0, 0);
        let uncalibrated = set.with("BLK_VERSION_MAJOR", 0);
        let context = |analog, efuse, netted| ctx(efuse, analog, None, netted);
        type Change = fn(&mut Sar);
        let none: Change = |_| {};
        type Case<'a> = (&'a str, Change, &'a Analog, &'a EfuseSet, &'a [u8], u32);
        let cases: [Case; 13] = [
            (
                "ulp_controller",
                none,
                &good,
                &set,
                &[6],
                CTRL2 & !START_FORCE,
            ),
            (
                "ulp_controller",
                none,
                &good,
                &set,
                &[6],
                CTRL2 & !EN_PAD_FORCE,
            ),
            (
                "channels",
                none,
                &good,
                &set,
                &[6],
                CTRL2 | 1 << (EN_PAD_SHIFT + 6),
            ),
            (
                "channels",
                none,
                &good,
                &set,
                &[6],
                START_FORCE | EN_PAD_FORCE | 1 << (EN_PAD_SHIFT + 10),
            ),
            ("pad_no_net", none, &good, &set, &[7], CTRL2),
            (
                "power",
                |sar| sar.words[Sar::index(POWER).unwrap()] = 0,
                &good,
                &set,
                &[6],
                CTRL2,
            ),
            (
                "clock_off",
                |sar| sar.words[Sar::index(CLK_GATE).unwrap()] = 0,
                &good,
                &set,
                &[6],
                CTRL2,
            ),
            (
                "held_in_reset",
                |sar| sar.words[Sar::index(RESET_CONF).unwrap()] = SARADC_BIT,
                &good,
                &set,
                &[6],
                CTRL2,
            ),
            ("calibration", none, &good, &uncalibrated, &[6], CTRL2),
            ("initial_code", none, &wrong_code, &set, &[6], CTRL2),
            ("internal_ground", none, &ground, &set, &[6], CTRL2),
            ("test_mux", none, &tsens, &set, &[6], CTRL2),
            ("dref", none, &dref, &set, &[6], CTRL2),
        ];
        for (setting, change, analog, efuse, netted, ctrl2) in cases {
            let context = context(analog, efuse, netted);
            let mut sar = Sar::new();
            setup(&mut sar, 3, &context);
            change(&mut sar);
            let before = sar.clone();
            assert_eq!(
                sar.write(Tick(5), MEAS1_CTRL2, ctrl2 | START_SAR, &context),
                Err(Some(setting))
            );
            assert_eq!(sar, before, "{setting} writes nothing");
        }
        let context = context(&cycle, &set, &[6]);
        let mut sar = Sar::new();
        setup(&mut sar, 3, &context);
        assert_eq!(
            sar.write(Tick(5), MEAS1_CTRL2, CTRL2 | START_SAR, &context),
            Err(Some("sample_cycle"))
        );
    }

    /// ADC2 arbitration: forced grants, fixed priority vs PWDET (both blocked at start with
    /// `FLAG_UNSELECTED` and interrupted mid-conversion with `FLAG_BREAK`), fair mode contention
    /// refusal, invalid arbiter settings, and the `APB_CLK <= 8 MHz` rule.
    #[test]
    fn adc2_arbiter_handles_grants_priorities_preemption_and_refusals() {
        let set = EfuseSet::default();
        let analog = analog(1, 3);
        let ctrl2 = EN_PAD_FORCE | 1 << (EN_PAD_SHIFT + 2) | START_FORCE;
        let idf_default = ARB_RESET | FIX_PRIORITY | WIFI_FORCE; // 0x1910: wifi=2 > rtc=1
        let rtc_higher = FIX_PRIORITY | 1 << WIFI_PRIORITY_SHIFT | 2 << RTC_PRIORITY_SHIFT;
        let setup_adc2 = |arb: u32, context: &Context| {
            let mut sar = Sar::new();
            for (offset, value) in [
                (CLK_GATE, SARADC_BIT),
                (POWER, XPD_ON),
                (READER2, 0x4005_0001),
                (MEAS2_CTRL2, ctrl2),
            ] {
                sar.write(Tick(0), offset, value, context).expect("setup");
            }
            sar.write_arb_ctrl(Tick(0), arb).expect("arb");
            sar
        };

        // Wi-Fi off / PWDET idle: reset (fair) and IDF default both start and sample GPIO13.
        let idle = ctx(&set, &analog, None, &[13]);
        assert_eq!(
            setup_adc2(ARB_RESET, &idle).write(Tick(1), MEAS2_CTRL2, ctrl2 | START_SAR, &idle),
            Ok(Some(13))
        );
        assert_eq!(
            setup_adc2(idf_default, &idle).write(Tick(1), MEAS2_CTRL2, ctrl2 | START_SAR, &idle),
            Ok(Some(13)),
            "IDF's default with PWDET idle"
        );

        // Masked to PWDET (`GRANT_FORCE | WIFI_FORCE`): RTC is not started, flag 2'b01 (`0x4000`).
        let mut sar = setup_adc2(GRANT_FORCE | WIFI_FORCE, &idle);
        assert_eq!(
            sar.write(Tick(1), MEAS2_CTRL2, ctrl2 | START_SAR, &idle),
            Ok(None)
        );
        assert_eq!(
            sar.read(Tick(1), MEAS2_CTRL2).unwrap() & (DONE | DATA),
            DONE | u32::from(FLAG_UNSELECTED)
        );

        // Masked to RTC (`GRANT_FORCE | RTC_FORCE`): runs even when PWDET is active and APB <= 8 MHz.
        let busy_slow = Context {
            apb_ticks: APB_8MHZ,
            pwdet_preempt_at: Some(Tick(1)),
            ..ctx(&set, &analog, None, &[13])
        };
        let mut sar = setup_adc2(GRANT_FORCE | RTC_FORCE, &busy_slow);
        assert_eq!(
            sar.write(Tick(1), MEAS2_CTRL2, ctrl2 | START_SAR, &busy_slow),
            Ok(Some(13))
        );
        assert_eq!(sar.sync_pwdet(Tick(100), Some(Tick(100)), APB_8MHZ), Ok(()));
        sar.sample(|_| 1.5);
        let expected = Curve::new(&set, 1, 3).unwrap().code(1500.0);
        assert_eq!(
            sar.read(Tick(12_769), MEAS2_CTRL2).unwrap() & (DONE | DATA),
            DONE | u32::from(expected)
        );

        // IDF default with PWDET active at start: conversion not started, flag 2'b01 (`0x4000`).
        let busy = Context {
            pwdet_preempt_at: Some(Tick(1)),
            ..ctx(&set, &analog, None, &[13])
        };
        let mut sar = setup_adc2(idf_default, &busy);
        assert_eq!(
            sar.write(Tick(1), MEAS2_CTRL2, ctrl2 | START_SAR, &busy),
            Ok(None)
        );
        assert_eq!(
            sar.read(Tick(2), MEAS2_CTRL2).unwrap() & (DONE | DATA),
            DONE | u32::from(FLAG_UNSELECTED)
        );

        // IDF default with PWDET preempting mid-conversion via `sync_pwdet`: flag 2'b10 (`0x8000`).
        let mut sar = setup_adc2(idf_default, &idle);
        assert_eq!(
            sar.write(Tick(10), MEAS2_CTRL2, ctrl2 | START_SAR, &idle),
            Ok(Some(13))
        );
        sar.sample(|_| 1.5);
        assert_eq!(sar.read(Tick(200), MEAS2_CTRL2).unwrap() & DONE, 0);
        assert_eq!(
            sar.sync_pwdet(Tick(200), Some(Tick(250)), APB_80MHZ),
            Ok(())
        );
        assert_eq!(sar.read(Tick(249), MEAS2_CTRL2).unwrap() & DONE, 0);
        assert_eq!(
            sar.read(Tick(250), MEAS2_CTRL2).unwrap() & (DONE | DATA),
            DONE | u32::from(FLAG_BREAK)
        );
        // Once the preemption at Tick(250) has landed, disarming afterwards does not undo it.
        assert_eq!(sar.sync_pwdet(Tick(250), None, APB_80MHZ), Ok(()));
        assert_eq!(
            sar.read(Tick(610), MEAS2_CTRL2).unwrap() & (DONE | DATA),
            DONE | u32::from(FLAG_BREAK)
        );

        // IDF default with an already-queued TX frame starting before conversion ends: starts and
        // samples at Tick(10), interrupts at Tick(250) if still armed, or completes normally if
        // PWDET is disarmed before Tick(250).
        let upcoming = Context {
            pwdet_preempt_at: Some(Tick(250)),
            ..ctx(&set, &analog, None, &[13])
        };
        let mut sar = setup_adc2(idf_default, &upcoming);
        assert_eq!(
            sar.write(Tick(10), MEAS2_CTRL2, ctrl2 | START_SAR, &upcoming),
            Ok(Some(13))
        );
        sar.sample(|_| 1.5);
        assert_eq!(sar.read(Tick(249), MEAS2_CTRL2).unwrap() & DONE, 0);
        assert_eq!(
            sar.read(Tick(250), MEAS2_CTRL2).unwrap() & (DONE | DATA),
            DONE | u32::from(FLAG_BREAK)
        );
        let mut disarmed = setup_adc2(idf_default, &upcoming);
        assert_eq!(
            disarmed.write(Tick(10), MEAS2_CTRL2, ctrl2 | START_SAR, &upcoming),
            Ok(Some(13))
        );
        disarmed.sample(|_| 1.5);
        assert_eq!(disarmed.sync_pwdet(Tick(100), None, APB_80MHZ), Ok(()));
        assert_eq!(disarmed.read(Tick(250), MEAS2_CTRL2).unwrap() & DONE, 0);
        assert_eq!(
            disarmed.read(Tick(12_778), MEAS2_CTRL2).unwrap() & (DONE | DATA),
            DONE | u32::from(expected)
        );

        // Fixed priority with RTC > Wi-Fi: RTC wins at start and ignores PWDET preemption.
        let busy10 = Context {
            pwdet_preempt_at: Some(Tick(10)),
            ..ctx(&set, &analog, None, &[13])
        };
        let mut sar = setup_adc2(rtc_higher, &busy10);
        assert_eq!(
            sar.write(Tick(10), MEAS2_CTRL2, ctrl2 | START_SAR, &busy10),
            Ok(Some(13))
        );
        sar.sample(|_| 1.5);
        assert_eq!(
            sar.sync_pwdet(Tick(100), Some(Tick(100)), APB_80MHZ),
            Ok(())
        );
        assert_eq!(
            sar.read(Tick(12_778), MEAS2_CTRL2).unwrap() & (DONE | DATA),
            DONE | u32::from(expected)
        );

        // Fair mode (`FIX_PRIORITY = 0`) under PWDET contention is refused by name.
        assert_eq!(
            setup_adc2(ARB_RESET, &busy).write(Tick(1), MEAS2_CTRL2, ctrl2 | START_SAR, &busy),
            Err(Some("arbiter_fair"))
        );
        let mut sar = setup_adc2(ARB_RESET, &idle);
        assert_eq!(
            sar.write(Tick(10), MEAS2_CTRL2, ctrl2 | START_SAR, &idle),
            Ok(Some(13))
        );
        sar.sample(|_| 1.5);
        assert_eq!(
            sar.sync_pwdet(Tick(200), Some(Tick(200)), APB_80MHZ),
            Err("arbiter_fair")
        );
        // Fair mode with a future scheduled TX frame tracks `fair_contention` until disarmed.
        let mut fair_upcoming = setup_adc2(ARB_RESET, &upcoming);
        assert_eq!(
            fair_upcoming.write(Tick(10), MEAS2_CTRL2, ctrl2 | START_SAR, &upcoming),
            Ok(Some(13))
        );
        fair_upcoming.sample(|_| 1.5);
        assert_eq!(fair_upcoming.fair_contention(), Some(Tick(250)));
        assert_eq!(fair_upcoming.sync_pwdet(Tick(100), None, APB_80MHZ), Ok(()));
        assert_eq!(fair_upcoming.fair_contention(), None);
        assert_eq!(
            fair_upcoming.read(Tick(12_778), MEAS2_CTRL2).unwrap() & (DONE | DATA),
            DONE | u32::from(expected)
        );

        // Unmasked arbiter with APB_CLK <= 8 MHz is refused by name (`arbiter_clock`).
        let slow = Context {
            apb_ticks: APB_8MHZ,
            ..ctx(&set, &analog, None, &[13])
        };
        assert_eq!(
            setup_adc2(idf_default, &slow).write(Tick(1), MEAS2_CTRL2, ctrl2 | START_SAR, &slow),
            Err(Some("arbiter_clock"))
        );
        let mut sar = setup_adc2(idf_default, &idle);
        sar.write(Tick(10), MEAS2_CTRL2, ctrl2 | START_SAR, &idle)
            .unwrap();
        sar.sample(|_| 1.5);
        assert_eq!(sar.reclock(Tick(100), APB_8MHZ), Err("arbiter_clock"));
        assert_eq!(
            sar.write_arb_ctrl(Tick(100), GRANT_FORCE | RTC_FORCE),
            Err("change_while_converting")
        );

        // Invalid arbiter configs are refused as `arbiter`.
        for bad in [
            GRANT_FORCE,                                                       // no force bit
            GRANT_FORCE | WIFI_FORCE | RTC_FORCE,                              // two force bits
            GRANT_FORCE | APB_FORCE, // DIG ADC2 controller
            FIX_PRIORITY | 1 << WIFI_PRIORITY_SHIFT | 1 << RTC_PRIORITY_SHIFT, // equal priorities
            FIX_PRIORITY | 3 << WIFI_PRIORITY_SHIFT | 1 << RTC_PRIORITY_SHIFT, // wifi priority 3
            FIX_PRIORITY | 3 << WIFI_PRIORITY_SHIFT | 2 << RTC_PRIORITY_SHIFT, // wifi priority 3
            FIX_PRIORITY | 1 << WIFI_PRIORITY_SHIFT | 3 << RTC_PRIORITY_SHIFT, // rtc priority 3
            FIX_PRIORITY | 2 << WIFI_PRIORITY_SHIFT | 3 << RTC_PRIORITY_SHIFT, // rtc priority 3
            3 << WIFI_PRIORITY_SHIFT | 1 << RTC_PRIORITY_SHIFT, // fair + wifi 3
            2 << WIFI_PRIORITY_SHIFT | 3 << RTC_PRIORITY_SHIFT, // fair + rtc 3
            idf_default | 1 << APB_PRIORITY_SHIFT, // nonzero APB_PRIORITY
            idf_default | 1 << 13,   // reserved bit
        ] {
            assert_eq!(
                setup_adc2(bad, &idle).write(Tick(1), MEAS2_CTRL2, ctrl2 | START_SAR, &idle),
                Err(Some("arbiter")),
                "arb={bad:#x}"
            );
        }
    }

    /// Each store-time setting the model does not run is refused before it is written.
    #[test]
    fn a_store_with_a_setting_the_model_does_not_run_is_refused() {
        let set = EfuseSet::default();
        let analog = Analog::default();
        let context = ctx(&set, &analog, None, &[]);
        for (offset, value, setting) in [
            (READER1, 0x2004_0002 | 1 << 28, "data_inv"),
            (READER1, 0x2004_0002 | 1 << 19, "sample_num"),
            (READER1, 0x2000_0002, "clk_gated"),
            (READER2, 0x4005_0002 | 1 << 29, "data_inv"),
            (READER2, 0x4006_0002, "wait_arb_cycle"),
            (MEAS1_CTRL1, 1 << 24, "amplifier"),
            (AMP_CTRL3, 0, "amplifier"),
            (MEAS2_CTRL1, 0x0702_0208, "pwdet"),
            (MEAS1_MUX, MUX_FORCE, "dig_controller"),
            (MEAS2_MUX, MUX_FORCE, "rtc_force"),
            (POWER, SARCLK_EN, "sarclk_en"),
        ] {
            let mut sar = Sar::new();
            assert_eq!(
                sar.write(Tick(0), offset, value, &context),
                Err(Some(setting))
            );
            assert_eq!(sar, Sar::new(), "{setting} writes nothing");
        }
        let mut sar = Sar::new();
        assert_eq!(sar.write(Tick(0), 0x44, 1, &context), Err(None), "not kept");
        assert_eq!(
            sar.write(Tick(0), MEAS2_MUX, 4 << 28, &context),
            Ok(None),
            "PWDET_CCT"
        );
        assert_eq!(
            sar.write(Tick(0), READER1, 0x0004_0001, &context),
            Ok(None),
            "INT_EN"
        );
    }

    /// A conversion keeps its settings, the power and the clock until it ends, and a second
    /// start waits for it.
    #[test]
    fn a_change_while_converting_is_refused() {
        let set = EfuseSet::default();
        let analog = analog(0, 3);
        let context = ctx(&set, &analog, None, &[6]);
        let mut sar = Sar::new();
        setup(&mut sar, 3, &context);
        sar.write(Tick(0), MEAS1_CTRL2, CTRL2 | START_SAR, &context)
            .expect("a start");
        sar.sample(|_| 1.0);
        for (offset, value) in [
            (ATTEN1, 0),
            (MEAS1_CTRL2, CTRL2),
            (POWER, 0),
            (CLK_GATE, 0),
            (RESET_CONF, SARADC_BIT),
        ] {
            assert_eq!(
                sar.write(Tick(10), offset, value, &context),
                Err(Some("change_while_converting")),
                "{offset:#x}"
            );
        }
        assert_eq!(
            sar.write(Tick(10), ATTEN2, 0, &context),
            Ok(None),
            "the other unit"
        );
        assert_eq!(
            sar.write(Tick(13_416), MEAS1_CTRL2, CTRL2, &context),
            Ok(None),
            "ended"
        );
        assert_eq!(
            sar.write(Tick(13_417), MEAS1_CTRL2, CTRL2 | START_SAR, &context),
            Ok(Some(6))
        );
        let ctrl2 = sar.read(Tick(13_418), MEAS1_CTRL2).expect("kept");
        let first = Curve::new(&set, 0, 3).expect("calibrated").code(1000.0);
        assert_eq!(
            ctrl2 & (DONE | DATA),
            u32::from(first),
            "the last code until this one ends"
        );
    }

    /// `rom_pwdet_sar2_init` clears `SAR2_EN_PAD` on core 0 during Wi-Fi activity without taking
    /// the ADC2 lock. Clearing `EN_PAD` mid-conversion keeps the in-flight conversion running, and
    /// a SAR2 start with `EN_PAD == 0` after a channel was configured samples that pad instead of
    /// returning 0. Starting SAR2 with `EN_PAD == 0` when no channel was ever configured is still
    /// refused as `channels`.
    #[test]
    fn sar2_completes_when_pwdet_init_clears_en_pad() {
        let set = EfuseSet::default();
        let analog = analog(1, 3);
        let context = ctx(&set, &analog, None, &[12]);
        let mut sar = Sar::new();
        let cleared = EN_PAD_FORCE | START_FORCE;
        for (offset, value) in [
            (CLK_GATE, SARADC_BIT),
            (POWER, XPD_ON),
            (READER2, 0x4005_0001),
            (MEAS2_CTRL2, cleared),
        ] {
            sar.write(Tick(0), offset, value, &context).unwrap();
        }
        // Without a prior valid channel on SAR2, starting with EN_PAD == 0 is refused.
        assert_eq!(
            sar.write(Tick(5), MEAS2_CTRL2, cleared | START_SAR, &context),
            Err(Some("channels"))
        );

        let ctrl2 = EN_PAD_FORCE | 1 << (EN_PAD_SHIFT + 1) | START_FORCE;
        sar.write(Tick(6), MEAS2_CTRL2, ctrl2, &context).unwrap();
        // Clearing EN_PAD mid-conversion lets the sampled conversion finish normally.
        assert_eq!(
            sar.write(Tick(10), MEAS2_CTRL2, ctrl2 | START_SAR, &context),
            Ok(Some(12))
        );
        sar.sample(|_| 1.0);
        assert_eq!(
            sar.write(
                Tick(100),
                MEAS2_CTRL2,
                (ctrl2 | START_SAR) & !EN_PAD,
                &context
            ),
            Ok(None)
        );
        let expected = Curve::new(&set, 1, 3).unwrap().code(1000.0);
        assert_eq!(
            sar.read(Tick(12_778), MEAS2_CTRL2).unwrap() & (DONE | DATA),
            DONE | u32::from(expected)
        );
        // Starting SAR2 with EN_PAD == 0 after a channel was configured samples that pad.
        assert_eq!(
            sar.write(Tick(13_000), MEAS2_CTRL2, cleared, &context),
            Ok(None)
        );
        assert_eq!(
            sar.write(Tick(13_010), MEAS2_CTRL2, cleared | START_SAR, &context),
            Ok(Some(12))
        );
        sar.sample(|pad| if pad == 12 { 1.65 } else { 0.0 });
        assert_eq!(
            sar.read(Tick(13_010 + 12_767), MEAS2_CTRL2).unwrap() & DONE,
            0
        );
        let second = Curve::new(&set, 1, 3).unwrap().code(1650.0);
        assert_eq!(
            sar.read(Tick(13_010 + 12_768), MEAS2_CTRL2).unwrap() & (DONE | DATA),
            DONE | u32::from(second)
        );
    }
}
