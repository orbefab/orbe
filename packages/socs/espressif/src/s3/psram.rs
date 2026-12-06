//! External octal DDR PSRAM on SPI0/SPI1 CS1, and its data cache.
//!
//! Models the 8 MB (64 Mbit) 3.0 V AP Memory APS6408L-3OBM-BA octal DDR PSRAM inside the
//! ESP32-S3R8 / ESP32-S3-WROOM-1-N16R8 package:
//! - Backing storage in 4 KB copy-on-write pages (`orbe_xtensa::PagedRam`), so engine checkpoints
//!   and rewinds copy only pages modified since the last landing.
//! - Mode registers MR0–MR4 and MR8 (`OPI_PSRAM_REG_READ` `0x4040` / `OPI_PSRAM_REG_WRITE`
//!   `0xC0C0`) and direct memory reads/writes (`OPI_PSRAM_SYNC_READ` `0x0000` /
//!   `OPI_PSRAM_SYNC_WRITE` `0x8080`) over SPI1 CS1 in octal DDR mode, including the MSPI input
//!   delay sampling eye for ESP-IDF's timing tuning sweep.
//! - A data-bearing, write-back, write-allocate model of the ESP32-S3 L1 data cache (32 KB or
//!   64 KB, 4-way set associative, 16/32/64-byte lines, first-in-first-out replacement per set)
//!   that holds modified bytes in dirty lines until written back or evicted, and implements
//!   `INVALIDATE`, `WRITEBACK`, and `CLEAN` per ESP32-S3 TRM v1.8 §3.3.3.3.
//! - One SPI0 timeline that data cache fills, dirty writebacks, instruction cache fills and the
//!   GDMA bursts that feed an SPI2 or SPI3 transfer from PSRAM share. Each transaction starts
//!   when the previous one leaves room, first come first served, and a line reaches the core a
//!   word at a time from word 0, as measured on the Guition JC3636K718 board (ESP32-S3R8).
//!   [`PsramTiming`] says which parts come from the live SPI0 registers and which are measured,
//!   and [`DmaStream`] when GDMA asks for each burst.
//!
//! Sources:
//! - ESP32-S3 Series Datasheet v2.2 §4.1.2.3 (Cache): 32 KB or 64 KB 4-way set-associative DCache.
//! - ESP32-S3 Technical Reference Manual v1.8, Chapter 3 (System and Memory) §3.3.3.3 (Cache
//!   Operations): Write-Back, Clean, and Invalidate semantics.
//! - AP Memory APS6408L-3OBM-BA datasheet (64Mb OPI DDR Xccela PSRAM): mode register map and
//!   reset defaults (MR0–MR4, MR8), octal DDR command/address/latency/data wire phases.
//! - ESP-IDF v5.5.5 `components/esp_psram/esp32s3/esp_psram_impl_octal.c`,
//!   `components/esp_hw_support/mspi_timing_tuning/port/esp32s3/mspi_timing_by_mspi_delay.c`,
//!   `components/esp_hw_support/mspi_timing_tuning/port/esp32s3/mspi_timing_tuning_configs.h`,
//!   `components/soc/esp32s3/register/soc/spi_mem_reg.h`,
//!   `components/soc/esp32s3/register/soc/extmem_reg.h`, and
//!   `components/esp_rom/esp32s3/include/esp32s3/rom/cache.h`.

use std::ops::Range;
use std::sync::Arc;

use orbe_xtensa::{PagedRam, Width};

use super::clock::Tick;
use super::flash::Flash;
use super::icache::{self, ICache};

/// External PSRAM attached to SPI0/SPI1 CS1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PsramKind {
    /// 8 MB (64 Mbit) 3.0 V Octal DDR PSRAM (AP Memory APS6408L-3OBM-BA, as in ESP32-S3R8).
    Octal8Mb,
}

impl PsramKind {
    /// Physical size of the PSRAM in bytes.
    pub const fn size_bytes(self) -> usize {
        match self {
            PsramKind::Octal8Mb => 8 * 1024 * 1024,
        }
    }
}

/// 16-bit octal DDR PSRAM commands (`esp_psram_impl_octal.c`).
pub(crate) const CMD_SYNC_READ: u16 = 0x0000;
pub(crate) const CMD_SYNC_WRITE: u16 = 0x8080;
pub(crate) const CMD_REG_READ: u16 = 0x4040;
pub(crate) const CMD_REG_WRITE: u16 = 0xC0C0;

/// SPI0 register offsets that configure PSRAM access and timing (`spi_mem_reg.h`).
pub(crate) const SPI0_CACHE_SCTRL: u32 = 0x40;
pub(crate) const SPI0_SRAM_CMD: u32 = 0x44;
pub(crate) const SPI0_SRAM_DRD_CMD: u32 = 0x48;
pub(crate) const SPI0_SRAM_CLK: u32 = 0x50;
pub(crate) const SPI0_SMEM_TIMING_CALI: u32 = 0xbc;
pub(crate) const SPI0_SMEM_DIN_MODE: u32 = 0xc0;
pub(crate) const SPI0_SMEM_DIN_NUM: u32 = 0xc4;
pub(crate) const SPI0_SMEM_AC: u32 = 0xdc;
pub(crate) const SPI0_CORE_CLK_SEL: u32 = 0xec;

/// `SPI_MEM_CACHE_SCTRL_REG` bits (`spi_mem_reg.h`).
const SCTRL_USR_SRAM_DIO: u32 = 1 << 1;
const SCTRL_USR_SRAM_QIO: u32 = 1 << 2;
const SCTRL_USR_WR_SRAM_DUMMY: u32 = 1 << 3;
const SCTRL_USR_RD_SRAM_DUMMY: u32 = 1 << 4;
const SCTRL_SRAM_OCT: u32 = 1 << 21;

/// `SPI_MEM_SPI_SMEM_AC_REG` bits (`spi_mem_reg.h`).
const AC_CS_SETUP: u32 = 1 << 0;
const AC_CS_HOLD: u32 = 1 << 1;

/// `SPI_MEM_SPI_SMEM_TIMING_CALI_REG` bits (`spi_mem_reg.h`).
const SMEM_TIMING_CLK_ENA: u32 = 1 << 0;
const SMEM_TIMING_CALI: u32 = 1 << 1;

/// `SPI_MEM_SRAM_CLK_REG` bit (`spi_mem_reg.h`).
const SCLK_EQU_SYSCLK: u32 = 1 << 31;

/// `SYSCON_SRAM_ACEn_ATTR_REG` bit 8 (`esp_psram_impl_octal.c` `OCT_PSRAM_ECC_ENABLE_MASK`).
pub(crate) const SYSCON_ECC_ENABLE: u32 = 1 << 8;

/// `EXTMEM` offsets for DCache geometry and sync (`extmem_reg.h`).
pub(crate) const EXTMEM_DCACHE_CTRL: u32 = 0x0;
pub(crate) const EXTMEM_DCACHE_SYNC_CTRL: u32 = 0x28;
pub(crate) const EXTMEM_DCACHE_SYNC_ADDR: u32 = 0x2c;
pub(crate) const EXTMEM_DCACHE_SYNC_SIZE: u32 = 0x30;

const SYNC_INVALIDATE: u32 = 1 << 0;
const SYNC_WRITEBACK: u32 = 1 << 1;
const SYNC_CLEAN: u32 = 1 << 2;

/// Number of associative ways in the ESP32-S3 DCache.
///
/// The ESP32-S3 DCache is fixed 4-way set associative for both 32 KB and 64 KB configurations:
/// `EXTMEM_DCACHE_CTRL_REG` (`extmem_reg.h` lines 15–34, `extmem_struct.h` lines 17–25) leaves
/// bit 1 reserved with no way-mode bit (unlike `EXTMEM_ICACHE_CTRL_REG`), `esp32s3/rom/cache.h`
/// defines `MIN_DCACHE_WAYS = MAX_DCACHE_WAYS = 4` ("only `CACHE_4WAYS_ASSOC` works"), ROM
/// `Cache_Set_DCache_Mode` ignores its ways parameter and `Cache_Get_Mode` returns 4, and
/// ESP32-S3 Series Datasheet v2.2 §4.1.2.3 specifies a 4-way set-associative data cache.
const DCACHE_WAYS: usize = 4;
const INVALID_TAG: u32 = u32::MAX;

/// Snapshot of SPI0's PSRAM-related registers, read by `Psram` for timing and tuning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Spi0Regs {
    pub(crate) cache_sctrl: u32,
    pub(crate) sram_drd_cmd: u32,
    pub(crate) sram_clk: u32,
    pub(crate) smem_timing_cali: u32,
    pub(crate) smem_din_mode: u32,
    pub(crate) smem_din_num: u32,
    pub(crate) smem_ac: u32,
    pub(crate) core_clk_sel: u32,
}

impl Spi0Regs {
    /// Whether `SPI_MEM_CACHE_SCTRL_REG` selects an unsupported non-octal PSRAM mode (QIO/DIO).
    pub(crate) fn unsupported_mode(self) -> bool {
        self.cache_sctrl & (SCTRL_USR_SRAM_QIO | SCTRL_USR_SRAM_DIO) != 0
    }

    /// MSPI core clock in MHz from `SPI_MEM_CORE_CLK_SEL_REG` (assuming 480 MHz PLL;
    /// `spi_mem_reg.h` lines 2037–2042).
    pub(crate) fn core_clk_mhz(self) -> u32 {
        match self.core_clk_sel & 0x3 {
            0 => 80,
            1 => 120,
            2 => 160,
            _ => 240,
        }
    }

    /// 480 MHz ticks per MSPI core clock cycle.
    fn core_ticks(self) -> u64 {
        match self.core_clk_sel & 0x3 {
            0 => 6, // 480 / 80
            1 => 4, // 480 / 120
            2 => 3, // 480 / 160
            _ => 2, // 480 / 240
        }
    }

    /// PSRAM SPI clock divider from `SPI_MEM_SRAM_CLK_REG`.
    fn sram_clk_div(self) -> u64 {
        if self.sram_clk & SCLK_EQU_SYSCLK != 0 {
            1
        } else {
            u64::from((self.sram_clk >> 16) & 0xff) + 1
        }
    }

