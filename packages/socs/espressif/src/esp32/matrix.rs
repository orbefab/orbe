//! The interrupt matrix, which routes each peripheral interrupt source to a CPU interrupt of
//! each CPU, and the four sources software raises by a store.
//!
//! A CPU interrupt is high while any source mapped to it is. A source mapped to one of the CPU's
//! own interrupts drives nothing. IDF maps an unused source to 6, a core timer. The model refuses
//! a map to 14, the NMI.
//!
//! IDF v5.5.5, `components/soc/esp32/include/soc/interrupts.h` and `dport_reg.h`.

use super::blocks::Refused;
use super::buses;

/// `ETS_MAX_INTR_SOURCE`.
const SOURCES: usize = 69;
/// `ETS_TG0_T0_LEVEL_INTR_SOURCE` and `ETS_TG1_T0_LEVEL_INTR_SOURCE`, each with T1's, the
/// watchdog's and the LAC timer's after it.
const TIMER_GROUPS: [u32; 2] = [14, 18];
/// `ETS_GPIO_INTR_SOURCE`, which each CPU has its own of.
const GPIO: u32 = 22;
/// `ETS_FROM_CPU_INTR0_SOURCE` and the three after it.
const FROM_CPU_SOURCE: u32 = 24;
/// `ETS_UART0_INTR_SOURCE` and the two after it.
const UART: u32 = 34;
/// `ETS_LEDC_INTR_SOURCE`.
const LEDC: u32 = 43;
/// `ETS_RTC_CORE_INTR_SOURCE`.
const RTC_CORE: u32 = 46;
/// `ETS_RMT_INTR_SOURCE` and `ETS_PCNT_INTR_SOURCE`.
const RMT: u32 = 47;
const PCNT: u32 = 48;
/// `ETS_I2C_EXT0_INTR_SOURCE` and the one after it.
const I2C: u32 = 49;
/// `ETS_SPI2_INTR_SOURCE` and SPI3's.
const SPI: u32 = 30;

/// `DPORT_CPU_INTR_FROM_CPU_0_REG` to `3`.
const FROM_CPU: std::ops::Range<u32> = 0x0dc..0x0ec;
/// `DPORT_PRO_INTR_STATUS_0_REG` to `2`, then the APP CPU's.
const STATUS: std::ops::Range<u32> = 0x0ec..0x104;
/// `DPORT_PRO_MAC_INTR_MAP_REG` on, then the APP CPU's.
const MAPS: std::ops::Range<u32> = 0x104..0x104 + 2 * MAP;
const MAP: u32 = 4 * SOURCES as u32;

const NMI: u32 = 14;
/// The CPU interrupts the core raises itself: 6, 15 and 16 its timers, 7 and 29 software, and 11
/// profiling.
const INTERNAL: u32 = 1 << 6 | 1 << 7 | 1 << 11 | 1 << 15 | 1 << 16 | 1 << 29;

/// The levels of the sources the model has.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Levels {
    /// Each timer group's lines: T0, T1, the watchdog and the LAC timer.
    pub(crate) timers: [u32; 2],
    /// The pins' line for each CPU.
    pub(crate) gpio: [bool; 2],
    pub(crate) uarts: [bool; 3],
    pub(crate) ledc: bool,
    pub(crate) rtc: bool,
    pub(crate) rmt: bool,
    pub(crate) pcnt: bool,
    pub(crate) buses: buses::Lines,
}

#[derive(Clone, Debug)]
pub(crate) struct Matrix {
    maps: [[u8; SOURCES]; 2],
    from_cpu: u32,
}

impl Default for Matrix {
    fn default() -> Matrix {
        Matrix {
            maps: [[16; SOURCES]; 2],
            from_cpu: 0,
        }
    }
}

