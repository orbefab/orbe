//! The instruction cache in front of flash and PSRAM, which the chip runs from the first
//! instruction-bus access to a PSRAM page on.
//!
//! The ESP32-S3 instruction cache is 16 KB or 32 KB, 4-way or 8-way, with 16-byte or 32-byte
//! lines, as `EXTMEM_ICACHE_CTRL_REG` sets (IDF v5.5.5 `extmem_reg.h` lines 371–392, and
//! `esp32s3/rom/cache.h`, `MIN_ICACHE_WAYS = 4`, `MAX_ICACHE_WAYS = 8`), except that a 32 KB cache
//! has no 16-byte lines (TRM v1.8 §4.3.3.2). It is read-only, and it
//! reads external memory through the MMU on a miss, so a store the data cache still holds is not
//! seen until the data cache writes it back. Its lines are found by virtual address:
//! `EXTMEM_ICACHE_SYNC_ADDR_REG` takes "the start virtual address" (`extmem_reg.h` line 537),
//! so a line keeps its bytes across an MMU change until the cache drops it.
//!
//! The model keeps each line's bytes, so a line runs what it was filled with until it is evicted
//! or invalidated, as on the chip. Replacement is a tree pseudo-LRU over the set's ways. The
//! sheet does not name the policy, and no board measurement has settled it. Each line keeps the
//! cycle its PSRAM fill started, so a fetch from a line still filling waits for its word.

use super::psram::PsramTiming;

/// `EXTMEM` offsets (`extmem_reg.h` lines 371, 521, 536 and 546).
pub(crate) const EXTMEM_ICACHE_CTRL: u32 = 0x60;
pub(crate) const EXTMEM_ICACHE_SYNC_CTRL: u32 = 0x88;
pub(crate) const EXTMEM_ICACHE_SYNC_ADDR: u32 = 0x8c;
pub(crate) const EXTMEM_ICACHE_SYNC_SIZE: u32 = 0x90;

/// `EXTMEM_ICACHE_INVALIDATE_ENA`, bit 0 of `EXTMEM_ICACHE_SYNC_CTRL_REG`.
const SYNC_INVALIDATE: u32 = 1 << 0;
/// `EXTMEM_ICACHE_WAY_MODE`, `EXTMEM_ICACHE_SIZE_MODE` and `EXTMEM_ICACHE_BLOCKSIZE_MODE`.
const WAY_MODE: u32 = 1 << 1;
const SIZE_MODE: u32 = 1 << 2;
const BLOCKSIZE_MODE: u32 = 1 << 3;
pub(crate) const GEOMETRY: u32 = WAY_MODE | SIZE_MODE | BLOCKSIZE_MODE;

/// The 32 MB that the MMU's 512 pages of 64 KB cover. The instruction bus at `0x4200_0000` and
/// the data bus at `0x3c00_0000` both reach it, so a sync address on either bus names the same
/// line.
const SPACE: u32 = 0x01ff_ffff;
const INVALID: u32 = u32::MAX;

/// The fill start of a line whose bytes came from flash, which the model reads at once.
pub(crate) const UNTIMED: u64 = u64::MAX;

/// Whether the chip has the geometry `EXTMEM_ICACHE_CTRL_REG` value `ctrl` sets. A 32 KB
/// instruction cache has no 16-byte lines (ESP32-S3 TRM v1.8 §4.3.3.2, and IDF v5.5.1
/// `Kconfig.cache`, where `ESP32S3_INSTRUCTION_CACHE_LINE_16B` depends on
/// `ESP32S3_INSTRUCTION_CACHE_16KB`).
pub(crate) fn geometry_exists(ctrl: u32) -> bool {
    ctrl & SIZE_MODE == 0 || ctrl & BLOCKSIZE_MODE != 0
}

/// The line size `EXTMEM_ICACHE_CTRL_REG` value `ctrl` sets.
pub(crate) fn line_bytes(ctrl: u32) -> u32 {
    if ctrl & BLOCKSIZE_MODE != 0 { 32 } else { 16 }
}

#[derive(Clone, Debug)]
pub(crate) struct ICache {
    line_shift: u32,
    ways: usize,
    levels: u32,
    set_mask: u32,
    /// The line number in the 32 MB space each slot holds, or `INVALID`.
    tags: Vec<u32>,
    /// Slot `k` holds its line's bytes at `k * line_bytes`.
    data: Vec<u8>,
    /// The CPU cycle each slot's PSRAM fill started on SPI0, or [`UNTIMED`].
    start: Vec<u64>,
    /// Tree pseudo-LRU bits per set: node `n` is bit `n`, and its children are `2n + 1` and
    /// `2n + 2`.
    plru: Vec<u8>,
}