    /// Whether high-speed MSPI PSRAM timing tuning clock is enabled (`SPI_MEM_SPI_SMEM_TIMING_CLK_ENA`).
    pub(crate) fn timing_tuning_active(self) -> bool {
        self.smem_timing_cali & SMEM_TIMING_CLK_ENA != 0 && self.core_clk_mhz() > 80
    }

    /// `SPI_MEM_SPI_SMEM_DIN0_MODE` (bits 2:0).
    pub(crate) fn din_mode(self) -> u8 {
        (self.smem_din_mode & 0x7) as u8
    }

    /// `SPI_MEM_SPI_SMEM_DIN0_NUM` (bits 1:0).
    pub(crate) fn din_num(self) -> u8 {
        (self.smem_din_num & 0x3) as u8
    }
}

/// Ticks of 480 MHz that the SPI0 registers do not account for, measured on the Guition
/// JC3636K718 board (ESP32-S3R8 with 8 MB octal PSRAM, 240 MHz CPU, 160 MHz MSPI core clock,
/// 80 MHz octal DDR, `SPI_MEM_SPI_SMEM_TIMING_CALI_REG` = `0x7`, 32-byte lines) with `CCOUNT`
/// around single loads and stores, two misses a counted gap apart, and calls into cold code.
/// None was measured at another clock, so each stays the same time at every clock.
///
/// - `READ_TAIL`: line fills start at most every 121 CPU cycles, back to back. The register
///   phases sum to 114 at that tuning point, so 7 cycles (14 ticks) between two fills are
///   unaccounted for.
/// - `WRITE_TAIL`: a dirty victim adds 100 CPU cycles before the fill. The write phases sum to
///   98, so 2.5 cycles (5 ticks) are unaccounted for.
/// - `WORD_LATENCY`: word `w` of a fill reaches the core `80 + 6w` cycles after the fill starts.
///   The 6 cycles a word are the 2 SPI clocks that carry 4 bytes. The first word leaves the
///   wire 55.5 cycles after the start, so it takes 24.5 cycles (49 ticks) more to reach the
///   core. The board's sequences put that first word at 76 to 80 cycles, as the MSPI clock's
///   phase against the request moves it by up to 2 and the probe's own path by up to 2 more.
///   A lone load or store miss read 80 + 6w at every word, and a streaming read 94 cycles a
///   line over the cached loop. The model takes the latest, so firmware never times a miss
///   faster than the board.
/// - `FETCH_AHEAD_DELAY`: the instruction fetch asks for the next line 1 cycle (2 ticks) after
///   it holds word 7 of the line it runs in. Code that runs straight on through cold lines takes
///   123 cycles a line on the board, where fills back to back would take 121.
const READ_TAIL_TICKS: u64 = 14;
const WRITE_TAIL_TICKS: u64 = 5;
const WORD_LATENCY_TICKS: u64 = 49;
const FETCH_AHEAD_DELAY_TICKS: u64 = 2;

/// The bytes a GDMA channel holds between external RAM and the peripheral: its L1, L2 and L3
/// FIFOs, 24, 128 and 16 bytes (ESP32-S3 TRM v1.8 §3.4.4). On the JC3636K718 board an SPI2
/// transfer from PSRAM at 80 MHz on four lanes, against data cache misses back to back, sent
/// about 18 bursts (18.6 met a miss, and the misses lost 17) before it underflowed, which a
/// full 168 bytes draining 6 bytes a burst behind the wire gives.
pub(crate) const GDMA_FIFO_BYTES: u32 = 24 + 128 + 16;

/// The most 4-byte words a line holds: a 64-byte data cache line.
const MAX_LINE_WORDS: usize = 16;

/// The CPU cycles a PSRAM line transaction takes on SPI0, and when each word of a fill reaches
/// the core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PsramTiming {
    /// CPU cycles a clean line fill (read miss or write-allocate fill) holds SPI0 before the
    /// next transaction can start.
    pub(crate) fill_cycles: u64,
    /// CPU cycles writing back an evicted dirty line holds SPI0 before the fill can start.
    pub(crate) writeback_cycles: u64,
    /// CPU cycles from the start of a fill until word `w` of the line reaches the core.
    pub(crate) word_ready: [u64; MAX_LINE_WORDS],
    /// CPU cycles from the instruction fetch holding the last word of a line until it asks for
    /// the next line.
    pub(crate) fetch_ahead_delay: u64,
    /// CPU cycles a GDMA burst of 16, 32 or 64 bytes from PSRAM holds SPI0: a read's phases
    /// without the CS hold, and the read's tail. On the JC3636K718 board a data cache miss that
    /// met a 32-byte burst waited 108 cycles more than one that did not, and a stream of misses
    /// lost 919 misses to the bursts of a 32 KB transfer at 40 MHz and 922 at 20 MHz, about 108
    /// cycles a burst at the board's 120-cycle miss. A fill less its 12-cycle CS hold is 109,
    /// 1 over. That the CS hold is the part a burst leaves out is the model's reading of those
    /// numbers, not a source's, and bursts of 16 and 64 bytes were not measured.
    pub(crate) dma_burst: [u64; 3],
}

impl PsramTiming {
    /// CPU cycles a GDMA burst of `block` bytes, 16, 32 or 64, holds SPI0.
    pub(crate) fn dma_burst_cycles(&self, block: u32) -> u64 {
        self.dma_burst[match block {
            16 => 0,
            32 => 1,
            _ => 2,
        }]
    }
}

impl PsramTiming {
    /// Computes the line-fill and dirty-writeback occupancy of SPI0 and the arrival of each word
    /// from SPI0's PSRAM registers, the cache line size (`line_bytes`), and the CPU cycle length
    /// in 480 MHz ticks (`cpu_ticks`).
    ///
    /// Phase lengths follow ESP-IDF v5.5.5 `esp_psram_impl_octal.c` and APS6408L-3OBM-BA:
    /// - CS setup (`PREP`): `SPI_SMEM_CS_SETUP_TIME + 1` SPI clocks when `SPI_SMEM_CS_SETUP` is set.
    /// - Command: `ceil(cmd_bits / 16)` SPI clocks in octal DDR (2 bytes/clock; 16-bit cmd = 1 clk).
    /// - Address: `ceil(addr_bits / 16)` SPI clocks in octal DDR (32-bit addr = 2 clks).
    /// - Read dummy: `(SRAM_RDUMMY_CYCLELEN + 1)` MSPI core clocks (when `USR_RD_SRAM_DUMMY` set)
    ///   plus `SPI_SMEM_EXTRA_DUMMY_CYCLELEN` core clocks (when `SPI_SMEM_TIMING_CALI` set).
    /// - Write dummy: `(SRAM_WDUMMY_CYCLELEN + 1)` MSPI core clocks (when `USR_WR_SRAM_DUMMY` set).
    ///   Although `spi_mem_reg.h` (lines 650–651, 677–678, 1408–1409) describes the dummy and
    ///   extra-dummy fields as `SPI_CLK` cycles, IDF's `esp_psram_impl_octal.c` encodes both as
    ///   `2 * (n - 1)` (`OCT_PSRAM_RD_DUMMY_BITLEN = 2*(10-1) = 18` -> `RDUMMY_CYCLELEN = 17` for
    ///   APS6408L's 10-clock fixed read latency; `OCT_PSRAM_WR_DUMMY_BITLEN = 2*(5-1) = 8` ->
    ///   `WDUMMY_CYCLELEN = 7` for its 5-clock write latency) because the octal DDR dummy counter
    ///   ticks at `MSPI_CORE_CLK` (2x `SPI_CLK` at divider 2). The fills measured on the
    ///   JC3636K718 board agree with that reading.
    /// - Data: `line_bytes / 2` SPI clocks in octal DDR (8 lanes x 2 edges = 2 bytes/clock).
    /// - CS hold (`DONE`): `SPI_SMEM_CS_HOLD_TIME + 1` SPI clocks when `SPI_SMEM_CS_HOLD` is set.
    /// - CS high (`tSHSL`): `SPI_SMEM_CS_HOLD_DELAY + 1` MSPI core clocks.
    ///
    /// The fill and the writeback each add their measured tail, and each word its measured
    /// latency, as [`READ_TAIL_TICKS`] says.
    pub(crate) fn compute(spi0: Spi0Regs, line_bytes: u32, cpu_ticks: u64) -> PsramTiming {
        let cpu_ticks = cpu_ticks.max(1);
        let (
            core_ticks,
            spi_ticks,
            cs_setup,
            cs_hold,
            cs_high_core,
            cmd_spi,
            addr_spi,
            rd_dummy_core,
            wr_dummy_core,
        ) = if spi0.cache_sctrl & SCTRL_SRAM_OCT != 0 {
            let core_ticks = spi0.core_ticks();
            let spi_ticks = core_ticks * spi0.sram_clk_div();
            let cs_setup = if spi0.smem_ac & AC_CS_SETUP != 0 {
                u64::from((spi0.smem_ac >> 2) & 0x1f) + 1
            } else {
                0
            };
            let cs_hold = if spi0.smem_ac & AC_CS_HOLD != 0 {
                u64::from((spi0.smem_ac >> 7) & 0x1f) + 1
            } else {
                0
            };
            let cs_high_core = u64::from((spi0.smem_ac >> 25) & 0x3f) + 1;
            let cmd_bits = u64::from((spi0.sram_drd_cmd >> 28) & 0xf) + 1;
            let cmd_spi = cmd_bits.div_ceil(16);
            let addr_bits = u64::from((spi0.cache_sctrl >> 14) & 0x3f) + 1;
            let addr_spi = addr_bits.div_ceil(16);
            let mut rd_dummy_core = if spi0.cache_sctrl & SCTRL_USR_RD_SRAM_DUMMY != 0 {
                u64::from((spi0.cache_sctrl >> 6) & 0x3f) + 1
            } else {
                0
            };
            if spi0.smem_timing_cali & SMEM_TIMING_CALI != 0 {
                rd_dummy_core += u64::from((spi0.smem_timing_cali >> 2) & 0x7);
            }
            let wr_dummy_core = if spi0.cache_sctrl & SCTRL_USR_WR_SRAM_DUMMY != 0 {
                u64::from((spi0.cache_sctrl >> 22) & 0x3f) + 1
            } else {
                0
            };
            (
                core_ticks,
                spi_ticks,
                cs_setup,
                cs_hold,
                cs_high_core,
                cmd_spi,
                addr_spi,
                rd_dummy_core,
                wr_dummy_core,
            )
        } else {
            // Nominal 80 MHz Octal DDR defaults (160 MHz core clk, div 2, IDF default CS/dummy
            // parameters) for bare-metal tests that map MMU bit 15 without running IDF init.
            (3, 6, 4, 4, 3, 1, 2, 20, 8)
        };

        let head_spi = cs_setup + cmd_spi + addr_spi;
        let data_spi = u64::from(line_bytes / 2);
        let fill_ticks = (head_spi + data_spi + cs_hold) * spi_ticks
            + (rd_dummy_core + cs_high_core) * core_ticks;
        let wb_ticks = (head_spi + data_spi + cs_hold) * spi_ticks
            + (wr_dummy_core + cs_high_core) * core_ticks;
        // A word is 4 bytes, 2 SPI clocks in octal DDR.
        let word_ticks = 2 * spi_ticks;
        let first_ticks = head_spi * spi_ticks + rd_dummy_core * core_ticks + word_ticks;
        let word_ready = std::array::from_fn(|w| {
            (first_ticks + WORD_LATENCY_TICKS + w as u64 * word_ticks).div_ceil(cpu_ticks)
        });

        let dma_burst = [16u64, 32, 64].map(|block| {
            let ticks =
                (head_spi + block / 2) * spi_ticks + (rd_dummy_core + cs_high_core) * core_ticks;
            (ticks + READ_TAIL_TICKS).div_ceil(cpu_ticks)
        });

        PsramTiming {
            fill_cycles: (fill_ticks + READ_TAIL_TICKS).div_ceil(cpu_ticks),
            writeback_cycles: (wb_ticks + WRITE_TAIL_TICKS).div_ceil(cpu_ticks),
            word_ready,
            fetch_ahead_delay: FETCH_AHEAD_DELAY_TICKS.div_ceil(cpu_ticks),
            dma_burst,
        }
    }
}

