//! External octal DDR PSRAM on SPI0/SPI1 CS1, and its data-cache timing model.
//!
//! Models the 8 MB (64 Mbit) 3.0 V AP Memory APS6408L-3OBM-BA octal DDR PSRAM inside the
//! ESP32-S3R8 / ESP32-S3-WROOM-1-N16R8 package:
//! - Backing storage in 4 KB copy-on-write pages (`orbe_xtensa::PagedRam`), so engine checkpoints
//!   and rewinds copy only pages modified since the last landing.
//! - Mode registers MR0–MR4 and MR8 (`OPI_PSRAM_REG_READ` `0x4040` / `OPI_PSRAM_REG_WRITE`
//!   `0xC0C0`) and direct memory reads/writes (`OPI_PSRAM_SYNC_READ` `0x0000` /
//!   `OPI_PSRAM_SYNC_WRITE` `0x8080`) over SPI1 CS1 in octal DDR mode, including the MSPI input
//!   delay sampling eye for ESP-IDF's timing tuning sweep.
//! - A timing-only tag/dirty model of the ESP32-S3 data cache (32 KB or 64 KB, 8-way set
//!   associative, 16/32/64-byte lines, write-back / write-allocate with 7-bit tree-PLRU) that
//!   charges SPI0 octal DDR line-fill and dirty-eviction writeback cycles derived from the live
//!   SPI0 clock, CS timing, dummy, and `EXTMEM_DCACHE_CTRL_REG` registers.
//!
//! Sources:
//! - AP Memory APS6408L-3OBM-BA datasheet (64Mb OPI DDR Xccela PSRAM): mode register map and
//!   reset defaults (MR0–MR4, MR8), octal DDR command/address/latency/data wire phases.
//! - ESP-IDF v5.5.5 `components/esp_psram/esp32s3/esp_psram_impl_octal.c`,
//!   `components/esp_hw_support/mspi_timing_tuning/port/esp32s3/mspi_timing_by_mspi_delay.c`,
//!   `components/esp_hw_support/mspi_timing_tuning/port/esp32s3/mspi_timing_tuning_configs.h`,
//!   `components/soc/esp32s3/register/soc/spi_mem_reg.h`, and
//!   `components/soc/esp32s3/register/soc/extmem_reg.h`.

use std::sync::Arc;

use orbe_xtensa::{PagedRam, Width};

use super::flash::Flash;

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
pub(crate) const SPI0_SRAM_DWR_CMD: u32 = 0x4c;
pub(crate) const SPI0_SRAM_CLK: u32 = 0x50;
pub(crate) const SPI0_SMEM_TIMING_CALI: u32 = 0xbc;
pub(crate) const SPI0_SMEM_DIN_MODE: u32 = 0xc0;
pub(crate) const SPI0_SMEM_DIN_NUM: u32 = 0xc4;
pub(crate) const SPI0_SMEM_AC: u32 = 0xdc;
pub(crate) const SPI0_SMEM_DDR: u32 = 0xe4;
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

/// Number of associative ways in the ESP32-S3 DCache (`CONFIG_ESP32S3_DATA_CACHE_8WAYS`).
const DCACHE_WAYS: usize = 8;
const INVALID_TAG: u32 = u32::MAX;

/// Snapshot of SPI0's PSRAM-related registers, read by `Psram` for timing and tuning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Spi0Regs {
    pub(crate) cache_sctrl: u32,
    pub(crate) sram_drd_cmd: u32,
    pub(crate) sram_dwr_cmd: u32,
    pub(crate) sram_clk: u32,
    pub(crate) smem_timing_cali: u32,
    pub(crate) smem_din_mode: u32,
    pub(crate) smem_din_num: u32,
    pub(crate) smem_ac: u32,
    pub(crate) smem_ddr: u32,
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

/// Precomputed CPU wait cycles for a DCache miss on PSRAM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PsramTiming {
    /// Extra CPU cycles for a clean DCache line fill (read miss or write-allocate fill).
    pub(crate) fill_cycles: u64,
    /// Extra CPU cycles to write back an evicted dirty DCache line to PSRAM.
    pub(crate) writeback_cycles: u64,
}