impl ICache {
    /// An empty cache of the geometry `EXTMEM_ICACHE_CTRL_REG` value `ctrl` sets. A geometry
    /// the chip lacks, as [`geometry_exists`] says, is built too, since firmware can pass
    /// through one while it sets the register, and the chip refuses the first fetch through it.
    pub(crate) fn new(ctrl: u32) -> ICache {
        let size: usize = if ctrl & SIZE_MODE != 0 {
            32 * 1024
        } else {
            16 * 1024
        };
        let ways: usize = if ctrl & WAY_MODE != 0 { 8 } else { 4 };
        let line = line_bytes(ctrl);
        let sets = size / (line as usize * ways);
        ICache {
            line_shift: line.trailing_zeros(),
            ways,
            levels: ways.trailing_zeros(),
            set_mask: sets as u32 - 1,
            tags: vec![INVALID; sets * ways],
            data: vec![0; size],
            start: vec![UNTIMED; sets * ways],
            plru: vec![0; sets],
        }
    }

    pub(crate) fn line_bytes(&self) -> u32 {
        1 << self.line_shift
    }

    fn line(&self, addr: u32) -> u32 {
        (addr & SPACE) >> self.line_shift
    }

    fn set(&self, line: u32) -> usize {
        (line & self.set_mask) as usize
    }

    fn word_at(&self, slot: usize, addr: u32) -> u32 {
        let at = (slot << self.line_shift) + (addr & (self.line_bytes() - 1) & !3) as usize;
        let b = &self.data[at..at + 4];
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }

    fn touch(&mut self, set: usize, way: usize) {
        let mut bits = self.plru[set];
        let mut node = 0;
        for level in (0..self.levels).rev() {
            let bit = (way >> level) & 1;
            // Point the node away from the half just used.
            bits = (bits & !(1 << node)) | (((bit ^ 1) as u8) << node);
            node = 2 * node + 1 + bit;
        }
        self.plru[set] = bits;
    }

    fn victim(&self, set: usize) -> usize {
        let bits = self.plru[set];
        let (mut node, mut way) = (0, 0);
        for _ in 0..self.levels {
            let bit = usize::from((bits >> node) & 1);
            way = (way << 1) | bit;
            node = 2 * node + 1 + bit;
        }
        way
    }

    /// The slot holding the line of `addr`.
    pub(crate) fn holds(&self, addr: u32) -> Option<usize> {
        let line = self.line(addr);
        let base = self.set(line) * self.ways;
        (base..base + self.ways).find(|&slot| self.tags[slot] == line)
    }

    /// The word at `addr`, a multiple of 4, and its slot, when its line is held. A hit counts as
    /// a use of the line for replacement.
    pub(crate) fn hit(&mut self, addr: u32) -> Option<(u32, usize)> {
        let slot = self.holds(addr)?;
        self.touch(slot / self.ways, slot % self.ways);
        Some((self.word_at(slot, addr), slot))
    }

    /// The CPU cycle the word at `addr` in `slot` reaches the core: 0 for a line from flash.
    pub(crate) fn ready(&self, slot: usize, addr: u32, timing: &PsramTiming) -> u64 {
        match self.start[slot] {
            UNTIMED => 0,
            start => {
                let word = ((addr & (self.line_bytes() - 1)) >> 2) as usize;
                start + timing.word_ready[word]
            }
        }
    }

    /// Holds `bytes`, the line `addr` lies in, whose fill started at CPU cycle `start`, in an
    /// empty way of its set or the way the pseudo-LRU names, and returns the word at `addr`.
    pub(crate) fn fill(&mut self, addr: u32, bytes: &[u8], start: u64) -> u32 {
        self.fill_slot(addr, bytes, start).0
    }

    /// [`ICache::fill`], also returning the slot.
    pub(crate) fn fill_slot(&mut self, addr: u32, bytes: &[u8], start: u64) -> (u32, usize) {
        debug_assert_eq!(bytes.len(), self.line_bytes() as usize);
        let line = self.line(addr);
        let set = self.set(line);
        let base = set * self.ways;
        let way = (0..self.ways)
            .find(|&way| self.tags[base + way] == INVALID)
            .unwrap_or_else(|| self.victim(set));
        let slot = base + way;
        self.tags[slot] = line;
        self.start[slot] = start;
        let at = slot << self.line_shift;
        self.data[at..at + bytes.len()].copy_from_slice(bytes);
        self.touch(set, way);
        (self.word_at(slot, addr), slot)
    }