/// SPI0's one queue of PSRAM line transactions, which the data cache's fills and writebacks
/// and the instruction cache's fills share. A transaction asked for at cycle `at` starts at
/// `at` or when the previous one leaves room, whichever is later. Times are CPU cycles, which
/// both cores count on one clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Spi0Queue {
    /// The first cycle the next transaction can start.
    free: u64,
}

impl Spi0Queue {
    /// Starts a transaction asked for at `at` that holds SPI0 for `cycles`, and returns its
    /// start.
    fn start(&mut self, at: u64, cycles: u64) -> u64 {
        let start = at.max(self.free);
        self.free = start + cycles;
        start
    }
}

/// One stretch of the bytes a GDMA OUT channel sends: `len` bytes from byte `at` of the
/// transfer, from PSRAM at physical address `phys`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Segment {
    pub(crate) at: u32,
    pub(crate) len: u32,
    pub(crate) phys: u32,
}

/// The bursts with which a GDMA OUT channel feeds an SPI2 or SPI3 transfer from PSRAM, each a
/// transaction on SPI0's queue.
///
/// GDMA reads external RAM only in bursts of its block size (ESP32-S3 TRM v1.8 §3.4.9), here one
/// block of the PSRAM a burst, and holds what it read in its FIFOs, [`GDMA_FIFO_BYTES`] in all
/// (§3.4.4), until the peripheral takes it. From the start of its link it asks for one burst at
/// a time: the next as soon as the last has landed and the FIFOs have room for it. SPI2 takes
/// byte `n` when its clock starts to send it. A burst that lands after SPI2 needed its first
/// byte underflows the transfer, and GDMA asks for no more. Bytes from internal SRAM take no
/// SPI0 time and land when asked for. The model's bursts take SPI0 first come first served
/// against the caches' transactions, and a burst goes first when both ask at one cycle, as the
/// misses that met a burst on the JC3636K718 board each waited the whole 108 cycles.
///
/// The bursts are worked out lazily, from the state alone: before each transaction the caches
/// ask for at cycle `now`, every burst that asked by `now` takes SPI0 first. So the bursts land
/// the same however a run is split.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DmaStream {
    /// 0 for SPI2, 1 for SPI3.
    pub(crate) port: usize,
    /// The tick the transfer started, which names it, and the tick it ends.
    pub(crate) start: Tick,
    pub(crate) end: Tick,
    /// The CPU cycle it ends.
    end_cycle: u64,
    /// Its bytes from PSRAM, in the order sent. The others come from SRAM.
    segments: Arc<[Segment]>,
    /// The bytes it sends.
    total: u32,
    /// The bytes of a burst, and the CPU cycles one holds SPI0.
    block: u32,
    burst: u64,
    /// The CPU cycle the channel's link started.
    linked: u64,
    /// The CPU cycle the first data byte goes out, and the ticks of each byte and of a CPU
    /// cycle, from which byte `n` goes out at `data + n * ticks_per_byte / cpu_ticks`.
    data: u64,
    ticks_per_byte: u64,
    cpu_ticks: u64,
    /// The first byte not yet asked for, and the segment at or after it.
    at: u32,
    segment: usize,
    /// The cycle the last burst landed.
    landed: u64,
    /// The next burst: the cycle it asks for SPI0, or `u64::MAX` when there is none, the byte it
    /// ends at, and whether it reads PSRAM.
    ask: u64,
    next_end: u32,
    next_psram: bool,
    /// Whether a burst landed late.
    underflow: bool,
}

/// What a transfer from PSRAM needs to build its [`DmaStream`].
#[derive(Clone, Debug)]
pub(crate) struct StreamPlan {
    pub(crate) port: usize,
    pub(crate) start: Tick,
    pub(crate) end: Tick,
    pub(crate) end_cycle: u64,
    pub(crate) segments: Vec<Segment>,
    pub(crate) total: u32,
    pub(crate) block: u32,
    pub(crate) linked: u64,
    pub(crate) data: u64,
    pub(crate) ticks_per_byte: u64,
    pub(crate) cpu_ticks: u64,
}

impl DmaStream {
    fn new(plan: StreamPlan, burst: u64) -> DmaStream {
        let mut stream = DmaStream {
            port: plan.port,
            start: plan.start,
            end: plan.end,
            end_cycle: plan.end_cycle,
            segments: plan.segments.into(),
            total: plan.total,
            block: plan.block,
            burst,
            linked: plan.linked,
            data: plan.data,
            ticks_per_byte: plan.ticks_per_byte,
            cpu_ticks: plan.cpu_ticks.max(1),
            at: 0,
            segment: 0,
            landed: plan.linked,
            ask: u64::MAX,
            next_end: 0,
            next_psram: false,
            underflow: false,
        };
        stream.plan();
        stream
    }

    /// The CPU cycle SPI2 starts to send byte `n`.
    #[inline]
    fn leaves(&self, n: u32) -> u64 {
        self.data + u64::from(n) * self.ticks_per_byte / self.cpu_ticks
    }

    /// Works out the next burst from `at`: up to the next block boundary of its PSRAM bytes, or
    /// a block of SRAM bytes, and when it asks.
    fn plan(&mut self) {
        if self.underflow || self.at >= self.total {
            self.ask = u64::MAX;
            return;
        }
        while self
            .segments
            .get(self.segment)
            .is_some_and(|segment| segment.at + segment.len <= self.at)
        {
            self.segment += 1;
        }
        let (end, psram) = match self.segments.get(self.segment) {
            Some(segment) if segment.at <= self.at => {
                let phys = segment.phys + (self.at - segment.at);
                let to_boundary = self.block - phys % self.block;
                ((self.at + to_boundary).min(segment.at + segment.len), true)
            }
            Some(segment) => ((self.at + self.block).min(segment.at), false),
            None => ((self.at + self.block).min(self.total), false),
        };
        let room = match end.checked_sub(GDMA_FIFO_BYTES + 1) {
            Some(gone) => self.leaves(gone),
            None => self.linked,
        };
        self.next_end = end;
        self.next_psram = psram;
        self.ask = self.landed.max(room).max(self.linked);
    }

    /// Runs the next burst on `queue`, and works out the one after.
    fn issue(&mut self, queue: &mut Spi0Queue) {
        let landed = if self.next_psram {
            queue.start(self.ask, self.burst) + self.burst
        } else {
            self.ask
        };
        if landed > self.leaves(self.at) {
            self.underflow = true;
        }
        self.landed = landed;
        self.at = self.next_end;
        self.plan();
    }
}

/// The PSRAM array as the data cache and SPI1 write it, which notes each write that reaches a
/// byte GDMA sends from while a transfer runs.
struct Backing<'a> {
    ram: &'a mut PagedRam,
    watch: &'a [Range<u32>],
    hits: &'a mut Vec<Range<u32>>,
}

impl Backing<'_> {
    #[inline]
    fn read_bytes(&self, phys: u32, out: &mut [u8]) {
        self.ram.read_bytes(phys, out);
    }

    fn write_bytes(&mut self, phys: u32, bytes: &[u8]) {
        let end = phys + bytes.len() as u32;
        if self.watch.iter().any(|r| phys < r.end && r.start < end) {
            self.hits.push(phys..end);
        }
        self.ram.write_bytes(phys, bytes);
    }
}

/// One line in the DCache tag array. Its cached bytes live at the matching slot in `DCache::data`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Line {
    tag: u32,
    dirty: bool,
    /// The CPU cycle the line's fill started on SPI0. Word `w` reaches the core
    /// `PsramTiming::word_ready[w]` later.
    start: u64,
    /// The line's place in its set's fill order: the line with the lowest goes first.
    born: u64,
}

impl Default for Line {
    fn default() -> Self {
        Line {
            tag: INVALID_TAG,
            dirty: false,
            start: 0,
            born: 0,
        }
    }
}

