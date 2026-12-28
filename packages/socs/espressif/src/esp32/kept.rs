//! Registers that hold what a store left and change nothing the model shows: power and wait
//! times of the RTC, clock gates of the memories, the settings of the ADC's digital controller,
//! which the bootloader feeds the random number generator with, and the words software keeps in
//! the RTC controller.
//!
//! Each has the bits that would change something the model does not show. A store that sets one
//! of them ends the run.
//!
//! IDF v5.5.5, `components/soc/esp32/register/soc/{dport,rtc_cntl,syscon,i2s}_reg.h`.

use super::blocks::Refused;

/// `RTC_CNTL_ANA_CONF_REG`, with `RTC_CNTL_PLLA_FORCE_PU` in bit 24.
pub(crate) const ANA_CONF: u32 = 0x3ff4_8030;
/// `RTC_CNTL_PWC_REG`, which has each part of the RTC keep or lose its power in a sleep.
pub(crate) const PWC: u32 = 0x3ff4_8080;
/// `RTC_CNTL_DIG_PWC_REG`, with `RTC_CNTL_DG_WRAP_PD_EN`, which a deep sleep sets, in bit 31.
pub(crate) const DIG_PWC: u32 = 0x3ff4_8084;
/// `RTC_CNTL_DIG_ISO_REG`, with `RTC_CNTL_DG_PAD_FORCE_UNHOLD` and `RTC_CNTL_DG_PAD_AUTOHOLD_EN`.
pub(crate) const DIG_ISO: u32 = 0x3ff4_8088;
pub(crate) const FORCE_UNHOLD: u32 = 1 << 14;
pub(crate) const AUTOHOLD_EN: u32 = 1 << 11;
/// `RTC_CNTL_HOLD_FORCE_REG`, a hold of each pad with an RTC side.
pub(crate) const HOLD_FORCE: u32 = 0x3ff4_80c8;
/// `RTC_MEM_CONF`, which starts the check of RTC fast memory that the ROM makes before a deep sleep
/// and after it, and `RTC_MEM_CRC_RES`, its result.
pub(crate) const RTC_MEM_CONF: u32 = 0x3ff4_8100;
pub(crate) const RTC_MEM_CRC_RES: u32 = 0x3ff4_8104;
/// `DPORT_WIFI_CLK_EN_REG`, with the random number generator's clock in bit 15.
pub(crate) const WIFI_CLK_EN: u32 = 0x3ff0_00cc;
/// `SYSCON_SYSCLK_CONF_REG`, with the crystal's divider in bits 0 to 9.
pub(crate) const SYSCLK_CONF: u32 = 0x3ff6_6000;

/// `SYSCON_XTAL_TICK_CONF_REG` and `SYSCON_PLL_TICK_CONF_REG`, `REF_TICK`'s dividers less one.
pub(crate) const XTAL_TICK_CONF: u32 = 0x3ff6_6004;
pub(crate) const PLL_TICK_CONF: u32 = 0x3ff6_6008;

/// The registers of the RTC domain, which only a reset of that domain clears.
const RTC_DOMAIN: std::ops::Range<u32> = 0x3ff4_8000..0x3ff4_9000;

