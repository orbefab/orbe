//! The eFuses of a chip as it leaves the factory, for the two revisions the model runs.
//!
//! A chip's revision is three bits: `CHIP_VER_REV1` and `CHIP_VER_REV2` in block 0, and bit 31
//! of `SYSCON_DATE_REG`, which is not an eFuse. The model burns those, the package, a MAC address,
//! `CK8M_FREQ`, `ADC_VREF` and `CONSOLE_DEBUG_DISABLE`, and leaves every other bit 0. So the flash
//! is on its default pins, both CPUs run, and no key or custom MAC is there. The ROM finds
//! the crystal's rate from `CK8M_FREQ`, the 8 MHz oscillator's rate in 100 kHz. The model holds the
//! rate it runs that oscillator at, and the nominal reference voltage of the ADC, where a real chip
//! holds what its factory measured. It holds no two points of the ADC, as most chips do. The last one
//! keeps the ROM's BASIC away, as in the summary IDF's `espefuse` page shows.
//!
//! A read command changes nothing the registers show. Its bit stays set for [`READ_TIME`], since
//! the ROM of revision 3 resets the chip unless it sees the bit set once and clear later. The
//! model refuses a burn.
//!
//! IDF v5.5.5, `components/soc/esp32/register/soc/efuse_reg.h`,
//! `components/hal/esp32/efuse_hal.c` and `components/efuse/esp32/esp_efuse_table.csv`.

use super::blocks::Refused;
use super::timers::FAST_HZ;
use crate::s3::{TICK_HZ, Tick};

pub(crate) const BASE: u32 = 0x3ff5_a000;
/// `SYSCON_DATE_REG`.
pub(crate) const SYSCON_DATE: u32 = 0x3ff6_607c;
const SYSCON_DATE_RESET: u32 = 0x1604_2000;

const CLK: u32 = 0xf8;
const CONF: u32 = 0xfc;
const CMD: u32 = 0x104;
const READ_CMD: u32 = 1 << 0;
/// `EFUSE_DATE_REG`, which that ROM clears.
const DATE: u32 = 0x1fc;
/// How long a read command takes: 1 us. No source gives the chip's.
const READ_TIME: u64 = TICK_HZ / 1_000_000;

/// `EFUSE_RD_CHIP_VER_REV1` in `EFUSE_BLK0_RDATA3_REG`.
const REV1: u32 = 1 << 15;
/// `EFUSE_RD_CHIP_VER_PKG`, 1 for the ESP32-D0WD's QFN 5x5.
const PACKAGE_SHIFT: u32 = 9;
/// `EFUSE_RD_CHIP_VER_REV2` in `EFUSE_BLK0_RDATA5_REG`.
const REV2: u32 = 1 << 20;

/// The ADC's reference voltage.
pub(crate) const VREF_MV: u32 = 1100;
/// `EFUSE_RD_ADC_VREF` in `EFUSE_BLK0_RDATA4_REG`: how far the reference lies from 1100 mV in steps
/// of 7 mV, with the sign in its top bit. All zeros would say that nothing was burned, so this is
/// a step of 0 with the sign set.
const ADC_VREF: u32 = 0x10 << 8;

/// `EFUSE_RD_CONSOLE_DEBUG_DISABLE` in `EFUSE_BLK0_RDATA6_REG`.
const CONSOLE_DEBUG_DISABLE: u32 = 1 << 2;

/// The MAC address of a chip whose host gives none. It is locally administered, so it is nobody's.
const MAC: [u8; 6] = [0x02, 0x00, 0x00, 0x00, 0x00, 0x01];

/// The revision of the chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Revision {
    /// Revision 1.0, an ESP32-D0WDQ6, which carries the ROM of revision 0.
    V1,
    /// Revision 3.0, an ESP32-D0WD-V3.
    V3,
}

/// The CRC-8 of the MAC address that block 0 holds, `esp_rom_efuse_mac_address_crc8`.
fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |crc, byte| {
        (0..8).fold(crc ^ byte, |crc, _| {
            crc >> 1 ^ if crc & 1 != 0 { 0x8c } else { 0 }
        })
    })
}