/// Data-bearing, write-back, write-allocate model of the ESP32-S3 L1 Data Cache for PSRAM.
///
/// Dirty lines hold their modified bytes in `data` until written back (via
/// `EXTMEM_DCACHE_WRITEBACK_ENA` or dirty eviction) and drop them on `INVALIDATE` or after
/// `CLEAN` followed by eviction/invalidation, per ESP32-S3 TRM v1.8 §3.3.3.3.
#[derive(Clone, Debug)]
struct DCache {
    line_bytes: u32,
    line_shift: u32,
    sets: usize,
    set_shift: u32,
    set_mask: u32,
    lines: Vec<Line>,
    /// Contiguous line data storage: slot `idx` holds `line_bytes` starting at `idx * line_bytes`.
    data: Vec<u8>,
    /// Fills so far, which orders each set's lines for replacement.
    fills: u64,
}

/// Whether the chip has the geometry `EXTMEM_DCACHE_CTRL_REG` value `ctrl` sets. A 64 KB data
/// cache has no 16-byte lines (ESP32-S3 TRM v1.8 §4.3.3.2, and IDF v5.5.1 `Kconfig.cache`, where
/// `ESP32S3_DATA_CACHE_LINE_16B` depends on a 16 KB or 32 KB data cache).
fn dcache_geometry_exists(ctrl: u32) -> bool {
    ctrl & (1 << 2) == 0 || (ctrl >> 3) & 0x3 != 0
}

impl DCache {
    fn from_ctrl(dcache_ctrl: u32) -> DCache {
        let size_bytes = if dcache_ctrl & (1 << 2) != 0 {
            64 * 1024
        } else {
            32 * 1024
        };
        // Matches `extmem_reg.h` (`EXTMEM_DCACHE_BLOCKSIZE_MODE`) and ROM `Cache_Get_DCache_Line_Size`.
        let line_bytes: u32 = match (dcache_ctrl >> 3) & 0x3 {
            0 => 16,
            1 => 32,
            _ => 64,
        };
        let line_shift = line_bytes.trailing_zeros();
        let sets = (size_bytes as usize) / (line_bytes as usize * DCACHE_WAYS);
        DCache {
            line_bytes,
            line_shift,
            sets,
            set_shift: sets.trailing_zeros(),
            set_mask: (sets as u32) - 1,
            lines: vec![Line::default(); sets * DCACHE_WAYS],
            data: vec![0u8; size_bytes as usize],
            fills: 0,
        }
    }

    #[inline]
    fn line_phys(&self, set: usize, tag: u32) -> u32 {
        ((tag << self.set_shift) | (set as u32)) << self.line_shift
    }

    #[inline]
    fn slot_offset(&self, slot_idx: usize) -> usize {
        slot_idx * (self.line_bytes as usize)
    }

    /// Applies an EXTMEM sync operation to one slot (`slot_idx` in `set`), per ESP32-S3 TRM v1.8
    /// §3.3.3.3 (Cache Operations):
    /// - `writeback`: flushes a dirty line back to backing PSRAM and clears its dirty bit, leaving
    ///   the line valid in cache.
    /// - `clean`: clears the dirty bit without writing back to backing PSRAM, leaving the line
    ///   valid in cache with its cached bytes until evicted or invalidated.
    /// - `invalidate`: marks the line invalid without writing back to backing PSRAM, discarding
    ///   any unwritten dirty bytes.
    #[inline]
    fn sync_slot(
        &mut self,
        set: usize,
        slot_idx: usize,
        ram: &mut Backing<'_>,
        writeback: bool,
        clean: bool,
        invalidate: bool,
    ) {
        let slot = self.lines[slot_idx];
        if slot.tag == INVALID_TAG {
            return;
        }
        if writeback && slot.dirty {
            let start = self.slot_offset(slot_idx);
            let end = start + (self.line_bytes as usize);
            let phys = self.line_phys(set, slot.tag);
            ram.write_bytes(phys, &self.data[start..end]);
            self.lines[slot_idx].dirty = false;
        }
        if clean {
            self.lines[slot_idx].dirty = false;
        }
        if invalidate {
            self.lines[slot_idx] = Line::default();
        }
    }

    /// Applies an EXTMEM sync operation to every line in the DCache (`SYNC_SIZE == 0`, i.e.
    /// `Cache_Invalidate_DCache_All`, `Cache_WriteBack_All`, `Cache_Clean_All`).
    fn sync_all(&mut self, ram: &mut Backing<'_>, writeback: bool, clean: bool, invalidate: bool) {
        for set in 0..self.sets {
            let base = set * DCACHE_WAYS;
            for way in 0..DCACHE_WAYS {
                self.sync_slot(set, base + way, ram, writeback, clean, invalidate);
            }
        }
    }

    /// Applies an EXTMEM sync operation to every cached line whose physical base lies in one of
    /// the half-open intervals `[start, end)` in `intervals`.
    fn sync_phys_intervals(
        &mut self,
        intervals: &[(u32, u32)],
        ram: &mut Backing<'_>,
        writeback: bool,
        clean: bool,
        invalidate: bool,
    ) {
        if intervals.is_empty() {
            return;
        }
        let range_lines: u64 = intervals
            .iter()
            .map(|&(start, end)| {
                let first = u64::from(start >> self.line_shift);
                let last = u64::from(end.saturating_sub(1) >> self.line_shift);
                last - first + 1
            })
            .sum();
        if range_lines <= self.lines.len() as u64 {
            for &(start, end) in intervals {
                let first_line = start >> self.line_shift;
                let last_line = end.saturating_sub(1) >> self.line_shift;
                for line_idx in first_line..=last_line {
                    let set = (line_idx & self.set_mask) as usize;
                    let tag = line_idx >> self.set_shift;
                    let base = set * DCACHE_WAYS;
                    for way in 0..DCACHE_WAYS {
                        let slot_idx = base + way;
                        if self.lines[slot_idx].tag == tag {
                            self.sync_slot(set, slot_idx, ram, writeback, clean, invalidate);
                            break;
                        }
                    }
                }
            }
        } else {
            for set in 0..self.sets {
                let base = set * DCACHE_WAYS;
                for way in 0..DCACHE_WAYS {
                    let slot_idx = base + way;
                    let tag = self.lines[slot_idx].tag;
                    if tag == INVALID_TAG {
                        continue;
                    }
                    let phys = self.line_phys(set, tag);
                    let line_end = phys.saturating_add(self.line_bytes);
                    if intervals.iter().any(|&(s, e)| phys < e && line_end > s) {
                        self.sync_slot(set, slot_idx, ram, writeback, clean, invalidate);
                    }
                }
            }
        }
    }

    /// The way a fill in `set` replaces: an empty way, or else the line filled first. A hit
    /// does not change the order: on the JC3636K718 board, after four fills of one set and a
    /// hit on the first, the next fill evicted that first line in every run.
    #[inline]
    fn victim(&self, set: usize) -> usize {
        let base = set * DCACHE_WAYS;
        let ways = &self.lines[base..base + DCACHE_WAYS];
        ways.iter()
            .position(|line| line.tag == INVALID_TAG)
            .unwrap_or_else(|| {
                (0..DCACHE_WAYS)
                    .min_by_key(|&way| ways[way].born)
                    .expect("four ways")
            })
    }

    /// Finds or allocates the DCache slot for `phys_addr`, asked for at CPU cycle `now`, and
    /// returns `(slot_idx, wait_cycles)`. A hit waits for its word when the line is still
    /// filling. A miss writes back a dirty victim, then fills the line from `ram`, each a
    /// transaction on `queue`, and waits until its word arrives.
    #[inline]
    fn resolve(
        &mut self,
        phys_addr: u32,
        write: bool,
        ram: &mut Backing<'_>,
        timing: &PsramTiming,
        queue: &mut Spi0Queue,
        now: u64,
    ) -> (usize, u64) {
        let line_idx = phys_addr >> self.line_shift;
        let set = (line_idx & self.set_mask) as usize;
        let tag = line_idx >> self.set_shift;
        let base = set * DCACHE_WAYS;
        let word = ((phys_addr & (self.line_bytes - 1)) >> 2) as usize;
        for way in 0..DCACHE_WAYS {
            let slot_idx = base + way;
            let slot = &mut self.lines[slot_idx];
            if slot.tag == tag {
                if write {
                    slot.dirty = true;
                }
                let ready = slot.start + timing.word_ready[word];
                return (slot_idx, ready.saturating_sub(now));
            }
        }
        let victim = self.victim(set);
        let slot_idx = base + victim;
        let evicted = self.lines[slot_idx];
        let start = self.slot_offset(slot_idx);
        let end = start + (self.line_bytes as usize);
        if evicted.tag != INVALID_TAG && evicted.dirty {
            let evict_phys = self.line_phys(set, evicted.tag);
            ram.write_bytes(evict_phys, &self.data[start..end]);
            queue.start(now, timing.writeback_cycles);
        }
        let fill_phys = line_idx << self.line_shift;
        ram.read_bytes(fill_phys, &mut self.data[start..end]);
        let fill = queue.start(now, timing.fill_cycles);
        self.fills += 1;
        self.lines[slot_idx] = Line {
            tag,
            dirty: write,
            start: fill,
            born: self.fills,
        };
        (slot_idx, fill + timing.word_ready[word] - now)
    }

    /// The slot holding the line of `phys_addr`, if any.
    #[inline]
    fn find(&self, phys_addr: u32) -> Option<usize> {
        let line_idx = phys_addr >> self.line_shift;
        let set = (line_idx & self.set_mask) as usize;
        let tag = line_idx >> self.set_shift;
        let base = set * DCACHE_WAYS;
        (base..base + DCACHE_WAYS).find(|&slot| self.lines[slot].tag == tag)
    }

    /// The `width` bytes at `phys_addr` in slot `slot_idx`, zero-extended.
    #[inline]
    fn read(&self, slot_idx: usize, phys_addr: u32, width: Width) -> u32 {
        let off = (phys_addr & (self.line_bytes - 1)) as usize;
        let len = width.bytes() as usize;
        debug_assert!(off + len <= self.line_bytes as usize);
        let at = self.slot_offset(slot_idx) + off;
        self.data[at..at + len]
            .iter()
            .rev()
            .fold(0u32, |acc, &b| (acc << 8) | u32::from(b))
    }

    /// A load of `width` bytes at `phys_addr` at CPU cycle `now` when the line is held, as
    /// `(value, wait_cycles)`. A hit changes nothing in the cache.
    #[inline]
    fn load_hit(
        &self,
        phys_addr: u32,
        width: Width,
        timing: &PsramTiming,
        now: u64,
    ) -> Option<(u32, u64)> {
        let slot_idx = self.find(phys_addr)?;
        let word = ((phys_addr & (self.line_bytes - 1)) >> 2) as usize;
        let ready = self.lines[slot_idx].start + timing.word_ready[word];
        Some((
            self.read(slot_idx, phys_addr, width),
            ready.saturating_sub(now),
        ))
    }