struct Row {
    address: u32,
    reset: u32,
    /// The bits a store may not set, and what they do.
    not: (u32, &'static str),
}

const fn free(address: u32, reset: u32) -> Row {
    Row {
        address,
        reset,
        not: (0, ""),
    }
}

const fn but(address: u32, reset: u32, bits: u32, what: &'static str) -> Row {
    Row {
        address,
        reset,
        not: (bits, what),
    }
}

const ROWS: &[Row] = &[
    // DPORT: the memories' clock gates, the radio's clocks and resets, the CPUs' PC recorders and the
    // interrupts of a flash access with the cache off, which the model refuses itself.
    free(0x3ff0_008c, 0x1),
    free(0x3ff0_0094, 0x3),
    free(0x3ff0_00a0, 0xffff_ffff),
    free(0x3ff0_00a4, 0x1),
    free(0x3ff0_00ac, 0x101),
    free(WIFI_CLK_EN, 0xfffc_e030),
    free(0x3ff0_00d0, 0),
    free(0x3ff0_0440, 0x100),
    free(0x3ff0_0468, 0x100),
    free(0x3ff0_05a0, 0),
    // GPIO_SD: the sigma-delta outputs' clock, whose channels no row keeps.
    free(0x3ff4_4f24, 0),
    // The radio's power, which IDF sets before each sleep. No header gives a value at reset.
    free(0x3ff4_50f0, 0),
    free(0x3ff4_6090, 0),
    // RTC_CNTL: wait times, words software keeps, regulators and power domains.
    free(0x3ff4_8024, 0x1416_0a08),
    but(ANA_CONF, 0x0080_0000, 1 << 24, "the audio PLL (APLL)"),
    free(0x3ff4_804c, 0),
    free(0x3ff4_8050, 0),
    free(0x3ff4_8054, 0),
    free(0x3ff4_8058, 0),
    free(0x3ff4_8074, 0x02a0_0000),
    free(0x3ff4_8078, 0),
    free(0x3ff4_807c, 0xa900_2400),
    but(PWC, 0x0001_2925, 0x9000, POWER_DOWN),
    but(DIG_PWC, 0x0015_5550, 0x0008_aaa8, POWER_DOWN),
    but(DIG_ISO, 0xaaaa_5000, 0x4555_a000, "a hold of the pads"),
    free(0x3ff4_80a8, 0),
    free(0x3ff4_80b0, 0),
    free(0x3ff4_80b4, 0),
    free(STORE6, 0),
    free(0x3ff4_80bc, 0),
    free(HOLD_FORCE, 0),
    free(RTC_MEM_CONF, 0),
    free(RTC_MEM_CRC_RES, 0),
    // I2S0, as far as the bootloader's random numbers and IDF's start use it.
    but(0x3ff4_f008, 0x0003_0300, 1 << 4, "sending"),
    free(0x3ff4_f0a4, 0xa),
    free(0x3ff4_f0a8, 0),
    free(0x3ff4_f0ac, 0x4),
    free(0x3ff4_f0b0, 0x0041_0186),
    // The rest of the radio's power.
    free(0x3ff5_ccd4, 0),
    free(0x3ff5_d054, 0),
    // SYSCON: the crystal's divider, REF_TICK's, and the ADC's digital controller.
    free(SYSCLK_CONF, 0x2000),
    free(XTAL_TICK_CONF, 39),
    free(PLL_TICK_CONF, 79),
    but(0x3ff6_6010, 0x007f_8240, 0x3, "a scan"),
    free(0x3ff6_6018, 0x0208_ff08),
    free(0x3ff6_602c, 0x0f0f_0f0f),
    free(0x3ff6_6030, 0x0f0f_0f0f),
    free(0x3ff6_6034, 0x0f0f_0f0f),
    free(0x3ff6_6038, 0x0f0f_0f0f),
    // I2S1, whose clock IDF's start turns to the audio PLL while the block is off.
    free(0x3ff6_d0ac, 0x4),
];

/// `RTC_CNTL_STORE6_REG`, where IDF records why it resets the chip.
pub(crate) const STORE6: u32 = 0x3ff4_80b8;

const POWER_DOWN: &str = "a memory or a power domain turned off";

#[derive(Clone, Debug)]
pub(crate) struct Kept {
    values: [u32; ROWS.len()],
}

fn row(address: u32) -> Option<usize> {
    ROWS.binary_search_by_key(&address, |row| row.address).ok()
}

impl Kept {
    pub(crate) fn new() -> Kept {
        let mut values = [0; ROWS.len()];
        for (value, row) in values.iter_mut().zip(ROWS) {
            *value = row.reset;
        }
        Kept { values }
    }

    /// Resets the registers of the digital core, or with `rtc` those of the RTC domain too.
    pub(crate) fn reset(&mut self, rtc: bool) {
        for (value, row) in self.values.iter_mut().zip(ROWS) {
            if rtc || !RTC_DOMAIN.contains(&row.address) {
                *value = row.reset;
            }
        }
    }

    pub(crate) fn read(&self, address: u32) -> Option<u32> {
        row(address).map(|at| self.values[at])
    }

    /// Sets a register to what the chip itself puts in it.
    pub(crate) fn put(&mut self, address: u32, value: u32) {
        self.values[row(address).expect("a kept register")] = value;
    }

    pub(crate) fn write(&mut self, address: u32, value: u32) -> Option<Result<(), Refused>> {
        let at = row(address)?;
        let (bits, what) = ROWS[at].not;
        if value & bits != 0 {
            return Some(Err(Refused::Setting(super::blocks::part(address), what)));
        }
        self.values[at] = value;
        Some(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_keeps_what_does_nothing_and_refuses_the_rest() {
        assert!(ROWS.is_sorted_by_key(|row| row.address));
        for row in ROWS {
            assert_eq!(row.reset & row.not.0, 0, "{:#x}", row.address);
        }
        let mut kept = Kept::new();
        kept.write(0x3ff4_8050, 7).unwrap().unwrap();
        kept.write(SYSCLK_CONF, 3).unwrap().unwrap();
        kept.reset(false);
        let read = |kept: &Kept| [0x3ff4_8050, SYSCLK_CONF].map(|at| kept.read(at).unwrap());
        assert_eq!(read(&kept), [7, 0x2000]);
        kept.reset(true);
        assert_eq!(read(&kept), [0, 0x2000]);
        assert_eq!(
            kept.write(0x3ff6_6010, 1 << 1).unwrap(),
            Err(Refused::Setting(
                "the ADC's continuous mode, which runs through I2S0 (SYSCON)",
                "a scan"
            ))
        );
        assert_eq!(kept.read(0x3ff4_8854), None);
    }
}
