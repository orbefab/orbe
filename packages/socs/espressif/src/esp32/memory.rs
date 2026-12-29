//! The classic ESP32's memory map: the mask ROM, 520 KB of SRAM and the two RTC memories.
//!
//! SRAM has three banks. SRAM0, 192 KB, is on the instruction bus at `0x4007_0000`. SRAM1,
//! 128 KB, is on both buses, at `0x3ffe_0000` for data and at `0x400a_0000` for instructions,
//! where its words run in the opposite order: the first data word is the last instruction word.
//! SRAM2, 200 KB, is on the data bus at `0x3ffa_e000`. The two caches keep their lines in the
//! first 64 KB of SRAM0. The model reads the flash with no cache, so that memory stays free.
//!
//! RTC fast memory, 8 KB, is at `0x3ff8_0000` and `0x400c_0000`, and only the PRO CPU reaches
//! it. RTC slow memory, 8 KB, is at `0x5000_0000`. The ROM, 448 KB at `0x4000_0000`, has a
//! second part of 64 KB for data at `0x3ff9_0000`.
//!
//! ESP32 Technical Reference Manual v5.5, chapter 3, and IDF v5.5.5,
//! `components/soc/esp32/include/soc/soc.h`.

use std::ops::Range;

use orbe_xtensa::{PagedRam, Width};

use super::rom::Rom;
use crate::s3::CoreId;
use crate::s3::code::Code;

pub(crate) const ROM: Range<u32> = 0x4000_0000..0x4007_0000;
pub(crate) const DROM: Range<u32> = 0x3ff9_0000..0x3ffa_0000;
pub(crate) const RTC_FAST_DATA: Range<u32> = 0x3ff8_0000..0x3ff8_2000;
pub(crate) const RTC_FAST_CODE: Range<u32> = 0x400c_0000..0x400c_2000;
pub(crate) const RTC_SLOW: Range<u32> = 0x5000_0000..0x5000_2000;
/// SRAM2 and SRAM1 on the data bus.
pub(crate) const DRAM: Range<u32> = 0x3ffa_e000..0x4000_0000;
const SRAM0: Range<u32> = 0x4007_0000..0x400a_0000;
const SRAM1_DATA: u32 = 0x3ffe_0000;
const SRAM1_CODE: Range<u32> = 0x400a_0000..0x400c_0000;
/// The bytes of SRAM1.
const SRAM1: u32 = 0x2_0000;
/// Where each bank starts in the one array the model keeps them in. SRAM0 and SRAM1, which hold
/// code, come first.
const SRAM1_AT: u32 = 0x3_0000;
const SRAM2_AT: u32 = SRAM1_AT + SRAM1;
pub(crate) const SRAM_LEN: usize = 520 * 1024;

/// A place in one of the memories.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// An offset in the SRAM array.
    Sram(u32),
    /// An offset in RTC fast memory.
    RtcFast(u32),
    /// An offset in RTC slow memory.
    RtcSlow(u32),
}

/// The place `addr` names, unless it is in the ROM or no memory.
#[inline]
pub(crate) fn place(addr: u32) -> Option<Place> {
    if DRAM.contains(&addr) {
        return Some(Place::Sram(if addr >= SRAM1_DATA {
            addr - SRAM1_DATA + SRAM1_AT
        } else {
            addr - DRAM.start + SRAM2_AT
        }));
    }
    if SRAM0.contains(&addr) {
        return Some(Place::Sram(addr - SRAM0.start));
    }
    if SRAM1_CODE.contains(&addr) {
        // The core only brings whole aligned words here.
        let from_end = SRAM1 - 4 - ((addr - SRAM1_CODE.start) & !3);
        return Some(Place::Sram(SRAM1_AT + from_end + (addr & 3)));
    }
    for window in [RTC_FAST_DATA, RTC_FAST_CODE] {
        if window.contains(&addr) {
            return Some(Place::RtcFast(addr - window.start));
        }
    }
    RTC_SLOW
        .contains(&addr)
        .then(|| Place::RtcSlow(addr - RTC_SLOW.start))
}

/// The instruction bus, where only an aligned word load or store goes: the ROM, SRAM0, SRAM1's
/// code window, RTC fast memory's, and the flash code window.
pub(crate) fn on_instruction_bus(addr: u32) -> bool {
    (ROM.start..0x4040_0000).contains(&addr)
}

/// The ROM, the RAMs, and the code version the cores' decode tables run on.
#[derive(Clone, Debug)]
pub(crate) struct Memory {
    rom: Rom,
    sram: PagedRam,
    rtc_fast: PagedRam,
    rtc_slow: PagedRam,
    pub(crate) code: Code,
}

impl Memory {
    pub(crate) fn new(rom: Rom) -> Memory {
        Memory {
            rom,
            sram: PagedRam::new(0, SRAM_LEN),
            rtc_fast: PagedRam::new(0, 0x2000),
            rtc_slow: PagedRam::new(0, 0x2000),
            code: Code::default(),
        }
    }

    pub(crate) fn rom_image(&self) -> &Rom {
        &self.rom
    }

    /// What `core` loads from the ROM at `addr`, or `None` outside it.
    pub(crate) fn rom(&self, core: CoreId, addr: u32, width: Width) -> Option<u32> {
        self.rom.load(core, addr, width)
    }

    /// The ROM's code at `addr`, which both CPUs have the same.
    pub(crate) fn rom_code(&self, addr: u32) -> Option<u32> {
        self.rom.read(addr, Width::Word)
    }