impl PsramTiming {
    /// Computes line-fill and dirty-writeback CPU cycle penalties from SPI0's PSRAM registers,
    /// the DCache line size (`line_bytes`), and the CPU cycle length in 480 MHz ticks (`cpu_ticks`).
    ///
    /// Phase lengths follow ESP-IDF v5.5.5 `esp_psram_impl_octal.c` and APS6408L-3OBM-BA:
    /// - CS setup (`PREP`): `SPI_SMEM_CS_SETUP_TIME + 1` SPI clocks when `SPI_SMEM_CS_SETUP` is set.
    /// - Command: `ceil(cmd_bits / 16)` SPI clocks in octal DDR (2 bytes/clock; 16-bit cmd = 1 clk).
    /// - Address: `ceil(addr_bits / 16)` SPI clocks in octal DDR (32-bit addr = 2 clks).
    /// - Read dummy: `(SRAM_RDUMMY_CYCLELEN + 1)` MSPI core clocks (when `USR_RD_SRAM_DUMMY` set)
    ///   plus `SPI_SMEM_EXTRA_DUMMY_CYCLELEN` core clocks (when `SPI_SMEM_TIMING_CALI` set).
    /// - Write dummy: `(SRAM_WDUMMY_CYCLELEN + 1) + 2` MSPI core clocks (when `USR_WR_SRAM_DUMMY`
    ///   set; IDF encodes `2*(WLC-1) - 1 = 7` for WLC = 5 SPI clocks = 10 core clocks).
    /// - Data: `line_bytes / 2` SPI clocks in octal DDR (8 lanes x 2 edges = 2 bytes/clock).
    /// - CS hold (`DONE`): `SPI_SMEM_CS_HOLD_TIME + 1` SPI clocks when `SPI_SMEM_CS_HOLD` is set.
    /// - CS high (`tSHSL`): `SPI_SMEM_CS_HOLD_DELAY + 1` MSPI core clocks.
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
                u64::from((spi0.cache_sctrl >> 22) & 0x3f) + 1 + 2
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
            (3, 6, 4, 4, 3, 1, 2, 20, 10)
        };

        let data_spi = u64::from(line_bytes / 2);
        let fill_ticks = (cs_setup + cmd_spi + addr_spi + data_spi + cs_hold) * spi_ticks
            + (rd_dummy_core + cs_high_core) * core_ticks;
        let wb_ticks = (cs_setup + cmd_spi + addr_spi + data_spi + cs_hold) * spi_ticks
            + (wr_dummy_core + cs_high_core) * core_ticks;

        PsramTiming {
            fill_cycles: fill_ticks.div_ceil(cpu_ticks),
            writeback_cycles: wb_ticks.div_ceil(cpu_ticks),
        }
    }
}

/// One line in the timing-only DCache tag array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Line {
    tag: u32,
    dirty: bool,
}

impl Default for Line {
    fn default() -> Self {
        Line {
            tag: INVALID_TAG,
            dirty: false,
        }
    }
}

/// Timing-only model of the ESP32-S3 L1 Data Cache tags for PSRAM accesses.
#[derive(Clone, Debug)]
struct DCache {
    size_bytes: u32,
    line_bytes: u32,
    line_shift: u32,
    sets: usize,
    set_mask: u32,
    lines: Vec<Line>,
    /// 7-bit tree-PLRU state per 8-way set.
    plru: Vec<u8>,
}

impl DCache {
    fn from_ctrl(dcache_ctrl: u32) -> DCache {
        let size_bytes = if dcache_ctrl & (1 << 2) != 0 {
            64 * 1024
        } else {
            32 * 1024
        };
        let line_bytes: u32 = match (dcache_ctrl >> 3) & 0x3 {
            0 => 16,
            2 => 64,
            _ => 32,
        };
        let line_shift = line_bytes.trailing_zeros();
        let sets = (size_bytes as usize) / (line_bytes as usize * DCACHE_WAYS);
        DCache {
            size_bytes,
            line_bytes,
            line_shift,
            sets,
            set_mask: (sets as u32) - 1,
            lines: vec![Line::default(); sets * DCACHE_WAYS],
            plru: vec![0; sets],
        }
    }

