//! Registers that hold what a store left and change nothing the model shows: power and wait
//! times of the RTC, clock gates of the memories, the ADC settings the bootloader feeds the
//! random number generator with, and the words software keeps in the RTC controller.
//!
//! Each has the bits that would change something the model does not show. A store that sets one
//! of them ends the run.
//!
//! IDF v5.5.5, `components/soc/esp32/register/soc/{dport,rtc_cntl,sens,syscon,i2s}_reg.h`.

use super::blocks::Refused;

/// `RTC_CNTL_DIG_PWC_REG`, with `RTC_CNTL_DG_WRAP_PD_EN`, which a deep sleep sets, in bit 31.
pub(crate) const DIG_PWC: u32 = 0x3ff4_8084;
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
    // RTC_CNTL: wait times, words software keeps, regulators and power domains, and what a sleep
    // or the ULP coprocessor starts from.
    free(0x3ff4_8004, 0),
    free(0x3ff4_8008, 0),
    free(0x3ff4_801c, 0x2814_0403),
    free(0x3ff4_8024, 0x1416_0a08),
    free(0x3ff4_8028, 0x1020_0a08),
    free(0x3ff4_802c, 0x1214_8001),
    free(0x3ff4_8030, 0x0080_0000),
    free(0x3ff4_8038, 0x6000),
    free(0x3ff4_804c, 0),
    free(0x3ff4_8050, 0),
    free(0x3ff4_8054, 0),
    free(0x3ff4_8058, 0),
    free(0x3ff4_8060, 0),
    free(0x3ff4_8064, 0),
    free(0x3ff4_8074, 0x02a0_0000),
    free(0x3ff4_8078, 0),
    free(0x3ff4_807c, 0xa900_2400),
    but(0x3ff4_8080, 0x0001_2925, 0x9000, POWER_DOWN),
    but(DIG_PWC, 0x0015_5550, 0x0008_aaa8, POWER_DOWN),
    but(0x3ff4_8088, 0xaaaa_5000, 0x4555_a000, "a hold of the pads"),
    free(0x3ff4_80a8, 0),
    free(0x3ff4_80b0, 0),
    free(0x3ff4_80b4, 0),
    free(0x3ff4_80b8, 0),
    free(0x3ff4_80bc, 0),
    but(0x3ff4_80c8, 0, 0x0003_ffff, "a hold of the pads"),
    free(0x3ff4_80d4, 0x13ff_0000),
    // The ROM's check of RTC memory, `set_rtc_memory_crc`, which IDF starts on the way into a deep
    // sleep alone.
    but(0x3ff4_8100, 0, u32::MAX, "a deep sleep"),
    // SENS, where a conversion starts at registers no row keeps.
    free(0x3ff4_8800, 0x0007_0902),
    free(0x3ff4_880c, 0x0020_000a),
    but(0x3ff4_882c, 0xf, 0x300, "the ULP coprocessor"),
    free(0x3ff4_8890, 0x0007_0902),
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
    but(
        0x3ff6_6010,
        0x007f_8240,
        0x3,
        "a scan of the digital controller",
    ),
    free(0x3ff6_6018, 0x0208_ff08),
    free(0x3ff6_602c, 0x0f0f_0f0f),
    free(0x3ff6_6030, 0x0f0f_0f0f),
    free(0x3ff6_6034, 0x0f0f_0f0f),
    free(0x3ff6_6038, 0x0f0f_0f0f),
    // I2S1, whose clock IDF's start turns to the audio PLL while the block is off.
    free(0x3ff6_d0ac, 0x4),
];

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
            kept.write(0x3ff4_882c, 1 << 9).unwrap(),
            Err(Refused::Setting("the ADC (SENS)", "the ULP coprocessor"))
        );
        assert_eq!(kept.read(0x3ff4_8854), None);
    }
}
