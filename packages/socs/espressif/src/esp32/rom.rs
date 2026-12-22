//! The mask ROM, from the ROM ELF Espressif publishes for each chip revision.
//!
//! The ELF holds each of the ROM's `.data` sections at its RAM address only. The chip holds
//! those bytes in ROM, and its reset code copies them to RAM through a table of start, end,
//! source and a flag. The loader puts the bytes back at their sources through that same table,
//! whose own bounds are two words of the reset vector's literals. The Bluetooth controller
//! copies its own `.data` later, from the address in `_data_start_btdm_rom`.
//!
//! Each CPU has a ROM of its own, and the ELF is the PRO CPU's. The two differ in where they keep
//! what is private to a CPU. The ELF places the APP CPU's sections, from `_data_start_gpio_app` to
//! `__stack_app`, [`APP_SHIFT`] above the PRO CPU's. `esp32.rom.ld` names one variable twice at
//! that distance, `g_ticks_per_us_pro` and `g_ticks_per_us_app`. So the APP CPU reads each of the
//! ROM's addresses in the PRO CPU's part that much higher.

use orbe_xtensa::Width;

use object::LittleEndian as Le;
use object::elf::{FileHeader32, SHT_PROGBITS};
use object::read::elf::{FileHeader, SectionHeader};

use super::memory::{DRAM, DROM, ROM};
use crate::s3::CoreId;
use crate::s3::fixed::Fixed;

/// The words of the reset vector that hold where the table of `.data` starts and ends.
const TABLE: [u32; 2] = [0x4000_0424, 0x4000_0428];
/// `_data_start_btdm_rom`, and the RAM range its bytes go to. Both ROMs have it here.
const BTDM_SOURCE: u32 = 0x4000_d4f4;
const BTDM_DATA: std::ops::Range<u32> = 0x3ffa_e6e0..0x3ffa_ff10;

/// The PRO CPU's private part of SRAM, from `_data_start_gpio_pro` to `__stack`, which is one past
/// its end.
const PRO_PRIVATE: std::ops::RangeInclusive<u32> = 0x3ffe_0010..=0x3ffe_3f20;
const APP_SHIFT: u32 = 0x3f10;

/// The code part, then the data part.
#[derive(Clone, Debug)]
pub(crate) struct Rom(Fixed);

const CODE_LEN: usize = (ROM.end - ROM.start) as usize;
const LEN: usize = CODE_LEN + (DROM.end - DROM.start) as usize;

/// The offset in [`Rom`] of `len` bytes at `addr`.
fn offset(addr: u32, len: usize) -> Option<usize> {
    let (at, end) = if ROM.contains(&addr) {
        ((addr - ROM.start) as usize, CODE_LEN)
    } else if DROM.contains(&addr) {
        ((addr - DROM.start) as usize + CODE_LEN, LEN)
    } else {
        return None;
    };
    (len <= end - at).then_some(at)
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

impl Rom {
    /// Reads the ROM ELF, or names what it lacks.
    pub(crate) fn from_elf(elf: &[u8]) -> Result<Rom, String> {
        let bad = |_| "the ROM is not a complete 32-bit little-endian ELF".to_string();
        let header = FileHeader32::<Le>::parse(elf).map_err(bad)?;
        header.endian().map_err(bad)?;
        let mut rom = vec![0u8; LEN];
        let mut ram = vec![0u8; (DRAM.end - DRAM.start) as usize];
        for section in header.section_headers(Le, elf).map_err(bad)? {
            let (addr, size) = (section.sh_addr(Le), section.sh_size(Le) as usize);
            if section.sh_type(Le) != SHT_PROGBITS || size == 0 {
                continue;
            }
            let bytes = section.data(Le, elf).map_err(bad)?;
            if let Some(at) = offset(addr, size) {
                rom[at..at + size].copy_from_slice(bytes);
            } else if DRAM.contains(&addr) && size <= (DRAM.end - addr) as usize {
                let at = (addr - DRAM.start) as usize;
                ram[at..at + size].copy_from_slice(bytes);
            }
        }
        let rom_word = |rom: &[u8], addr| offset(addr, 4).map(|at| word(rom, at));
        let [start, end] = TABLE.map(|at| rom_word(&rom, at).unwrap_or(0));
        if offset(start, 16).is_none() || end <= start || !(end - start).is_multiple_of(16) {
            return Err("the ROM's reset vector names no table of its data".into());
        }
        let mut moves = Vec::new();
        for entry in (start..end).step_by(16) {
            let [from, to, source] = [0, 4, 8].map(|k| rom_word(&rom, entry + k).unwrap_or(0));
            moves.push((from..to, source));
        }
        moves.push((BTDM_DATA, rom_word(&rom, BTDM_SOURCE).unwrap_or(0)));
        for (range, source) in moves {
            let len = range.len();
            if len == 0 {
                continue;
            }
            let from = range.start.wrapping_sub(DRAM.start) as usize;
            let (Some(at), Some(bytes)) = (offset(source, len), ram.get(from..from + len)) else {
                return Err(format!("the ROM copies its data from {source:#010x}"));
            };
            rom[at..at + len].copy_from_slice(bytes);
        }
        Ok(Rom(rom.into()))
    }

    /// A ROM of zeros, for a test that runs its own code.
    #[cfg(test)]
    pub(crate) fn blank() -> Rom {
        Rom(vec![0; LEN].into())
    }

    /// A ROM with `code` at the reset vector.
    #[cfg(test)]
    pub(crate) fn with_reset_code(code: &[u8]) -> Rom {
        let mut rom = vec![0; LEN];
        rom[0x400..0x400 + code.len()].copy_from_slice(code);
        Rom(rom.into())
    }

    /// What `core` loads at `addr`.
    pub(crate) fn load(&self, core: CoreId, addr: u32, width: Width) -> Option<u32> {
        let value = self.read(addr, width)?;
        let private = core == CoreId::App && width == Width::Word && PRO_PRIVATE.contains(&value);
        Some(value + if private { APP_SHIFT } else { 0 })
    }

    pub(crate) fn read(&self, addr: u32, width: Width) -> Option<u32> {
        let len = width.bytes() as usize;
        let at = offset(addr, len)?;
        let bytes = &self.0[at..at + len];
        Some(
            bytes
                .iter()
                .rev()
                .fold(0, |value, &byte| (value << 8) | u32::from(byte)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_cpu_reads_its_own_private_addresses() {
        let mut code = 0x3ffe_01e0u32.to_le_bytes().to_vec();
        code.extend(0x3ffa_e020u32.to_le_bytes());
        let rom = Rom::with_reset_code(&code);
        let load = |core, addr| rom.load(core, addr, Width::Word).unwrap();
        assert_eq!(load(CoreId::Pro, 0x4000_0400), 0x3ffe_01e0);
        assert_eq!(load(CoreId::App, 0x4000_0400), 0x3ffe_40f0);
        assert_eq!(load(CoreId::App, 0x4000_0404), 0x3ffa_e020);
    }

    #[test]
    fn a_file_that_is_no_rom_is_named() {
        let refusal = |file: &[u8]| Rom::from_elf(file).unwrap_err();
        let not_elf = "the ROM is not a complete 32-bit little-endian ELF";
        assert_eq!(refusal(b"MZ"), not_elf);
        let mut empty = vec![0u8; 52];
        empty[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        assert_eq!(
            refusal(&empty),
            "the ROM's reset vector names no table of its data"
        );
    }
}