#[derive(Clone, Debug)]
pub(crate) struct Efuse {
    revision: Revision,
    /// The MAC address its factory burned.
    pub(crate) mac: [u8; 6],
    clk: u32,
    conf: u32,
    date: u32,
    /// When the last read command is done.
    done: Tick,
}

impl Efuse {
    pub(crate) fn new(revision: Revision) -> Efuse {
        Efuse {
            revision,
            mac: MAC,
            clk: 0x4052,
            conf: 0x1_0000,
            date: 0x1604_2600,
            done: Tick(0),
        }
    }

    /// A reset of the digital core, which changes nothing burned.
    pub(crate) fn reset(&mut self) {
        *self = Efuse {
            mac: self.mac,
            ..Efuse::new(self.revision)
        };
    }

    pub(crate) fn revision(&self) -> Revision {
        self.revision
    }

    pub(crate) fn syscon_date(&self) -> u32 {
        match self.revision {
            Revision::V1 => SYSCON_DATE_RESET,
            Revision::V3 => SYSCON_DATE_RESET | 1 << 31,
        }
    }

    pub(crate) fn read(&self, now: Tick, offset: u32) -> Option<u32> {
        let v3 = self.revision == Revision::V3;
        let [a, b, c, d, e, f] = self.mac;
        Some(match offset {
            0x04 => u32::from_be_bytes([c, d, e, f]),
            0x08 => u32::from_be_bytes([0, crc8(&self.mac), a, b]),
            0x0c => REV1 | u32::from(v3) << PACKAGE_SHIFT,
            0x14 => u32::from(v3) * REV2,
            0x10 => ADC_VREF | (FAST_HZ / 100_000) as u32,
            0x18 => CONSOLE_DEBUG_DISABLE,
            // The rest of block 0, and blocks 1 to 3.
            0x00..0x18 | 0x38..0x98 => 0,
            CLK => self.clk,
            CONF => self.conf,
            CMD => u32::from(now < self.done) * READ_CMD,
            DATE => self.date,
            _ => return None,
        })
    }

    pub(crate) fn write(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
    ) -> Option<Result<(), Refused>> {
        match offset {
            CLK => self.clk = value,
            CONF => self.conf = value,
            CMD if value & !READ_CMD != 0 => {
                return Some(Err(Refused::Setting("the eFuses", "a burn")));
            }
            CMD if value != 0 => self.done = Tick(now.0 + READ_TIME),
            CMD => {}
            DATE => self.date = value,
            _ => return None,
        }
        Some(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_revision_is_its_three_bits() {
        let bits = |revision| {
            let efuse = Efuse::new(revision);
            [
                efuse.read(Tick(0), 0x0c).unwrap() & REV1 != 0,
                efuse.read(Tick(0), 0x14).unwrap() & REV2 != 0,
                efuse.syscon_date() >> 31 != 0,
            ]
        };
        assert_eq!(bits(Revision::V1), [true, false, false]);
        assert_eq!(bits(Revision::V3), [true; 3]);
    }

    #[test]
    fn the_mac_carries_its_crc_and_a_burn_is_refused() {
        // The check value of CRC-8/MAXIM-DOW.
        assert_eq!(crc8(b"123456789"), 0xa1);
        let mut efuse = Efuse::new(Revision::V3);
        assert_eq!(efuse.read(Tick(0), 0x04), Some(1));
        assert_eq!(efuse.read(Tick(0), 0x08).unwrap() & 0xffff, 0x0200);
        efuse.write(Tick(0), CMD, READ_CMD).unwrap().unwrap();
        assert_eq!(efuse.read(Tick(READ_TIME - 1), CMD), Some(READ_CMD));
        assert_eq!(efuse.read(Tick(READ_TIME), CMD), Some(0));
        assert!(efuse.write(Tick(0), CMD, 2).unwrap().is_err());
        assert!(efuse.write(Tick(0), 0x1c, 1).is_none());
    }
}