    /// Loads `width` bytes from cached PSRAM at `phys_addr` at CPU cycle `now`, returning
    /// `(value, wait_cycles)`.
    #[inline]
    fn load(
        &mut self,
        phys_addr: u32,
        width: Width,
        ram: &mut Backing<'_>,
        timing: &PsramTiming,
        queue: &mut Spi0Queue,
        now: u64,
    ) -> (u32, u64) {
        let (slot_idx, wait) = self.resolve(phys_addr, false, ram, timing, queue, now);
        (self.read(slot_idx, phys_addr, width), wait)
    }

    /// Writes `width` bytes of `value` at `phys_addr` into slot `slot_idx`, which `resolve` gave
    /// for a store. The bytes stay dirty in the line until written back or evicted.
    #[inline]
    fn write(&mut self, slot_idx: usize, phys_addr: u32, width: Width, value: u32) {
        let off = (phys_addr & (self.line_bytes - 1)) as usize;
        let len = width.bytes() as usize;
        debug_assert!(off + len <= self.line_bytes as usize);
        let at = self.slot_offset(slot_idx) + off;
        self.data[at..at + len].copy_from_slice(&value.to_le_bytes()[..len]);
    }
}

/// 8 MB Octal DDR PSRAM device and its L1 data cache.
#[derive(Clone, Debug)]
pub(crate) struct Psram {
    kind: PsramKind,
    ram: PagedRam,
    /// APS6408L-3OBM-BA Mode Registers MR0..=MR8.
    mode_regs: [u8; 9],
    /// Last `EXTMEM_DCACHE_CTRL_REG` geometry bits (`SIZE_MODE` | `BLOCKSIZE_MODE`).
    dcache_ctrl_geom: u32,
    /// Data-bearing DCache behind `Arc` so checkpoints share it until mutated.
    dcache: Arc<DCache>,
    /// SPI0 time of a data cache line fill or dirty writeback.
    timing: PsramTiming,
    /// SPI0's queue of line transactions.
    queue: Spi0Queue,
    /// The last `EXTMEM_ICACHE_CTRL_REG` value written.
    icache_ctrl: u32,
    /// The instruction cache, from the first instruction-bus access to a PSRAM page on. Behind
    /// `Arc` so checkpoints share it until it changes.
    icache: Option<Arc<ICache>>,
    /// SPI0 time of an instruction cache line fill.
    icache_timing: PsramTiming,
    /// The physical ranges that running SPI2 and SPI3 transfers send from through GDMA.
    watch: Vec<Range<u32>>,
    /// The writes from the data cache or SPI1 that reached a range of `watch`, until taken.
    hits: Vec<Range<u32>>,
    /// The GDMA streams that feed SPI2 and SPI3 transfers from PSRAM, until their transfers end.
    streams: Vec<DmaStream>,
    /// The earliest cycle one of `streams` asks for SPI0, `u64::MAX` when none does.
    next_ask: u64,
}

impl Psram {
    /// Creates a powered-on Octal DDR PSRAM with APS6408L-3OBM-BA reset mode registers.
    pub(crate) fn new(kind: PsramKind) -> Psram {
        // APS6408L-3OBM-BA datasheet Mode Register Table & ESP-IDF `esp_psram_impl_octal.c`:
        // - MR0 = 0x09: LT=0 (Variable), RL=0b010 (LC=5), DriveStrength=0b01 (1/2)
        // - MR1 = 0x0D: Vendor ID = 0x0D (AP Memory, read-only)
        // - MR2 = 0x8B: Good-Die=1 (Pass), Dev ID=0b01 (Gen 2), Density=0b011 (64 Mbit = 8 MB, RO)
        // - MR3 = 0x40: VCC=1 (3.0 V), SRF=0 (Slow Refresh, read-only)
        // - MR4 = 0x40: WLC=0b010 (5 cycles), RF=0, PASR=0 (Full array)
        // - MR8 = 0x05: BT=1 (Hybrid Wrap), BL=0b01 (32-byte wrap)
        let mut mode_regs = [0u8; 9];
        mode_regs[0] = 0x09;
        mode_regs[1] = 0x0d;
        mode_regs[2] = 0x8b;
        mode_regs[3] = 0x40;
        mode_regs[4] = 0x40;
        mode_regs[8] = 0x05;

        // Default DCache geometry: 32 KB, 4-way, 32-byte line (`BLOCKSIZE_MODE = 1`, bit 3 set).
        let default_ctrl = 1 << 3;
        let dcache = DCache::from_ctrl(default_ctrl);
        let timing = PsramTiming::compute(Spi0Regs::default(), dcache.line_bytes, 2);
        let icache_timing = PsramTiming::compute(Spi0Regs::default(), icache::line_bytes(0), 2);
        Psram {
            kind,
            ram: PagedRam::new(0, kind.size_bytes()),
            mode_regs,
            dcache_ctrl_geom: default_ctrl & 0x1c,
            dcache: Arc::new(dcache),
            timing,
            queue: Spi0Queue::default(),
            icache_ctrl: 0,
            icache: None,
            icache_timing,
            watch: Vec::new(),
            hits: Vec::new(),
            streams: Vec::new(),
            next_ask: u64::MAX,
        }
    }

    /// Starts the GDMA stream `plan` describes, which feeds a transfer from PSRAM.
    pub(crate) fn stream(&mut self, plan: StreamPlan) {
        let burst = self.timing.dma_burst_cycles(plan.block);
        self.streams.push(DmaStream::new(plan, burst));
        self.next_ask = self.next_ask.min(self.streams.last().expect("pushed").ask);
    }

    /// Whether a GDMA stream feeds a transfer that runs at `now`.
    pub(crate) fn streams_at(&self, now: Tick) -> Option<usize> {
        self.streams
            .iter()
            .find(|stream| stream.end > now)
            .map(|stream| stream.port)
    }

    /// Runs on SPI0's queue every GDMA burst that asks for it by cycle `now`, before a
    /// transaction the caches ask for at `now`.
    #[inline]
    fn settle(&mut self, now: u64) {
        if now >= self.next_ask {
            self.settle_streams(now);
        }
    }

    fn settle_streams(&mut self, now: u64) {
        loop {
            let first = (0..self.streams.len())
                .filter(|&k| self.streams[k].ask <= now)
                .min_by_key(|&k| (self.streams[k].ask, self.streams[k].port));
            let Some(k) = first else {
                break;
            };
            self.streams[k].issue(&mut self.queue);
        }
        self.next_ask = self
            .streams
            .iter()
            .map(|stream| stream.ask)
            .min()
            .unwrap_or(u64::MAX);
    }

    /// Ends the streams whose transfers have ended by `now`, which every core has reached, and
    /// returns the first of them that underflowed, as its port and its transfer's start and
    /// end.
    pub(crate) fn finish_streams(&mut self, now: Tick) -> Option<(usize, Tick, Tick)> {
        if self.streams.iter().all(|stream| stream.end > now) {
            return None;
        }
        let mut underflowed: Option<(usize, Tick, Tick)> = None;
        while let Some(k) = (0..self.streams.len())
            .filter(|&k| self.streams[k].end <= now)
            .min_by_key(|&k| (self.streams[k].end, self.streams[k].port))
        {
            // Every burst of the transfer asked by its end, unless it was already late.
            let end_cycle = self.streams[k].end_cycle;
            self.settle_streams(end_cycle);
            let stream = self.streams.remove(k);
            if (stream.underflow || stream.ask != u64::MAX) && underflowed.is_none() {
                underflowed = Some((stream.port, stream.start, stream.end));
            }
        }
        self.next_ask = self
            .streams
            .iter()
            .map(|stream| stream.ask)
            .min()
            .unwrap_or(u64::MAX);
        underflowed
    }

    /// The data cache and the PSRAM array behind it.
    fn split(&mut self) -> (&mut DCache, Backing<'_>) {
        let backing = Backing {
            ram: &mut self.ram,
            watch: &self.watch,
            hits: &mut self.hits,
        };
        (Arc::make_mut(&mut self.dcache), backing)
    }

    /// Appends the `len` bytes at physical `phys` to `data` as GDMA reads them: from the PSRAM
    /// array, not the data cache, so a store the cache holds dirty is not among them (ESP32-S3
    /// TRM v1.8 §4.3.4, where software keeps the two consistent, as IDF's `esp_cache_msync`
    /// does before a transfer). `None` when the range runs past the PSRAM.
    pub(crate) fn dma_read(&self, phys: u32, len: u32, data: &mut Vec<u8>) -> Option<()> {
        let end = u64::from(phys) + u64::from(len);
        if end > self.size() as u64 {
            return None;
        }
        let at = data.len();
        data.resize(at + len as usize, 0);
        self.ram.read_bytes(phys, &mut data[at..]);
        Some(())
    }

    /// Sets the physical ranges that running transfers send from, whose writes [`Self::take_hits`]
    /// returns.
    pub(crate) fn watch(&mut self, ranges: Vec<Range<u32>>) {
        self.watch = ranges;
    }

    /// Whether a write reached a watched range since the last [`Self::take_hits`].
    #[inline]
    pub(crate) fn has_hits(&self) -> bool {
        !self.hits.is_empty()
    }

    /// The writes into a watched range since the last call.
    #[inline]
    pub(crate) fn take_hits(&mut self) -> Option<Vec<Range<u32>>> {
        if self.hits.is_empty() {
            return None;
        }
        Some(std::mem::take(&mut self.hits))
    }

    pub(crate) fn size(&self) -> usize {
        self.kind.size_bytes()
    }

    #[cfg(test)]
    pub(crate) fn timing(&self) -> PsramTiming {
        self.timing
    }

    #[cfg(test)]
    pub(crate) fn page_copies(&self) -> u64 {
        self.ram.page_copies()
    }