impl Matrix {
    /// Bit `n` is source `n`'s level for CPU `core`.
    fn sources(&self, core: usize, levels: &Levels) -> u128 {
        let mut sources = u128::from(self.from_cpu) << FROM_CPU_SOURCE;
        for (lines, first) in levels.timers.into_iter().zip(TIMER_GROUPS) {
            sources |= u128::from(lines) << first;
        }
        sources |= u128::from(levels.gpio[core]) << GPIO;
        for (index, line) in levels.uarts.into_iter().enumerate() {
            sources |= u128::from(line) << (UART + index as u32);
        }
        for (line, source) in [
            (levels.ledc, LEDC),
            (levels.rtc, RTC_CORE),
            (levels.rmt, RMT),
            (levels.pcnt, PCNT),
            (levels.buses.i2c[0], I2C),
            (levels.buses.i2c[1], I2C + 1),
            (levels.buses.spi[0], SPI),
            (levels.buses.spi[1], SPI + 1),
        ] {
            sources |= u128::from(line) << source;
        }
        sources
    }

    /// The CPU interrupts that are high on CPU `core`.
    pub(crate) fn lines(&self, core: usize, levels: &Levels) -> u32 {
        let mut sources = self.sources(core, levels);
        let mut lines = 0;
        while sources != 0 {
            lines |= 1 << self.maps[core][sources.trailing_zeros() as usize];
            sources &= sources - 1;
        }
        lines & !INTERNAL
    }

    pub(crate) fn read(&self, offset: u32, levels: &Levels) -> Option<u32> {
        if FROM_CPU.contains(&offset) {
            return Some(self.from_cpu >> ((offset - FROM_CPU.start) / 4) & 1);
        }
        if STATUS.contains(&offset) {
            let word = (offset - STATUS.start) / 4;
            let sources = self.sources(word as usize / 3, levels);
            return Some((sources >> (32 * (word % 3))) as u32);
        }
        let at = offset.checked_sub(MAPS.start)? as usize / 4;
        let map = self.maps.get(at / SOURCES)?;
        Some(map[at % SOURCES].into())
    }

    pub(crate) fn write(&mut self, offset: u32, value: u32) -> Option<Result<(), Refused>> {
        if FROM_CPU.contains(&offset) {
            let bit = (offset - FROM_CPU.start) / 4;
            self.from_cpu = self.from_cpu & !(1 << bit) | (value & 1) << bit;
            return Some(Ok(()));
        }
        if !MAPS.contains(&offset) {
            return None;
        }
        if value & 0x1f == NMI {
            let what = "a source mapped to the NMI";
            return Some(Err(Refused::Setting("the interrupt matrix", what)));
        }
        let at = (offset - MAPS.start) as usize / 4;
        self.maps[at / SOURCES][at % SOURCES] = (value & 0x1f) as u8;
        Some(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_cpu_has_its_own_map_and_pin_line() {
        let mut matrix = Matrix::default();
        let mut write = |offset, value| matrix.write(offset, value).unwrap();
        write(0x104 + 4 * GPIO, 3).unwrap();
        write(0x218 + 4 * GPIO, 4).unwrap();
        write(0x218 + 4 * (TIMER_GROUPS[1] + 3), 9).unwrap();
        write(0x0e0, 1).unwrap();
        write(0x104 + 4 * (FROM_CPU_SOURCE + 1), 31).unwrap();
        assert!(write(0x104, NMI).is_err());
        let levels = Levels {
            timers: [0, 1 << 3],
            gpio: [false, true],
            ..Levels::default()
        };
        assert_eq!(matrix.lines(0, &levels), 1 << 31, "16 is the core's own");
        assert_eq!(matrix.lines(1, &levels), 1 << 4 | 1 << 9);
        let status = 1 << 21 | 1 << 25;
        assert_eq!(matrix.read(0x0ec, &levels), Some(status));
        assert_eq!(matrix.read(0x0f8, &levels), Some(status | 1 << GPIO));
        assert_eq!(matrix.read(0x104 + 4 * GPIO, &levels), Some(3));
        assert_eq!(matrix.read(0x32c, &levels), None);
    }
}