    fn invalidate_all(&mut self) {
        self.lines.fill(Line::default());
        self.plru.fill(0);
    }

    fn clean_all(&mut self, invalidate: bool) {
        if invalidate {
            self.invalidate_all();
        } else {
            for line in &mut self.lines {
                line.dirty = false;
            }
        }
    }

    /// Invalidates or cleans the physical address range `[phys_start, phys_start + len)`.
    fn sync_phys_range(&mut self, phys_start: u32, len: u32, invalidate: bool, writeback: bool) {
        if len == 0 || len >= self.size_bytes {
            if invalidate {
                self.invalidate_all();
            } else if writeback {
                self.clean_all(false);
            }
            return;
        }
        let first_line = phys_start >> self.line_shift;
        let end = phys_start.saturating_add(len);
        let last_line = end.saturating_sub(1) >> self.line_shift;
        for line_idx in first_line..=last_line {
            let set = (line_idx & self.set_mask) as usize;
            let tag = line_idx >> self.sets.trailing_zeros();
            let base = set * DCACHE_WAYS;
            for way in 0..DCACHE_WAYS {
                let slot = &mut self.lines[base + way];
                if slot.tag == tag {
                    if invalidate {
                        *slot = Line::default();
                    } else if writeback {
                        slot.dirty = false;
                    }
                    break;
                }
            }
        }
    }

    /// Updates 7-bit tree-PLRU bits for accessing `way` (0..8) in `set`.
    #[inline]
    fn touch_plru(&mut self, set: usize, way: usize) {
        let mut bits = self.plru[set];
        let b0 = (way >> 2) & 1;
        let b1 = (way >> 1) & 1;
        let b2 = way & 1;
        // Point each visited node away from the accessed half.
        bits = (bits & !1) | ((b0 ^ 1) as u8);
        let n1 = 1 + b0;
        bits = (bits & !(1 << n1)) | (((b1 ^ 1) as u8) << n1);
        let n2 = 3 + (b0 << 1) + b1;
        bits = (bits & !(1 << n2)) | (((b2 ^ 1) as u8) << n2);
        self.plru[set] = bits;
    }

    /// Picks the PLRU victim way (0..8) in `set`.
    #[inline]
    fn plru_victim(&self, set: usize) -> usize {
        let bits = self.plru[set];
        let b0 = usize::from(bits & 1);
        let b1 = usize::from((bits >> (1 + b0)) & 1);
        let b2 = usize::from((bits >> (3 + (b0 << 1) + b1)) & 1);
        (b0 << 2) | (b1 << 1) | b2
    }

    /// Records a data-bus access to physical PSRAM byte `phys_addr` and returns the wait cycles.
    #[inline]
    fn access(&mut self, phys_addr: u32, write: bool, timing: PsramTiming) -> u64 {
        let line_idx = phys_addr >> self.line_shift;
        let set = (line_idx & self.set_mask) as usize;
        let tag = line_idx >> self.sets.trailing_zeros();
        let base = set * DCACHE_WAYS;
        let mut empty_way = None;
        for way in 0..DCACHE_WAYS {
            let slot = &mut self.lines[base + way];
            if slot.tag == tag {
                if write {
                    slot.dirty = true;
                }
                self.touch_plru(set, way);
                return 0;
            }
            if slot.tag == INVALID_TAG && empty_way.is_none() {
                empty_way = Some(way);
            }
        }
        let victim = empty_way.unwrap_or_else(|| self.plru_victim(set));
        let evicted = self.lines[base + victim];
        let mut wait = timing.fill_cycles;
        if evicted.tag != INVALID_TAG && evicted.dirty {
            wait += timing.writeback_cycles;
        }
        self.lines[base + victim] = Line { tag, dirty: write };
        self.touch_plru(set, victim);
        wait
    }
}