    /// Updates DCache geometry when `EXTMEM_DCACHE_CTRL_REG` changes `SIZE_MODE` or
    /// `BLOCKSIZE_MODE`, and recomputes miss timing.
    pub(crate) fn set_dcache_ctrl(&mut self, ctrl: u32, spi0: Spi0Regs, cpu_ticks: u64) {
        let geom = ctrl & 0x1c;
        if geom != self.dcache_ctrl_geom {
            self.dcache_ctrl_geom = geom;
            self.dcache = Arc::new(DCache::from_ctrl(ctrl));
        }
        self.recompute_timing(spi0, cpu_ticks);
    }

    /// Recomputes cached fill and writeback CPU cycle costs from SPI0 registers and CPU clock.
    pub(crate) fn recompute_timing(&mut self, spi0: Spi0Regs, cpu_ticks: u64) {
        self.timing = PsramTiming::compute(spi0, self.dcache.line_bytes, cpu_ticks);
        self.icache_timing =
            PsramTiming::compute(spi0, icache::line_bytes(self.icache_ctrl), cpu_ticks);
    }

    /// Whether the chip has the data cache geometry `EXTMEM_DCACHE_CTRL_REG` sets. A PSRAM
    /// access through one it lacks ends the run.
    #[inline]
    pub(crate) fn dcache_geometry_exists(&self) -> bool {
        dcache_geometry_exists(self.dcache_ctrl_geom)
    }

    /// Whether the chip has the instruction cache geometry `EXTMEM_ICACHE_CTRL_REG` sets. A
    /// fetch or load through the running instruction cache in one it lacks ends the run.
    #[inline]
    pub(crate) fn icache_geometry_exists(&self) -> bool {
        icache::geometry_exists(self.icache_ctrl)
    }

    /// Takes a write of `ctrl` to `EXTMEM_ICACHE_CTRL_REG`. A new geometry empties a running
    /// instruction cache.
    pub(crate) fn set_icache_ctrl(&mut self, ctrl: u32, spi0: Spi0Regs, cpu_ticks: u64) {
        let reshaped = (ctrl ^ self.icache_ctrl) & icache::GEOMETRY != 0;
        self.icache_ctrl = ctrl;
        if reshaped && self.icache.is_some() {
            self.icache = Some(Arc::new(ICache::new(ctrl)));
        }
        self.recompute_timing(spi0, cpu_ticks);
    }

    /// Whether the instruction cache runs, which it does from the first instruction-bus access
    /// to a PSRAM page on.
    #[inline]
    pub(crate) fn icache_runs(&self) -> bool {
        self.icache.is_some()
    }

    /// Starts the instruction cache, empty.
    pub(crate) fn start_icache(&mut self) {
        if self.icache.is_none() {
            self.icache = Some(Arc::new(ICache::new(self.icache_ctrl)));
        }
    }

    /// Applies a write of `ctrl` to `EXTMEM_ICACHE_SYNC_CTRL_REG` to a running instruction cache.
    pub(crate) fn sync_icache(&mut self, ctrl: u32, addr: u32, size: u32) {
        if let Some(cache) = self.icache.as_mut() {
            Arc::make_mut(cache).sync(ctrl, addr, size);
        }
    }

    /// The word at instruction-bus address `addr`, a multiple of 4, when the running instruction
    /// cache holds its line, and the CPU cycle the word at `needs`, in the same line, reaches the
    /// core, which is later than now while the line fills.
    #[inline]
    pub(crate) fn icache_hit(&mut self, addr: u32, needs: u32) -> Option<(u32, u64)> {
        let timing = self.icache_timing;
        let cache = Arc::make_mut(self.icache.as_mut()?);
        let (word, slot) = cache.hit(addr)?;
        Some((word, cache.ready(slot, needs, &timing)))
    }

    /// The cycle the word at instruction-bus address `addr` reaches the core, when the running
    /// instruction cache holds or fills its line. Looking does not count as a use of the line.
    #[inline]
    pub(crate) fn icache_ready(&self, addr: u32) -> Option<u64> {
        let cache = self.icache.as_deref()?;
        let slot = cache.holds(addr)?;
        Some(cache.ready(slot, addr, &self.icache_timing))
    }

    /// The running instruction cache's line size, in bytes.
    pub(crate) fn icache_line_bytes(&self) -> u32 {
        self.icache
            .as_deref()
            .map_or(icache::line_bytes(self.icache_ctrl), ICache::line_bytes)
    }

    /// CPU cycles from the instruction fetch holding the last word of a line until it asks for
    /// the next line.
    pub(crate) fn fetch_ahead_delay(&self) -> u64 {
        self.icache_timing.fetch_ahead_delay
    }

    /// Fills the line of instruction-bus address `addr` from `bytes`, read through the MMU from
    /// flash, which costs no time, and returns the word at `addr`.
    pub(crate) fn icache_fill(&mut self, addr: u32, bytes: &[u8]) -> u32 {
        let cache = self.icache.as_mut().expect("a running instruction cache");
        Arc::make_mut(cache).fill(addr, bytes, icache::UNTIMED)
    }

    /// Fills the line of instruction-bus address `addr` from PSRAM at `phys`, the line's first
    /// byte, as a transaction asked for on SPI0 at CPU cycle `at`. Returns the word at `addr`
    /// and the cycle the word at `needs`, in the same line, reaches the core. The fill reads
    /// PSRAM itself, not the data cache, so a store the data cache has not written back is not
    /// in it.
    pub(crate) fn icache_fill_psram(
        &mut self,
        addr: u32,
        phys: u32,
        needs: u32,
        at: u64,
    ) -> (u32, u64) {
        let mut line = [0u8; 32];
        let line = &mut line[..self.icache_line_bytes() as usize];
        self.ram.read_bytes(phys, line);
        self.settle(at);
        let timing = self.icache_timing;
        let start = self.queue.start(at, timing.fill_cycles);
        let cache = Arc::make_mut(self.icache.as_mut().expect("a running instruction cache"));
        let (word, slot) = cache.fill_slot(addr, line, start);
        (word, cache.ready(slot, needs, &timing))
    }

    #[cfg(test)]
    pub(crate) fn icache_timing(&self) -> PsramTiming {
        self.icache_timing
    }

    /// Applies an `EXTMEM_DCACHE_SYNC_CTRL_REG` invalidate / writeback / clean operation per
    /// ESP32-S3 TRM v1.8 §3.3.3.3 (Cache Operations) and `extmem_reg.h` lines 161–206.
    ///
    /// `EXTMEM_DCACHE_SYNC_SIZE_REG` bits `22:0` hold the count of cache blocks (`line_bytes`
    /// each), matching `extmem_reg.h` line 201 and ROM `Cache_Op_Addr`; `0` targets all DCache
    /// lines (`Cache_Invalidate_DCache_All`, `Cache_WriteBack_All`, `Cache_Clean_All`).
    pub(crate) fn sync_dcache(
        &mut self,
        sync_ctrl: u32,
        vaddr: u32,
        sync_size: u32,
        flash: Option<&Flash>,
    ) {
        let invalidate = sync_ctrl & SYNC_INVALIDATE != 0;
        let writeback = sync_ctrl & SYNC_WRITEBACK != 0;
        let clean = sync_ctrl & SYNC_CLEAN != 0;
        if !invalidate && !writeback && !clean {
            return;
        }
        let blocks = sync_size & 0x7f_ffff;
        if blocks == 0 {
            let (dcache, mut ram) = self.split();
            dcache.sync_all(&mut ram, writeback, clean, invalidate);
            return;
        }
        let Some(flash) = flash else {
            return;
        };
        let line_bytes = self.dcache.line_bytes;
        let mut at = vaddr & !(line_bytes - 1);
        let mut left = u64::from(blocks) * u64::from(line_bytes);
        let psram_size = self.kind.size_bytes() as u32;
        let mut intervals: Vec<(u32, u32)> = Vec::new();
        // Walk page-by-page across `[start, start + blocks * line_bytes)` because virtual pages
        // can map non-contiguous physical PSRAM pages.
        while left > 0 {
            let page_rem = u64::from(super::flash::PAGE - (at & (super::flash::PAGE - 1)));
            let chunk = left.min(page_rem) as u32;
            if super::flash::DROM.contains(&at)
                && let Some(phys) = flash.psram_addr(at)
                && phys < psram_size
            {
                let end = phys.saturating_add(chunk).min(psram_size);
                if let Some(last) = intervals.last_mut()
                    && last.1 == phys
                {
                    last.1 = end;
                } else {
                    intervals.push((phys, end));
                }
            }
            left -= u64::from(chunk);
            match at.checked_add(chunk) {
                Some(next) => at = next,
                None => break,
            }
        }
        let (dcache, mut ram) = self.split();
        dcache.sync_phys_intervals(&intervals, &mut ram, writeback, clean, invalidate);
    }