    #[inline]
    pub(crate) fn read(&self, place: Place, width: Width) -> u32 {
        match place {
            Place::Sram(at) => self.sram.read(at, width),
            Place::RtcFast(at) => self.rtc_fast.read(at, width),
            Place::RtcSlow(at) => self.rtc_slow.read(at, width),
        }
    }

    /// The word a fetch reads, whose line a later store then finds marked.
    pub(crate) fn fetch(&mut self, place: Place) -> Option<u32> {
        match place {
            Place::Sram(at) if at < SRAM2_AT => self.code.fetched_sram(at),
            Place::RtcFast(at) => self.code.fetched_rtc_fast(at),
            Place::RtcSlow(at) => self.code.fetched_rtc_slow(at),
            Place::Sram(_) => return None,
        }
        Some(self.read(place, Width::Word))
    }

    pub(crate) fn sram(&self) -> &PagedRam {
        &self.sram
    }

    pub(crate) fn sram_mut(&mut self) -> &mut PagedRam {
        &mut self.sram
    }

    /// Whether a fetch read the line at `at` in SRAM since the code last moved.
    #[inline]
    pub(crate) fn fetches(&self, at: u32) -> bool {
        at < SRAM2_AT && self.code.fetches_sram(at)
    }

    #[inline]
    pub(crate) fn write(&mut self, place: Place, width: Width, value: u32) {
        match place {
            Place::Sram(at) => {
                self.sram.write(at, width, value);
                if at < SRAM2_AT {
                    self.code.stored_sram(at);
                }
            }
            Place::RtcFast(at) => {
                self.rtc_fast.write(at, width, value);
                self.code.stored_rtc_fast(at);
            }
            Place::RtcSlow(at) => {
                self.rtc_slow.write(at, width, value);
                self.code.stored_rtc_slow(at);
            }
        }
    }

    /// Clears each memory that lost its power. The chip's SRAM then holds nothing a program may
    /// count on, and the model has it all 0.
    pub(crate) fn clear_after_sleep(&mut self, sram: bool, fast: bool, slow: bool) {
        if sram {
            self.sram = PagedRam::new(0, SRAM_LEN);
        }
        if fast {
            self.rtc_fast = PagedRam::new(0, 0x2000);
        }
        if slow {
            self.rtc_slow = PagedRam::new(0, 0x2000);
        }
        self.code.moved();
    }

    /// The CRC-32 of `len` bytes of RTC fast memory from offset `at`, which goes round at its end.
    pub(crate) fn rtc_fast_crc(&self, at: u32, len: u32) -> u32 {
        let words = (0..len / 4).map(|word| (at + 4 * word) % 0x2000);
        !words.fold(u32::MAX, |crc, at| {
            let crc = crc ^ self.rtc_fast.read(at, Width::Word);
            (0..32).fold(crc, |crc, _| {
                crc >> 1 ^ if crc & 1 != 0 { 0xedb8_8320 } else { 0 }
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sram1_runs_the_other_way_on_the_instruction_bus() {
        assert_eq!(place(0x3ffe_0000), place(0x400b_fffc));
        assert_eq!(place(0x3fff_fffc), place(0x400a_0000));
        assert_eq!(place(0x3fff_fff8), place(0x400a_0004));
        assert_eq!(place(0x3ffd_fffc), Some(Place::Sram(SRAM_LEN as u32 - 4)));
        assert_eq!(place(0x3ffa_dffc), None);
        assert_eq!(place(0x3ff8_1ffc), place(0x400c_1ffc));
    }

    #[test]
    fn a_store_through_the_data_bus_moves_the_code_a_fetch_read() {
        let mut memory = Memory::new(Rom::blank());
        let (data, code) = (place(0x3ffe_0000).unwrap(), place(0x400b_fffc).unwrap());
        memory.write(data, Width::Word, 1);
        let before = memory.code.version();
        assert_eq!(memory.fetch(code), Some(1));
        memory.write(data, Width::Byte, 2);
        assert_ne!(memory.code.version(), before);
        assert_eq!(memory.fetch(code), Some(2));
        assert_eq!(memory.fetch(place(0x3ffb_0000).unwrap()), None, "SRAM2");
        let slow = place(0x5000_0000).unwrap();
        memory.write(slow, Width::Word, 3);
        let before = memory.code.version();
        assert_eq!(memory.fetch(slow), Some(3));
        memory.write(slow, Width::Word, 4);
        assert_ne!(memory.code.version(), before);
    }

    /// The check value of CRC-32, of the bytes "1234", and memories that kept their power or not.
    #[test]
    fn rtc_fast_memory_has_a_crc_and_each_memory_goes_with_its_power() {
        let mut memory = Memory::new(Rom::blank());
        let places = [0x3ffb_0000, 0x3ff8_0000, 0x5000_0000].map(|at| place(at).unwrap());
        for at in places {
            memory.write(at, Width::Word, 0x3433_3231);
        }
        assert_eq!(memory.rtc_fast_crc(0, 4), 0x9be3_e0a3);
        assert_ne!(memory.rtc_fast_crc(0, 8), 0x9be3_e0a3);
        memory.clear_after_sleep(true, false, false);
        let read = |memory: &Memory| places.map(|at| memory.read(at, Width::Word));
        assert_eq!(read(&memory), [0, 0x3433_3231, 0x3433_3231]);
        memory.clear_after_sleep(false, true, true);
        assert_eq!(read(&memory), [0; 3]);
    }
}
