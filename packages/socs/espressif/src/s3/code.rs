//! The code version the cores' decode tables run on.
//!
//! A core keeps each instruction it decoded with the version [`Code::version`] read then, and
//! runs it again without a fetch while the version holds. So the version moves whenever a word a
//! fetch returned may read differently: a store to a 64-byte line of SRAM or RTC fast memory that
//! a fetch read since the last move, a loader's write, or a change to the MMU table that places
//! the flash. The mask ROM never changes. A move forgets every line, since no kept decode holds
//! from before it.
//!
//! A fetch marks its line in SRAM by its SRAM offset, so a store through the data-bus window
//! finds the line a fetch through the instruction-bus window marked. The marks are derived from
//! the fetches, and a clone keeps them with the version, which only costs a move that no table
//! needed.
//!
//! A copy of a chip may keep the tables its cores built only when the code under them is the
//! code they were built on. The version cannot tell: a rewound chip moves to the same version
//! numbers again over different code, and a store to a line no fetch read moves nothing, so a
//! table may hold that line's new bytes at the old version. So each code also has an id, drawn
//! fresh in the process at every move and every line a fetch marks first. Two codes with one id
//! are copies with no move and no new line since, so a decode kept on one holds on the other.

use std::sync::atomic::{AtomicU64, Ordering};

/// One bit per line.
const LINE: u32 = 64;
const SRAM_LINES: usize = super::soc::SRAM / LINE as usize;
const RTC_LINES: usize =
    (super::soc::RTC_FAST.end - super::soc::RTC_FAST.start) as usize / LINE as usize;

#[derive(Clone, Debug)]
pub(crate) struct Code {
    version: u64,
    id: u64,
    sram: [u64; SRAM_LINES / 64],
    rtc_fast: [u64; RTC_LINES / 64],
    rtc_slow: [u64; RTC_LINES / 64],
}

impl Default for Code {
    fn default() -> Self {
        Code {
            version: 0,
            id: fresh_id(),
            sram: [0; SRAM_LINES / 64],
            rtc_fast: [0; RTC_LINES / 64],
            rtc_slow: [0; RTC_LINES / 64],
        }
    }
}

fn fresh_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn bit(offset: u32) -> (usize, u64) {
    let line = (offset / LINE) as usize;
    (line / 64, 1 << (line % 64))
}

impl Code {
    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    /// Whether a decode kept on `self` holds on `other`.
    pub(crate) fn same(&self, other: &Code) -> bool {
        self.id == other.id
    }

    /// Takes `other`'s id, which a run of equal code in another copy draws differently.
    pub(crate) fn take_id(&mut self, other: &Code) {
        self.id = other.id;
    }

    /// A fetch read the word at SRAM offset `offset`.
    pub(crate) fn fetched_sram(&mut self, offset: u32) {
        let (word, mask) = bit(offset);
        if self.sram[word] & mask == 0 {
            self.sram[word] |= mask;
            self.id = fresh_id();
        }
    }

    /// A fetch read the word at `offset` from the start of RTC fast memory.
    pub(crate) fn fetched_rtc_fast(&mut self, offset: u32) {
        let (word, mask) = bit(offset);
        if self.rtc_fast[word] & mask == 0 {
            self.rtc_fast[word] |= mask;
            self.id = fresh_id();
        }
    }

    /// Whether a fetch read the line of SRAM offset `offset` since the last move.
    #[inline]
    pub(crate) fn fetches_sram(&self, offset: u32) -> bool {
        let (word, mask) = bit(offset);
        self.sram[word] & mask != 0
    }

    /// A store wrote SRAM offset `offset`, inside one word.
    #[inline]
    pub(crate) fn stored_sram(&mut self, offset: u32) {
        let (word, mask) = bit(offset);
        if self.sram[word] & mask != 0 {
            self.moved();
        }
    }

    /// A store wrote `offset` from the start of RTC fast memory, inside one word.
    pub(crate) fn stored_rtc_fast(&mut self, offset: u32) {
        let (word, mask) = bit(offset);
        if self.rtc_fast[word] & mask != 0 {
            self.moved();
        }
    }

    /// As [`Code::fetched_rtc_fast`], in RTC slow memory, which only the classic ESP32 runs code
    /// from.
    pub(crate) fn fetched_rtc_slow(&mut self, offset: u32) {
        let (word, mask) = bit(offset);
        if self.rtc_slow[word] & mask == 0 {
            self.rtc_slow[word] |= mask;
            self.id = fresh_id();
        }
    }

    /// As [`Code::stored_rtc_fast`], in RTC slow memory.
    pub(crate) fn stored_rtc_slow(&mut self, offset: u32) {
        let (word, mask) = bit(offset);
        if self.rtc_slow[word] & mask != 0 {
            self.moved();
        }
    }

    /// Something other than a core's store changed what a fetch can read.
    pub(crate) fn moved(&mut self) {
        self.version += 1;
        self.id = fresh_id();
        self.sram = [0; SRAM_LINES / 64];
        self.rtc_fast = [0; RTC_LINES / 64];
        self.rtc_slow = [0; RTC_LINES / 64];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_moves_the_version_only_on_a_fetched_line() {
        let mut code = Code::default();
        code.fetched_sram(0x100);
        code.stored_sram(0x140);
        assert_eq!(code.version(), 0, "the next line");
        code.stored_sram(0x13c);
        assert_eq!(code.version(), 1, "the fetched line");
        code.stored_sram(0x100);
        assert_eq!(code.version(), 1, "a move forgets every line");
        code.fetched_rtc_fast(0x1ffc);
        code.stored_sram(0x1ffc);
        assert_eq!(code.version(), 1, "SRAM and RTC fast memory are apart");
        code.stored_rtc_fast(0x1fc0);
        assert_eq!(code.version(), 2);
    }

    #[test]
    fn a_copy_has_the_same_code_until_a_move_or_a_line_fetched_first() {
        let mut code = Code::default();
        code.fetched_sram(0x100);
        let copy = code.clone();
        assert!(code.same(&copy));
        code.fetched_sram(0x13c);
        code.stored_sram(0x140);
        assert!(
            code.same(&copy),
            "a line fetched before and a store to no fetched line"
        );
        code.fetched_sram(0x140);
        assert!(!code.same(&copy), "a line fetched first");
        let copy = code.clone();
        code.stored_sram(0x100);
        assert!(!code.same(&copy), "a move");
        assert!(!Code::default().same(&Code::default()), "codes made apart");
    }
}