    /// Reads `len` mode register bytes starting at `addr` (`OPI_PSRAM_REG_READ`, `0x4040`).
    pub(crate) fn read_mode_regs(&self, addr: u32, len: usize) -> Result<Vec<u8>, &'static str> {
        let start = addr as usize;
        if len == 0 || len > 4 || start >= self.mode_regs.len() {
            return Err("psram_mode_reg");
        }
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            let idx = start + i;
            out.push(self.mode_regs.get(idx).copied().unwrap_or(0));
        }
        Ok(out)
    }

    /// Writes mode register bytes starting at `addr` (`OPI_PSRAM_REG_WRITE`, `0xC0C0`).
    /// Writable registers are MR0, MR4 and MR8; writes to read-only MR1–MR3 are ignored (as when
    /// IDF issues a 16-bit write at MR0, whose second byte lands on MR1).
    pub(crate) fn write_mode_regs(&mut self, addr: u32, data: &[u8]) -> Result<(), &'static str> {
        let start = addr as usize;
        if data.is_empty() || data.len() > 4 || start >= self.mode_regs.len() {
            return Err("psram_mode_reg");
        }
        for (i, &byte) in data.iter().enumerate() {
            let idx = start + i;
            if matches!(idx, 0 | 4 | 8) {
                self.mode_regs[idx] = byte;
            }
        }
        Ok(())
    }

    /// Reads `len` bytes directly from physical PSRAM over SPI1 CS1 (`OPI_PSRAM_SYNC_READ`).
    ///
    /// When high-speed MSPI timing tuning is active (`SPI_MEM_SPI_SMEM_TIMING_CLK_ENA` set with
    /// MSPI core clock > 80 MHz), checks whether `(din_mode, din_num, extra_dummy)` lies inside
    /// the nominal sampling eye centered on Espressif's default tuning point so IDF's timing
    /// sweep succeeds cleanly and selects the default point without a fallback warning.
    pub(crate) fn spi_read(
        &self,
        addr: u32,
        len: usize,
        spi0: Spi0Regs,
        spi1_dummy_cycles: u32,
    ) -> Result<Vec<u8>, &'static str> {
        let start = addr as usize;
        let end = start.checked_add(len).ok_or("psram_past_end")?;
        if end > self.size() {
            return Err("psram_past_end");
        }
        let mut out = vec![0u8; len];
        if len > 0 {
            self.ram.read_bytes(addr, &mut out);
        }
        if spi0.timing_tuning_active() && !in_tuning_eye(spi0, spi1_dummy_cycles) {
            for b in &mut out {
                *b ^= 0xff;
            }
        }
        Ok(out)
    }

    /// Writes `data` directly to physical PSRAM over SPI1 CS1 (`OPI_PSRAM_SYNC_WRITE`).
    pub(crate) fn spi_write(&mut self, addr: u32, data: &[u8]) -> Result<(), &'static str> {
        let start = addr as usize;
        let end = start.checked_add(data.len()).ok_or("psram_past_end")?;
        if end > self.size() {
            return Err("psram_past_end");
        }
        let (dcache, mut ram) = self.split();
        ram.write_bytes(addr, data);
        if !data.is_empty() {
            let range = [(addr, end as u32)];
            dcache.sync_phys_intervals(&range, &mut ram, false, false, true);
        }
        Ok(())
    }

    /// Cached data-bus load from physical PSRAM address `phys_addr` at CPU cycle `now`. Returns
    /// `(value, wait_cycles)`.
    #[inline]
    pub(crate) fn load(&mut self, phys_addr: u32, width: Width, now: u64) -> (u32, u64) {
        if let Some(hit) = self.dcache.load_hit(phys_addr, width, &self.timing, now) {
            return hit;
        }
        self.settle(now);
        let timing = self.timing;
        let mut queue = self.queue;
        let (dcache, mut ram) = self.split();
        let out = dcache.load(phys_addr, width, &mut ram, &timing, &mut queue, now);
        self.queue = queue;
        out
    }

    /// Cached data-bus store to physical PSRAM address `phys_addr` at CPU cycle `now`. Returns
    /// `wait_cycles`.
    #[inline]
    pub(crate) fn store(&mut self, phys_addr: u32, width: Width, value: u32, now: u64) -> u64 {
        self.settle(now);
        let timing = self.timing;
        let mut queue = self.queue;
        let (dcache, mut ram) = self.split();
        let (slot_idx, wait) = dcache.resolve(phys_addr, true, &mut ram, &timing, &mut queue, now);
        dcache.write(slot_idx, phys_addr, width, value);
        self.queue = queue;
        wait
    }
}