    /// Applies a write of `ctrl` to `EXTMEM_ICACHE_SYNC_CTRL_REG`, with `SYNC_ADDR` `addr` and
    /// `SYNC_SIZE` `size`. Invalidate drops each line from `addr` for `size` lines, or every
    /// line when `size` is 0, as ROM `Cache_Invalidate_ICache_All` writes it. `SYNC_SIZE` counts
    /// cache blocks (`extmem_reg.h` line 547).
    pub(crate) fn sync(&mut self, ctrl: u32, addr: u32, size: u32) {
        if ctrl & SYNC_INVALIDATE == 0 {
            return;
        }
        let size = size & 0x7f_ffff;
        if size == 0 {
            self.tags.fill(INVALID);
            self.plru.fill(0);
            return;
        }
        let first = self.line(addr);
        let lines = u64::from(size).min(u64::from(SPACE >> self.line_shift) + 1);
        for k in 0..lines {
            let line = ((u64::from(first) + k) & u64::from(SPACE >> self.line_shift)) as u32;
            let base = self.set(line) * self.ways;
            if let Some(slot) = (base..base + self.ways).find(|&slot| self.tags[slot] == line) {
                self.tags[slot] = INVALID;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(byte: u8, len: u32) -> Vec<u8> {
        vec![byte; len as usize]
    }

    impl ICache {
        fn word(&mut self, addr: u32) -> Option<u32> {
            self.hit(addr).map(|(word, _)| word)
        }
    }

    #[test]
    fn a_line_keeps_its_bytes_until_evicted_or_invalidated() {
        // 16 KB, 4-way, 16-byte lines: 256 sets, so lines 4 KB apart share a set.
        let mut cache = ICache::new(0);
        assert_eq!(cache.line_bytes(), 16);
        assert_eq!(cache.word(0x4200_0000), None);
        assert_eq!(
            cache.fill(0x4200_0000, &line(0x11, 16), UNTIMED),
            0x1111_1111
        );
        assert_eq!(cache.word(0x4200_000c), Some(0x1111_1111));
        // The same line through the data bus's address.
        assert_eq!(cache.word(0x3c00_0004), Some(0x1111_1111));
        for k in 1..4 {
            assert_eq!(cache.word(0x4200_0000 + k * 0x1000), None);
            cache.fill(0x4200_0000 + k * 0x1000, &line(k as u8, 16), UNTIMED);
        }
        assert_eq!(
            cache.word(0x4200_0000),
            Some(0x1111_1111),
            "four ways hold four lines"
        );
        // The fifth line goes where the tree points after line 0's use: away from ways 0 and 1,
        // then away from way 3, the last of 2 and 3 filled. So line 2 goes and line 0 stays.
        cache.fill(0x4200_4000, &line(0x55, 16), UNTIMED);
        assert_eq!(cache.word(0x4200_2000), None);
        assert_eq!(cache.word(0x4200_0000), Some(0x1111_1111));
        assert_eq!(cache.word(0x4200_1000), Some(0x0101_0101));
        // A one-block invalidate drops that line only.
        cache.sync(SYNC_INVALIDATE, 0x4200_0000, 1);
        assert_eq!(cache.word(0x4200_0000), None);
        assert_eq!(cache.word(0x4200_4000), Some(0x5555_5555));
        // A sync with no invalidate bit drops nothing, and size 0 drops every line.
        cache.sync(0, 0x4200_4000, 0);
        assert_eq!(cache.word(0x4200_4000), Some(0x5555_5555));
        cache.sync(SYNC_INVALIDATE, 0, 0);
        assert_eq!(cache.word(0x4200_4000), None);
    }

    #[test]
    fn a_32_kb_cache_has_no_16_byte_lines() {
        assert!(!geometry_exists(SIZE_MODE));
        assert!(!geometry_exists(SIZE_MODE | WAY_MODE));
        for ctrl in [
            0,
            WAY_MODE,
            BLOCKSIZE_MODE,
            SIZE_MODE | BLOCKSIZE_MODE,
            GEOMETRY,
        ] {
            assert!(geometry_exists(ctrl), "{ctrl:#x}");
        }
    }

    #[test]
    fn eight_ways_hold_eight_lines_of_a_set() {
        // 32 KB, 8-way, 32-byte lines: 128 sets, so lines 4 KB apart share a set.
        let mut cache = ICache::new(WAY_MODE | SIZE_MODE | BLOCKSIZE_MODE);
        assert_eq!(cache.line_bytes(), 32);
        for k in 0..8u32 {
            cache.fill(k * 0x1000, &line(k as u8, 32), UNTIMED);
        }
        for k in 0..8u32 {
            assert_eq!(
                cache.word(k * 0x1000),
                Some(u32::from_le_bytes([k as u8; 4]))
            );
        }
        cache.fill(8 * 0x1000, &line(8, 32), UNTIMED);
        assert_eq!(
            (0..9u32)
                .filter(|&k| cache.word(k * 0x1000).is_some())
                .count(),
            8
        );
    }
}