/// 8 MB Octal DDR PSRAM device and its data-cache timing state.
#[derive(Clone, Debug)]
pub(crate) struct Psram {
    kind: PsramKind,
    ram: PagedRam,
    /// APS6408L-3OBM-BA Mode Registers MR0..=MR8.
    mode_regs: [u8; 9],
    /// Last `EXTMEM_DCACHE_CTRL_REG` geometry bits (`SIZE_MODE` | `BLOCKSIZE_MODE`).
    dcache_ctrl_geom: u32,
    /// Timing-only DCache tag array behind `Arc` so checkpoints share it until mutated.
    dcache: Arc<DCache>,
    /// Cached CPU wait cycles for line fills and dirty writebacks.
    timing: PsramTiming,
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

        // Default DCache geometry: 32 KB, 32-byte line (`BLOCKSIZE_MODE = 1`, bit 3 set).
        let default_ctrl = 1 << 3;
        let dcache = DCache::from_ctrl(default_ctrl);
        let timing = PsramTiming::compute(Spi0Regs::default(), dcache.line_bytes, 2);
        Psram {
            kind,
            ram: PagedRam::new(0, kind.size_bytes()),
            mode_regs,
            dcache_ctrl_geom: default_ctrl & 0x1c,
            dcache: Arc::new(dcache),
            timing,
        }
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
    }

    /// Applies an `EXTMEM_DCACHE_SYNC_CTRL_REG` invalidate / writeback / clean operation.
    pub(crate) fn sync_dcache(
        &mut self,
        sync_ctrl: u32,
        vaddr: u32,
        size: u32,
        flash: Option<&Flash>,
    ) {
        let invalidate = sync_ctrl & (SYNC_INVALIDATE | SYNC_CLEAN) != 0;
        let writeback = sync_ctrl & (SYNC_WRITEBACK | SYNC_CLEAN) != 0;
        if !invalidate && !writeback {
            return;
        }
        let dcache = Arc::make_mut(&mut self.dcache);
        if size == 0 || size >= dcache.size_bytes {
            if invalidate {
                dcache.invalidate_all();
            } else {
                dcache.clean_all(false);
            }
            return;
        }
        let Some(flash) = flash else {
            return;
        };
        // Walk page-by-page across `[vaddr, vaddr + size)` because virtual pages can map
        // non-contiguous physical PSRAM pages.
        let mut at = vaddr;
        let mut left = size;
        while left > 0 {
            let page_rem = super::flash::PAGE - (at & (super::flash::PAGE - 1));
            let chunk = left.min(page_rem);
            if let Some(phys) = flash.psram_addr(at) {
                dcache.sync_phys_range(phys, chunk, invalidate, writeback);
            }
            at = at.wrapping_add(chunk);
            left -= chunk;
        }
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
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            let byte = self.ram.read((start + i) as u32, Width::Byte) as u8;
            out.push(byte);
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
        self.ram.write_bytes(addr, data);
        if !data.is_empty() {
            Arc::make_mut(&mut self.dcache).sync_phys_range(addr, data.len() as u32, true, false);
        }
        Ok(())
    }

    /// Cached data-bus load from physical PSRAM address `phys_addr`. Returns `(value, wait_cycles)`.
    #[inline]
    pub(crate) fn load(&mut self, phys_addr: u32, width: Width) -> (u32, u64) {
        let value = self.ram.read(phys_addr, width);
        let wait = Arc::make_mut(&mut self.dcache).access(phys_addr, false, self.timing);
        (value, wait)
    }

    /// Cached data-bus store to physical PSRAM address `phys_addr`. Returns `wait_cycles`.
    #[inline]
    pub(crate) fn store(&mut self, phys_addr: u32, width: Width, value: u32) -> u64 {
        self.ram.write(phys_addr, width, value);
        Arc::make_mut(&mut self.dcache).access(phys_addr, true, self.timing)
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

    #[test]
    fn timing_matches_80mhz_octal_ddr_phase_math_at_240mhz_cpu() {
        // Exact SPI0 registers IDF's `esp_psram_impl_octal.c` programs for 80 MHz Octal DDR.
        let spi0 = Spi0Regs {
            cache_sctrl: SCTRL_SRAM_OCT
                | SCTRL_USR_RD_SRAM_DUMMY
                | SCTRL_USR_WR_SRAM_DUMMY
                | (31 << 14)
                | (17 << 6)
                | (7 << 22),
            sram_drd_cmd: 15 << 28,
            sram_dwr_cmd: (15 << 28) | u32::from(CMD_SYNC_WRITE),
            sram_clk: (1 << 16) | 1, // div 2 -> 80 MHz from 160 MHz core clock
            smem_timing_cali: SMEM_TIMING_CLK_ENA | SMEM_TIMING_CALI | (2 << 2),
            smem_din_mode: 0x0492_4924,
            smem_din_num: 0,
            smem_ac: AC_CS_SETUP | AC_CS_HOLD | (3 << 2) | (3 << 7) | (2 << 25),
            smem_ddr: 0x3,
            core_clk_sel: 2, // 160 MHz
        };
        // 32-byte DCache line at 240 MHz CPU (2 ticks per CPU cycle):
        // fill = (4+1+2+16+4)*6 + (18+2+3)*3 = 162 + 69 = 231 ticks -> ceil(231/2) = 116 cycles
        // wb   = (4+1+2+16+4)*6 + (8+2+3)*3  = 162 + 39 = 201 ticks -> ceil(201/2) = 101 cycles
        let t = PsramTiming::compute(spi0, 32, 2);
        assert_eq!(t.fill_cycles, 116);
        assert_eq!(t.writeback_cycles, 101);
    }

    #[test]
    fn dcache_charges_misses_hits_and_dirty_evictions_and_respects_invalidate() {
        let mut psram = Psram::new(PsramKind::Octal8Mb);
        let fill = psram.timing().fill_cycles;
        let wb = psram.timing().writeback_cycles;
        assert!(fill > 50);
        assert!(wb > 50);

        // First read of line 0 misses; second word in same 32-byte line hits.
        assert_eq!(psram.load(0x0000, Width::Word), (0, fill));
        assert_eq!(psram.load(0x0004, Width::Word), (0, 0));

        // Store to same line hits (0 cycles) and marks line dirty.
        assert_eq!(psram.store(0x0000, Width::Word, 0x1234_5678), 0);
        assert_eq!(psram.load(0x0000, Width::Word), (0x1234_5678, 0));

        // Fill all 8 ways of set 0 (stride = 128 sets * 32B = 4096B = 0x1000).
        // Ways 1..=7 take empty slots (clean misses); the 9th line evicts dirty way 0.
        for k in 1..8u32 {
            assert_eq!(psram.load(k * 0x1000, Width::Word), (0, fill));
        }
        assert_eq!(psram.load(8 * 0x1000, Width::Word), (0, fill + wb));

        // Full invalidate causes the hot line to miss again.
        psram.sync_dcache(SYNC_INVALIDATE, 0, 0, None);
        assert_eq!(psram.load(8 * 0x1000, Width::Word), (0, fill));
    }

    #[test]
    fn cloning_psram_shares_unwritten_pages_and_copies_only_written_ones() {
        let mut psram = Psram::new(PsramKind::Octal8Mb);
        psram.store(0x0000, Width::Word, 0xaaaa_bbbb);
        psram.store(0x2000, Width::Word, 0xcccc_dddd);
        assert_eq!(psram.page_copies(), 2);

        let snap = psram.clone();
        // Modifying page 0 copies only page 0, leaving page 2 and the other 2046 pages shared.
        psram.store(0x0004, Width::Word, 0x1111_2222);
        assert_eq!(psram.page_copies(), 3);
        assert_eq!(snap.ram.read(0x0004, Width::Word), 0);
        assert_eq!(psram.ram.read(0x0004, Width::Word), 0x1111_2222);
    }
}