/// Whether `(din_mode, din_num, spi1_dummy_cycles)` lies inside the nominal high-speed octal DDR
/// sampling eye during `mspi_timing_psram_tuning()`.
///
/// ESP-IDF v5.5.5 `mspi_timing_tuning_configs.h`:
/// - At 160 MHz core clock / 80 MHz DTR (`MSPI_TIMING_PSRAM_CONFIG_TABLE_CORE_CLK_160M_MODULE_CLK_80M_DTR_MODE`),
///   `default_config_id` is 5 (`{din_mode=4, din_num=0, extra_dummy=2}`), flanked by index 4
///   (`{1, 0, 1}`) and index 6 (`{0, 0, 1}`). With `OCT_PSRAM_RD_DUMMY_NUM = 18` (`USR_DUMMY_CYCLELEN`
///   = `18 + extra_dummy`), `spi1_dummy_cycles` (`USR_DUMMY_CYCLELEN + 1`) is `19 + extra_dummy`
///   (or `18 + extra_dummy` if ROM writes `dummy_bits - 1`). We accept indices 4, 5, and 6 so
///   `consecutive_length == 3`, `end == 6`, and `s_select_best_tuning_config_dtr` picks `end - 1 = 5`.
/// - At 240 MHz core clock / 120 MHz DTR, `default_config_id` is 1 (`{4, 1, 2}`), flanked by
///   index 2 (`{1, 0, 1}`) and index 3 (`{4, 0, 2}`).
fn in_tuning_eye(spi0: Spi0Regs, spi1_dummy_cycles: u32) -> bool {
    let din_mode = spi0.din_mode();
    let din_num = spi0.din_num();
    // Base `OCT_PSRAM_RD_DUMMY_NUM` is 18 (`2 * (10 - 1)`). `esp_rom_opiflash_exec_cmd` adds
    // `g_rom_spiflash_dummy_len_plus[1]` (which holds `extra_dummy_len`) to `dummy_bits`, so
    // `USR_DUMMY_CYCLELEN` is `18 + extra_dummy_len` (or `17 + extra_dummy_len`), making
    // `spi1_dummy_cycles` = `USR_DUMMY_CYCLELEN + 1` in `{18..=25}`.
    // We check `(din_mode, din_num)` against the 3-point eye and ensure the dummy cycle count
    // corresponds to the matching `extra_dummy` (1 for din_mode 0/1, 2 for din_mode 4), rejecting
    // duplicate `(din_mode, din_num)` entries later in the 14-point table that have higher dummy.
    match spi0.core_clk_mhz() {
        160 => matches!(
            (din_mode, din_num, spi1_dummy_cycles),
            // Index 4: {1, 0, extra_dummy=1}
            (1, 0, 19..=20)
            // Index 5 (default): {4, 0, extra_dummy=2}
            | (4, 0, 20..=21)
            // Index 6: {0, 0, extra_dummy=1}
            | (0, 0, 19..=20)
        ),
        240 => matches!(
            (din_mode, din_num, spi1_dummy_cycles),
            // Index 1 (default): {4, 1, extra_dummy=2}
            (4, 1, 20..=21)
            // Index 2: {1, 0, extra_dummy=1}
            | (1, 0, 19..=20)
            // Index 3: {4, 0, extra_dummy=2}
            | (4, 0, 20..=21)
        ),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_registers_hold_aps6408l_defaults_and_keep_read_only_ids() {
        let mut psram = Psram::new(PsramKind::Octal8Mb);
        assert_eq!(psram.read_mode_regs(0, 2), Ok(vec![0x09, 0x0d]));
        assert_eq!(psram.read_mode_regs(2, 2), Ok(vec![0x8b, 0x40]));
        assert_eq!(psram.read_mode_regs(4, 1), Ok(vec![0x40]));
        assert_eq!(psram.read_mode_regs(8, 1), Ok(vec![0x05]));

        // Writing 16 bits at MR0 updates MR0 and leaves read-only MR1 unchanged.
        psram.write_mode_regs(0, &[0x28, 0xff]).unwrap();
        assert_eq!(psram.read_mode_regs(0, 2), Ok(vec![0x28, 0x0d]));
        // Writing MR8 updates MR8 even with a trailing second byte.
        psram.write_mode_regs(8, &[0x03, 0xaa]).unwrap();
        assert_eq!(psram.read_mode_regs(8, 1), Ok(vec![0x03]));
    }

    /// SPI0 as IDF's `esp_psram_impl_octal.c` programs it for 80 MHz octal DDR, with the MSPI
    /// timing tuning word `cali`.
    fn idf_80m_spi0(cali: u32) -> Spi0Regs {
        Spi0Regs {
            cache_sctrl: SCTRL_SRAM_OCT
                | SCTRL_USR_RD_SRAM_DUMMY
                | SCTRL_USR_WR_SRAM_DUMMY
                | (31 << 14)
                | (17 << 6)
                | (7 << 22),
            sram_drd_cmd: 15 << 28,
            sram_clk: (1 << 16) | 1, // div 2 -> 80 MHz from 160 MHz core clock
            smem_timing_cali: cali,
            smem_din_mode: 0x0492_4924,
            smem_din_num: 0,
            smem_ac: AC_CS_SETUP | AC_CS_HOLD | (3 << 2) | (3 << 7) | (2 << 25),
            core_clk_sel: 2, // 160 MHz
        }
    }

    #[test]
    fn timing_follows_the_registers_and_the_board_at_240mhz_cpu() {
        // The JC3636K718 board's tuning point, extra dummy 1 (`TIMING_CALI` = 0x7), with a
        // 32-byte line at 240 MHz CPU (2 ticks per CPU cycle):
        // fill = (4+1+2+16+4)*6 + (18+1+3)*3 = 162 + 66 = 228 ticks, + 14 -> 121 cycles
        // wb   = (4+1+2+16+4)*6 + (8+3)*3    = 162 + 33 = 195 ticks, + 5  -> 100 cycles
        // word w = (4+1+2)*6 + 19*3 + 12 + 49 + 12w = 160 + 12w ticks -> 80 + 6w cycles
        let t = PsramTiming::compute(idf_80m_spi0(0x7), 32, 2);
        assert_eq!(t.fill_cycles, 121);
        assert_eq!(t.writeback_cycles, 100);
        assert_eq!(t.word_ready[..8], [80, 86, 92, 98, 104, 110, 116, 122]);
        assert_eq!(t.fetch_ahead_delay, 1);
        // A GDMA burst holds SPI0 for a fill less its CS hold, 4 SPI clocks, 24 ticks:
        // 32 bytes 228 - 24 + 14 = 218 ticks -> 109 cycles, and 8 SPI clocks less or more for
        // 16 or 64 bytes.
        assert_eq!(t.dma_burst, [85, 109, 157]);
        // The tuning point orbe's sampling eye picks, extra dummy 2, costs one MSPI core clock
        // more on every read: 1.5 CPU cycles, rounded up.
        let t = PsramTiming::compute(idf_80m_spi0(0xb), 32, 2);
        assert_eq!(t.fill_cycles, 123);
        assert_eq!(t.writeback_cycles, 100);
        assert_eq!(t.word_ready[..8], [82, 88, 94, 100, 106, 112, 118, 124]);
        assert_eq!(t.dma_burst_cycles(32), 111);
        // A 16-byte line holds SPI0 8 SPI clocks less, and its words arrive as before.
        let t16 = PsramTiming::compute(idf_80m_spi0(0xb), 16, 2);
        assert_eq!(t16.fill_cycles, 123 - 24);
        assert_eq!(t16.word_ready, t.word_ready);
    }

    #[test]
    fn dcache_holds_dirty_data_through_writeback_clean_invalidate_and_eviction() {
        let mut psram = Psram::new(PsramKind::Octal8Mb);
        // Each access comes 1000 cycles after the last, with SPI0 idle, so a miss on word 0
        // waits for word 0 alone.
        let mut now = 0;
        let mut at = || {
            now += 1000;
            now
        };
        let miss = psram.timing().word_ready[0];
        let wb = psram.timing().writeback_cycles;
        assert_eq!(miss, 82);
        assert_eq!(wb, 100);

        // First read of line 0 misses; second word in same 32-byte line hits.
        assert_eq!(psram.load(0x0000, Width::Word, at()), (0, miss));
        assert_eq!(psram.load(0x0004, Width::Word, at()), (0, 0));

        // Store X to line 0 hits (0 cycles) and stays in DCache only until writeback or eviction.
        assert_eq!(psram.store(0x0000, Width::Word, 0x1111_1111, at()), 0);
        assert_eq!(psram.load(0x0000, Width::Word, at()), (0x1111_1111, 0));
        assert_eq!(
            psram.ram.read(0x0000, Width::Word),
            0,
            "backing PSRAM untouched before writeback or eviction"
        );

        // WRITEBACK flushes X to backing PSRAM and keeps the line valid (next load hits).
        psram.sync_dcache(SYNC_WRITEBACK, 0, 0, None);
        assert_eq!(psram.ram.read(0x0000, Width::Word), 0x1111_1111);
        assert_eq!(psram.load(0x0000, Width::Word, at()), (0x1111_1111, 0));

        // Store Y (dirty), then INVALIDATE without writeback: dirty Y is discarded and reload sees X.
        assert_eq!(psram.store(0x0000, Width::Word, 0x2222_2222, at()), 0);
        assert_eq!(psram.load(0x0000, Width::Word, at()), (0x2222_2222, 0));
        psram.sync_dcache(SYNC_INVALIDATE, 0, 0, None);
        assert_eq!(psram.load(0x0000, Width::Word, at()), (0x1111_1111, miss));

        // Store Z (dirty), then CLEAN: clears dirty bit without writing back to PSRAM.
        // Line stays valid with Z on hit, but eviction costs fill only (no writeback) and loses Z.
        assert_eq!(psram.store(0x0000, Width::Word, 0x3333_3333, at()), 0);
        psram.sync_dcache(SYNC_CLEAN, 0, 0, None);
        assert_eq!(psram.ram.read(0x0000, Width::Word), 0x1111_1111);
        assert_eq!(psram.load(0x0000, Width::Word, at()), (0x3333_3333, 0));

        // Fill the other 3 ways of set 0 (4-way 32 KB 32 B -> 256 sets -> stride 8192 B = 0x2000).
        // The 5th line evicts the cleaned way 0, the first filled, with NO writeback, and Z is
        // dropped.
        for k in 1..4u32 {
            assert_eq!(psram.load(k * 0x2000, Width::Word, at()), (0, miss));
        }
        assert_eq!(psram.load(4 * 0x2000, Width::Word, at()), (0, miss));
        assert_eq!(psram.ram.read(0x0000, Width::Word), 0x1111_1111);

        // Now dirty way 0 (`0x0000`) and evict all 4 ways of set 0: the dirty eviction writes
        // back first, then fills, and commits the dirty word to backing PSRAM.
        psram.sync_dcache(SYNC_INVALIDATE, 0, 0, None);
        assert_eq!(psram.store(0x0000, Width::Word, 0x1234_5678, at()), miss);
        for k in 1..4u32 {
            assert_eq!(psram.load(k * 0x2000, Width::Word, at()), (0, miss));
        }
        assert_eq!(psram.load(4 * 0x2000, Width::Word, at()), (0, wb + miss));
        assert_eq!(psram.ram.read(0x0000, Width::Word), 0x1234_5678);
    }

    #[test]
    fn a_miss_waits_for_its_word_and_queues_behind_spi0() {
        let mut psram = Psram::new(PsramKind::Octal8Mb);
        let t = psram.timing();
        // Word 5 of an idle line arrives 5 words after word 0.
        assert_eq!(psram.load(0x0014, Width::Word, 1000).1, t.word_ready[5]);
        // A second access to the filling line waits for its own word: word 7, and word 0 at once.
        assert_eq!(psram.load(0x001c, Width::Word, 1000).1, t.word_ready[7]);
        assert_eq!(psram.load(0x0000, Width::Word, 1000).1, t.word_ready[0]);
        assert_eq!(psram.load(0x0000, Width::Word, 1000 + t.word_ready[0]).1, 0);
        // A store waits as a load does.
        assert_eq!(psram.store(0x0018, Width::Word, 1, 1000), t.word_ready[6]);
        // A miss 10 cycles after the first starts when SPI0 frees, a fill later.
        let wait = psram.load(0x0020, Width::Word, 1010).1;
        assert_eq!(wait, t.fill_cycles - 10 + t.word_ready[0]);
        // A store miss queues the same way.
        let wait = psram.store(0x0040, Width::Word, 1, 1010);
        assert_eq!(wait, 2 * t.fill_cycles - 10 + t.word_ready[0]);
        // Long after, SPI0 is idle again.
        assert_eq!(psram.load(0x0060, Width::Word, 5000).1, t.word_ready[0]);
    }

    /// A stream from linked cycle 0 whose data leaves from cycle `data`, one byte every 12
    /// cycles (40 MHz on four lanes at 240 MHz), with `segments` from PSRAM in 32-byte bursts.
    fn plan(data: u64, total: u32, segments: Vec<Segment>) -> StreamPlan {
        StreamPlan {
            port: 0,
            start: Tick(0),
            end: Tick(2 * (data + 12 * u64::from(total))),
            end_cycle: data + 12 * u64::from(total),
            segments,
            total,
            block: 32,
            linked: 0,
            data,
            ticks_per_byte: 24,
            cpu_ticks: 2,
        }
    }

    #[test]
    fn gdma_bursts_queue_on_spi0_first_come_first_served() {
        let mut psram = Psram::new(PsramKind::Octal8Mb);
        let t = psram.timing();
        let burst = t.dma_burst_cycles(32);
        let segment = Segment {
            at: 0,
            len: 4096,
            phys: 0x1_0000,
        };
        psram.stream(plan(10_000, 4096, vec![segment]));
        // The FIFOs fill from cycle 0, 168 bytes, 5 bursts one after another, and the sixth asks
        // once SPI2 has sent byte 23, which frees room for bytes 160 to 191. A miss at cycle 0
        // waits for the first, which asked at the same cycle, and the second then waits for the
        // miss.
        assert_eq!(psram.load(0, Width::Word, 0).1, burst + t.word_ready[0]);
        // A miss at the cycle the sixth asks waits for it: the burst goes first.
        let sixth = 10_000 + 23 * 12;
        psram.load(0x100, Width::Word, sixth - 200);
        let wait = psram.load(0x200, Width::Word, sixth).1;
        assert_eq!(wait, burst + t.word_ready[0]);
        // The bursts kept up, so the transfer ends clean.
        assert_eq!(psram.finish_streams(Tick(2 * (10_000 + 12 * 4096))), None);

        // A transfer whose data starts before its first burst can land underflows, and bytes
        // from SRAM between its PSRAM stretches take no SPI0 time.
        let mut psram = Psram::new(PsramKind::Octal8Mb);
        let from = |at| {
            vec![Segment {
                at,
                len: 64,
                phys: 0,
            }]
        };
        psram.stream(plan(10, 192, from(0)));
        let end = Tick(2 * (10 + 12 * 192));
        assert_eq!(psram.finish_streams(Tick(end.0 - 1)), None);
        assert_eq!(psram.finish_streams(end), Some((0, Tick(0), end)));
        let mut psram = Psram::new(PsramKind::Octal8Mb);
        psram.stream(plan(1_000, 192, from(64)));
        psram.finish_streams(end);
        // Two bursts from cycle 0, so SPI0 is free from then.
        assert_eq!(psram.load(0x400, Width::Word, 2 * burst).1, t.word_ready[0]);
    }

    #[test]
    fn replacement_is_first_in_first_out_and_ignores_hits() {
        let mut psram = Psram::new(PsramKind::Octal8Mb);
        let mut now = 0;
        let mut miss = |psram: &mut Psram, addr: u32| {
            now += 1000;
            psram.load(addr, Width::Word, now).1 > 0
        };
        // Four lines of set 0, a hit on the first, then a fifth line: the first goes.
        for k in 0..4u32 {
            assert!(miss(&mut psram, k * 0x2000));
        }
        assert!(!miss(&mut psram, 0));
        assert!(miss(&mut psram, 4 * 0x2000));
        assert!(!miss(&mut psram, 0x2000), "line 1 stays");
        assert!(miss(&mut psram, 0), "line 0, the first filled, went");
    }

    #[test]
    fn cloning_psram_shares_unwritten_pages_and_copies_only_written_ones() {
        let mut psram = Psram::new(PsramKind::Octal8Mb);
        psram.store(0x0000, Width::Word, 0xaaaa_bbbb, 0);
        psram.store(0x2000, Width::Word, 0xcccc_dddd, 0);
        assert_eq!(psram.page_copies(), 0, "dirty writes live in DCache first");
        psram.sync_dcache(SYNC_WRITEBACK, 0, 0, None);
        assert_eq!(psram.page_copies(), 2);

        let snap = psram.clone();
        // Modifying page 0 and writing back copies only page 0, leaving page 2 and the other
        // 2046 pages shared.
        psram.store(0x0004, Width::Word, 0x1111_2222, 0);
        psram.sync_dcache(SYNC_WRITEBACK, 0, 0, None);
        assert_eq!(psram.page_copies(), 3);
        assert_eq!(snap.ram.read(0x0004, Width::Word), 0);
        assert_eq!(psram.ram.read(0x0004, Width::Word), 0x1111_2222);
    }
}
